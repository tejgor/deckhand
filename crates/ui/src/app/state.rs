//! State: the `App` component's props, `useState`s and `useRef`s, grouped by the mode that owns their behaviour so each
//! mode unit (crates/ui/src/app/modes) works on its own group.
//!
//! Field names follow the TS state names; initial values are the TS `useState` initialisers ([`App::new`]).
//! Derived values (`sessions`, `visibleSessions`, `selectedSession`, `layout`, ...) are computed on demand by the
//! app's methods, not stored. Closures TS keeps in state (the trust review's `resume`/`skip`/`back`) are
//! [`AppAction`]s / [`AppCallback`]s run on the app.

use std::collections::HashMap;
use std::rc::Rc;

use indexmap::{IndexMap, IndexSet};

use deckhand_client::live::LiveClient;
use deckhand_core::display::HintPart;
use deckhand_core::task_list::TaskList;
use deckhand_core::work_notes::NoteMap;
use deckhand_protocol::data::{
    ActionRecord, AgentVersions, BranchList, ChangesRecord, DevRecord, JsNumber, MergePreview, MessageRecord,
    PreviewRecord, ProjectInfo, RightPaneTab, SessionCleanupInspection, SessionRecord, SubSessionKind, Task, TasksDoc,
    TerminalRecord, UiExitResult, WorkspaceSummary, WorktreeInfoRecord, WorktreeMergeResult, WorktreeMode,
};
use deckhand_protocol::records::{CollapseLevel, SessionFilter, SessionView};
use deckhand_sys::async_util::{Interval, Task as LocalTask, Timer};

use crate::app::effects::EffectState;
use crate::app::event_loop::Dispatch;
use crate::flows::agents::AgentsFlow;
use crate::flows::changes::ChangesFlow;
use crate::flows::notes::NotesFlow;
use crate::flows::settings::SettingsFlow;
use crate::flows::tasks::TasksFlow;
use crate::flows::worktrees::WorktreesFlow;
use crate::panes::help::HelpView;
use crate::panes::terminal::TerminalView;

/// TS: app.tsx Mode: which screen has the keys (and the right pane).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    #[default]
    Browse,
    PreviewFocus,
    ChangesFocus,
    NotesFocus,
    PickProgram,
    EnterName,
    PickWorktree,
    ConfirmKill,
    ConfirmMerge,
    MergeConflicts,
    Help,
    Settings,
    EditProject,
    DiscardProject,
    Search,
    WorkspaceInfo,
    ReviewProject,
    PickAction,
    ConfirmLoss,
    Agents,
    Tasks,
    ConfirmRemove,
    PickFilter,
    Worktrees,
    /// Not in the TS: → on the Terminal tab, typing into the shown shell.
    TerminalFocus,
    /// Not in the TS: the checklist of sessions to resume (interrupted by a daemon stop, or on an older agent).
    ConfirmResume,
    /// Not in the TS: an orchestrator's plan waits for `enter` (create it) or `esc` (cancel it).
    ConfirmPlan,
    /// Not in the TS: `O`'s dialog, a name and "What do you want to do?": a new orchestrator for the idea.
    EnterIdea,
    /// Not in the TS: `e`, the selected session's messages (sent, received, and replies to yours).
    Messages,
    /// Not in the TS: `L`, every project's sessions.
    Projects,
}

impl Mode {
    /// Every mode, in the TS union's order (then the port's own).
    pub const ALL: [Mode; 30] = [
        Mode::Browse,
        Mode::PreviewFocus,
        Mode::ChangesFocus,
        Mode::NotesFocus,
        Mode::PickProgram,
        Mode::EnterName,
        Mode::PickWorktree,
        Mode::ConfirmKill,
        Mode::ConfirmMerge,
        Mode::MergeConflicts,
        Mode::Help,
        Mode::Settings,
        Mode::EditProject,
        Mode::DiscardProject,
        Mode::Search,
        Mode::WorkspaceInfo,
        Mode::ReviewProject,
        Mode::PickAction,
        Mode::ConfirmLoss,
        Mode::Agents,
        Mode::Tasks,
        Mode::ConfirmRemove,
        Mode::PickFilter,
        Mode::Worktrees,
        Mode::TerminalFocus,
        Mode::ConfirmResume,
        Mode::ConfirmPlan,
        Mode::EnterIdea,
        Mode::Messages,
        Mode::Projects,
    ];

    /// The TS name (`'preview-focus'`, ...).
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Browse => "browse",
            Mode::PreviewFocus => "preview-focus",
            Mode::ChangesFocus => "changes-focus",
            Mode::NotesFocus => "notes-focus",
            Mode::PickProgram => "pick-program",
            Mode::EnterName => "enter-name",
            Mode::PickWorktree => "pick-worktree",
            Mode::ConfirmKill => "confirm-kill",
            Mode::ConfirmMerge => "confirm-merge",
            Mode::MergeConflicts => "merge-conflicts",
            Mode::Help => "help",
            Mode::Settings => "settings",
            Mode::EditProject => "edit-project",
            Mode::DiscardProject => "discard-project",
            Mode::Search => "search",
            Mode::WorkspaceInfo => "workspace-info",
            Mode::ReviewProject => "review-project",
            Mode::PickAction => "pick-action",
            Mode::ConfirmLoss => "confirm-loss",
            Mode::Agents => "agents",
            Mode::Tasks => "tasks",
            Mode::ConfirmRemove => "confirm-remove",
            Mode::PickFilter => "pick-filter",
            Mode::Worktrees => "worktrees",
            Mode::TerminalFocus => "terminal-focus",
            Mode::ConfirmResume => "confirm-resume",
            Mode::ConfirmPlan => "confirm-plan",
            Mode::EnterIdea => "enter-idea",
            Mode::Messages => "messages",
            Mode::Projects => "projects",
        }
    }

    /// The mode with this TS name.
    pub fn from_name(name: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|mode| mode.as_str() == name)
    }

    /// TS: the modes that keep the session list and the tabbed right pane on screen.
    pub fn shows_tabs(self) -> bool {
        matches!(
            self,
            Mode::Browse
                | Mode::PreviewFocus
                | Mode::TerminalFocus
                | Mode::ChangesFocus
                | Mode::NotesFocus
                | Mode::Search
                | Mode::PickFilter
        )
    }

    /// Not in the TS: every key goes to a PTY in the pane (the agent in its Preview, or a shell on the Terminal tab).
    pub fn types_into_pane(self) -> bool {
        matches!(self, Mode::PreviewFocus | Mode::TerminalFocus)
    }

    /// Not in the TS: a mode drawn as a dialog over the (faded) tabbed pane rather than in its place.
    pub fn is_dialog(self) -> bool {
        matches!(
            self,
            Mode::PickProgram
                | Mode::EnterName
                | Mode::PickWorktree
                | Mode::PickAction
                | Mode::ConfirmKill
                | Mode::ConfirmRemove
                | Mode::ConfirmResume
                | Mode::ConfirmPlan
                | Mode::Messages
                | Mode::EnterIdea
        )
    }

    /// Not in the TS: a dialog, or a full-pane confirmation (merge and its conflicts), whose body scrolls with
    /// J/K (PgUp/PgDn). Not `O`'s dialog: it is all fields, and its idea scrolls with its cursor.
    pub fn scrolls_body(self) -> bool {
        // Not the run list: J/K scroll the action's output under it.
        (self.is_dialog() && !matches!(self, Mode::EnterIdea | Mode::PickAction))
            || matches!(self, Mode::ConfirmMerge | Mode::MergeConflicts)
    }
}

/// TS: app.tsx TerminalSize (`process.stdout.columns || 80`, `rows || 24`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
}

impl Default for TerminalSize {
    fn default() -> Self {
        TerminalSize { cols: 80, rows: 24 }
    }
}

/// A deferred action on the app taking a value (TS closures kept in state, e.g. the review's `resume`).
pub type AppAction<T> = Rc<dyn Fn(&mut App, T)>;
/// A deferred action on the app (TS `() => void` kept in state, e.g. the review's `back`).
pub type AppCallback = Rc<dyn Fn(&mut App)>;

/// A prop callback reporting one value (TS `(value) => void`).
pub type Listener<T> = Box<dyn Fn(T)>;
/// TS `onSelectedIdChange`.
pub type SelectedIdListener = Box<dyn Fn(Option<&str>)>;
/// TS `onSessionTabChange`.
pub type SessionTabListener = Box<dyn Fn(&str, RightPaneTab)>;
/// TS `onCollapsedSessionIdsChange`.
pub type IdsListener = Box<dyn Fn(&[String])>;
/// Not in the TS: the partly collapsed parents changed (`c`).
pub type CollapseLevelsListener = Box<dyn Fn(&IndexMap<String, CollapseLevel>)>;
/// TS `onSessionVisibilityChange`.
pub type VisibilityListener = Box<dyn Fn(SessionFilter, &str)>;

/// TS: app.tsx AppProps callbacks (cli.ts persists the UI state through them).
#[derive(Default)]
pub struct AppCallbacks {
    pub on_terminal_view_change: Option<Listener<TerminalView>>,
    pub on_selected_id_change: Option<SelectedIdListener>,
    pub on_active_tab_change: Option<Listener<RightPaneTab>>,
    pub on_session_tab_change: Option<SessionTabListener>,
    pub on_collapsed_session_ids_change: Option<IdsListener>,
    /// Not in the TS: the partly collapsed parents and what they hide (`c`).
    pub on_collapse_levels_change: Option<CollapseLevelsListener>,
    pub on_session_visibility_change: Option<VisibilityListener>,
    /// Not in the TS: the sidebar's view (`V`).
    pub on_session_view_change: Option<Listener<SessionView>>,
    /// Not in the TS: the state view's Exited section folded or not (`c`).
    pub on_exited_collapsed_change: Option<Listener<bool>>,
    /// Not in the TS: the tasks whose steps the Tasks view hides.
    pub on_collapsed_task_steps_change: Option<IdsListener>,
}

impl std::fmt::Debug for AppCallbacks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppCallbacks").finish_non_exhaustive()
    }
}

/// TS: app.tsx AppProps.
#[derive(Debug, Default)]
pub struct AppProps {
    pub repo_root: String,
    pub cwd: String,
    /// Not in the TS: `repo_root` is a plain folder, in no Git repository: no worktrees, branches, merges, Git tab or
    /// plans; sessions run in the folder itself.
    pub plain_folder: bool,
    pub initial_selected_id: Option<String>,
    pub initial_active_tab: Option<RightPaneTab>,
    pub initial_session_tabs: Option<IndexMap<String, RightPaneTab>>,
    pub initial_collapsed_session_ids: Option<Vec<String>>,
    /// Legacy: the exited sub-sessions an older Deckhand hid; once sessions load, their parents hide exited ones.
    pub initial_hidden_exited_session_ids: Option<Vec<String>>,
    /// Not in the TS: the partly collapsed parents and what they hide.
    pub initial_collapse_levels: Option<IndexMap<String, CollapseLevel>>,
    pub initial_session_filter: Option<SessionFilter>,
    pub initial_session_query: Option<String>,
    /// Not in the TS: the sidebar's view; `None` lists sessions in your own order.
    pub initial_session_view: Option<SessionView>,
    /// Not in the TS: the state view's Exited section starts folded.
    pub initial_exited_collapsed: Option<bool>,
    /// The Terminal tab's view, kept across attaches by the caller.
    pub initial_terminal_view: Option<TerminalView>,
    /// Not in the TS: the selected Dev process (by name), kept across attaches by the caller.
    pub initial_dev_process: Option<String>,
    /// Not in the TS: the tasks whose steps the Tasks view hides (c), kept across attaches by the caller.
    pub initial_collapsed_task_steps: Option<Vec<String>>,
    /// Not in the TS: the attach a plan ended (Deckhand detached to ask for it): attached again once you answer it.
    pub plan_reattach: Option<UiExitResult>,
    /// Not in the TS: the All projects screen's selection, what it shows and its filter, kept by the caller while Deckhand runs.
    pub projects_memory: Rc<std::cell::RefCell<crate::app::modes::projects::ProjectsMemory>>,
    /// Not in the TS: start on the All projects screen (back from an attach made there).
    pub open_projects: bool,
    /// Not in the TS: the selected session was chosen in All projects: shown once sessions load, whatever filter,
    /// search or fold this project was left with.
    pub reveal_selected: bool,
    /// Not in the TS: open the new-session form once sessions load (`n` or a folder opened from All projects).
    pub new_session: bool,
    /// Not in the TS: look for folders to suggest in All projects (`a`): those in `ui-state.json` and near the projects.
    /// Off in tests, which never read the real state.
    pub suggest_folders: bool,
    /// Not in the TS: the `update-check` file the daemon keeps the latest Deckhand release in
    /// (`deckhand_sys::self_update_check::update_check_path`); `None` (tests) reads none.
    pub update_check_path: Option<std::path::PathBuf>,
    pub callbacks: AppCallbacks,
}

/// The daemon connection and the loop plumbing (TS `client`, `connectionEpoch`, `useApp().exit`).
#[derive(Debug)]
pub struct Connection {
    pub dispatch: Dispatch<App>,
    pub client: Option<Rc<LiveClient>>,
    /// Bumped to reconnect (TS `connectionEpoch`).
    pub epoch: u64,
    /// The connect attempt in flight.
    pub connecting: Option<LocalTask<()>>,
    pub reconnect_timer: Option<Timer>,
    /// TS `exit(result)`: what the loop ends with.
    pub exit: Option<UiExitResult>,
}

/// The session list, the selection and the tabs: browse's state.
#[derive(Debug)]
pub struct BrowseState {
    pub session_filter: SessionFilter,
    /// Not in the TS: sections by state (the default) or your own order (`V`).
    pub session_view: SessionView,
    /// Not in the TS: the state view's Exited section is folded (`c`): its sessions are hidden but the selected one.
    pub exited_collapsed: bool,
    pub session_query: String,
    /// Not in the TS: what `O`'s prompt holds, its name and idea (kept after a failed start: `O` offers it again).
    pub idea: crate::app::modes::idea::IdeaPrompt,
    /// Parents collapsed whole (`▸`).
    pub collapsed_session_ids: IndexSet<String>,
    /// Not in the TS: parents that hide some of their sub-sessions (`c`): the exited ones, or the exited and done ones
    /// (`Open` on a sub-session undoes an ancestor's under it). Only those `c` hid ([`BrowseState::fold_hidden`]) go.
    pub collapse_levels: IndexMap<String, CollapseLevel>,
    /// Legacy: the exited sub-sessions an older Deckhand hid, made `Exited` on their parents once sessions load.
    pub legacy_hidden_exited: Vec<String>,
    /// Not in the TS: the sub-sessions `c` has hidden. A partly collapsed parent hides only these, while they still
    /// match, so one that becomes done or exits later stays listed until the next `c`; one that comes back leaves the
    /// set. Not kept across restarts: `None` until sessions load, then everything the levels hide.
    pub fold_hidden: Option<std::collections::HashSet<String>>,
    /// Not in the TS: the sessions the collapse's list held when [`BrowseState::fold_hidden`] was last kept up: only
    /// those it saw can leave the set (a view that does not list one says nothing about it), and one new to the list
    /// joins it if its parent hides it, not having gone while you watched.
    pub fold_seen: std::collections::HashSet<String>,
    pub selected_id: Option<String>,
    /// TS `sessionTabsRef`: each session's last tab.
    pub session_tabs: IndexMap<String, RightPaneTab>,
    pub active_tab: RightPaneTab,
    /// Digits typed to select a session by number (10+ sessions).
    pub numeric_selection: String,
    /// Not in the TS: the session whose fresh restart (S) waits for a second S.
    pub press_again: crate::press_again::PressAgain<String>,
    /// Not in the TS: what `y` would also do to the sub-sessions of the session just acted on, offered on the status
    /// line until the next key (or until that line is replaced).
    pub cascade: Option<crate::app::modes::browse::CascadeOffer>,
    pub spinner_index: usize,
    /// Re-render tick when the selected session's shown age changes.
    pub clock_tick: u64,
    pub terminal_size: TerminalSize,
    /// Not in the TS: the share of the terminal you chose for the sidebar, in percent (`sidebar_width_percent`, which
    /// `<`/`>` set and `=` clears; the TS saved a width per repository). `None`: fitted to the sessions.
    pub sidebar_percent: Option<f64>,
    /// Not in the TS: the widest listed row's whole width, measured once they load and after each resize: the
    /// sidebar shrinks to it when every row fits in less than its share.
    pub sidebar_content: Option<i64>,
    /// Not in the TS: the rows are measured again on the next pass (set at launch and by a resize).
    pub sidebar_fit_pending: bool,
}

/// What the right pane's tabs show (the daemon's watched records).
#[derive(Debug)]
pub struct PaneRecords {
    pub preview: PreviewRecord,
    pub terminal: TerminalRecord,
    pub changes: ChangesRecord,
    /// TS `changesWatchedRef`: this UI asked the daemon to watch a workspace's changes.
    pub changes_watched: bool,
    pub dev: DevRecord,
    /// Not in the TS: how many `dev-updated` events have replaced `dev`. A start reply is a snapshot taken when Dev
    /// started; an update counted after its request went out is newer (a quick command may already have exited).
    pub dev_updates: u64,
    /// Not in the TS: the Dev process selected in the split (v switches, enter attaches it), by name.
    pub dev_process: Option<String>,
    /// The workspace's last action (Terminal tab, v).
    pub action: ActionRecord,
    pub terminal_view: TerminalView,
}

/// The repository's data from the daemon.
#[derive(Debug, Default)]
pub struct RepoData {
    /// Every session of the repository (the daemon sends all its checkouts'); the sidebar shows the ones of this
    /// checkout (TS `sessions`, derived).
    pub repo_sessions: Vec<SessionRecord>,
    pub sessions_loaded: bool,
    pub agent_versions: Option<AgentVersions>,
    /// Not in the TS: the latest Deckhand release the daemon found (the `update-check` file, read at connect and when
    /// the Agents screen opens).
    pub deckhand_latest: Option<String>,
    /// Not in the TS: the connected daemon's build as its ping said (`Some(None)`: it reported none, so it is older);
    /// `None` until it answered.
    pub daemon_build: Option<Option<String>>,
    pub tasks_doc: Option<TasksDoc>,
    /// TS `tasks`: `parseTasks(tasksDoc?.text ?? '')`, reparsed when the text changes (the top-level lines).
    pub tasks: Vec<Task>,
    /// The whole list as a tree (lines, nesting, who is on what), reparsed with `tasks`.
    pub task_list: TaskList,
    /// The list's line notes, briefs and scratchpad (`watch-tasks`' answer, then `work-note-updated` and save answers).
    /// Session notes come with the sessions.
    pub work_notes: NoteMap,
    /// Not in the TS: the messages between the repository's sessions the daemon keeps, by ID (`list-messages` after
    /// each `subscribe`, then `messages-updated`).
    pub session_messages: IndexMap<String, MessageRecord>,
}

/// The footer's messages and the busy gate.
#[derive(Debug, Default)]
pub struct Messages {
    pub error: Option<String>,
    pub status_message: Option<String>,
    /// The status message when it is a notice ([`crate::app::App::show_notice`]): the next key hides it too.
    pub notice: Option<String>,
    /// What the daemon's `ping` says the user must know (its work-items migration failed, say): shown until the next
    /// key, or until a later ping no longer carries it ([`crate::app::App::set_daemon_notice`]).
    pub daemon_notice: Option<String>,
    /// While set, keys other than Ctrl+C are ignored.
    pub busy: bool,
    pub error_timer: Option<Timer>,
    pub status_timer: Option<Timer>,
}

/// Preview focus (→ on a running session's Preview): typing to the agent, scrolling and the mouse wheel. Not in the
/// TS: also terminal focus (→ on the Terminal tab), typing into a shell (`shell`).
#[derive(Debug)]
pub struct PreviewFocusState {
    pub scroll_offset: i64,
    pub scroll_sensitivity: f64,
    /// TS `previewWheelAccumulatorRef`.
    pub wheel: deckhand_core::wheel::WheelScaler,
    /// Not in the TS: the session the keys go to (set on stepping in).
    pub session_id: Option<String>,
    /// Not in the TS: in terminal focus, the shell the keys go to (by id).
    pub shell: Option<i64>,
    /// Not in the TS: between the terminal's paste markers, where a detach key is pasted text.
    pub in_paste: bool,
    /// Where the last frame drew the Preview's body (the agent's screen), for placing the cursor.
    pub body: Option<ratatui::layout::Rect>,
    /// Not in the TS: typing ended by itself (the agent exited, the shell died): when the last key came since, while
    /// keys still in flight are held back from the session list ([`crate::app::modes::preview_focus::hold_key`]).
    pub held_since: Option<i64>,
    /// Not in the TS: this stint of typing showed its Ctrl+C hint ([`crate::app::modes::preview_focus::on_raw_key`]).
    pub ctrl_c_hinted: bool,
    /// Not in the TS: a lone h in preview focus, held back in case a second one follows to leave
    /// ([`crate::app::modes::preview_focus::on_raw_key`]); it goes to the agent when this fires.
    pub held_h: Option<Timer>,
    /// Not in the TS: when the last key of this stint came (epoch milliseconds), to tell an h after a pause.
    pub last_key_at: Option<i64>,
    /// Not in the TS: the agent's screen selected with the mouse ([`crate::app::modes::preview_select`]).
    pub selection: Option<crate::app::modes::preview_select::Selection>,
    /// Not in the TS: where a selection is copied to (the system clipboard; a fake in tests).
    pub clipboard: crate::clipboard::Clipboard,
}

/// TS: the filter menu's way back (f): the filter and selection it was opened on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterMenuBack {
    pub filter: SessionFilter,
    pub selected_id: Option<String>,
}

/// TS: app.tsx ReviewLabels (the gated step's Enter and s hints).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewLabels {
    pub enter: Option<HintPart>,
    pub skip: Option<HintPart>,
}

/// What s does on the trust review (TS `skip`: `undefined` resumes ignoring the override, `null` cancels).
#[derive(Clone, Default)]
pub enum ReviewSkip {
    #[default]
    Resume,
    Cancel,
    Run(AppAction<ProjectInfo>),
}

impl std::fmt::Debug for ReviewSkip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ReviewSkip::Resume => "Resume",
            ReviewSkip::Cancel => "Cancel",
            ReviewSkip::Run(_) => "Run(..)",
        })
    }
}

/// TS: app.tsx `review` state: the inline repository-config review, the cwd it was resolved for and the action it
/// gates (none for an explicit T review).
#[derive(Clone)]
pub struct Review {
    pub project: ProjectInfo,
    pub cwd: String,
    pub resume: Option<AppAction<Option<ProjectInfo>>>,
    pub skip: ReviewSkip,
    pub labels: Option<ReviewLabels>,
    pub purpose: Option<String>,
    /// Where closing the review returns (Settings' T); otherwise browse.
    pub back: Option<AppCallback>,
}

impl std::fmt::Debug for Review {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Review")
            .field("cwd", &self.cwd)
            .field("skip", &self.skip)
            .field("labels", &self.labels)
            .field("purpose", &self.purpose)
            .finish_non_exhaustive()
    }
}

/// review-project mode, and the scroll shared by the details modes (review, workspace info, confirm-loss).
#[derive(Debug, Default)]
pub struct ReviewState {
    pub review: Option<Review>,
    pub details_scroll: usize,
}

/// TS: app.tsx `actionProject`: the project (and session) the run list was opened for.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionProject {
    pub project: ProjectInfo,
    pub cwd: String,
    pub session_id: Option<String>,
}

/// pick-action mode (r, the run list).
#[derive(Debug, Default)]
pub struct ActionPickerState {
    /// Not in the TS: which list is open (`r`: actions; `T`: shells or Dev processes).
    pub kind: crate::app::modes::action_picker::RunListKind,
    pub action_project: Option<ActionProject>,
    pub action_index: usize,
    /// Not in the TS: how far the last action's output is scrolled up from its end (J/K), and how it was last drawn.
    pub output_scroll: usize,
    pub output_page: usize,
    pub output_max: usize,
    /// Not in the TS: the row (its menu key) whose stop or close waits for a second x.
    pub press_again: crate::press_again::PressAgain<String>,
}

/// TS: app.tsx `workspaceInfo`: keyed by session so a late response never shows in another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkspaceInfo {
    pub session_id: String,
    pub summary: Option<WorkspaceSummary>,
    pub pr_loading: bool,
    pub confirm_pr: bool,
    pub creating_pr: bool,
}

/// workspace-info mode (i).
#[derive(Debug, Default)]
pub struct WorkspaceInfoState {
    pub info: Option<WorkspaceInfo>,
    /// TS `workspaceRequestRef`.
    pub request: u64,
}

/// TS: app.tsx `cleanupCheck`: the deletion inspections of one session (worktree alone, and with its branch).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CleanupCheck {
    pub session_id: String,
    pub worktree: Option<SessionCleanupInspection>,
    pub branch: Option<SessionCleanupInspection>,
}

/// confirm-kill and confirm-loss modes (x, and typing DELETE).
#[derive(Debug, Default)]
pub struct KillState {
    pub cleanup_check: Option<CleanupCheck>,
    /// TS `cleanupRequestRef`.
    pub cleanup_request: u64,
    pub confirm_index: usize,
    pub force: bool,
    /// confirm-loss: what was typed (DELETE).
    pub confirmation_draft: String,
    pub pending_delete_branch: bool,
    /// TS: the 1.5 s "still running; press X" check after a kill.
    pub still_running_timer: Option<Timer>,
}

/// TS: app.tsx MergeFlow: the merge confirmation (m) of one session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MergeFlow {
    pub session_id: String,
    pub preview: Option<MergePreview>,
    pub preview_error: Option<String>,
    pub commit_first: bool,
    pub error: Option<String>,
    /// The selection is on the open-steps row (else on the options).
    pub on_steps: bool,
    /// The open steps of the lines the merge ticks stay under them (`keepOpenSteps`).
    pub keep_open_steps: bool,
    /// Not in the TS: the checkout the merge goes into (what the preview describes): the stacked target's worktree
    /// by default, else the launch checkout. Empty: not chosen, the default applies.
    pub target_cwd: String,
    /// Not in the TS: the stacked target's worktree, when the worktree has one that resolves: the default target.
    pub stacked_cwd: Option<String>,
    /// Not in the TS: the root of the worktree being merged (resolved), which is never a target.
    pub source_root: String,
    /// Not in the TS: `t`: the list of checkouts the merge can go into is open (instead of the confirmation).
    pub picking: Option<MergeTargetPicker>,
}

/// Not in the TS: the merge confirmation's list of checkouts to merge into (`t`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MergeTargetPicker {
    /// The checkouts on a branch other than the worktree being merged, the likely ones first; `None` while they are
    /// being listed.
    pub targets: Option<Vec<WorktreeInfoRecord>>,
    pub index: usize,
    /// The launch checkout, which the list names.
    pub launch_cwd: String,
}

/// TS: app.tsx `mergeConflict`: a conflicted merge's result, until it is kept or aborted.
#[derive(Clone, Debug, PartialEq)]
pub struct MergeConflict {
    pub session_id: String,
    pub result: WorktreeMergeResult,
    /// Not in the TS: the checkout the merge went into, where it is in progress (kept or aborted there).
    pub target_cwd: String,
}

/// confirm-merge and merge-conflicts modes (m).
#[derive(Debug, Default)]
pub struct MergeState {
    pub confirm_index: usize,
    pub flow: Option<MergeFlow>,
    /// TS `mergeRequestRef`.
    pub request: u64,
    pub conflict: Option<MergeConflict>,
    /// Not in the TS: the launch checkout's branch, as the last preview of a merge into it said (the end of a stacked
    /// merge's path).
    pub launch_branch: Option<String>,
}

/// confirm-remove mode (Backspace on an archived session).
#[derive(Debug, Default)]
pub struct RemoveState {
    /// What is still open in its note (empty: nothing), which can go into its line's note first.
    pub open_note: String,
    /// The title of the line it is on, when it is on one.
    pub line: Option<String>,
}

/// TS: app.tsx `taskStart`: the task a new session starts from (n on the board).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskStart {
    pub id: String,
    pub title: String,
}

/// pick-program, enter-name and pick-worktree modes (n / N).
#[derive(Debug)]
pub struct CreateState {
    pub program_index: usize,
    pub draft_name: String,
    pub parent_id: Option<String>,
    pub sub_session_kind: Option<SubSessionKind>,
    pub worktree_mode: WorktreeMode,
    pub worktrees: Vec<WorktreeInfoRecord>,
    pub worktree_query: String,
    /// Typing into the existing-worktree search (after /).
    pub worktree_typing: bool,
    pub worktree_index: usize,
    /// A clean child starting from the parent's exported handoff.
    pub handoff_from_id: Option<String>,
    /// Not in the TS: a top-level fork (⑂ with n): the session whose conversation it copies.
    pub fork_from_id: Option<String>,
    pub task_start: Option<TaskStart>,
    pub branch_list: Option<BranchList>,
    /// The new worktree's base (↑↓; 0: the setting).
    pub base_index: usize,
}

/// The *Flow.tsx screens and the help guide (TS: their hooks' state).
#[derive(Default)]
pub struct Flows {
    pub help: HelpView,
    pub agents: AgentsFlow,
    pub changes: ChangesFlow,
    pub notes: NotesFlow,
    pub settings: SettingsFlow,
    pub tasks: TasksFlow,
    pub worktrees: WorktreesFlow,
}

impl std::fmt::Debug for Flows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Flows").finish_non_exhaustive()
    }
}

/// Timers and intervals the app runs (each cancelled when replaced or dropped, like an effect's cleanup).
#[derive(Debug, Default)]
pub struct AppTimers {
    /// The status spinner while a session works (120 ms).
    pub spinner: Option<Interval>,
    /// Confirms a typed session number after 300 ms.
    pub numeric_selection: Option<Timer>,
    /// Re-renders when the selected session's shown age changes.
    pub clock: Option<Timer>,
}

/// Not in the TS: J/K moves shown at once and written to the daemon once you stop moving
/// ([`crate::app::modes::browse::reorder_selected`]).
#[derive(Debug, Default)]
pub struct ReorderState {
    /// The orders shown in place of the daemon's until the writes settle.
    pub orders: HashMap<String, f64>,
    /// The daemon's latest order of each session in `orders`, put back when the writes settle.
    pub saved: HashMap<String, Option<JsNumber>>,
    /// The session whose move is not written yet, and the timer that writes it.
    pub moving: Option<String>,
    pub timer: Option<Timer>,
    /// Writes sent and not answered; an exit waits for them (up to `exit_wait`).
    pub writing: usize,
    pub exit_wait: Option<Timer>,
    /// The exit stopped waiting.
    pub exit_waited: bool,
}

/// Not in the TS: how far the open dialog's body is scrolled, and how it scrolled when last drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DialogState {
    /// The dialog mode the scroll belongs to; another dialog starts at the top.
    pub mode: Option<Mode>,
    pub scroll: usize,
    pub last: crate::primitives::DialogScroll,
}

/// TS: the App component: every piece of its state.
#[derive(Debug)]
pub struct App {
    pub props: AppProps,
    pub connection: Connection,
    pub mode: Mode,
    pub browse: BrowseState,
    pub panes: PaneRecords,
    pub data: RepoData,
    pub messages: Messages,
    pub preview_focus: PreviewFocusState,
    pub filter: Option<FilterMenuBack>,
    pub review: ReviewState,
    pub action_picker: ActionPickerState,
    pub workspace_info: WorkspaceInfoState,
    pub kill: KillState,
    pub merge: MergeState,
    pub remove: RemoveState,
    /// Not in the TS: confirm-resume's checklist.
    pub resume: crate::app::modes::resume::ResumeState,
    /// Not in the TS: orchestrator plans waiting for an answer (confirm-plan).
    pub plans: crate::app::modes::plan::PlanState,
    /// Not in the TS: the messages view (`e`).
    pub messages_view: crate::app::modes::messages::MessagesViewState,
    /// Not in the TS: the All projects screen (`L`).
    pub projects: crate::app::modes::projects::ProjectsState,
    pub create: CreateState,
    /// Not in the TS: the open dialog's body scroll (J/K, PgUp/PgDn).
    pub dialog: DialogState,
    pub flows: Flows,
    pub timers: AppTimers,
    pub reorder: ReorderState,
    /// The effects' last dependencies and their in-flight work (crates/ui/src/app/effects.rs).
    pub effects: EffectState,
}

/// TS: app.tsx DEFAULT_SCROLL_SENSITIVITY (now 1: every wheel event).
pub use deckhand_core::wheel::DEFAULT_SCROLL_SENSITIVITY;

/// TS: app.tsx EMPTY_PREVIEW.
pub fn empty_preview() -> PreviewRecord {
    PreviewRecord::default()
}

/// TS: app.tsx EMPTY_TERMINAL / EMPTY_DEV / EMPTY_ACTION (`{content: '', live: false}`).
pub fn empty_pane() -> TerminalRecord {
    TerminalRecord::default()
}

impl App {
    /// TS: the App component's initial state from its props (`useState` initialisers).
    pub fn new(props: AppProps, dispatch: Dispatch<App>, terminal_size: TerminalSize) -> App {
        let mut session_tabs = props.initial_session_tabs.clone().unwrap_or_default();
        if let (Some(id), Some(tab)) = (&props.initial_selected_id, props.initial_active_tab) {
            session_tabs.insert(id.clone(), tab);
        }
        let active_tab = match &props.initial_selected_id {
            Some(id) => session_tabs.get(id).copied().unwrap_or(RightPaneTab::Preview),
            None => props.initial_active_tab.unwrap_or(RightPaneTab::Preview),
        };
        let active_tab = crate::app::usable_tab(props.plain_folder, active_tab);
        App {
            connection: Connection {
                dispatch,
                client: None,
                epoch: 0,
                connecting: None,
                reconnect_timer: None,
                exit: None,
            },
            mode: Mode::Browse,
            browse: BrowseState {
                session_filter: props.initial_session_filter.unwrap_or(SessionFilter::Active),
                session_view: props.initial_session_view.unwrap_or(SessionView::Order),
                exited_collapsed: props.initial_exited_collapsed.unwrap_or(false),
                session_query: props.initial_session_query.clone().unwrap_or_default(),
                idea: Default::default(),
                collapsed_session_ids: props.initial_collapsed_session_ids.iter().flatten().cloned().collect(),
                collapse_levels: props.initial_collapse_levels.clone().unwrap_or_default(),
                legacy_hidden_exited: props.initial_hidden_exited_session_ids.clone().unwrap_or_default(),
                fold_hidden: None,
                fold_seen: Default::default(),
                selected_id: props.initial_selected_id.clone(),
                session_tabs,
                active_tab,
                numeric_selection: String::new(),
                press_again: crate::press_again::PressAgain::default(),
                cascade: None,
                spinner_index: 0,
                clock_tick: 0,
                terminal_size,
                sidebar_percent: None,
                sidebar_content: None,
                sidebar_fit_pending: true,
            },
            panes: PaneRecords {
                preview: empty_preview(),
                terminal: empty_pane(),
                changes: deckhand_core::changes_model::empty_changes(),
                changes_watched: false,
                dev: empty_pane(),
                dev_updates: 0,
                dev_process: props.initial_dev_process.clone(),
                action: empty_pane(),
                // Not in the TS: the Terminal tab shows only shells now; an action view kept from before shows the first.
                terminal_view: match props.initial_terminal_view.unwrap_or_default() {
                    crate::panes::terminal::TerminalView::Action => crate::panes::terminal::TerminalView::Shell(0),
                    view => view,
                },
            },
            data: RepoData::default(),
            messages: Messages::default(),
            preview_focus: PreviewFocusState {
                scroll_offset: 0,
                scroll_sensitivity: DEFAULT_SCROLL_SENSITIVITY,
                wheel: deckhand_core::wheel::WheelScaler::default(),
                session_id: None,
                shell: None,
                in_paste: false,
                body: None,
                held_since: None,
                ctrl_c_hinted: false,
                held_h: None,
                last_key_at: None,
                selection: None,
                clipboard: crate::clipboard::Clipboard::default(),
            },
            filter: None,
            review: ReviewState::default(),
            action_picker: ActionPickerState::default(),
            workspace_info: WorkspaceInfoState::default(),
            kill: KillState::default(),
            merge: MergeState::default(),
            remove: RemoveState::default(),
            resume: Default::default(),
            plans: crate::app::modes::plan::PlanState {
                reattach: props.plan_reattach.clone(),
                ..Default::default()
            },
            messages_view: Default::default(),
            projects: Default::default(),
            dialog: DialogState::default(),
            create: CreateState {
                program_index: 0,
                draft_name: String::new(),
                parent_id: None,
                sub_session_kind: None,
                worktree_mode: WorktreeMode::None,
                worktrees: Vec::new(),
                worktree_query: String::new(),
                worktree_typing: false,
                worktree_index: 0,
                handoff_from_id: None,
                fork_from_id: None,
                task_start: None,
                branch_list: None,
                base_index: 0,
            },
            flows: Flows {
                tasks: TasksFlow {
                    collapsed_steps: props.initial_collapsed_task_steps.clone().unwrap_or_default(),
                    ..TasksFlow::default()
                },
                ..Flows::default()
            },
            timers: AppTimers::default(),
            reorder: ReorderState::default(),
            effects: EffectState::default(),
            props,
        }
    }

    /// The dispatcher for updates from async work.
    pub fn dispatch(&self) -> &Dispatch<App> {
        &self.connection.dispatch
    }

    /// The daemon client, once connected.
    pub fn client(&self) -> Option<Rc<LiveClient>> {
        self.connection.client.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_names_round_trip_in_ts_order() {
        let names: Vec<&str> = Mode::ALL.iter().map(|mode| mode.as_str()).collect();
        assert_eq!(
            names,
            [
                "browse",
                "preview-focus",
                "changes-focus",
                "notes-focus",
                "pick-program",
                "enter-name",
                "pick-worktree",
                "confirm-kill",
                "confirm-merge",
                "merge-conflicts",
                "help",
                "settings",
                "edit-project",
                "discard-project",
                "search",
                "workspace-info",
                "review-project",
                "pick-action",
                "confirm-loss",
                "agents",
                "tasks",
                "confirm-remove",
                "pick-filter",
                "worktrees",
                "terminal-focus",
                "confirm-resume",
                "confirm-plan",
                "enter-idea",
                "messages",
                "projects"
            ]
        );
        for mode in Mode::ALL {
            assert_eq!(Mode::from_name(mode.as_str()), Some(mode));
        }
        assert_eq!(Mode::from_name("nope"), None);
        assert!(Mode::Search.shows_tabs() && !Mode::Tasks.shows_tabs());
    }

    #[test]
    fn empty_records_match_ts() {
        let preview = empty_preview();
        assert_eq!(preview.content, "");
        assert!(!preview.live && preview.session_id.is_none());
        let pane = empty_pane();
        assert_eq!(pane.content, "");
        assert!(!pane.live);
        assert_eq!(TerminalSize::default(), TerminalSize { cols: 80, rows: 24 });
    }
}
