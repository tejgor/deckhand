//! Browse keys (`if (mode === 'browse')`): the session list and the tabbed right pane. Selecting, tabs, the lifecycle
//! keys (stop, resume, archive, done, merge), opening what a tab shows, and the doors to every other screen.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use deckhand_client::live::KillOptions;
use deckhand_core::display::display_session_title;
use deckhand_core::jsstr::{js_len, js_trim};
use deckhand_core::key::Input;
use deckhand_core::session_features::{
    filter_session_list, session_blocked, session_has_unread_reply, session_needs_attention,
};
use deckhand_core::session_order::{
    governing_collapse_level, parent_of, partly_collapsed_hidden, place_session, session_descendants,
    session_has_children, sort_sessions_for_sidebar, step_placement,
};
use deckhand_core::session_sections::{TimeOrder, session_section};
use deckhand_core::workspace::{no_workspace_reason, workspace_key};
use deckhand_protocol::data::JsNumber;
use deckhand_protocol::data::{
    AttachTarget, AttentionState, DevRecord, MoveDirection, ProjectInfo, RestartMode, RightPaneTab, SessionRecord,
    SessionStatus, SetupState, WorktreeMode,
};
use deckhand_protocol::records::{AppConfig, CollapseLevel, SessionFilter, SessionView};
use deckhand_sys::desktop::open_in_editor;
use deckhand_sys::storage::update_app_config;
use futures::FutureExt;
use indexmap::IndexMap;

use crate::app::layout::{SIDEBAR_PERCENT_STEP, measure_sidebar, normalize_sidebar_percent};
use crate::app::modes::{action_picker, confirm, create, filter, workspace_info};
use crate::app::state::{App, Mode, ReviewLabels};
use crate::app::{RIGHT_TABS, ReviewOptions, hint_short, truthy};
use crate::keymap::{Binding, HelpRef, KeySpec, Keymap, NamedKey};
use crate::panes::dev::dev_processes;
use crate::panes::terminal::{TerminalView, shells, shown_shell};

/// The browse view's keys (keysDocumented: every one in the ? guide).
pub static KEYMAP: Keymap = &[
    Binding {
        keys: &[
            KeySpec::Named(NamedKey::Tab),
            KeySpec::Named(NamedKey::ShiftTab),
            KeySpec::Char("["),
            KeySpec::Char("]"),
        ],
        action: "next / previous tab",
        help: HelpRef::Topic("Start here"),
    },
    Binding {
        // "1-9" stands for the digits as the guide writes them (TS tested them with /^\d$/, not `input === '1'`).
        keys: &[KeySpec::Char("1-9"), KeySpec::Char("0")],
        action: "select a session by its number",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[KeySpec::Char("q")],
        action: "quit",
        help: HelpRef::Topic("Start here"),
    },
    Binding {
        keys: &[KeySpec::Char("?")],
        action: "the guide",
        help: HelpRef::Topic("Start here"),
    },
    Binding {
        keys: &[KeySpec::Char("/")],
        action: "search",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[KeySpec::Char("f")],
        action: "filter menu",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[KeySpec::Char("A")],
        action: "archive / unarchive",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("!"), KeySpec::Char(";")],
        action: "next session needing attention",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[KeySpec::Char("i")],
        action: "workspace overview",
        help: HelpRef::Topic("Git & PRs"),
    },
    Binding {
        keys: &[KeySpec::Char("C"), KeySpec::Char("G")],
        action: "settings / agents",
        help: HelpRef::Topic("Start here"),
    },
    Binding {
        keys: &[KeySpec::Char("r")],
        action: "run an action",
        help: HelpRef::Topic("Dev & actions"),
    },
    Binding {
        keys: &[KeySpec::Char("T")],
        action: "the shells (on Dev: its processes): new, show, close, restart",
        help: HelpRef::Topic("Dev & actions"),
    },
    Binding {
        keys: &[KeySpec::Char("b"), KeySpec::Char("W")],
        action: "tasks board / worktrees",
        help: HelpRef::Topic("Start here"),
    },
    Binding {
        keys: &[KeySpec::Char("H")],
        action: "export a handoff",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("x"), KeySpec::Char("X")],
        action: "stop (asking first) / force-stop",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("n")],
        action: "new session",
        help: HelpRef::Topic("Start here"),
    },
    Binding {
        keys: &[KeySpec::Char("N")],
        action: "new sub-session",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("O")],
        action: "a new orchestrator for an idea: what do you want to do?",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("P")],
        action: "open the oldest plan waiting for your answer (one put aside too; another checkout's only when this one has none)",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("R")],
        action: "refresh the list",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[KeySpec::Char("L")],
        action: "every project's sessions",
        help: HelpRef::Topic("All projects"),
    },
    Binding {
        keys: &[KeySpec::Char("e")],
        action: "the selected session's messages",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Named(NamedKey::Right), KeySpec::Char("l")],
        action: "step into the pane",
        help: HelpRef::Topic("Panes"),
    },
    Binding {
        keys: &[KeySpec::Named(NamedKey::Left), KeySpec::Char("h")],
        action: "already out of the pane",
        help: HelpRef::Topic("Panes"),
    },
    Binding {
        keys: &[
            KeySpec::Char("p"),
            KeySpec::Char("t"),
            KeySpec::Char("g"),
            KeySpec::Char("a"),
        ],
        action: "Preview, Terminal, Git, Notes tab",
        help: HelpRef::Topic("Panes"),
    },
    Binding {
        keys: &[KeySpec::Char("d")],
        action: "Dev tab",
        help: HelpRef::Topic("Dev & actions"),
    },
    Binding {
        keys: &[KeySpec::Char("D")],
        action: "start or stop Dev",
        help: HelpRef::Topic("Dev & actions"),
    },
    Binding {
        keys: &[KeySpec::Char("v")],
        action: "Terminal: the next shell; Dev: the next process",
        help: HelpRef::Topic("Panes"),
    },
    Binding {
        keys: &[KeySpec::Char("V")],
        action: "sections by state / your own order",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[KeySpec::Char("c")],
        action: "sub-sessions: hide exited, hide done, collapse, expand (sections by state: fold Exited)",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[KeySpec::Char("K"), KeySpec::Char("J")],
        action: "move among siblings",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[
            KeySpec::Char("k"),
            KeySpec::Named(NamedKey::Up),
            KeySpec::Char("j"),
            KeySpec::Named(NamedKey::Down),
        ],
        action: "move the selection",
        help: HelpRef::Topic("Start here"),
    },
    Binding {
        keys: &[
            KeySpec::Ctrl("d"),
            KeySpec::Ctrl("u"),
            KeySpec::Named(NamedKey::PageDown),
            KeySpec::Named(NamedKey::PageUp),
        ],
        action: "half a list down / up (every list and scroll area)",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[KeySpec::Char("<"), KeySpec::Char(">"), KeySpec::Char("=")],
        action: "resize the sidebar (saved); = fits it to the sessions again",
        help: HelpRef::Topic("Find & organize"),
    },
    Binding {
        keys: &[KeySpec::Char("m"), KeySpec::Char("M")],
        action: "merge / mark merged",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char(" ")],
        action: "mark done",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("y")],
        action: "do the same to its sub-sessions (when offered)",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("u")],
        action: "mark the reply unread / read",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Named(NamedKey::Backspace), KeySpec::Named(NamedKey::Delete)],
        action: "archive, or remove an archived session",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("s"), KeySpec::Char("S")],
        action: "resume / start fresh",
        help: HelpRef::Topic("Sessions"),
    },
    Binding {
        keys: &[KeySpec::Char("E")],
        action: "open in Cursor / VS Code",
        help: HelpRef::Topic("Panes"),
    },
    Binding {
        keys: &[KeySpec::Named(NamedKey::Return), KeySpec::Char("o")],
        action: "open the tab full screen",
        help: HelpRef::Topic("Start here"),
    },
];

/// TS `/^\d$/`: one ASCII digit.
fn is_digit(text: &str) -> bool {
    text.len() == 1 && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// TS `selectedWorkspace` of a session (a truthy workspace key).
pub(crate) fn workspace_of(session: &SessionRecord) -> Option<String> {
    workspace_key(session).filter(|key| !key.is_empty())
}

/// TS `selectedSession.devRunning || (dev.sessionId === selectedSession.id && dev.live)`.
fn dev_running(app: &App, session: &SessionRecord) -> bool {
    session.dev_running == Some(true)
        || (app.panes.dev.session_id.as_deref() == Some(session.id.as_str()) && app.panes.dev.live)
}

/// TS: setPreviewScrollOffset(0); setActiveTab(tab).
fn show_tab(app: &mut App, tab: RightPaneTab) {
    app.preview_focus.scroll_offset = 0;
    app.set_active_tab(tab);
}

/// TS: the browse branch of the useTerminalInput handler.
pub fn handle_browse(app: &mut App, input: &Input) {
    let key = &input.key;
    let text = input.input.as_str();
    let armed = app.browse.press_again.take();
    // Not in the TS: y does to the sub-sessions what was just done to their parent, while the status line offers it;
    // any other key lets the offer go and does what it does.
    let offer = app
        .browse
        .cascade
        .take()
        .filter(|offer| app.messages.status_message.as_deref() == Some(offer.status.as_str()));
    if let Some(offer) = offer {
        if text == "y" {
            apply_cascade(app, &offer);
            return;
        }
        // The offer's line stays until a key answers it.
        app.set_status(None);
    }
    // Tab / ] next tab, Shift+Tab / [ previous.
    if key.tab || text == "[" || text == "]" {
        let step = if (key.tab && key.shift) || text == "[" {
            RIGHT_TABS.len() - 1
        } else {
            1
        };
        cycle_tab(app, step);
        return;
    }
    // Not in the TS: digits typed fast can arrive as one chunk ("12"); each goes through as if typed alone (they were
    // ignored, and cleared a number being typed).
    if text.len() > 1 && text.bytes().all(|byte| byte.is_ascii_digit()) && !key.ctrl && !key.meta {
        for digit in text.chars() {
            handle_browse(app, &Input::text(digit.to_string()));
        }
        return;
    }
    if !app.browse.numeric_selection.is_empty() {
        if is_digit(text) {
            app.browse.numeric_selection.push_str(text);
            return;
        }
        if key.return_ {
            let value = app.browse.numeric_selection.clone();
            confirm_numeric_selection(app, &value);
            return;
        }
        if key.escape {
            app.browse.numeric_selection.clear();
            return;
        }
        if key.backspace || key.delete {
            app.browse.numeric_selection.pop();
            return;
        }
        app.browse.numeric_selection.clear();
    }
    if is_digit(text) {
        if app.visible_sessions().len() <= 10 {
            confirm_numeric_selection(app, if text == "0" { "10" } else { text });
        } else {
            app.browse.numeric_selection = text.to_owned();
        }
        return;
    }
    if text == "q" {
        app.quit();
        return;
    }
    if text == "?" {
        app.flows.help.open(None);
        app.set_mode(Mode::Help);
        return;
    }
    if text == "/" {
        app.set_mode(Mode::Search);
        return;
    }
    // `fr` (or `ff`) can arrive as one chunk when typed fast: the second key picks in the menu.
    if text == "f" || (js_len(text) == 2 && text.starts_with('f')) {
        filter::open_filter_menu(app, input);
        return;
    }
    let selected = app.selected_session();
    let connected = app.client().is_some();
    if text == "A" && connected && selected.is_some() {
        toggle_archive(app);
        return;
    }
    // Not in the TS: ; (home row, no Shift) does what ! does.
    if text == "!" || text == ";" {
        next_attention(app);
        return;
    }
    // Not in the TS: in a plain folder (no Git) the keys for Git, worktrees and orchestrators say why they do nothing.
    if app.props.plain_folder
        && let Some(what) = needs_git(text)
    {
        app.set_status(Some(format!("This folder is not a Git repository, so {what}")));
        return;
    }
    if text == "i" && connected && selected.is_some() {
        workspace_info::open_workspace_info(app);
        return;
    }
    if text == "C" && connected {
        let cwd = selected
            .as_ref()
            .map_or_else(|| app.props.cwd.clone(), |session| session.cwd.clone());
        app.settings_flow_call(|flow, props, cx| flow.open(&cwd, props, cx));
        return;
    }
    if text == "G" && connected {
        app.agents_flow_call(|flow, props, cx| flow.open(props, cx));
        return;
    }
    if text == "r" {
        // The run list: the actions of the session's repository (untrusted repository ones are reviewed when chosen).
        action_picker::open_run_list(app);
        return;
    }
    // Not in the TS: T lists what the tab runs: the worktree's shells, or on the Dev tab its Dev processes.
    if text == "T" {
        action_picker::open_tab_list(app);
        return;
    }
    if text == "b" {
        let scope = selected.as_ref().map(|session| session.id.clone());
        app.tasks_flow_call(|flow, props, _cx| flow.open(scope.as_deref(), props));
        app.set_mode(Mode::Tasks);
        return;
    }
    // W: every worktree of the repository, what is merged, and deleting them (stopping their sessions first).
    if text == "W" {
        if !connected {
            app.set_error(Some("still connecting to daemon".to_owned()));
            return;
        }
        let select = selected.as_ref().and_then(workspace_key);
        app.worktrees_flow_call(|flow, props, cx| flow.open(select.as_deref(), props, cx));
        app.set_mode(Mode::Worktrees);
        return;
    }
    if text == "H"
        && let (Some(client), Some(session)) = (app.client(), selected.as_ref())
    {
        let reply = client.export_handoff(&session.id, None);
        drop(app.dispatch().spawn(reply, |app: &mut App, result| match result {
            Ok(file) => {
                app.set_status(Some(format!("Handoff: {file}")));
                open_editor(app, &file);
            }
            Err(error) => app.set_error(Some(error.to_string())),
        }));
        return;
    }
    if (text == "x" || text == "X")
        && let Some(session) = selected
            .as_ref()
            .filter(|session| session.status == SessionStatus::Starting)
        && let Some(client) = app.client()
    {
        let reply = client.cancel_start(&session.id);
        drop(app.dispatch().spawn(reply, |app: &mut App, result| {
            if let Err(error) = result {
                app.set_error(Some(error.to_string()));
            }
        }));
        return;
    }
    if text == "n" || text == "N" {
        // No review here: the repository's defaults only preselect the picker (trusted or not). Creating a new
        // worktree reviews whatever it would run (see confirmCreate). Children keep their parent's agent and directory.
        create::open_new_session(app, text == "N");
        return;
    }
    if text == "O" {
        crate::app::modes::idea::open_prompt(app);
        return;
    }
    if text == "P" {
        crate::app::modes::plan::reopen(app);
        return;
    }
    if text == "R" {
        refresh_sessions(app);
        return;
    }
    if text == "L" {
        crate::app::modes::projects::open(app);
        return;
    }
    if text == "e" && selected.is_some() {
        crate::app::modes::messages::open(app);
        return;
    }
    // → / l steps into the pane (scroll the preview, browse the changes, edit the notes); ← / h is back out (Esc too).
    if key.right_arrow || text == "l" {
        step_into_pane(app);
        return;
    }
    if key.left_arrow || text == "h" {
        return;
    }
    let tab = match text {
        "p" => Some(RightPaneTab::Preview),
        "t" => Some(RightPaneTab::Terminal),
        "g" => Some(RightPaneTab::Git),
        "a" => Some(RightPaneTab::Notes),
        _ => None,
    };
    if let Some(tab) = tab {
        show_tab(app, tab);
        return;
    }
    // Tab letters only switch tabs. Not in the TS: D starts or stops Dev and stays on the current tab (d shows Dev); it
    // was a double d, which key repeat or a second look at the tab could fire by accident.
    if text == "d" || text == "dd" {
        show_tab(app, RightPaneTab::Dev);
        return;
    }
    if text == "D" {
        run_dev(app);
        return;
    }
    // The Dev tab selects the next of its named processes (enter attaches the selected one).
    if text == "v" && app.browse.active_tab == RightPaneTab::Dev {
        if let Some(next) = app.next_dev_process() {
            app.panes.dev_process = Some(next);
        }
        return;
    }
    // The Terminal tab cycles through the worktree's shells (actions show in the run list, r).
    if text == "v"
        && app.browse.active_tab == RightPaneTab::Terminal
        && let Some(session) = selected.as_ref()
    {
        let mine = app.panes.terminal.session_id.as_deref() == Some(session.id.as_str());
        let ids: Vec<i64> = if mine {
            shells(&app.panes.terminal).iter().map(|shell| shell.id).collect()
        } else {
            vec![0]
        };
        if ids.len() < 2 {
            app.set_status(Some("This worktree has one shell: T opens another".to_owned()));
            return;
        }
        let views: Vec<TerminalView> = ids.into_iter().map(TerminalView::Shell).collect();
        let current = TerminalView::Shell(shown_shell(&app.panes.terminal, app.panes.terminal_view));
        let at = views.iter().position(|view| *view == current).unwrap_or(0);
        app.panes.terminal_view = views[(at + 1) % views.len()];
        return;
    }
    if text == "V" {
        toggle_session_view(app);
        return;
    }
    if text == "c" {
        if app.sectioned() {
            toggle_exited_section(app);
            return;
        }
        toggle_selected_collapse(app);
        return;
    }
    if text == "K" {
        reorder_selected(app, MoveDirection::Up);
        return;
    }
    if text == "J" {
        reorder_selected(app, MoveDirection::Down);
        return;
    }
    if text == "k" || key.up_arrow {
        move_selection(app, -1);
        return;
    }
    // Not in the TS: PgDn / PgUp (and Ctrl+D / Ctrl+U) move half a list, stopping at the ends.
    if key.page_down || key.page_up {
        let half = usize::from(app.layout().pane_inner_height / 2).max(1);
        let visible = app.visible_sessions();
        let at = app.selected_index();
        let next = if key.page_down {
            (at + half).min(visible.len().saturating_sub(1))
        } else {
            at.saturating_sub(half)
        };
        if let Some(session) = visible.get(next) {
            let id = session.id.clone();
            app.set_selected_id(Some(id));
        }
        return;
    }
    if text == "j" || key.down_arrow {
        move_selection(app, 1);
        return;
    }
    if text == "<" || text == ">" {
        resize_sidebar(app, if text == "<" { -1 } else { 1 });
        return;
    }
    if text == "=" {
        fit_sidebar(app);
        return;
    }
    let Some(session) = selected else {
        // Every key below acts on the selected session; E says there is none.
        if text == "E" {
            open_selected_in_editor(app);
        }
        return;
    };
    let worktree = session.worktree.as_ref();
    let deleted = worktree.is_some_and(|worktree| truthy(worktree.deleted_at.as_ref()));
    let not_ready = session
        .requested_worktree_mode
        .is_some_and(|mode| mode != WorktreeMode::None)
        && workspace_key(&session).is_none_or(|key| key.is_empty());
    // m merges the worktree the session works in (its own, or the one it shares); without one it says why, as M does.
    if text == "m" && (!confirm::has_worktree_to_merge(&session) || deleted) {
        app.set_status(Some(
            if deleted {
                "Its worktree was deleted: nothing to merge"
            } else if not_ready {
                "Its worktree is not ready yet"
            } else {
                "Not in a worktree, so there is nothing to merge. Use Space to mark it done"
            }
            .to_owned(),
        ));
        return;
    }
    if text == "m" {
        confirm::open_merge_confirm(app);
        return;
    }
    if text == "M" {
        // Merged belongs to worktrees; a main-checkout session can still be marked done.
        if worktree.is_none_or(|worktree| !truthy(worktree.id.as_ref())) && !confirm::has_merged_marker(Some(&session))
        {
            app.set_status(Some(
                if not_ready {
                    "Its worktree is not ready yet"
                } else {
                    "Not in a worktree, so there is nothing to mark merged. Use Space to mark it done"
                }
                .to_owned(),
            ));
        } else {
            mark_selected_merged(app);
        }
        return;
    }
    // Space marks the session done (or not), as it ticks a task.
    if text == " " {
        toggle_selected_done(app);
        return;
    }
    if text == "u" {
        toggle_selected_reply_read(app);
        return;
    }
    // x asks first (with the worktree's deletion choices); X asks too, with the force kill chosen, and keeps any
    // worktree.
    if text == "X" && session.status == SessionStatus::Running {
        confirm::open_force_kill_confirm(app);
        return;
    }
    if (text == "x" || text == "X") && session.status == SessionStatus::Exited {
        app.set_status(Some(format!(
            "Already stopped: Backspace {}{}",
            if truthy(session.archived_at.as_ref()) {
                "removes it for good (asking first)"
            } else {
                "archives it"
            },
            if deleted { "" } else { ", s resumes it" }
        )));
        return;
    }
    if text == "x" && session.status == SessionStatus::Running {
        confirm::open_kill_confirm(app);
        return;
    }
    // Backspace archives a finished session (hidden, nothing lost); on one already archived (f → archived) it removes
    // it for good, which deletes its notes (open items ask first).
    if (key.backspace || key.delete) && session.status == SessionStatus::Exited {
        archive_or_remove(app);
        return;
    }
    // Not in the TS: S drops the conversation, which can't be resumed from Deckhand afterwards, so it asks for a second
    // S (it is the Shift twin of s, which resumes).
    if text == "S" && session.status == SessionStatus::Exited && armed.as_deref() != Some(session.id.as_str()) {
        app.browse.press_again.arm(session.id.clone());
        app.set_status(Some(
            "S again starts a fresh conversation; this one can't be resumed from Deckhand afterwards".to_owned(),
        ));
        return;
    }
    if (text == "s" || text == "S") && session.status == SessionStatus::Exited {
        let restart_mode = if text == "S" {
            RestartMode::Fresh
        } else {
            RestartMode::Resume
        };
        // Setup still owed (failed, cancelled or refused as untrusted) depends on the repository config.
        if session
            .setup
            .as_ref()
            .is_some_and(|setup| setup.state != SetupState::Complete)
        {
            review_setup_then_restart(app, &session.cwd, restart_mode);
        } else {
            restart_selected(app, restart_mode, None);
        }
        return;
    }
    // E: your editor. On Notes the active note (the session's, or the worktree's after editing that), else the
    // workspace.
    if text == "E" {
        if app.browse.active_tab == RightPaneTab::Notes {
            app.notes_flow_call(|flow, props, cx| flow.open_active_in_editor(props, cx));
        } else {
            open_selected_in_editor(app);
        }
        return;
    }
    // o on Notes: the note in your terminal editor (nvim/vim), back here when it quits.
    if text == "o" && app.browse.active_tab == RightPaneTab::Notes {
        app.edit_note_in_terminal(&session);
        return;
    }
    open_selected(app, input);
}

/// s / S on an exited session whose setup is still owed: the repository's setupCommand is reviewed first when it is
/// untrusted.
fn review_setup_then_restart(app: &mut App, cwd: &str, restart_mode: RestartMode) {
    let resume = Rc::new(move |app: &mut App, project: Option<ProjectInfo>| {
        restart_selected(app, restart_mode, project.map(|project| project.project.fingerprint));
    });
    let options = ReviewOptions {
        gate: Some(Rc::new(|project: &ProjectInfo| {
            project.needs_review && truthy(project.project.config.setup_command.as_ref())
        })),
        labels: Some(Rc::new(|_: &ProjectInfo| ReviewLabels {
            enter: Some(hint_short("enter trust & retry setup", "enter trust")),
            skip: Some(hint_short("s retry without the repo's setup", "s without it")),
        })),
        purpose: Some(Rc::new(|project: &ProjectInfo| {
            format!(
                "About to run the repository setupCommand: {}",
                project.project.config.setup_command.as_deref().unwrap_or("undefined")
            )
        })),
        ..ReviewOptions::default()
    };
    app.review_then(cwd, Some(resume), options);
}

/// TS: Tab / ] next tab, Shift+Tab / [ previous (`step` 1 or RIGHT_TABS.length - 1). Not in the TS: a plain folder
/// steps over the Git tab.
pub fn cycle_tab(app: &mut App, step: usize) {
    let current = RIGHT_TABS
        .iter()
        .position(|tab| *tab == app.browse.active_tab)
        .map_or(-1, |index| index as i64);
    // TS: indexOf is -1 for an unknown tab, so the step lands one short (never the case for a known tab).
    let len = RIGHT_TABS.len() as i64;
    let mut next = (current + step as i64).rem_euclid(len) as usize;
    if app.props.plain_folder && RIGHT_TABS.get(next) == Some(&RightPaneTab::Git) {
        next = (next as i64 + step as i64).rem_euclid(len) as usize;
    }
    let tab = RIGHT_TABS.get(next).copied().unwrap_or(RightPaneTab::Preview);
    show_tab(app, tab);
}

/// Not in the TS: what a browse key that needs Git would have done, for the status line in a plain folder.
fn needs_git(text: &str) -> Option<&'static str> {
    match text {
        "g" => Some("there is no Git tab"),
        "i" => Some("there is no Git or pull request overview"),
        "W" => Some("there are no worktrees"),
        "O" => Some("orchestrators and plans are not available"),
        _ => None,
    }
}

/// JS `Number.parseInt(value, 10)` of a typed number (leading digits; `None` for NaN, an infinite or unsafe result).
fn parse_int(value: &str) -> Option<u128> {
    let trimmed = js_trim(value);
    let digits: String = trimmed
        .strip_prefix('+')
        .unwrap_or(trimmed)
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    if digits.is_empty() || trimmed.starts_with('-') {
        // A negative number is never a visible session's (and parseInt('-') is NaN).
        return None;
    }
    digits.parse::<u128>().ok()
}

/// TS `confirmNumericSelection`: select visible session number `value`, or say there is none.
pub fn confirm_numeric_selection(app: &mut App, value: &str) {
    if value.is_empty() {
        return;
    }
    app.browse.numeric_selection.clear();
    let visible = app.visible_sessions();
    let target = parse_int(value)
        .and_then(|number| number.checked_sub(1))
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| visible.get(index));
    let Some(target) = target else {
        app.set_error(Some(format!("no visible session {value}")));
        return;
    };
    let id = target.id.clone();
    app.set_error(None);
    app.set_selected_id(Some(id));
}

/// TS `moveSelection` (j/k, wrapping).
pub fn move_selection(app: &mut App, delta: isize) {
    let visible = app.visible_sessions();
    if visible.is_empty() {
        return;
    }
    let len = visible.len() as isize;
    let index = app.selected_index() as isize;
    let next = (index + delta + len).rem_euclid(len) as usize;
    if let Some(session) = visible.get(next) {
        let id = session.id.clone();
        app.set_selected_id(Some(id));
    }
}

/// Not in the TS: `V` switches the sidebar between sections by state and your own order. The selection stays.
pub fn toggle_session_view(app: &mut App) {
    let (view, status) = if app.sectioned() {
        (
            SessionView::Order,
            "Sessions in your own order; V for sections by state",
        )
    } else {
        (
            SessionView::State,
            "Sessions in sections by state; V for your own order",
        )
    };
    app.browse.session_view = view;
    // Rows indent differently in each view.
    app.browse.sidebar_fit_pending = true;
    app.set_error(None);
    app.set_status(Some(status.to_owned()));
}

/// Not in the TS: c in the state view folds or unfolds the Exited section (sub-sessions collapse in your own order).
pub fn toggle_exited_section(app: &mut App) {
    if !app.browse.session_query.is_empty() || !app.collapses_in_filter() {
        app.set_status(Some(
            "Searches and filters show every exited session; c folds them in the active and all views".to_owned(),
        ));
        return;
    }
    app.browse.exited_collapsed = !app.browse.exited_collapsed;
    app.set_error(None);
    app.set_status(Some(
        if app.browse.exited_collapsed {
            "Exited sessions folded; c shows them"
        } else {
            "Exited sessions shown; c folds them"
        }
        .to_owned(),
    ));
}

/// Not in the TS: how a parent lists its sub-sessions (`c` steps through them in this order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fold {
    /// Every sub-session listed (`▾`).
    Open,
    /// The exited ones hidden, or the exited and done ones (`▾ … +N`).
    Partly(CollapseLevel),
    /// Collapsed whole (`▸ … +N`).
    Whole,
}

const FOLDS: [Fold; 4] = [
    Fold::Open,
    Fold::Partly(CollapseLevel::Exited),
    Fold::Partly(CollapseLevel::Done),
    Fold::Whole,
];

/// How `id` lists its sub-sessions now: its own fold, else that of its nearest ancestor hiding some (a partial fold
/// reaches every depth until a sub-session has its own).
fn fold_of(app: &App, id: &str, listed: &[&SessionRecord]) -> Fold {
    if app.browse.collapsed_session_ids.contains(id) {
        return Fold::Whole;
    }
    let level = app
        .browse
        .collapse_levels
        .get(id)
        .copied()
        .or_else(|| inherited_level(app, id, listed));
    match level {
        None | Some(CollapseLevel::Open) => Fold::Open,
        Some(level) => Fold::Partly(level),
    }
}

/// The level `id`'s nearest ancestor with one gives it (none, or `Open`, when nothing above hides any).
fn inherited_level(app: &App, id: &str, listed: &[&SessionRecord]) -> Option<CollapseLevel> {
    let session = listed.iter().find(|session| session.id == id)?;
    governing_collapse_level(session, listed, &app.browse.collapse_levels)
}

/// The levels with `parent` set to `fold` (partial or open): `Open` is kept only where an ancestor hides some, and a
/// level equal to the inherited one is left to follow it.
fn levels_with(app: &App, parent: &str, listed: &[&SessionRecord], fold: Fold) -> IndexMap<String, CollapseLevel> {
    let mut levels = app.browse.collapse_levels.clone();
    let inherited = inherited_level(app, parent, listed).filter(|level| *level != CollapseLevel::Open);
    let own = match fold {
        Fold::Open => inherited.map(|_| CollapseLevel::Open),
        Fold::Partly(level) => (inherited != Some(level)).then_some(level),
        Fold::Whole => None,
    };
    match own {
        Some(level) => levels.insert(parent.to_owned(), level),
        None => levels.shift_remove(parent),
    };
    levels
}

/// How many of `parent`'s sub-sessions (in `listed`) `fold` hides, as they are now.
fn fold_hides(app: &App, parent: &str, listed: &[&SessionRecord], fold: Fold) -> usize {
    match fold {
        Fold::Open => 0,
        Fold::Whole => session_descendants(parent, listed).len(),
        Fold::Partly(_) => {
            let hidden = partly_collapsed_hidden(listed, &levels_with(app, parent, listed, fold), None);
            session_descendants(parent, listed)
                .into_iter()
                .filter(|session| hidden.contains(&session.id))
                .count()
        }
    }
}

/// The fold after `from` that changes what is listed: a partial one that hides nothing more, or every sub-session (the
/// whole collapse says that more plainly), is skipped.
fn next_fold(app: &App, parent: &str, listed: &[&SessionRecord], from: Fold) -> Fold {
    let total = session_descendants(parent, listed).len();
    let hidden_now = fold_hides(app, parent, listed, from);
    let at = FOLDS.iter().position(|fold| *fold == from).unwrap_or(0);
    (1..FOLDS.len())
        .map(|step| FOLDS[(at + step) % FOLDS.len()])
        .find(|fold| match fold {
            Fold::Open => true,
            Fold::Partly(_) => {
                let hides = fold_hides(app, parent, listed, *fold);
                hides > 0 && hides < total && hides != hidden_now
            }
            // Already hiding them all (their parent shows ▸): the next c shows them.
            Fold::Whole => total != hidden_now,
        })
        .unwrap_or(Fold::Open)
}

/// The sub-sessions under `parent` that its fold would hide but that are still listed, having gone done or exited
/// since the last `c`: those `parent`'s fold decides (not a sub-session's own below it), in sight.
fn waiting_to_hide(app: &App, sessions: &[SessionRecord], parent: &str, listed: &[&SessionRecord]) -> Vec<String> {
    let Some(applied) = &app.browse.fold_hidden else {
        return Vec::new();
    };
    let hideable = app.partly_hideable_ids(sessions, None);
    let visible: HashSet<String> = app.visible_of(sessions).into_iter().map(|session| session.id).collect();
    let decided_by_parent = |session: &SessionRecord| {
        let mut current = parent_of(session);
        while let Some(id) = current.filter(|id| *id != parent) {
            if app.browse.collapse_levels.contains_key(id) {
                return false;
            }
            current = listed
                .iter()
                .find(|session| session.id == id)
                .and_then(|session| parent_of(session));
        }
        current.is_some()
    };
    session_descendants(parent, listed)
        .into_iter()
        .filter(|session| {
            hideable.contains(&session.id)
                && !applied.contains(&session.id)
                && visible.contains(&session.id)
                && decided_by_parent(session)
        })
        .map(|session| session.id.clone())
        .collect()
}

/// What the next `c` does, for the status line.
fn next_fold_hint(from: Fold, next: Fold) -> &'static str {
    match (from, next) {
        (_, Fold::Open | Fold::Partly(CollapseLevel::Open)) => "c shows them all",
        (_, Fold::Partly(CollapseLevel::Exited)) => "c hides the exited ones",
        (Fold::Partly(CollapseLevel::Exited), Fold::Partly(CollapseLevel::Done)) => "c hides the done ones too",
        (_, Fold::Partly(CollapseLevel::Done)) => "c hides the exited and done ones",
        (_, Fold::Whole) => "c collapses them all",
    }
}

fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// TS `toggleSelectedCollapse` (c). Not in the TS: steps the selected parent through showing every sub-session,
/// hiding the exited ones, hiding the exited and done ones, and collapsing them all, skipping a step that would change
/// nothing (or hide them all: collapsing says that). Only `c` hides: one that goes done or exits later stays listed
/// until the next `c`, which hides those first and keeps the step; one resumed comes back at once. The selected row
/// stays until you move off it. On a sub-session with its own, `c` steps from what it inherits; on one without, it
/// acts on its parent. A search or a filter that lists only matches shows every
/// one, and says so.
pub fn toggle_selected_collapse(app: &mut App) {
    if !app.collapse_applied() {
        app.set_status(Some(
            "Searches and filters show every sub-session; c collapses them in the active and all views".to_owned(),
        ));
        return;
    }
    let sessions = app.sessions();
    // The sub-sessions this view lists (as the sidebar's ▾ ▸): archived ones are not there.
    let listed = filter_session_list(&sessions, app.browse.session_filter, "", None);
    let Some(selected) = app.selected_session() else {
        return;
    };
    // A sub-session without its own acts on its parent.
    let parent = if session_has_children(&selected.id, &listed) {
        Some(selected.id.clone())
    } else {
        parent_of(&selected)
            .filter(|parent| listed.iter().any(|session| session.id == *parent))
            .map(str::to_owned)
    };
    let Some(parent) = parent else {
        app.set_error(Some("selected session has no sub-sessions".to_owned()));
        return;
    };
    let from = fold_of(app, &parent, &listed);
    app.set_error(None);
    // Sub-sessions that went done or exited since the last c wait for this one: it hides them and keeps the step.
    if let Fold::Partly(level) = from {
        let waiting = waiting_to_hide(app, &sessions, &parent, &listed);
        if !waiting.is_empty() {
            let count = waiting.len();
            app.browse.fold_hidden.get_or_insert_default().extend(waiting);
            let noun = if level == CollapseLevel::Exited {
                "more exited sub-session"
            } else {
                "more exited or done sub-session"
            };
            let next = next_fold_hint(from, next_fold(app, &parent, &listed, from));
            app.set_status(Some(format!("Hiding {} · {next}", plural(count, noun))));
            return;
        }
    }
    let fold = next_fold(app, &parent, &listed, from);
    match fold {
        Fold::Open => {
            // Expanding shows the whole tree again, sub-sessions' own collapses too; under an ancestor that hides some,
            // the parent keeps an `Open` of its own that overrides it.
            let levels = levels_with(app, &parent, &listed, fold);
            let descendants: Vec<String> = session_descendants(&parent, &listed)
                .into_iter()
                .map(|session| session.id.clone())
                .collect();
            app.browse.collapse_levels = levels;
            for id in &descendants {
                app.browse.collapsed_session_ids.shift_remove(id);
                app.browse.collapse_levels.shift_remove(id);
            }
            app.browse.collapsed_session_ids.shift_remove(&parent);
        }
        Fold::Partly(_) => {
            app.browse.collapsed_session_ids.shift_remove(&parent);
            app.browse.collapse_levels = levels_with(app, &parent, &listed, fold);
        }
        Fold::Whole => {
            app.browse.collapse_levels.shift_remove(&parent);
            app.browse.collapsed_session_ids.insert(parent.clone());
            // The sub-session you were on folds into its parent's row.
            if selected.id != parent {
                app.set_selected_id(Some(parent.clone()));
            }
        }
    }
    // What this step hides under the parent is what c has hidden there now.
    if app.browse.fold_hidden.is_some() {
        let below: HashSet<&str> = session_descendants(&parent, &listed)
            .into_iter()
            .map(|session| session.id.as_str())
            .collect();
        let hideable = app.partly_hideable_ids(&sessions, None);
        let applied = app.browse.fold_hidden.get_or_insert_default();
        applied.retain(|id| !below.contains(id.as_str()));
        applied.extend(hideable.into_iter().filter(|id| below.contains(id.as_str())));
    }
    let hides = fold_hides(app, &parent, &listed, fold);
    let done = match fold {
        // `Open` is never a partial fold ([`fold_of`]).
        Fold::Open | Fold::Partly(CollapseLevel::Open) => format!(
            "Showing all {}",
            plural(session_descendants(&parent, &listed).len(), "sub-session")
        ),
        Fold::Partly(CollapseLevel::Exited) => format!("Hiding {}", plural(hides, "exited sub-session")),
        Fold::Partly(CollapseLevel::Done) => format!("Hiding {}", plural(hides, "exited or done sub-session")),
        Fold::Whole => format!("Collapsed {}", plural(hides, "sub-session")),
    };
    let next = next_fold_hint(fold, next_fold(app, &parent, &listed, fold));
    app.set_status(Some(format!("{done} · {next}")));
}

/// Not in the TS: a J/K move is written this long after the last one, so a run of moves is one write.
pub const REORDER_DEBOUNCE: Duration = Duration::from_millis(600);
/// Not in the TS: how long an exit waits for a move being written.
pub const REORDER_EXIT_WAIT: Duration = Duration::from_secs(1);

/// TS `reorderSelected` (J / K): move the session among its siblings. Not in the TS: past the sibling shown next
/// to it (in the state view, in its section), on screen at once; the daemon gets its new place
/// [`REORDER_DEBOUNCE`] after the last move ([`write_reorder`]). Moving another session writes the last one first.
/// In a section listed by time it only says so.
pub fn reorder_selected(app: &mut App, direction: MoveDirection) {
    if app.client().is_none() {
        return;
    }
    let derived = app.derived();
    let Some(session) = derived.selected else {
        return;
    };
    let section = app.sectioned().then(|| session_section(&session));
    // A section listed by time has no order of yours to change (and its neighbours say nothing about your order).
    if let Some((section, order)) = section.and_then(|section| section.time_order().map(|order| (section, order))) {
        let first = match order {
            TimeOrder::OldestFirst => "the longest waiting first",
            TimeOrder::NewestFirst => "the latest first",
        };
        app.set_status(Some(format!("{} is ordered by time, {first}", section.label())));
        return;
    }
    let peers: Vec<&SessionRecord> = derived
        .visible
        .iter()
        .filter(|peer| {
            parent_of(peer) == parent_of(&session) && section.is_none_or(|section| session_section(peer) == section)
        })
        .collect();
    let Some(placement) = step_placement(&peers, &session.id, direction) else {
        return;
    };
    if app.reorder.moving.as_ref().is_some_and(|moving| *moving != session.id) {
        write_reorder(app);
    }
    let siblings: Vec<&SessionRecord> = app
        .data
        .repo_sessions
        .iter()
        .filter(|sibling| parent_of(sibling) == parent_of(&session))
        .collect();
    let orders = place_session(&siblings, &session.id, placement);
    app.show_pending_orders(orders);
    app.reorder.moving = Some(session.id);
    app.reorder.timer = Some(app.dispatch().after(REORDER_DEBOUNCE, write_reorder));
}

/// Not in the TS: writes the move J/K made, as the place after the sibling now above it (or before the one now
/// below it); when every write is answered the daemon's orders show again. A failed write puts the daemon's back.
pub fn write_reorder(app: &mut App) {
    app.reorder.timer = None;
    let Some(session_id) = app.reorder.moving.take() else {
        return;
    };
    let siblings: Vec<&SessionRecord> = match app.data.repo_sessions.iter().find(|session| session.id == session_id) {
        Some(session) => app
            .data
            .repo_sessions
            .iter()
            .filter(|sibling| parent_of(sibling) == parent_of(session))
            .collect(),
        None => Vec::new(),
    };
    let ordered = sort_sessions_for_sidebar(&siblings);
    let index = ordered.iter().position(|sibling| sibling.id == session_id);
    let after = index
        .and_then(|index| index.checked_sub(1))
        .and_then(|before| ordered.get(before))
        .map(|sibling| sibling.id.clone());
    let before = index
        .filter(|_| after.is_none())
        .and_then(|index| ordered.get(index + 1))
        .map(|sibling| sibling.id.clone());
    let client = app.client();
    let (Some(client), true) = (client, after.is_some() || before.is_some()) else {
        app.settle_pending_orders();
        return;
    };
    let reply = client.reorder_session(&session_id, after.as_deref(), before.as_deref());
    app.reorder.writing += 1;
    drop(app.dispatch().spawn(reply, |app: &mut App, result| {
        app.reorder.writing = app.reorder.writing.saturating_sub(1);
        match result {
            Ok(changed) => {
                for session in changed {
                    app.upsert(session);
                }
            }
            Err(error) => app.set_error(Some(format!("Could not save the new order: {error}"))),
        }
        app.settle_pending_orders();
    }));
}

/// TS `resizeSidebar` (< / >). Not in the TS: it moves the sidebar 2% of the terminal from its width on screen (a
/// fitted one included) and saves that share as yours (`sidebar_width_percent`, for every repository), used exactly
/// from then on; the TS saved a width per repository.
pub fn resize_sidebar(app: &mut App, steps: i64) {
    let cols = i64::from(app.browse.terminal_size.cols).max(1);
    let shown = (f64::from(app.layout().sidebar_width) * 100.0 / (cols as f64)).round();
    let next = normalize_sidebar_percent(Some(shown + (steps as f64) * SIDEBAR_PERCENT_STEP));
    app.browse.sidebar_percent = Some(next);
    app.set_status(Some(format!(
        "Sidebar {next}% (saved) · = fits it to the sessions again"
    )));
    save_sidebar_percent(app, Some(next));
}

/// Not in the TS: `=` forgets your sidebar share: it is fitted to the sessions again.
pub fn fit_sidebar(app: &mut App) {
    app.browse.sidebar_percent = None;
    let derived = app.derived();
    measure_sidebar(app, &derived);
    app.set_status(Some("Sidebar fitted to the sessions".to_owned()));
    save_sidebar_percent(app, None);
}

/// `sidebar_width_percent` saved (`None`: removed).
fn save_sidebar_percent(app: &mut App, percent: Option<f64>) {
    let saved = update_app_config(move |config| {
        Ok(AppConfig {
            sidebar_width_percent: percent.map(JsNumber),
            ..config
        })
    });
    drop(app.dispatch().spawn(saved, |app: &mut App, result| {
        if let Err(error) = result {
            app.set_error(Some(error.to_string()));
        }
    }));
}

/// TS `stepIntoPane` (→ / l): type to the agent in its Preview, browse the changes, edit the notes.
pub fn step_into_pane(app: &mut App) {
    let Some(session) = app.selected_session() else {
        return;
    };
    match app.browse.active_tab {
        RightPaneTab::Preview => {
            if session.status == SessionStatus::Running {
                app.preview_focus.session_id = Some(session.id.clone());
                app.preview_focus.shell = None;
                app.preview_focus.in_paste = false;
                // The plain text shows until the watch brings this focus's first styled screen.
                app.panes.preview.screen = None;
                app.set_mode(Mode::PreviewFocus);
            } else {
                app.set_status(Some(
                    "The agent is not running, so there is nothing to type to: s resumes it".to_owned(),
                ));
            }
        }
        RightPaneTab::Git => {
            if workspace_of(&session).is_none() {
                app.set_error(Some(format!("Git is unavailable: {}", no_workspace_reason(&session))));
            } else if app.panes.changes.session_id.as_deref() == Some(session.id.as_str())
                && truthy(app.panes.changes.workspace.as_ref())
            {
                app.set_mode(Mode::ChangesFocus);
            } else {
                app.set_error(Some("Changes are still loading; try again in a moment".to_owned()));
            }
        }
        RightPaneTab::Notes => {
            app.notes_flow_call(|flow, props, _cx| flow.focus(props));
            app.set_mode(Mode::NotesFocus);
        }
        RightPaneTab::Terminal => step_into_shell(app, &session),
        RightPaneTab::Dev => app.set_status(Some(
            "Nothing to scroll here: Enter opens the Dev command full screen".to_owned(),
        )),
    }
}

/// Not in the TS: → on the Terminal tab types into the shell shown (terminal focus).
fn step_into_shell(app: &mut App, session: &SessionRecord) {
    if workspace_of(session).is_none() {
        app.set_error(Some(format!(
            "Terminal is unavailable: {}",
            no_workspace_reason(session)
        )));
        return;
    }
    let terminal = &app.panes.terminal;
    let shell = shown_shell(terminal, app.panes.terminal_view);
    let running = shells(terminal).iter().any(|view| view.id == shell && view.live);
    if terminal.session_id.as_deref() != Some(session.id.as_str()) || !running {
        app.set_error(Some("The shell is still starting; try again in a moment".to_owned()));
        return;
    }
    app.preview_focus.session_id = Some(session.id.clone());
    app.preview_focus.shell = Some(shell);
    app.preview_focus.in_paste = false;
    app.set_mode(Mode::TerminalFocus);
}

/// TS `runDev` (D): start (after reviewing an untrusted repository devCommand) or stop the worktree's Dev, staying on
/// the tab you are on.
pub fn run_dev(app: &mut App) {
    let Some(session) = app.selected_session() else {
        return;
    };
    if workspace_of(&session).is_none() {
        app.set_error(Some(format!("Dev is unavailable: {}", no_workspace_reason(&session))));
        return;
    }
    if dev_running(app, &session) {
        app.set_mode(Mode::Browse);
        toggle_dev_selected(app);
        return;
    }
    let resume = Rc::new(|app: &mut App, _project: Option<ProjectInfo>| {
        app.set_mode(Mode::Browse);
        toggle_dev_selected(app);
    });
    // TS `project.effective.devCommand?.trim()`.
    fn fallback(project: &ProjectInfo) -> String {
        js_trim(project.effective.dev_command_text().unwrap_or("")).to_owned()
    }
    let options = ReviewOptions {
        gate: Some(Rc::new(|project: &ProjectInfo| {
            project.needs_review
                && project
                    .project
                    .config
                    .dev_command
                    .as_ref()
                    .is_some_and(|dev| dev.text() != Some(""))
        })),
        // Skipping starts what applies until trusted: the global (or legacy) Dev command, else the built-in `dev`.
        labels: Some(Rc::new(|project: &ProjectInfo| {
            let fallback = fallback(project);
            ReviewLabels {
                enter: Some(hint_short("enter trust & start", "enter trust")),
                skip: Some(hint_short(
                    &format!(
                        "s start {} instead",
                        if fallback.is_empty() { "dev" } else { &fallback }
                    ),
                    "s start fallback",
                )),
            }
        })),
        purpose: Some(Rc::new(|project: &ProjectInfo| {
            let fallback = fallback(project);
            let what = match project.project.config.dev_processes() {
                Some(processes) => format!(
                    "Dev processes: {}",
                    processes
                        .iter()
                        .map(|(name, command)| format!("{name} ({command})"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                None => format!(
                    "devCommand: {}",
                    project.project.config.dev_command_text().unwrap_or("undefined")
                ),
            };
            format!(
                "About to start Dev with the repository {what} (until trusted, Dev runs {})",
                if fallback.is_empty() {
                    "the built-in fallback dev".to_owned()
                } else {
                    format!("the global {fallback}")
                }
            )
        })),
        ..ReviewOptions::default()
    };
    let cwd = session.cwd.clone();
    app.review_then(&cwd, Some(resume), options);
}

/// TS `toggleDevSelected`: start or stop the selected workspace's Dev, staying on the tab you are on.
pub fn toggle_dev_selected(app: &mut App) {
    let (Some(client), Some(session)) = (app.client(), app.selected_session()) else {
        return;
    };
    if workspace_of(&session).is_none() {
        return;
    }
    app.set_busy(true);
    app.set_error(None);
    // Dev is shared by every session in the selected session's workspace; starting/stopping acts on that one process.
    if dev_running(app, &session) {
        let reply = client.stop_dev(&session.id);
        drop(app.dispatch().spawn(reply, move |app: &mut App, result| {
            match result {
                Ok(()) => {
                    app.panes.dev = crate::app::state::empty_pane();
                    app.panes.dev.session_id = Some(session.id.clone());
                    app.panes.dev.cwd = Some(session.cwd.clone());
                    upsert_dev_running(app, &session, false);
                    app.set_status(Some("Stopped Dev".to_owned()));
                }
                Err(error) => app.set_error(Some(error.to_string())),
            }
            app.set_busy(false);
        }));
        return;
    }
    let layout = app.layout();
    let elsewhere = dev_elsewhere(app, &session);
    let updates = app.panes.dev_updates;
    let reply = client.start_dev(
        &session.id,
        i64::from(layout.preview_cols),
        i64::from(layout.preview_rows),
    );
    drop(app.dispatch().spawn(reply, move |app: &mut App, result| {
        match result {
            Ok(next) => {
                let live = next.live;
                let command = match dev_processes(&next) {
                    Some(processes) => Some(
                        processes
                            .iter()
                            .map(|process| process.name.as_str())
                            .collect::<Vec<_>>()
                            .join(" + "),
                    ),
                    None => next.command.clone().filter(|command| !command.is_empty()),
                };
                let live = keep_newer_dev(app, next, updates).unwrap_or(live);
                upsert_dev_running(app, &session, live);
                // Says plainly what started, where its output is (unless it is on screen) and how to stop it.
                app.set_status(Some(format!(
                    "Started Dev{}{} · {}D stops it",
                    command.map(|command| format!(": {command}")).unwrap_or_default(),
                    stopped_elsewhere(&elsewhere),
                    if app.browse.active_tab == RightPaneTab::Dev {
                        ""
                    } else {
                        "d shows it · "
                    }
                )));
            }
            Err(error) => app.set_error(Some(error.to_string())),
        }
        app.set_busy(false);
    }));
}

/// Not in the TS: a Dev start reply's record, unless a `dev-updated` arrived after the request (`updates` was the count
/// then): the reply is the snapshot from when Dev started, the update is newer, and a quick command may already have
/// exited with its output. Returns the newer record's `live` when the reply is dropped.
pub(crate) fn keep_newer_dev(app: &mut App, reply: DevRecord, updates: u64) -> Option<bool> {
    if app.panes.dev_updates == updates {
        app.panes.dev = reply;
        return None;
    }
    Some(app.panes.dev.live)
}

/// Not in the TS: the sessions (one per worktree) whose Dev the daemon stops when Dev starts for `session`: Dev runs
/// in one worktree of a repository at a time.
pub(crate) fn dev_elsewhere(app: &App, session: &SessionRecord) -> Vec<String> {
    let here = workspace_of(session);
    let mut seen: Vec<String> = Vec::new();
    let mut titles = Vec::new();
    for other in &app.data.repo_sessions {
        let Some(key) = workspace_of(other).filter(|key| Some(key) != here.as_ref()) else {
            continue;
        };
        if other.dev_running == Some(true) && !seen.contains(&key) {
            seen.push(key);
            titles.push(display_session_title(other, &app.data.repo_sessions));
        }
    }
    titles
}

/// ` · stopped Dev in <titles>` (nothing when none was stopped).
pub(crate) fn stopped_elsewhere(titles: &[String]) -> String {
    if titles.is_empty() {
        String::new()
    } else {
        format!(" · stopped it in {}", titles.join(", "))
    }
}

/// TS: `setSessions(current => upsertSession(current, {...(current.find(...) ?? selectedSession), devRunning}))`.
pub(crate) fn upsert_dev_running(app: &mut App, selected: &SessionRecord, running: bool) {
    let mut record = app
        .data
        .repo_sessions
        .iter()
        .find(|session| session.id == selected.id)
        .cloned()
        .unwrap_or_else(|| selected.clone());
    record.dev_running = Some(running);
    app.upsert(record);
}

/// TS `openInEditor(target, setError)`: Cursor / VS Code; its errors go to the footer. The editor's label when
/// started.
fn open_editor(app: &mut App, target: &str) -> Option<String> {
    let failure: RefCell<Option<String>> = RefCell::new(None);
    let label = open_in_editor(
        target,
        &|message: String| {
            failure.replace(Some(message));
        },
        None,
    );
    if let Some(message) = failure.into_inner() {
        app.set_error(Some(message));
    }
    label
}

/// TS `openSelectedInEditor` (E off Notes): the session's folder in Cursor / VS Code.
pub fn open_selected_in_editor(app: &mut App) {
    let Some(session) = app.selected_session() else {
        app.set_error(Some("no session selected".to_owned()));
        return;
    };
    let target = session
        .worktree
        .as_ref()
        .and_then(|worktree| worktree.path.clone())
        .unwrap_or_else(|| session.cwd.clone());
    if let Some(label) = open_editor(app, &target) {
        app.set_status(Some(format!("Opened {target} in {label}")));
    }
}

/// TS `toggleSelectedDone` (Space).
pub fn toggle_selected_done(app: &mut App) {
    let (Some(client), Some(session)) = (app.client(), app.selected_session()) else {
        return;
    };
    let done = !truthy(session.done_at.as_ref());
    app.set_error(None);
    let reply = client.set_session_done(&session.id, done);
    drop(app.dispatch().spawn(reply, move |app: &mut App, result| match result {
        Ok(updated) => {
            // TS sessionsRef.current: the sessions of the last render, before this update.
            let title = display_session_title(&updated, &app.sessions());
            let id = updated.id.clone();
            app.upsert(updated);
            let said = if done {
                format!("Marked done: {title}")
            } else {
                format!("No longer done: {title}")
            };
            // Not in the TS: done work leaves the active view; say so while its row stays for you to move off.
            let sessions = app.sessions();
            let leaves = app.collapses_in_filter()
                && !filter_session_list(&sessions, app.browse.session_filter, "", None)
                    .iter()
                    .any(|session| session.id == id);
            let alone = if leaves {
                format!("{said} · it leaves this view when you move off it (f d lists it)")
            } else {
                said.clone()
            };
            offer_cascade(app, &id, CascadeAction::Done(done), said, Some(alone));
        }
        Err(error) => app.set_error(Some(error.to_string())),
    }));
}

/// Not in the TS: what was just done to a session that `y` can also do to its sub-sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CascadeAction {
    /// `space`: marked done (`true`) or not done.
    Done(bool),
    /// `A`: archived (`true`) or unarchived.
    Archive(bool),
    /// `backspace`: archived a finished session (its exited sub-sessions follow).
    ArchiveExited,
    /// `x` / `X`: stopped (forced or not), keeping every worktree.
    Stop { force: bool },
}

/// Not in the TS: the status line's offer to do [`CascadeAction`] to `parent_id`'s sub-sessions too (`y`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CascadeOffer {
    pub parent_id: String,
    pub action: CascadeAction,
    /// The status line that offers it: `y` acts only while it is shown.
    pub status: String,
}

/// The sub-sessions of `parent_id` (every one in this repository, collapsed, hidden or archived ones too) that
/// `action` would change, as they are now.
fn cascade_targets(app: &App, parent_id: &str, action: CascadeAction) -> Vec<String> {
    let sessions = app.sessions();
    session_descendants(parent_id, &sessions)
        .into_iter()
        .filter(|session| {
            let archived = truthy(session.archived_at.as_ref());
            match action {
                CascadeAction::Done(done) => !archived && truthy(session.done_at.as_ref()) != done,
                CascadeAction::Archive(archive) => archived != archive,
                CascadeAction::ArchiveExited => !archived && session.status == SessionStatus::Exited,
                CascadeAction::Stop { .. } => session.status == SessionStatus::Running,
            }
        })
        .map(|session| session.id.clone())
        .collect()
}

/// `count` sub-sessions, said as `action` would change them (`2 running sub-sessions`).
fn cascade_noun(action: CascadeAction, count: usize) -> String {
    let kind = match action {
        CascadeAction::ArchiveExited => "exited ",
        CascadeAction::Stop { .. } => "running ",
        _ => "",
    };
    plural(count, &format!("{kind}sub-session"))
}

/// What `action` does, as a verb for the status line (`marks … done`).
fn cascade_verb(action: CascadeAction, noun: &str) -> String {
    match action {
        CascadeAction::Done(true) => format!("marks {noun} done"),
        CascadeAction::Done(false) => format!("marks {noun} not done"),
        CascadeAction::Archive(true) | CascadeAction::ArchiveExited => format!("archives {noun}"),
        CascadeAction::Archive(false) => format!("unarchives {noun}"),
        CascadeAction::Stop { .. } => format!("stops {noun}"),
    }
}

/// Not in the TS: when some of `parent_id`'s sub-sessions would change too, says `done` (what was done to it) and
/// offers `y` to do the same to them, on a status line kept until the next key; otherwise says `alone`, if anything.
pub fn offer_cascade(app: &mut App, parent_id: &str, action: CascadeAction, done: String, alone: Option<String>) {
    let targets = cascade_targets(app, parent_id, action);
    if targets.is_empty() {
        app.browse.cascade = None;
        if alone.is_some() {
            app.set_status(alone);
        }
        return;
    }
    let its = format!("its {}", cascade_noun(action, targets.len()));
    let status = format!("{done} · y {} too", cascade_verb(action, &its));
    app.browse.cascade = Some(CascadeOffer {
        parent_id: parent_id.to_owned(),
        action,
        status: status.clone(),
    });
    app.set_status(Some(status));
}

/// Not in the TS: `y` on an offer: does its action to the sub-sessions it would change now, one request each, and
/// says how many it did (and the first failure).
fn apply_cascade(app: &mut App, offer: &CascadeOffer) {
    let Some(client) = app.client() else {
        return;
    };
    let action = offer.action;
    let targets = cascade_targets(app, &offer.parent_id, action);
    if targets.is_empty() {
        app.set_status(Some("Its sub-sessions need nothing more".to_owned()));
        return;
    }
    let requests: Vec<_> = targets
        .iter()
        .map(|id| match action {
            CascadeAction::Done(done) => client
                .set_session_done(id, done)
                .map(|reply| reply.map(Some))
                .boxed_local(),
            CascadeAction::Archive(archive) => client
                .archive_session(id, archive)
                .map(|reply| reply.map(Some))
                .boxed_local(),
            CascadeAction::ArchiveExited => client
                .archive_session(id, true)
                .map(|reply| reply.map(Some))
                .boxed_local(),
            CascadeAction::Stop { force } => client
                .kill_session(
                    id,
                    KillOptions {
                        force,
                        ..KillOptions::default()
                    },
                )
                .map(|reply| reply.map(|()| None))
                .boxed_local(),
        })
        .collect();
    let total = targets.len();
    app.set_error(None);
    let all = async move {
        let mut results = Vec::with_capacity(requests.len());
        for request in requests {
            results.push(request.await);
        }
        results
    };
    drop(app.dispatch().spawn(all, move |app: &mut App, results| {
        let mut failure = None;
        let mut applied = 0;
        for result in results {
            match result {
                Ok(updated) => {
                    applied += 1;
                    if let Some(updated) = updated {
                        app.upsert(updated);
                    }
                }
                Err(error) => {
                    failure.get_or_insert_with(|| error.to_string());
                }
            }
        }
        let noun = if applied == total {
            cascade_noun(action, total)
        } else {
            format!("{applied} of {}", cascade_noun(action, total))
        };
        let did = match action {
            CascadeAction::Done(true) => format!("Marked {noun} done"),
            CascadeAction::Done(false) => format!("Marked {noun} not done"),
            CascadeAction::Archive(true) | CascadeAction::ArchiveExited => format!("Archived {noun}"),
            CascadeAction::Archive(false) => format!("Unarchived {noun}"),
            CascadeAction::Stop { .. } => format!("Stopping {noun}"),
        };
        match failure {
            Some(failure) => app.set_error(Some(format!("{did}: {failure}"))),
            None => app.set_status(Some(did)),
        }
    }));
}

/// Not in the TS: u marks the reply that ended the selected session's last turn unread, or read again (the daemon
/// keeps it).
pub fn toggle_selected_reply_read(app: &mut App) {
    let (Some(client), Some(session)) = (app.client(), app.selected_session()) else {
        return;
    };
    let ended = session
        .attention
        .as_ref()
        .is_some_and(|attention| attention.state == AttentionState::ResponseEnded);
    if !ended {
        app.set_status(Some(
            "No reply to mark unread: its agent has not finished a turn".to_owned(),
        ));
        return;
    }
    let read = !session_has_unread_reply(&session);
    app.set_error(None);
    let reply = client.set_reply_read(&session.id, !read);
    drop(app.dispatch().spawn(reply, move |app: &mut App, result| match result {
        Ok(updated) => {
            let title = display_session_title(&updated, &app.sessions());
            app.upsert(updated);
            app.set_status(Some(if read {
                format!("Marked unread: {title}")
            } else {
                format!("Marked read: {title}")
            }));
        }
        Err(error) => app.set_error(Some(error.to_string())),
    }));
}

/// TS `markSelectedMerged` (M).
pub fn mark_selected_merged(app: &mut App) {
    let (Some(client), Some(session)) = (app.client(), app.selected_session()) else {
        return;
    };
    let was_merged = confirm::has_merged_marker(Some(&session));
    app.set_busy(true);
    app.set_error(None);
    // A stacked worktree is marked merged into its target's branch, as `m` would merge it.
    let target_cwd = confirm::default_merge_target(&app.data.repo_sessions, &session, &app.props.cwd);
    let reply = client.mark_session_merged(&session.id, &target_cwd);
    drop(app.dispatch().spawn(reply, move |app: &mut App, result| {
        match result {
            Ok(updated) => {
                let status = if was_merged {
                    "Unmarked".to_owned()
                } else {
                    format!(
                        "Marked into {}",
                        confirm::merged_target_branch(&updated).unwrap_or("target branch")
                    )
                };
                app.upsert(updated);
                app.set_status(Some(status));
            }
            Err(error) => app.set_error(Some(error.to_string())),
        }
        app.set_busy(false);
    }));
}

/// TS `restartSelected` (s / S; `project_fingerprint`: the reviewed-and-skipped config).
pub fn restart_selected(app: &mut App, mode: RestartMode, project_fingerprint: Option<String>) {
    let (Some(client), Some(session)) = (app.client(), app.selected_session()) else {
        return;
    };
    if session.status != SessionStatus::Exited {
        return;
    }
    if session
        .worktree
        .as_ref()
        .is_some_and(|worktree| truthy(worktree.deleted_at.as_ref()))
    {
        app.set_error(Some(
            "cannot restart session because its worktree was deleted".to_owned(),
        ));
        return;
    }
    app.set_busy(true);
    app.set_error(None);
    let layout = app.layout();
    let reply = client.restart_session(
        &session.id,
        i64::from(layout.preview_cols),
        i64::from(layout.preview_rows),
        Some(mode),
        project_fingerprint.as_deref(),
    );
    drop(app.dispatch().spawn(reply, |app: &mut App, result| {
        match result {
            Ok(restarted) => {
                app.set_selected_id(Some(restarted.id.clone()));
                app.upsert(restarted);
            }
            Err(error) => app.set_error(Some(error.to_string())),
        }
        app.set_busy(false);
    }));
}

/// TS `refreshSessions` (R).
pub fn refresh_sessions(app: &mut App) {
    let Some(client) = app.client() else {
        app.set_error(Some("still connecting to daemon".to_owned()));
        return;
    };
    let reply = client.subscribe(&app.props.repo_root);
    drop(app.dispatch().spawn(reply, |app: &mut App, result| match result {
        Ok(latest) => {
            app.set_repo_sessions(latest);
            crate::app::modes::messages::load(app);
        }
        Err(error) => app.set_error(Some(error.to_string())),
    }));
}

/// TS: A: archive or unarchive the selected session.
pub fn toggle_archive(app: &mut App) {
    let (Some(client), Some(session)) = (app.client(), app.selected_session()) else {
        return;
    };
    let archived = truthy(session.archived_at.as_ref());
    let title = display_session_title(&session, &app.sessions());
    // Archiving hides the session from the default view, so say where it went.
    let said = if archived {
        format!("Unarchived {title}")
    } else {
        format!("Archived {title}")
    };
    let status = format!(
        "{said}{}",
        if !archived && app.browse.session_filter == SessionFilter::Active {
            " · hidden here, f A shows archived sessions"
        } else {
            ""
        }
    );
    let reply = client.archive_session(&session.id, !archived);
    drop(app.dispatch().spawn(reply, move |app: &mut App, result| match result {
        // With an offer the line is the offer: where archived sessions are shown is said without one.
        Ok(_) => offer_cascade(app, &session.id, CascadeAction::Archive(!archived), said, Some(status)),
        Err(error) => app.set_error(Some(error.to_string())),
    }));
}

/// TS: !: the next session that needs attention (blocked ones first, then unread replies).
pub fn next_attention(app: &mut App) {
    let sessions = app.sessions();
    let waiting: Vec<&SessionRecord> = sessions
        .iter()
        .filter(|session| !truthy(session.archived_at.as_ref()) && session_needs_attention(session))
        .collect();
    let targets: Vec<&SessionRecord> = waiting
        .iter()
        .copied()
        .filter(|session| session_blocked(session))
        .chain(waiting.iter().copied().filter(|session| !session_blocked(session)))
        .collect();
    let current = targets
        .iter()
        .position(|session| Some(&session.id) == app.browse.selected_id.as_ref());
    let next = current.map_or(0, |index| index + 1) % targets.len().max(1);
    match targets.get(next) {
        Some(next) => {
            let id = next.id.clone();
            app.browse.session_filter = SessionFilter::Attention;
            app.browse.session_query.clear();
            app.set_selected_id(Some(id));
        }
        None => app.set_status(Some("No known attention requests".to_owned())),
    }
}

/// TS: Enter / o: open what the tab shows full screen (on Notes, Enter edits them here).
pub fn open_selected(app: &mut App, input: &Input) {
    let opening = input.input == "o" || input.key.return_;
    let Some(session) = app.selected_session().filter(|_| opening) else {
        return;
    };
    let tab = app.browse.active_tab;
    if tab == RightPaneTab::Notes {
        app.notes_flow_call(|flow, props, _cx| flow.focus(props));
        app.set_mode(Mode::NotesFocus);
        return;
    }
    let workspace_tab = matches!(tab, RightPaneTab::Terminal | RightPaneTab::Git | RightPaneTab::Dev);
    if !(session.status == SessionStatus::Running || workspace_tab) {
        app.set_status(Some(
            "The agent is not running: s resumes it, S starts it fresh".to_owned(),
        ));
        return;
    }
    let pane_name = |target: AttachTarget| match target {
        AttachTarget::Git => "Git",
        AttachTarget::Terminal => "Terminal",
        _ => "Dev",
    };
    if workspace_tab && workspace_of(&session).is_none() {
        let name = match tab {
            RightPaneTab::Git => "Git",
            RightPaneTab::Terminal => "Terminal",
            _ => "Dev",
        };
        app.set_error(Some(format!(
            "{name} is unavailable: {}",
            no_workspace_reason(&session)
        )));
        return;
    }
    if tab == RightPaneTab::Dev && !dev_running(app, &session) {
        app.set_error(Some("Dev is not running: D starts it".to_owned()));
        return;
    }
    let target = app.active_attach_target();
    if !app.active_pane_ready_for_attach() {
        app.set_error(Some(format!(
            "{} tab is still loading; wait for it to appear before attaching",
            pane_name(target)
        )));
        return;
    }
    app.attach_to(&session, target);
}

/// TS: Backspace on an exited session: archive it, or on an archived one ask to remove it for good.
pub fn archive_or_remove(app: &mut App) {
    let Some(session) = app.selected_session() else {
        return;
    };
    if truthy(session.archived_at.as_ref()) {
        confirm::request_remove(app);
        return;
    }
    let Some(client) = app.client() else {
        return;
    };
    let title = display_session_title(&session, &app.sessions());
    let said = format!("Archived {title}");
    let status = format!(
        "{said}{}",
        if app.browse.session_filter == SessionFilter::Active {
            " · f A shows archived sessions, where backspace removes one for good"
        } else {
            ""
        }
    );
    let reply = client.archive_session(&session.id, true);
    drop(app.dispatch().spawn(reply, move |app: &mut App, result| match result {
        Ok(_) => offer_cascade(app, &session.id, CascadeAction::ArchiveExited, said, Some(status)),
        Err(error) => app.set_error(Some(error.to_string())),
    }));
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
    use tokio::sync::mpsc::UnboundedReceiver;

    use deckhand_client::live::{LiveClient, LiveClientHandlers};
    use deckhand_core::key::Key;
    use deckhand_protocol::data::{
        AgentActivityStatus, AttachTarget, ProgramKey, SessionAttention, SessionWorktreeMode, SessionWorktreeRecord,
        UiExitResult,
    };
    use indexmap::IndexMap;

    use super::*;
    use crate::app::event_loop::{UiModel, Update};
    use crate::app::state::{AppCallbacks, AppProps};
    use crate::app::test_support::{app, session};
    use crate::keymap::{undocumented_in_guide, unknown_topics};

    /// Runs `body` inside a LocalSet (requests and timers are local tasks).
    pub(crate) fn local(body: impl std::future::Future<Output = ()>) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap_or_else(|error| panic!("{error}"));
        tokio::task::LocalSet::new().block_on(&runtime, body);
    }

    /// The daemon end of a connected app's socket.
    pub(crate) struct Daemon {
        lines: BufReader<OwnedReadHalf>,
        writer: OwnedWriteHalf,
    }

    impl Daemon {
        /// Connects `app` to a fake daemon (inside a LocalSet).
        pub(crate) fn connect(app: &mut App) -> Daemon {
            let (client, server) = UnixStream::pair().unwrap_or_else(|error| panic!("{error}"));
            app.connection.client = Some(Rc::new(LiveClient::new(client, LiveClientHandlers::default())));
            let (read, writer) = server.into_split();
            Daemon {
                lines: BufReader::new(read),
                writer,
            }
        }

        /// The next message the app sent.
        pub(crate) async fn next(&mut self) -> Value {
            let mut line = String::new();
            self.lines
                .read_line(&mut line)
                .await
                .unwrap_or_else(|error| panic!("{error}"));
            serde_json::from_str(&line).unwrap_or_else(|error| panic!("{error}: {line}"))
        }

        /// Answers `request` with `data`.
        pub(crate) async fn ok(&mut self, request: &Value, data: Value) {
            let message = json!({"type": "response", "requestId": request["requestId"], "ok": true, "data": data});
            self.send(&message).await;
        }

        /// Fails `request` with `error`.
        pub(crate) async fn fail(&mut self, request: &Value, error: &str) {
            let message = json!({"type": "response", "requestId": request["requestId"], "ok": false, "error": error});
            self.send(&message).await;
        }

        async fn send(&mut self, message: &Value) {
            self.writer
                .write_all(format!("{message}\n").as_bytes())
                .await
                .unwrap_or_else(|error| panic!("{error}"));
        }
    }

    /// Applies the next update sent to the app.
    pub(crate) async fn apply(app: &mut App, rx: &mut UnboundedReceiver<Update<App>>) {
        let update = rx.recv().await.unwrap_or_else(|| panic!("an update"));
        update(app);
    }

    pub(crate) fn text(value: &str) -> Input {
        Input::text(value)
    }

    pub(crate) fn named(key: Key) -> Input {
        Input::key("", key)
    }

    fn json_of(session: &SessionRecord) -> Value {
        serde_json::to_value(session).unwrap_or_else(|error| panic!("{error}"))
    }

    fn attention(state: AttentionState) -> SessionAttention {
        serde_json::from_value(json!({"state": state.as_str(), "event": "e", "at": "2026-01-01T00:00:00.000Z"}))
            .unwrap_or_else(|error| panic!("{error}"))
    }

    fn worktree(path: &str) -> SessionWorktreeRecord {
        let mut worktree = SessionWorktreeRecord::new(SessionWorktreeMode::Managed);
        worktree.path = Some(path.to_owned());
        worktree.branch = Some("feature".to_owned());
        worktree
    }

    fn ids(app: &App) -> Vec<String> {
        app.visible_sessions().into_iter().map(|session| session.id).collect()
    }

    /// An app with `count` running sessions s0..s{count-1}, the first listed selected.
    pub(crate) fn with_sessions(count: usize) -> (App, UnboundedReceiver<Update<App>>) {
        let (mut app, rx) = app(AppProps::default());
        app.data.repo_sessions = (0..count)
            .map(|index| {
                session(
                    &format!("s{index}"),
                    &format!("Session {index}"),
                    SessionStatus::Running,
                )
            })
            .collect();
        let first = ids(&app).first().cloned();
        app.set_selected_id(first);
        (app, rx)
    }

    #[test]
    fn the_keymap_is_in_the_guide() {
        assert_eq!(undocumented_in_guide(KEYMAP), Vec::<&str>::new());
        assert_eq!(unknown_topics(KEYMAP), Vec::<&str>::new());
        assert!(KEYMAP.iter().any(|binding| binding.matches(&text("J"))));
    }

    #[test]
    fn a_plain_folder_has_no_git_tab_and_its_git_keys_say_why() {
        let (mut app, _rx) = app(AppProps {
            plain_folder: true,
            initial_active_tab: Some(RightPaneTab::Git),
            ..AppProps::default()
        });
        assert_eq!(
            app.browse.active_tab,
            RightPaneTab::Preview,
            "a saved Git tab opens the Preview"
        );
        app.data.repo_sessions = vec![session("s0", "Session 0", SessionStatus::Running)];
        app.set_selected_id(Some("s0".into()));
        handle_browse(&mut app, &named(Key { tab: true, ..Key::NONE }));
        handle_browse(&mut app, &named(Key { tab: true, ..Key::NONE }));
        assert_eq!(app.browse.active_tab, RightPaneTab::Dev, "Tab steps over Git");
        handle_browse(&mut app, &text("["));
        assert_eq!(app.browse.active_tab, RightPaneTab::Terminal, "and so does [");
        for (key, why) in [
            ("g", "there is no Git tab"),
            ("i", "there is no Git or pull request overview"),
            ("W", "there are no worktrees"),
            ("O", "orchestrators and plans are not available"),
        ] {
            handle_browse(&mut app, &text(key));
            assert_eq!(
                status(&app),
                format!("This folder is not a Git repository, so {why}"),
                "{key}"
            );
            assert_eq!(app.mode, Mode::Browse, "{key}");
            assert_eq!(app.browse.active_tab, RightPaneTab::Terminal, "{key}");
        }
    }

    #[test]
    fn tabs_cycle_both_ways_and_reset_the_scroll() {
        let (mut app, _rx) = with_sessions(1);
        app.preview_focus.scroll_offset = 4;
        handle_browse(&mut app, &named(Key { tab: true, ..Key::NONE }));
        assert_eq!(app.browse.active_tab, RightPaneTab::Terminal);
        assert_eq!(app.preview_focus.scroll_offset, 0);
        handle_browse(&mut app, &text("]"));
        assert_eq!(app.browse.active_tab, RightPaneTab::Git);
        handle_browse(
            &mut app,
            &named(Key {
                tab: true,
                shift: true,
                ..Key::NONE
            }),
        );
        assert_eq!(app.browse.active_tab, RightPaneTab::Terminal);
        handle_browse(&mut app, &text("["));
        handle_browse(&mut app, &text("["));
        assert_eq!(app.browse.active_tab, RightPaneTab::Notes);
        handle_browse(&mut app, &text("]"));
        assert_eq!(app.browse.active_tab, RightPaneTab::Preview);
        for (key, tab) in [
            ("t", RightPaneTab::Terminal),
            ("g", RightPaneTab::Git),
            ("a", RightPaneTab::Notes),
            ("p", RightPaneTab::Preview),
        ] {
            app.preview_focus.scroll_offset = 2;
            handle_browse(&mut app, &text(key));
            assert_eq!(app.browse.active_tab, tab);
            assert_eq!(app.preview_focus.scroll_offset, 0);
        }
    }

    #[test]
    fn digits_select_by_number_at_once_up_to_ten_sessions() {
        let (mut app, _rx) = with_sessions(10);
        let order = ids(&app);
        handle_browse(&mut app, &text("3"));
        assert_eq!(app.browse.selected_id.as_ref(), order.get(2));
        handle_browse(&mut app, &text("0"));
        assert_eq!(app.browse.selected_id.as_ref(), order.get(9));
        assert_eq!(app.browse.numeric_selection, "");
        app.data.repo_sessions.truncate(4);
        handle_browse(&mut app, &text("7"));
        assert_eq!(app.messages.error.as_deref(), Some("no visible session 7"));
        handle_browse(&mut app, &text("1"));
        assert_eq!(app.messages.error, None);
    }

    #[test]
    fn digits_are_typed_with_more_than_ten_sessions() {
        let (mut app, _rx) = with_sessions(12);
        let order = ids(&app);
        handle_browse(&mut app, &text("1"));
        assert_eq!(app.browse.numeric_selection, "1");
        handle_browse(&mut app, &text("2"));
        assert_eq!(app.browse.numeric_selection, "12");
        handle_browse(
            &mut app,
            &named(Key {
                return_: true,
                ..Key::NONE
            }),
        );
        assert_eq!(app.browse.selected_id.as_ref(), order.get(11));
        assert_eq!(app.browse.numeric_selection, "");
        // Typed fast, the digits can arrive as one chunk: the same number.
        handle_browse(&mut app, &text("1"));
        handle_browse(&mut app, &text("10"));
        assert_eq!(app.browse.numeric_selection, "110");
        app.browse.numeric_selection.clear();
        handle_browse(&mut app, &text("4"));
        handle_browse(
            &mut app,
            &named(Key {
                backspace: true,
                ..Key::NONE
            }),
        );
        assert_eq!(app.browse.numeric_selection, "");
        handle_browse(&mut app, &text("9"));
        handle_browse(&mut app, &text("9"));
        handle_browse(
            &mut app,
            &named(Key {
                escape: true,
                ..Key::NONE
            }),
        );
        assert_eq!(app.browse.numeric_selection, "");
        // Another key drops the number and does its own thing.
        app.set_selected_id(order.first().cloned());
        handle_browse(&mut app, &text("5"));
        handle_browse(&mut app, &text("j"));
        assert_eq!(app.browse.numeric_selection, "");
        assert_eq!(app.browse.selected_id.as_ref(), order.get(1));
        confirm_numeric_selection(&mut app, "13");
        assert_eq!(app.messages.error.as_deref(), Some("no visible session 13"));
        confirm_numeric_selection(&mut app, "0");
        assert_eq!(app.messages.error.as_deref(), Some("no visible session 0"));
        confirm_numeric_selection(&mut app, &"9".repeat(60));
        assert_eq!(
            app.messages.error,
            Some(format!("no visible session {}", "9".repeat(60)))
        );
        app.set_error(None);
        confirm_numeric_selection(&mut app, "");
        assert_eq!(app.messages.error, None);
    }

    #[test]
    fn j_and_k_wrap_around_the_visible_list() {
        let (mut app, _rx) = with_sessions(3);
        let order = ids(&app);
        handle_browse(&mut app, &text("k"));
        assert_eq!(app.browse.selected_id.as_ref(), order.get(2));
        handle_browse(&mut app, &text("j"));
        assert_eq!(app.browse.selected_id.as_ref(), order.first());
        handle_browse(
            &mut app,
            &named(Key {
                down_arrow: true,
                ..Key::NONE
            }),
        );
        assert_eq!(app.browse.selected_id.as_ref(), order.get(1));
        handle_browse(
            &mut app,
            &named(Key {
                up_arrow: true,
                ..Key::NONE
            }),
        );
        assert_eq!(app.browse.selected_id.as_ref(), order.first());
        // A hidden selection counts as the first row.
        app.set_selected_id(Some("gone".to_owned()));
        move_selection(&mut app, 1);
        assert_eq!(app.browse.selected_id.as_ref(), order.get(1));
        app.data.repo_sessions.clear();
        move_selection(&mut app, 1);
        assert_eq!(app.browse.selected_id.as_ref(), order.get(1));
    }

    fn status(app: &App) -> &str {
        app.messages.status_message.as_deref().unwrap_or_default()
    }

    fn listed(app: &App) -> Vec<String> {
        app.visible_sessions().into_iter().map(|s| s.id).collect()
    }

    fn sub_session(id: &str, parent: &str, status: SessionStatus, done: bool) -> SessionRecord {
        let mut record = session(id, &id.to_uppercase(), status);
        record.parent_session_id = Some(parent.to_owned());
        record.done_at = done.then(|| "2026-11-27T00:00:00.000Z".to_owned());
        record
    }

    fn in_your_order() -> App {
        app(AppProps {
            initial_session_view: Some(SessionView::Order),
            ..AppProps::default()
        })
        .0
    }

    #[test]
    fn c_collapses_a_session_whose_sub_sessions_have_all_exited_at_once() {
        let mut app = in_your_order();
        app.data.repo_sessions = vec![
            session("p", "Parent", SessionStatus::Running),
            sub_session("c1", "p", SessionStatus::Exited, false),
            sub_session("c2", "p", SessionStatus::Exited, false),
        ];
        app.set_selected_id(Some("p".to_owned()));
        // Hiding the exited ones would hide them all with ▾ still showing: c collapses (▸), and the next c expands.
        handle_browse(&mut app, &text("c"));
        assert_eq!(status(&app), "Collapsed 2 sub-sessions · c shows them all");
        assert!(app.browse.collapsed_session_ids.contains("p"));
        assert!(app.browse.collapse_levels.is_empty());
        assert_eq!(listed(&app), ["p"]);
        handle_browse(&mut app, &text("c"));
        assert_eq!(status(&app), "Showing all 2 sub-sessions · c collapses them all");
        assert_eq!(listed(&app), ["p", "c1", "c2"]);
    }

    #[test]
    fn c_collapses_in_the_all_view_but_not_in_a_filter_of_matches() {
        let mut app = in_your_order();
        app.data.repo_sessions = vec![
            session("p", "Parent", SessionStatus::Running),
            sub_session("c", "p", SessionStatus::Running, false),
        ];
        app.set_selected_id(Some("p".to_owned()));
        app.browse.session_filter = SessionFilter::All;
        handle_browse(&mut app, &text("c"));
        assert_eq!(status(&app), "Collapsed 1 sub-session · c shows them all");
        assert_eq!(listed(&app), ["p"]);
        // The working view lists what it finds, every match: c says so and leaves the collapse alone.
        for session in &mut app.data.repo_sessions {
            session.agent_status = Some(AgentActivityStatus::Active);
        }
        app.browse.session_filter = SessionFilter::Working;
        assert_eq!(listed(&app), ["p", "c"]);
        handle_browse(&mut app, &text("c"));
        assert_eq!(
            status(&app),
            "Searches and filters show every sub-session; c collapses them in the active and all views"
        );
        assert!(app.browse.collapsed_session_ids.contains("p"));
    }

    #[test]
    fn c_hides_exited_then_done_sub_sessions_then_collapses_then_expands() {
        let mut app = in_your_order();
        app.data.repo_sessions = vec![
            session("p", "Parent", SessionStatus::Running),
            sub_session("live", "p", SessionStatus::Running, false),
            sub_session("exited", "p", SessionStatus::Exited, false),
            sub_session("done", "p", SessionStatus::Running, true),
            session("l", "Lone", SessionStatus::Running),
        ];
        app.set_selected_id(Some("l".to_owned()));
        handle_browse(&mut app, &text("c"));
        assert_eq!(
            app.messages.error.as_deref(),
            Some("selected session has no sub-sessions")
        );
        app.set_selected_id(Some("p".to_owned()));
        handle_browse(&mut app, &text("c"));
        assert_eq!(app.messages.error, None);
        assert_eq!(status(&app), "Hiding 1 exited sub-session · c hides the done ones too");
        assert_eq!(listed(&app), ["p", "live", "done", "l"]);
        handle_browse(&mut app, &text("c"));
        assert_eq!(
            status(&app),
            "Hiding 2 exited or done sub-sessions · c collapses them all"
        );
        assert_eq!(listed(&app), ["p", "live", "l"]);
        handle_browse(&mut app, &text("c"));
        assert_eq!(status(&app), "Collapsed 3 sub-sessions · c shows them all");
        assert_eq!(listed(&app), ["p", "l"]);
        handle_browse(&mut app, &text("c"));
        assert_eq!(status(&app), "Showing all 3 sub-sessions · c hides the exited ones");
        assert!(app.browse.collapsed_session_ids.is_empty());
        assert!(app.browse.collapse_levels.is_empty());
    }

    #[test]
    fn c_skips_a_step_that_hides_nothing_more() {
        let mut app = in_your_order();
        app.data.repo_sessions = vec![
            session("p", "Parent", SessionStatus::Running),
            sub_session("live", "p", SessionStatus::Running, false),
            sub_session("done", "p", SessionStatus::Running, true),
        ];
        app.set_selected_id(Some("p".to_owned()));
        // Nothing has exited: the first c hides the done one.
        handle_browse(&mut app, &text("c"));
        assert_eq!(
            status(&app),
            "Hiding 1 exited or done sub-session · c collapses them all"
        );
        assert_eq!(listed(&app), ["p", "live"]);
    }

    #[test]
    fn a_partly_collapsed_parent_brings_back_a_sub_session_that_comes_back() {
        crate::app::modes::workspace_info::fake_daemon::local(async {
            let mut app = in_your_order();
            app.data.repo_sessions = vec![
                session("p", "Parent", SessionStatus::Running),
                sub_session("a", "p", SessionStatus::Running, false),
                sub_session("b", "p", SessionStatus::Exited, false),
            ];
            app.data.sessions_loaded = true;
            app.set_selected_id(Some("p".to_owned()));
            let settle = |app: &mut App| crate::app::effects::run_effects(app);
            settle(&mut app);
            handle_browse(&mut app, &text("c"));
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "a"]);
            // b resumed comes back at once; a exiting stays until the next c.
            app.data.repo_sessions[1].status = SessionStatus::Exited;
            app.data.repo_sessions[2].status = SessionStatus::Running;
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "a", "b"]);
            handle_browse(&mut app, &text("c"));
            assert_eq!(status(&app), "Hiding 1 more exited sub-session · c collapses them all");
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "b"]);
            // The row you are on stays until you move off it.
            app.set_selected_id(Some("b".to_owned()));
            app.data.repo_sessions[2].status = SessionStatus::Exited;
            settle(&mut app);
            handle_browse(&mut app, &text("c"));
            assert_eq!(status(&app), "Hiding 1 more exited sub-session · c shows them all");
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "b"]);
            app.set_selected_id(Some("p".to_owned()));
            assert_eq!(listed(&app), ["p"]);
            // Hiding them all, the parent reads as collapsed (▸, not an open ▾ over nothing), and c shows them at once.
            let sessions = app.sessions();
            let hidden = app.partly_collapsed_ids(&sessions);
            assert!(app.shown_collapsed_ids(&sessions, &hidden).contains("p"));
            handle_browse(&mut app, &text("c"));
            assert_eq!(status(&app), "Showing all 2 sub-sessions · c collapses them all");
            assert_eq!(listed(&app), ["p", "a", "b"]);
        });
    }

    #[test]
    fn c_on_a_sub_session_with_its_own_overrides_what_its_parent_hides_under_it() {
        let mut app = in_your_order();
        app.data.repo_sessions = vec![
            session("p", "Parent", SessionStatus::Running),
            sub_session("kid", "p", SessionStatus::Running, false),
            sub_session("kid-done", "kid", SessionStatus::Running, true),
            sub_session("kid-live", "kid", SessionStatus::Running, false),
            sub_session("done", "p", SessionStatus::Running, true),
        ];
        app.set_selected_id(Some("p".to_owned()));
        handle_browse(&mut app, &text("c"));
        // The parent hiding done ones reaches its sub-session's own.
        assert_eq!(listed(&app), ["p", "kid", "kid-live"]);
        // On the sub-session, c steps on from what it inherits: collapse, then show all of its own.
        app.set_selected_id(Some("kid".to_owned()));
        handle_browse(&mut app, &text("c"));
        assert_eq!(status(&app), "Collapsed 2 sub-sessions · c shows them all");
        assert_eq!(listed(&app), ["p", "kid"]);
        handle_browse(&mut app, &text("c"));
        assert_eq!(
            status(&app),
            "Showing all 2 sub-sessions · c hides the exited and done ones"
        );
        assert_eq!(listed(&app), ["p", "kid", "kid-done", "kid-live"]);
        assert_eq!(app.browse.collapse_levels.get("kid"), Some(&CollapseLevel::Open));
        // The parent still hides its own done one.
        assert_eq!(app.browse.collapse_levels.get("p"), Some(&CollapseLevel::Done));
        // Back to what the parent gives it, it follows the parent again.
        handle_browse(&mut app, &text("c"));
        assert_eq!(
            status(&app),
            "Hiding 1 exited or done sub-session · c collapses them all"
        );
        assert_eq!(listed(&app), ["p", "kid", "kid-live"]);
        assert_eq!(app.browse.collapse_levels.get("kid"), None);
        // Showing all from the parent clears the sub-session's own too.
        app.set_selected_id(Some("kid".to_owned()));
        handle_browse(&mut app, &text("c"));
        handle_browse(&mut app, &text("c"));
        app.set_selected_id(Some("p".to_owned()));
        handle_browse(&mut app, &text("c"));
        handle_browse(&mut app, &text("c"));
        assert_eq!(
            status(&app),
            "Showing all 4 sub-sessions · c hides the exited and done ones"
        );
        assert!(app.browse.collapse_levels.is_empty());
    }

    #[test]
    fn a_sub_session_that_goes_done_or_exits_after_c_stays_listed_until_the_next_c() {
        crate::app::modes::workspace_info::fake_daemon::local(async {
            let mut app = in_your_order();
            app.data.repo_sessions = vec![
                session("p", "Parent", SessionStatus::Running),
                sub_session("a", "p", SessionStatus::Running, false),
                sub_session("b", "p", SessionStatus::Running, false),
                sub_session("done", "p", SessionStatus::Running, true),
                session("l", "Lone", SessionStatus::Running),
            ];
            app.data.sessions_loaded = true;
            app.set_selected_id(Some("p".to_owned()));
            let settle = |app: &mut App| crate::app::effects::run_effects(app);
            settle(&mut app);
            handle_browse(&mut app, &text("c"));
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "a", "b", "l"]);
            // Marked done, or exited, while you are elsewhere: still listed.
            app.set_selected_id(Some("l".to_owned()));
            app.data.repo_sessions[1].done_at = Some("2026-11-28T00:00:00.000Z".to_owned());
            app.data.repo_sessions[2].status = SessionStatus::Exited;
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "a", "b", "l"]);
            // Going to one in sight leaves its parent's step alone.
            app.reveal_session("a");
            assert_eq!(app.browse.collapse_levels.get("p"), Some(&CollapseLevel::Done));
            // The next c hides them and keeps the step.
            app.set_selected_id(Some("p".to_owned()));
            handle_browse(&mut app, &text("c"));
            assert_eq!(
                status(&app),
                "Hiding 2 more exited or done sub-sessions · c shows them all"
            );
            assert_eq!(app.browse.collapse_levels.get("p"), Some(&CollapseLevel::Done));
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "l"]);
            // One that comes back shows at once; going again, it waits for c.
            app.data.repo_sessions[2].status = SessionStatus::Running;
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "b", "l"]);
            app.data.repo_sessions[2].status = SessionStatus::Exited;
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "b", "l"]);
            // With nothing waiting, c steps on.
            handle_browse(&mut app, &text("c"));
            handle_browse(&mut app, &text("c"));
            assert_eq!(status(&app), "Showing all 3 sub-sessions · c hides the exited ones");
        });
    }

    #[test]
    fn what_a_parent_hides_in_one_view_stays_hidden_after_a_view_that_does_not_list_it() {
        crate::app::modes::workspace_info::fake_daemon::local(async {
            let mut app = in_your_order();
            // A finished tree: listed in the all view only.
            app.data.repo_sessions = vec![
                session("p", "Parent", SessionStatus::Exited),
                sub_session("gone", "p", SessionStatus::Exited, true),
                session("l", "Lone", SessionStatus::Running),
            ];
            app.data.repo_sessions[0].done_at = Some("2026-11-27T00:00:00.000Z".to_owned());
            app.browse.collapse_levels.insert("p".to_owned(), CollapseLevel::Exited);
            app.data.sessions_loaded = true;
            app.set_selected_id(Some("l".to_owned()));
            let settle = |app: &mut App| crate::app::effects::run_effects(app);
            settle(&mut app);
            assert_eq!(listed(&app), ["l"]);
            app.browse.session_filter = SessionFilter::All;
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "l"]);
            app.browse.session_filter = SessionFilter::Active;
            settle(&mut app);
            app.browse.session_filter = SessionFilter::All;
            settle(&mut app);
            assert_eq!(listed(&app), ["p", "l"]);
        });
    }

    #[test]
    fn c_on_a_sub_session_folds_its_parent() {
        let mut app = in_your_order();
        app.data.repo_sessions = vec![
            session("p", "Parent", SessionStatus::Running),
            sub_session("a", "p", SessionStatus::Running, false),
            sub_session("b", "p", SessionStatus::Exited, false),
        ];
        app.set_selected_id(Some("b".to_owned()));
        handle_browse(&mut app, &text("c"));
        assert_eq!(app.browse.collapse_levels.get("p"), Some(&CollapseLevel::Exited));
        // b is selected, so it stays listed until you move off it.
        assert_eq!(listed(&app), ["p", "a", "b"]);
        assert_eq!(app.browse.selected_id.as_deref(), Some("b"));
        handle_browse(&mut app, &text("c"));
        // Collapsing whole folds the row you were on into its parent's.
        assert_eq!(status(&app), "Collapsed 2 sub-sessions · c shows them all");
        assert_eq!(app.browse.selected_id.as_deref(), Some("p"));
        assert_eq!(listed(&app), ["p"]);
    }

    #[test]
    fn v_switches_between_sections_by_state_and_your_own_order() {
        crate::app::modes::workspace_info::fake_daemon::local(async {
            let saved = Rc::new(RefCell::new(Vec::new()));
            let record = Rc::clone(&saved);
            let (mut app, _rx) = app(AppProps {
                callbacks: AppCallbacks {
                    on_session_view_change: Some(Box::new(move |view| record.borrow_mut().push(view))),
                    ..AppCallbacks::default()
                },
                ..AppProps::default()
            });
            let parent = session("p", "Parent", SessionStatus::Running);
            let mut child = session("c", "Child", SessionStatus::Running);
            child.parent_session_id = Some("p".to_owned());
            child.agent_status = Some(AgentActivityStatus::Active);
            let gone = session("x", "Gone", SessionStatus::Exited);
            let lone = session("l", "Lone", SessionStatus::Running);
            app.data.repo_sessions = vec![parent, child, gone, lone];
            // The all view, which lists the exited one too.
            app.browse.session_filter = SessionFilter::All;
            let order = |app: &App| -> Vec<String> { app.visible_sessions().into_iter().map(|s| s.id).collect() };
            // By default: your own order, the tree as you arranged it.
            assert_eq!(app.browse.session_view, SessionView::Order);
            assert_eq!(order(&app), ["p", "c", "x", "l"]);
            app.set_selected_id(Some("p".to_owned()));
            handle_browse(&mut app, &text("V"));
            // In sections: working, idle, exited; the working child is listed apart from its idle parent.
            assert_eq!(app.browse.session_view, SessionView::State);
            assert_eq!(order(&app), ["c", "p", "l", "x"]);
            assert_eq!(app.browse.selected_id.as_deref(), Some("p"));
            assert_eq!(
                app.messages.status_message.as_deref(),
                Some("Sessions in sections by state; V for your own order")
            );
            crate::app::effects::run_effects(&mut app);
            handle_browse(&mut app, &text("V"));
            crate::app::effects::run_effects(&mut app);
            assert_eq!(app.browse.session_view, SessionView::Order);
            assert_eq!(*saved.borrow(), [SessionView::State, SessionView::Order]);
        });
    }

    #[test]
    fn c_folds_the_exited_section_but_keeps_the_selected_one() {
        crate::app::modes::workspace_info::fake_daemon::local(async {
            let saved = Rc::new(RefCell::new(Vec::new()));
            let record = Rc::clone(&saved);
            let (mut app, _rx) = app(AppProps {
                callbacks: AppCallbacks {
                    on_exited_collapsed_change: Some(Box::new(move |folded| record.borrow_mut().push(folded))),
                    ..AppCallbacks::default()
                },
                initial_session_view: Some(SessionView::State),
                ..AppProps::default()
            });
            app.data.repo_sessions = vec![
                session("a", "A", SessionStatus::Running),
                session("x", "X", SessionStatus::Exited),
                session("y", "Y", SessionStatus::Exited),
            ];
            // The all view, which lists exited sessions.
            app.browse.session_filter = SessionFilter::All;
            let order = |app: &App| -> Vec<String> { app.visible_sessions().into_iter().map(|s| s.id).collect() };
            app.set_selected_id(Some("y".to_owned()));
            handle_browse(&mut app, &text("c"));
            assert_eq!(
                app.messages.status_message.as_deref(),
                Some("Exited sessions folded; c shows them")
            );
            // The selected exited session stays until you move off it; the header still counts both.
            assert_eq!(order(&app), ["a", "y"]);
            assert_eq!(app.folded_exited_count(&app.sessions()), Some(2));
            handle_browse(&mut app, &text("k"));
            assert_eq!(order(&app), ["a"]);
            // A search shows them all, and c says why it doesn't fold there.
            app.browse.session_query = "y".to_owned();
            assert_eq!(order(&app), ["y"]);
            handle_browse(&mut app, &text("c"));
            assert!(app.browse.exited_collapsed);
            app.browse.session_query.clear();
            crate::app::effects::run_effects(&mut app);
            handle_browse(&mut app, &text("c"));
            crate::app::effects::run_effects(&mut app);
            assert_eq!(order(&app), ["a", "x", "y"]);
            assert_eq!(*saved.borrow(), [true, false]);
        });
    }

    #[test]
    fn the_sidebar_share_steps_by_two_percent_and_is_saved() {
        let _guard = crate::app::modes::preview_focus::tests::ENV
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let home = tempfile::Builder::new()
            .prefix("deckhand-sidebar-")
            .tempdir()
            .unwrap_or_else(|error| panic!("{error}"));
        let previous = std::env::var_os(deckhand_sys::paths::HOME_ENV);
        // SAFETY: tests touching the environment hold ENV.
        unsafe { std::env::set_var(deckhand_sys::paths::HOME_ENV, home.path()) };
        local(async {
            let (mut app, mut rx) = app(AppProps::default());
            // Fitted (nothing chosen): 30% of 130 columns with nothing listed.
            app.browse.sidebar_percent = None;
            assert_eq!(app.layout().sidebar_width, 39);
            // > moves it 2% from where it is and saves that share as yours.
            handle_browse(&mut app, &text(">"));
            assert_eq!(app.browse.sidebar_percent, Some(32.0));
            assert_eq!(app.layout().sidebar_width, 41);
            // A fitted sidebar narrower than 30% widens from its own width, not from 30%.
            app.browse.sidebar_percent = None;
            app.browse.sidebar_content = Some(26);
            handle_browse(&mut app, &text(">"));
            assert_eq!(app.browse.sidebar_percent, Some(22.0));
            // Yours is used exactly, even below what the titles need.
            handle_browse(&mut app, &text("<"));
            handle_browse(&mut app, &text("<"));
            assert_eq!(app.browse.sidebar_percent, Some(18.0));
            assert_eq!(app.layout().sidebar_width, 24);
            // One save per press.
            for _ in 0..4 {
                apply(&mut app, &mut rx).await;
            }
            let config = deckhand_sys::storage::load_app_config()
                .await
                .unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(config.sidebar_width_percent.map(|value| value.0), Some(18.0));
            // = forgets it.
            handle_browse(&mut app, &text("="));
            assert_eq!(app.browse.sidebar_percent, None);
            apply(&mut app, &mut rx).await;
            let config = deckhand_sys::storage::load_app_config()
                .await
                .unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(config.sidebar_width_percent, None);
        });
        // SAFETY: as above (ENV is still held).
        unsafe {
            match previous {
                Some(value) => std::env::set_var(deckhand_sys::paths::HOME_ENV, value),
                None => std::env::remove_var(deckhand_sys::paths::HOME_ENV),
            }
        }
    }

    #[test]
    fn stepping_into_the_pane_depends_on_the_tab() {
        let (mut app, _rx) = with_sessions(1);
        handle_browse(&mut app, &text("l"));
        assert_eq!(app.mode, Mode::PreviewFocus);
        app.set_mode(Mode::Browse);
        // It exits while selected: the list it was in is settled, so its row stays until you move off it.
        crate::app::effects::sync_selection(&mut app);
        app.data.repo_sessions[0].status = SessionStatus::Exited;
        handle_browse(
            &mut app,
            &named(Key {
                right_arrow: true,
                ..Key::NONE
            }),
        );
        assert_eq!(app.mode, Mode::Browse);
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("The agent is not running, so there is nothing to type to: s resumes it")
        );
        app.set_active_tab(RightPaneTab::Git);
        step_into_pane(&mut app);
        assert_eq!(
            app.messages.error.as_deref(),
            Some("Changes are still loading; try again in a moment")
        );
        app.panes.changes.session_id = Some("s0".to_owned());
        app.panes.changes.workspace = Some("/repo".to_owned());
        step_into_pane(&mut app);
        assert_eq!(app.mode, Mode::ChangesFocus);
        app.set_mode(Mode::Browse);
        app.data.repo_sessions[0].requested_worktree_mode = Some(WorktreeMode::New);
        let reason = no_workspace_reason(&app.data.repo_sessions[0]);
        step_into_pane(&mut app);
        assert_eq!(app.messages.error, Some(format!("Git is unavailable: {reason}")));
        app.set_active_tab(RightPaneTab::Terminal);
        step_into_pane(&mut app);
        assert_eq!(app.messages.error, Some(format!("Terminal is unavailable: {reason}")));
        app.set_active_tab(RightPaneTab::Dev);
        step_into_pane(&mut app);
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("Nothing to scroll here: Enter opens the Dev command full screen")
        );
        // h / ← are already out of the pane.
        handle_browse(&mut app, &text("h"));
        assert_eq!(app.mode, Mode::Browse);
    }

    #[test]
    fn simple_doors_quit_help_and_search() {
        let (mut app, _rx) = with_sessions(1);
        app.flows.help.open(Some(2));
        handle_browse(&mut app, &text("?"));
        assert_eq!(app.mode, Mode::Help);
        app.set_mode(Mode::Browse);
        handle_browse(&mut app, &text("/"));
        assert_eq!(app.mode, Mode::Search);
        app.set_mode(Mode::Browse);
        // Without a daemon: W and R say so; C, G, A, i, H do nothing.
        handle_browse(&mut app, &text("W"));
        assert_eq!(app.messages.error.as_deref(), Some("still connecting to daemon"));
        assert_eq!(app.mode, Mode::Browse);
        app.set_error(None);
        handle_browse(&mut app, &text("R"));
        assert_eq!(app.messages.error.as_deref(), Some("still connecting to daemon"));
        app.set_error(None);
        for key in ["C", "G", "A", "i", "H"] {
            handle_browse(&mut app, &text(key));
            assert_eq!(app.mode, Mode::Browse, "{key}");
            assert_eq!(app.messages.error, None, "{key}");
        }
        handle_browse(&mut app, &text("q"));
        assert_eq!(UiModel::exit(&mut app), Some(UiExitResult::Quit));
    }

    #[test]
    fn e_without_a_selection_says_so() {
        let (mut app, _rx) = app(AppProps::default());
        handle_browse(&mut app, &text("E"));
        assert_eq!(app.messages.error.as_deref(), Some("no session selected"));
        // The session keys need a selected session.
        for key in ["m", "M", " ", "x", "X", "s", "S", "o", "v"] {
            app.set_error(None);
            handle_browse(&mut app, &text(key));
            assert_eq!(app.messages.error, None, "{key}");
            assert_eq!(app.messages.status_message, None, "{key}");
        }
        handle_browse(
            &mut app,
            &named(Key {
                return_: true,
                ..Key::NONE
            }),
        );
        assert_eq!(UiModel::exit(&mut app), None);
    }

    #[test]
    fn bang_cycles_blocked_sessions_then_unread_replies() {
        let (mut app, _rx) = app(AppProps::default());
        let mut reply = session("r", "Reply", SessionStatus::Running);
        reply.attention = Some(attention(AttentionState::ResponseEnded));
        let mut asks = session("q", "Asks", SessionStatus::Running);
        asks.attention = Some(attention(AttentionState::NeedsInput));
        let mut archived = session("z", "Archived", SessionStatus::Exited);
        archived.attention = Some(attention(AttentionState::NeedsInput));
        archived.archived_at = Some("2026-01-01T00:00:00.000Z".to_owned());
        let quiet = session("c", "Calm", SessionStatus::Running);
        app.data.repo_sessions = vec![reply, asks, archived, quiet];
        app.browse.session_query = "x".to_owned();
        handle_browse(&mut app, &text("!"));
        assert_eq!(app.browse.selected_id.as_deref(), Some("q"));
        assert_eq!(app.browse.session_filter, SessionFilter::Attention);
        assert_eq!(app.browse.session_query, "");
        handle_browse(&mut app, &text("!"));
        assert_eq!(app.browse.selected_id.as_deref(), Some("r"));
        handle_browse(&mut app, &text("!"));
        assert_eq!(app.browse.selected_id.as_deref(), Some("q"));
        app.data.repo_sessions.retain(|session| session.id == "c");
        handle_browse(&mut app, &text("!"));
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("No known attention requests")
        );
    }

    #[test]
    fn d_shows_dev_and_upper_d_runs_it_in_place() {
        let (mut app, _rx) = with_sessions(1);
        app.data.repo_sessions[0].requested_worktree_mode = Some(WorktreeMode::New);
        let reason = no_workspace_reason(&app.data.repo_sessions[0]);
        // d, d d (key repeat, or one chunk) only show the tab.
        for keys in ["d", "d", "dd"] {
            handle_browse(&mut app, &text(keys));
            assert_eq!(app.browse.active_tab, RightPaneTab::Dev);
            assert_eq!(app.messages.error, None);
        }
        // D runs it from the tab you are on, which it leaves on screen: without a workspace it says why.
        app.set_active_tab(RightPaneTab::Preview);
        handle_browse(&mut app, &text("D"));
        assert_eq!(app.browse.active_tab, RightPaneTab::Preview);
        assert_eq!(app.messages.error, Some(format!("Dev is unavailable: {reason}")));
    }

    #[test]
    fn t_lists_the_tabs_shells_or_dev_processes_once_its_config_is_read() {
        local(async {
            let (mut app, mut rx) = with_sessions(1);
            app.data.repo_sessions[0].worktree = Some(worktree("/repo/wt"));
            let mut daemon = Daemon::connect(&mut app);
            // Without a workspace there is nothing to list.
            app.data.repo_sessions[0].requested_worktree_mode = Some(WorktreeMode::New);
            app.data.repo_sessions[0].worktree = None;
            handle_browse(&mut app, &text("T"));
            assert!(
                app.messages
                    .error
                    .as_deref()
                    .is_some_and(|error| error.starts_with("No shells or Dev here: ")),
                "{:?}",
                app.messages.error
            );
            app.data.repo_sessions[0].requested_worktree_mode = None;
            app.data.repo_sessions[0].worktree = Some(worktree("/repo/wt"));
            // On the Terminal tab: the shells.
            app.set_active_tab(RightPaneTab::Terminal);
            handle_browse(&mut app, &text("T"));
            // The watches the list opens with are answered; then its config is read.
            for _ in 0..2 {
                let request = daemon.next().await;
                daemon
                    .ok(&request, json!({"content": "", "live": false, "sessionId": "s0"}))
                    .await;
            }
            apply(&mut app, &mut rx).await;
            let request = daemon.next().await;
            assert_eq!(request["type"], "project-info");
            let project = json!({
                "root": "/repo", "trustRoot": "/repo", "config": {}, "exists": true, "fingerprint": "fp",
                "trusted": true, "needsReview": false, "effective": {}
            });
            daemon.ok(&request, project.clone()).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.mode, Mode::PickAction);
            assert_eq!(app.action_picker.kind, action_picker::RunListKind::Shells);
            // On the Dev tab with one Dev command: nothing to list one by one, and it says so.
            app.set_mode(Mode::Browse);
            app.set_active_tab(RightPaneTab::Dev);
            handle_browse(&mut app, &text("T"));
            // The watches the list opens with are answered; then its config is read.
            for _ in 0..2 {
                let request = daemon.next().await;
                daemon
                    .ok(&request, json!({"content": "", "live": false, "sessionId": "s0"}))
                    .await;
            }
            apply(&mut app, &mut rx).await;
            let request = daemon.next().await;
            daemon.ok(&request, project).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.mode, Mode::Browse);
            assert!(
                app.messages
                    .status_message
                    .as_deref()
                    .is_some_and(|status| status.starts_with("Dev runs one command")),
                "{:?}",
                app.messages.status_message
            );
        });
    }

    #[test]
    fn v_switches_the_terminal_between_its_shells_only() {
        let (mut app, _rx) = with_sessions(1);
        handle_browse(&mut app, &text("v"));
        assert_eq!(app.messages.error, None);
        app.set_active_tab(RightPaneTab::Terminal);
        handle_browse(&mut app, &text("v"));
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("This worktree has one shell: T opens another")
        );
        // An action that ran is not one of the views: it shows under the run list (r).
        app.panes.action.session_id = Some("s0".to_owned());
        app.panes.action.workspace = Some("/repo".to_owned());
        app.panes.action.command = Some("npm test".to_owned());
        handle_browse(&mut app, &text("v"));
        assert_eq!(app.panes.terminal_view, TerminalView::Shell(0));
        // Several shells: each in turn, then the first again.
        app.panes.terminal = serde_json::from_value(json!({
            "content": "", "live": true, "sessionId": "s0", "workspace": "/repo",
            "shells": [{"id": 0, "content": "", "live": true}, {"id": 3, "content": "", "live": true}],
        }))
        .unwrap_or_else(|error| panic!("{error}"));
        let mut seen = Vec::new();
        for _ in 0..3 {
            handle_browse(&mut app, &text("v"));
            seen.push(app.panes.terminal_view);
        }
        assert_eq!(
            seen,
            [TerminalView::Shell(3), TerminalView::Shell(0), TerminalView::Shell(3)]
        );
    }

    #[test]
    fn right_on_the_terminal_types_into_the_shell_shown() {
        let (mut app, _rx) = with_sessions(1);
        app.data.repo_sessions[0].worktree = Some(worktree("/repo/wt"));
        app.set_active_tab(RightPaneTab::Terminal);
        // Not watched yet: nothing to type into.
        step_into_pane(&mut app);
        assert_eq!(
            app.messages.error.as_deref(),
            Some("The shell is still starting; try again in a moment")
        );
        app.panes.terminal = serde_json::from_value(json!({
            "content": "$ ", "live": true, "sessionId": "s0", "workspace": "/repo/wt",
            "shells": [{"id": 0, "content": "$ ", "live": true}, {"id": 2, "content": "$ ", "live": true}],
        }))
        .unwrap_or_else(|error| panic!("{error}"));
        app.panes.terminal_view = TerminalView::Shell(2);
        step_into_pane(&mut app);
        assert_eq!(app.mode, Mode::TerminalFocus);
        assert_eq!(app.preview_focus.shell, Some(2));
        assert_eq!(app.preview_focus.session_id.as_deref(), Some("s0"));
    }

    #[test]
    fn merge_and_stop_keys_explain_what_they_cannot_do() {
        let (mut app, _rx) = with_sessions(1);
        handle_browse(&mut app, &text("m"));
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("Not in a worktree, so there is nothing to merge. Use Space to mark it done")
        );
        app.data.repo_sessions[0].requested_worktree_mode = Some(WorktreeMode::New);
        handle_browse(&mut app, &text("m"));
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("Its worktree is not ready yet")
        );
        let mut deleted = worktree("/wt");
        deleted.deleted_at = Some("2026-01-02T00:00:00.000Z".to_owned());
        app.data.repo_sessions[0].worktree = Some(deleted);
        handle_browse(&mut app, &text("m"));
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("Its worktree was deleted: nothing to merge")
        );
        // A sub-session without a worktree of its own, in one that was deleted: the same answer.
        let mut shared = SessionWorktreeRecord::new(SessionWorktreeMode::None);
        shared.id = Some("w1".to_owned());
        shared.deleted_at = Some("2026-01-02T00:00:00.000Z".to_owned());
        app.data.repo_sessions[0].worktree = Some(shared);
        app.set_status(None);
        handle_browse(&mut app, &text("m"));
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("Its worktree was deleted: nothing to merge")
        );
        assert_eq!(app.mode, Mode::Browse);
        // It exits while selected: the list it was in is settled, so its row stays until you move off it.
        crate::app::effects::sync_selection(&mut app);
        app.data.repo_sessions[0].status = SessionStatus::Exited;
        handle_browse(&mut app, &text("x"));
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("Already stopped: Backspace archives it")
        );
        app.data.repo_sessions[0].worktree = None;
        app.data.repo_sessions[0].archived_at = Some("2026-01-02T00:00:00.000Z".to_owned());
        app.browse.session_filter = SessionFilter::All;
        handle_browse(&mut app, &text("X"));
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("Already stopped: Backspace removes it for good (asking first), s resumes it")
        );
    }

    #[test]
    fn m_on_a_sub_session_in_its_parent_s_worktree_opens_the_merge_confirmation() {
        let (mut app, _rx) = with_sessions(1);
        // Started in its parent's worktree: no worktree of its own, that worktree's record.
        let mut shared = SessionWorktreeRecord::new(SessionWorktreeMode::None);
        shared.id = Some("w1".to_owned());
        app.data.repo_sessions[0].worktree = Some(shared);
        app.data.repo_sessions[0].launch_worktree_root = Some("/wt".to_owned());
        handle_browse(&mut app, &text("m"));
        assert_eq!(app.messages.status_message, None);
        assert_eq!(app.mode, Mode::ConfirmMerge);
        assert_eq!(
            app.merge.flow.as_ref().map(|flow| flow.source_root.as_str()),
            Some("/wt")
        );
    }

    #[test]
    fn restart_refuses_a_deleted_worktree() {
        local(async {
            let (mut app, _rx) = with_sessions(1);
            let _daemon = Daemon::connect(&mut app);
            let mut deleted = worktree("/wt");
            deleted.deleted_at = Some("2026-01-02T00:00:00.000Z".to_owned());
            app.data.repo_sessions[0].worktree = Some(deleted);
            // Running: s does nothing.
            handle_browse(&mut app, &text("s"));
            assert_eq!(app.messages.error, None);
            // It exits while selected: the list it was in is settled, so its row stays until you move off it.
            crate::app::effects::sync_selection(&mut app);
            app.data.repo_sessions[0].status = SessionStatus::Exited;
            handle_browse(&mut app, &text("s"));
            assert_eq!(
                app.messages.error.as_deref(),
                Some("cannot restart session because its worktree was deleted")
            );
            assert!(!app.messages.busy);
        });
    }

    #[test]
    fn enter_opens_the_tab_or_says_why_not() {
        let (mut app, _rx) = with_sessions(1);
        // It exits while selected: the list it was in is settled, so its row stays until you move off it.
        crate::app::effects::sync_selection(&mut app);
        app.data.repo_sessions[0].status = SessionStatus::Exited;
        let enter = named(Key {
            return_: true,
            ..Key::NONE
        });
        handle_browse(&mut app, &enter);
        assert_eq!(
            app.messages.status_message.as_deref(),
            Some("The agent is not running: s resumes it, S starts it fresh")
        );
        app.set_active_tab(RightPaneTab::Dev);
        handle_browse(&mut app, &enter);
        assert_eq!(app.messages.error.as_deref(), Some("Dev is not running: D starts it"));
        app.set_active_tab(RightPaneTab::Git);
        handle_browse(&mut app, &text("o"));
        assert_eq!(
            app.messages.error.as_deref(),
            Some("Git tab is still loading; wait for it to appear before attaching")
        );
        app.set_active_tab(RightPaneTab::Terminal);
        handle_browse(&mut app, &enter);
        assert_eq!(
            app.messages.error.as_deref(),
            Some("Terminal tab is still loading; wait for it to appear before attaching")
        );
        app.data.repo_sessions[0].requested_worktree_mode = Some(WorktreeMode::New);
        let reason = no_workspace_reason(&app.data.repo_sessions[0]);
        handle_browse(&mut app, &enter);
        assert_eq!(app.messages.error, Some(format!("Terminal is unavailable: {reason}")));
        app.data.repo_sessions[0].requested_worktree_mode = None;
        app.panes.terminal.session_id = Some("s0".to_owned());
        app.panes.terminal.live = true;
        handle_browse(&mut app, &enter);
        assert!(matches!(
            UiModel::exit(&mut app),
            Some(UiExitResult::Attach {
                target: AttachTarget::Terminal,
                ..
            })
        ));
        // Other keys open nothing.
        open_selected(&mut app, &text("z"));
        assert_eq!(UiModel::exit(&mut app), None);
    }

    #[test]
    fn enter_on_a_running_agent_attaches_to_it() {
        let (mut app, _rx) = with_sessions(1);
        app.data.repo_sessions[0].agent_status = Some(AgentActivityStatus::Active);
        handle_browse(
            &mut app,
            &named(Key {
                return_: true,
                ..Key::NONE
            }),
        );
        assert_eq!(
            UiModel::exit(&mut app),
            Some(UiExitResult::Attach {
                session_id: "s0".to_owned(),
                target: AttachTarget::Agent,
                title: Some("Session 0".to_owned()),
                cwd: Some("/repo".to_owned()),
                program: Some(ProgramKey::Claude),
                process: None,
                shell: None,
                shell_label: None,
                status_title: Some("Session 0".to_owned()),
            })
        );
    }

    #[test]
    fn archiving_reports_where_the_session_went() {
        local(async {
            let (mut app, mut rx) = with_sessions(1);
            let mut daemon = Daemon::connect(&mut app);
            handle_browse(&mut app, &text("A"));
            let request = daemon.next().await;
            assert_eq!(request["type"], "archive-session");
            assert_eq!(request["sessionId"], "s0");
            assert_eq!(request["archived"], true);
            let mut archived = app.data.repo_sessions[0].clone();
            archived.archived_at = Some("2026-01-02T00:00:00.000Z".to_owned());
            daemon.ok(&request, json_of(&archived)).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(
                app.messages.status_message.as_deref(),
                Some("Archived Session 0 · hidden here, f A shows archived sessions")
            );
            // Backspace on an exited session archives it too.
            // It exits while selected: the list it was in is settled, so its row stays until you move off it.
            crate::app::effects::sync_selection(&mut app);
            app.data.repo_sessions[0].status = SessionStatus::Exited;
            handle_browse(
                &mut app,
                &named(Key {
                    backspace: true,
                    ..Key::NONE
                }),
            );
            let request = daemon.next().await;
            assert_eq!(request["type"], "archive-session");
            daemon.fail(&request, "no such session").await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.messages.error.as_deref(), Some("no such session"));
            app.browse.session_filter = SessionFilter::All;
            app.data.repo_sessions[0].status = SessionStatus::Running;
            app.data.repo_sessions[0].archived_at = Some("2026-01-02T00:00:00.000Z".to_owned());
            handle_browse(&mut app, &text("A"));
            let request = daemon.next().await;
            assert_eq!(request["archived"], false);
            daemon.ok(&request, json_of(&archived)).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.messages.status_message.as_deref(), Some("Unarchived Session 0"));
            // It exits while selected: the list it was in is settled, so its row stays until you move off it.
            crate::app::effects::sync_selection(&mut app);
            app.data.repo_sessions[0].status = SessionStatus::Exited;
            app.data.repo_sessions[0].archived_at = None;
            handle_browse(
                &mut app,
                &named(Key {
                    delete: true,
                    ..Key::NONE
                }),
            );
            let request = daemon.next().await;
            daemon.ok(&request, json_of(&archived)).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.messages.status_message.as_deref(), Some("Archived Session 0"));
        });
    }

    #[test]
    fn u_toggles_an_ended_reply_unread_and_read() {
        local(async {
            let (mut app, mut rx) = with_sessions(1);
            let mut daemon = Daemon::connect(&mut app);
            // Nothing ended yet: nothing to mark, and nothing is sent.
            handle_browse(&mut app, &text("u"));
            assert_eq!(
                app.messages.status_message.as_deref(),
                Some("No reply to mark unread: its agent has not finished a turn")
            );
            let mut session = app.data.repo_sessions[0].clone();
            session.attention = Some(SessionAttention {
                state: AttentionState::ResponseEnded,
                event: "Stop".to_owned(),
                at: "2026-01-02T00:00:00.000Z".to_owned(),
                reason: None,
                carried: None,
                extra: IndexMap::new(),
            });
            session.reply_read_at = Some("2026-01-02T00:05:00.000Z".to_owned());
            app.data.repo_sessions[0] = session.clone();
            handle_browse(&mut app, &text("u"));
            let request = daemon.next().await;
            assert_eq!(request["type"], "set-reply-read");
            assert_eq!(request["read"], false);
            session.reply_read_at = None;
            daemon.ok(&request, json_of(&session)).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.messages.status_message.as_deref(), Some("Marked unread: Session 0"));
            assert!(session_has_unread_reply(&app.sessions()[0]));
            handle_browse(&mut app, &text("u"));
            let request = daemon.next().await;
            assert_eq!(request["read"], true);
            session.reply_read_at = Some("2026-01-02T00:06:00.000Z".to_owned());
            daemon.ok(&request, json_of(&session)).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.messages.status_message.as_deref(), Some("Marked read: Session 0"));
            assert!(!session_has_unread_reply(&app.sessions()[0]));
        });
    }

    fn family(app: &mut App) {
        app.data.repo_sessions = vec![
            session("p", "P", SessionStatus::Running),
            sub_session("a", "p", SessionStatus::Running, false),
            sub_session("b", "p", SessionStatus::Exited, true),
            sub_session("c", "a", SessionStatus::Running, false),
        ];
        app.data.sessions_loaded = true;
        app.set_selected_id(Some("p".to_owned()));
    }

    #[test]
    fn y_marks_the_sub_sessions_done_after_their_parent() {
        local(async {
            let (mut app, mut rx) = app(AppProps::default());
            family(&mut app);
            let mut daemon = Daemon::connect(&mut app);
            handle_browse(&mut app, &text(" "));
            let request = daemon.next().await;
            let mut done = app.data.repo_sessions[0].clone();
            done.done_at = Some("2026-11-27T00:00:00.000Z".to_owned());
            daemon.ok(&request, json_of(&done)).await;
            apply(&mut app, &mut rx).await;
            // b is done already: the offer counts the two that are not, a grandchild included.
            assert_eq!(status(&app), "Marked done: P · y marks its 2 sub-sessions done too");
            // The question waits for an answer: no timer hides it.
            crate::app::effects::run_effects(&mut app);
            assert!(app.messages.status_timer.is_none());
            handle_browse(&mut app, &text("y"));
            for id in ["a", "c"] {
                let mut request = daemon.next().await;
                // The effects started watching the selected session's preview.
                while request["type"] == "watch-preview" {
                    request = daemon.next().await;
                }
                assert_eq!(request["type"], "set-session-done");
                assert_eq!(request["sessionId"], id);
                assert_eq!(request["done"], true);
                let mut record = app.sessions().into_iter().find(|session| session.id == id).unwrap();
                record.done_at = Some("2026-11-27T00:00:00.000Z".to_owned());
                daemon.ok(&request, json_of(&record)).await;
            }
            apply(&mut app, &mut rx).await;
            assert_eq!(status(&app), "Marked 2 sub-sessions done");
            assert!(app.sessions().iter().all(|session| session.done_at.is_some()));
        });
    }

    #[test]
    fn another_key_lets_the_offer_go() {
        local(async {
            let (mut app, mut rx) = app(AppProps::default());
            family(&mut app);
            let mut daemon = Daemon::connect(&mut app);
            handle_browse(&mut app, &text(" "));
            let request = daemon.next().await;
            daemon.ok(&request, json_of(&app.data.repo_sessions[0].clone())).await;
            apply(&mut app, &mut rx).await;
            assert!(app.browse.cascade.is_some());
            handle_browse(&mut app, &text("j"));
            assert!(app.browse.cascade.is_none());
            // The offer's line goes with it, and y now does nothing: the next request is the space that follows.
            assert_eq!(app.messages.status_message, None);
            handle_browse(&mut app, &text("y"));
            handle_browse(&mut app, &text("k"));
            handle_browse(&mut app, &text(" "));
            assert_eq!(daemon.next().await["sessionId"], "p");
        });
    }

    #[test]
    fn y_archives_the_sub_sessions_too_and_counts_failures() {
        local(async {
            let (mut app, mut rx) = app(AppProps::default());
            family(&mut app);
            let mut daemon = Daemon::connect(&mut app);
            handle_browse(&mut app, &text("A"));
            let request = daemon.next().await;
            let mut archived = app.data.repo_sessions[0].clone();
            archived.archived_at = Some("2026-11-27T00:00:00.000Z".to_owned());
            daemon.ok(&request, json_of(&archived)).await;
            apply(&mut app, &mut rx).await;
            // y works wherever the selection is (an archived parent may have left the list).
            app.set_selected_id(Some("b".to_owned()));
            assert_eq!(status(&app), "Archived P · y archives its 3 sub-sessions too");
            handle_browse(&mut app, &text("y"));
            let mut sent = Vec::new();
            for _ in 0..3 {
                let request = daemon.next().await;
                assert_eq!(request["type"], "archive-session");
                sent.push(request["sessionId"].as_str().unwrap().to_owned());
                if request["sessionId"] == "c" {
                    daemon.fail(&request, "no such session").await;
                } else {
                    daemon.ok(&request, json_of(&archived)).await;
                }
            }
            sent.sort();
            assert_eq!(sent, ["a", "b", "c"]);
            apply(&mut app, &mut rx).await;
            assert_eq!(
                app.messages.error.as_deref(),
                Some("Archived 2 of 3 sub-sessions: no such session")
            );
        });
    }

    #[test]
    fn marking_an_interrupted_session_done_says_it_leaves_the_active_view() {
        local(async {
            let (mut app, mut rx) = with_sessions(1);
            app.data.repo_sessions[0].status = SessionStatus::Exited;
            app.data.repo_sessions[0].exit_reason = Some(deckhand_protocol::data::ExitReason::Interrupted);
            let mut daemon = Daemon::connect(&mut app);
            crate::app::effects::sync_selection(&mut app);
            assert_eq!(ids(&app), ["s0"]);
            handle_browse(&mut app, &text(" "));
            let request = daemon.next().await;
            let mut done = app.data.repo_sessions[0].clone();
            done.done_at = Some("2026-01-02T00:00:00.000Z".to_owned());
            daemon.ok(&request, json_of(&done)).await;
            apply(&mut app, &mut rx).await;
            // Exited and done: its work is over, but the row stays until you move off it.
            assert_eq!(
                app.messages.status_message.as_deref(),
                Some("Marked done: Session 0 · it leaves this view when you move off it (f d lists it)")
            );
            assert_eq!(ids(&app), ["s0"]);
        });
    }

    #[test]
    fn space_toggles_done_and_says_so() {
        local(async {
            let (mut app, mut rx) = with_sessions(1);
            let mut daemon = Daemon::connect(&mut app);
            crate::app::effects::sync_selection(&mut app);
            handle_browse(&mut app, &text(" "));
            let request = daemon.next().await;
            assert_eq!(request["type"], "set-session-done");
            assert_eq!(request["done"], true);
            let mut done = app.data.repo_sessions[0].clone();
            done.done_at = Some("2026-01-02T00:00:00.000Z".to_owned());
            daemon.ok(&request, json_of(&done)).await;
            apply(&mut app, &mut rx).await;
            // Still running, it stays in the active view (done counts once it exits).
            assert_eq!(app.messages.status_message.as_deref(), Some("Marked done: Session 0"));
            assert_eq!(ids(&app), ["s0"]);
            assert!(app.data.repo_sessions[0].done_at.is_some());
            handle_browse(&mut app, &text(" "));
            let request = daemon.next().await;
            assert_eq!(request["done"], false);
            done.done_at = None;
            daemon.ok(&request, json_of(&done)).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(
                app.messages.status_message.as_deref(),
                Some("No longer done: Session 0")
            );
        });
    }

    #[test]
    fn moves_show_at_once_and_are_written_once_you_stop() {
        local(async {
            let (mut app, mut rx) = with_sessions(3);
            let mut daemon = Daemon::connect(&mut app);
            // Two moves down: shown at once, nothing written yet.
            handle_browse(&mut app, &text("J"));
            handle_browse(&mut app, &text("J"));
            assert_eq!(ids(&app), ["s1", "s2", "s0"]);
            assert!(!app.messages.busy);
            // At the end: nothing more.
            handle_browse(&mut app, &text("J"));
            assert_eq!(ids(&app), ["s1", "s2", "s0"]);
            // The daemon's records keep the old order meanwhile; the move stays on screen.
            app.upsert(session("s0", "Session 0", SessionStatus::Running));
            assert_eq!(ids(&app), ["s1", "s2", "s0"]);

            // One write, once the moves stop: after the sibling now above it.
            apply(&mut app, &mut rx).await;
            let request = daemon.next().await;
            assert_eq!(request["type"], "reorder-session");
            assert_eq!((&request["sessionId"], &request["after"]), (&json!("s0"), &json!("s2")));
            assert!(request.get("before").is_none());
            let mut written = session("s0", "Session 0", SessionStatus::Running);
            written.sidebar_order = Some(JsNumber(1.0));
            daemon.ok(&request, json!([json_of(&written)])).await;
            apply(&mut app, &mut rx).await;
            assert!(app.reorder.orders.is_empty() && app.reorder.saved.is_empty());
            assert_eq!(ids(&app), ["s1", "s2", "s0"]);

            // A failed write puts the daemon's order back.
            handle_browse(&mut app, &text("K"));
            assert_eq!(ids(&app), ["s1", "s0", "s2"]);
            apply(&mut app, &mut rx).await;
            let request = daemon.next().await;
            assert_eq!((&request["after"], &request["before"]), (&json!("s1"), &Value::Null));
            daemon.fail(&request, "cannot move").await;
            apply(&mut app, &mut rx).await;
            assert_eq!(
                app.messages.error.as_deref(),
                Some("Could not save the new order: cannot move")
            );
            assert_eq!(ids(&app), ["s1", "s2", "s0"]);

            // Moving another session writes the first move at once.
            handle_browse(&mut app, &text("K"));
            app.set_selected_id(Some("s1".to_owned()));
            handle_browse(&mut app, &text("J"));
            let request = daemon.next().await;
            assert_eq!((&request["sessionId"], &request["after"]), (&json!("s0"), &json!("s1")));
        });
    }

    #[test]
    fn in_the_state_view_a_move_stays_in_its_section() {
        local(async {
            let (mut app, _rx) = with_sessions(3);
            let _daemon = Daemon::connect(&mut app);
            for session in &mut app.data.repo_sessions[..2] {
                session.agent_status = Some(AgentActivityStatus::Active);
            }
            app.data.repo_sessions[2].status = SessionStatus::Exited;
            app.browse.session_filter = SessionFilter::All;
            app.browse.session_view = SessionView::State;
            app.set_selected_id(Some("s1".to_owned()));
            // s1 is the last working session: the exited s2 below it is in another section.
            handle_browse(&mut app, &text("J"));
            assert!(app.reorder.orders.is_empty());
            handle_browse(&mut app, &text("K"));
            assert_eq!(ids(&app), ["s1", "s0", "s2"]);
        });
    }

    #[test]
    fn in_the_state_view_a_section_listed_by_time_is_not_reordered() {
        local(async {
            let (mut app, _rx) = with_sessions(2);
            let _daemon = Daemon::connect(&mut app);
            app.data.repo_sessions[0].agent_status_updated_at = Some("2026-10-01T00:00:00.000Z".to_owned());
            app.data.repo_sessions[1].agent_status_updated_at = Some("2026-10-02T00:00:00.000Z".to_owned());
            app.browse.session_view = SessionView::State;
            // Idle lists the session that went idle last first; the list view keeps your order.
            assert_eq!(ids(&app), ["s1", "s0"]);
            app.set_selected_id(Some("s1".to_owned()));
            handle_browse(&mut app, &text("J"));
            assert!(app.reorder.orders.is_empty(), "your order is left alone");
            assert!(app.reorder.moving.is_none());
            assert_eq!(
                app.messages.status_message.as_deref(),
                Some("Idle is ordered by time, the latest first")
            );
            app.browse.session_view = SessionView::Order;
            assert_eq!(ids(&app), ["s0", "s1"]);
        });
    }

    #[test]
    fn quitting_writes_a_move_first_and_waits_for_it() {
        local(async {
            let (mut app, mut rx) = with_sessions(2);
            let mut daemon = Daemon::connect(&mut app);
            handle_browse(&mut app, &text("J"));
            app.quit();
            let request = daemon.next().await;
            assert_eq!((&request["sessionId"], &request["after"]), (&json!("s0"), &json!("s1")));
            assert_eq!(UiModel::exit(&mut app), None, "the exit waits for the write");
            daemon.ok(&request, json!([])).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(UiModel::exit(&mut app), Some(UiExitResult::Quit));
        });
    }

    #[test]
    fn refresh_and_restart_go_to_the_daemon() {
        local(async {
            let (mut app, mut rx) = with_sessions(2);
            let mut daemon = Daemon::connect(&mut app);
            handle_browse(&mut app, &text("R"));
            let request = daemon.next().await;
            assert_eq!(request["type"], "subscribe");
            assert_eq!(request["repoRoot"], "/repo");
            let fresh = session("s9", "Fresh", SessionStatus::Running);
            daemon.ok(&request, json!([json_of(&fresh)])).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.data.repo_sessions.len(), 1);
            // The messages are listed again with the sessions.
            let request = daemon.next().await;
            assert_eq!(request["type"], "list-messages");
            assert_eq!(request["repoRoot"], "/repo");
            daemon.ok(&request, json!([])).await;
            apply(&mut app, &mut rx).await;

            let mut exited = session("s9", "Fresh", SessionStatus::Exited);
            app.data.repo_sessions = vec![exited.clone()];
            // The exited view lists it.
            app.browse.session_filter = SessionFilter::Exited;
            app.set_selected_id(Some("s9".to_owned()));
            // S asks first; a second S restarts it fresh.
            handle_browse(&mut app, &text("S"));
            assert_eq!(
                app.messages.status_message.as_deref(),
                Some("S again starts a fresh conversation; this one can't be resumed from Deckhand afterwards")
            );
            handle_browse(&mut app, &text("S"));
            let request = daemon.next().await;
            assert_eq!(request["type"], "restart");
            assert_eq!(request["mode"], "fresh");
            assert_eq!(request["cols"], app.layout().preview_cols);
            exited.id = "s10".to_owned();
            exited.status = SessionStatus::Running;
            daemon.ok(&request, json_of(&exited)).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.browse.selected_id.as_deref(), Some("s10"));
            assert_eq!(app.data.repo_sessions.len(), 2);
            assert!(!app.messages.busy);
        });
    }

    #[test]
    fn owed_setup_is_reviewed_before_a_restart() {
        local(async {
            let (mut app, mut rx) = with_sessions(1);
            let mut daemon = Daemon::connect(&mut app);
            // It exits while selected: the list it was in is settled, so its row stays until you move off it.
            crate::app::effects::sync_selection(&mut app);
            app.data.repo_sessions[0].status = SessionStatus::Exited;
            app.data.repo_sessions[0].setup = Some(
                serde_json::from_value(json!({"command": "npm i", "state": "failed", "output": ""}))
                    .unwrap_or_else(|error| panic!("{error}")),
            );
            handle_browse(&mut app, &text("s"));
            let request = daemon.next().await;
            assert_eq!(request["type"], "project-info");
            let project = json!({
                "root": "/repo", "trustRoot": "/repo", "path": "/repo/deckhand.json",
                "config": {"setupCommand": "npm i"}, "exists": true, "fingerprint": "fp1",
                "trusted": false, "needsReview": true, "effective": {}
            });
            daemon.ok(&request, project).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.mode, Mode::ReviewProject);
            let review = app.review.review.clone().unwrap_or_else(|| panic!("a review"));
            assert_eq!(
                review.purpose.as_deref(),
                Some("About to run the repository setupCommand: npm i")
            );
            let labels = review.labels.clone().unwrap_or_default();
            assert_eq!(
                labels.skip.map(|hint| hint.text).as_deref(),
                Some("s retry without the repo's setup")
            );
            // Going on restarts with the reviewed config's fingerprint.
            let resume = review.resume.clone().unwrap_or_else(|| panic!("resume"));
            app.set_mode(Mode::Browse);
            resume(&mut app, Some(review.project.clone()));
            let request = daemon.next().await;
            assert_eq!(request["type"], "restart");
            assert_eq!(request["mode"], "resume");
            assert_eq!(request["projectFingerprint"], "fp1");
        });
    }

    #[test]
    fn upper_d_reviews_then_starts_and_stops_dev() {
        local(async {
            let (mut app, mut rx) = with_sessions(1);
            let mut daemon = Daemon::connect(&mut app);
            let tab_before = app.browse.active_tab;
            assert_ne!(tab_before, RightPaneTab::Dev);
            handle_browse(&mut app, &text("D"));
            let request = daemon.next().await;
            assert_eq!(request["type"], "project-info");
            let project = json!({
                "root": "/repo", "trustRoot": "/repo", "config": {"devCommand": "npm run dev"}, "exists": true,
                "fingerprint": "fp", "trusted": false, "needsReview": true, "effective": {"devCommand": " vite "}
            });
            daemon.ok(&request, project).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.mode, Mode::ReviewProject);
            let review = app.review.review.clone().unwrap_or_else(|| panic!("a review"));
            assert_eq!(
                review.purpose.as_deref(),
                Some(
                    "About to start Dev with the repository devCommand: npm run dev (until trusted, Dev runs the \
                     global vite)"
                )
            );
            let labels = review.labels.clone().unwrap_or_default();
            assert_eq!(
                labels.enter.map(|hint| hint.text).as_deref(),
                Some("enter trust & start")
            );
            assert_eq!(
                labels.skip.map(|hint| hint.text).as_deref(),
                Some("s start vite instead")
            );
            let resume = review.resume.clone().unwrap_or_else(|| panic!("resume"));
            resume(&mut app, Some(review.project.clone()));
            assert_eq!(app.mode, Mode::Browse);
            assert!(app.messages.busy);
            let request = daemon.next().await;
            assert_eq!(request["type"], "start-dev");
            daemon
                .ok(
                    &request,
                    json!({"content": "", "live": true, "command": "npm run dev", "sessionId": "s0"}),
                )
                .await;
            apply(&mut app, &mut rx).await;
            assert!(!app.messages.busy);
            // D starts Dev without leaving the tab you were on; the status says where its output is.
            assert_eq!(app.browse.active_tab, tab_before);
            assert_eq!(app.data.repo_sessions[0].dev_running, Some(true));
            assert_eq!(
                app.messages.status_message.as_deref(),
                Some("Started Dev: npm run dev · d shows it · D stops it")
            );
            // Running: D stops it without a review.
            handle_browse(&mut app, &text("D"));
            let request = daemon.next().await;
            assert_eq!(request["type"], "stop-dev");
            daemon.ok(&request, Value::Null).await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.messages.status_message.as_deref(), Some("Stopped Dev"));
            assert_eq!(app.data.repo_sessions[0].dev_running, Some(false));
            assert!(!app.panes.dev.live);
            assert_eq!(app.panes.dev.session_id.as_deref(), Some("s0"));
            assert_eq!(app.panes.dev.cwd.as_deref(), Some("/repo"));
        });
    }

    #[test]
    fn a_dev_update_newer_than_the_start_reply_is_kept() {
        // A quick command prints and exits before the start reply arrives. The reply is the snapshot from when Dev
        // started, so it must not replace the newer output with an empty, live pane.
        local(async {
            let (mut app, mut rx) = with_sessions(1);
            let mut daemon = Daemon::connect(&mut app);
            handle_browse(&mut app, &text("D"));
            let request = daemon.next().await;
            assert_eq!(request["type"], "project-info");
            let project = json!({
                "root": "/repo", "trustRoot": "/repo", "config": {"devCommand": "echo hi"}, "exists": true,
                "fingerprint": "fp", "trusted": true, "needsReview": false, "effective": {"devCommand": "echo hi"}
            });
            daemon.ok(&request, project).await;
            apply(&mut app, &mut rx).await;
            let request = daemon.next().await;
            assert_eq!(request["type"], "start-dev");
            let exited = json!({"content": "hi", "live": false, "command": "echo hi", "sessionId": "s0"});
            crate::app::effects::apply_dev_update(
                &mut app,
                serde_json::from_value(exited).unwrap_or_else(|error| panic!("{error}")),
            );
            daemon
                .ok(
                    &request,
                    json!({"content": "", "live": true, "command": "echo hi", "sessionId": "s0"}),
                )
                .await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.panes.dev.content, "hi");
            assert!(!app.panes.dev.live);
            assert_eq!(app.data.repo_sessions[0].dev_running, Some(false));
        });
    }

    #[test]
    fn x_on_a_starting_session_cancels_it() {
        local(async {
            let (mut app, mut rx) = with_sessions(1);
            let mut daemon = Daemon::connect(&mut app);
            app.data.repo_sessions[0].status = SessionStatus::Starting;
            handle_browse(&mut app, &text("X"));
            let request = daemon.next().await;
            assert_eq!(request["type"], "cancel-start");
            daemon.fail(&request, "already started").await;
            apply(&mut app, &mut rx).await;
            assert_eq!(app.messages.error.as_deref(), Some("already started"));
        });
    }
}
