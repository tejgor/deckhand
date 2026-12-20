//! The folder dialog of All projects (`a`): open a folder Deckhand has no sessions in, or make a new one.
//!
//! One field takes part of a name (matched against the folders opened before and the repositories near your projects) or
//! a path from `/` or `~` (its folders are listed, `tab` completes). Under the list it says what `enter` does with the
//! selected row, as [`check_folder`] finds it. Making a folder takes `enter` twice; nothing else here writes.
//!
//! A part of the All projects screen, as its search is, not a mode of its own: every key is text while it is open
//! (`App::typing_in_field`), so `J`/`K` never scroll it.

use std::collections::HashSet;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use deckhand_core::display::{HINT_SEPARATOR, HintPart, compact_path, fit_hint, strip_terminal_controls};
use deckhand_core::jsstr::path;
use deckhand_core::key::Input;
use deckhand_core::search::Terms;
use deckhand_protocol::data::UiExitResult;
use deckhand_sys::folders::{FolderTarget, check_folder, child_folders, create_project, known_folders, typed_path};

use crate::app::modes::projects::{close, remember, same_path};
use crate::app::modes::{create, typing_moves};
use crate::app::state::App;
use crate::panes::sidebar::visible_range;
use crate::press_again::PressAgain;
use crate::primitives::{
    Border, DialogRows, DialogView, Row, Seg, TextStyle, Wrap, dialog_width, dim_area, draw_dialog, row_width,
    space_between, truncate, truncate_row, wrap_text,
};
use crate::theme::THEME;

/// The most folders shown at once.
const LIST_ROWS: usize = 8;
/// The longest text, in characters.
const TEXT_MAX: usize = 1024;

/// The open dialog.
#[derive(Debug, Default)]
pub struct FolderDialog {
    pub text: String,
    /// The folders suggested by name, once found.
    known: Option<Vec<String>>,
    /// The folder listed for a typed path (and whether its hidden ones are), and its folders' names.
    listed: Option<((String, bool), Vec<String>)>,
    listing: Option<(String, bool)>,
    index: usize,
    /// What the selected row's folder is, for the path it was asked for.
    target: Option<(String, FolderTarget)>,
    checking: Option<String>,
    /// `enter` came before the answer: it acts when that arrives.
    entered: bool,
    /// A new folder without a Git repository (`ctrl+g`).
    without_git: bool,
    confirm: PressAgain<(String, bool)>,
    creating: bool,
    error: Option<String>,
}

/// One row: a folder, or one that would be made.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FolderRow {
    path: String,
    /// Offered from a name that no folder has: made beside the open project.
    new: bool,
}

/// `a`: opens the dialog and looks for folders to suggest.
pub fn open(app: &mut App) {
    app.projects.folder = Some(FolderDialog::default());
    if !app.props.suggest_folders {
        return;
    }
    let mut projects = vec![app.props.repo_root.clone()];
    for item in app.projects.sessions.values() {
        if item.project.missing != Some(true) && !projects.contains(&item.project.root) {
            projects.push(item.project.root.clone());
        }
    }
    drop(app.dispatch().spawn(known_folders(projects), |app: &mut App, known| {
        if let Some(dialog) = app.projects.folder.as_mut() {
            dialog.known = Some(known);
        }
    }));
}

/// The open project's main checkout.
fn here_root(app: &App) -> String {
    let here = path::resolve(&app.props.repo_root);
    app.projects
        .sessions
        .values()
        .find(|item| path::resolve(&item.session.repo_root) == here)
        .map_or_else(|| app.props.repo_root.clone(), |item| item.project.root.clone())
}

/// The folders with a session that is not archived: each project's main checkout and the checkouts they started in.
fn folders_with_sessions(app: &App) -> HashSet<String> {
    let roots: HashSet<&str> = app
        .projects
        .sessions
        .values()
        .filter(|item| item.session.archived_at.as_deref().is_none_or(str::is_empty))
        .flat_map(|item| [item.project.root.as_str(), item.session.repo_root.as_str()])
        .collect();
    roots.into_iter().map(path::resolve).collect()
}

/// The folder a typed path lists and the start of a name in it: `~/dev/ap` is `~/dev` and `ap`.
fn listing_of(text: &str) -> Option<(String, String)> {
    let typed = typed_path(text)?;
    let text = text.trim();
    if text.ends_with('/') || text == "~" || typed == "/" {
        return Some((typed, String::new()));
    }
    Some((path::dirname(&typed), path::basename(&typed)))
}

/// A name a new folder can have.
fn is_folder_name(text: &str) -> bool {
    !text.is_empty() && !text.contains('/') && !text.starts_with(['.', '~', '-'])
}

fn rows(app: &App) -> Vec<FolderRow> {
    let Some(dialog) = app.projects.folder.as_ref() else {
        return Vec::new();
    };
    let row = |path: String| FolderRow { path, new: false };
    if let (Some(typed), Some((folder, start))) = (typed_path(&dialog.text), listing_of(&dialog.text)) {
        // The path as typed, then what it could go on to.
        let mut rows = vec![row(typed.clone())];
        if let Some(((listed, _), names)) = &dialog.listed
            && *listed == folder
        {
            let start = start.to_lowercase();
            rows.extend(
                names
                    .iter()
                    .filter(|name| name.to_lowercase().starts_with(&start))
                    .map(|name| row(path::join(&[&folder, name])))
                    .filter(|row| row.path != typed),
            );
        }
        return rows;
    }
    let name = dialog.text.trim();
    let known = dialog.known.as_deref().unwrap_or_default();
    if name.is_empty() {
        // What is not a row of the list behind it.
        let mut listed = folders_with_sessions(app);
        listed.insert(path::resolve(&app.props.repo_root));
        return known
            .iter()
            .filter(|folder| !listed.contains(&path::resolve(folder)))
            .map(|folder| row(folder.clone()))
            .collect();
    }
    let terms = Terms::new(name);
    let lowered = name.to_lowercase();
    let mut found: Vec<(usize, &String)> = known
        .iter()
        .filter(|folder| terms.matches(&[&compact_path(folder, usize::MAX)]))
        .map(|folder| {
            let base = path::basename(folder).to_lowercase();
            let rank = if base == lowered {
                0
            } else if base.starts_with(&lowered) {
                1
            } else if terms.matches(&[&base]) {
                2
            } else {
                3
            };
            (rank, folder)
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    let mut rows: Vec<FolderRow> = found.into_iter().map(|(_, folder)| row(folder.clone())).collect();
    if is_folder_name(name) {
        let new = path::join(&[&path::dirname(&here_root(app)), name]);
        if !rows.iter().any(|row| row.path == new) {
            rows.push(FolderRow { path: new, new: true });
        }
    }
    rows
}

fn selected(app: &App) -> Option<FolderRow> {
    let index = app.projects.folder.as_ref()?.index;
    let mut rows = rows(app);
    let last = rows.len().checked_sub(1)?;
    Some(rows.swap_remove(index.min(last)))
}

/// Asks about the selected row's folder and lists the typed one, when they changed (after every update).
pub fn sync(app: &mut App) {
    let wanted = selected(app).map(|row| row.path);
    let dispatch = app.dispatch().clone();
    let Some(dialog) = app.projects.folder.as_mut().filter(|dialog| !dialog.creating) else {
        return;
    };
    if dialog.checking != wanted {
        dialog.checking.clone_from(&wanted);
        if let Some(folder) = wanted {
            let asked = folder.clone();
            let check = async move { check_folder(&asked).await };
            drop(dispatch.spawn(check, move |app: &mut App, target| {
                let Some(dialog) = app.projects.folder.as_mut() else {
                    return;
                };
                if dialog.checking.as_deref() != Some(folder.as_str()) {
                    return;
                }
                dialog.target = Some((folder, target));
                if std::mem::take(&mut dialog.entered) {
                    enter(app);
                }
            }));
        }
    }
    let Some(dialog) = app.projects.folder.as_mut() else {
        return;
    };
    let listing = listing_of(&dialog.text).map(|(folder, start)| (folder, start.starts_with('.')));
    if dialog.listing != listing {
        dialog.listing.clone_from(&listing);
        if let Some(listing) = listing {
            let names = child_folders(listing.0.clone(), listing.1);
            drop(dispatch.spawn(names, move |app: &mut App, names| {
                if let Some(dialog) = app.projects.folder.as_mut()
                    && dialog.listing.as_ref() == Some(&listing)
                {
                    dialog.listed = Some((listing, names));
                }
            }));
        }
    }
}

/// The dialog's keys.
pub fn handle_key(app: &mut App, input: &Input) {
    let key = &input.key;
    let count = rows(app).len();
    let completed = if key.tab { completion(app) } else { None };
    let Some(dialog) = app.projects.folder.as_mut().filter(|dialog| !dialog.creating) else {
        return;
    };
    if key.return_ {
        enter(app);
        return;
    }
    dialog.entered = false;
    dialog.confirm.clear();
    if key.escape {
        app.projects.folder = None;
        return;
    }
    let (up, down) = typing_moves(input);
    if up || down {
        let last = count.saturating_sub(1);
        dialog.index = if up {
            dialog.index.min(last).saturating_sub(1)
        } else {
            (dialog.index + 1).min(last)
        };
        dialog.error = None;
        return;
    }
    if key.ctrl && input.input == "g" {
        dialog.without_git = !dialog.without_git;
        return;
    }
    let before = dialog.text.clone();
    if key.tab {
        if let Some(text) = completed {
            dialog.text = text;
        }
    } else if key.ctrl && input.input == "u" {
        dialog.text.clear();
    } else if key.backspace || key.delete {
        dialog.text.pop();
    } else if !key.ctrl && !key.meta {
        let typed: String = strip_terminal_controls(&input.input)
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if dialog.text.chars().count() + typed.chars().count() <= TEXT_MAX {
            dialog.text.push_str(&typed);
        }
    }
    if dialog.text != before {
        dialog.index = 0;
        dialog.error = None;
    }
}

/// `tab`: the selected folder's path, or for a path as typed the first folder it could go on to, ready to go deeper.
fn completion(app: &App) -> Option<String> {
    let dialog = app.projects.folder.as_ref()?;
    let rows = rows(app);
    let at = dialog.index.min(rows.len().checked_sub(1)?);
    let row = if at == 0 && typed_path(&dialog.text).is_some() && !dialog.text.trim().ends_with('/') {
        rows.get(1).or_else(|| {
            let exists = matches!(&dialog.target, Some((path, FolderTarget::Open { .. })) if *path == rows[0].path);
            rows.first().filter(|_| exists)
        })?
    } else if at == 0 && typed_path(&dialog.text).is_some() {
        rows.get(1)?
    } else {
        &rows[at]
    };
    Some(format!(
        "{}/",
        compact_path(&row.path, usize::MAX).trim_end_matches('/')
    ))
}

/// `enter`: opens the selected folder, or makes it when pressed twice.
fn enter(app: &mut App) {
    let Some(row) = selected(app) else { return };
    let Some(dialog) = app.projects.folder.as_mut() else {
        return;
    };
    let target = dialog
        .target
        .as_ref()
        .filter(|(path, _)| *path == row.path)
        .map(|(_, target)| target.clone());
    let armed = dialog.confirm.take();
    match target {
        None => dialog.entered = true,
        Some(FolderTarget::Refused(why)) => dialog.error = Some(why),
        Some(FolderTarget::Open { root, .. }) => {
            let new_session = !folders_with_sessions(app).contains(&path::resolve(&root));
            go(app, root, new_session);
        }
        Some(FolderTarget::Create { inside }) => {
            let repository = inside.is_some() || !dialog.without_git;
            let wanted = (row.path.clone(), repository);
            if armed.as_ref() == Some(&wanted) {
                make(app, row.path, repository);
            } else {
                dialog.confirm.arm(wanted);
                let shown = compact_path(&row.path, usize::MAX);
                app.set_status(Some(format!("enter again makes the folder {shown}")));
            }
        }
    }
}

fn make(app: &mut App, folder: String, repository: bool) {
    if let Some(dialog) = app.projects.folder.as_mut() {
        dialog.creating = true;
        dialog.error = None;
    }
    app.set_status(None);
    let path = folder.clone();
    let work = async move { create_project(&path, repository).await };
    drop(app.dispatch().spawn(work, move |app: &mut App, made| {
        let problem = match made {
            Ok(None) => {
                go(app, folder, true);
                return;
            }
            Ok(Some(why)) => {
                format!(
                    "Made {}, but Git made no first commit: {why}. New worktrees need one; enter opens the folder anyway.",
                    path::basename(&folder)
                )
            }
            Err(error) => error.to_string(),
        };
        if let Some(dialog) = app.projects.folder.as_mut() {
            dialog.creating = false;
            dialog.error = Some(problem);
            // What is there now.
            dialog.checking = None;
            dialog.target = None;
            dialog.listing = None;
        }
    }));
}

/// Deckhand goes on in the project at `root`, with the new-session form open when `new_session`.
pub fn go(app: &mut App, root: String, new_session: bool) {
    if same_path(&root, &app.props.repo_root) {
        close(app);
        if new_session {
            create::open_new_session(app, false);
        }
        return;
    }
    remember(app);
    app.exit_with(UiExitResult::OpenProject {
        root,
        session_id: None,
        new_session,
    });
}

/// What `enter` does with the selected folder.
fn outcome(dialog: &FolderDialog, row: &FolderRow) -> String {
    let Some((_, target)) = dialog.target.as_ref().filter(|(path, _)| *path == row.path) else {
        return String::new();
    };
    let short = |path: &str| compact_path(path, usize::MAX);
    match target {
        FolderTarget::Open { root, plain: false } if *root == row.path => "Opens this repository".to_owned(),
        FolderTarget::Open { root, plain: false } => format!("Opens the repository it is in: {}", short(root)),
        FolderTarget::Open { .. } => "Opens this folder (not a Git repository)".to_owned(),
        FolderTarget::Create { inside: Some(outer) } => format!(
            "Makes this folder with its own Git repository, inside the repository {}",
            short(outer)
        ),
        FolderTarget::Create { .. } if dialog.without_git => "Makes this folder, without Git".to_owned(),
        FolderTarget::Create { .. } => "Makes this folder with a Git repository (and an empty first commit)".to_owned(),
        FolderTarget::Refused(why) => why.clone(),
    }
}

fn dialog_rows(app: &App, dialog: &FolderDialog, list_rows: usize, width: u16) -> DialogRows {
    let width = usize::from(width).saturating_sub(4).max(1);
    let muted = TextStyle::fg(THEME.muted);
    let line = |text: &str, style: TextStyle| vec![Seg::new(truncate(text, width, Wrap::TruncateEnd), style)];
    let rows = rows(app);
    let at = dialog.index.min(rows.len().saturating_sub(1));
    let mut body: Vec<Row> = visible_range(rows.len(), at, list_rows)
        .map(|index| {
            let row = &rows[index];
            let on = index == at;
            let name = if row.new {
                format!("+ {}", path::basename(&row.path))
            } else {
                path::basename(&row.path)
            };
            let left = [
                Seg::new(if on { "› " } else { "  " }, TextStyle::fg(THEME.active).bold(true)),
                Seg::new(name, TextStyle::fg(THEME.accent_soft).bold(on)),
            ];
            let room = width.saturating_sub(row_width(&left) + 2);
            let right = [Seg::new(format!("  {}", compact_path(&row.path, room)), muted)];
            truncate_row(&space_between(&left, &right, width), width, Wrap::TruncateEnd)
        })
        .collect();
    if rows.is_empty() {
        let text = match (&dialog.known, dialog.text.trim().is_empty()) {
            (None, _) => "Looking for folders…",
            (_, true) => "Type a folder's name, or a path from ~ or /",
            _ => "Nothing matches",
        };
        body.push(line(text, muted));
    }
    // Always as tall, so the dialog does not jump while you type.
    body.resize(list_rows, Vec::new());

    let mut footer = vec![Vec::new()];
    let row = rows.get(at);
    if let Some(error) = &dialog.error {
        footer.extend(
            wrap_text(&error.replace('\n', " "), width)
                .into_iter()
                .take(4)
                .map(|text| line(&text, TextStyle::fg(THEME.error))),
        );
    } else if dialog.creating {
        footer.push(line("Making it…", TextStyle::fg(THEME.warn)));
    } else {
        footer.push(line(
            &row.map(|row| outcome(dialog, row)).unwrap_or_default(),
            TextStyle::default(),
        ));
    }
    let target = dialog
        .target
        .as_ref()
        .filter(|(path, _)| row.is_some_and(|row| row.path == *path));
    let creates = matches!(target, Some((_, FolderTarget::Create { .. })));
    let git_choice = matches!(target, Some((_, FolderTarget::Create { inside: None })));
    let part = |text: &str, drop: Option<i32>| HintPart {
        text: text.to_owned(),
        short: None,
        drop,
    };
    let mut hint = vec![part(if creates { "enter twice make it" } else { "enter open" }, None)];
    if git_choice {
        hint.push(part(
            if dialog.without_git {
                "ctrl+g with Git"
            } else {
                "ctrl+g without Git"
            },
            Some(1),
        ));
    }
    hint.extend([part("tab complete", Some(2)), part("esc cancel", None)]);
    footer.push(Vec::new());
    footer.push(line(&fit_hint(&hint, width, HINT_SEPARATOR), TextStyle::fg(THEME.hint)));
    DialogRows {
        header: vec![
            line("Open a folder", TextStyle::fg(THEME.accent).bold(true)),
            Vec::new(),
            truncate_row(
                &[Seg::new(format!("{}▏", dialog.text), TextStyle::fg(THEME.active))],
                width,
                Wrap::TruncateStart,
            ),
            Vec::new(),
        ],
        body,
        footer,
    }
}

/// The dialog over the right pane, which stays in sight behind it.
pub fn render(app: &App, buf: &mut Buffer, area: Rect) {
    let Some(dialog) = app.projects.folder.as_ref() else {
        return;
    };
    dim_area(buf, area);
    let list_rows = LIST_ROWS.min(usize::from(area.height).saturating_sub(14)).max(1);
    let build = |width| dialog_rows(app, dialog, list_rows, width);
    let view = DialogView {
        floor_width: dialog_width(area),
        ..DialogView::default()
    };
    draw_dialog(buf, area, &Border::round(THEME.border_active), &build, view);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use deckhand_core::key::Key;
    use deckhand_protocol::data::{ProjectRecord, ProjectSession, SessionStatus};
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;
    use crate::app::effects::run_effects;
    use crate::app::event_loop::Update;
    use crate::app::modes::browse::handle_browse;
    use crate::app::modes::browse::tests::{apply, local, named, text};
    use crate::app::state::{AppProps, Mode};
    use crate::app::test_support::{app, session};

    type Updates = UnboundedReceiver<Update<App>>;

    /// The dialog open over an app whose project is `<root>/app`, with `<root>/harbour` beside it.
    fn opened(root: &str) -> (App, Updates) {
        for folder in ["app", "harbour"] {
            std::fs::create_dir(format!("{root}/{folder}")).unwrap();
        }
        let (mut app, rx) = app(AppProps::default());
        app.props.repo_root = format!("{root}/app");
        handle_browse(&mut app, &text("L"));
        crate::app::modes::projects::handle_projects(&mut app, &text("a"));
        assert!(app.mode == Mode::Projects && app.typing_in_field());
        app.projects.folder.as_mut().unwrap().known = Some(vec![format!("{root}/harbour"), format!("{root}/app")]);
        (app, rx)
    }

    fn temp() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().to_string_lossy().into_owned();
        (dir, root)
    }

    fn press(app: &mut App, input: &Input) {
        app.handle_input(input);
        run_effects(app);
    }

    async fn until(app: &mut App, rx: &mut Updates, done: impl Fn(&App) -> bool) {
        tokio::time::timeout(Duration::from_secs(20), async {
            while !done(app) {
                apply(app, rx).await;
                run_effects(app);
            }
        })
        .await
        .unwrap_or_else(|_| panic!("never: {:?}", app.projects.folder));
    }

    fn key(set: impl FnOnce(&mut Key)) -> Input {
        let mut key = Key::NONE;
        set(&mut key);
        named(key)
    }

    fn paths(app: &App) -> Vec<String> {
        rows(app).into_iter().map(|row| row.path).collect()
    }

    #[test]
    fn a_name_finds_known_folders_and_offers_a_new_one_beside_the_project() {
        let (_dir, root) = temp();
        local(async {
            let (mut app, _rx) = opened(&root);
            assert_eq!(paths(&app), [format!("{root}/harbour")], "not the project that is open");
            press(&mut app, &text("har"));
            assert_eq!(paths(&app), [format!("{root}/harbour"), format!("{root}/har")]);
            assert!(rows(&app)[1].new);
            // Letters that are keys elsewhere are text here.
            press(&mut app, &text("JKq?"));
            assert_eq!(app.projects.folder.as_ref().unwrap().text, "harJKq?");
            press(&mut app, &key(|key| key.escape = true));
            assert!(
                app.projects.folder.is_none() && app.mode == Mode::Projects,
                "esc closes only the dialog"
            );
        });
    }

    #[test]
    fn a_path_lists_its_folders_and_tab_completes() {
        let (_dir, root) = temp();
        local(async {
            let (mut app, mut rx) = opened(&root);
            press(&mut app, &text(&format!("{root}/HA")));
            until(&mut app, &mut rx, |app| rows(app).len() == 2).await;
            assert_eq!(paths(&app)[1], format!("{root}/harbour"), "whatever its case");
            press(&mut app, &key(|key| key.tab = true));
            let typed = app.projects.folder.as_ref().unwrap().text.clone();
            assert_eq!(typed_path(&typed), Some(format!("{root}/harbour")));
            assert!(typed.ends_with('/'));
        });
    }

    #[test]
    fn enter_opens_a_folder_even_before_it_was_looked_at() {
        let (_dir, root) = temp();
        local(async {
            let (mut app, mut rx) = opened(&root);
            press(&mut app, &text("harbour"));
            press(&mut app, &key(|key| key.return_ = true));
            until(&mut app, &mut rx, |app| app.connection.exit.is_some()).await;
            assert_eq!(
                app.connection.exit,
                Some(UiExitResult::OpenProject {
                    root: format!("{root}/harbour"),
                    session_id: None,
                    new_session: true,
                })
            );
        });
    }

    #[test]
    fn a_new_folder_is_made_on_the_second_enter_only() {
        let (_dir, root) = temp();
        local(async {
            let (mut app, mut rx) = opened(&root);
            let enter = key(|key| key.return_ = true);
            let ready = |app: &App| {
                app.projects
                    .folder
                    .as_ref()
                    .is_some_and(|dialog| dialog.target.is_some())
            };
            press(&mut app, &text(&format!("{root}/fresh")));
            until(&mut app, &mut rx, ready).await;
            press(
                &mut app,
                &Input::key(
                    "g",
                    Key {
                        ctrl: true,
                        ..Key::NONE
                    },
                ),
            );
            press(&mut app, &enter);
            assert!(
                app.messages
                    .status_message
                    .as_deref()
                    .unwrap()
                    .contains("enter again makes")
            );
            // Another key lets it go: the next enter asks again.
            press(&mut app, &text("er"));
            until(&mut app, &mut rx, |app| {
                app.projects
                    .folder
                    .as_ref()
                    .unwrap()
                    .target
                    .as_ref()
                    .is_some_and(|(path, _)| path.ends_with("fresher"))
            })
            .await;
            press(&mut app, &enter);
            assert!(
                !std::path::Path::new(&format!("{root}/fresher")).exists(),
                "asked, not made"
            );
            press(&mut app, &enter);
            until(&mut app, &mut rx, |app| app.connection.exit.is_some()).await;
            assert!(std::path::Path::new(&format!("{root}/fresher")).is_dir());
            assert!(
                !std::path::Path::new(&format!("{root}/fresher/.git")).exists(),
                "ctrl+g: without Git"
            );
            assert!(!std::path::Path::new(&format!("{root}/fresh")).exists());
        });
    }

    #[test]
    fn a_pasted_path_is_typed_whatever_line_break_ends_it() {
        let (_dir, root) = temp();
        local(async {
            let (mut app, _rx) = opened(&root);
            press(&mut app, &text(&format!("{root}/harbour\r\n")));
            let dialog = app.projects.folder.as_ref().unwrap();
            assert_eq!(dialog.text, format!("{root}/harbour"));
            assert!(
                !dialog.entered && app.connection.exit.is_none(),
                "the break is not enter"
            );
        });
    }

    #[test]
    fn checkouts_with_sessions_are_not_suggested_among_many() {
        let (_dir, root) = temp();
        local(async {
            let (mut app, _rx) = opened(&root);
            // 500 sessions started in 10 worktrees of one project, and 100 folders opened before, those among them.
            for index in 0..500 {
                let mut session = session(&format!("s{index}"), "S", SessionStatus::Exited);
                session.repo_root = format!("/wt/{}", index % 10);
                let project = ProjectRecord {
                    key: "key".into(),
                    root: "/dev/main".into(),
                    missing: None,
                };
                let item = ProjectSession {
                    project,
                    session: session.into(),
                };
                app.projects.sessions.insert(format!("s{index}"), item);
            }
            app.projects.loaded = true;
            let mut known: Vec<String> = (0..100).map(|index| format!("/wt/{index}")).collect();
            known.push("/dev/main".into());
            app.projects.folder.as_mut().unwrap().known = Some(known);
            assert_eq!(paths(&app).len(), 90);
            assert!(!paths(&app).contains(&"/wt/3".into()) && !paths(&app).contains(&"/dev/main".into()));
            let area = Rect::new(0, 0, 130, 33);
            for _ in 0..50 {
                render(&app, &mut Buffer::empty(area), area);
            }
        });
    }

    #[test]
    fn what_cannot_be_opened_or_made_says_why() {
        let (_dir, root) = temp();
        local(async {
            let (mut app, mut rx) = opened(&root);
            press(&mut app, &text(&format!("{root}/typo/new")));
            press(&mut app, &key(|key| key.return_ = true));
            until(&mut app, &mut rx, |app| {
                app.projects.folder.as_ref().unwrap().error.is_some()
            })
            .await;
            assert!(
                app.projects
                    .folder
                    .as_ref()
                    .unwrap()
                    .error
                    .as_ref()
                    .unwrap()
                    .contains("doesn't exist")
            );
            let mut buf = Buffer::empty(Rect::new(0, 0, 130, 33));
            crate::app::modes::projects::render(&app, &mut buf, Rect::new(0, 0, 130, 33));
            // Wherever the message wraps.
            let packed = |text: &str| text.replace([' ', '│'], "");
            let screen = packed(&buf.content().iter().map(|cell| cell.symbol()).collect::<String>());
            for shown in [
                "Open a folder",
                "doesn't exist, so nothing can be made in it",
                "esc cancel",
            ] {
                assert!(screen.contains(&packed(shown)), "{shown} in {screen}");
            }
            assert!(app.connection.exit.is_none());
        });
    }
}
