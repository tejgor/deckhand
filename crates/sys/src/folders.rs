//! Not in the TS: the folders All projects offers to open (`a`), what opening one would do, and making a new one.
//!
//! Only [`create_project`] writes: one folder that did not exist, in one that does, then Git's own files inside it.
//! Nothing here deletes: a step that fails leaves what was made, and says so.

use std::collections::{HashSet, VecDeque};
use std::path::Path;

use deckhand_core::error::{DhError, Result};
use deckhand_core::jsstr::path;
use deckhand_core::session_scope::is_path_inside;

use crate::git::{find_launch_root, find_repo_root, git, realpath_or};
use crate::paths;
use crate::ui_state;

/// How many levels below a project's parent folder repositories are looked for.
const NEARBY_DEPTH: usize = 2;
/// The most folders one search reads.
const NEARBY_FOLDERS: usize = 3000;
/// The most folders listed inside a typed one.
const CHILDREN_MAX: usize = 500;
/// Folders that hold no projects of their own (large, or built).
const SKIPPED: [&str; 5] = ["node_modules", "target", "vendor", "dist", "build"];
/// In the home folder: the system's and your documents, which macOS asks about before a program reads them.
const SKIPPED_IN_HOME: [&str; 9] = [
    "Library",
    "Applications",
    "Desktop",
    "Documents",
    "Downloads",
    "Movies",
    "Music",
    "Pictures",
    "Public",
];

/// What opening a folder would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderTarget {
    /// Deckhand opens at `root`: the repository the folder is in, or the folder itself (`plain`).
    Open { root: String, plain: bool },
    /// It does not exist and can be made. `inside`: the repository it would be in (so it needs one of its own).
    Create { inside: Option<String> },
    /// Neither, and why.
    Refused(String),
}

/// The absolute path `text` is (`/…`, `~` or `~/…`); `None` for anything else, such as part of a name.
pub fn typed_path(text: &str) -> Option<String> {
    let text = text.trim();
    let home = || paths::home_dir().to_string_lossy().into_owned();
    if text == "~" {
        Some(path::resolve(&home()))
    } else if let Some(rest) = text.strip_prefix("~/") {
        Some(path::resolve(&path::join(&[&home(), rest])))
    } else {
        text.starts_with('/').then(|| path::resolve(text))
    }
}

/// What opening `folder` (an absolute path) would do.
pub async fn check_folder(folder: &str) -> FolderTarget {
    let folder = path::resolve(folder);
    match tokio::fs::metadata(&folder).await {
        Ok(meta) if meta.is_dir() => match find_launch_root(Some(&folder)).await {
            Ok(launch) => FolderTarget::Open {
                root: launch.root,
                plain: launch.plain,
            },
            Err(error) => FolderTarget::Refused(error.to_string()),
        },
        Ok(_) => FolderTarget::Refused(format!("{folder} is a file, not a folder")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if tokio::fs::symlink_metadata(&folder).await.is_ok() {
                return FolderTarget::Refused(format!("{folder} is a link to something that is gone"));
            }
            let parent = path::dirname(&folder);
            if !tokio::fs::metadata(&parent).await.is_ok_and(|meta| meta.is_dir()) {
                return FolderTarget::Refused(format!("{parent} doesn't exist, so nothing can be made in it"));
            }
            let real_parent = realpath_or(&parent, parent.clone()).await;
            let own = paths::config_dir().to_string_lossy().into_owned();
            if is_path_inside(&realpath_or(&own, own.clone()).await, &real_parent) {
                return FolderTarget::Refused("Deckhand keeps its own files there: choose another place".to_owned());
            }
            FolderTarget::Create {
                inside: find_repo_root(Some(&real_parent)).await.ok(),
            }
        }
        Err(error) => FolderTarget::Refused(format!("{folder} can't be read: {error}")),
    }
}

/// Makes the folder `folder` in one that exists, with `repository` as a Git repository with an empty first commit (a
/// worktree needs a commit to start from). `Some`: everything but that commit was made, and why Git refused it (no
/// name and email set, say).
pub async fn create_project(folder: &str, repository: bool) -> Result<Option<String>> {
    match check_folder(folder).await {
        FolderTarget::Create { inside: Some(outer) } if !repository => {
            return Err(DhError::msg(format!(
                "{folder} would belong to the repository {outer}: it needs a Git repository of its own"
            )));
        }
        FolderTarget::Create { .. } => {}
        FolderTarget::Open { .. } => return Err(DhError::msg(format!("{folder} already exists"))),
        FolderTarget::Refused(why) => return Err(DhError::msg(why)),
    }
    // Only the last folder of the path: a typo further up makes nothing.
    tokio::fs::create_dir(folder)
        .await
        .map_err(|error| DhError::msg(format!("{folder} could not be made: {error}")))?;
    if !repository {
        return Ok(None);
    }
    git(folder, &["init", "-q"], None).await.map_err(|error| {
        DhError::msg(format!(
            "Made {folder}, but Git could not set it up: {}",
            git_reason(&error.to_string())
        ))
    })?;
    // No hooks and no signing: either could stop to ask for something this screen cannot show.
    let commit = [
        "commit",
        "-q",
        "--allow-empty",
        "--no-verify",
        "--no-gpg-sign",
        "-m",
        "Initial commit",
    ];
    Ok(git(folder, &commit, None)
        .await
        .err()
        .map(|error| git_reason(&error.to_string())))
}

/// What Git said in a failed command's error: its first line, without the command above it.
fn git_reason(error: &str) -> String {
    let mut lines = error.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next().unwrap_or_default();
    let said = if first.starts_with("Command failed") {
        lines.next()
    } else {
        None
    };
    said.unwrap_or(first).to_owned()
}

/// The folders to suggest: those opened before that still exist, then the repositories near `projects` (their roots).
pub async fn known_folders(projects: Vec<String>) -> Vec<String> {
    let opened: Vec<String> = ui_state::read_all()
        .await
        .map(|all| all.keys().cloned().collect())
        .unwrap_or_default();
    let home = paths::home_dir().to_string_lossy().into_owned();
    tokio::task::spawn_blocking(move || {
        let mut seen = HashSet::new();
        let mut folders: Vec<String> = opened
            .into_iter()
            .filter(|folder| Path::new(folder).is_dir() && seen.insert(folder.clone()))
            .collect();
        let mut parents: Vec<String> = Vec::new();
        for project in projects {
            let parent = path::dirname(&project);
            if parent != "/" && !parents.contains(&parent) {
                parents.push(parent);
            }
        }
        let mut budget = NEARBY_FOLDERS;
        let mut near: Vec<String> = parents
            .iter()
            .flat_map(|parent| repositories_in(parent, *parent == home, &mut budget))
            .filter(|folder| seen.insert(folder.clone()))
            .collect();
        near.sort_by_key(|folder| (path::basename(folder).to_lowercase(), folder.clone()));
        folders.extend(near);
        folders
    })
    .await
    .unwrap_or_default()
}

/// The main checkouts up to [`NEARBY_DEPTH`] levels below `base`, nearest first. Not inside a repository, nor a linked
/// worktree (its `.git` is a file); only one level in the home folder.
fn repositories_in(base: &str, is_home: bool, budget: &mut usize) -> Vec<String> {
    let mut found = Vec::new();
    let mut queue = VecDeque::from([(base.to_owned(), 1)]);
    while let Some((folder, level)) = queue.pop_front() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        for name in folder_names(&folder, false, false) {
            if SKIPPED.contains(&name.as_str()) || (is_home && SKIPPED_IN_HOME.contains(&name.as_str())) {
                continue;
            }
            let child = path::join(&[&folder, &name]);
            match std::fs::symlink_metadata(path::join(&[&child, ".git"])) {
                Ok(git) if git.is_dir() => found.push(child),
                Ok(_) => {}
                Err(_) if level < NEARBY_DEPTH && !is_home => queue.push_back((child, level + 1)),
                Err(_) => {}
            }
        }
    }
    found
}

/// The folders in `folder`, by name; `links`: those behind a symbolic link too. An unreadable folder lists none.
fn folder_names(folder: &str, hidden: bool, links: bool) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() || (links && kind.is_symlink() && entry.path().is_dir()))
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with('.') == hidden)
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// The folders in a typed `folder` (the hidden ones instead with `hidden`), at most [`CHILDREN_MAX`].
pub async fn child_folders(folder: String, hidden: bool) -> Vec<String> {
    tokio::task::spawn_blocking(move || {
        let mut names = folder_names(&folder, hidden, true);
        names.truncate(CHILDREN_MAX);
        names
    })
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::{Home, block_on};

    fn temp() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().to_string_lossy().into_owned();
        (dir, root)
    }

    fn init(folder: &str) {
        std::fs::create_dir_all(folder).unwrap();
        let done = std::process::Command::new("git")
            .args(["init", "-q", folder])
            .status()
            .unwrap();
        assert!(done.success());
    }

    #[test]
    fn a_path_is_typed_from_the_root_or_home_and_anything_else_is_a_name() {
        let home = path::resolve(&paths::home_dir().to_string_lossy());
        assert_eq!(typed_path("~"), Some(home.clone()));
        assert_eq!(typed_path(" ~/dev/app/ "), Some(format!("{home}/dev/app")));
        assert_eq!(typed_path("/a/b/../c"), Some("/a/c".into()));
        for name in ["app", "dev/app", "./app", "../app", "~other", ""] {
            assert_eq!(typed_path(name), None, "{name}");
        }
    }

    #[test]
    fn a_folder_opens_can_be_made_or_is_refused() {
        let (_dir, root) = temp();
        let _home = Home::set(Path::new(&format!("{root}/deckhand-home")));
        std::fs::create_dir(format!("{root}/deckhand-home")).unwrap();
        init(&format!("{root}/repo"));
        for folder in ["repo/src", "notes"] {
            std::fs::create_dir(format!("{root}/{folder}")).unwrap();
        }
        std::fs::write(format!("{root}/file"), "").unwrap();
        std::os::unix::fs::symlink(format!("{root}/nowhere"), format!("{root}/link")).unwrap();
        block_on(async {
            let open = |folder: &str, plain| FolderTarget::Open {
                root: format!("{root}/{folder}"),
                plain,
            };
            let check = async |folder: &str| check_folder(&format!("{root}/{folder}")).await;
            assert_eq!(check("repo").await, open("repo", false));
            assert_eq!(check("repo/src").await, open("repo", false), "all of its repository");
            assert_eq!(check("notes").await, open("notes", true));
            assert_eq!(check("new").await, FolderTarget::Create { inside: None });
            let inside = Some(format!("{root}/repo"));
            assert_eq!(check("repo/src/new").await, FolderTarget::Create { inside });
            for (folder, why) in [
                ("file", "is a file"),
                ("link", "a link to something that is gone"),
                ("typo/new", "doesn't exist"),
                ("deckhand-home/new", "its own files"),
            ] {
                match check(folder).await {
                    FolderTarget::Refused(said) => assert!(said.contains(why), "{folder}: {said}"),
                    other => panic!("{folder}: {other:?}"),
                }
            }
            let home = paths::home_dir().to_string_lossy().into_owned();
            assert!(matches!(check_folder(&home).await, FolderTarget::Refused(_)));
            assert!(matches!(check_folder("/").await, FolderTarget::Refused(_)));
        });
    }

    #[test]
    fn a_new_project_is_one_folder_and_nothing_that_exists_is_touched() {
        let (_dir, root) = temp();
        let _home = Home::set(Path::new(&format!("{root}/deckhand-home")));
        init(&format!("{root}/repo"));
        block_on(async {
            let make = async |folder: &str, git| create_project(&format!("{root}/{folder}"), git).await;
            // With or without this machine's Git identity: the repository is there, its commit or why not.
            let refused = make("app", true).await.unwrap();
            let head = git(&format!("{root}/app"), &["log", "--format=%s"], None).await;
            match refused {
                None => assert_eq!(head.unwrap(), "Initial commit"),
                Some(why) => assert!(head.is_err() && !why.is_empty()),
            }
            assert!(
                make("app", true)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("already exists")
            );

            assert_eq!(make("notes", false).await.unwrap(), None);
            assert!(!Path::new(&format!("{root}/notes/.git")).exists());
            assert!(make("a/b/c", true).await.is_err());
            assert!(!Path::new(&format!("{root}/a")).exists(), "no parents are made");
            let nested = make("repo/inner", false).await.unwrap_err().to_string();
            assert!(nested.contains("a Git repository of its own"), "{nested}");
            assert!(!Path::new(&format!("{root}/repo/inner")).exists());
        });
    }

    #[test]
    fn gits_reason_is_its_first_line_not_the_command() {
        let failed =
            "Command failed: git -C /a commit -q\n\nAuthor identity unknown\n\n*** Please tell me who you are.";
        assert_eq!(git_reason(failed), "Author identity unknown");
        assert_eq!(git_reason("Command failed: git init"), "Command failed: git init");
        assert_eq!(git_reason("spawn git ENOENT"), "spawn git ENOENT");
    }

    #[test]
    fn repositories_near_a_project_are_suggested_without_worktrees_or_nested_ones() {
        let (_dir, root) = temp();
        let _home = Home::set(Path::new(&format!("{root}/deckhand-home")));
        for folder in [
            "app",
            "Beta",
            "group/inner",
            "app/vendored",
            "node_modules/pkg",
            "a/b/deep",
            ".hidden",
        ] {
            init(&format!("{root}/{folder}"));
        }
        std::fs::create_dir(format!("{root}/worktree")).unwrap();
        std::fs::write(format!("{root}/worktree/.git"), "gitdir: elsewhere").unwrap();
        let found = block_on(known_folders(vec![format!("{root}/app"), format!("{root}/Beta")]));
        assert_eq!(
            found,
            ["app", "Beta", "group/inner"].map(|name| format!("{root}/{name}"))
        );
        let mut budget = 10;
        let home = repositories_in(&root, true, &mut budget);
        assert!(
            !home.iter().any(|folder| folder.ends_with("inner")),
            "one level in the home folder"
        );
        assert_eq!(block_on(child_folders(root.clone(), true)), [".hidden"]);
        assert!(block_on(child_folders(root.clone(), false)).contains(&"worktree".to_owned()));
    }
}
