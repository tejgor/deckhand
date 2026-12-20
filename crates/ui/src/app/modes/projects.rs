//! The All projects screen (`L`): every project's sessions, grouped by project, whichever folder Deckhand was opened
//! in. The daemon sends them while the screen is open (`watch-projects`), apart from this repository's own
//! ([`crate::app::state::RepoData::repo_sessions`], which tasks, merges and worktrees read).
//!
//! - **The list** has a row per project (its sessions, `!` blocked on you, `◆` unread) and nothing else at first, so it
//!   stays short however many sessions there are: you pick a project. `c` shows one project's sessions under it and `*`
//!   every project's. The projects waiting on you come first, then by name, then those with nothing running; sessions
//!   are ordered as the state view orders them.
//! - **From here** you look (a project's sessions, the selected session's preview), attach (`enter`; detaching comes back here) or go on in
//!   another project (`enter` on its row, `→` on a session): the UI ends with [`UiExitResult::OpenProject`] and the
//!   loop starts it again there. Nothing else acts on another project's session, as the rest of the UI works on one
//!   repository.

use std::collections::HashSet;

use indexmap::IndexMap;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use deckhand_core::display::{
    HINT_SEPARATOR, HintPart, compact_path, display_session_title, fit_hint, program_glyph, program_name, status_color,
    status_glyph,
};
use deckhand_core::jsstr::path;
use deckhand_core::key::Input;
use deckhand_core::session_features::{
    session_blocked, session_has_unread_reply, session_needs_attention, with_reply_read,
};
use deckhand_core::session_order::sort_sessions_for_sidebar;
use deckhand_core::session_sections::order_by_section;
use deckhand_protocol::data::{
    PreviewRecord, ProjectRecord, ProjectSession, RightPaneTab, SessionRecord, SessionStatus, UiExitResult,
};

use crate::app::modes::open_folder::{self, FolderDialog};
use crate::app::state::{App, Mode};
use crate::keymap::{Binding, HelpRef, KeySpec, Keymap, NamedKey};
use crate::list_search::{ListSearch, SearchKey};
use crate::panes::preview::{PreviewPaneProps, render_preview_pane};
use crate::panes::sidebar::visible_range;
use crate::primitives::{
    Border, Column, Row, Seg, TextStyle, Wrap, bordered, draw_rows, inset, row_width, space_between, truncate,
    truncate_row,
};
use crate::theme::THEME;

/// The All projects screen's keys.
pub static KEYMAP: Keymap = &[
    Binding {
        keys: &[
            KeySpec::Char("j"),
            KeySpec::Char("k"),
            KeySpec::Char("g"),
            KeySpec::Char("G"),
            KeySpec::Named(NamedKey::Up),
            KeySpec::Named(NamedKey::Down),
            KeySpec::Named(NamedKey::Home),
            KeySpec::Named(NamedKey::End),
            KeySpec::Named(NamedKey::PageUp),
            KeySpec::Named(NamedKey::PageDown),
        ],
        action: "select a project or session",
        help: HelpRef::Hidden("moving through a list is what its on-screen hints say"),
    },
    Binding {
        keys: &[KeySpec::Char("J"), KeySpec::Char("K")],
        action: "next / previous project",
        help: HelpRef::Topic("All projects"),
    },
    Binding {
        keys: &[
            KeySpec::Named(NamedKey::Return),
            KeySpec::Char("o"),
            KeySpec::Named(NamedKey::Right),
            KeySpec::Char("l"),
        ],
        action: "attach to the session / open the project",
        help: HelpRef::Topic("All projects"),
    },
    Binding {
        keys: &[KeySpec::Char("n"), KeySpec::Char("a")],
        action: "new session in the project / open another folder, or make one",
        help: HelpRef::Topic("All projects"),
    },
    Binding {
        keys: &[KeySpec::Char("!"), KeySpec::Char(";")],
        action: "next session that needs you",
        help: HelpRef::Topic("All projects"),
    },
    Binding {
        keys: &[KeySpec::Char("c"), KeySpec::Char("*")],
        action: "show or hide the project's sessions / every project's",
        help: HelpRef::Topic("All projects"),
    },
    Binding {
        keys: &[KeySpec::Char("f"), KeySpec::Char("/")],
        action: "show finished sessions too, search",
        help: HelpRef::Topic("All projects"),
    },
    Binding {
        keys: &[
            KeySpec::Named(NamedKey::Escape),
            KeySpec::Char("h"),
            KeySpec::Named(NamedKey::Left),
            KeySpec::Char("L"),
        ],
        action: "back to this project",
        help: HelpRef::Hidden("the screen's own hint says esc goes back"),
    },
];

/// How many rows PgDn / PgUp (Ctrl+D / Ctrl+U) move.
const PAGE: usize = 10;

/// Which sessions the screen lists (`f`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectsFilter {
    /// Running ones that are not archived.
    #[default]
    Running,
    /// Exited ones too.
    Exited,
    /// Archived ones too: every session.
    All,
}

impl ProjectsFilter {
    fn next(self) -> Self {
        match self {
            ProjectsFilter::Running => ProjectsFilter::Exited,
            ProjectsFilter::Exited => ProjectsFilter::All,
            ProjectsFilter::All => ProjectsFilter::Running,
        }
    }

    fn label(self) -> &'static str {
        match self {
            ProjectsFilter::Running => "running",
            ProjectsFilter::Exited => "+ exited",
            ProjectsFilter::All => "+ archived",
        }
    }

    fn lists(self, session: &SessionRecord) -> bool {
        let archived = session.archived_at.as_deref().is_some_and(|at| !at.is_empty());
        match self {
            ProjectsFilter::Running => !archived && session.status != SessionStatus::Exited,
            ProjectsFilter::Exited => !archived,
            ProjectsFilter::All => true,
        }
    }
}

/// A row of the list: a project (its key) or a session (its ID).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKey {
    Project(String),
    Session(String),
}

/// What the screen keeps while Deckhand runs, across an attach and the projects opened from it.
#[derive(Clone, Debug, Default)]
pub struct ProjectsMemory {
    /// `None`: the project Deckhand is open in.
    pub selected: Option<RowKey>,
    /// Every project shows its sessions (`*`, the filter menu's "all"), not only its own row.
    pub all: bool,
    /// The projects (by key) shown the other way round (`c`).
    pub toggled: HashSet<String>,
    pub filter: ProjectsFilter,
}

impl ProjectsMemory {
    /// Whether the project's sessions are listed under it.
    fn expands(&self, key: &str) -> bool {
        self.all != self.toggled.contains(key)
    }

    fn toggle(&mut self, key: &str) {
        if !self.toggled.remove(key) {
            self.toggled.insert(key.to_owned());
        }
    }

    fn expand(&mut self, key: &str) {
        if !self.expands(key) {
            self.toggle(key);
        }
    }
}

/// The All projects screen's state.
#[derive(Debug, Default)]
pub struct ProjectsState {
    /// Every session the daemon told of, by ID.
    pub sessions: IndexMap<String, ProjectSession>,
    /// The daemon answered (until then the list is not empty, only unknown).
    pub loaded: bool,
    pub view: ProjectsMemory,
    /// Where the selection was, for a row that went away.
    pub index: usize,
    pub search: ListSearch,
    /// The selected session's screen.
    pub preview: PreviewRecord,
    /// The folder dialog (`a`), while open.
    pub folder: Option<FolderDialog>,
}

/// One project with the sessions listed under it.
#[derive(Debug)]
pub struct Group<'a> {
    pub project: &'a ProjectRecord,
    pub name: String,
    /// The project Deckhand is open in.
    pub here: bool,
    pub blocked: usize,
    pub unread: usize,
    /// Its sessions that the filter and the search list, shown under it or not.
    pub sessions: Vec<&'a SessionRecord>,
    pub expanded: bool,
    /// The search names the project itself, so it stays one row until `c` (one found by its sessions shows them).
    pub named: bool,
}

pub(crate) fn same_path(a: &str, b: &str) -> bool {
    path::resolve(a) == path::resolve(b)
}

/// The projects, in order: every one with a session that is not archived (a deleted folder's only while one is listed),
/// so one with nothing running can be picked too. A search lists those it finds, by name or by a session.
pub fn groups(app: &App) -> Vec<Group<'_>> {
    struct Found<'a> {
        project: &'a ProjectRecord,
        here: bool,
        /// It has a session that is not archived.
        open: bool,
        sessions: Vec<&'a SessionRecord>,
    }
    let state = &app.projects;
    let terms = state.search.terms();
    let mut by_key: IndexMap<&str, Found<'_>> = IndexMap::new();
    for item in state.sessions.values() {
        let session: &SessionRecord = &item.session;
        let found = by_key.entry(item.project.key.as_str()).or_insert_with(|| Found {
            project: &item.project,
            here: same_path(&item.project.root, &app.props.repo_root),
            open: false,
            sessions: Vec::new(),
        });
        found.here |= same_path(&session.repo_root, &app.props.repo_root);
        found.open |= ProjectsFilter::Exited.lists(session);
        if state.view.filter.lists(session) {
            found.sessions.push(session);
        }
    }
    let base = |root: &str| path::basename(root);
    let names: Vec<String> = by_key.values().map(|found| base(&found.project.root)).collect();
    let mut groups: Vec<Group<'_>> = by_key
        .into_values()
        .filter_map(|found| {
            let project = found.project;
            let name = base(&project.root);
            // Two projects of the same name are told apart by the folder they are in.
            let name = if names.iter().filter(|other| **other == name).count() > 1 {
                format!("{}/{name}", base(&path::dirname(&project.root)))
            } else {
                name
            };
            let sessions: Vec<&SessionRecord> = found
                .sessions
                .into_iter()
                .filter(|session| {
                    terms.matches(&[
                        &name,
                        &session.title,
                        program_name(session.program),
                        session.path_title.as_deref().unwrap_or_default(),
                        session
                            .worktree
                            .as_ref()
                            .and_then(|worktree| worktree.branch.as_deref())
                            .unwrap_or_default(),
                    ])
                })
                .collect();
            let named = !terms.is_empty() && terms.matches(&[&name]);
            let pickable = found.open && project.missing != Some(true) && (terms.is_empty() || named);
            if sessions.is_empty() && !pickable {
                return None;
            }
            let sorted = sort_sessions_for_sidebar(&sessions);
            let sessions: Vec<&SessionRecord> =
                order_by_section(&sorted).into_iter().map(|session| **session).collect();
            Some(Group {
                here: found.here,
                blocked: sessions.iter().filter(|session| session_blocked(session)).count(),
                unread: sessions
                    .iter()
                    .filter(|session| session_has_unread_reply(session))
                    .count(),
                expanded: state.view.expands(&project.key) || (!terms.is_empty() && !named),
                named,
                project,
                name,
                sessions,
            })
        })
        .collect();
    groups.sort_by_cached_key(|group| {
        let waits = match (group.blocked, group.unread, group.sessions.len()) {
            (0, 0, 0) => 3,
            (0, 0, _) => 2,
            (0, ..) => 1,
            _ => 0,
        };
        (waits, group.name.to_lowercase(), group.project.root.clone())
    });
    groups
}

/// The list's rows, top to bottom.
fn row_keys(groups: &[Group<'_>]) -> Vec<RowKey> {
    let mut rows = Vec::new();
    for group in groups {
        rows.push(RowKey::Project(group.project.key.clone()));
        if group.expanded {
            rows.extend(group.sessions.iter().map(|session| RowKey::Session(session.id.clone())));
        }
    }
    rows
}

/// The selected row: the one selected, the project of a session not shown, else the one now where it was.
fn selected_index(state: &ProjectsState, rows: &[RowKey]) -> usize {
    let at = |wanted: &RowKey| rows.iter().position(|row| row == wanted);
    state
        .view
        .selected
        .as_ref()
        .and_then(|selected| {
            at(selected).or_else(|| match selected {
                RowKey::Session(id) => at(&RowKey::Project(state.sessions.get(id)?.project.key.clone())),
                RowKey::Project(_) => None,
            })
        })
        .unwrap_or_else(|| state.index.min(rows.len().saturating_sub(1)))
}

/// The selected session's ID (`None` on a project's row).
pub fn selected_session_id(app: &App) -> Option<String> {
    let rows = row_keys(&groups(app));
    match rows.get(selected_index(&app.projects, &rows)) {
        Some(RowKey::Session(id)) => Some(id.clone()),
        _ => None,
    }
}

/// Keeps the selection on a listed row once the sessions are known, remembering where it is. Nothing selected yet:
/// the project Deckhand is open in.
pub fn settle_selection(app: &mut App) {
    if app.mode != Mode::Projects || !app.projects.loaded {
        return;
    }
    let (rows, here) = {
        let groups = groups(app);
        let here = groups
            .iter()
            .find(|group| group.here)
            .map(|group| RowKey::Project(group.project.key.clone()));
        (row_keys(&groups), here)
    };
    if rows.is_empty() {
        return;
    }
    if app.projects.view.selected.is_none() {
        app.projects.view.selected = here;
    }
    let index = selected_index(&app.projects, &rows);
    select(app, &rows, index);
}

fn select(app: &mut App, rows: &[RowKey], index: usize) {
    if let Some(row) = rows.get(index) {
        app.projects.index = index;
        app.projects.view.selected = Some(row.clone());
    }
}

/// `L`: the projects, on the one Deckhand is open in.
pub fn open(app: &mut App) {
    let view = app.props.projects_memory.borrow().clone();
    app.projects = ProjectsState {
        view: ProjectsMemory { selected: None, ..view },
        ..ProjectsState::default()
    };
    app.set_mode(Mode::Projects);
}

/// The screen as it was left for an attach, on the same session.
pub fn reopen(app: &mut App) {
    open(app);
    app.projects.view.selected = app.props.projects_memory.borrow().selected.clone();
}

pub(crate) fn remember(app: &App) {
    app.props.projects_memory.replace(app.projects.view.clone());
}

pub(crate) fn close(app: &mut App) {
    remember(app);
    app.projects = ProjectsState::default();
    app.set_mode(Mode::Browse);
}

/// `watch-projects`' answer: every session there is.
pub fn set_sessions(app: &mut App, sessions: Vec<ProjectSession>) {
    app.projects.sessions = sessions
        .into_iter()
        .map(|item| (item.session.id.clone(), read_marked(item)))
        .collect();
    app.projects.loaded = true;
}

/// `project-session-updated`.
pub fn session_updated(app: &mut App, item: ProjectSession) {
    if app.mode == Mode::Projects {
        app.projects.sessions.insert(item.session.id.clone(), read_marked(item));
    }
}

/// `project-session-removed`.
pub fn session_removed(app: &mut App, session_id: &str) {
    app.projects.sessions.shift_remove(session_id);
}

/// The reply's read mark, derived as for the sidebar's sessions.
fn read_marked(item: ProjectSession) -> ProjectSession {
    ProjectSession {
        project: item.project,
        session: with_reply_read(item.session.into_inner()).into(),
    }
}

/// The screen's keys.
pub fn handle_projects(app: &mut App, input: &Input) {
    let key = &input.key;
    let text = input.input.as_str();
    if app.projects.folder.is_some() {
        open_folder::handle_key(app, input);
        return;
    }
    if app.projects.search.typing {
        let moved = match app.projects.search.type_key(input) {
            SearchKey::Up => -1,
            SearchKey::Down => 1,
            SearchKey::Changed => {
                select_first_match(app);
                return;
            }
            SearchKey::Kept | SearchKey::Ignored => return,
        };
        move_by(app, moved);
        return;
    }
    if key.escape && app.projects.search.active() {
        app.projects.search.clear();
        return;
    }
    if key.escape || key.left_arrow || text == "h" || text == "L" {
        close(app);
        return;
    }
    let page = isize::try_from(PAGE).unwrap_or(1);
    match text {
        "j" => return move_by(app, 1),
        "k" => return move_by(app, -1),
        "g" => return move_by(app, isize::MIN),
        "G" => return move_by(app, isize::MAX),
        "J" => return move_to(app, true, |row, _| matches!(row, RowKey::Project(_))),
        "K" => return move_to(app, false, |row, _| matches!(row, RowKey::Project(_))),
        "!" | ";" => return next_waiting(app),
        "/" => return app.projects.search.start(),
        "a" => return open_folder::open(app),
        "n" => return new_session(app),
        "c" => return toggle_project(app),
        "*" => return toggle_all(app),
        "f" => {
            app.projects.view.filter = app.projects.view.filter.next();
            return;
        }
        _ => {}
    }
    if key.down_arrow {
        move_by(app, 1);
    } else if key.up_arrow {
        move_by(app, -1);
    } else if key.page_down {
        move_by(app, page);
    } else if key.page_up {
        move_by(app, -page);
    } else if key.home {
        move_by(app, isize::MIN);
    } else if key.end {
        move_by(app, isize::MAX);
    } else if key.return_ || text == "o" {
        go(app, true);
    } else if key.right_arrow || text == "l" {
        go(app, false);
    }
}

fn move_by(app: &mut App, by: isize) {
    let rows = row_keys(&groups(app));
    let last = rows.len().saturating_sub(1);
    let next = selected_index(&app.projects, &rows).saturating_add_signed(by).min(last);
    select(app, &rows, next);
}

/// Selects the nearest row below (`down`) or above that `wanted` accepts.
fn move_to(app: &mut App, down: bool, wanted: impl Fn(&RowKey, &App) -> bool) {
    let rows = row_keys(&groups(app));
    let current = selected_index(&app.projects, &rows);
    let next = if down {
        (current + 1..rows.len()).find(|index| wanted(&rows[*index], app))
    } else {
        (0..current).rev().find(|index| wanted(&rows[*index], app))
    };
    if let Some(next) = next {
        select(app, &rows, next);
    }
}

/// A changed search selects the project it names, else the first session it finds.
fn select_first_match(app: &mut App) {
    if app.projects.search.query.is_empty() {
        return;
    }
    let (rows, named) = {
        let terms = app.projects.search.terms();
        let groups = groups(app);
        let named = groups
            .iter()
            .find(|group| terms.matches(&[&group.name]))
            .map(|group| RowKey::Project(group.project.key.clone()));
        (row_keys(&groups), named)
    };
    let found = rows.iter().position(|row| match &named {
        Some(project) => row == project,
        None => matches!(row, RowKey::Session(_)),
    });
    if let Some(index) = found {
        select(app, &rows, index);
    }
}

/// `!`: the next session that needs you, blocked ones before unread replies, going round; its project shows its sessions.
fn next_waiting(app: &mut App) {
    let next = {
        let groups = groups(app);
        let waiting: Vec<(&str, &SessionRecord)> = groups
            .iter()
            .flat_map(|group| {
                group
                    .sessions
                    .iter()
                    .map(|session| (group.project.key.as_str(), *session))
            })
            .filter(|(_, session)| session_needs_attention(session))
            .collect();
        let blocked: Vec<_> = waiting
            .iter()
            .filter(|(_, session)| session_blocked(session))
            .copied()
            .collect();
        let waiting = if blocked.is_empty() { waiting } else { blocked };
        let current = waiting
            .iter()
            .position(|(_, session)| app.projects.view.selected == Some(RowKey::Session(session.id.clone())));
        let at = current.map_or(0, |index| (index + 1) % waiting.len().max(1));
        waiting
            .get(at)
            .map(|(key, session)| ((*key).to_owned(), session.id.clone()))
    };
    match next {
        Some((key, id)) => {
            app.projects.view.expand(&key);
            app.projects.view.selected = Some(RowKey::Session(id));
        }
        None => app.set_status(Some("No session in any project needs you".to_owned())),
    }
}

/// The project of the selected row.
fn selected_project(app: &App) -> Option<String> {
    let rows = row_keys(&groups(app));
    match rows.get(selected_index(&app.projects, &rows))? {
        RowKey::Project(key) => Some(key.clone()),
        RowKey::Session(id) => Some(app.projects.sessions.get(id)?.project.key.clone()),
    }
}

/// Whether `c` does something on the selected row: not on a project a search found by its sessions, which shows them.
fn can_toggle(app: &App) -> bool {
    app.projects.search.query.is_empty()
        || selected_project(app)
            .is_some_and(|key| groups(app).iter().any(|group| group.named && group.project.key == key))
}

/// `c`: shows the selected row's project's sessions under it, or hides them (onto its row).
fn toggle_project(app: &mut App) {
    if !can_toggle(app) {
        return;
    }
    if let Some(key) = selected_project(app) {
        app.projects.view.toggle(&key);
        app.projects.view.selected = Some(RowKey::Project(key));
    }
}

/// `*`: every project's sessions, or only the projects (onto the selected session's).
fn toggle_all(app: &mut App) {
    if !app.projects.search.query.is_empty() {
        return;
    }
    let key = selected_project(app);
    let view = &mut app.projects.view;
    view.all = !view.all;
    view.toggled.clear();
    if !view.all {
        view.selected = key.map(RowKey::Project);
    }
}

/// `enter` (`attach`) and `→`: a running session is attached to with `enter`; anything else opens its project, with
/// the session selected.
fn go(app: &mut App, attach: bool) {
    let rows = row_keys(&groups(app));
    match rows.get(selected_index(&app.projects, &rows)).cloned() {
        Some(RowKey::Project(key)) => {
            let found = groups(app)
                .into_iter()
                .find(|group| group.project.key == key)
                .map(|group| (group.project.clone(), group.here));
            let Some((project, here)) = found else { return };
            if here {
                close(app);
            } else {
                open_project(app, &project, project.root.clone(), None);
            }
        }
        Some(RowKey::Session(id)) => {
            let Some(item) = app.projects.sessions.get(&id).cloned() else {
                return;
            };
            if attach && item.session.status == SessionStatus::Running {
                // Found by a search: still listed on the way back.
                app.projects.view.expand(&item.project.key);
                attach_to(app, &item.session);
                return;
            }
            // Its own checkout lists it: the main one leaves out what was started in a linked worktree.
            let root = item.session.repo_root.clone();
            if same_path(&root, &app.props.repo_root) || app.sessions().iter().any(|session| session.id == id) {
                close(app);
                app.set_active_tab(RightPaneTab::Preview);
                app.go_to_session(&id);
            } else {
                open_project(app, &item.project, root, Some(id));
            }
        }
        None => {}
    }
}

fn open_project(app: &mut App, project: &ProjectRecord, root: String, session_id: Option<String>) {
    if project.missing == Some(true) {
        app.set_error(Some(format!(
            "{} can't be opened: the folder is gone or Git can't read it",
            project.root
        )));
        return;
    }
    remember(app);
    app.exit_with(UiExitResult::OpenProject {
        root,
        session_id,
        new_session: false,
    });
}

/// `n`: the new-session form in the selected row's project.
fn new_session(app: &mut App) {
    let Some(key) = selected_project(app) else { return };
    let found = groups(app)
        .into_iter()
        .find(|group| group.project.key == key)
        .map(|group| (group.project.clone(), group.here));
    let Some((project, here)) = found else { return };
    if project.missing == Some(true) {
        open_project(app, &project, project.root.clone(), None);
        return;
    }
    let root = if here {
        app.props.repo_root.clone()
    } else {
        project.root
    };
    open_folder::go(app, root, true);
}

fn attach_to(app: &mut App, session: &SessionRecord) {
    remember(app);
    let title = title_of(app, session);
    app.exit_with(UiExitResult::AttachProject {
        root: session.repo_root.clone(),
        session_id: session.id.clone(),
        status_title: session.path_title.clone().unwrap_or_else(|| title.clone()),
        title,
    });
}

/// The session's title, a sub-session's after its parent's.
fn title_of(app: &App, session: &SessionRecord) -> String {
    let parent: Vec<&SessionRecord> = session
        .parent_session_id
        .as_ref()
        .and_then(|id| app.projects.sessions.get(id))
        .map(|item| -> &SessionRecord { &item.session })
        .into_iter()
        .collect();
    display_session_title(session, &parent)
}

/// The footer's hint (the search while there is one).
pub fn hint(app: &App, width: usize) -> String {
    // The dialog says its own keys.
    if app.projects.folder.is_some() {
        return String::new();
    }
    let search = &app.projects.search;
    if search.typing {
        return format!("{} • enter keep • esc clear", search.label());
    }
    let part = |text: &str, drop: Option<i32>| HintPart {
        text: text.to_owned(),
        short: None,
        drop,
    };
    let view = &app.projects.view;
    let mut parts = match &view.selected {
        Some(RowKey::Session(id)) => {
            let running = app
                .projects
                .sessions
                .get(id)
                .is_some_and(|item| item.session.status == SessionStatus::Running);
            let mut parts = vec![part("→ open in its project", None)];
            if running {
                parts.insert(0, part("enter attach", None));
            }
            parts
        }
        _ => vec![part("enter open project", None)],
    };
    let expanded = selected_project(app).is_some_and(|key| view.expands(&key));
    if can_toggle(app) {
        let text = if expanded { "c hide sessions" } else { "c show sessions" };
        parts.push(part(text, Some(2)));
    }
    if !search.active() {
        let text = if view.all { "* projects only" } else { "* all sessions" };
        parts.push(part(text, None));
    }
    parts.extend([
        part("n new session", Some(1)),
        part("a add a folder", Some(1)),
        part("! needs you", Some(2)),
        part("f filter", Some(3)),
        part("/ search", Some(2)),
        part(
            if search.active() {
                "esc clear search"
            } else {
                "esc back"
            },
            None,
        ),
    ]);
    fit_hint(&parts, width, HINT_SEPARATOR)
}

/// ` · ! 2 · ◆ 1`: what waits on you (nothing when nothing does).
fn waiting_segs(blocked: usize, unread: usize) -> Row {
    let mut row = Vec::new();
    if blocked > 0 {
        row.push(Seg::new(format!(" ! {blocked}"), TextStyle::fg(THEME.warn).bold(true)));
    }
    if unread > 0 {
        row.push(Seg::new(format!(" ◆ {unread}"), TextStyle::fg(THEME.accent).bold(true)));
    }
    row
}

/// A row `width` wide with `right` flush right, `left` cut to what it leaves.
fn split_row(left: &[Seg], right: &[Seg], width: usize) -> Row {
    let room = width.saturating_sub(row_width(right));
    space_between(&truncate_row(left, room, Wrap::TruncateEnd), right, width)
}

fn group_row(group: &Group<'_>, selected: bool, width: usize) -> Row {
    let muted = TextStyle::fg(THEME.muted);
    let mut left = vec![
        Seg::new(if group.expanded { "▾ " } else { "▸ " }, muted),
        Seg::new(group.name.clone(), TextStyle::fg(THEME.accent_soft).bold(true)),
    ];
    if group.here {
        left.push(Seg::new(" · here", muted));
    }
    if group.project.missing == Some(true) {
        left.push(Seg::new(" · folder gone", TextStyle::fg(THEME.error)));
    }
    let mut right = waiting_segs(group.blocked, group.unread);
    right.push(Seg::new(format!(" {}", group.sessions.len()), muted));
    highlighted(split_row(&left, &right, width), selected)
}

fn session_row(app: &App, session: &SessionRecord, selected: bool, width: usize) -> Row {
    let color = crate::theme::color(status_color(session));
    let archived = session.archived_at.as_deref().is_some_and(|at| !at.is_empty());
    let style = TextStyle::default().color(if archived { Some(THEME.muted) } else { color });
    let left = vec![
        Seg::plain("  "),
        Seg::new(format!("{} ", status_glyph(session, app.spinner_frame())), style),
        Seg::new(title_of(app, session), style.bold(session_has_unread_reply(session))),
    ];
    let right = vec![Seg::new(
        format!(" {}", program_glyph(session.program)),
        TextStyle::fg(THEME.muted),
    )];
    highlighted(split_row(&left, &right, width), selected)
}

/// The selected row as one inverse highlight, as in the sidebar.
fn highlighted(row: Row, selected: bool) -> Row {
    if !selected {
        return row;
    }
    row.into_iter()
        .map(|seg| Seg::new(seg.text, TextStyle::default().inverse(true)))
        .collect()
}

/// The list on the left, where the sidebar is.
fn render_list(app: &App, groups: &[Group<'_>], buf: &mut Buffer, area: Rect) {
    let inner = inset(bordered(buf, area, &Border::round(THEME.border), 0), 1, 1, 0, 0);
    let width = usize::from(inner.width);
    let state = &app.projects;
    let muted = TextStyle::fg(THEME.muted);
    let mut column = Column::new();
    let count = |of: fn(&Group<'_>) -> usize| groups.iter().map(of).sum::<usize>();
    let mut right = waiting_segs(count(|group| group.blocked), count(|group| group.unread));
    right.push(Seg::new(format!(" {}", count(|group| group.sessions.len())), muted));
    let title = [Seg::new("All projects", TextStyle::fg(THEME.accent).bold(true))];
    let label = Seg::new(format!(" {}", state.view.filter.label()), muted);
    // The filter's name is the first to go when narrow.
    if row_width(&title) + row_width(&right) + row_width(std::slice::from_ref(&label)) <= width {
        right.push(label);
    }
    column.push(split_row(&title, &right, width));
    if state.search.active() {
        column.push(truncate_row(
            &[Seg::new(state.search.label(), TextStyle::fg(THEME.active))],
            width,
            Wrap::TruncateEnd,
        ));
    }
    let rows = row_keys(groups);
    if rows.is_empty() {
        let text = if !state.loaded {
            "Loading…"
        } else if state.search.active() {
            "Nothing matches"
        } else {
            "No projects yet (a opens a folder)"
        };
        column.push(truncate_row(&[Seg::new(text, muted)], width, Wrap::TruncateEnd));
        column.draw(buf, inner);
        return;
    }
    let selected = selected_index(state, &rows);
    let room = usize::from(inner.height).saturating_sub(column.height()).max(1);
    let shown = visible_range(rows.len(), selected, room);
    let mut index = 0;
    for group in groups {
        let sessions: &[&SessionRecord] = if group.expanded { &group.sessions } else { &[] };
        if shown.contains(&index) {
            column.push(group_row(group, index == selected, width));
        }
        index += 1;
        for session in sessions {
            if shown.contains(&index) {
                column.push(session_row(app, session, index == selected, width));
            }
            index += 1;
        }
    }
    column.draw(buf, inner);
}

/// The right side of a project's row: where it is, what `enter` does, and its sessions at a glance.
fn project_rows(app: &App, group: &Group<'_>, width: usize, height: usize) -> Vec<Row> {
    let muted = TextStyle::fg(THEME.muted);
    let line = |text: &str, style: TextStyle| vec![Seg::new(truncate(text, width, Wrap::TruncateEnd), style)];
    let say = if group.project.missing == Some(true) {
        "The folder is gone or Git can't read it, so the project can't be opened."
    } else if group.here {
        "Deckhand is open here: enter goes back to it."
    } else {
        "enter opens this project: its sessions, tasks, notes and worktrees."
    };
    let mut rows = vec![
        line(&compact_path(&group.project.root, width), muted),
        line(say, muted),
        Vec::new(),
    ];
    if group.sessions.is_empty() {
        rows.push(line("Nothing running (f shows exited sessions)", muted));
        return rows;
    }
    let room = height.saturating_sub(rows.len()).max(1);
    // The last row says how many do not fit.
    let shown = if group.sessions.len() > room { room - 1 } else { room };
    for session in group.sessions.iter().take(shown) {
        rows.push(session_row(app, session, false, width));
    }
    let more = group.sessions.len().saturating_sub(shown);
    if more > 0 {
        rows.push(line(&format!("  … {more} more"), muted));
    }
    rows
}

/// The screen: the list, and beside it the selected session's preview or the selected project.
pub fn render(app: &App, buf: &mut Buffer, area: Rect) {
    let layout = app.layout();
    let groups = groups(app);
    let list = Rect::new(area.x, area.y, layout.sidebar_width, layout.content_height);
    render_list(app, &groups, buf, list);
    let right = Rect::new(
        area.x.saturating_add(layout.sidebar_width).saturating_add(1),
        area.y,
        layout.preview_width,
        layout.content_height,
    );
    let inner = bordered(buf, right, &Border::round(THEME.border), 1);
    let width = usize::from(inner.width);
    let rows = row_keys(&groups);
    let head = |text: String| {
        vec![Seg::new(
            truncate(&text, width, Wrap::TruncateEnd),
            TextStyle::fg(THEME.accent_soft).bold(true),
        )]
    };
    // The title takes the tab bar's place, so the preview is as large as in the session list: asking for another size
    // would resize the agent's terminal.
    let pane = Rect::new(
        inner.x,
        inner.y.saturating_add(2),
        layout.pane_inner_width,
        layout.pane_inner_height,
    );
    match rows.get(selected_index(&app.projects, &rows)) {
        Some(RowKey::Project(key)) => {
            if let Some(group) = groups.iter().find(|group| &group.project.key == key) {
                draw_rows(buf, inner, &[head(group.name.clone())]);
                let rows = project_rows(app, group, usize::from(pane.width), usize::from(pane.height));
                draw_rows(buf, pane, &rows);
            }
        }
        Some(RowKey::Session(id)) => {
            let found = groups
                .iter()
                .find_map(|group| Some((group, *group.sessions.iter().find(|session| &session.id == id)?)));
            if let Some((group, session)) = found {
                draw_rows(
                    buf,
                    inner,
                    &[head(format!("{} · {}", group.name, title_of(app, session)))],
                );
                // Until the daemon answers for this session: nothing, or what an exited one last showed.
                let mine = app.projects.preview.session_id.as_deref() == Some(id.as_str());
                let last = PreviewRecord {
                    session_id: Some(id.clone()),
                    content: session
                        .last_preview
                        .clone()
                        .filter(|_| session.status == SessionStatus::Exited)
                        .unwrap_or_default(),
                    ..PreviewRecord::default()
                };
                let props = PreviewPaneProps {
                    session: Some(session),
                    preview: if mine && !app.projects.preview.content.is_empty() {
                        &app.projects.preview
                    } else {
                        &last
                    },
                    spinner_frame: app.spinner_frame(),
                    focused: false,
                };
                render_preview_pane(&props, buf, pane);
            }
        }
        None => {}
    }
    open_folder::render(app, buf, right);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use deckhand_core::key::Key;
    use deckhand_protocol::data::AttentionState;
    use serde_json::{Value, json};

    use super::*;
    use crate::app::effects::run_effects;
    use crate::app::modes::browse::handle_browse;
    use crate::app::modes::browse::tests::{Daemon, apply, local, named, text};
    use crate::app::state::AppProps;
    use crate::app::test_support::{app, session};

    fn project(root: &str) -> ProjectRecord {
        ProjectRecord {
            key: format!("key:{root}"),
            root: root.to_owned(),
            missing: None,
        }
    }

    fn item(root: &str, id: &str, status: SessionStatus) -> ProjectSession {
        let mut record = session(id, &format!("Title {id}"), status);
        record.repo_root = root.to_owned();
        record.cwd = root.to_owned();
        ProjectSession {
            project: project(root),
            session: record.into(),
        }
    }

    fn attention(mut item: ProjectSession, state: AttentionState) -> ProjectSession {
        item.session.attention =
            serde_json::from_value(json!({"state": state.as_str(), "event": "e", "at": "2026-01-01T00:00:00.000Z"}))
                .unwrap();
        item
    }

    /// The screen open in `/repo` over four projects: `/repo` (a), `/dev/zeta` (z: asks), `/dev/beta` (b: unread, and
    /// bx exited) and `/old/beta` (o, its folder gone).
    fn shown() -> App {
        let (mut app, _rx) = app(AppProps::default());
        handle_browse(&mut app, &text("L"));
        assert_eq!(app.mode, Mode::Projects);
        let mut gone = item("/old/beta", "o", SessionStatus::Running);
        gone.project.missing = Some(true);
        set_sessions(
            &mut app,
            vec![
                item("/repo", "a", SessionStatus::Running),
                attention(
                    item("/dev/zeta", "z", SessionStatus::Running),
                    AttentionState::NeedsInput,
                ),
                attention(
                    item("/dev/beta", "b", SessionStatus::Running),
                    AttentionState::ResponseEnded,
                ),
                item("/dev/beta", "bx", SessionStatus::Exited),
                gone,
            ],
        );
        settle_selection(&mut app);
        app
    }

    /// [`shown`] with every project's sessions listed.
    fn shown_all() -> App {
        let mut app = shown();
        handle_projects(&mut app, &text("*"));
        app
    }

    fn header(root: &str) -> Option<RowKey> {
        Some(RowKey::Project(format!("key:{root}")))
    }

    fn listed(app: &App) -> Vec<(String, Vec<String>)> {
        groups(app)
            .iter()
            .map(|group| {
                let ids = group.sessions.iter().map(|session| session.id.clone()).collect();
                (group.name.clone(), ids)
            })
            .collect()
    }

    fn at(app: &App) -> Option<RowKey> {
        app.projects.view.selected.clone()
    }

    fn on(id: &str) -> Option<RowKey> {
        Some(RowKey::Session(id.to_owned()))
    }

    fn row(name: &str, ids: &[&str]) -> (String, Vec<String>) {
        (name.to_owned(), ids.iter().map(|id| (*id).to_owned()).collect())
    }

    #[test]
    fn projects_waiting_on_you_come_first_and_f_adds_finished_sessions() {
        let mut app = shown();
        assert_eq!(
            listed(&app),
            [
                row("zeta", &["z"]),
                row("dev/beta", &["b"]),
                row("old/beta", &["o"]),
                row("repo", &["a"])
            ],
            "asking, then unread, then by name; projects of one name say which"
        );
        let here: Vec<bool> = groups(&app).iter().map(|group| group.here).collect();
        assert_eq!(here, [false, false, false, true]);
        handle_projects(&mut app, &text("f"));
        assert_eq!(listed(&app)[1], row("dev/beta", &["b", "bx"]));
        // A reply read in the meantime no longer counts.
        let mut read = attention(
            item("/dev/beta", "b", SessionStatus::Running),
            AttentionState::ResponseEnded,
        );
        read.session.reply_read_at = Some("2026-01-02T00:00:00.000Z".into());
        session_updated(&mut app, read);
        assert!(groups(&app).iter().all(|group| group.unread == 0));
    }

    #[test]
    fn it_opens_on_the_projects_alone_and_c_or_star_show_sessions() {
        let mut app = shown();
        let only_projects = |app: &App| {
            row_keys(&groups(app))
                .iter()
                .all(|row| matches!(row, RowKey::Project(_)))
        };
        assert!(only_projects(&app), "however many sessions there are");
        assert_eq!(at(&app), header("/repo"), "on the project that is open");
        assert_eq!(selected_session_id(&app), None, "so no agent is previewed, nor resized");
        assert!(hint(&app, 200).starts_with("enter open project • c show sessions • * all sessions"));

        handle_projects(&mut app, &text("c"));
        assert_eq!(row_keys(&groups(&app)).last(), Some(&RowKey::Session("a".into())));
        assert_eq!(row_keys(&groups(&app)).len(), 5, "one project's only");
        handle_projects(&mut app, &text("*"));
        assert_eq!(row_keys(&groups(&app)).len(), 8, "every project's");
        session_updated(&mut app, item("/dev/new", "n", SessionStatus::Running));
        assert!(
            row_keys(&groups(&app)).contains(&RowKey::Session("n".into())),
            "a new project's too"
        );
        app.projects.view.selected = on("z");
        handle_projects(&mut app, &text("*"));
        assert!(only_projects(&app));
        assert_eq!(at(&app), header("/dev/zeta"), "on the session's project");
    }

    #[test]
    fn n_goes_to_the_rows_project_with_the_new_session_form() {
        for (selected, root) in [(on("z"), "/dev/zeta"), (header("/dev/beta"), "/dev/beta")] {
            let mut app = shown_all();
            app.projects.view.selected = selected;
            handle_projects(&mut app, &text("n"));
            assert_eq!(
                app.connection.exit,
                Some(UiExitResult::OpenProject {
                    root: root.into(),
                    session_id: None,
                    new_session: true
                })
            );
        }
        let mut app = shown_all();
        app.projects.view.selected = header("/old/beta");
        handle_projects(&mut app, &text("n"));
        assert!(
            app.connection.exit.is_none() && app.messages.error.is_some(),
            "its folder is gone"
        );
    }

    #[test]
    fn a_project_with_nothing_running_can_still_be_picked() {
        let mut app = shown();
        session_updated(&mut app, item("/dev/asleep", "s", SessionStatus::Exited));
        let mut archived = item("/dev/shelved", "v", SessionStatus::Exited);
        archived.session.archived_at = Some("2026-01-02T00:00:00.000Z".into());
        session_updated(&mut app, archived);
        let mut gone = item("/dev/gone", "g", SessionStatus::Exited);
        gone.project.missing = Some(true);
        session_updated(&mut app, gone);
        assert_eq!(
            listed(&app).last(),
            Some(&row("asleep", &[])),
            "last, with no sessions listed"
        );
        let names: Vec<String> = listed(&app).into_iter().map(|(name, _)| name).collect();
        assert!(
            !names.contains(&"shelved".into()) && !names.contains(&"gone".into()),
            "{names:?}"
        );
        app.projects.view.selected = header("/dev/asleep");
        handle_projects(
            &mut app,
            &named(Key {
                return_: true,
                ..Key::NONE
            }),
        );
        assert!(matches!(app.connection.exit, Some(UiExitResult::OpenProject { root, .. }) if root == "/dev/asleep"));
    }

    #[test]
    fn a_project_is_found_by_name_and_a_session_by_its_title() {
        let mut app = shown();
        for key in ["/", "zeta"] {
            handle_projects(&mut app, &text(key));
        }
        assert_eq!(at(&app), header("/dev/zeta"), "enter then opens it");
        assert_eq!(row_keys(&groups(&app)).len(), 1, "its sessions stay hidden");
        // Kept, c shows them without leaving the search, and hides them again.
        handle_projects(
            &mut app,
            &named(Key {
                return_: true,
                ..Key::NONE
            }),
        );
        assert!(hint(&app, 200).contains("c show sessions"));
        handle_projects(&mut app, &text("c"));
        assert_eq!(
            row_keys(&groups(&app)),
            [header("/dev/zeta").unwrap(), on("z").unwrap()]
        );
        handle_projects(&mut app, &text("c"));
        assert_eq!(row_keys(&groups(&app)).len(), 1);
        handle_projects(
            &mut app,
            &named(Key {
                escape: true,
                ..Key::NONE
            }),
        );
        for key in ["/", "title b"] {
            handle_projects(&mut app, &text(key));
        }
        assert_eq!(at(&app), on("b"));
        handle_projects(
            &mut app,
            &named(Key {
                return_: true,
                ..Key::NONE
            }),
        );
        assert!(!hint(&app, 200).contains("c hide"));
        handle_projects(&mut app, &text("c"));
        assert_eq!(at(&app), on("b"), "what the search found stays");
        handle_projects(
            &mut app,
            &named(Key {
                return_: true,
                ..Key::NONE
            }),
        );
        assert!(matches!(app.connection.exit, Some(UiExitResult::AttachProject { .. })));
        assert!(
            app.props.projects_memory.borrow().expands("key:/dev/beta"),
            "still listed on the way back"
        );
    }

    #[test]
    fn keys_move_by_project_to_what_waits_fold_and_search() {
        let mut app = shown_all();
        app.projects.view.selected = Some(RowKey::Project("key:/dev/zeta".into()));
        handle_projects(&mut app, &text("J"));
        assert_eq!(at(&app), Some(RowKey::Project("key:/dev/beta".into())));
        handle_projects(&mut app, &text("j"));
        assert_eq!(at(&app), on("b"));
        handle_projects(&mut app, &text("c"));
        assert_eq!(
            at(&app),
            Some(RowKey::Project("key:/dev/beta".into())),
            "folded onto its row"
        );
        assert!(!row_keys(&groups(&app)).contains(&RowKey::Session("b".into())));
        handle_projects(&mut app, &text("!"));
        assert_eq!(at(&app), on("z"), "what asks comes before an unread reply");
        session_removed(&mut app, "z");
        handle_projects(&mut app, &text("!"));
        assert_eq!(at(&app), on("b"), "its project shows its sessions again");

        for key in ["/", "zzz"] {
            handle_projects(&mut app, &text(key));
        }
        assert!(app.typing_in_field() && groups(&app).is_empty());
        handle_projects(
            &mut app,
            &named(Key {
                escape: true,
                ..Key::NONE
            }),
        );
        for key in ["/", "repo"] {
            handle_projects(&mut app, &text(key));
        }
        assert_eq!(at(&app), header("/repo"));
        handle_projects(
            &mut app,
            &named(Key {
                return_: true,
                ..Key::NONE
            }),
        );
        handle_projects(
            &mut app,
            &named(Key {
                escape: true,
                ..Key::NONE
            }),
        );
        assert_eq!(app.mode, Mode::Projects, "esc clears the search before it leaves");
    }

    #[test]
    fn a_row_that_goes_away_leaves_the_selection_where_it_was() {
        let mut app = shown_all();
        app.projects.view.selected = on("b");
        settle_selection(&mut app);
        session_removed(&mut app, "b");
        settle_selection(&mut app);
        // beta listed only b, so its row went too: old/beta's session is where b was.
        assert_eq!(at(&app), on("o"));
    }

    #[test]
    fn enter_attaches_or_opens_the_project_and_the_screen_comes_back_as_it_was() {
        let enter = named(Key {
            return_: true,
            ..Key::NONE
        });
        let exit = |selected: Option<RowKey>, input: &Input| {
            let mut app = shown_all();
            app.projects.view.filter = ProjectsFilter::Exited;
            app.projects.view.selected = selected.clone();
            handle_projects(&mut app, input);
            if app.connection.exit.is_some() {
                assert_eq!(app.props.projects_memory.borrow().selected, selected);
            }
            (app.connection.exit.clone(), app)
        };
        let open = |root: &str, id: Option<&str>| {
            Some(UiExitResult::OpenProject {
                root: root.to_owned(),
                session_id: id.map(str::to_owned),
                new_session: false,
            })
        };
        let (attached, _) = exit(on("z"), &enter);
        assert_eq!(
            attached,
            Some(UiExitResult::AttachProject {
                root: "/dev/zeta".into(),
                session_id: "z".into(),
                title: "Title z".into(),
                status_title: "Title z".into(),
            })
        );
        assert_eq!(exit(on("z"), &text("l")).0, open("/dev/zeta", Some("z")));
        assert_eq!(
            exit(on("bx"), &enter).0,
            open("/dev/beta", Some("bx")),
            "nothing to attach to"
        );
        let header = Some(RowKey::Project("key:/dev/zeta".into()));
        assert_eq!(exit(header, &enter).0, open("/dev/zeta", None));

        let (none, gone) = exit(on("o"), &text("l"));
        assert!(none.is_none() && gone.messages.error.unwrap().contains("/old/beta can't be opened"));
        let (none, here) = exit(Some(RowKey::Project("key:/repo".into())), &enter);
        assert!(
            none.is_none() && here.mode == Mode::Browse,
            "this project is open already"
        );
    }

    #[test]
    fn looking_asks_for_previews_at_the_session_lists_size() {
        // A preview resizes the agent's terminal, so another size here would resize agents back and forth.
        let mut app = shown();
        app.browse.sidebar_content = Some(24);
        let here = app.layout();
        app.set_mode(Mode::Browse);
        assert_eq!(here, app.layout());
    }

    #[test]
    fn this_projects_session_is_selected_in_the_sidebar() {
        let mut app = shown_all();
        app.data.repo_sessions = vec![
            session("a", "A", SessionStatus::Running),
            session("other", "Other", SessionStatus::Running),
        ];
        app.set_selected_id(Some("other".into()));
        app.projects.view.selected = on("a");
        handle_projects(&mut app, &text("l"));
        assert_eq!(app.mode, Mode::Browse);
        assert_eq!(app.browse.selected_id.as_deref(), Some("a"));
        assert!(app.connection.exit.is_none());
    }

    /// The next request of `kind` (others are skipped).
    async fn request(daemon: &mut Daemon, kind: &str) -> Value {
        let found = async {
            loop {
                let message = daemon.next().await;
                if message["type"] == kind {
                    return message;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), found)
            .await
            .unwrap_or_else(|_| panic!("no {kind} request"))
    }

    #[test]
    fn the_daemon_is_asked_while_the_screen_is_open_and_the_preview_is_its_own() {
        local(async {
            let (mut app, mut rx) = app(AppProps::default());
            let mut daemon = Daemon::connect(&mut app);
            run_effects(&mut app);
            handle_browse(&mut app, &text("L"));
            run_effects(&mut app);
            let watch = request(&mut daemon, "watch-projects").await;
            assert_eq!(watch["watch"], true);
            let answer = serde_json::to_value([item("/dev/zeta", "z", SessionStatus::Running)]).unwrap();
            daemon.ok(&watch, answer).await;
            tokio::time::timeout(Duration::from_secs(10), async {
                while !app.projects.loaded {
                    apply(&mut app, &mut rx).await;
                }
            })
            .await
            .unwrap();
            assert!(
                app.data.repo_sessions.is_empty(),
                "another project's session is not this repository's"
            );
            app.projects.view.all = true;
            app.projects.view.selected = on("z");
            run_effects(&mut app);
            let found = async {
                loop {
                    let preview = request(&mut daemon, "watch-preview").await;
                    if preview["sessionId"] == "z" {
                        return preview;
                    }
                }
            };
            let preview = tokio::time::timeout(Duration::from_secs(10), found).await.unwrap();
            daemon
                .ok(
                    &preview,
                    json!({"sessionId": "z", "content": "from zeta", "live": true}),
                )
                .await;
            tokio::time::timeout(Duration::from_secs(10), async {
                while app.projects.preview.content.is_empty() {
                    apply(&mut app, &mut rx).await;
                }
            })
            .await
            .unwrap();
            assert_eq!(app.panes.preview.content, "", "the sidebar's selection keeps its own");

            let mut buf = Buffer::empty(Rect::new(0, 0, 130, 33));
            render(&app, &mut buf, Rect::new(0, 0, 130, 33));
            let screen: String = buf.content().iter().map(|cell| cell.symbol()).collect();
            for shown in [
                "All projects",
                "1 running",
                "▾ zeta",
                "Title z",
                "zeta · Title z",
                "from zeta",
            ] {
                assert!(screen.contains(shown), "{shown} in {screen}");
            }

            handle_projects(
                &mut app,
                &named(Key {
                    escape: true,
                    ..Key::NONE
                }),
            );
            run_effects(&mut app);
            assert_eq!(request(&mut daemon, "watch-projects").await["watch"], false);
        });
    }
}
