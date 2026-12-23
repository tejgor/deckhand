//! Sessions: create, restart, kill, remove, order.
//!
//! Sessions as the daemon holds and sends them (TS SessionMap): setting one projects its worktree record's markers
//! (worktreeRecords.ts) and its notes (notesStore.ts) into it, so every reader sees them; persist() strips both. A
//! record's key order is JS insertion order ([`Ordered`]): a spread that adds a key appends it.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use deckhand_core::agent_model::check_model;
use deckhand_core::agent_signals::{carry_over, hooks_enabled, live_activity};
use deckhand_core::agents::{LaunchPlan, agent_spec, launch_args, new_agent_ref, relaunch_plan};
use deckhand_core::display::session_path_names_by;
use deckhand_core::error::{DhError, Result};
use deckhand_core::jsstr::{self, date, path};
use deckhand_core::project_config::{resolve_settings, resolve_setup_command};
use deckhand_core::session_order::{
    Placement, compare_session_order, parent_of, place_session, sort_sessions_for_sidebar,
};
use deckhand_core::session_scope::sessions_in_scope;
use deckhand_core::work_notes::line_prompt;
use deckhand_core::workspace::workspace_key;
use deckhand_core::worktree_records::{own_worktree_path, project_worktree};
use deckhand_protocol::data::{
    AgentActivityStatus, AgentSessionRef, AgentSessionRefKind, AttentionState, CreateSessionInput, ExitReason,
    InterruptedWhile, JsNumber, LoadedProject, MoveDirection, OkResult, ProgramKey, RestartMode, SessionRecord,
    SessionRestartOutcome, SessionRole, SessionSetup, SessionStatus, SessionWorktreeMode, SessionWorktreeRecord,
    SetupState, SubSessionKind, TaskOp, WorkNoteKind, WorktreeCreator, WorktreeMode, WorktreeOrigin,
};
use deckhand_protocol::events::{PreviewUpdated, ServerMessage};
use deckhand_protocol::wire::{
    AgentCaller, ArchiveSession, Create, ExportHandoff, Kill, Remove, SessionRequest, SetReplyRead, SetSessionDone,
    js_string, js_truthy, node_received,
};
use deckhand_protocol::{KeyOrder, Ordered};
use deckhand_sys::agent_path::{agy_launch_args, integration_args};
use deckhand_sys::async_util::{Timer, spawn};
use deckhand_sys::git::is_main_checkout;
use deckhand_sys::git::{
    branch_creation_commit, create_worktree_for_session, current_branch, delete_local_branch, find_git_common_dir,
    find_repo_root, head_sha, is_plain_folder, list_worktrees, plain_folder_root, remove_worktree,
};
use deckhand_sys::notes_store::{NoteId, NoteKind};
use deckhand_sys::session_features::export_handoff;
use deckhand_sys::storage::load_app_config;
use deckhand_sys::workspace_git::get_handoff_git_context;
use deckhand_sys::{config::load_project_config, proc};
use futures::StreamExt;
use indexmap::IndexMap;
use nix::sys::signal::Signal;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::daemon::Daemon;
use crate::hooks::DRAFT_WAIT;
use crate::launch::{
    Draft, SETUP_OUTPUT_STORED_LIMIT, WorkerRuntime, build_deckhand_agent_name, build_preview_record,
    prepare_agent_session_ref,
};
use crate::server::send_message;
use crate::server::{DEFAULT_PREVIEW_COLS, DEFAULT_PREVIEW_ROWS};
use crate::worktrees::{STOP_FOR_DELETE, STOP_POLL, is_linked_worktree_root};

/// Not in the TS: what asking for a worktree in a plain folder (in no Git repository) is told.
pub const NO_WORKTREES_IN_A_FOLDER: &str =
    "This folder is not a Git repository, so its sessions run in the folder itself: there are no worktrees";

/// Not in the TS: how many sessions `restart-sessions` has booting at once.
pub const RESTART_AT_ONCE: usize = 3;

/// Not in the TS: how long `restart-sessions` waits for a session it started to settle before it starts the next one
/// anyway (one that never settles must not keep its place).
pub const RESTART_SETTLE_WAIT: Duration = Duration::from_secs(30);

const START_FAILURE: &str = "Failed to start session: ";
const RESUME_FAILURE_OFFERED: &str = "resumeFailureOffered";

/// Older daemons also kept the previous agent's start time on a resume, but not on a fresh launch. A
/// conversation ID alone isn't enough: Claude and Pi allocate one even before their first launch succeeds.
fn failed_resume(session: &SessionRecord) -> bool {
    session.status == SessionStatus::Exited
        && session.exit_reason == Some(ExitReason::Failed)
        && session.exit_code == Some(None)
        && session.exit_signal == Some(None)
        && truthy(session.agent_started_at.as_deref())
        && session
            .agent_session_ref
            .as_ref()
            .is_some_and(|reference| !reference.value.is_empty())
        && session
            .last_preview
            .as_deref()
            .is_some_and(|preview| preview.starts_with(START_FAILURE))
        && session.archived_at.is_none()
        && !session
            .worktree
            .as_ref()
            .is_some_and(|worktree| worktree.deleted_at.is_some())
        && session.extra.get(RESUME_FAILURE_OFFERED) != Some(&Value::Bool(true))
}

/// The sessions' part of the daemon state.
#[derive(Default)]
pub struct SessionsState {
    /// TS `sessions` (SessionMap), in insertion order (JS Map order: a re-set keeps its place).
    pub sessions: IndexMap<String, Ordered<SessionRecord>>,
    /// TS `preparingSessions`: sessions whose worktree is still being prepared (they have no workspace yet).
    pub preparing: HashSet<String>,
    /// The resume checklist: sessions live at shutdown and failed resumes, until started again or dismissed.
    pub interrupted: HashMap<String, InterruptedWhile>,
    /// Not in the TS: sessions `restart-sessions` stops to resume, whose exit is not notified.
    pub restarting: HashSet<String>,
}

/// TS: daemon.ts readAgentExit result: what an exited agent's last screen says about its conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentExitReading {
    /// The conversation to keep (TS `ref`).
    pub agent_session_ref: Option<AgentSessionRef>,
    /// The launch failed (no conversation to resume, or a fork that found nothing to fork).
    pub failed: bool,
    /// Appended to the preview: what s/S will do.
    pub note: Option<String>,
}

/// Not in the TS: a `deckhand` command's `kill`/`remove` of a session that is not under its caller.
pub const NOT_CALLERS_SUB_SESSION: &str =
    "Only the sessions under this session (its sub-sessions, at any depth) can be stopped or removed from it";

/// Not in the TS: a `deckhand` command's `create` naming a fork source or handoff other than its caller.
pub const NOT_CALLERS_CHILD: &str = "A deckhand command forks or hands off only the session it runs in";

/// Not in the TS: a `deckhand` command's `create` under a parent that is neither its caller nor under it.
pub const NOT_CALLERS_PARENT: &str =
    "A deckhand command starts sessions only under the session it runs in, or under one of its sub-sessions";

/// Not in the TS: a `deckhand` command asking for an orchestrator.
pub const CALLER_CANNOT_ORCHESTRATE: &str = "Only the user starts an orchestrator (deckhand do, or Deckhand itself)";

/// Not in the TS: the default title of an orchestrator.
pub const ORCHESTRATOR_TITLE: &str = "Orchestrator";

/// Not in the TS: a `deckhand` command's `kill` asking to delete (worktrees and branches stay with the user).
pub const CALLER_CANNOT_DELETE: &str = "Deleting worktrees and branches stays with the user: deckhand commands cannot \
ask for deleteWorktree, deleteBranch, force or allowDataLoss";

/// TS: InkDaemon.killSession's flags (`kill` request fields, defaults false).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KillOptions {
    pub delete_worktree: bool,
    pub delete_branch: bool,
    pub force: bool,
    pub allow_data_loss: bool,
}

/// A JS-truthy optional string (set and not empty).
fn truthy(value: Option<&str>) -> bool {
    value.is_some_and(|text| !text.is_empty())
}

/// `new Date().toISOString()`.
fn now_iso() -> String {
    date::to_iso_string(date::now_ms()).unwrap_or_default()
}

/// `Number.prototype.toString(36)` of a non-negative integer (`Date.now().toString(36)`).
fn base36(value: i64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let negative = value < 0;
    let mut rest = value.unsigned_abs();
    let mut out = Vec::new();
    loop {
        let digit = usize::try_from(rest % 36).unwrap_or(0);
        out.push(DIGITS.get(digit).copied().unwrap_or(b'0'));
        rest /= 36;
        if rest == 0 {
            break;
        }
    }
    if negative {
        out.push(b'-');
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// A JSON object (anything else: empty).
fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// `{type, ...}` payloads for a worker.
fn payload(value: Value) -> Map<String, Value> {
    object(value)
}

/// A literal's key order (`{a, b, c}`): every key it names, also those holding `undefined`, keeps its place.
fn literal_order(keys: &[&str]) -> KeyOrder {
    KeyOrder::Object(
        keys.iter()
            .map(|key| ((*key).to_owned(), KeyOrder::Unrecorded))
            .collect(),
    )
}

/// `{...record, [key]: value}`: the key is recorded as set now (a new key goes last, a known one keeps its place) and
/// its value is a new object, so its own key order is the value's.
fn assign(session: &mut Ordered<SessionRecord>, key: &str) {
    session.touch(key);
    let mut order = session.key_order().clone();
    if let KeyOrder::Object(keys) = &mut order
        && let Some((_, child)) = keys.iter_mut().find(|(name, _)| name == key)
    {
        *child = KeyOrder::Unrecorded;
    }
    session.set_key_order(order);
}

/// A record's own keys in JS order with the values they hold: its recorded keys (also those holding `undefined`,
/// which serialisation drops), then any present keys it has no record of.
fn own_keys(record: &Ordered<SessionRecord>) -> Result<(Map<String, Value>, Vec<String>)> {
    let values = object(record.to_value()?);
    let mut keys: Vec<String> = match record.key_order() {
        KeyOrder::Object(recorded) => recorded.iter().map(|(key, _)| key.clone()).collect(),
        _ => Vec::new(),
    };
    for key in values.keys() {
        if !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    Ok((values, keys))
}

/// `{...base, ...over}`: base's keys in their order with over's values, then over's other keys. A key over holds as
/// `undefined` (recorded in its key order, absent from its value) overrides base's value, as an own key does in JS.
fn spread(base: &Ordered<SessionRecord>, over: &Ordered<SessionRecord>) -> Result<Ordered<SessionRecord>> {
    let (mut merged, mut keys) = own_keys(base)?;
    let (mut over_values, over_keys) = own_keys(over)?;
    for key in over_keys {
        match over_values.remove(&key) {
            Some(value) => {
                merged.insert(key.clone(), value);
            }
            None => {
                merged.remove(&key);
            }
        }
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    let order = KeyOrder::Object(
        keys.into_iter()
            .map(|key| {
                let child = merged.get(&key).map_or(KeyOrder::Unrecorded, KeyOrder::of);
                (key, child)
            })
            .collect(),
    );
    Ok(Ordered::with_order(
        serde_json::from_value(Value::Object(merged))?,
        order,
    ))
}

/// A launch plan's `ref`.
fn plan_ref(plan: &LaunchPlan) -> Option<AgentSessionRef> {
    match plan {
        LaunchPlan::New { reference, .. } | LaunchPlan::Fork { reference, .. } => reference.clone(),
        LaunchPlan::Resume { reference } => Some(reference.clone()),
    }
}

/// TS: daemon.ts silentExitNote: what an exited session shows when its agent printed nothing (it failed to start).
pub fn silent_exit_note(session: &SessionRecord, exit_code: Option<i64>, exit_signal: Option<i64>) -> String {
    let how = match exit_signal.filter(|signal| *signal != 0) {
        Some(signal) => format!("was stopped by signal {signal}"),
        None => format!(
            "exited with code {}",
            exit_code.map_or_else(|| "unknown".to_owned(), |code| code.to_string())
        ),
    };
    let command: Vec<&str> = std::iter::once(session.command.as_str())
        .chain(session.args.iter().flatten().map(String::as_str))
        .collect();
    format!(
        "{} {how} before showing anything: it failed to start.\nCommand: {}\nCheck that it runs in a terminal; s or S tries again.",
        session.program,
        command.join(" ")
    )
}

/// TS: daemon.ts truncateSessionTitle (UTF-16 lengths; `…` when cut).
pub fn truncate_session_title(value: &str, max_length: usize) -> String {
    if jsstr::js_len(value) <= max_length {
        return value.to_owned();
    }
    let max = i64::try_from(max_length).unwrap_or(i64::MAX);
    if max_length <= 1 {
        return jsstr::js_slice(value, 0, Some(max));
    }
    let cut = jsstr::js_slice(value, 0, Some(max - 1));
    format!("{}…", jsstr::js_trim_end(&cut))
}

/// Not in the TS (daemon.ts inheritedChildTitle saved `<parent> / <child>`): the title a new sub-session stores, its
/// own name alone (trimmed, whitespace collapsed); its parent's path typed in front is dropped.
pub fn sub_session_title(parent_path: &str, child_title: &str) -> String {
    let child = jsstr::js_collapse_whitespace(jsstr::js_trim(child_title));
    match child.strip_prefix(&format!("{parent_path} / ")) {
        Some(own) => own.to_owned(),
        None => child,
    }
}

/// Not in the TS: the title a new worktree and its branch are named after. A sub-session's `<parent> / <child>`
/// becomes `<parent>-<child>`, not a `<parent>_` folder holding `_<child>` (a `<parent>_/_<child>` branch); a `/`
/// typed without spaces still nests, as in `feat/auth`.
pub fn worktree_title(title: &str) -> String {
    title.replace(" / ", "-")
}

/// Not in the TS: [`worktree_title`] for a session's path (its ancestors' names, then its own): `<parent>-<child>`,
/// dropping ancestors from the top until it fits in 64 characters, so the session's own name is always whole.
pub fn worktree_title_for_path(names: &[String]) -> String {
    let mut start = 0;
    loop {
        let title = names[start..]
            .iter()
            .map(|name| worktree_title(name))
            .collect::<Vec<_>>()
            .join("-");
        if start + 1 >= names.len() || jsstr::js_len(&title) <= 64 {
            return title;
        }
        start += 1;
    }
}

/// TS: daemon.ts readAgentExit.
///
/// What an exited agent's last screen says about its conversation: the ref to keep, whether the launch failed, and a
/// note appended to the preview saying what s/S will do. A forked child never takes its parent's identity; a fork
/// whose parent (or whose own new conversation) the agent cannot find stores the parent's ref, so s forks it again.
pub fn read_agent_exit(session: &SessionRecord, output: &str) -> AgentExitReading {
    let agent = agent_spec(session.program);
    let fork_parent = match session.sub_session_kind {
        Some(SubSessionKind::Forked) => session.forked_from_agent_session_ref.as_ref(),
        _ => None,
    };
    let missing = agent.missing_conversation(output).filter(|missing| !missing.is_empty());
    if let Some(parent) = fork_parent {
        let missing_own = missing.as_deref().is_some_and(|missing| {
            missing == parent.value
                || session
                    .agent_session_ref
                    .as_ref()
                    .is_some_and(|own| own.value == missing)
        });
        if agent.fork_failed(output) || missing_own {
            return AgentExitReading {
                agent_session_ref: Some(parent.clone()),
                failed: true,
                note: Some(format!(
                    "{} found no saved conversation to fork (a conversation is saved once it has a message). Press s to fork the parent again, or S to start a fresh conversation.",
                    agent.label
                )),
            };
        }
    }
    // Never start fresh behind the user's back: say how to (S) instead.
    if let Some(missing) = missing {
        return AgentExitReading {
            agent_session_ref: None,
            failed: true,
            note: Some(format!(
                "{} has no saved conversation {missing}. Press S to start a fresh conversation.",
                agent.label
            )),
        };
    }
    let reference = agent.exit_ref(output);
    if let (Some(found), Some(parent)) = (reference.as_ref(), fork_parent)
        && found.value == parent.value
    {
        return AgentExitReading {
            agent_session_ref: None,
            failed: false,
            note: None,
        };
    }
    if reference.is_none() && fork_parent.is_some() && session.agent_session_ref.is_none() && !agent.id_at_launch {
        return AgentExitReading {
            agent_session_ref: None,
            failed: false,
            note: Some(format!(
                "{} did not report this fork's conversation ID, so it cannot be reopened. Press s to fork the parent again, or S to start a fresh conversation.",
                agent.label
            )),
        };
    }
    AgentExitReading {
        agent_session_ref: reference,
        failed: false,
        note: None,
    }
}

/// What a raw `create` input showed that a [`CreateSessionInput`] cannot hold: a `taskId` or `baseBranch` sent as
/// something other than text (TS refuses them at their own checks).
#[derive(Clone, Copy, Debug, Default)]
struct CreateChecks {
    task_id_not_text: bool,
    base_branch_not_text: bool,
}

impl Daemon {
    /// TS: SessionMap.set: stores the session with its worktree markers and notes projected into it. Not in the TS:
    /// and, a sub-session, its path from the parents held now.
    pub fn set_session(&self, session: Ordered<SessionRecord>) {
        let notes = self.notes_tasks.borrow().notes.clone();
        let mut projected = {
            let worktrees = self.worktrees.borrow();
            let projected = project_worktree(&session, &worktrees.records);
            match notes {
                Some(notes) => crate::notes_tasks::project_notes(projected, &notes),
                // No store (never in a running daemon): nothing to project.
                None => projected,
            }
        };
        projected.path_title = parent_of(&projected).map(|_| self.session_path(&projected));
        projected.interrupted_while = self.sessions.borrow().interrupted.get(&projected.id).copied();
        self.sessions
            .borrow_mut()
            .sessions
            .insert(projected.id.clone(), projected);
    }

    /// Not in the TS: projects every sub-session's path again once all sessions are held (at start, a sub-session
    /// stored before its parent projected only part of it).
    pub fn project_sub_session_paths(&self) {
        for session in self.all_sessions() {
            if parent_of(&session).is_some() {
                self.set_session(session);
            }
        }
    }

    /// TS: `this.sessions.get(id)`.
    pub fn get_session(&self, session_id: &str) -> Option<Ordered<SessionRecord>> {
        self.sessions.borrow().sessions.get(session_id).cloned()
    }

    /// TS: `[...this.sessions.values()]`.
    pub fn all_sessions(&self) -> Vec<Ordered<SessionRecord>> {
        self.sessions.borrow().sessions.values().cloned().collect()
    }

    /// Not in the TS: the session's name with its ancestors' in front (`parent / child`), as the sidebar shows its
    /// place; a sub-session's title holds only its own name.
    pub fn session_path(&self, session: &SessionRecord) -> String {
        self.session_path_names(session).join(" / ")
    }

    /// Not in the TS: a desktop notification's title, `Deckhand: <repo> · <name>`: the repository's folder name and the
    /// session's own name without its parents' (a long `root / child` path gets cut off, and the repo says where it
    /// runs). A title saved with its parent's path in front (before titles were short) loses it too.
    pub fn notification_title(&self, session: &SessionRecord) -> String {
        let path = self.session_path(session);
        let name = parent_of(session)
            .and_then(|id| self.get_session(id))
            .and_then(|parent| {
                path.strip_prefix(&format!("{} / ", self.session_path(&parent)))
                    .map(str::to_owned)
            })
            .unwrap_or(path);
        match path::basename(&session.repo_root) {
            repo if repo.is_empty() => format!("Deckhand: {name}"),
            repo => format!("Deckhand: {repo} · {name}"),
        }
    }

    /// The names [`Daemon::session_path`] joins, the root's first; each parent is looked up by ID.
    pub fn session_path_names(&self, session: &SessionRecord) -> Vec<String> {
        let state = self.sessions.borrow();
        session_path_names_by(session, |id| state.sessions.get(id).map(|parent| &**parent))
    }

    /// TS: InkDaemon.requireSession (`Session does not exist`).
    pub fn require_session(&self, session_id: &str) -> Result<Ordered<SessionRecord>> {
        self.get_session(session_id)
            .ok_or_else(|| DhError::msg("Session does not exist"))
    }

    /// TS: InkDaemon.saveSession: sets it (devRunning in line), persists, broadcasts, re-syncs the Changes watches and
    /// answers the session as held now.
    pub async fn save_session(&self, session: Ordered<SessionRecord>) -> Result<Ordered<SessionRecord>> {
        let session_id = session.id.clone();
        self.set_session_in_workspace(session.clone());
        self.persist().await?;
        self.broadcast_session_updated(&session);
        // A session that joined or left a workspace (prepared, worktree deleted) moves its Changes watchers.
        self.sync_change_watches();
        self.require_session(&session_id)
    }

    /// TS: InkDaemon.setSessionInWorkspace: sets it with devRunning mirroring its workspace's Dev.
    ///
    /// devRunning mirrors the workspace's shared Dev (see syncDevRunning), also for sessions that just joined or left
    /// it.
    pub fn set_session_in_workspace(&self, session: Ordered<SessionRecord>) {
        let session_id = session.id.clone();
        self.set_session(session);
        let Some(mut projected) = self.get_session(&session_id) else {
            return;
        };
        let key = self.workspace_key_of(&projected);
        let dev_running = self.workspace_dev_live(key.as_deref());
        if projected.dev_running.unwrap_or(false) != dev_running {
            assign(&mut projected, "devRunning");
            projected.dev_running = Some(dev_running);
            self.set_session(projected);
        }
    }

    /// TS: InkDaemon.patchSession: applies `patch` to the latest record (TS `{...current, ...patch}`: keys the patch
    /// adds must be [`Ordered::touch`]ed) and answers it as now held; `None` when the session is gone.
    ///
    /// Merges onto the latest record so work that awaited in between never writes back a stale copy.
    pub fn patch_session(
        &self,
        session_id: &str,
        patch: impl FnOnce(&mut Ordered<SessionRecord>),
    ) -> Option<Ordered<SessionRecord>> {
        let mut current = self.get_session(session_id)?;
        patch(&mut current);
        self.set_session(current);
        self.get_session(session_id)
    }

    /// TS: InkDaemon.sessionsForRepo (in sidebar order). Not in the TS: with their sub-sessions wherever those work.
    pub fn sessions_for_repo(&self, repo_root: &str) -> Vec<Ordered<SessionRecord>> {
        let all = self.all_sessions();
        let matching: Vec<&Ordered<SessionRecord>> = sessions_in_scope(&all, repo_root, is_main_checkout);
        sort_sessions_for_sidebar(&matching)
            .into_iter()
            .map(|session| (*session).clone())
            .collect()
    }

    /// TS: InkDaemon.handleWorkerSessionExit: the exit record (reason, last screen or silentExitNote), then the
    /// worktree deletion a kill asked for, then save, notify and push the final preview.
    pub async fn handle_worker_session_exit(
        &self,
        session_id: &str,
        exit_code: Option<i64>,
        exit_signal: Option<i64>,
        last_preview: &str,
    ) -> Result<()> {
        let Some(existing) = self
            .get_session(session_id)
            .filter(|existing| existing.status != SessionStatus::Exited)
        else {
            return Ok(());
        };
        // The exit record below drops startPrompt itself (a save here would race it with the running record).
        self.drop_draft(session_id, Some("the agent exited"), false);
        let worker = self.launch.borrow_mut().workers.shift_remove(session_id);
        let now = now_iso();
        let agent_exit = read_agent_exit(&existing, last_preview);
        // node-pty reports a signal death (e.g. SIGKILL) as {exitCode: 0, signal: 9}: that is not a completion.
        let exit_reason = if existing.exit_reason == Some(ExitReason::Stopped) {
            ExitReason::Stopped
        } else if agent_exit.failed {
            ExitReason::Failed
        } else if exit_code.is_none() || exit_signal.is_some_and(|signal| signal != 0) {
            ExitReason::Interrupted
        } else if exit_code != Some(0) {
            ExitReason::Failed
        } else {
            ExitReason::Completed
        };
        let mut exited = existing.clone();
        // Not in the TS: stopped to be resumed at once, it carries what it showed now, before its exit is recorded as
        // activity (see `carry_over`).
        if self.sessions.borrow().restarting.contains(session_id) {
            assign(&mut exited, "attention");
            carry_over(&mut exited);
        }
        if let Some(reference) = agent_exit.agent_session_ref.clone() {
            assign(&mut exited, "agentSessionRef");
            exited.agent_session_ref = Some(reference);
        }
        assign(&mut exited, "startPrompt");
        exited.start_prompt = None;
        assign(&mut exited, "status");
        exited.status = SessionStatus::Exited;
        assign(&mut exited, "agentStatus");
        exited.agent_status = Some(AgentActivityStatus::Idle);
        assign(&mut exited, "agentStatusUpdatedAt");
        exited.agent_status_updated_at = Some(now.clone());
        assign(&mut exited, "updatedAt");
        exited.updated_at = now;
        assign(&mut exited, "pid");
        exited.pid = None;
        assign(&mut exited, "exitCode");
        exited.exit_code = Some(exit_code);
        assign(&mut exited, "exitSignal");
        exited.exit_signal = Some(exit_signal);
        assign(&mut exited, "lastPreview");
        exited.last_preview = Some(match agent_exit.note.as_deref() {
            Some(note) if !note.is_empty() => format!("{last_preview}\n\n{note}"),
            _ if !jsstr::js_trim(last_preview).is_empty() => last_preview.to_owned(),
            _ => silent_exit_note(&existing, exit_code, exit_signal),
        });
        assign(&mut exited, "exitReason");
        exited.exit_reason = Some(exit_reason);
        // Not in the TS: before it shows as exited, as a resume from then on writes a new one.
        self.finish_codex_profile(session_id);
        self.set_session(exited);
        // Not in the TS: its held messages are dropped and their senders told, unless it is being restarted (resumed
        // at once, so they wait for it).
        if !self.sessions.borrow().restarting.contains(session_id) {
            self.messages_on_exit(session_id);
            // Not in the TS: and the plans it applied that wait for an answer are dropped (it is told once resumed).
            self.plans_on_exit(session_id, false).await;
        }
        let _ = tokio::fs::remove_file(self.paths.worker_dir.join(format!("{session_id}.pid"))).await;

        let worktree = existing.worktree.clone();
        if let (Some(worker), Some(worktree)) = (worker, worktree)
            && worker.delete_worktree_on_exit.get()
            && truthy(worktree.path.as_deref())
        {
            self.delete_worktree_on_exit(session_id, &existing, &worker, &worktree)
                .await?;
        }
        // It shows as exited from the set above, so it may have been removed during the awaits since: nothing to save.
        let Some(updated) = self.get_session(session_id) else {
            return Ok(());
        };
        self.save_session(updated.clone()).await?;
        if !self.sessions.borrow().restarting.contains(session_id) {
            let daemon = self.clone();
            let session = updated.clone();
            let message = format!(
                "Agent process {}",
                updated.exit_reason.map_or("exited", ExitReason::as_str)
            );
            drop(spawn(async move { daemon.notify(&session, &message).await }));
        }
        let clients: Vec<_> = self.server.borrow().clients.values().cloned().collect();
        for client in clients {
            if client.subscription.watched_preview_session_id.as_deref() == Some(session_id) {
                let preview = build_preview_record(&updated, updated.last_preview.as_deref().unwrap_or(""), 0, 0);
                send_message(
                    &client.handle,
                    &ServerMessage::PreviewUpdated(PreviewUpdated { preview }),
                );
            }
        }
        Ok(())
    }

    /// handleWorkerSessionExit's deletion of the worktree a kill asked for (cleanup failures are recorded on the
    /// session as `cleanupError`, never thrown).
    async fn delete_worktree_on_exit(
        &self,
        session_id: &str,
        existing: &SessionRecord,
        worker: &Rc<WorkerRuntime>,
        worktree: &SessionWorktreeRecord,
    ) -> Result<()> {
        let worktree_path = worktree.path.clone().unwrap_or_default();
        let cleanup_key = path::resolve(&worktree_path);
        self.worktrees.borrow_mut().cleanup.insert(cleanup_key.clone());
        let outcome: Result<()> = async {
            let attempt: Result<()> = async {
                let repo_cwd = crate::worktrees::git_checkout_of(existing).await;
                self.assert_cleanup_allowed(
                    session_id,
                    worker.delete_branch_on_exit.get(),
                    worker.allow_data_loss.get(),
                )
                .await?;
                // The workspace's shared Terminal/Git/Dev run inside the worktree: stop them (and wait) before removal.
                if let Some(workspace) = workspace_key(existing) {
                    self.stop_changes_watch(&workspace);
                    self.retire_workspace(&workspace).await?;
                }
                remove_worktree(&worktree_path, &repo_cwd, worktree.name.as_deref()).await?;
                self.mark_worktree_deleted(session_id, worktree).await?;
                if worker.delete_branch_on_exit.get()
                    && let Some(branch) = worktree.branch.as_deref().filter(|branch| !branch.is_empty())
                {
                    delete_local_branch(&repo_cwd, branch).await?;
                }
                Ok(())
            }
            .await;
            if let Err(error) = attempt {
                let gone = match tokio::fs::metadata(&worktree_path).await {
                    Ok(_) => false,
                    Err(stat_error) => stat_error.kind() == std::io::ErrorKind::NotFound,
                };
                let marked = self
                    .get_session(session_id)
                    .and_then(|session| session.worktree.clone())
                    .is_some_and(|current| truthy(current.deleted_at.as_deref()));
                if gone && !marked {
                    self.mark_worktree_deleted(session_id, worktree).await?;
                }
                let cleanup_error = format!(
                    "{}: {error}",
                    if gone {
                        "Worktree removed; cleanup incomplete"
                    } else {
                        "Worktree retained"
                    }
                );
                let recorded = cleanup_error.clone();
                self.patch_session(session_id, move |session| {
                    assign(session, "cleanupError");
                    session.cleanup_error = Some(recorded);
                });
                self.log(&cleanup_error).await;
            }
            Ok(())
        }
        .await;
        self.worktrees.borrow_mut().cleanup.remove(&cleanup_key);
        outcome
    }

    /// handleWorkerSessionExit's markDeleted: the deletion marks the worktree's incarnation, so every session of it
    /// loses its workspace and restart/merge. Every write patches the latest record: notes/archive edits may land
    /// during the awaits.
    async fn mark_worktree_deleted(&self, session_id: &str, worktree: &SessionWorktreeRecord) -> Result<()> {
        let record = self.worktree_record_of(&*self.require_session(session_id)?);
        if let Some(mut record) = record {
            record.touch("deletedAt");
            record.deleted_at = Some(now_iso());
            return self.save_worktree_record(record).await;
        }
        let fallback = worktree.clone();
        self.patch_session(session_id, move |session| {
            let mut current = session.worktree.clone().unwrap_or(fallback);
            current.deleted_at = Some(now_iso());
            session.touch("worktree");
            session.worktree = Some(current);
            assign(session, "updatedAt");
            session.updated_at = now_iso();
        });
        Ok(())
    }

    /// TS: InkDaemon.reorderSession (`session does not exist`): swaps it with its neighbour among its siblings.
    pub async fn reorder_session(
        &self,
        session_id: &str,
        direction: MoveDirection,
    ) -> Result<Vec<Ordered<SessionRecord>>> {
        let Some(session) = self.get_session(session_id) else {
            return Err(DhError::msg("session does not exist"));
        };
        let mut siblings: Vec<Ordered<SessionRecord>> = self
            .all_sessions()
            .into_iter()
            .filter(|candidate| {
                candidate.repo_root == session.repo_root && candidate.parent_session_id == session.parent_session_id
            })
            .collect();
        siblings.sort_by(|a, b| compare_session_order(a, b));
        let index = siblings.iter().position(|candidate| candidate.id == session_id);
        let swap_index = index.and_then(|index| match direction {
            MoveDirection::Up => index.checked_sub(1),
            MoveDirection::Down => Some(index + 1).filter(|swap| *swap < siblings.len()),
        });
        let (Some(index), Some(swap_index)) = (index, swap_index) else {
            return Ok(self.sessions_for_repo(&session.repo_root));
        };
        let now = now_iso();
        let normalized: Vec<Ordered<SessionRecord>> = siblings
            .into_iter()
            .enumerate()
            .map(|(order, mut candidate)| {
                assign(&mut candidate, "sidebarOrder");
                #[allow(clippy::cast_precision_loss)]
                let order = order as f64;
                candidate.sidebar_order = Some(JsNumber(order));
                candidate
            })
            .collect();
        let (Some(current), Some(other)) = (normalized.get(index), normalized.get(swap_index)) else {
            return Ok(self.sessions_for_repo(&session.repo_root));
        };
        let mut updated_current = current.clone();
        updated_current.sidebar_order = other.sidebar_order;
        assign(&mut updated_current, "updatedAt");
        updated_current.updated_at.clone_from(&now);
        let mut updated_other = other.clone();
        updated_other.sidebar_order = current.sidebar_order;
        assign(&mut updated_other, "updatedAt");
        updated_other.updated_at = now;
        for candidate in &normalized {
            if candidate.id == updated_current.id {
                self.set_session(updated_current.clone());
            } else if candidate.id == updated_other.id {
                self.set_session(updated_other.clone());
            } else {
                self.set_session(candidate.clone());
            }
        }
        self.persist().await?;
        self.broadcast_session_updated(&updated_current);
        self.broadcast_session_updated(&updated_other);
        Ok(self.sessions_for_repo(&session.repo_root))
    }

    /// Not in the TS: places the session right before or after a sibling, among every session with its parent
    /// whichever checkout started it, so each sidebar sees the same move ([`place_session`]); answers with the
    /// sessions whose order changed.
    pub async fn place_session(
        &self,
        session_id: &str,
        placement: Placement<'_>,
    ) -> Result<Vec<Ordered<SessionRecord>>> {
        let Some(session) = self.get_session(session_id) else {
            return Err(DhError::msg("session does not exist"));
        };
        let siblings: Vec<Ordered<SessionRecord>> = self
            .all_sessions()
            .into_iter()
            .filter(|candidate| parent_of(candidate) == parent_of(&session))
            .collect();
        let (Placement::Before(anchor) | Placement::After(anchor)) = placement;
        if anchor == session_id || !siblings.iter().any(|candidate| candidate.id == anchor) {
            return Err(DhError::msg("the session to place it next to is not a sibling"));
        }
        let now = now_iso();
        let mut changed = Vec::new();
        for (id, order) in place_session(&siblings, session_id, placement) {
            let Some(updated) = self.patch_session(&id, |candidate| {
                assign(candidate, "sidebarOrder");
                candidate.sidebar_order = Some(JsNumber(order));
                assign(candidate, "updatedAt");
                candidate.updated_at.clone_from(&now);
            }) else {
                continue;
            };
            changed.push(updated);
        }
        if changed.is_empty() {
            return Ok(changed);
        }
        self.persist().await?;
        for updated in &changed {
            self.broadcast_session_updated(updated);
        }
        Ok(changed)
    }

    /// TS: InkDaemon.sameRepository (the same path, or the same Git common dir).
    pub async fn same_repository(&self, left: &str, right: &str) -> Result<bool> {
        if left == right {
            return Ok(true);
        }
        let left = find_git_common_dir(left).await?;
        let right = find_git_common_dir(right).await?;
        Ok(left == right)
    }

    /// TS: handleRequest `create`: createSession on the `input` exactly as sent. Its checks of the raw value come in
    /// createSession's order: the input itself (a TypeError reading `program`), `Unsupported agent`, a handoff into a
    /// fork, the title (a TypeError for one that is not text), then [`Daemon::create_session`]'s, where a `taskId`
    /// or `baseBranch` that is not text is refused as TS refuses it.
    ///
    /// The rest is read as [`CreateSessionInput`] holds it: an ID of another type names no session (as in TS), an
    /// unknown `worktreeMode`/`subSessionKind` is none/clean (TS also records the unknown string), a size that is no
    /// number is the default (the worker's), and a `cwd`/`repoRoot` that is not text is refused with Node's
    /// path error (TS fails later, in a path API).
    ///
    /// Not in the TS: `spawned_by`, the authenticated caller whose `deckhand` command asks for it (recorded as
    /// `spawnedBySessionId`; never read from the input). A `role` that is not known is refused.
    pub async fn create_session_request(
        &self,
        input: Option<&Value>,
        spawned_by: Option<String>,
    ) -> Result<Ordered<SessionRecord>> {
        let input = match input {
            None => return Err(DhError::msg("Cannot read properties of undefined (reading 'program')")),
            Some(Value::Null) => return Err(DhError::msg("Cannot read properties of null (reading 'program')")),
            Some(input) => input,
        };
        let field = |key: &str| input.as_object().and_then(|fields| fields.get(key));
        let Some(program) = field("program").and_then(|program| ProgramKey::deserialize(program).ok()) else {
            return Err(DhError::msg("Unsupported agent"));
        };
        let id = |key: &str| match field(key) {
            Some(Value::String(text)) => Some(text.clone()).filter(|text| !text.is_empty()),
            Some(other) if js_truthy(other) => Some(js_string(other)),
            _ => None,
        };
        let text = |key: &str| field(key).and_then(Value::as_str).map(str::to_owned);
        let role = match field("role") {
            None | Some(Value::Null) => None,
            Some(role) => match SessionRole::deserialize(role) {
                Ok(role) => Some(role),
                Err(_) => return Err(DhError::msg(format!("Unknown role {}", js_string(role)))),
            },
        };
        // Not in the TS: a model or effort that is not text is refused, as an unknown role is.
        let launch_text = |key: &str, name: &str| match field(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(other) => Err(DhError::msg(format!(
                "The {name} must be text, not {}",
                js_string(other)
            ))),
        };
        let model = launch_text("model", "model")?;
        let effort = launch_text("effort", "effort")?;
        let handoff_from_session_id = id("handoffFromSessionId");
        let sub_session_kind = field("subSessionKind").and_then(|kind| SubSessionKind::deserialize(kind).ok());
        if handoff_from_session_id.is_some() && field("subSessionKind") == Some(&json!("forked")) {
            return Err(DhError::msg("Handoffs require a clean session"));
        }
        let parent_session_id = id("parentSessionId");
        let has_parent = parent_session_id
            .as_deref()
            .is_some_and(|id| self.get_session(id).is_some());
        let title = match field("title") {
            Some(Value::String(title)) => title.clone(),
            None => return Err(DhError::msg("Cannot read properties of undefined (reading 'trim')")),
            Some(Value::Null) => return Err(DhError::msg("Cannot read properties of null (reading 'trim')")),
            Some(_) if has_parent => return Err(DhError::msg("childTitle.trim is not a function")),
            Some(_) => return Err(DhError::msg("input.title.trim is not a function")),
        };
        let path_text = |key: &str| match field(key) {
            Some(Value::String(path)) => Ok(path.clone()),
            other => Err(DhError::msg(format!(
                "The \"paths[0]\" argument must be of type string. {}",
                node_received(other)
            ))),
        };
        let (cwd, repo_root) = (path_text("cwd")?, path_text("repoRoot")?);
        let size = |key: &str, fallback: i64| {
            field(key)
                .and_then(Value::as_f64)
                .filter(|size| size.is_finite())
                .map_or(fallback, |size| {
                    // Saturating, as the worker clamps it anyway.
                    #[allow(clippy::cast_possible_truncation)]
                    let floored = size.floor() as i64;
                    floored
                })
        };
        // `taskId !== undefined` / `baseBranch !== undefined` with a value that is not text: refused at their checks.
        let checks = CreateChecks {
            task_id_not_text: field("taskId").is_some_and(|task| !task.is_string()),
            base_branch_not_text: field("baseBranch").is_some_and(|branch| !branch.is_string()),
        };
        let input = CreateSessionInput {
            title,
            program,
            cwd,
            repo_root,
            cols: size("cols", DEFAULT_PREVIEW_COLS),
            rows: size("rows", DEFAULT_PREVIEW_ROWS),
            worktree_mode: field("worktreeMode").and_then(|mode| WorktreeMode::deserialize(mode).ok()),
            existing_worktree_path: text("existingWorktreePath"),
            parent_session_id,
            sub_session_kind,
            handoff_from_session_id,
            base_branch: if checks.base_branch_not_text {
                Some(String::new())
            } else {
                text("baseBranch")
            },
            task_id: if checks.task_id_not_text {
                Some(String::new())
            } else {
                text("taskId")
            },
            project_fingerprint: text("projectFingerprint"),
            fork_from_session_id: id("forkFromSessionId"),
            prompt: text("prompt"),
            submit: field("submit").and_then(Value::as_bool),
            stacked: field("stacked").and_then(Value::as_bool),
            role,
            model,
            effort,
        };
        self.create_session_checked(input, checks, spawned_by).await
    }

    /// TS: InkDaemon.createSession: validates (title, parent, fork, task, base branch, handoff), records the session
    /// as starting and finishes it in the background (finishCreateSession, failStartingSession on error).
    pub async fn create_session(&self, input: CreateSessionInput) -> Result<Ordered<SessionRecord>> {
        self.create_session_checked(input, CreateChecks::default(), None).await
    }

    /// Not in the TS: [`Daemon::create_session`] for a session started by `spawned_by` (its `deckhand` command or
    /// plan), which is recorded as `spawnedBySessionId`.
    pub async fn create_session_spawned(
        &self,
        input: CreateSessionInput,
        spawned_by: Option<String>,
    ) -> Result<Ordered<SessionRecord>> {
        self.create_session_checked(input, CreateChecks::default(), spawned_by)
            .await
    }

    /// [`Daemon::create_session`] with what the raw input showed ([`CreateChecks`]) and who started it.
    async fn create_session_checked(
        &self,
        mut input: CreateSessionInput,
        checks: CreateChecks,
        spawned_by: Option<String>,
    ) -> Result<Ordered<SessionRecord>> {
        check_model(input.program, input.model.as_deref(), input.effort.as_deref()).map_err(DhError::msg)?;
        if input.role == Some(SessionRole::Orchestrator) {
            if jsstr::js_trim(&input.title).is_empty() {
                ORCHESTRATOR_TITLE.clone_into(&mut input.title);
            }
            self.check_orchestrator(&input).await?;
        }
        let forked = input.sub_session_kind == Some(SubSessionKind::Forked);
        let handoff_from = input.handoff_from_session_id.clone().filter(|id| !id.is_empty());
        if handoff_from.is_some() && forked {
            return Err(DhError::msg("Handoffs require a clean session"));
        }
        let parent_id = input.parent_session_id.clone().filter(|id| !id.is_empty());
        let parent_session = parent_id.as_deref().and_then(|id| self.get_session(id));
        let fork_from_id = input.fork_from_session_id.clone().filter(|id| !id.is_empty());
        if fork_from_id.is_some() && (!forked || parent_id.is_some()) {
            return Err(DhError::msg(
                "forkFromSessionId applies only to a forked session without a parent",
            ));
        }
        let parent_path = parent_session.as_ref().map(|parent| self.session_path(parent));
        let title = match parent_path.as_deref() {
            Some(parent_path) => sub_session_title(parent_path, &input.title),
            None => jsstr::js_trim(&input.title).to_owned(),
        };
        if title.is_empty() {
            return Err(DhError::msg("title cannot be empty"));
        }
        if jsstr::js_len(&title) > 64 {
            return Err(DhError::msg("title cannot be longer than 64 characters"));
        }
        if parent_id.is_some() {
            let same = match parent_session.as_ref() {
                Some(parent) => self.same_repository(&parent.repo_root, &input.repo_root).await?,
                None => false,
            };
            if !same {
                return Err(DhError::msg("parent session does not exist in this repo"));
            }
        }
        // What a fork copies: its parent's conversation, or (a top-level fork) the conversation of the session it
        // names.
        let fork_source = match (forked, parent_session.as_ref(), fork_from_id.as_deref()) {
            (false, _, _) => None,
            (true, Some(parent), _) => Some(parent.clone()),
            (true, None, None) => return Err(DhError::msg("forked session requires a session to fork")),
            (true, None, Some(source_id)) => {
                let source = self.get_session(source_id);
                let same = match source.as_ref() {
                    Some(source) => self.same_repository(&source.repo_root, &input.repo_root).await?,
                    None => false,
                };
                if !same {
                    return Err(DhError::msg("source session does not exist in this repo"));
                }
                source
            }
        };
        if let Some(source) = fork_source.as_ref() {
            // The messages name a sub-session's parent, or a top-level fork's source.
            let (what, whose, clean) = if parent_session.is_some() {
                ("forked sub-session", "parent", "a clean sub-session")
            } else {
                ("forked session", "source", "a new session")
            };
            let agent = agent_spec(source.program);
            if !agent.forks {
                return Err(DhError::msg(format!("{what}s are not supported for {}", agent.label)));
            }
            if input.program != source.program {
                return Err(DhError::msg(format!("{what} must use the {whose} session program")));
            }
            if source.agent_session_ref.is_none() {
                return Err(DhError::msg(if agent.id_at_launch {
                    format!("{whose} session does not have a resumable agent reference")
                } else {
                    format!(
                        "{} has not reported the {whose}'s conversation ID yet (it comes from the SessionStart hook or the exit hint), so it cannot be forked",
                        agent.label
                    )
                }));
            }
            // Checked here so a fork never fails at agent launch: this agent may reopen the fork in the source's
            // directory.
            if !agent.forks_across_directories
                && (input.worktree_mode.unwrap_or(WorktreeMode::None) != WorktreeMode::None
                    || path::resolve(&input.cwd) != path::resolve(&source.cwd))
            {
                return Err(DhError::msg(format!(
                    "{} forks stay in the {whose}'s worktree; create {clean} to work in another one",
                    agent.label
                )));
            }
        }
        // Sessions are told apart by their whole path, so two children named alike under different parents do not
        // clash.
        let path_title = match parent_path.as_deref() {
            Some(parent_path) => format!("{parent_path} / {title}"),
            None => title.clone(),
        };
        let conflict = self.sessions.borrow().sessions.values().any(|session| {
            session.repo_root == input.repo_root
                && session.status != SessionStatus::Exited
                && self.session_path(session) == path_title
        });
        if conflict {
            return Err(DhError::msg(format!(
                "an active session named \"{path_title}\" already exists in this repo"
            )));
        }

        let command = self.resolve_program_command(input.program).await;
        let session_id = uuid::Uuid::new_v4().to_string();
        let now = now_iso();
        // Not in the TS: below every sibling, whichever checkout started it, so it is last in each sidebar.
        let sibling_orders: Vec<f64> = self
            .all_sessions()
            .iter()
            .filter(|session| parent_of(session) == parent_id.as_deref())
            .map(|session| {
                session
                    .sidebar_order
                    .map(|order| order.0)
                    .filter(|order| order.is_finite())
                    .unwrap_or(0.0)
            })
            .collect();
        let next_sidebar_order = sibling_orders
            .iter()
            .copied()
            .reduce(f64::max)
            .map_or(0.0, |max| max + 1.0);
        let mut start_prompt = None;
        // The line it starts on (any open line nobody is on): its list's key and its ID.
        let mut task_line: Option<(String, String)> = None;
        if let Some(task_id) = input.task_id.as_deref() {
            if checks.task_id_not_text {
                return Err(DhError::msg("That task is no longer in the list"));
            }
            let key = self.tasks_key_for(&input.cwd).await?;
            let list = self.task_list(&key);
            let Some(line) = list.get(task_id) else {
                return Err(DhError::msg("That task is no longer in the list"));
            };
            if line.done {
                return Err(DhError::msg("That task is done; reopen it (space) to work on it"));
            }
            if line.is_taken() {
                return Err(DhError::msg("That task is already being worked on"));
            }
            let brief = self.work_note(WorkNoteKind::Brief, &line.id).text;
            let note = self.work_note(WorkNoteKind::Line, &line.id).text;
            start_prompt = Some(line_prompt(&line.title, &brief, &note)).filter(|prompt| !prompt.is_empty());
            task_line = Some((key, line.id.clone()));
        }
        // Not in the TS: a prompt (blank: none) replaces a task's text; it is sent as the agent's first message unless
        // `submit` is false, when it is typed as the draft a task's text is.
        let mut first_message = None;
        if let Some(prompt) = input.prompt.clone().filter(|prompt| !jsstr::js_trim(prompt).is_empty()) {
            if input.submit == Some(false) {
                start_prompt = Some(prompt);
            } else {
                start_prompt = None;
                first_message = Some(prompt);
            }
        }
        if input.base_branch.is_some()
            && (checks.base_branch_not_text || input.worktree_mode.unwrap_or(WorktreeMode::None) != WorktreeMode::New)
        {
            return Err(DhError::msg("A base branch applies only to a new worktree"));
        }
        // Not in the TS: a plain folder (in no Git repository) has no worktrees; refused here, before it is answered.
        if input.worktree_mode.is_some_and(|mode| mode != WorktreeMode::None) && is_plain_folder(&input.cwd).await {
            return Err(DhError::msg(NO_WORKTREES_IN_A_FOLDER));
        }
        let mut handoff_path = None;
        if let Some(source_id) = handoff_from.as_deref() {
            let source = self.require_session(source_id)?;
            if !self.same_repository(&source.repo_root, &input.repo_root).await? {
                return Err(DhError::msg("Handoff source must be in the same repository"));
            }
            handoff_path = match source.handoff_path.clone() {
                Some(existing) => Some(existing),
                None => Some(self.export_session_handoff(&source, false).await?),
            };
        }
        let launch_id = uuid::Uuid::new_v4().to_string();
        let fork_ref = fork_source.as_ref().and_then(|source| source.agent_session_ref.clone());
        // Not in the TS: a Codex fork launched without a model or effort takes its source's (Codex starts a fork on
        // config.toml's, not the conversation's); Claude and Pi forks keep the parent's model themselves. An effort is
        // the source model's, so it comes along only on that model.
        let codex_source = fork_source.as_ref().filter(|_| input.program == ProgramKey::Codex);
        let model = input
            .model
            .clone()
            .or_else(|| codex_source.and_then(|source| source.model.clone()));
        let effort = input.effort.clone().or_else(|| {
            codex_source
                .filter(|source| source.model == model)
                .and_then(|source| source.effort.clone())
        });
        let record: SessionRecord = serde_json::from_value(json!({
            "id": session_id,
            "launchId": launch_id,
            "title": title,
            "program": input.program,
            "command": command,
            "args": [],
            "cwd": input.cwd,
            "repoRoot": input.repo_root,
            "launchCwd": input.cwd,
            "launchWorktreeRoot": input.cwd,
            "worktree": {"mode": "none"},
            "requestedWorktreeMode": input.worktree_mode.unwrap_or(WorktreeMode::None),
            "handoffPath": handoff_path,
            "startPrompt": start_prompt,
            "firstMessage": first_message,
            "status": SessionStatus::Starting,
            "agentStatus": AgentActivityStatus::Unknown,
            "agentStatusUpdatedAt": now,
            "createdAt": now,
            "updatedAt": now,
            "lastPreview": "",
            "parentSessionId": input.parent_session_id,
            "subSessionKind": input.sub_session_kind,
            "forkedFromSessionId": fork_source.as_ref().map(|source| source.id.clone()),
            "forkedFromAgentSessionRef": fork_ref,
            "sidebarOrder": JsNumber(next_sidebar_order),
            "spawnedBySessionId": spawned_by,
            "role": input.role,
            "model": model,
            "effort": effort,
        }))?;
        let mut keys = vec![
            "id",
            "launchId",
            "title",
            "program",
            "command",
            "args",
            "cwd",
            "repoRoot",
            "launchCwd",
            "launchWorktreeRoot",
            "worktree",
            "requestedWorktreeMode",
            "handoffPath",
        ];
        if record.start_prompt.is_some() {
            keys.push("startPrompt");
        }
        if record.first_message.is_some() {
            keys.push("firstMessage");
        }
        keys.extend([
            "status",
            "agentStatus",
            "agentStatusUpdatedAt",
            "createdAt",
            "updatedAt",
            "lastPreview",
            "parentSessionId",
            "subSessionKind",
            "forkedFromSessionId",
            "forkedFromAgentSessionRef",
            "sidebarOrder",
        ]);
        if record.spawned_by_session_id.is_some() {
            keys.push("spawnedBySessionId");
        }
        if record.role.is_some() {
            keys.push("role");
        }
        if record.model.is_some() {
            keys.push("model");
        }
        if record.effort.is_some() {
            keys.push("effort");
        }
        let base_session = Ordered::with_order(record, literal_order(&keys));

        self.set_session(base_session.clone());
        self.broadcast_session_updated(&base_session);
        // Started on a line: it is on it from now (a removal, should the start fail, unhooks it again).
        if let Some((key, id)) = task_line {
            let op = TaskOp::SessionOn {
                id: id.clone(),
                s: base_session.id.clone(),
            };
            if let Err(error) = self.change_tasks(&key, op).await {
                self.log(&format!("putting {} on line {id} failed: {error}", base_session.id))
                    .await;
            }
        }
        {
            let persisted = self.persist();
            drop(spawn(async move {
                if let Err(error) = persisted.await {
                    eprintln!("failed to persist starting session {error}");
                }
            }));
        }
        self.sessions.borrow_mut().preparing.insert(base_session.id.clone());
        {
            let daemon = self.clone();
            let session_id = base_session.id.clone();
            let launch_id = base_session.launch_id.clone();
            drop(spawn(async move {
                if let Err(error) = daemon.finish_create_session(&session_id, input).await
                    && let Err(failed) = daemon
                        .fail_starting_session(&session_id, &error, launch_id.as_deref())
                        .await
                {
                    daemon.log(&format!("unhandled rejection: {failed}")).await;
                }
                daemon.sessions.borrow_mut().preparing.remove(&session_id);
            }));
        }
        Ok(base_session)
    }

    /// TS: InkDaemon.finishCreateSession: worktree (new or existing), launch plan, worktree incarnation, setup, then
    /// the worker.
    pub async fn finish_create_session(&self, session_id: &str, input: CreateSessionInput) -> Result<()> {
        let Some(starting_session) = self
            .get_session(session_id)
            .filter(|session| session.status == SessionStatus::Starting)
        else {
            return Ok(());
        };

        // A sub-session's worktree, branch and agent are named after its path (`parent / child`).
        let path_names = self.session_path_names(&starting_session);
        let path_title = path_names.join(" / ");
        let launch_cwd = input.cwd.clone();
        // Not in the TS: a plain folder (in no Git repository) is its own launch root, and its sessions run in it.
        let (launch_worktree_root, plain) = match find_repo_root(Some(&launch_cwd)).await {
            Ok(root) => (root, false),
            Err(error) => match plain_folder_root(&launch_cwd).await {
                Some(root) => (root, true),
                None => return Err(error.into()),
            },
        };
        let app_config = load_app_config().await?;
        let config_dir = self.paths.config_dir.to_string_lossy().into_owned();
        let mut session_cwd = launch_cwd.clone();
        let mut worktree = SessionWorktreeRecord::new(SessionWorktreeMode::None);
        let requested_worktree_mode = input.worktree_mode.unwrap_or(WorktreeMode::None);
        // Project configuration only matters for new worktrees (worktree settings + setup), so a malformed
        // deckhand.json never blocks none/existing sessions. The repository config is the main checkout's.
        let mut launch_project: Option<LoadedProject> = None;
        let mut project_error: Option<String> = None;
        let mut stack = None;
        if requested_worktree_mode == WorktreeMode::New {
            match load_project_config(&launch_cwd, None).await {
                Ok(project) => launch_project = Some(project),
                Err(error) => project_error = Some(error.to_string()),
            }
            // Worktree location/links: global defaults, overlaid by the repository override only when trusted.
            // Invalid global defaults are reported by setup below, so they do not block creation here.
            let worktree_settings = resolve_settings(launch_project.as_ref(), &app_config, &config_dir)
                .ok()
                .and_then(|settings| settings.worktree.clone());
            // Not in the TS: a stacked sub-session starts from its parent's branch (stacking.rs).
            stack = self.stack_target(parent_of(&starting_session), &input).await;
            let base_branch = match stack.as_ref() {
                Some(stack) => Some(stack.branch.as_str()),
                None => input.base_branch.as_deref().filter(|base| !base.is_empty()),
            };
            let created = create_worktree_for_session(
                &worktree_title_for_path(&path_names),
                &launch_cwd,
                worktree_settings.as_ref(),
                base_branch,
            )
            .await?;
            // Stacked only when its branch was made here from the parent's: a directory or branch of that name that
            // already existed started somewhere else.
            stack = stack.filter(|stack| {
                created.origin == WorktreeOrigin::Created && created.base_ref.as_deref() == Some(stack.branch.as_str())
            });
            if let Some(links) = created.links.as_ref().filter(|links| !links.notes.is_empty()) {
                self.log(&format!(
                    "worktree links for {}: {}",
                    created.path,
                    links.notes.join("; ")
                ))
                .await;
            }
            session_cwd.clone_from(&created.path);
            worktree = SessionWorktreeRecord::new(if created.origin == WorktreeOrigin::Created {
                SessionWorktreeMode::Managed
            } else {
                SessionWorktreeMode::Attached
            });
            worktree.path = Some(created.path.clone());
            worktree.branch = Some(created.branch.clone());
            worktree.head = Some(created.head.clone());
            worktree.is_main = Some(created.is_main);
            worktree.origin = Some(created.origin);
            worktree.creator = Some(created.creator);
            worktree.name = Some(created.name.clone());
            worktree.links.clone_from(&created.links);
            // The base the new branch actually started from (branchFrom), so cleanup and create-pr --base compare
            // against it.
            worktree.base_ref.clone_from(&created.base_ref);
        } else if requested_worktree_mode == WorktreeMode::Existing {
            let Some(selected_path) = input
                .existing_worktree_path
                .clone()
                .filter(|selected| !selected.is_empty())
            else {
                return Err(DhError::msg("existing worktree path is required"));
            };
            let worktrees = list_worktrees(&launch_cwd).await?;
            let Some(selected) = worktrees.into_iter().find(|item| item.path == selected_path) else {
                return Err(DhError::msg(format!(
                    "selected path is not a git worktree: {selected_path}"
                )));
            };
            session_cwd.clone_from(&selected.path);
            worktree = SessionWorktreeRecord::new(SessionWorktreeMode::Attached);
            worktree.path = Some(selected.path.clone());
            worktree.branch = Some(selected.branch.clone());
            worktree.head = Some(selected.head.clone());
            worktree.is_main = Some(selected.is_main);
            worktree.origin = Some(WorktreeOrigin::Selected);
            worktree.creator = Some(WorktreeCreator::Picker);
            worktree.name = Some(if selected.branch.is_empty() {
                selected.path.rsplit('/').next().unwrap_or_default().to_owned()
            } else {
                selected.branch.clone()
            });
        }

        let program = starting_session.program;
        let agent_name = build_deckhand_agent_name(&path_title, session_id, None);
        // A fork copies the parent's conversation as saved when the child launches (a turn in progress is not
        // included).
        let fork_from = match starting_session.sub_session_kind {
            Some(SubSessionKind::Forked) => starting_session.forked_from_agent_session_ref.clone(),
            _ => None,
        };
        let agent_session_ref = starting_session
            .agent_session_ref
            .clone()
            .or_else(|| new_agent_ref(program));
        let plan = match fork_from {
            Some(parent) => LaunchPlan::Fork {
                parent,
                reference: agent_session_ref.clone(),
                name: agent_name,
            },
            None => LaunchPlan::New {
                reference: agent_session_ref.clone(),
                name: agent_name,
            },
        };
        let base_ref = match worktree.base_ref.clone() {
            Some(base_ref) => Some(base_ref),
            // A plain folder has no branch or commit to start from.
            None if plain => None,
            None => {
                let branch = current_branch(&launch_worktree_root).await?;
                Some(if branch.is_empty() {
                    head_sha(&launch_worktree_root).await?
                } else {
                    branch
                })
            }
        };
        // The linked worktree the session runs in shares its markers with every session there: its own, or for a
        // session without one (e.g. a sub-session) the linked worktree it was launched in. The main checkout has none.
        let linked_root = match own_worktree_path(Some(&worktree)) {
            Some(root) => Some(root),
            None if !plain
                && requested_worktree_mode == WorktreeMode::None
                && is_linked_worktree_root(&launch_worktree_root).await =>
            {
                Some(launch_worktree_root.clone())
            }
            None => None,
        };
        let mut prepared_session = starting_session.clone();
        assign(&mut prepared_session, "cwd");
        prepared_session.cwd.clone_from(&session_cwd);
        assign(&mut prepared_session, "args");
        prepared_session.args = Some(launch_args(program, &plan));
        assign(&mut prepared_session, "agentSessionRef");
        prepared_session.agent_session_ref.clone_from(&agent_session_ref);
        assign(&mut prepared_session, "launchWorktreeRoot");
        prepared_session.launch_worktree_root = Some(launch_worktree_root.clone());
        assign(&mut prepared_session, "worktree");
        prepared_session.worktree = Some({
            let mut prepared = worktree.clone();
            prepared.base_ref = base_ref;
            prepared
        });
        assign(&mut prepared_session, "updatedAt");
        prepared_session.updated_at = now_iso();
        // Where the worktree's branch started (merge detection needs a commit beyond it): its creation in the reflog,
        // else HEAD now.
        let base_sha = match linked_root.as_deref() {
            None => None,
            Some(root) => {
                let linked_branch = if worktree.mode == SessionWorktreeMode::None {
                    current_branch(root).await.ok()
                } else {
                    worktree.branch.clone()
                };
                let mut found = None;
                if let Some(branch) = linked_branch.filter(|branch| !branch.is_empty()) {
                    found = branch_creation_commit(root, &branch)
                        .await
                        .filter(|sha| !sha.is_empty());
                }
                if found.is_none() && worktree.mode != SessionWorktreeMode::None {
                    found = worktree.head.clone().filter(|head| !head.is_empty());
                }
                if found.is_none() {
                    found = head_sha(root).await.ok().filter(|sha| !sha.is_empty());
                }
                found
            }
        };
        let current = self.get_session(session_id);
        let cancelled = current
            .as_ref()
            .is_none_or(|current| current.status != SessionStatus::Starting);
        if cancelled && !(current.is_some() && truthy(worktree.path.as_deref())) {
            return Ok(());
        }
        // No await from joining the incarnation until the session that references it is set.
        let joined = linked_root.as_deref().map(|root| {
            self.join_worktree(
                root,
                worktree.origin == Some(WorktreeOrigin::Created),
                base_sha.clone(),
                stack.clone(),
            )
        });
        if let Some(joined) = joined.as_ref()
            && let Some(prepared) = prepared_session.worktree.as_mut()
        {
            prepared.id = Some(joined.id.clone());
        }
        match current {
            Some(mut current) if cancelled => {
                assign(&mut current, "cwd");
                current.cwd.clone_from(&session_cwd);
                assign(&mut current, "launchWorktreeRoot");
                current.launch_worktree_root = Some(launch_worktree_root.clone());
                assign(&mut current, "worktree");
                current.worktree.clone_from(&prepared_session.worktree);
                assign(&mut current, "updatedAt");
                current.updated_at = now_iso();
                self.save_session(current).await?;
            }
            _ => {
                self.set_session(prepared_session.clone());
                self.broadcast_session_updated(&prepared_session);
                self.sessions.borrow_mut().preparing.remove(session_id);
            }
        }
        if let Some(superseded) = joined.as_ref().and_then(|joined| joined.superseded.clone()) {
            self.save_worktree_record(superseded).await?;
        }
        if cancelled {
            return Ok(());
        }

        // Setup uses the configuration that was reviewed for this launch (the same bytes whose trust placed the
        // worktree): global defaults, overlaid by the repository override only when trusted.
        if worktree.origin == Some(WorktreeOrigin::Created) {
            let resolved = match project_error.as_deref() {
                Some(problem) => Err(DhError::msg(format!(
                    "{problem}. Fix it with C, then press s to retry setup"
                ))),
                None => resolve_setup_command(
                    launch_project.as_ref(),
                    &app_config,
                    input.project_fingerprint.as_deref(),
                    &config_dir,
                ),
            };
            let setup_command = match resolved {
                Ok(command) => command,
                Err(error) => {
                    // Unreadable or unreviewed config: setup is owed once it is fixed or reviewed.
                    let command = launch_project
                        .as_ref()
                        .and_then(|project| project.config.setup_command.clone())
                        .unwrap_or_else(|| "configuration".to_owned());
                    let output = error.to_string();
                    self.patch_session(session_id, move |session| {
                        assign(session, "setup");
                        session.setup = Some(SessionSetup {
                            command,
                            state: SetupState::Failed,
                            output,
                            exit_code: None,
                            extra: IndexMap::new(),
                        });
                    });
                    return Err(DhError::msg(format!("Worktree retained: {error}")));
                }
            };
            if let Some(setup_command) = setup_command.filter(|command| !command.is_empty()) {
                // Recorded before anything can fail or be cancelled, so a restart knows setup is still owed.
                let mut pending = self.require_session(session_id)?;
                assign(&mut pending, "setup");
                pending.setup = Some(SessionSetup {
                    command: setup_command.clone(),
                    state: SetupState::Pending,
                    output: String::new(),
                    exit_code: None,
                    extra: IndexMap::new(),
                });
                self.save_session(pending).await?;
                self.run_setup(session_id, &setup_command).await?;
            }
        }
        self.assert_current_launch(session_id, starting_session.launch_id.as_deref())?;
        let mut args = prepared_session.args.clone().unwrap_or_default();
        args.extend(
            integration_args(
                prepared_session.program,
                &prepared_session.command,
                hooks_enabled(app_config.agent_hooks, prepared_session.program),
                app_config.claude_scroll_override != Some(false),
            )
            .await?,
        );
        args.extend(
            agy_launch_args(
                prepared_session.program,
                &prepared_session.command,
                &prepared_session.cwd,
                app_config.allow_deckhand_commands != Some(false),
            )
            .await,
        );
        // Before the first message: a prompt flag must not take a model flag as its text.
        args.extend(self.session_args(&prepared_session, &plan, &app_config).await);
        args.extend(self.first_message_args(&prepared_session, &plan, true));
        prepared_session.args = Some(args.clone());
        let mut launch_session = self.require_session(session_id)?;
        assign(&mut launch_session, "args");
        launch_session.args = Some(args);
        assign(&mut launch_session, "handoffPath");
        launch_session.handoff_path.clone_from(&prepared_session.handoff_path);
        self.set_session(launch_session.clone());
        let running_session = self
            .start_worker(
                launch_session.clone(),
                input.cols,
                input.rows,
                app_config.claude_scroll_override != Some(false),
            )
            .await?;
        // Started from a task: its text waits to be typed into the agent's input (typeDraft), never sent. Registered
        // before the session is announced as running, so input typed right away always drops it.
        let worker = self.launch.borrow().workers.get(session_id).cloned();
        if let (Some(worker), Some(text)) = (
            worker,
            launch_session.start_prompt.clone().filter(|prompt| !prompt.is_empty()),
        ) {
            let daemon = self.downgrade();
            let id = session_id.to_owned();
            let timer = Timer::after(DRAFT_WAIT, move || {
                if let Some(daemon) = daemon.upgrade() {
                    daemon.drop_draft(&id, Some("the agent did not settle at its input in time"), true);
                }
            });
            *worker.draft.borrow_mut() = Some(Draft {
                text,
                timer,
                settle: None,
            });
        }
        let mut running = spread(&running_session, &self.require_session(session_id)?)?;
        assign(&mut running, "status");
        running.status = SessionStatus::Running;
        assign(&mut running, "pid");
        running.pid = running_session.pid;
        self.save_session(running).await?;
        Ok(())
    }

    /// TS: InkDaemon.failStartingSession: a session still starting (with this launch) exits as failed
    /// (`Failed to start session: <message>`).
    pub async fn fail_starting_session(
        &self,
        session_id: &str,
        error: &DhError,
        launch_id: Option<&str>,
    ) -> Result<()> {
        let Some(mut session) = self.get_session(session_id) else {
            return Ok(());
        };
        if session.status != SessionStatus::Starting
            || launch_id
                .is_some_and(|launch_id| !launch_id.is_empty() && session.launch_id.as_deref() != Some(launch_id))
        {
            return Ok(());
        }
        let setup_output = session
            .setup
            .as_ref()
            .map(|setup| setup.output.clone())
            .filter(|output| !output.is_empty())
            .map(|output| format!("\n{output}"))
            .unwrap_or_default();
        assign(&mut session, "status");
        session.status = SessionStatus::Exited;
        assign(&mut session, "updatedAt");
        session.updated_at = now_iso();
        assign(&mut session, "pid");
        session.pid = None;
        assign(&mut session, "exitCode");
        session.exit_code = Some(None);
        assign(&mut session, "exitSignal");
        session.exit_signal = Some(None);
        assign(&mut session, "lastPreview");
        session.last_preview = Some(format!("{START_FAILURE}{error}{setup_output}"));
        self.finish_codex_profile(session_id);
        assign(&mut session, "exitReason");
        session.exit_reason = Some(ExitReason::Failed);
        self.save_session(session).await?;
        Ok(())
    }

    /// Not in the TS: the conversation an Antigravity session resumes when it exited without naming one (the daemon
    /// was gone when agy printed its exit hint: `deckhand restart`, a crash). agy's own `last_conversations.json`
    /// entry for the session's directory ([`deckhand_sys::antigravity`]), used only when that conversation was written
    /// during the session's last launch (`agentStartedAt`), no other Antigravity session shares that directory (their
    /// entries overwrite each other) and no other session holds that ID. Otherwise, or
    /// when there is none, the session stays without one and `s` refuses as before.
    async fn antigravity_conversation(
        &self,
        session: Ordered<SessionRecord>,
        mode: RestartMode,
        never_started: bool,
    ) -> Ordered<SessionRecord> {
        if session.program != ProgramKey::Agy
            || mode != RestartMode::Resume
            || never_started
            || session.agent_session_ref.is_some()
            || session.cwd.is_empty()
        {
            return session;
        }
        let (shared, held) = {
            let sessions = self.sessions.borrow();
            let others = || sessions.sessions.values().filter(|other| other.id != session.id);
            let directory = path::resolve(&session.cwd);
            let shared =
                others().any(|other| other.program == ProgramKey::Agy && path::resolve(&other.cwd) == directory);
            let held: HashSet<String> = others()
                .filter_map(|other| other.agent_session_ref.as_ref())
                .map(|reference| reference.value.clone())
                .collect();
            (shared, held)
        };
        if shared {
            self.log_soon(format!(
                "{}: another Antigravity session shares its directory, so its last conversation there is not taken",
                session.id
            ));
            return session;
        }
        // The launch whose exit was missed (set at every launch): its conversation was written after it started.
        let Some(since) = session
            .agent_started_at
            .as_deref()
            .and_then(date::parse)
            .and_then(|ms| u64::try_from(ms).ok())
            .map(|ms| std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms))
        else {
            return session;
        };
        let data_dir = deckhand_sys::antigravity::app_data_dir();
        match deckhand_sys::antigravity::last_conversation(&data_dir, &session.cwd, since).await {
            Some(id) if !held.contains(&id) => {
                self.log_soon(format!(
                    "{} resumes Antigravity conversation {id}, the last one in its directory",
                    session.id
                ));
                let mut session = session;
                assign(&mut session, "agentSessionRef");
                session.agent_session_ref = Some(AgentSessionRef {
                    provider: ProgramKey::Agy,
                    kind: AgentSessionRefKind::Id,
                    value: id,
                    extra: Default::default(),
                });
                session
            }
            _ => session,
        }
    }

    /// TS: InkDaemon.restartSession: `s` resumes (or re-forks), `S` starts fresh; retries owed setup first.
    ///
    /// `mode` is `None` for a mode the client sent that is neither: TS then tests `mode === 'resume'` and
    /// `mode === 'fresh'` false alike (relaunched as a resume, without reading the exit hint or the continuation).
    pub async fn restart_session(
        &self,
        session_id: &str,
        cols: i64,
        rows: i64,
        mode: Option<RestartMode>,
        project_fingerprint: Option<String>,
    ) -> Result<Ordered<SessionRecord>> {
        let Some(existing) = self.get_session(session_id) else {
            return Err(DhError::msg("session does not exist"));
        };
        if self.sessions.borrow().preparing.contains(session_id) {
            return Err(DhError::msg(
                "Worktree preparation is still finishing; wait before retrying",
            ));
        }
        let has_worker = self.launch.borrow().workers.contains_key(session_id);
        if has_worker || existing.status != SessionStatus::Exited {
            return Err(DhError::msg("session is already running"));
        }
        if existing
            .worktree
            .as_ref()
            .is_some_and(|worktree| truthy(worktree.deleted_at.as_deref()))
        {
            return Err(DhError::msg("cannot restart session because its worktree was deleted"));
        }
        // Started again: no longer offered for resuming, even when it cannot start after all (that error is said).
        self.stop_offering(session_id);

        let now = now_iso();
        let fresh = mode == Some(RestartMode::Fresh);
        let parsed_agent_session_ref = match existing.last_preview.as_deref() {
            Some(preview) if mode == Some(RestartMode::Resume) && !preview.is_empty() => {
                read_agent_exit(&existing, preview).agent_session_ref
            }
            _ => None,
        };
        let never_started = truthy(existing.launch_id.as_deref()) && !truthy(existing.agent_started_at.as_deref());
        let source = match parsed_agent_session_ref {
            Some(reference) => {
                let mut source = existing.clone();
                assign(&mut source, "agentSessionRef");
                source.agent_session_ref = Some(reference);
                source
            }
            None => existing.clone(),
        };
        // continuedConversation only follows a resume (`mode !== 'resume'` returns the source).
        let restart_source = self
            .continued_conversation(source, mode.unwrap_or(RestartMode::Fresh), never_started)
            .await;
        let restart_source = self
            .antigravity_conversation(restart_source, mode.unwrap_or(RestartMode::Fresh), never_started)
            .await;
        if never_started
            && existing
                .requested_worktree_mode
                .is_some_and(|requested| requested != WorktreeMode::None)
            && !existing
                .worktree
                .as_ref()
                .is_some_and(|worktree| truthy(worktree.path.as_deref()))
        {
            return Err(DhError::msg(
                "Worktree preparation did not complete. Create a new session to retry instead of launching in the original checkout.",
            ));
        }
        let agent = agent_spec(existing.program);
        let suffix = fresh.then(|| format!("fresh-{}", base36(date::now_ms())));
        let agent_name = build_deckhand_agent_name(&self.session_path(&existing), &existing.id, suffix.as_deref());
        // s resumes the session's own conversation; a fork without one forks its parent again (new child ID); S
        // starts fresh.
        let relaunch_mode = if fresh { RestartMode::Fresh } else { RestartMode::Resume };
        let Some(plan) = relaunch_plan(&restart_source, relaunch_mode, never_started, &agent_name) else {
            // Antigravity has no hooks yet: only its exit hint names the conversation.
            let hooks = if agent.id_at_launch || existing.program == ProgramKey::Agy {
                String::new()
            } else {
                format!(", or enable trusted {} hooks before starting new sessions", agent.label)
            };
            return Err(DhError::msg(format!(
                "{} conversation ID is unknown. Use S for a fresh session{hooks}.",
                agent.label
            )));
        };
        let missing_conversation = agent
            .missing_conversation(existing.last_preview.as_deref().unwrap_or(""))
            .filter(|missing| !missing.is_empty());
        if let (LaunchPlan::Resume { reference }, Some(missing)) = (&plan, missing_conversation.as_deref())
            && missing == reference.value
        {
            return Err(DhError::msg(format!(
                "{} has no saved conversation {missing}. Use S for a fresh session.",
                agent.label
            )));
        }
        // The agent is looked up on PATH again: the path stored at its first launch may be gone (reinstalled or
        // moved), and launching it would fail at once without a word.
        let command = self.resolve_program_command(existing.program).await;
        if !command.contains('/') {
            return Err(DhError::msg(format!(
                "{} ({}) is not installed or not on PATH; install it (deckhand setup) and press s again",
                agent.label, existing.program
            )));
        }
        let mut starting = restart_source;
        starting.extra.shift_remove(RESUME_FAILURE_OFFERED);
        assign(&mut starting, "command");
        starting.command = command;
        assign(&mut starting, "launchId");
        starting.launch_id = Some(uuid::Uuid::new_v4().to_string());
        assign(&mut starting, "agentStartedAt");
        starting.agent_started_at = if fresh { None } else { existing.agent_started_at.clone() };
        assign(&mut starting, "archivedAt");
        starting.archived_at = None;
        // A restart is not activity: `s` and a restart keep what the session showed (an unread reply, when it went
        // idle) until something of the new launch replaces it; `S` starts a new conversation, with nothing to carry.
        assign(&mut starting, "attention");
        if fresh {
            starting.attention = None;
        } else {
            carry_over(&mut starting);
        }
        assign(&mut starting, "exitReason");
        starting.exit_reason = None;
        assign(&mut starting, "cleanupError");
        starting.cleanup_error = None;
        assign(&mut starting, "args");
        starting.args = Some(launch_args(existing.program, &plan));
        assign(&mut starting, "agentSessionRef");
        starting.agent_session_ref = plan_ref(&plan);
        // A fresh conversation is no longer a copy of the parent's, so s never forks the parent for it.
        if fresh {
            assign(&mut starting, "forkedFromAgentSessionRef");
            starting.forked_from_agent_session_ref = None;
        }
        assign(&mut starting, "status");
        starting.status = SessionStatus::Starting;
        assign(&mut starting, "agentStatus");
        starting.agent_status = Some(AgentActivityStatus::Unknown);
        assign(&mut starting, "agentStatusUpdatedAt");
        starting.agent_status_updated_at = Some(now.clone());
        assign(&mut starting, "updatedAt");
        starting.updated_at = now;
        assign(&mut starting, "pid");
        starting.pid = None;
        assign(&mut starting, "exitCode");
        starting.exit_code = None;
        assign(&mut starting, "exitSignal");
        starting.exit_signal = None;
        assign(&mut starting, "lastPreview");
        starting.last_preview = Some(String::new());
        self.save_session(starting.clone()).await?;

        let launch_id = starting.launch_id.clone();
        let attempt: Result<Ordered<SessionRecord>> = async {
            let config = load_app_config().await?;
            // Setup that never completed (pending, failed, untrusted, cancelled) is retried against the repository's
            // current effective configuration. Plain restarts never read deckhand.json.
            if existing
                .setup
                .as_ref()
                .is_some_and(|setup| setup.state != SetupState::Complete)
            {
                let project = load_project_config(&existing.cwd, None).await?;
                let config_dir = self.paths.config_dir.to_string_lossy().into_owned();
                let setup_command =
                    resolve_setup_command(Some(&project), &config, project_fingerprint.as_deref(), &config_dir)?;
                match setup_command.filter(|command| !command.is_empty()) {
                    None => {
                        self.patch_session(session_id, |session| {
                            assign(session, "setup");
                            session.setup = None;
                        });
                    }
                    Some(command) => self.run_setup(session_id, &command).await?,
                }
            }
            self.assert_current_launch(session_id, launch_id.as_deref())?;
            let mut args = starting.args.clone().unwrap_or_default();
            args.extend(
                integration_args(
                    starting.program,
                    &starting.command,
                    hooks_enabled(config.agent_hooks, starting.program),
                    config.claude_scroll_override != Some(false),
                )
                .await?,
            );
            args.extend(
                agy_launch_args(
                    starting.program,
                    &starting.command,
                    &starting.cwd,
                    config.allow_deckhand_commands != Some(false),
                )
                .await,
            );
            args.extend(self.session_args(&starting, &plan, &config).await);
            args.extend(self.first_message_args(&starting, &plan, never_started));
            starting.args = Some(args.clone());
            prepare_agent_session_ref(starting.agent_session_ref.as_ref()).await?;
            let mut launch = self.require_session(session_id)?;
            assign(&mut launch, "args");
            launch.args = Some(args);
            let running_session = self
                .start_worker(launch, cols, rows, config.claude_scroll_override != Some(false))
                .await?;
            let mut running = spread(&running_session, &self.require_session(session_id)?)?;
            assign(&mut running, "status");
            running.status = SessionStatus::Running;
            assign(&mut running, "pid");
            running.pid = running_session.pid;
            self.save_session(running).await
        }
        .await;
        match attempt {
            Ok(running) => Ok(running),
            Err(error) => {
                let still_starting = self
                    .get_session(session_id)
                    .is_some_and(|session| session.status == SessionStatus::Starting);
                if still_starting {
                    self.fail_starting_session(session_id, &error, launch_id.as_deref())
                        .await?;
                }
                Err(error)
            }
        }
    }

    /// Not in the TS: `restart-sessions`: resumes each session, as `s` does, stopping a running one first (as `x` does,
    /// and waiting for it to exit), so a running agent picks up its newly installed version and an interrupted one comes
    /// back. At most [`RESTART_AT_ONCE`] boot at a time: the next one starts as soon as one of them has settled (see
    /// [`Daemon::wait_until_settled`]), so dozens of agents never load at once. One that cannot be stopped or resumed
    /// does not hold up the others: each outcome, in the order asked, says why.
    pub async fn restart_sessions(&self, session_ids: &[String], cols: i64, rows: i64) -> Vec<SessionRestartOutcome> {
        // No longer offered from now, not from each one's turn: a window opened while they queue does not offer them.
        for session_id in session_ids {
            self.stop_offering(session_id);
        }
        let restarts = session_ids.iter().enumerate().map(|(index, session_id)| async move {
            self.sessions.borrow_mut().restarting.insert(session_id.clone());
            let result = async {
                self.stop_and_wait(session_id).await?;
                self.restart_session(session_id, cols, rows, Some(RestartMode::Resume), None)
                    .await
            }
            .await;
            self.sessions.borrow_mut().restarting.remove(session_id);
            if result.is_ok() {
                self.wait_until_settled(session_id, RESTART_SETTLE_WAIT).await;
            }
            let outcome = SessionRestartOutcome {
                session_id: session_id.clone(),
                error: result.err().map(|error| error.message().to_owned()),
            };
            (index, outcome)
        });
        // Unordered: a slow one keeps its own place busy, not the next ones'.
        let mut outcomes: Vec<(usize, SessionRestartOutcome)> = futures::stream::iter(restarts)
            .buffer_unordered(RESTART_AT_ONCE)
            .collect()
            .await;
        outcomes.sort_by_key(|(index, _)| *index);
        outcomes.into_iter().map(|(_, outcome)| outcome).collect()
    }

    /// Waits, at most `wait`, until a session just started has booted: its screen settled (activity idle; a restart
    /// sets it unknown), it waits on you (a prompt such as folder trust), or it is gone or exited.
    async fn wait_until_settled(&self, session_id: &str, wait: Duration) {
        let deadline = tokio::time::Instant::now() + wait;
        while tokio::time::Instant::now() < deadline {
            let Some(session) = self.get_session(session_id) else {
                return;
            };
            let asks = session
                .attention
                .as_ref()
                .is_some_and(|attention| attention.state == AttentionState::NeedsInput);
            if session.status == SessionStatus::Exited
                || session.agent_status == Some(AgentActivityStatus::Idle)
                || asks
            {
                return;
            }
            tokio::time::sleep(STOP_POLL).await;
        }
    }

    /// Stops a session that is live (as `x` does) and waits until it has exited; an exited one is left as it is.
    async fn stop_and_wait(&self, session_id: &str) -> Result<()> {
        let session = self.require_session(session_id)?;
        if session.status == SessionStatus::Exited {
            return Ok(());
        }
        if let Err(error) = self.kill_session(session_id, KillOptions::default()).await
            && !error.message().contains("not running")
        {
            return Err(error);
        }
        let deadline = tokio::time::Instant::now() + STOP_FOR_DELETE;
        loop {
            match self.get_session(session_id) {
                None => return Err(DhError::msg("session does not exist")),
                Some(session) if session.status == SessionStatus::Exited => return Ok(()),
                Some(_) => {}
            }
            if tokio::time::Instant::now() > deadline {
                return Err(DhError::msg("it did not stop"));
            }
            tokio::time::sleep(STOP_POLL).await;
        }
    }

    /// At startup only: offer each failed launch once, without replacing its exit reason or error.
    pub(crate) fn offer_failed_resumes(&self) {
        let SessionsState {
            sessions, interrupted, ..
        } = &mut *self.sessions.borrow_mut();
        for session in sessions.values_mut().filter(|session| failed_resume(session)) {
            let activity = live_activity(session);
            interrupted.insert(session.id.clone(), activity);
            session.interrupted_while = Some(activity);
            session
                .extra
                .insert(RESUME_FAILURE_OFFERED.to_owned(), Value::Bool(true));
        }
    }

    /// Not in the TS: `dismiss-interrupted`: these sessions are no longer offered for resuming (each stays exited,
    /// and `s` still resumes it).
    pub fn dismiss_interrupted(&self, session_ids: &[String]) {
        for session_id in session_ids {
            self.stop_offering(session_id);
        }
    }

    /// No longer offers `session_id` for resuming: drops it from the daemon's map and projects the held record again,
    /// so the session list (what a UI offers from) agrees with the map. Also when only the record still shows it.
    fn stop_offering(&self, session_id: &str) {
        let removed = self.sessions.borrow_mut().interrupted.remove(session_id).is_some();
        let Some(session) = self.get_session(session_id) else {
            return;
        };
        if removed || session.interrupted_while.is_some() {
            self.set_session(session);
            if let Some(session) = self.get_session(session_id) {
                self.broadcast_session_updated(&session);
            }
        }
    }

    /// TS: InkDaemon.killSession: checks the cleanup a delete asks for, marks the worker's exit plan and asks it to
    /// kill the agent (`session is not running`).
    pub async fn kill_session(&self, session_id: &str, options: KillOptions) -> Result<()> {
        let delete_on_exit = options.delete_worktree || options.delete_branch;
        let assert_running = || -> Result<(Ordered<SessionRecord>, Rc<WorkerRuntime>)> {
            let current = self.require_session(session_id)?;
            let worker = self.launch.borrow().workers.get(session_id).cloned();
            match worker {
                Some(worker) if !worker.channel.is_exited() && current.status != SessionStatus::Exited => {
                    Ok((current, worker))
                }
                _ => Err(DhError::msg("session is not running")),
            }
        };
        assert_running()?;
        if delete_on_exit {
            self.assert_cleanup_allowed(session_id, options.delete_branch, options.allow_data_loss)
                .await?;
        }
        // Re-read after the slow cleanup checks: the session may have exited or been edited meanwhile.
        let (mut current, worker) = assert_running()?;
        worker.allow_data_loss.set(options.allow_data_loss);
        worker.delete_worktree_on_exit.set(delete_on_exit);
        worker.delete_branch_on_exit.set(options.delete_branch);
        assign(&mut current, "exitReason");
        current.exit_reason = Some(ExitReason::Stopped);
        assign(&mut current, "cleanupError");
        current.cleanup_error = None;
        self.set_session(current);
        let _: Value = self
            .send_worker_request(session_id, payload(json!({"type": "kill", "force": options.force})))
            .await?;
        Ok(())
    }

    /// TS: InkDaemon.removeSession (`session does not exist`, `kill the session before removing it`): forgets it, its
    /// note, its worktree record when it was the last, abandons its tasks and retires an orphaned workspace.
    pub async fn remove_session(&self, session_id: &str) -> Result<()> {
        let Some(existing) = self.get_session(session_id) else {
            return Err(DhError::msg("session does not exist"));
        };
        let has_worker = self.launch.borrow().workers.contains_key(session_id);
        if has_worker || existing.status == SessionStatus::Running {
            return Err(DhError::msg("kill the session before removing it"));
        }
        let slot_prefix = format!("{session_id}\0");
        self.changes
            .borrow_mut()
            .summaries
            .retain(|slot, _| !slot.starts_with(&slot_prefix));
        let workspace = self.workspace_key_of(&existing);
        // Its notes go to the trash labelled with its path (`parent / child`).
        let path_title = self.session_path(&existing);
        // Not in the TS: a sub-session's title holds only its own name, so each child takes its path now (`parent /
        // child`, as older versions saved it) and keeps naming its parent once it is gone. Deeper sessions' paths go
        // through their parents, so they need nothing.
        let orphaned: Vec<Ordered<SessionRecord>> = self
            .sessions
            .borrow()
            .sessions
            .values()
            .filter(|session| session.id != session_id && session.parent_session_id.as_deref() == Some(session_id))
            .map(|child| {
                let mut child = child.clone();
                child.title = self.session_path(&child);
                child
            })
            .collect();
        // Not in the TS: messages still held for it (after a daemon restart) are dropped, their senders told.
        self.messages_on_exit(session_id);
        self.plans_on_exit(session_id, true).await;
        // Not in the TS: gone since its agent exited, unless its launch was cancelled midway.
        self.finish_codex_profile(session_id);
        self.sessions.borrow_mut().sessions.shift_remove(session_id);
        for child in orphaned {
            self.set_session(child.clone());
            self.broadcast_session_updated(&child);
        }
        // A worktree record lives as long as a session references it.
        let worktree_id = existing
            .worktree
            .as_ref()
            .and_then(|worktree| worktree.id.clone())
            .filter(|id| !id.is_empty());
        let dropped = worktree_id.filter(|id| {
            !self
                .sessions
                .borrow()
                .sessions
                .values()
                .any(|session| session.worktree.as_ref().and_then(|worktree| worktree.id.as_ref()) == Some(id))
        });
        if let Some(dropped) = dropped.as_deref() {
            self.worktrees.borrow_mut().records.shift_remove(dropped);
        }
        self.persist().await?;
        // A session's note goes with it (to the trash when it has text).
        let session_note = NoteId {
            kind: NoteKind::Session,
            id: session_id.to_owned(),
        };
        if let Err(error) = self.notes().remove(&session_note, Some(&path_title)).await {
            self.log(&format!("removing notes of {session_id} failed: {error}"))
                .await;
        }
        // Its line stays where it is, with nobody on it (marked tried in its branch when it was left open).
        self.release_session_line(&existing).await;
        self.broadcast_session_removed(&existing);
        self.sync_change_watches();
        // Workspace panes outlive agents but not their workspace's sessions: with the last one gone, nothing could
        // show or stop them (a shell never exits on its own).
        if let Some(workspace) = workspace {
            let still_used = self
                .all_sessions()
                .iter()
                .any(|session| self.workspace_key_of(session).as_deref() == Some(workspace.as_str()));
            if !still_used {
                let daemon = self.clone();
                drop(spawn(async move {
                    if let Err(error) = daemon.retire_workspace(&workspace).await {
                        daemon
                            .log(&format!("stopping workspace {workspace} failed: {error}"))
                            .await;
                    }
                }));
            }
        }
        Ok(())
    }

    /// TS: InkDaemon.exportSessionHandoff: Git context (bounded, fail-soft; none for a deleted worktree) and the
    /// line it is on, written by sessionFeatures.ts exportHandoff; answers the file path.
    pub async fn export_session_handoff(&self, session: &SessionRecord, include_output: bool) -> Result<String> {
        let worktree = session.worktree.as_ref();
        let git_context = if worktree.is_some_and(|worktree| truthy(worktree.deleted_at.as_deref())) {
            None
        } else {
            get_handoff_git_context(&session.cwd, worktree.and_then(|worktree| worktree.base_ref.as_deref())).await
        };
        // The line it is on: its title and steps, its brief and its note (the session's own note is on the record).
        let task = self.handoff_task(session);
        // Its `Task:` line names the session by its path (`parent / child`).
        let mut named = session.clone();
        named.title = self.session_path(session);
        let file = export_handoff(&named, include_output, git_context.as_ref(), task.as_ref()).await?;
        Ok(file.to_string_lossy().into_owned())
    }

    /// TS: handleRequest `list`: every session in sidebar order.
    pub fn handle_list(&self) -> Result<Vec<Ordered<SessionRecord>>> {
        let sessions = self.all_sessions();
        Ok(sort_sessions_for_sidebar(&sessions).into_iter().cloned().collect())
    }

    /// TS: handleRequest `set-session-done`: sets or clears `doneAt`, then ticks or reopens the linked tasks.
    ///
    /// Independent of merged (worktree) and archived: any session, sub-sessions in a worktree included.
    pub async fn handle_set_session_done(&self, request: &SetSessionDone) -> Result<Ordered<SessionRecord>> {
        let mut session = self.require_session(&request.session_id)?;
        let done_at = if request.done {
            Some(session.done_at.clone().unwrap_or_else(now_iso))
        } else {
            None
        };
        assign(&mut session, "doneAt");
        session.done_at = done_at;
        assign(&mut session, "updatedAt");
        session.updated_at = now_iso();
        let saved = self.save_session(session).await?;
        self.sync_done_tasks(&saved, request.done).await;
        Ok(saved)
    }

    /// Not in the TS: handleRequest `set-reply-read`: records `replyReadAt` now (read) or clears it (unread).
    ///
    /// A new turn's reply ends after `replyReadAt`, so it is unread again without anything clearing the field.
    pub async fn handle_set_reply_read(&self, request: &SetReplyRead) -> Result<Ordered<SessionRecord>> {
        let mut session = self.require_session(&request.session_id)?;
        assign(&mut session, "replyReadAt");
        session.reply_read_at = request.read.then(now_iso);
        self.save_session(session).await
    }

    /// TS: handleRequest `archive-session`.
    pub async fn handle_archive_session(&self, request: &ArchiveSession) -> Result<Ordered<SessionRecord>> {
        let mut session = self.require_session(&request.session_id)?;
        assign(&mut session, "archivedAt");
        session.archived_at = request.archived.then(now_iso);
        // Not in the TS: unarchiving touches it, so auto-archive (`auto_archive`) waits its days again.
        if !request.archived {
            assign(&mut session, "updatedAt");
            session.updated_at = now_iso();
        }
        self.save_session(session).await
    }

    /// Not in the TS: archives the sessions `auto_archive_days` makes due (exited, marked done or merged, untouched
    /// that long; see `deckhand_core::auto_archive`), as `A` would, and logs each. Runs at start and with merge
    /// detection.
    pub async fn auto_archive(&self) {
        // An unreadable config.json skips the round: it may say off.
        let Ok(config) = deckhand_sys::storage::load_app_config().await else {
            return;
        };
        let days = deckhand_core::auto_archive::auto_archive_days(config.auto_archive_days.map(|days| days.0));
        let sessions: Vec<SessionRecord> = self.all_sessions().into_iter().map(Ordered::into_inner).collect();
        for id in deckhand_core::auto_archive::due_for_archive(&sessions, days, date::now_ms()) {
            let Ok(mut session) = self.require_session(&id) else {
                continue;
            };
            assign(&mut session, "archivedAt");
            session.archived_at = Some(now_iso());
            match self.save_session(session).await {
                Ok(_) => {
                    self.log(&format!(
                        "auto-archived {id} (done or merged, untouched for {days} days)"
                    ))
                    .await
                }
                Err(error) => self.log(&format!("auto-archive of {id} failed: {error}")).await,
            }
        }
    }

    /// TS: handleRequest `export-handoff`: exports and records `handoffPath`; answers the path.
    pub async fn handle_export_handoff(&self, request: &ExportHandoff) -> Result<String> {
        let source = self.require_session(&request.session_id)?;
        let handoff_path = self
            .export_session_handoff(&source, request.include_output.unwrap_or(false))
            .await?;
        let mut session = self.require_session(&request.session_id)?;
        assign(&mut session, "handoffPath");
        session.handoff_path = Some(handoff_path.clone());
        self.save_session(session).await?;
        Ok(handoff_path)
    }

    /// TS: handleRequest `cancel-start` (`Session is not starting`): stops setup and the worker, records the session
    /// as stopped (`Setup cancelled; worktree retained.` or the startup-cancelled note).
    pub async fn handle_cancel_start(&self, request: &SessionRequest) -> Result<OkResult> {
        let mut session = self.require_session(&request.session_id)?;
        if session.status != SessionStatus::Starting {
            return Err(DhError::msg("Session is not starting"));
        }
        let child = self.launch.borrow().setup_processes.get(&session.id).copied();
        if let Some(pid) = child.and_then(|child| child.pid).filter(|pid| *pid != 0) {
            let _ = proc::kill_group(pid, Signal::SIGTERM);
        }
        let has_worker = self.launch.borrow().workers.contains_key(&session.id);
        if has_worker {
            self.send_worker_event(
                &session.id,
                payload(json!({"type": "kill", "requestId": uuid::Uuid::new_v4().to_string(), "force": true})),
            );
        }
        // Only an in-flight setup is cancelled; pending/failed setup stays retryable as-is.
        let setup_running = child.is_some()
            || session
                .setup
                .as_ref()
                .is_some_and(|setup| setup.state == SetupState::Running);
        assign(&mut session, "status");
        session.status = SessionStatus::Exited;
        assign(&mut session, "exitReason");
        session.exit_reason = Some(ExitReason::Stopped);
        assign(&mut session, "lastPreview");
        session.last_preview = Some(if setup_running {
            "Setup cancelled; worktree retained.".to_owned()
        } else {
            "Startup cancelled. In-flight worktree preparation may finish, but the agent will not launch.".to_owned()
        });
        session.touch("setup");
        if setup_running && let Some(setup) = session.setup.as_mut() {
            // `{...session.setup, state, output}`: the setup's own keys keep their places.
            setup.state = SetupState::Cancelled;
            let limit = i64::try_from(SETUP_OUTPUT_STORED_LIMIT).unwrap_or(i64::MAX);
            setup.output = jsstr::js_slice(&setup.output, -limit, None);
        }
        self.save_session(session).await?;
        Ok(OkResult::default())
    }

    /// `create`; not in the TS: with a `caller` (a `deckhand` command run inside a session), only once it is
    /// authenticated. Its input says the parent (the CLI names the caller unless `--top-level`, or `--parent`): the
    /// caller, or a session under it ([`Daemon::descendants_of`]). A fork source or handoff can only be the caller,
    /// and an orchestrator only the user's. The new session records the caller as `spawnedBySessionId`.
    pub async fn handle_create(&self, request: &Create) -> Result<Ordered<SessionRecord>> {
        let mut spawned_by = None;
        if let Some(caller) = &request.caller {
            let caller = self.authenticate_caller(caller)?;
            let input = request.input.as_ref();
            let given = |key: &str| input.and_then(|input| input.get(key)).filter(|id| !id.is_null());
            let not_caller = |id: &Value| id.as_str() != Some(caller.id.as_str());
            if ["forkFromSessionId", "handoffFromSessionId"]
                .iter()
                .filter_map(|key| given(key))
                .any(not_caller)
            {
                return Err(DhError::msg(NOT_CALLERS_CHILD));
            }
            if let Some(parent) = given("parentSessionId").filter(|id| not_caller(id)) {
                let managed = parent
                    .as_str()
                    .is_some_and(|parent| self.descendants_of(&caller.id).contains(parent));
                if !managed {
                    return Err(DhError::msg(NOT_CALLERS_PARENT));
                }
            }
            if given("role").is_some() {
                return Err(DhError::msg(CALLER_CANNOT_ORCHESTRATE));
            }
            spawned_by = Some(caller.id.clone());
        }
        self.create_session_request(request.input.as_ref(), spawned_by).await
    }

    /// Not in the TS: the sessions under `caller_id` by parent links, at any depth (not the caller itself): what a
    /// `deckhand` command run in it may act on. Who started a session (`spawnedBySessionId`) is a record only.
    pub fn descendants_of(&self, caller_id: &str) -> HashSet<String> {
        let sessions = self.all_sessions();
        let mut under: HashSet<String> = HashSet::new();
        let mut parents: Vec<String> = vec![caller_id.to_owned()];
        while let Some(parent) = parents.pop() {
            for session in &sessions {
                if session.id != caller_id
                    && session.parent_session_id.as_deref() == Some(parent.as_str())
                    && under.insert(session.id.clone())
                {
                    parents.push(session.id.clone());
                }
            }
        }
        under
    }

    /// `kill`; not in the TS: with a `caller`, only a session under it, and without deleting anything.
    pub async fn handle_kill(&self, request: &Kill) -> Result<OkResult> {
        let options = KillOptions {
            delete_worktree: request.delete_worktree.unwrap_or(false),
            delete_branch: request.delete_branch.unwrap_or(false),
            force: request.force.unwrap_or(false),
            allow_data_loss: request.allow_data_loss.unwrap_or(false),
        };
        if let Some(caller) = &request.caller {
            self.assert_callers_sub_session(caller, &request.session_id)?;
            if options.delete_worktree || options.delete_branch || options.force || options.allow_data_loss {
                return Err(DhError::msg(CALLER_CANNOT_DELETE));
            }
        }
        self.kill_session(&request.session_id, options).await?;
        Ok(OkResult::default())
    }

    /// Not in the TS: a `deckhand` command may stop or remove only the sessions under its caller
    /// ([`Daemon::descendants_of`]); an unknown session is left to the request's own error.
    fn assert_callers_sub_session(&self, caller: &AgentCaller, session_id: &str) -> Result<()> {
        let caller = self.authenticate_caller(caller)?;
        match self.get_session(session_id) {
            Some(target) if !self.descendants_of(&caller.id).contains(&target.id) => {
                Err(DhError::msg(NOT_CALLERS_SUB_SESSION))
            }
            _ => Ok(()),
        }
    }

    /// Not in the TS: the orchestrator's rules. It runs Claude, as a top-level session without a worktree in its
    /// launch checkout (it plans and never edits). There is one per idea, so several may run at once.
    pub async fn check_orchestrator(&self, input: &CreateSessionInput) -> Result<()> {
        if input.program != ProgramKey::Claude {
            return Err(DhError::msg(format!(
                "The orchestrator runs on Claude only for now, not {}",
                agent_spec(input.program).label
            )));
        }
        let some = |id: &Option<String>| id.as_deref().is_some_and(|id| !id.is_empty());
        if some(&input.parent_session_id)
            || some(&input.fork_from_session_id)
            || some(&input.handoff_from_session_id)
            || some(&input.task_id)
            || input.sub_session_kind.is_some()
        {
            return Err(DhError::msg(
                "The orchestrator is a top-level session of its own: no parent, fork, handoff or task",
            ));
        }
        if input.worktree_mode.unwrap_or(WorktreeMode::None) != WorktreeMode::None
            || some(&input.existing_worktree_path)
            || path::resolve(&input.cwd) != path::resolve(&input.repo_root)
        {
            return Err(DhError::msg(
                "The orchestrator runs without a worktree, in the repository's checkout",
            ));
        }
        Ok(())
    }

    /// TS: handleRequest `remove`: with `moveNote`, what is still open in the session's note goes to its line's note
    /// first; then removeSession. Not in the TS: with a `caller`, only a session under it.
    pub async fn handle_remove(&self, request: &Remove) -> Result<OkResult> {
        if let Some(caller) = &request.caller {
            self.assert_callers_sub_session(caller, &request.session_id)?;
        }
        if request.move_note == Some(true) {
            self.move_session_note_to_line(&request.session_id).await?;
        }
        self.remove_session(&request.session_id).await?;
        Ok(OkResult::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::{local, session, test_client, test_daemon};
    use deckhand_protocol::data::Carried;
    use deckhand_protocol::records::WorktreeRecord;
    use std::path::Path;
    use std::sync::MutexGuard;

    /// DECKHAND_HOME = `dir` while this lives.
    struct Home {
        _guard: MutexGuard<'static, ()>,
        previous: Option<std::ffi::OsString>,
    }

    impl Home {
        fn set(dir: &Path) -> Home {
            let guard = crate::server::tests::env_lock();
            let previous = std::env::var_os(deckhand_sys::paths::HOME_ENV);
            // SAFETY: tests touching the environment hold server::tests::env_lock.
            unsafe { std::env::set_var(deckhand_sys::paths::HOME_ENV, dir) };
            Home {
                _guard: guard,
                previous,
            }
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            // SAFETY: as in Home::set (the environment lock is still held).
            unsafe {
                match self.previous.take() {
                    Some(value) => std::env::set_var(deckhand_sys::paths::HOME_ENV, value),
                    None => std::env::remove_var(deckhand_sys::paths::HOME_ENV),
                }
            }
        }
    }

    /// A daemon without a notes store (the notes projection belongs to notes_tasks.rs).
    fn daemon(dir: &Path) -> Daemon {
        let daemon = test_daemon(dir);
        daemon.notes_tasks.borrow_mut().notes = None;
        daemon
    }

    /// A session record from JSON (missing basics filled in).
    fn record(value: Value) -> Ordered<SessionRecord> {
        let mut map = object(json!({
            "id": "s",
            "title": "s",
            "program": "claude",
            "command": "/bin/claude",
            "cwd": "/r",
            "repoRoot": "/r",
            "status": "exited",
            "createdAt": "2026-01-01T00:00:00.000Z",
            "updatedAt": "2026-01-01T00:00:00.000Z",
        }));
        for (key, value) in object(value) {
            map.insert(key, value);
        }
        serde_json::from_value(Value::Object(map)).unwrap()
    }

    fn put(daemon: &Daemon, session: Ordered<SessionRecord>) {
        daemon
            .sessions
            .borrow_mut()
            .sessions
            .insert(session.id.clone(), session);
    }

    fn input(value: Value) -> CreateSessionInput {
        let mut map = object(json!({
            "title": "new",
            "program": "claude",
            "cwd": "/r",
            "repoRoot": "/r",
            "cols": 80,
            "rows": 24,
        }));
        for (key, value) in object(value) {
            map.insert(key, value);
        }
        serde_json::from_value(Value::Object(map)).unwrap()
    }

    fn error<T: std::fmt::Debug>(result: Result<T>) -> String {
        result.unwrap_err().to_string()
    }

    fn git(cwd: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(["-c", "user.name=Deckhand Test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    /// A repository with one commit on main.
    fn repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        git(dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("README.md"), "hi\n").unwrap();
        git(dir, &["add", "README.md"]);
        git(dir, &["commit", "-q", "-m", "init"]);
    }

    #[test]
    fn silent_exit_notes_say_how_the_agent_ended() {
        let mut exited = record(json!({"program": "codex", "command": "/bin/codex", "args": ["--yolo", "x"]}));
        assert_eq!(
            silent_exit_note(&exited, Some(1), None),
            "codex exited with code 1 before showing anything: it failed to start.\nCommand: /bin/codex --yolo x\nCheck that it runs in a terminal; s or S tries again."
        );
        assert!(silent_exit_note(&exited, None, Some(9)).starts_with("codex was stopped by signal 9 before"));
        // Signal 0 is no signal; a missing code is unknown.
        assert!(silent_exit_note(&exited, None, Some(0)).starts_with("codex exited with code unknown before"));
        exited.args = None;
        assert!(silent_exit_note(&exited, Some(0), None).contains("\nCommand: /bin/codex\n"));
    }

    #[test]
    fn titles_are_cut_in_utf16_units_like_the_ts() {
        assert_eq!(truncate_session_title("hello world", 6), "hello…");
        assert_eq!(truncate_session_title("abc", 1), "a");
        assert_eq!(truncate_session_title("abc", 0), "");
        assert_eq!(truncate_session_title("a😀bc", 4), "a😀…");
        assert_eq!(truncate_session_title("short", 5), "short");

        assert_eq!(sub_session_title("Parent", "  child\tone "), "child one");
        // The parent's path typed in front is dropped.
        assert_eq!(sub_session_title("Root / Parent", "Root / Parent / child"), "child");
        assert_eq!(sub_session_title("Parent", "Parent/child"), "Parent/child");
    }

    #[test]
    fn a_sub_session_worktree_is_named_after_its_path_without_nesting() {
        let names = |path: &[&str]| path.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        let name = |path: &[&str]| deckhand_sys::git::sanitize_worktree_name(&worktree_title_for_path(&names(path)));
        assert_eq!(
            name(&["Fix coaching tone", "tone-fix-other-convs"]),
            "fix_coaching_tone-tone-fix-other-convs"
        );
        assert_eq!(
            name(&["Fix coaching tone", "tone-fix-other-convs", "tests"]),
            "fix_coaching_tone-tone-fix-other-convs-tests"
        );
        // Past 64 characters, ancestors are dropped from the top; the session's own name stays whole.
        assert_eq!(
            worktree_title_for_path(&names(&[
                "Fix coaching tone",
                "coaching-analysis",
                "milestone-5.5-audit",
                "milestone-migration"
            ])),
            "coaching-analysis-milestone-5.5-audit-milestone-migration"
        );
        assert_eq!(
            worktree_title_for_path(&names(&["root", &"x".repeat(70)])),
            "x".repeat(70)
        );
        assert_eq!(name(&["feat/auth"]), "feat/auth");
        assert_eq!(name(&["Plain title"]), "plain_title");
    }

    #[test]
    fn agent_exits_keep_or_refuse_conversations() {
        let id = "0b5c6c4e-1d2f-4a3b-9c8d-7e6f5a4b3c2d";
        let parent_id = "11111111-2222-4333-8444-555555555555";
        let plain = record(json!({}));
        let resumed = read_agent_exit(&plain, &format!("bye\n  claude --resume {id}\n"));
        assert!(!resumed.failed);
        assert_eq!(resumed.note, None);
        assert_eq!(resumed.agent_session_ref.unwrap().value, id);

        let missing = read_agent_exit(&plain, &format!("No conversation found with session ID: {id}"));
        assert!(missing.failed);
        assert_eq!(missing.agent_session_ref, None);
        assert_eq!(
            missing.note.as_deref(),
            Some(format!("Claude has no saved conversation {id}. Press S to start a fresh conversation.").as_str())
        );

        let fork = record(json!({
            "subSessionKind": "forked",
            "forkedFromAgentSessionRef": {"provider": "claude", "kind": "id", "value": parent_id},
            "agentSessionRef": {"provider": "claude", "kind": "id", "value": id},
        }));
        let failed = read_agent_exit(&fork, &format!("No conversation found with session ID: {id}"));
        assert!(failed.failed);
        assert_eq!(failed.agent_session_ref.unwrap().value, parent_id);
        assert!(
            failed
                .note
                .unwrap()
                .starts_with("Claude found no saved conversation to fork")
        );
        // A fork never takes its parent's identity.
        let parents = read_agent_exit(&fork, &format!("claude --resume {parent_id}"));
        assert_eq!(
            parents,
            AgentExitReading {
                agent_session_ref: None,
                failed: false,
                note: None
            }
        );

        let codex_fork = record(json!({
            "program": "codex",
            "subSessionKind": "forked",
            "forkedFromAgentSessionRef": {"provider": "codex", "kind": "id", "value": parent_id},
        }));
        let unreported = read_agent_exit(&codex_fork, "bye");
        assert!(!unreported.failed);
        assert_eq!(
            unreported.note.as_deref(),
            Some(
                "Codex did not report this fork's conversation ID, so it cannot be reopened. Press s to fork the parent again, or S to start a fresh conversation."
            )
        );
        let pi_fork = record(json!({
            "program": "pi",
            "subSessionKind": "forked",
            "forkedFromAgentSessionRef": {"provider": "pi", "kind": "path", "value": "/p/s.jsonl"},
        }));
        let pi = read_agent_exit(&pi_fork, "No session found matching x");
        assert!(pi.failed);
        assert_eq!(pi.agent_session_ref.unwrap().value, "/p/s.jsonl");

        // Antigravity's exit screen (Ctrl+D twice, /exit, SIGTERM or SIGHUP alike) names its conversation.
        let agy = record(json!({"program": "agy"}));
        let exited = read_agent_exit(
            &agy,
            &format!("> \n\u{1b}[?2004l\r\nResume with -c (or command below):\r\nagy --conversation={id}\r\n"),
        );
        assert!(!exited.failed);
        assert_eq!(exited.note, None);
        let reference = exited.agent_session_ref.unwrap();
        assert_eq!((reference.provider, reference.value.as_str()), (ProgramKey::Agy, id));
        // A session that never sent a message prints no hint: nothing to resume.
        assert_eq!(read_agent_exit(&agy, "> Auto mode\n").agent_session_ref, None);
    }

    #[test]
    fn fresh_suffixes_are_base36_like_js() {
        assert_eq!(base36(0), "0");
        assert_eq!(base36(35), "z");
        assert_eq!(base36(36), "10");
        assert_eq!(base36(1_767_225_600_000), "mjuohs00");
        assert_eq!(base36(-71), "-1z");
    }

    #[test]
    fn the_session_map_projects_worktree_markers_and_patches_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path());
        let record_json = json!({"id": "w1", "path": "/wt", "createdAt": "2026-01-01T00:00:00.000Z", "mergedAt": "2026-01-02T00:00:00.000Z"});
        let worktree: Ordered<WorktreeRecord> = serde_json::from_value(record_json).unwrap();
        daemon.worktrees.borrow_mut().records.insert("w1".into(), worktree);
        daemon.set_session(record(
            json!({"id": "a", "worktree": {"mode": "managed", "path": "/wt", "id": "w1"}}),
        ));
        daemon.set_session(record(json!({"id": "b"})));
        let held = daemon.require_session("a").unwrap();
        assert_eq!(
            held.worktree.as_ref().unwrap().merged_at.as_deref(),
            Some("2026-01-02T00:00:00.000Z")
        );
        assert_eq!(error(daemon.require_session("zzz")), "Session does not exist");
        assert!(daemon.get_session("zzz").is_none());
        assert!(daemon.patch_session("zzz", |_| {}).is_none());

        // `{...current, doneAt}`: a new key goes last; a re-set keeps the session's place in the map.
        let patched = daemon
            .patch_session("a", |session| {
                assign(session, "doneAt");
                session.done_at = Some("2026-01-03T00:00:00.000Z".into());
                assign(session, "title");
                session.title = "renamed".into();
            })
            .unwrap();
        let text = serde_json::to_string(&patched).unwrap();
        assert!(text.ends_with(r#""doneAt":"2026-01-03T00:00:00.000Z"}"#), "{text}");
        assert!(text.starts_with(r#"{"id":"a","title":"renamed""#), "{text}");
        let ids: Vec<String> = daemon.all_sessions().iter().map(|session| session.id.clone()).collect();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn sub_sessions_hold_their_path_for_clients_without_their_parents() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path());
        // Stored before its parent (as a load may): only part of the path until every session is held.
        daemon.set_session(record(
            json!({"id": "grandchild", "title": "fix", "parentSessionId": "child"}),
        ));
        daemon.set_session(record(json!({"id": "root", "title": "Root"})));
        daemon.set_session(record(
            json!({"id": "child", "title": "Child", "parentSessionId": "root"}),
        ));
        let path = |id: &str| daemon.require_session(id).unwrap().path_title.clone();
        assert_eq!(path("grandchild").as_deref(), Some("fix"));
        assert_eq!(path("child").as_deref(), Some("Root / Child"));
        daemon.project_sub_session_paths();
        assert_eq!(path("grandchild").as_deref(), Some("Root / Child / fix"));
        // A top-level session has none: its title is its path.
        assert_eq!(path("root"), None);
        // Each update projects it again (a worker answers with the record it was sent).
        let mut stale = daemon.require_session("child").unwrap();
        stale.path_title = Some("stale".into());
        daemon.set_session(stale);
        assert_eq!(path("child").as_deref(), Some("Root / Child"));
    }

    #[test]
    fn interrupted_sessions_are_offered_until_dismissed() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path());
        daemon.sessions.borrow_mut().interrupted = HashMap::from([
            ("working".to_owned(), InterruptedWhile::Working),
            ("idle".to_owned(), InterruptedWhile::Idle),
        ]);
        for id in ["working", "idle", "earlier"] {
            daemon.set_session(record(json!({"id": id, "exitReason": "interrupted"})));
        }
        let offered = |id: &str| daemon.require_session(id).unwrap().interrupted_while;
        assert_eq!(offered("working"), Some(InterruptedWhile::Working));
        assert_eq!(offered("idle"), Some(InterruptedWhile::Idle));
        // Interrupted by an earlier daemon: not offered again.
        assert_eq!(offered("earlier"), None);
        // A UI dismisses the ones it showed (its repository's).
        daemon.dismiss_interrupted(&["working".to_owned(), "earlier".to_owned()]);
        assert_eq!(offered("working"), None);
        assert_eq!(offered("idle"), Some(InterruptedWhile::Idle));
        daemon.dismiss_interrupted(&["idle".to_owned()]);
        assert_eq!(offered("idle"), None);
        assert!(daemon.sessions.borrow().interrupted.is_empty());
    }

    #[test]
    fn restarting_sessions_reports_each_one_that_could_not_resume() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path());
        daemon.sessions.borrow_mut().interrupted = HashMap::from([("deleted".to_owned(), InterruptedWhile::Idle)]);
        daemon.set_session(record(json!({
            "id": "deleted",
            "worktree": {"mode": "managed", "path": "/r/wt", "branch": "b", "deletedAt": "2026-01-02T00:00:00.000Z"},
        })));
        let outcomes = local(daemon.restart_sessions(&["missing".to_owned(), "deleted".to_owned()], 80, 24));
        let errors: Vec<(&str, Option<&str>)> = outcomes
            .iter()
            .map(|outcome| (outcome.session_id.as_str(), outcome.error.as_deref()))
            .collect();
        assert_eq!(
            errors,
            [
                ("missing", Some("Session does not exist")),
                (
                    "deleted",
                    Some("cannot restart session because its worktree was deleted")
                ),
            ]
        );
        // No longer offered: resuming it was asked for, and why it could not was said.
        assert_eq!(daemon.require_session("deleted").unwrap().interrupted_while, None);
        assert!(daemon.sessions.borrow().interrupted.is_empty());
        assert!(daemon.sessions.borrow().restarting.is_empty());
    }

    #[test]
    fn a_session_that_fails_to_resume_after_the_offer_is_no_longer_offered() {
        // Two Antigravity sessions in one directory, neither with a known conversation: `s` refuses both (their last
        // conversation there is not taken), after the offer was already withdrawn from the daemon's map.
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path());
        daemon.sessions.borrow_mut().interrupted = HashMap::from([
            ("one".to_owned(), InterruptedWhile::Idle),
            ("two".to_owned(), InterruptedWhile::Working),
        ]);
        for id in ["one", "two"] {
            daemon.set_session(record(json!({
                "id": id,
                "program": "agy",
                "command": "agy",
                "cwd": "/code/shared",
                "repoRoot": "/code/shared",
                "exitReason": "interrupted",
                "launchId": format!("launch-{id}"),
                "agentStartedAt": "2026-01-01T00:00:00.000Z",
            })));
        }
        let outcomes = local(daemon.restart_sessions(&["one".to_owned()], 80, 24));
        assert!(
            outcomes[0]
                .error
                .as_deref()
                .is_some_and(|error| error.contains("conversation ID is unknown")),
            "{outcomes:?}"
        );
        let offered = |id: &str| daemon.require_session(id).unwrap().interrupted_while;
        // The session list agrees with the map: the next window does not offer it again.
        assert_eq!(offered("one"), None);
        assert_eq!(offered("two"), Some(InterruptedWhile::Working));
        // A refused `s` withdraws the offer too.
        assert!(local(daemon.restart_session("two", 80, 24, Some(RestartMode::Resume), None)).is_err());
        assert_eq!(offered("two"), None);
        assert!(daemon.sessions.borrow().interrupted.is_empty());
    }

    #[test]
    fn dismissing_clears_an_offer_the_session_list_still_shows() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path());
        daemon.sessions.borrow_mut().interrupted = HashMap::from([("stale".to_owned(), InterruptedWhile::Idle)]);
        daemon.set_session(record(json!({"id": "stale", "exitReason": "interrupted"})));
        // Gone from the map without the held record projected again (as an older daemon left it).
        daemon.sessions.borrow_mut().interrupted.clear();
        daemon.dismiss_interrupted(&["stale".to_owned()]);
        assert_eq!(daemon.require_session("stale").unwrap().interrupted_while, None);
    }

    #[test]
    fn notifications_name_the_repository_and_only_the_session_itself() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path());
        let at = json!({"repoRoot": "/code/deckhand", "cwd": "/code/deckhand"});
        let with = |extra: Value| {
            let mut map = object(at.clone());
            map.extend(object(extra));
            record(Value::Object(map))
        };
        daemon.set_session(with(json!({"id": "root", "title": "Root"})));
        daemon.set_session(with(
            json!({"id": "child", "title": "Child", "parentSessionId": "root"}),
        ));
        daemon.set_session(with(
            json!({"id": "grandchild", "title": "fix", "parentSessionId": "child"}),
        ));
        // Saved with its parent's path in front, before titles were short.
        daemon.set_session(with(
            json!({"id": "legacy", "title": "Root / Child / old", "parentSessionId": "child"}),
        ));
        // Its parent is gone: the title is all there is.
        daemon.set_session(with(
            json!({"id": "orphan", "title": "Gone / kept", "parentSessionId": "gone"}),
        ));
        daemon.set_session(record(
            json!({"id": "bare", "title": "Bare", "repoRoot": "", "cwd": "/"}),
        ));
        let title = |id: &str| daemon.notification_title(&daemon.require_session(id).unwrap());
        assert_eq!(title("root"), "Deckhand: deckhand · Root");
        assert_eq!(title("child"), "Deckhand: deckhand · Child");
        assert_eq!(title("grandchild"), "Deckhand: deckhand · fix");
        assert_eq!(title("legacy"), "Deckhand: deckhand · old");
        assert_eq!(title("orphan"), "Deckhand: deckhand · Gone / kept");
        assert_eq!(title("bare"), "Deckhand: Bare");
    }

    #[test]
    fn lists_are_in_sidebar_order_and_scoped_to_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path());
        daemon.set_session(record(json!({"id": "late", "sidebarOrder": 2})));
        daemon.set_session(record(json!({"id": "early", "sidebarOrder": 0})));
        daemon.set_session(record(
            json!({"id": "child", "parentSessionId": "early", "sidebarOrder": 0}),
        ));
        daemon.set_session(record(json!({"id": "other", "repoRoot": "/o", "cwd": "/o"})));
        let ids = |sessions: Vec<Ordered<SessionRecord>>| -> Vec<String> {
            sessions.iter().map(|session| session.id.clone()).collect()
        };
        assert_eq!(ids(daemon.sessions_for_repo("/r")), ["early", "child", "late"]);
        assert_eq!(ids(daemon.sessions_for_repo("/o/")), ["other"]);
        assert_eq!(ids(daemon.handle_list().unwrap()).len(), 4);
    }

    #[test]
    fn a_repository_inside_another_lists_its_sessions_only_in_its_own_checkout() {
        // `tools` is a Git repository and so is `tools/app` inside it (each `.git` a directory).
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path());
        let tools = dir.path().join("tools").to_string_lossy().into_owned();
        let app = format!("{tools}/app");
        for checkout in [&tools, &app] {
            std::fs::create_dir_all(format!("{checkout}/.git")).unwrap();
        }
        daemon.set_session(record(json!({"id": "app", "repoRoot": app, "cwd": app})));
        daemon.set_session(record(
            json!({"id": "app-sub", "parentSessionId": "app", "repoRoot": app, "cwd": format!("{app}/src")}),
        ));
        daemon.set_session(record(
            json!({"id": "tools", "repoRoot": tools, "cwd": format!("{tools}/scripts")}),
        ));
        let ids = |sessions: Vec<Ordered<SessionRecord>>| -> Vec<String> {
            sessions.iter().map(|session| session.id.clone()).collect()
        };
        assert_eq!(ids(daemon.sessions_for_repo(&tools)), ["tools"]);
        assert_eq!(ids(daemon.sessions_for_repo(&app)), ["app", "app-sub"]);
    }

    #[test]
    fn reordering_swaps_a_session_with_its_sibling_and_persists() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let _home = Home::set(dir.path());
            let daemon = daemon(dir.path());
            let (client, mut rx) = test_client(1);
            daemon.get_client(&client, |subscription| subscription.repo_root = Some("/r".into()));
            daemon.set_session(record(
                json!({"id": "a", "sidebarOrder": 5, "createdAt": "2026-01-01T00:00:01.000Z"}),
            ));
            daemon.set_session(record(
                json!({"id": "b", "sidebarOrder": 7, "createdAt": "2026-01-01T00:00:02.000Z"}),
            ));
            daemon.set_session(record(
                json!({"id": "c", "sidebarOrder": 9, "createdAt": "2026-01-01T00:00:03.000Z"}),
            ));
            daemon.set_session(record(json!({"id": "kid", "parentSessionId": "a"})));

            let listed = daemon.reorder_session("c", MoveDirection::Up).await.unwrap();
            let order: Vec<(String, Option<f64>)> = listed
                .iter()
                .map(|session| (session.id.clone(), session.sidebar_order.map(|order| order.0)))
                .collect();
            assert_eq!(
                order,
                [
                    ("a".to_owned(), Some(0.0)),
                    ("kid".to_owned(), None),
                    ("c".to_owned(), Some(1.0)),
                    ("b".to_owned(), Some(2.0))
                ]
            );
            let a = daemon.require_session("a").unwrap();
            assert_eq!(a.updated_at, "2026-01-01T00:00:00.000Z");
            assert_ne!(daemon.require_session("c").unwrap().updated_at, a.updated_at);
            let mut sent = Vec::new();
            while let Ok(line) = rx.try_recv() {
                let message: Value = serde_json::from_str(&line).unwrap();
                sent.push(message["session"]["id"].as_str().unwrap().to_owned());
            }
            assert_eq!(sent, ["c", "b"]);
            let state: Value =
                serde_json::from_str(&std::fs::read_to_string(deckhand_sys::paths::state_path()).unwrap()).unwrap();
            assert_eq!(state["sessions"].as_array().unwrap().len(), 4);

            // At an end, or unknown: nothing moves.
            let again = daemon.reorder_session("a", MoveDirection::Up).await.unwrap();
            assert_eq!(again.len(), 4);
            assert_eq!(daemon.require_session("a").unwrap().sidebar_order, Some(JsNumber(0.0)));
            assert_eq!(
                error(daemon.reorder_session("zzz", MoveDirection::Down).await),
                "session does not exist"
            );
        });
    }

    #[test]
    fn placing_a_session_moves_it_among_siblings_of_every_checkout() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let _home = Home::set(dir.path());
            let daemon = daemon(dir.path());
            let (client, mut rx) = test_client(1);
            daemon.get_client(&client, |subscription| subscription.repo_root = Some("/r".into()));
            // `parent` was started from another checkout of the repository; `here` from this one.
            daemon.set_session(record(json!({"id": "parent", "repoRoot": "/base", "sidebarOrder": 3})));
            daemon.set_session(record(
                json!({"id": "other", "repoRoot": "/base", "cwd": "/base", "sidebarOrder": 1}),
            ));
            daemon.set_session(record(json!({"id": "here", "sidebarOrder": 5})));
            daemon.set_session(record(json!({"id": "kid", "parentSessionId": "parent"})));

            let changed = daemon.place_session("here", Placement::Before("parent")).await.unwrap();
            let orders: Vec<(String, Option<f64>)> = changed
                .iter()
                .map(|session| (session.id.clone(), session.sidebar_order.map(|order| order.0)))
                .collect();
            assert_eq!(orders, [("here".to_owned(), Some(2.0))]);
            assert_ne!(
                daemon.require_session("here").unwrap().updated_at,
                "2026-01-01T00:00:00.000Z"
            );
            let sent: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
                .map(|line| serde_json::from_str(&line).unwrap())
                .collect();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0]["session"]["id"], "here");
            let state: Value =
                serde_json::from_str(&std::fs::read_to_string(deckhand_sys::paths::state_path()).unwrap()).unwrap();
            let saved = state["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|session| session["id"] == "here")
                .cloned();
            assert_eq!(saved.unwrap()["sidebarOrder"], 2);

            // Only next to a sibling: not a sub-session, not itself, not an unknown one.
            for anchor in ["kid", "here", "zzz"] {
                assert_eq!(
                    error(daemon.place_session("here", Placement::After(anchor)).await),
                    "the session to place it next to is not a sibling"
                );
            }
            assert_eq!(
                error(daemon.place_session("zzz", Placement::After("here")).await),
                "session does not exist"
            );
        });
    }

    #[test]
    fn repositories_match_by_path_or_git_common_dir() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let daemon = daemon(dir.path());
            let main = dir.path().join("main");
            repo(&main);
            let linked = dir.path().join("linked");
            git(
                &main,
                &["worktree", "add", "-q", "-b", "feature", linked.to_str().unwrap()],
            );
            let other = dir.path().join("other");
            repo(&other);
            let main = main.to_str().unwrap();
            assert!(daemon.same_repository("/nowhere", "/nowhere").await.unwrap());
            assert!(daemon.same_repository(main, linked.to_str().unwrap()).await.unwrap());
            assert!(!daemon.same_repository(main, other.to_str().unwrap()).await.unwrap());
            let outside = dir.path().join("plain");
            std::fs::create_dir(&outside).unwrap();
            assert!(daemon.same_repository(main, outside.to_str().unwrap()).await.is_err());
        });
    }

    #[test]
    fn creating_a_session_validates_before_recording_it() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let daemon = daemon(dir.path());
            // The agent is resolved after validation; a cached name keeps the test off PATH.
            daemon
                .launch
                .borrow_mut()
                .program_command_cache
                .insert(deckhand_protocol::data::ProgramKey::Claude, "claude".into());
            let parent_id = "11111111-2222-4333-8444-555555555555";
            put(
                &daemon,
                record(json!({"id": "p", "title": "Parent", "status": "running",
                    "agentSessionRef": {"provider": "claude", "kind": "id", "value": parent_id}})),
            );
            put(
                &daemon,
                record(json!({"id": "bare", "title": "Bare", "program": "codex", "status": "running"})),
            );
            put(
                &daemon,
                record(json!({"id": "busy", "title": "Busy", "status": "running"})),
            );
            put(
                &daemon,
                record(
                    json!({"id": "cx", "title": "Cx", "program": "codex", "status": "running",
                    "agentSessionRef": {"provider": "codex", "kind": "id", "value": parent_id}}),
                ),
            );
            put(
                &daemon,
                record(json!({"id": "tests", "title": "tests", "parentSessionId": "p", "status": "running"})),
            );
            let cases = [
                (
                    json!({"handoffFromSessionId": "p", "subSessionKind": "forked"}),
                    "Handoffs require a clean session",
                ),
                (json!({"title": "  \t "}), "title cannot be empty"),
                (
                    json!({"title": "x".repeat(65)}),
                    "title cannot be longer than 64 characters",
                ),
                (
                    json!({"parentSessionId": "gone"}),
                    "parent session does not exist in this repo",
                ),
                (
                    json!({"subSessionKind": "forked"}),
                    "forked session requires a session to fork",
                ),
                (
                    json!({"forkFromSessionId": "p"}),
                    "forkFromSessionId applies only to a forked session without a parent",
                ),
                (
                    json!({"forkFromSessionId": "p", "subSessionKind": "forked", "parentSessionId": "p"}),
                    "forkFromSessionId applies only to a forked session without a parent",
                ),
                (
                    json!({"forkFromSessionId": "p", "subSessionKind": "forked", "handoffFromSessionId": "p"}),
                    "Handoffs require a clean session",
                ),
                (
                    json!({"forkFromSessionId": "gone", "subSessionKind": "forked"}),
                    "source session does not exist in this repo",
                ),
                (
                    json!({"forkFromSessionId": "p", "subSessionKind": "forked", "program": "codex"}),
                    "forked session must use the source session program",
                ),
                (
                    json!({"forkFromSessionId": "bare", "subSessionKind": "forked", "program": "codex"}),
                    "Codex has not reported the source's conversation ID yet (it comes from the SessionStart hook or the exit hint), so it cannot be forked",
                ),
                (
                    json!({"forkFromSessionId": "cx", "subSessionKind": "forked", "program": "codex", "worktreeMode": "new"}),
                    "Codex forks stay in the source's worktree; create a new session to work in another one",
                ),
                (
                    json!({"parentSessionId": "p", "subSessionKind": "forked", "program": "codex"}),
                    "forked sub-session must use the parent session program",
                ),
                (
                    json!({"parentSessionId": "bare", "subSessionKind": "forked", "program": "codex"}),
                    "Codex has not reported the parent's conversation ID yet (it comes from the SessionStart hook or the exit hint), so it cannot be forked",
                ),
                (
                    json!({"parentSessionId": "cx", "subSessionKind": "forked", "program": "codex", "cwd": "/r/sub"}),
                    "Codex forks stay in the parent's worktree; create a clean sub-session to work in another one",
                ),
                (
                    json!({"parentSessionId": "cx", "subSessionKind": "forked", "program": "codex", "worktreeMode": "new"}),
                    "Codex forks stay in the parent's worktree; create a clean sub-session to work in another one",
                ),
                (
                    json!({"title": " Busy "}),
                    "an active session named \"Busy\" already exists in this repo",
                ),
                (
                    json!({"parentSessionId": "p", "title": "Parent / tests"}),
                    "an active session named \"Parent / tests\" already exists in this repo",
                ),
                // A child named alike under another parent does not clash (refused later, for its base branch).
                (
                    json!({"parentSessionId": "busy", "title": "tests", "baseBranch": "main"}),
                    "A base branch applies only to a new worktree",
                ),
                (
                    json!({"baseBranch": "main"}),
                    "A base branch applies only to a new worktree",
                ),
                (
                    json!({"baseBranch": "main", "worktreeMode": "existing"}),
                    "A base branch applies only to a new worktree",
                ),
                (json!({"handoffFromSessionId": "gone"}), "Session does not exist"),
            ];
            for (fields, expected) in cases {
                assert_eq!(
                    error(daemon.create_session(input(fields.clone())).await),
                    expected,
                    "{fields}"
                );
            }
            // Any session may start on a line, a sub-session sharing its parent's worktree included: the line is looked
            // up (`/r` is no repository).
            for fields in [
                json!({"taskId": "t1", "parentSessionId": "p", "worktreeMode": "new"}),
                json!({"taskId": "t1", "parentSessionId": "p"}),
            ] {
                let looked_up = error(daemon.create_session(input(fields.clone())).await);
                assert!(
                    looked_up.starts_with("Command failed: git -C /r rev-parse"),
                    "{fields}: {looked_up}"
                );
            }
            assert_eq!(daemon.all_sessions().len(), 5);
            assert!(daemon.sessions.borrow().preparing.is_empty());
        });
    }

    #[test]
    fn an_orchestrator_is_a_top_level_claude_session_in_the_checkout_and_several_may_run() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let daemon = daemon(dir.path());
            daemon
                .launch
                .borrow_mut()
                .program_command_cache
                .insert(ProgramKey::Claude, "claude".into());
            put(
                &daemon,
                record(json!({"id": "p", "title": "Parent", "status": "running"})),
            );
            let orchestrator = |fields: Value| {
                let mut fields = fields;
                fields["role"] = json!("orchestrator");
                input(fields)
            };
            let top_level = "The orchestrator is a top-level session of its own: no parent, fork, handoff or task";
            let no_worktree = "The orchestrator runs without a worktree, in the repository's checkout";
            for (fields, expected) in [
                (
                    json!({"program": "codex"}),
                    "The orchestrator runs on Claude only for now, not Codex",
                ),
                (
                    json!({"program": "pi"}),
                    "The orchestrator runs on Claude only for now, not Pi",
                ),
                (json!({"parentSessionId": "p", "subSessionKind": "clean"}), top_level),
                (json!({"taskId": "t1"}), top_level),
                (json!({"worktreeMode": "new"}), no_worktree),
                (
                    json!({"worktreeMode": "existing", "existingWorktreePath": "/w"}),
                    no_worktree,
                ),
                (json!({"cwd": "/r/sub"}), no_worktree),
            ] {
                assert_eq!(
                    error(daemon.create_session(orchestrator(fields.clone())).await),
                    expected,
                    "{fields}"
                );
            }
            // Several run at once, one per idea: another running in the repository does not stop a new one.
            put(
                &daemon,
                record(json!({"id": "live", "title": "Rework auth", "role": "orchestrator", "status": "running"})),
            );
            let created = daemon
                .create_session(orchestrator(json!({"title": " "})))
                .await
                .unwrap();
            assert_eq!(created.title, "Orchestrator");
            assert_eq!(created.role, Some(SessionRole::Orchestrator));
            assert_eq!(created.parent_session_id, None);
            assert_eq!(created.requested_worktree_mode, Some(WorktreeMode::None));
            let second = daemon
                .create_session(orchestrator(json!({"title": "Login UI"})))
                .await
                .unwrap();
            assert_eq!(second.role, Some(SessionRole::Orchestrator));
            // The role is read from a `create` as sent; an unknown one is refused.
            let refused = daemon
                .create_session_request(
                    Some(&json!({"title": "x", "program": "claude", "cwd": "/r",
                    "repoRoot": "/r", "role": "boss"})),
                    None,
                )
                .await;
            assert_eq!(error(refused), "Unknown role boss");
        });
    }

    #[test]
    fn removing_a_parent_keeps_its_name_in_its_children() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            // Removing persists: state.json goes to this home, never the real one.
            let _home = Home::set(dir.path());
            let daemon = daemon(dir.path());
            put(&daemon, record(json!({"id": "root", "title": "Root"})));
            put(
                &daemon,
                record(json!({"id": "p", "title": "Parent", "parentSessionId": "root"})),
            );
            put(
                &daemon,
                record(json!({"id": "c", "title": "child", "parentSessionId": "p"})),
            );
            put(
                &daemon,
                record(json!({"id": "g", "title": "grand", "parentSessionId": "c"})),
            );
            put(
                &daemon,
                record(json!({"id": "other", "title": "other", "parentSessionId": "root"})),
            );
            daemon.remove_session("p").await.unwrap();
            let title = |id: &str| daemon.get_session(id).unwrap().title.clone();
            // The child takes the path it had; deeper sessions and other branches keep their own names.
            assert_eq!(title("c"), "Root / Parent / child");
            assert_eq!(title("g"), "grand");
            assert_eq!(title("other"), "other");
            let path = |id: &str| daemon.session_path(&daemon.get_session(id).unwrap());
            assert_eq!(path("c"), "Root / Parent / child");
            assert_eq!(path("g"), "Root / Parent / child / grand");
            // Saved as shown.
            let saved: Value =
                serde_json::from_str(&std::fs::read_to_string(dir.path().join("state.json")).unwrap()).unwrap();
            let saved_title = saved["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|session| session["id"] == "c")
                .map(|session| session["title"].clone());
            assert_eq!(saved_title, Some(json!("Root / Parent / child")));
        });
    }

    #[test]
    fn restarting_refuses_what_it_cannot_relaunch() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let daemon = daemon(dir.path());
            let restart = |id: &'static str, mode: RestartMode| {
                let daemon = daemon.clone();
                async move { error(daemon.restart_session(id, 80, 24, Some(mode), None).await) }
            };
            let resume = RestartMode::Resume;
            assert_eq!(restart("gone", resume).await, "session does not exist");
            put(&daemon, record(json!({"id": "running", "status": "running"})));
            assert_eq!(restart("running", resume).await, "session is already running");
            put(&daemon, record(json!({"id": "prep"})));
            daemon.sessions.borrow_mut().preparing.insert("prep".into());
            assert_eq!(
                restart("prep", resume).await,
                "Worktree preparation is still finishing; wait before retrying"
            );
            put(
                &daemon,
                record(
                    json!({"id": "deleted", "worktree": {"mode": "managed", "path": "/wt", "deletedAt": "2026-01-01T00:00:00.000Z"}}),
                ),
            );
            assert_eq!(
                restart("deleted", resume).await,
                "cannot restart session because its worktree was deleted"
            );
            put(
                &daemon,
                record(
                    json!({"id": "unprepared", "program": "codex", "launchId": "l1", "requestedWorktreeMode": "new", "worktree": {"mode": "none"}}),
                ),
            );
            assert_eq!(
                restart("unprepared", resume).await,
                "Worktree preparation did not complete. Create a new session to retry instead of launching in the original checkout."
            );
            put(
                &daemon,
                record(
                    json!({"id": "noref", "program": "codex", "launchId": "l1", "agentStartedAt": "2026-01-01T00:00:00.000Z"}),
                ),
            );
            assert_eq!(
                restart("noref", resume).await,
                "Codex conversation ID is unknown. Use S for a fresh session, or enable trusted Codex hooks before starting new sessions."
            );
            put(
                &daemon,
                record(
                    json!({"id": "missing", "program": "codex", "launchId": "l1", "agentStartedAt": "2026-01-01T00:00:00.000Z",
                    "agentSessionRef": {"provider": "codex", "kind": "id", "value": "c1"}}),
                ),
            );
            daemon
                .launch
                .borrow_mut()
                .program_command_cache
                .insert(deckhand_protocol::data::ProgramKey::Codex, "codex".into());
            assert_eq!(
                restart("missing", RestartMode::Fresh).await,
                "Codex (codex) is not installed or not on PATH; install it (deckhand setup) and press s again"
            );
            // Nothing was recorded.
            let untouched = daemon.require_session("missing").unwrap();
            assert_eq!(untouched.status, SessionStatus::Exited);
            assert_eq!(untouched.launch_id.as_deref(), Some("l1"));
        });
    }

    #[test]
    fn sessions_done_a_week_ago_are_archived_by_themselves() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let _home = Home::set(dir.path());
            let daemon = daemon(dir.path());
            let old = "2026-01-01T00:00:00.000Z";
            put(
                &daemon,
                record(json!({"id": "done", "status": "exited", "updatedAt": old, "doneAt": old})),
            );
            put(
                &daemon,
                record(json!({"id": "exited", "status": "exited", "updatedAt": old})),
            );
            put(
                &daemon,
                record(json!({"id": "running", "status": "running", "updatedAt": old, "doneAt": old})),
            );
            // In a merged worktree, as M or merge detection marks it.
            let worktree: Ordered<WorktreeRecord> = serde_json::from_value(json!({
                "id": "w1", "path": "/wt", "createdAt": old, "mergedAt": old
            }))
            .unwrap();
            daemon.worktrees.borrow_mut().records.insert("w1".into(), worktree);
            // Held as the daemon holds it, its worktree's marker projected onto it.
            daemon.set_session(record(json!({"id": "merged", "status": "exited", "updatedAt": old,
                "worktree": {"mode": "managed", "path": "/wt", "id": "w1"}})));
            // No auto_archive_days in config.json: a week.
            daemon.auto_archive().await;
            let archived = |id: &str| daemon.require_session(id).unwrap().archived_at.is_some();
            assert!(archived("done") && archived("merged"));
            assert!(!archived("exited") && !archived("running"));
            // A brings one back for good: unarchiving touches it, so the next round leaves it.
            daemon
                .handle_archive_session(&ArchiveSession {
                    request_id: "r".into(),
                    session_id: "done".into(),
                    archived: false,
                })
                .await
                .unwrap();
            daemon.auto_archive().await;
            assert!(!archived("done"));
        });
    }

    #[test]
    fn a_session_stopped_to_be_restarted_carries_what_it_showed_before_its_exit() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let _home = Home::set(dir.path());
            let daemon = daemon(dir.path());
            let ended = json!({"state": "response-ended", "event": "Stop", "at": "2026-01-01T10:00:00.000Z"});
            let went_idle = "2026-01-01T09:00:00.000Z";
            for id in ["unread", "idle", "stopped"] {
                let attention = if id == "idle" { Value::Null } else { ended.clone() };
                put(
                    &daemon,
                    record(
                        json!({"id": id, "status": "running", "attention": attention, "agentStatus": "idle",
                        "agentStatusUpdatedAt": went_idle}),
                    ),
                );
            }
            for id in ["unread", "idle"] {
                daemon.sessions.borrow_mut().restarting.insert(id.to_owned());
            }
            for id in ["unread", "idle", "stopped"] {
                daemon.handle_worker_session_exit(id, Some(0), None, "").await.unwrap();
            }
            let attention = |id: &str| daemon.require_session(id).unwrap().attention.clone().unwrap();
            let unread = attention("unread");
            assert_eq!(
                (unread.state, unread.carried, unread.at.as_str()),
                (
                    AttentionState::ResponseEnded,
                    Some(Carried::Unread),
                    "2026-01-01T10:00:00.000Z"
                )
            );
            // When it went idle, not when it exited.
            let idle = attention("idle");
            assert_eq!((idle.carried, idle.at.as_str()), (Some(Carried::Idle), went_idle));
            assert!(
                daemon
                    .require_session("idle")
                    .unwrap()
                    .agent_status_updated_at
                    .as_deref()
                    > Some(went_idle)
            );
            // Stopped for good (`x`): its exit is recorded as it always was.
            assert_eq!(attention("stopped").carried, None);
        });
    }

    #[test]
    fn reading_a_carried_reply_takes_its_said_line_out_of_state_json() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let _home = Home::set(dir.path());
            let daemon = daemon(dir.path());
            let carried = json!({"state": "response-ended", "event": "Stop", "at": "2026-01-01T00:00:00.000Z",
                "reason": {"kind": "message", "text": "said: All tests pass."}, "carried": "unread"});
            put(
                &daemon,
                record(json!({"id": "s", "status": "running", "attention": carried})),
            );
            let stored_reason = || {
                let state: Value =
                    serde_json::from_str(&std::fs::read_to_string(dir.path().join("state.json")).unwrap()).unwrap();
                state["sessions"][0]["attention"]["reason"]["text"].clone()
            };
            daemon.persist().await.unwrap();
            assert_eq!(stored_reason(), json!("said: All tests pass."));
            let read = SetReplyRead {
                request_id: "r".into(),
                session_id: "s".into(),
                read: true,
            };
            daemon.handle_set_reply_read(&read).await.unwrap();
            assert_eq!(stored_reason(), Value::Null);
            // Held in memory, as any reply's is.
            let held = daemon.require_session("s").unwrap();
            assert!(held.attention.as_ref().unwrap().reason.is_some());
        });
    }

    #[test]
    fn set_reply_read_records_when_the_reply_was_read_and_clears_it() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let _home = Home::set(dir.path());
            let daemon = daemon(dir.path());
            let ended = json!({"state": "response-ended", "event": "Stop", "at": "2026-01-01T00:00:00.000Z"});
            put(
                &daemon,
                record(json!({"id": "s", "status": "running", "attention": ended})),
            );
            let set = |read: bool| SetReplyRead {
                request_id: "r".into(),
                session_id: "s".into(),
                read,
            };
            let read = daemon.handle_set_reply_read(&set(true)).await.unwrap();
            assert!(read.reply_read_at.as_deref() > Some("2026-01-01T00:00:00.000Z"));
            assert_eq!(daemon.require_session("s").unwrap().reply_read_at, read.reply_read_at);
            let unread = daemon.handle_set_reply_read(&set(false)).await.unwrap();
            assert_eq!(unread.reply_read_at, None);
            assert_eq!(daemon.require_session("s").unwrap().reply_read_at, None);
            let gone = SetReplyRead {
                session_id: "gone".into(),
                ..set(true)
            };
            assert_eq!(
                error(daemon.handle_set_reply_read(&gone).await),
                "Session does not exist"
            );
        });
    }

    #[test]
    fn requests_on_missing_or_wrong_state_sessions_fail_with_the_ts_text() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let daemon = daemon(dir.path());
            put(&daemon, record(json!({"id": "running", "status": "running"})));
            put(&daemon, record(json!({"id": "done"})));
            let request = |id: &str| SessionRequest {
                request_id: "r".into(),
                session_id: id.into(),
            };
            assert_eq!(
                error(daemon.kill_session("gone", KillOptions::default()).await),
                "Session does not exist"
            );
            assert_eq!(
                error(daemon.kill_session("running", KillOptions::default()).await),
                "session is not running"
            );
            assert_eq!(error(daemon.remove_session("gone").await), "session does not exist");
            assert_eq!(
                error(daemon.remove_session("running").await),
                "kill the session before removing it"
            );
            assert_eq!(
                error(daemon.handle_cancel_start(&request("gone")).await),
                "Session does not exist"
            );
            assert_eq!(
                error(daemon.handle_cancel_start(&request("done")).await),
                "Session is not starting"
            );
            let done = SetSessionDone {
                request_id: "r".into(),
                session_id: "gone".into(),
                done: true,
            };
            assert_eq!(
                error(daemon.handle_set_session_done(&done).await),
                "Session does not exist"
            );
            let archive = ArchiveSession {
                request_id: "r".into(),
                session_id: "gone".into(),
                archived: true,
            };
            assert_eq!(
                error(daemon.handle_archive_session(&archive).await),
                "Session does not exist"
            );
            let export = ExportHandoff {
                request_id: "r".into(),
                session_id: "gone".into(),
                include_output: None,
            };
            assert_eq!(
                error(daemon.handle_export_handoff(&export).await),
                "Session does not exist"
            );
            let remove = Remove {
                request_id: "r".into(),
                session_id: "gone".into(),
                move_note: None,
                caller: None,
            };
            assert_eq!(error(daemon.handle_remove(&remove).await), "session does not exist");
        });
    }

    #[test]
    fn exits_and_failures_of_other_launches_change_nothing() {
        local(async {
            let dir = tempfile::tempdir().unwrap();
            let daemon = daemon(dir.path());
            put(&daemon, record(json!({"id": "done", "lastPreview": "kept"})));
            put(
                &daemon,
                record(json!({"id": "starting", "status": "starting", "launchId": "now"})),
            );
            put(&daemon, session("running", "/r", "/r"));
            daemon
                .handle_worker_session_exit("done", Some(1), None, "")
                .await
                .unwrap();
            daemon
                .handle_worker_session_exit("gone", Some(1), None, "")
                .await
                .unwrap();
            assert_eq!(
                daemon.require_session("done").unwrap().last_preview.as_deref(),
                Some("kept")
            );
            let failure = DhError::msg("boom");
            daemon
                .fail_starting_session("starting", &failure, Some("earlier"))
                .await
                .unwrap();
            daemon.fail_starting_session("running", &failure, None).await.unwrap();
            daemon.fail_starting_session("gone", &failure, None).await.unwrap();
            assert_eq!(
                daemon.require_session("starting").unwrap().status,
                SessionStatus::Starting
            );
            assert_eq!(
                daemon.require_session("running").unwrap().status,
                SessionStatus::Running
            );
        });
    }

    #[test]
    fn literal_orders_keep_undefined_keys_in_place() {
        let mut base = Ordered::with_order(
            record(json!({"id": "x"})).into_inner(),
            literal_order(&[
                "id",
                "handoffPath",
                "title",
                "program",
                "command",
                "cwd",
                "repoRoot",
                "status",
                "createdAt",
                "updatedAt",
            ]),
        );
        assign(&mut base, "handoffPath");
        base.handoff_path = Some("/h.md".into());
        assign(&mut base, "lastPreview");
        base.last_preview = Some(String::new());
        let text = serde_json::to_string(&base).unwrap();
        assert!(
            text.starts_with(r#"{"id":"x","handoffPath":"/h.md","title":"s","#),
            "{text}"
        );
        assert!(text.ends_with(r#""lastPreview":""}"#), "{text}");

        let running = record(json!({"id": "x", "pid": 4, "agentVersion": "1.0"}));
        let held = record(json!({"id": "x", "status": "starting", "pid": 3, "launchId": "l"}));
        let merged = spread(&running, &held).unwrap();
        assert_eq!(merged.pid, Some(3));
        assert_eq!(merged.agent_version.as_deref(), Some("1.0"));
        assert_eq!(merged.launch_id.as_deref(), Some("l"));
        assert_eq!(merged.status, SessionStatus::Starting);
    }

    /// `{...runningSession, ...current}` where the daemon cleared a key (`{...session, doneAt: undefined}`) while the
    /// worker started the agent: the own key holding `undefined` wins, so the worker's stale value does not come back.
    #[test]
    fn spread_lets_keys_cleared_to_undefined_override_the_base() {
        let running = record(json!({
            "id": "x",
            "status": "running",
            "pid": 4,
            "doneAt": "2026-01-02T00:00:00.000Z",
            "archivedAt": "2026-01-03T00:00:00.000Z",
        }));
        let mut held = record(json!({
            "id": "x",
            "status": "starting",
            "doneAt": "2026-01-02T00:00:00.000Z",
            "archivedAt": "2026-01-03T00:00:00.000Z",
        }));
        assign(&mut held, "doneAt");
        held.done_at = None;
        assign(&mut held, "archivedAt");
        held.archived_at = None;
        let mut merged = spread(&running, &held).unwrap();
        assert_eq!(merged.done_at, None, "doneAt resurrected");
        assert_eq!(merged.archived_at, None, "archivedAt resurrected");
        assert_eq!(merged.pid, Some(4));
        assert_eq!(merged.status, SessionStatus::Starting);

        // The cleared keys stay own keys in base's places: setting one later keeps that position, as in JS.
        merged.done_at = Some("later".into());
        let text = serde_json::to_string(&merged).unwrap();
        let done = text.find(r#""doneAt""#).unwrap();
        let pid = text.find(r#""pid""#).unwrap();
        assert!(done > pid, "{text}");
        assert!(!text.contains("archivedAt"), "{text}");

        // A key only over holds as undefined overrides too, and base's other keys keep their values.
        let based = record(json!({"id": "x", "startPrompt": "go", "agentVersion": "1.0"}));
        let mut cleared = record(json!({"id": "x"}));
        assign(&mut cleared, "startPrompt");
        cleared.start_prompt = None;
        let merged = spread(&based, &cleared).unwrap();
        assert_eq!(merged.start_prompt, None);
        assert_eq!(merged.agent_version.as_deref(), Some("1.0"));

        // An over with no recorded order (built on the Rust side) overrides only with the keys it holds.
        let plain = Ordered::new(record(json!({"id": "x", "status": "starting"})).into_inner());
        let merged = spread(&based, &plain).unwrap();
        assert_eq!(merged.start_prompt.as_deref(), Some("go"));
    }
}
