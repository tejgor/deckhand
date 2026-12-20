//! Wire data types: sessions, panes, worktrees, agent signals, project config and its documents, settings, changes,
//! tasks.
//!
//! Field order is the order the TS code that builds each object writes its keys (object literal order, spreads
//! included), which is what `JSON.stringify` puts on the wire; it often differs from the interface's declaration
//! order. Records whose key order depends on their history are carried as [`Ordered`] by the messages that hold them.
//! `?: T | null` fields are `Option<Option<T>>` (absent / null / value).

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use serde_with::skip_serializing_none;

use crate::order::Ordered;
use crate::screen::PreviewScreen;

/// Declares a string union: an enum whose variants (de)serialise as the given strings.
macro_rules! string_union {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $($(#[$vmeta])* #[serde(rename = $text)] $variant,)+
        }
        impl $name {
            /// Every value, in the TS declaration order.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            /// The wire string.
            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text,)+ }
            }
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.as_str()) }
        }
    };
}
pub(crate) use string_union;

/// A JS number that may be fractional: serialised the way `JSON.stringify` writes it (integral values without `.0`).
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Default)]
pub struct JsNumber(pub f64);

impl JsNumber {
    /// `JSON.stringify` of the number (non-finite values are written as `null`, as JS does).
    pub fn to_js_string(self) -> String {
        let n = self.0;
        if !n.is_finite() {
            return "null".to_owned();
        }
        if n == 0.0 {
            return "0".to_owned();
        }
        if n.fract() == 0.0 && n.abs() < 1e21 {
            return format!("{n:.0}");
        }
        // Shortest round-trip digits with a signed exponent, as JS writes them.
        serde_json::Number::from_f64(n)
            .map(|number| number.to_string())
            .unwrap_or_default()
    }
}

impl Serialize for JsNumber {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let n = self.0;
        if n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_992.0 {
            // Exact: |n| <= 2^53.
            #[allow(clippy::cast_possible_truncation)]
            return serializer.serialize_i64(n as i64);
        }
        if !n.is_finite() {
            return serializer.serialize_unit();
        }
        serializer.serialize_f64(n)
    }
}

impl<'de> Deserialize<'de> for JsNumber {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        f64::deserialize(deserializer).map(JsNumber)
    }
}

string_union!(ProgramKey { Claude = "claude", Pi = "pi", Codex = "codex", Agy = "agy" });
string_union!(SessionStatus { Starting = "starting", Running = "running", Exited = "exited" });
string_union!(AgentActivityStatus { Unknown = "unknown", Active = "active", Idle = "idle" });
string_union!(WorktreeMode { None = "none", New = "new", Existing = "existing" });
string_union!(SessionWorktreeMode { None = "none", Managed = "managed", Attached = "attached" });
string_union!(AttachTarget { Agent = "agent", Terminal = "terminal", Git = "git", Dev = "dev", Action = "action" });
string_union!(RightPaneTab { Preview = "preview", Terminal = "terminal", Git = "git", Dev = "dev", Notes = "notes" });
string_union!(WorktreeMergeMode { Merge = "merge", Squash = "squash" });
string_union!(RestartMode { Resume = "resume", Fresh = "fresh" });
string_union!(WorktreeOrigin { Created = "created", Existing = "existing", Selected = "selected" });
string_union!(WorktreeCreator {
    /// A repository creation script made it (worktrees from before Deckhand stopped running those; still read).
    Script = "script",
    Fallback = "fallback",
    Picker = "picker",
});
string_union!(MergeDetected { Ancestor = "ancestor", Pr = "pr" });
string_union!(SubSessionKind { Clean = "clean", Forked = "forked" });
string_union!(
    /// Not in the TS: what a session is for, beyond its work. The orchestrator plans and dispatches sessions
    /// (`deckhand plan apply`) and never implements.
    SessionRole { Orchestrator = "orchestrator" }
);
string_union!(
    /// Not in the TS: where an orchestrator plan's session works: a new worktree, its parent's (`same`), none (the
    /// launch checkout) or an existing worktree of the repository (a plan names it by its path; validated, the path is
    /// [`PlanSession::worktree_path`]).
    PlanWorktree { New = "new", Same = "same", None = "none", Existing = "existing" }
);
string_union!(
    /// Not in the TS: how a pending plan ended: approved (`enter` in Deckhand), rejected (cancelled: `x` twice), or
    /// dropped unanswered (its orchestrator exited or was removed).
    PlanDecision { Approved = "approved", Rejected = "rejected", Dropped = "dropped" }
);
string_union!(
    /// Not in the TS: what creating an approved plan came to: everything created, or stopped at an entry that could
    /// not be created (what was created before it stays).
    PlanStatus { Created = "created", Failed = "failed" }
);
string_union!(AgentSessionRefKind { Name = "name", Path = "path", Id = "id" });
string_union!(
    /// agentSignals.ts AttentionState.
    AttentionState {
        Unknown = "unknown",
        Working = "working",
        NeedsInput = "needs-input",
        ResponseEnded = "response-ended",
        Failed = "failed",
        Limited = "limited",
    }
);
string_union!(AttentionReasonKind {
    Question = "question",
    Plan = "plan",
    Permission = "permission",
    Message = "message",
    Failure = "failure",
    Notice = "notice",
});
string_union!(ExitReason { Stopped = "stopped", Failed = "failed", Completed = "completed", Interrupted = "interrupted" });
string_union!(
    /// Not in the TS: what a session was doing when its daemon stopped (a restart, a crash, a reboot), as the next
    /// daemon read it from state.json before marking the session interrupted.
    InterruptedWhile {
        Working = "working",
        NeedsInput = "needs-input",
        Idle = "idle",
    }
);
string_union!(
    /// Not in the TS: what a relaunched session showed before it was relaunched (`s`, a controlled restart, a resume
    /// after the daemon restarted), carried over as its attention until real activity: a reply you had not read, a
    /// question or permission it waited on you for (now an unread reply too, since the agent no longer asks), or idle
    /// (the attention's `at` is then when it went idle, which the Idle section orders by).
    Carried {
        Unread = "unread",
        NeedsInput = "needs-input",
        Idle = "idle",
    }
);
string_union!(SetupState {
    Pending = "pending",
    Running = "running",
    Failed = "failed",
    Cancelled = "cancelled",
    Complete = "complete",
});
string_union!(BranchFrom { Current = "current", Default = "default", Origin = "origin" });
string_union!(TargetOperation {
    Merge = "merge",
    Rebase = "rebase",
    CherryPick = "cherry-pick",
    Revert = "revert",
    Conflicts = "conflicts",
});
string_union!(WorktreeMissing { Prunable = "prunable", Unlisted = "unlisted" });
string_union!(WorktreeInUse { This = "this", Other = "other" });
string_union!(WorktreeRemoved { Deleted = "deleted", Pruned = "pruned", Forgotten = "forgotten" });
string_union!(
    /// Which kind of note a [`NoteRef`] names: a session's note, a line's note, a line's brief, or a repository's
    /// scratchpad.
    WorkNoteKind {
        Session = "session",
        Line = "line",
        Brief = "brief",
        Scratchpad = "scratchpad",
    }
);
string_union!(StageMode { Stage = "stage", Unstage = "unstage" });
string_union!(MoveDirection { Up = "up", Down = "down" });
string_union!(ResolveMergeAction { Keep = "keep", Abort = "abort" });
string_union!(ConfigTargetKind { Global = "global", Repository = "repository" });
string_union!(SaveTrust { Kept = "kept", Created = "created", Unreviewed = "unreviewed" });
string_union!(SettingSource {
    Repo = "repo",
    Global = "global",
    LegacyDevCommand = "legacy dev_command",
    BuiltInDefault = "built-in default",
    NotSet = "not set",
});
string_union!(RepositoryState {
    Trusted = "trusted",
    Untrusted = "untrusted",
    Absent = "absent",
    Invalid = "invalid",
    Bare = "bare",
    None = "none",
});
string_union!(CodexHookState { Missing = "missing", Other = "other" });
string_union!(CandidateKind { Dir = "dir", File = "file", Symlink = "symlink" });
string_union!(CandidateSuggestion { Link = "link", Skip = "skip" });
string_union!(CandidateConfigured { Symlink = "symlink", Files = "files" });
string_union!(ChangeGroup {
    Conflicts = "conflicts",
    Staged = "staged",
    Unstaged = "unstaged",
    Untracked = "untracked",
    /// Not in the TS: a file the branch's commits changed since its base.
    Committed = "committed",
});
string_union!(CleanupFileState { Changed = "changed", Untracked = "untracked", Ignored = "ignored" });
string_union!(PrChecks { Passing = "passing", Pending = "pending", Failing = "failing", Unknown = "unknown" });
string_union!(TaskAuto {
    Merge = "merge",
    Done = "done",
    /// Ticked because every line under it was ticked (roll-up); reopening one of those lines reopens it.
    Lines = "lines",
});

// ---------------------------------------------------------------------------------------------------------------
// Sessions (types.ts)

#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentSessionRef {
    pub provider: ProgramKey,
    pub kind: AgentSessionRefKind,
    pub value: String,
    /// Keys this version does not know (kept, as the TS spreads keep them).
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// Worktree settings links applied when the worktree was created (worktreeLinks.ts LinkResult).
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorktreeLinks {
    pub linked: Vec<String>,
    pub notes: Vec<String>,
    /// Keys this version does not know (kept, as the TS spreads keep them).
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// types.ts SessionWorktreeRecord. Order: creation literal (git.ts), then baseRef and id as the daemon adds them,
/// then the projected target (`targetWorktreeId`, `targetBranch`, `retargetedFrom`), then the projected markers in
/// WORKTREE_MARKERS order.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorktreeRecord {
    pub mode: SessionWorktreeMode,
    pub path: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub is_main: Option<bool>,
    pub origin: Option<WorktreeOrigin>,
    pub creator: Option<WorktreeCreator>,
    pub name: Option<String>,
    pub links: Option<WorktreeLinks>,
    pub base_ref: Option<String>,
    pub id: Option<String>,
    /// Not in the TS: projected from the worktree record (`WorktreeRecord::target_worktree_id`), never stored here.
    pub target_worktree_id: Option<String>,
    /// Not in the TS: projected from the worktree record (`WorktreeRecord::target_branch`), never stored here.
    pub target_branch: Option<String>,
    /// Not in the TS: projected from the worktree record (`WorktreeRecord::retargeted_from`), never stored here.
    pub retargeted_from: Option<String>,
    pub merged_at: Option<String>,
    pub merge_mode: Option<WorktreeMergeMode>,
    pub merge_target_branch: Option<String>,
    pub merge_source_ref: Option<String>,
    pub merge_source_sha: Option<String>,
    pub merge_marked_manually: Option<bool>,
    pub merge_detected: Option<MergeDetected>,
    pub deleted_at: Option<String>,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl SessionWorktreeRecord {
    pub fn new(mode: SessionWorktreeMode) -> Self {
        SessionWorktreeRecord {
            mode,
            path: None,
            branch: None,
            head: None,
            is_main: None,
            origin: None,
            creator: None,
            name: None,
            links: None,
            base_ref: None,
            id: None,
            target_worktree_id: None,
            target_branch: None,
            retargeted_from: None,
            merged_at: None,
            merge_mode: None,
            merge_target_branch: None,
            merge_source_ref: None,
            merge_source_sha: None,
            merge_marked_manually: None,
            merge_detected: None,
            deleted_at: None,
            extra: IndexMap::new(),
        }
    }
}

/// The merge and deletion markers of a worktree (types.ts WorktreeMarkers), in WORKTREE_MARKERS order.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMarkers {
    pub merged_at: Option<String>,
    pub merge_mode: Option<WorktreeMergeMode>,
    pub merge_target_branch: Option<String>,
    pub merge_source_ref: Option<String>,
    pub merge_source_sha: Option<String>,
    pub merge_marked_manually: Option<bool>,
    pub merge_detected: Option<MergeDetected>,
    pub deleted_at: Option<String>,
}

/// agentSignals.ts AttentionReason: held in memory only, never persisted, except on an attention carried over a relaunch
/// while its reply is unread (see [`SessionAttention::carried`]).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttentionReason {
    pub kind: AttentionReasonKind,
    pub text: String,
    pub options: Option<Vec<String>>,
}

/// SessionRecord.attention: the latest agent signal.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionAttention {
    pub state: AttentionState,
    pub event: String,
    pub at: String,
    pub reason: Option<AttentionReason>,
    /// Not in the TS: set when a relaunch carried this attention over (a restart is not activity): what the session
    /// showed before it. Any signal of the new launch but `SessionStart`, an interrupt or the idle prompt replaces it.
    /// While its reply is unread, state.json keeps its `reason` too.
    pub carried: Option<Carried>,
    /// Keys this version does not know (kept, as the TS spreads keep them).
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// SessionRecord.setup: the setup command's progress.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetup {
    pub command: String,
    pub state: SetupState,
    pub output: String,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub exit_code: Option<Option<i64>>,
    /// Keys this version does not know (kept, as the TS spreads keep them).
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// A note file as the daemon last read it (types.ts NoteFile).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteFile {
    pub path: String,
    pub revision: String,
    pub too_large: Option<bool>,
}

/// A note a request is about: a session's (`id` its session ID), a line's note or brief (`id` the line ID), or a
/// repository's scratchpad (`id` the list key, [`TasksDoc::key`]).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NoteRef {
    pub kind: WorkNoteKind,
    pub id: String,
}

/// A note as the daemon has it now: what `save-note` answers, `watch-tasks` lists (line notes, briefs and the
/// scratchpad) and `work-note-updated` pushes. Empty `text`: there is no such note (yet, or any more).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkNote {
    pub kind: WorkNoteKind,
    pub id: String,
    /// Its file (it may not exist yet).
    pub path: String,
    /// A brief's text leaves out its bookkeeping line (`from`, `at`).
    pub text: String,
    /// What a save must name to replace it (of the whole file, a brief's bookkeeping line included).
    pub revision: String,
    pub too_large: Option<bool>,
    /// A brief: who wrote it (`◎ Orchestrator`, `you`).
    pub from: Option<String>,
    /// A brief: when it was written (ISO-8601).
    pub at: Option<String>,
}

/// types.ts SessionRecord. Order: the create literal (daemon.ts createSession), then keys in the order a session's
/// life usually adds them. Its real key order is history-dependent: messages carry it as `Ordered<SessionRecord>`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: String,
    pub launch_id: Option<String>,
    pub title: String,
    pub program: ProgramKey,
    pub command: String,
    pub args: Option<Vec<String>>,
    pub cwd: String,
    pub repo_root: String,
    pub launch_cwd: Option<String>,
    pub launch_worktree_root: Option<String>,
    pub worktree: Option<SessionWorktreeRecord>,
    pub requested_worktree_mode: Option<WorktreeMode>,
    pub handoff_path: Option<String>,
    pub start_prompt: Option<String>,
    /// Not in the TS: the message sent as the agent's first, at its first launch (`create`'s `prompt`, as a handoff
    /// child's first message is); a draft is `start_prompt` instead.
    pub first_message: Option<String>,
    pub status: SessionStatus,
    pub agent_status: Option<AgentActivityStatus>,
    pub agent_status_updated_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub last_preview: Option<String>,
    pub parent_session_id: Option<String>,
    pub sub_session_kind: Option<SubSessionKind>,
    pub forked_from_session_id: Option<String>,
    pub forked_from_agent_session_ref: Option<AgentSessionRef>,
    /// Any JS number (TS writes back what it read; sessionOrder.ts orderValue reads a non-finite one as 0).
    pub sidebar_order: Option<JsNumber>,
    /// The session's own note (every session has one; `notes_file` names its file).
    pub notes: Option<String>,
    pub notes_file: Option<NoteFile>,
    pub agent_session_ref: Option<AgentSessionRef>,
    pub pid: Option<i64>,
    pub agent_version: Option<String>,
    pub agent_started_at: Option<String>,
    pub attention: Option<SessionAttention>,
    pub dev_running: Option<bool>,
    pub setup: Option<SessionSetup>,
    pub exit_reason: Option<ExitReason>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub exit_code: Option<Option<i64>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub exit_signal: Option<Option<i64>>,
    pub cleanup_error: Option<String>,
    pub done_at: Option<String>,
    pub archived_at: Option<String>,
    pub merged_at: Option<String>,
    pub merge_target_branch: Option<String>,
    pub merge_source_ref: Option<String>,
    pub merge_marked_manually: Option<bool>,
    /// Not in the TS: when you last read the session's reply (detached from its agent, or `u`); the reply that ended
    /// its last turn is read when this is not before `attention.at`. `u` clears it to mark the reply unread.
    pub reply_read_at: Option<String>,
    /// UI only: never sent by the daemon (derived from `reply_read_at` by `with_reply_read`).
    pub reply_read: Option<bool>,
    /// Not in the TS: a sub-session's path (`parent / child`), projected by the daemon and never saved. The daemon
    /// holds every parent; a client may not (a checkout's list leaves out parents that work elsewhere).
    pub path_title: Option<String>,
    /// Not in the TS: set on a session that was live when the previous daemon stopped, until it is resumed or the
    /// offer to resume it is dismissed (what it was doing then). Projected by the daemon and never saved.
    pub interrupted_while: Option<InterruptedWhile>,
    /// Not in the TS: the session whose `deckhand` command (or applied plan) started this one. Set by the daemon from
    /// the authenticated caller, never from a client's input; persisted. A record only: what a session may do to
    /// others (`--parent`, `kill`, `remove`) follows the tree (`parent_session_id`).
    pub spawned_by_session_id: Option<String>,
    /// Not in the TS: the session's role (an orchestrator, one per idea); persisted.
    pub role: Option<SessionRole>,
    /// Not in the TS: the model the session was created to launch on, passed at launches as `agent_model` decides
    /// (an in-session switch is not reflected); persisted.
    pub model: Option<String>,
    /// Not in the TS: the effort it was created to launch with (Pi: thinking level); persisted.
    pub effort: Option<String>,
    /// Keys this version does not know (kept, as the TS spreads keep them).
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// types.ts WorktreeInfoRecord (`list-worktrees`).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeInfoRecord {
    pub path: String,
    pub branch: String,
    pub head: String,
    pub is_main: bool,
}

/// One running session a worktree deletion would stop.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionTitle {
    pub id: String,
    pub title: String,
}

/// workspaceGit.ts CleanupFile.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CleanupFile {
    pub path: String,
    pub state: CleanupFileState,
}

/// workspaceGit.ts CleanupInspection (inspectWorkspaceCleanup literal order).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupInspection {
    pub safe: bool,
    pub reasons: Vec<String>,
    pub dirty_files: i64,
    pub untracked_files: i64,
    pub ignored_files: i64,
    pub files: Option<Vec<CleanupFile>>,
    pub unpublished_commits: Option<i64>,
    pub unmerged_commits: Option<i64>,
}

/// types.ts SessionCleanupInspection: `{...inspection, safe, structuralBlockers}`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCleanupInspection {
    #[serde(flatten)]
    pub inspection: CleanupInspection,
    pub structural_blockers: Vec<String>,
}

/// types.ts WorktreeCleanupInspection: the session inspection plus the sessions deleting it stops.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorktreeCleanupInspection {
    #[serde(flatten)]
    pub inspection: SessionCleanupInspection,
    pub running: Vec<SessionTitle>,
}

/// types.ts WorktreeOverviewEntry (daemon.ts worktreeOverview literal order).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeOverviewEntry {
    pub path: String,
    pub branch: String,
    pub head: String,
    pub is_main: bool,
    pub locked: Option<bool>,
    pub missing: Option<WorktreeMissing>,
    pub record_id: Option<String>,
    pub created_at: Option<String>,
    pub markers: Option<WorktreeMarkers>,
    pub session_ids: Vec<String>,
    pub running_ids: Vec<String>,
    pub in_use: Option<WorktreeInUse>,
    pub error: Option<String>,
    pub last_commit_at: Option<String>,
    pub ahead_of_default: Option<i64>,
    pub inspection: Option<CleanupInspection>,
}

/// types.ts WorktreeOverview.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeOverview {
    pub main_root: Option<String>,
    pub default_branch: Option<String>,
    pub entries: Vec<WorktreeOverviewEntry>,
    pub unchecked: Option<i64>,
    pub checked_at: String,
}

/// types.ts WorktreeDeleteResult.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDeleteResult {
    pub removed: WorktreeRemoved,
    pub branch_deleted: Option<String>,
    pub stopped: i64,
    pub archived: i64,
}

/// WorktreeMergeResult.committed: the worktree's changes committed before merging.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommittedChanges {
    pub files: i64,
    pub sha: String,
}

/// types.ts WorktreeMergeResult (git.ts mergeWorktreeIntoCurrent). Its literals place `committed` and `reason`
/// differently per outcome, so messages carry it as `Ordered<WorktreeMergeResult>`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMergeResult {
    pub mode: WorktreeMergeMode,
    pub source_ref: String,
    pub source_sha: Option<String>,
    pub target_branch: String,
    pub skipped: Option<bool>,
    pub conflicted: Option<bool>,
    pub conflicts: Option<Vec<String>>,
    pub conflict_count: Option<i64>,
    pub committed: Option<CommittedChanges>,
    pub reason: Option<String>,
    pub stdout: String,
    pub stderr: String,
    /// Open steps of the merged sessions' lines that moved up out of them (beside their line, marked `from`).
    pub lifted_steps: Option<i64>,
}

/// MergePreview.diff.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DiffStat {
    pub files: i64,
    pub insertions: i64,
    pub deletions: i64,
}

/// MergePreview.overlap.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MergeOverlap {
    pub committed: Vec<String>,
    pub uncommitted: Vec<String>,
}

/// A commit a merge would bring in (not in the TS): its short hash, commit time (Unix seconds) and subject. A bare
/// subject, as the TS sent, still reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MergeCommit {
    Detail { hash: String, time: i64, subject: String },
    Subject(String),
}

impl MergeCommit {
    pub fn subject(&self) -> &str {
        match self {
            MergeCommit::Detail { subject, .. } | MergeCommit::Subject(subject) => subject,
        }
    }
}

/// types.ts MergePreview (workspaceGit.ts getMergePreview literal order).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePreview {
    pub source_ref: String,
    pub source_sha: Option<String>,
    pub target_root: String,
    pub target_branch: Option<String>,
    pub target_is_main: bool,
    pub default_branch: Option<String>,
    pub commit_count: i64,
    pub commits: Vec<MergeCommit>,
    pub diff: DiffStat,
    pub uncommitted: i64,
    pub overlap: MergeOverlap,
    pub in_progress: Option<TargetOperation>,
}

/// A repository's list (types.ts TasksDoc): `key` names it (the hash of the repository's main checkout), `text` is
/// the file (`deckhand_core::task_list::TaskList::parse` reads it: lines, nesting, who is on what).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TasksDoc {
    pub key: String,
    pub path: String,
    pub text: String,
    pub revision: String,
    pub too_large: Option<bool>,
    /// Only in `watch-tasks`' answer: every line note and brief with text of the list's lines, and the scratchpad
    /// (always, for its path and revision). Later changes come as `work-note-updated`; a doc without `notes` leaves
    /// what a client holds as it is.
    pub notes: Option<Vec<WorkNote>>,
}

/// Not in the TS: one project of the All projects screen: a repository with all its checkouts, or a plain folder.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRecord {
    /// The same for every checkout of a repository (its task list's key); the checkout's path when it cannot be
    /// resolved.
    pub key: String,
    /// Where Deckhand opens the project: its main checkout (a bare repository: the checkout it was found from).
    pub root: String,
    /// The folder is gone or Git cannot read it: its sessions are listed, but it cannot be opened.
    pub missing: Option<bool>,
}

/// Not in the TS: a session with the project it is in (`watch-projects`, then `project-session-updated`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectSession {
    pub project: ProjectRecord,
    pub session: Ordered<SessionRecord>,
}

/// types.ts BranchList.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchList {
    pub branches: Vec<String>,
    pub current: Option<String>,
    pub default_branch: Option<String>,
    pub branch_from: BranchFrom,
}

/// `save-note`'s answer: `saved` false when the file had changed (nothing was written); `note` is the note as it is
/// now either way, and `session` the session as projected now when it is a session's note.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoteSaveResult {
    pub saved: bool,
    pub note: WorkNote,
    pub session: Option<Ordered<SessionRecord>>,
}

/// `promote-note-item`'s answer: the list with the new line (`lineId`), the note without the checkbox, and the
/// session as projected now when it was a session's note.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromoteNoteItemResult {
    pub tasks: TasksDoc,
    pub line_id: String,
    pub note: WorkNote,
    pub session: Option<Ordered<SessionRecord>>,
}

/// types.ts AgentVersionInfo (agentVersionCheck.ts snapshot literal order).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentVersionInfo {
    pub program: ProgramKey,
    pub installed: Option<String>,
    pub latest: Option<String>,
    pub path: Option<String>,
    pub checked_at: Option<String>,
    pub error: Option<String>,
    pub updating: Option<bool>,
    pub running: i64,
    pub outdated: i64,
}

/// types.ts AgentVersions: `Record<ProgramKey, AgentVersionInfo>` built in AGENT_PROGRAMS order.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentVersions {
    pub claude: AgentVersionInfo,
    pub pi: AgentVersionInfo,
    pub codex: AgentVersionInfo,
    /// Antigravity (`agy`).
    pub agy: AgentVersionInfo,
}

/// Not in the TS: one session's part of `restart-sessions`: `error` says why it was not resumed.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRestartOutcome {
    pub session_id: String,
    pub error: Option<String>,
}

/// types.ts AgentUpdateResult: `{program, ...outcome, versions}`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentUpdateResult {
    pub program: ProgramKey,
    pub ok: bool,
    #[serialize_always]
    pub exit_code: Option<i64>,
    pub command: String,
    pub output: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub versions: AgentVersions,
}

/// types.ts PreviewRecord (session worker snapshot literal order; `...scrollInfo` last, then `screen`).
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRecord {
    pub session_id: Option<String>,
    pub content: String,
    pub live: bool,
    pub status: Option<SessionStatus>,
    pub agent_status: Option<AgentActivityStatus>,
    pub scroll_offset: Option<i64>,
    pub max_scroll_offset: Option<i64>,
    /// Not in the TS: the same rows as `content` with their colours, the cursor and the input modes, only while a UI
    /// types to the agent in its Preview.
    pub screen: Option<PreviewScreen>,
}

/// The record shared by the workspace panes (types.ts TerminalRecord, GitRecord, DevRecord, ActionRecord): one shape
/// serves every pane, as in the daemon (`WorkspacePaneRecord`). Order: the worker's `record()` literal, then the
/// `sessionId`/`workspace` stamp the daemon appends; other literals differ, so messages carry `Ordered<PaneRecord>`.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneRecord {
    pub content: String,
    pub live: bool,
    pub cwd: Option<String>,
    pub command: Option<String>,
    pub name: Option<String>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub exit_code: Option<Option<i64>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub exit_signal: Option<Option<i64>>,
    /// Not in the TS: Dev's named processes (`devCommand` as a map), one PTY each, in the configured order. Absent for a
    /// single Dev command, whose output is the record's own `content`.
    pub processes: Option<Vec<DevProcessRecord>>,
    /// Not in the TS: the Terminal's shells, oldest first, while there is more than one. The first (id 0) is also
    /// the record's own `content` and `live`. Absent with a single shell.
    pub shells: Option<Vec<ShellRecord>>,
    /// Not in the TS: the first shell's styled screen, while a UI types into it.
    pub screen: Option<PreviewScreen>,
    pub session_id: Option<String>,
    pub workspace: Option<String>,
}

/// Not in the TS: one shell of a [`PaneRecord`] (the Terminal tab). Ids never change while it runs; the UI labels
/// shells by position. An extra shell that exits is gone; the first starts again on the next view.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellRecord {
    pub id: i64,
    pub content: String,
    pub live: bool,
    /// Its styled screen, while a UI types into it.
    pub screen: Option<PreviewScreen>,
}

/// Not in the TS: one named Dev process of a [`PaneRecord`]. A configured process that is not running has no
/// output and `live: false`.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevProcessRecord {
    pub name: String,
    pub content: String,
    pub live: bool,
    pub command: Option<String>,
    pub exit_code: Option<i64>,
    pub exit_signal: Option<i64>,
}

pub type TerminalRecord = PaneRecord;
pub type GitRecord = PaneRecord;
pub type DevRecord = PaneRecord;
pub type ActionRecord = PaneRecord;

/// The bracketed-paste state an attach mirrors.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalModes {
    pub bracketed_paste: bool,
}

/// What a worker answers to `attach`: its snapshot (a PreviewRecord for the agent, a PaneRecord for a workspace pane)
/// plus, while the PTY exists, `{terminalModes, initialFrame}`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachSnapshot {
    pub session_id: Option<String>,
    pub content: String,
    pub live: bool,
    pub cwd: Option<String>,
    pub command: Option<String>,
    pub name: Option<String>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub exit_code: Option<Option<i64>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub exit_signal: Option<Option<i64>>,
    pub status: Option<SessionStatus>,
    pub agent_status: Option<AgentActivityStatus>,
    pub scroll_offset: Option<i64>,
    pub max_scroll_offset: Option<i64>,
    pub terminal_modes: Option<TerminalModes>,
    pub initial_frame: Option<String>,
}

/// The daemon's answer to `attach` / `attach-<pane>`: `{...session, ...attachData}`. The snapshot's keys override the
/// session's in place (its `cwd` lands in the session's slot), so it is carried as `Ordered<AttachResult>`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachResult {
    /// The session, with the snapshot's `cwd`, `command` (a Dev or action pane's), `status`, `agentStatus`,
    /// `exitCode` and `exitSignal` overriding its own, as the spread does.
    #[serde(flatten)]
    pub session: SessionRecord,
    /// The agent snapshot's session ID.
    pub session_id: Option<String>,
    pub content: String,
    pub live: bool,
    pub name: Option<String>,
    pub scroll_offset: Option<i64>,
    pub max_scroll_offset: Option<i64>,
    pub terminal_modes: Option<TerminalModes>,
    pub initial_frame: Option<String>,
}

/// types.ts CreateSessionInput.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionInput {
    pub title: String,
    pub program: ProgramKey,
    pub cwd: String,
    pub repo_root: String,
    pub cols: i64,
    pub rows: i64,
    pub worktree_mode: Option<WorktreeMode>,
    pub existing_worktree_path: Option<String>,
    pub parent_session_id: Option<String>,
    pub sub_session_kind: Option<SubSessionKind>,
    pub handoff_from_session_id: Option<String>,
    pub base_branch: Option<String>,
    /// A line of the list (its ID) the session takes on: open, and nobody on it.
    pub task_id: Option<String>,
    pub project_fingerprint: Option<String>,
    /// Not in the TS: the session a top-level fork (`subSessionKind: "forked"`, no parent) copies the conversation of.
    pub fork_from_session_id: Option<String>,
    /// Not in the TS: the agent's first message, passed at launch (`deckhand new --prompt`). With a `taskId` it replaces
    /// the task's text.
    pub prompt: Option<String>,
    /// Not in the TS: `false` types `prompt` into the agent's input without sending it, as a task's text is; absent: sent.
    pub submit: Option<bool>,
    /// Not in the TS: `false` keeps a sub-session in a new worktree flat (it starts from the usual base and merges into
    /// the launch checkout) instead of stacked on its parent's worktree branch; absent: the daemon decides (stacked
    /// where it can be).
    pub stacked: Option<bool>,
    /// Not in the TS: the session's role. An orchestrator is a top-level Claude session without a worktree, one per
    /// idea; its title defaults to `Orchestrator`.
    pub role: Option<SessionRole>,
    /// Not in the TS: the model to launch the agent on (`deckhand new --model`, a plan's `model`); absent: the agent's
    /// own default.
    pub model: Option<String>,
    /// Not in the TS: the effort (Pi: thinking level) to launch the agent with; absent: the agent's own default.
    pub effort: Option<String>,
}

// ---------------------------------------------------------------------------------------------------------------
// Project configuration (projectConfig.ts, projectConfigDocument.ts, worktreeLinks.ts)

/// worktreeLinks.ts WorktreeSettings (deckhand.json `worktree`).
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeSettings {
    pub location: Option<String>,
    pub symlink: Option<Vec<String>>,
    pub files: Option<IndexMap<String, String>>,
    pub branch_from: Option<BranchFrom>,
    pub branch_name: Option<String>,
}

/// projectConfig.ts ProjectConfig (a validated deckhand.json). Its key order is the file's, so it travels as
/// `Ordered<ProjectConfig>`.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfig {
    pub default_agent: Option<ProgramKey>,
    pub default_workspace: Option<WorktreeMode>,
    /// A command, or (not in the TS) named commands that run side by side.
    pub dev_command: Option<DevCommand>,
    pub setup_command: Option<String>,
    pub actions: Option<IndexMap<String, String>>,
    pub worktree: Option<WorktreeSettings>,
}

impl ProjectConfig {
    /// `devCommand` when it is one command.
    pub fn dev_command_text(&self) -> Option<&str> {
        self.dev_command.as_ref().and_then(DevCommand::text)
    }

    /// `devCommand` when it names several processes (not in the TS).
    pub fn dev_processes(&self) -> Option<&IndexMap<String, String>> {
        self.dev_command.as_ref().and_then(DevCommand::processes)
    }
}

/// `devCommand`: one command, or (not in the TS) a name → command map of processes that run side by side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DevCommand {
    Command(String),
    Processes(IndexMap<String, String>),
}

impl DevCommand {
    /// The one command.
    pub fn text(&self) -> Option<&str> {
        match self {
            DevCommand::Command(command) => Some(command),
            DevCommand::Processes(_) => None,
        }
    }

    /// The named processes.
    pub fn processes(&self) -> Option<&IndexMap<String, String>> {
        match self {
            DevCommand::Command(_) => None,
            DevCommand::Processes(processes) => Some(processes),
        }
    }
}

/// projectConfig.ts LoadedProject.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedProject {
    pub root: String,
    pub trust_root: String,
    pub path: Option<String>,
    pub config: Ordered<ProjectConfig>,
    pub exists: bool,
    pub fingerprint: String,
}

/// types.ts ProjectInfo: `{...project, trusted, needsReview, effective}`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    #[serde(flatten)]
    pub project: LoadedProject,
    pub trusted: bool,
    pub needs_review: bool,
    pub effective: Ordered<ProjectConfig>,
}

/// projectConfigDocument.ts ProjectConfigDocument.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectConfigDocument {
    pub kind: ConfigTargetKind,
    pub root: String,
    pub path: String,
    pub raw: String,
    /// `string | null`: always written.
    #[serialize_always]
    pub revision: Option<String>,
    pub exists: bool,
}

/// projectConfigDocument.ts SavedConfigDocument.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedConfigDocument {
    #[serde(flatten)]
    pub document: ProjectConfigDocument,
    pub trust: Option<SaveTrust>,
}

/// projectConfigDocument.ts ConfigTargets.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigTargets {
    pub global: Option<ProjectConfigDocument>,
    pub global_error: Option<String>,
    pub repository: Option<ProjectConfigDocument>,
    pub repository_error: Option<String>,
}

/// A setting's raw value: a string, or a boolean (an on/off choice).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StringOrBool {
    String(String),
    Bool(bool),
}

/// SettingRow.pending: the untrusted repository value.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingSetting {
    pub value: String,
    pub raw: StringOrBool,
    /// Always `true` when present.
    pub same: Option<bool>,
}

/// projectConfig.ts SettingRow (explainSettings literal order: `note` and `pending` are assigned after).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingRow {
    pub key: String,
    pub entry: Option<String>,
    pub value: String,
    pub source: SettingSource,
    pub raw: Option<StringOrBool>,
    pub note: Option<String>,
    pub pending: Option<PendingSetting>,
}

/// worktreeLinks.ts TemplateVars.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateVars {
    pub name: String,
    pub repo: String,
    pub repo_parent: String,
    pub repo_root: String,
    pub home: String,
}

/// SettingsInfo.repository.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RepositoryInfo {
    pub state: RepositoryState,
    pub path: Option<String>,
    pub error: Option<String>,
}

/// settingsInfo.ts CodexHookStatus.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexHookStatus {
    pub state: CodexHookState,
    pub file: String,
    pub file_exists: bool,
    pub command: String,
}

/// Not in the TS: whether macOS lets Deckhand.app show notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NotificationPermission {
    Allowed,
    /// Turned off in System Settings › Notifications.
    Blocked,
    /// The permission prompt was never answered (or has not been shown yet).
    NotAsked,
}

/// settingsInfo.ts SettingsInfo (readSettingsInfo literal order).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsInfo {
    pub cwd: String,
    pub repo: String,
    pub repository: RepositoryInfo,
    pub needs_review: bool,
    pub global_error: Option<String>,
    pub rows: Vec<SettingRow>,
    pub targets: ConfigTargets,
    pub vars: Option<TemplateVars>,
    pub default_location: String,
    pub inside_ignored: bool,
    pub default_branch: Option<String>,
    pub origin_branch: Option<String>,
    pub user: String,
    pub agent_hooks: Option<bool>,
    pub notifications: bool,
    pub codex_hooks: Option<CodexHookStatus>,
    /// Not in the TS: macOS's answer for Deckhand.app, read while Notifications are on (`None` elsewhere).
    pub notification_permission: Option<NotificationPermission>,
    /// Not in the TS: `scroll_speed` as stored in config.json (`None`: unset, the default).
    pub scroll_speed: Option<f64>,
}

/// settingsInfo.ts WorktreeCandidate. Its literals differ in where `source`, `layers`, `repos` and `missing` go, so
/// candidates travel as `Ordered<WorktreeCandidate>`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorktreeCandidate {
    pub path: String,
    pub kind: CandidateKind,
    pub target: Option<String>,
    pub ignored: bool,
    pub suggestion: CandidateSuggestion,
    pub reason: String,
    pub configured: Option<CandidateConfigured>,
    pub source: Option<String>,
    pub layers: Option<Vec<ConfigTargetKind>>,
    pub repos: Option<Vec<String>>,
    pub missing: Option<bool>,
    pub added: Option<bool>,
}

/// settingsInfo.ts WorktreeCandidates (`worktree-candidates`, `global-link-candidates`).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeCandidates {
    pub checkout: String,
    pub candidates: Vec<Ordered<WorktreeCandidate>>,
    pub more_candidates: i64,
    pub repos: Option<Vec<String>>,
    pub candidates_error: Option<String>,
}

/// `worktree-candidate-sizes`: KiB per path, `null` when unknown.
pub type CandidateSizes = IndexMap<String, Option<i64>>;

// ---------------------------------------------------------------------------------------------------------------
// Git views (workspaceGit.ts, changesModel.ts)

/// workspaceGit.ts PullRequestInfo.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestInfo {
    pub number: i64,
    pub url: String,
    pub state: String,
    pub checks: PrChecks,
    pub head_sha: Option<String>,
    pub base_branch: Option<String>,
}

/// workspaceGit.ts WorkspaceSummary (getWorkspaceSummary literal and assignment order).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummary {
    pub cwd: String,
    pub branch: String,
    pub head: String,
    pub base_ref: Option<String>,
    pub changed_files: i64,
    pub untracked_files: i64,
    pub additions: i64,
    pub deletions: i64,
    pub ahead: Option<i64>,
    pub behind: Option<i64>,
    pub pr: Option<PullRequestInfo>,
    pub pr_error: Option<String>,
    pub commits_ahead_of_base: Option<i64>,
    pub push_remote: Option<String>,
}

/// workspaceGit.ts CreatePrResult.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreatePrResult {
    pub branch: String,
    pub remote: String,
    pub base: Option<String>,
    pub existing: bool,
}

/// changesModel.ts ChangeEntry (changesGit.ts literal order; line counts last).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeEntry {
    pub group: ChangeGroup,
    pub path: String,
    pub orig_path: Option<String>,
    pub status: String,
    pub conflict: Option<String>,
    pub additions: Option<i64>,
    pub deletions: Option<i64>,
    pub binary: Option<bool>,
}

/// changesModel.ts ChangeCounts: `Record<ChangeGroup, number>` in CHANGE_GROUPS order.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChangeCounts {
    pub conflicts: i64,
    pub staged: i64,
    pub unstaged: i64,
    pub untracked: i64,
    /// Not in the TS (left out while 0): files the branch's commits changed since its base.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub committed: i64,
}

fn is_zero(count: &i64) -> bool {
    *count == 0
}

/// changesModel.ts ChangesRecord: `emptyChanges` order, `...fields` appended, then the daemon's stamp.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangesRecord {
    pub loaded: bool,
    pub entries: Vec<ChangeEntry>,
    pub counts: ChangeCounts,
    pub omitted: ChangeCounts,
    pub branch: Option<String>,
    pub error: Option<String>,
    pub session_id: Option<String>,
    pub workspace: Option<String>,
}

/// changesModel.ts ChangeDiff.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeDiff {
    pub group: ChangeGroup,
    pub path: String,
    pub text: String,
    pub truncated: bool,
    pub binary: bool,
    pub first_line: i64,
}

/// `change-stage` result: `{...applyStage(), changes}`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeStageResult {
    pub changed: i64,
    pub skipped_conflicts: i64,
    pub changes: ChangesRecord,
}

// ---------------------------------------------------------------------------------------------------------------
// Tasks (tasks.ts)

/// tasks.ts TaskLink: `{wt}` (a worktree record) or `{s}` (a session).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TaskLink {
    Worktree { wt: String },
    Session { s: String },
}

/// tasks.ts TaskMeta.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskMeta {
    pub t: Option<String>,
    pub wt: Option<String>,
    pub s: Option<String>,
    pub done: Option<String>,
    pub auto: Option<TaskAuto>,
    pub tried: Option<String>,
    pub from: Option<String>,
    pub added: Option<String>,
}

/// tasks.ts Task.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub done: bool,
    pub body: String,
    pub meta: TaskMeta,
}

/// One change to a repository's list (internally tagged on `type`). The list nests: any line can have lines under
/// it, and at most one session is on a line. `deckhand_core::tasks::apply_task_op` documents what each op does; `id`,
/// `target` and `parent` are line IDs (`t=`), `at` a position among the new parent's lines (0-based; past the end, or
/// absent: at the end). Clients may send `add` (`title`, `parent`, `at`), `retitle`, `toggle`, `tick`, `reopen`,
/// `remove`, `move`, `move-to`, `reorder`, `session-on` and `session-off` (`deckhand_core::tasks::client_task_op`);
/// the rest are the daemon's. `edit`, `link`, `assign` and `{wt}` links are the old model's: the list still reads them,
/// nothing sends them.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum TaskOp {
    #[serde(rename = "add")]
    Add {
        title: String,
        body: Option<String>,
        link: Option<TaskLink>,
        id: Option<String>,
        from: Option<String>,
        /// Under this line (absent: top-level).
        parent: Option<String>,
        at: Option<usize>,
    },
    #[serde(rename = "edit")]
    Edit { id: String, title: String, body: String },
    /// The title only (the line's details stay as written).
    #[serde(rename = "retitle")]
    Retitle { id: String, title: String },
    #[serde(rename = "toggle")]
    Toggle { id: String },
    /// Tick by hand (nothing changes when it is ticked already).
    #[serde(rename = "tick")]
    Tick { id: String },
    /// Reopen (nothing changes when it is open already).
    #[serde(rename = "reopen")]
    Reopen { id: String },
    #[serde(rename = "remove")]
    Remove { id: String },
    /// Next to `target` (before it, or after it with `after`), as its sibling, with every line under it.
    #[serde(rename = "move")]
    Move {
        id: String,
        target: String,
        after: Option<bool>,
    },
    /// Under `parent` (absent: top-level), with every line under it.
    #[serde(rename = "move-to")]
    MoveTo {
        id: String,
        parent: Option<String>,
        at: Option<usize>,
    },
    /// One place up or down among its siblings (`J` / `K`).
    #[serde(rename = "reorder")]
    Reorder { id: String, down: bool },
    #[serde(rename = "link")]
    Link { id: String, link: TaskLink },
    #[serde(rename = "assign")]
    Assign { id: String, link: Option<TaskLink> },
    /// Session `s` takes the line on (leaving any other line it was on).
    #[serde(rename = "session-on")]
    SessionOn { id: String, s: String },
    /// Session `s` leaves its line (nobody is on it then).
    #[serde(rename = "session-off")]
    SessionOff { s: String },
    /// `lift`: the open lines directly under each line ticked move up beside it, marked `from` (the branch).
    #[serde(rename = "tick-linked")]
    TickLinked {
        link: TaskLink,
        auto: TaskAuto,
        lift: Option<bool>,
        from: Option<String>,
    },
    #[serde(rename = "reopen-linked")]
    ReopenLinked { link: TaskLink, auto: TaskAuto },
    #[serde(rename = "abandon-linked")]
    AbandonLinked { link: TaskLink, tried: Option<String> },
}

// ---------------------------------------------------------------------------------------------------------------
// Orchestrator plans (not in the TS)

/// One session of an orchestrator plan (`deckhand plan apply`), as validated: `agent` and `worktree` filled in,
/// `title` trimmed, `task` the full ID. `parent` is another entry's `key`, or an existing session's full ID.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSession {
    pub key: String,
    pub title: String,
    pub prompt: String,
    pub agent: ProgramKey,
    pub parent: Option<String>,
    pub worktree: PlanWorktree,
    /// For worktree `existing`: the worktree it joins, its path as `git worktree list` gives it.
    pub worktree_path: Option<String>,
    pub base: Option<String>,
    pub flat: Option<bool>,
    pub task: Option<String>,
    /// Not in the TS: the model and effort to launch it with (absent in plans saved before them).
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// One line of parked work in an orchestrator plan: under the idea's line (in a plan run by hand, the backlog).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanTask {
    pub title: String,
    pub details: Option<String>,
}

/// An orchestrator plan as validated (`sessions` in creation order: parents before children).
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub sessions: Vec<PlanSession>,
    pub tasks: Vec<PlanTask>,
    /// What was agreed in the planning chat (the problem, the approach, decisions, what was ruled out): the idea's
    /// line's brief. Only in an orchestrator's plan.
    pub brief: Option<String>,
}

/// One session of a plan as the confirmation shows it, in tree order (each under its parent).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSummaryEntry {
    pub key: String,
    pub title: String,
    /// 0 for a root of the shown tree (top-level, or under an existing session), else its parent entry's depth + 1.
    pub depth: u32,
    pub agent: ProgramKey,
    /// Not in the TS: the model and effort it launches with, when the plan names them.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub worktree: PlanWorktree,
    /// For worktree `existing`: the worktree it joins (its path as Git lists it) and that worktree's branch (absent
    /// when its HEAD is detached).
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    /// The parent when it is an entry of the plan.
    pub parent_key: Option<String>,
    /// The parent when it is an existing session (its full ID).
    pub parent_session_id: Option<String>,
    /// The parent's title (an existing session's path, `parent / child`).
    pub parent_title: Option<String>,
    /// A new worktree's base, when the plan names one.
    pub base: Option<String>,
    /// A new worktree only: stacked on its parent's branch (true) or flat (false).
    pub stacked: Option<bool>,
    /// The branch a stacked worktree starts from and merges into, when it is known already (an existing parent's).
    pub stacked_on: Option<String>,
    /// The plan session whose new branch a stacked worktree starts from and merges into (its title), when that
    /// branch is made by the plan.
    pub stacked_on_title: Option<String>,
    pub task_id: Option<String>,
    pub task_title: Option<String>,
}

/// What a plan would create, for the confirmation in Deckhand and `deckhand plan check`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSummary {
    pub sessions: Vec<PlanSummaryEntry>,
    pub tasks: Vec<PlanTask>,
    /// `3 sessions, 1 task`.
    pub counts: String,
    /// The idea the plan goes under: the orchestrator applying it (its title). Its top-level sessions become the
    /// orchestrator's sub-sessions, its tasks lines under the idea's line. Absent in a plan run by hand.
    pub idea: Option<String>,
    /// The plan's brief, for the idea's line.
    pub brief: Option<String>,
}

/// A plan waiting for the user's answer in Deckhand (`plan-pending`); also how `plans.json` keeps it.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPlan {
    pub id: String,
    /// The repository checkout the plan is for: its sessions belong there.
    pub repo_root: String,
    /// The session that applied it (the orchestrator), absent when run by hand.
    pub caller_session_id: Option<String>,
    /// That session's title.
    pub caller_title: Option<String>,
    pub plan: Plan,
    pub summary: PlanSummary,
    pub created_at: String,
    /// The user put it aside (`esc` in its dialog, `plan-park`): it waits without opening by itself or detaching an
    /// attach.
    pub parked: Option<bool>,
    /// Keys another version wrote.
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// `plan-apply`'s answer: the plan waits for the user's answer in Deckhand; the orchestrator is told it in a message.
/// Not in the TS: unless the user asked to confirm plans (`plan_confirmation`), it is created at once and `created`
/// says what was (an older daemon never sets it: the plan waits).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanWaiting {
    pub plan_id: String,
    pub summary: PlanSummary,
    #[serde(default)]
    pub created: Option<PlanOutcome>,
}

/// A task a plan added to the backlog.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanCreatedTask {
    pub id: String,
    pub title: String,
}

/// The entry a plan stopped at, and why.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanFailure {
    /// The session entry's key; absent for a task.
    pub key: Option<String>,
    pub title: String,
    pub error: String,
}

/// What creating an approved plan came to (the orchestrator is told it in a message).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanOutcome {
    pub plan_id: String,
    pub status: PlanStatus,
    /// The sessions created, in creation order, each with its plan key (as created; they start in the background).
    pub sessions: Vec<PlanCreatedSession>,
    pub tasks: Vec<PlanCreatedTask>,
    pub failed: Option<PlanFailure>,
}

/// A session a plan created.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanCreatedSession {
    pub key: String,
    pub session: Ordered<SessionRecord>,
}

/// `open-orchestrator`'s answer: the new orchestrator (the idea its first message, its title from the idea) and the
/// idea's line it is on.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorResult {
    pub session: Ordered<SessionRecord>,
    /// The idea's line (a new top-level line); absent when making it failed (the orchestrator runs anyway).
    pub line_id: Option<String>,
}

// ---------------------------------------------------------------------------------------------------------------
// Messages between sessions (not in the TS)

string_union! {
    /// What a message is: one sent with `deckhand send`, an answer to one (`deckhand reply`), or Deckhand's notice
    /// that a message was dropped.
    MessageKind {
        Message = "message",
        Reply = "reply",
        Notice = "notice",
    }
}

string_union! {
    /// Where a message is.
    MessageStatus {
        /// In its target's queue, waiting until the target is idle at its input.
        Held = "held",
        /// Typed into its target and submitted.
        Delivered = "delivered",
        /// Delivered (or returned), and answered at least once (`replies`).
        Answered = "answered",
        /// Cancelled by its sender while held.
        Cancelled = "cancelled",
        /// Dropped while held: its target exited (`note` says why).
        Dropped = "dropped",
        /// A reply handed back outside any session: to the sender's waiting `send --wait`, or to you (by hand).
        Returned = "returned",
    }
}

string_union! {
    /// How a `send --wait` ended.
    WaitOutcomeKind {
        /// The first reply (`reply`).
        Replied = "replied",
        /// The target waits on a question or permission (`reason`).
        Waiting = "waiting",
        /// The target ended the turn the message started without replying (agents with turn signals only).
        Ended = "ended",
        /// The target exited (a held message was dropped).
        Exited = "exited",
        /// The message was typed but no turn started (agents with turn signals only); nothing was retyped.
        NotStarted = "not-started",
        /// The message was cancelled while held.
        Cancelled = "cancelled",
        /// No reply in time.
        Timeout = "timeout",
    }
}

string_union! {
    /// Why the next message of a session's queue is held.
    HeldReasonKind {
        /// The session is not running (exited, or the daemon has no worker for it): it waits for it to run again.
        NotRunning = "not-running",
        /// The session is starting, or its agent has not settled at its input yet.
        Starting = "starting",
        /// The session is working on a turn.
        Working = "working",
        /// The session waits on a question or permission (never typed into a dialog).
        Question = "question",
        /// The session shows a menu.
        Menu = "menu",
        /// A task draft waits in (or to be typed into) its input.
        Draft = "draft",
        /// Text typed into its input and not sent: released at `until` unless it is still on the screen.
        UnsentText = "unsent-text",
        /// A paste in its input that cannot be found on its screen (the agent may show it as a placeholder).
        UnsentPaste = "unsent-paste",
        /// An earlier message was typed but no turn started: Enter in the session releases it.
        Stalled = "stalled",
    }
}

/// Why a held message waits: only the next message of its target's queue has one. Not kept in `messages.json`.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldReason {
    pub kind: HeldReasonKind,
    /// `unsent-text`: when the time limit releases it (unless the text is still on the session's screen then);
    /// absent once the limit has passed and the text was still there.
    pub until: Option<String>,
}

/// A message from one session (or you, by hand) to another, its reply, or Deckhand's notice. Kept in the state
/// directory's `messages.json`: every held message, and the recent ones of each session.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageRecord {
    /// Short (6 hex digits), unique among the kept messages; commands take any unique prefix.
    pub id: String,
    pub kind: MessageKind,
    /// The sending session; absent: you, by hand (a message or reply), or Deckhand (a notice).
    pub from_session_id: Option<String>,
    /// The sender's title when it was sent.
    pub from_title: Option<String>,
    /// The target session; absent: you (a reply to a message you sent by hand).
    pub to_session_id: Option<String>,
    /// The target's title when it was sent.
    pub to_title: Option<String>,
    /// The text as sent, without the header; once it has left the queue, at most its first 2000 characters are
    /// kept (`textTruncated`).
    pub text: String,
    pub text_truncated: Option<bool>,
    /// The sender waits for an answer (`send --wait`).
    pub wants_answer: Option<bool>,
    /// Typed in while its target works on a turn, for the agent to read in that turn (`send --now`), when the target
    /// reports turn signals; else, and while it is idle, as any message.
    pub now: Option<bool>,
    /// A reply's (or notice's) message.
    pub in_reply_to: Option<String>,
    /// The IDs of its replies, oldest first.
    pub replies: Option<Vec<String>>,
    pub status: MessageStatus,
    pub created_at: String,
    pub delivered_at: Option<String>,
    pub updated_at: String,
    /// Why it was dropped, or that no turn started after it was typed.
    pub note: Option<String>,
    /// Held, the next of its queue: why it waits (the daemon's view now; not kept in `messages.json`).
    pub held_reason: Option<HeldReason>,
    /// Keys this version does not know.
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// How a `send --wait` ended.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitOutcome {
    pub kind: WaitOutcomeKind,
    /// `replied`: the reply.
    pub reply: Option<Box<MessageRecord>>,
    /// `waiting`: what the target waits on (its attention reason), when known.
    pub reason: Option<String>,
}

/// `send-message`'s answer: the message as queued (or delivered by then), and with `wait`, how the wait ended.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageResult {
    pub message: MessageRecord,
    pub outcome: Option<WaitOutcome>,
}

// ---------------------------------------------------------------------------------------------------------------
// Small results

/// `{ok: true}` (kill, remove, stop-dev, agent-hook, ...).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OkResult {
    pub ok: bool,
}

impl Default for OkResult {
    fn default() -> Self {
        OkResult { ok: true }
    }
}

/// `ping`: protocol version, the daemon's home and channel, and the daemon's build version and pid. The last two
/// came without a protocol bump: a client treats them as optional, since an older daemon of the same protocol
/// leaves them out.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PingResult {
    pub ok: bool,
    pub version: Option<u32>,
    pub home: Option<String>,
    pub channel: Option<String>,
    /// The daemon's [`crate::BUILD_VERSION`].
    pub build: Option<String>,
    /// The daemon's process id.
    pub pid: Option<u32>,
    /// Something the daemon wants the user to know (the work-items migration failed and runs again at its next
    /// start, say), for a UI to show once it connects.
    pub notice: Option<String>,
}

/// types.ts UiExitResult: what the UI process exits with (never on the wire; kept with the other shared types).
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum UiExitResult {
    #[serde(rename = "quit")]
    Quit,
    #[serde(rename = "attach")]
    Attach {
        #[serde(rename = "sessionId")]
        session_id: String,
        target: AttachTarget,
        title: Option<String>,
        cwd: Option<String>,
        program: Option<ProgramKey>,
        /// Not in the TS: the Dev process to attach to (`devCommand` as a map).
        process: Option<String>,
        /// Not in the TS: the Terminal's shell to attach to (by id) and its label (`shell 2`); absent is the first.
        shell: Option<i64>,
        #[serde(rename = "shellLabel")]
        shell_label: Option<String>,
        /// Not in the TS: the session's path (a sub-session's `parent / child`, built from its parents' names), for the
        /// status line under the attach.
        #[serde(rename = "statusTitle")]
        status_title: Option<String>,
    },
    /// Not in the TS: Deckhand goes on in another project, with this session selected (All projects).
    #[serde(rename = "open-project")]
    OpenProject {
        root: String,
        #[serde(rename = "sessionId")]
        session_id: Option<String>,
        /// With the new-session form open.
        #[serde(rename = "newSession")]
        new_session: bool,
    },
    /// Not in the TS: attach to the agent of any project's session, then come back to All projects.
    #[serde(rename = "attach-project")]
    AttachProject {
        /// The session's checkout: whose sessions the status line counts, and which opens when a plan ends the attach.
        root: String,
        #[serde(rename = "sessionId")]
        session_id: String,
        title: String,
        #[serde(rename = "statusTitle")]
        status_title: String,
    },
    #[serde(rename = "edit-note")]
    EditNote {
        #[serde(rename = "sessionId")]
        session_id: String,
        file: String,
        editor: EditorCommand,
        /// Not in the TS: the session's title, for the status bar over the note.
        title: Option<String>,
    },
}

/// UiExitResult `edit-note`: the terminal editor to run.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditorCommand {
    pub command: String,
    pub args: Vec<String>,
    pub label: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_numbers_print_like_json_stringify() {
        assert_eq!(serde_json::to_string(&JsNumber(30.0)).unwrap(), "30");
        assert_eq!(serde_json::to_string(&JsNumber(1.5)).unwrap(), "1.5");
        assert_eq!(serde_json::to_string(&JsNumber(-0.0)).unwrap(), "0");
        assert_eq!(serde_json::to_string(&JsNumber(f64::NAN)).unwrap(), "null");
        assert_eq!(JsNumber(1e21).to_js_string(), "1e+21");
        assert_eq!(JsNumber(1e20).to_js_string(), "100000000000000000000");
        assert_eq!(JsNumber(1.5e-7).to_js_string(), "1.5e-7");
    }

    #[test]
    fn nullable_fields_distinguish_absent_and_null() {
        let setup: SessionSetup =
            serde_json::from_str(r#"{"command":"x","state":"failed","output":"","exitCode":null}"#).unwrap();
        assert_eq!(setup.exit_code, Some(None));
        assert_eq!(
            serde_json::to_string(&setup).unwrap(),
            r#"{"command":"x","state":"failed","output":"","exitCode":null}"#
        );
        let setup: SessionSetup = serde_json::from_str(r#"{"command":"x","state":"running","output":""}"#).unwrap();
        assert_eq!(setup.exit_code, None);
        assert_eq!(
            serde_json::to_string(&setup).unwrap(),
            r#"{"command":"x","state":"running","output":""}"#
        );
    }

    #[test]
    fn task_links_are_untagged() {
        let op: TaskOp = serde_json::from_str(r#"{"type":"link","id":"a","link":{"s":"b"}}"#).unwrap();
        assert_eq!(
            op,
            TaskOp::Link {
                id: "a".into(),
                link: TaskLink::Session { s: "b".into() }
            }
        );
        assert_eq!(
            serde_json::to_string(&op).unwrap(),
            r#"{"type":"link","id":"a","link":{"s":"b"}}"#
        );
    }
}
