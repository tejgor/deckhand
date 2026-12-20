//! Not in the TS: every project's sessions, for the UI's All projects screen (`watch-projects`).
//!
//! A project is a repository with all its checkouts, or a plain folder. Which one a session is in comes from its
//! checkout (`repoRoot`), resolved once with Git and kept ([`ServerState::projects`]); a checkout that cannot be
//! resolved (deleted, or Git cannot read it) is a project of its own marked `missing`, looked up again the next time a
//! client starts watching.
//!
//! The clients that watch hear of every session through `project-session-updated` / `project-session-removed`, apart
//! from `session-updated`: a client takes that one as a session of its own repository (its tasks, merge targets and
//! worktrees read those).
//!
//! [`ServerState::projects`]: crate::server::ServerState::projects

use deckhand_core::error::Result;
use deckhand_core::jsstr::path;
use deckhand_core::notes::repo_note_id;
use deckhand_core::session_order::sort_sessions_for_sidebar;
use deckhand_protocol::Ordered;
use deckhand_protocol::data::{ProjectRecord, ProjectSession, SessionRecord};
use deckhand_protocol::events::{ServerMessage, SessionRef};
use deckhand_protocol::wire::WatchProjects;
use deckhand_sys::async_util::spawn;
use deckhand_sys::git::{plain_folder_root, resolve_repo_context};

use crate::daemon::Daemon;
use crate::server::{ClientHandle, Connection, send_message};

/// The project the checkout `root` is in. The key is the repository's task list key, the same for all its checkouts.
async fn resolve_project(root: &str) -> ProjectRecord {
    let (key_root, open_root) = match resolve_repo_context(root).await {
        // A bare repository has no main checkout: it opens in the one asked about.
        Ok(context) => (context.trust_root, context.main_root.unwrap_or(context.root)),
        Err(_) => match plain_folder_root(root).await {
            Some(folder) => (folder.clone(), folder),
            None => {
                return ProjectRecord {
                    key: root.to_owned(),
                    root: root.to_owned(),
                    missing: Some(true),
                };
            }
        },
    };
    ProjectRecord {
        key: repo_note_id(&key_root),
        root: open_root,
        missing: None,
    }
}

impl Daemon {
    /// `watch-projects`: every session with its project, in sidebar order; the client hears of later changes until it
    /// stops watching (answered with none).
    pub async fn handle_watch_projects(
        &self,
        conn: &Connection,
        request: &WatchProjects,
    ) -> Result<Vec<ProjectSession>> {
        self.get_client(&conn.client, |client| client.watches_projects = request.watch);
        if !request.watch {
            return Ok(Vec::new());
        }
        // A checkout that was missing may be back.
        self.server
            .borrow_mut()
            .projects
            .retain(|_, project| project.missing != Some(true));
        let mut roots: Vec<String> = Vec::new();
        for session in self.all_sessions() {
            let root = path::resolve(&session.repo_root);
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        futures::future::join_all(roots.iter().map(|root| self.learn_project(root))).await;
        // Read after the lookups, so the answer is as new as any update sent meanwhile. A session created during them
        // is announced when its own checkout is known.
        let sessions = self.all_sessions();
        Ok(sort_sessions_for_sidebar(&sessions)
            .into_iter()
            .filter_map(|session| match self.known_project(session) {
                Some(project) => Some(ProjectSession {
                    project,
                    session: session.clone(),
                }),
                None => {
                    self.announce_project_session(session);
                    None
                }
            })
            .collect())
    }

    /// Resolves the checkout `root`'s project once.
    async fn learn_project(&self, root: &str) {
        if self.server.borrow().projects.contains_key(root) {
            return;
        }
        let project = resolve_project(root).await;
        self.server.borrow_mut().projects.insert(root.to_owned(), project);
    }

    /// The session's project, when its checkout was resolved before.
    fn known_project(&self, session: &SessionRecord) -> Option<ProjectRecord> {
        self.server
            .borrow()
            .projects
            .get(&path::resolve(&session.repo_root))
            .cloned()
    }

    fn project_watchers(&self) -> Vec<ClientHandle> {
        self.server
            .borrow()
            .clients
            .values()
            .filter(|client| client.subscription.watches_projects)
            .map(|client| client.handle.clone())
            .collect()
    }

    /// `project-session-updated` to every client that watches projects. The first session of an unknown checkout is
    /// sent once its project is, as it is then.
    pub(crate) fn announce_project_session(&self, session: &Ordered<SessionRecord>) {
        let watchers = self.project_watchers();
        if watchers.is_empty() {
            return;
        }
        let Some(project) = self.known_project(session) else {
            let daemon = self.clone();
            let (id, root) = (session.id.clone(), path::resolve(&session.repo_root));
            drop(spawn(async move {
                daemon.learn_project(&root).await;
                // Gone meanwhile: its removal was announced.
                if let Some(session) = daemon.get_session(&id)
                    && daemon.known_project(&session).is_some()
                {
                    daemon.announce_project_session(&session);
                }
            }));
            return;
        };
        let message = ServerMessage::ProjectSessionUpdated(Box::new(ProjectSession {
            project,
            session: session.clone(),
        }));
        for client in watchers {
            send_message(&client, &message);
        }
    }

    /// `project-session-removed` to every client that watches projects.
    pub(crate) fn announce_project_removal(&self, session_id: &str) {
        let message = ServerMessage::ProjectSessionRemoved(SessionRef {
            session_id: session_id.to_owned(),
        });
        for client in self.project_watchers() {
            send_message(&client, &message);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::server::tests::{local, session, test_client, test_daemon};

    fn git(cwd: &std::path::Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(status.status.success(), "git {args:?}: {status:?}");
    }

    fn hold(daemon: &Daemon, id: &str, root: &std::path::Path) -> Ordered<SessionRecord> {
        let root = root.to_string_lossy();
        let held = session(id, &root, &root);
        daemon.sessions.borrow_mut().sessions.insert(id.into(), held.clone());
        held
    }

    fn watch(on: bool) -> WatchProjects {
        WatchProjects {
            request_id: "r".into(),
            watch: on,
        }
    }

    #[test]
    fn a_watcher_gets_every_projects_sessions_then_their_changes_until_it_stops() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path().canonicalize().unwrap();
            let (repo, linked, folder, gone) = (
                base.join("app"),
                base.join("app-fix"),
                base.join("scratch"),
                base.join("gone"),
            );
            std::fs::create_dir(&repo).unwrap();
            std::fs::create_dir(&folder).unwrap();
            git(&repo, &["init", "-q", "-b", "main"]);
            git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
            git(
                &repo,
                &["worktree", "add", "-q", "-b", "fix", &linked.to_string_lossy()],
            );

            let daemon = test_daemon(&base.join("home"));
            for (id, root) in [
                ("main", &repo),
                ("linked", &linked),
                ("notes", &folder),
                ("lost", &gone),
            ] {
                hold(&daemon, id, root);
            }
            let (client, mut rx) = test_client(1);
            let conn = Connection::new(client.clone());
            let (bystander, mut other_rx) = test_client(2);
            daemon.get_client(&bystander, |_| ());

            let answer = daemon.handle_watch_projects(&conn, &watch(true)).await.unwrap();
            let project = |id: &str| {
                answer
                    .iter()
                    .find(|item| item.session.id == id)
                    .map(|item| item.project.clone())
                    .unwrap()
            };
            assert_eq!(answer.len(), 4);
            assert_eq!(
                project("main"),
                project("linked"),
                "a repository's checkouts are one project"
            );
            assert_eq!(
                project("main").root,
                repo.to_string_lossy(),
                "which opens in its main checkout"
            );
            assert_eq!(project("notes").root, folder.to_string_lossy());
            assert_ne!(project("notes").key, project("main").key);
            assert_eq!(
                project("lost").missing,
                Some(true),
                "a deleted folder's sessions are listed too"
            );

            // A session of a checkout seen before is sent at once; `session-updated` is not (it has no repository).
            let updated = hold(&daemon, "main", &repo);
            daemon.broadcast_session_updated(&updated);
            let message: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
            assert_eq!(message["type"], "project-session-updated");
            assert_eq!(message["project"]["key"], project("main").key.as_str());
            assert_eq!(message["session"]["id"], "main");

            // A new project's first session follows once its folder is resolved.
            let fresh = base.join("fresh");
            std::fs::create_dir(&fresh).unwrap();
            let created = hold(&daemon, "new", &fresh);
            daemon.broadcast_session_updated(&created);
            let message: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
            assert_eq!(message["session"]["id"], "new");
            assert_eq!(message["project"]["root"], fresh.to_string_lossy().as_ref());

            daemon.broadcast_session_removed(&created);
            assert_eq!(
                rx.recv().await.unwrap(),
                "{\"type\":\"project-session-removed\",\"sessionId\":\"new\"}\n"
            );

            assert!(
                daemon
                    .handle_watch_projects(&conn, &watch(false))
                    .await
                    .unwrap()
                    .is_empty()
            );
            daemon.broadcast_session_updated(&updated);
            assert!(rx.try_recv().is_err(), "nothing after it stopped");
            assert!(other_rx.try_recv().is_err(), "nor to a client that never watched");
        });
    }
}
