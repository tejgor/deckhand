//! Pure layout of the session sidebar (rendered by the sidebar pane): rows, header and the selected session's
//! details. Widths are TS `.length` (UTF-16 units). Times are milliseconds since the epoch.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_with::skip_serializing_none;

use crate::agent_versions::{InstalledVersions, session_outdated};
use crate::display::{
    Color, THEME, display_session_title, program_glyph, program_name, projected_parents, status_color, status_glyph,
    truncate, wrap_words,
};
use crate::jsstr::{date, js_len, js_pad_end, js_pad_start, js_slice, js_trim, path};
use crate::messages_model::{MESSAGE_MARKER, MessagesBrief, brief_text, held_reason_text};
use crate::notes::{checklist_counts, fit_first};
use crate::session_features::{
    SESSION_FILTERS, SessionFilter, SessionFilterCounts, filter_session_list, session_blocked, session_filter_key,
    session_has_unread_reply, session_is_active,
};
use crate::session_order::{
    SessionLike, count_hidden_session_descendants, count_session_descendants, session_depth, session_descendants,
    session_has_children,
};
use crate::session_sections::{SessionSection, in_section, session_section};
use crate::task_list::LineCount;
use crate::workspace::workspace_key;
use deckhand_protocol::data::{
    AgentActivityStatus, AttentionReasonKind, AttentionState, Carried, ExitReason, SessionRecord, SessionRole,
    SessionStatus, SessionWorktreeMode, SubSessionKind,
};

/// TS: sidebarModel.ts RowRole (what a row segment is; the sidebar pane maps roles to colors).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum RowRole {
    #[serde(rename = "cursor")]
    Cursor,
    #[serde(rename = "gutter")]
    Gutter,
    #[serde(rename = "number")]
    Number,
    #[serde(rename = "tree")]
    Tree,
    #[serde(rename = "status")]
    Status,
    #[serde(rename = "title")]
    Title,
    #[serde(rename = "gap")]
    Gap,
    #[serde(rename = "dev")]
    Dev,
    /// Not in the TS: `▶` on the other rows that share the workspace whose Dev runs (muted).
    #[serde(rename = "dev-shared")]
    DevShared,
    #[serde(rename = "archived")]
    Archived,
    #[serde(rename = "cleanup")]
    Cleanup,
    #[serde(rename = "merged")]
    Merged,
    #[serde(rename = "done")]
    Done,
    #[serde(rename = "count")]
    Count,
    /// Not in the TS: `▾` / `▸` on a row with sub-sessions (expanded / collapsed, `c`) with how many of them it hides
    /// (`▸3`, `▾1`, `▾`): after the title, so every row's status glyph and title start in the same column. Never
    /// dropped for room. (It took the place of the `+N` count.)
    #[serde(rename = "fold")]
    Fold,
    /// Not in the TS: `2/3 in` on a worktree's row: how many of the worktrees stacked directly on it are merged into
    /// it, of how many (muted, like the count).
    #[serde(rename = "integrated")]
    Integrated,
    #[serde(rename = "outdated")]
    Outdated,
    #[serde(rename = "agent")]
    Agent,
    /// Not in the TS: ` · parent title` after a sub-session listed apart from its parent (muted, cut first).
    #[serde(rename = "parent")]
    Parent,
    /// Not in the TS: ` ◎` right after an orchestrator's title (styled as the title; never dropped, the title is cut
    /// first).
    #[serde(rename = "role")]
    Role,
    /// Not in the TS: `✉N`: N messages from other sessions (or you) wait to be typed into it
    /// ([`crate::messages_model`]).
    #[serde(rename = "messages")]
    Messages,
}

/// TS: sidebarModel.ts RowPart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RowPart {
    pub text: String,
    pub role: RowRole,
}

/// TS: sidebarModel.ts SidebarRow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SidebarRow {
    pub id: String,
    pub parts: Vec<RowPart>,
    pub selected: bool,
    /// Archived rows outside the archived view.
    pub dimmed: bool,
    /// Marked done (D) and not dimmed: its title is muted, its markers stay readable.
    pub done: bool,
    /// Not in the TS: an unread reply, not selected or dimmed: its title is bold until you attach.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    /// statusColor of the session (status glyph, tree glyphs and title).
    pub color: Color,
}

/// TS: sidebarModel.ts GUTTER_MARKER.
pub const GUTTER_MARKER: &str = "╎";

/// TS: sidebarModel.ts DONE_MARKER.
pub const DONE_MARKER: &str = "☑";

/// TS: sidebarModel.ts OUTDATED_MARKER.
pub const OUTDATED_MARKER: &str = "↑";

/// Not in the TS: the orchestrator's marker, right after its row's title and on its details lines.
pub const ORCHESTRATOR_MARKER: &str = "◎";

/// TS: sidebarModel.ts MIN_TITLE (title columns below which suffix markers are dropped).
pub const MIN_TITLE: usize = 4;

/// TS: sidebarModel.ts DROP_ORDER (suffix markers dropped first to last; the agent stays). Not in the TS: `2/3 in`
/// goes early, being the widest marker and spelled out again in the details. `✉N` (messages waiting) outlasts `✓` and
/// `☑`: it is about to change what the agent does, while those are settled and repeated in the details.
pub const DROP_ORDER: [RowRole; 10] = [
    RowRole::DevShared,
    RowRole::Integrated,
    RowRole::Outdated,
    RowRole::Count,
    RowRole::Merged,
    RowRole::Done,
    RowRole::Messages,
    RowRole::Archived,
    RowRole::Cleanup,
    RowRole::Dev,
];

/// TS: sidebarModel.ts SidebarRowsInput.
#[derive(Clone, Copy)]
pub struct SidebarRowsInput<'a> {
    /// The rows on screen, in order.
    pub rows: &'a [&'a SessionRecord],
    pub all_sessions: &'a [&'a SessionRecord],
    /// Row number of `rows[0]` (positions in the whole list, as the numeric jump keys use).
    pub first_number: usize,
    /// Digits of the largest number in the list.
    pub number_width: usize,
    pub selected_id: Option<&'a str>,
    /// Row width, the cursor column included.
    pub width: usize,
    pub spinner_frame: &'a str,
    pub filter: SessionFilter,
    pub collapsed_session_ids: Option<&'a HashSet<String>>,
    pub hidden_session_ids: Option<&'a HashSet<String>>,
    /// Installed agent versions: a running session launched with an older one gets ↑.
    pub installed_versions: Option<&'a InstalledVersions>,
    /// Not in the TS: `▶` on every row whose workspace's Dev runs, muted after the first (the TS marks the first
    /// only, which is easy to miss with many sessions in one checkout), and next to the agent glyph.
    pub shared_dev: bool,
    /// Not in the TS: the state view's rows ([`crate::session_sections`]): a sub-session is indented under its parent
    /// when both are in the same section, and otherwise under the line naming its parent ([`section_parents`]).
    pub sectioned: bool,
    /// Not in the TS: outside the state view, a sub-session listed apart from its parent names it after its title
    /// (` · parent`).
    pub parent_names: bool,
    /// Not in the TS: how many messages are held for each session, by ID ([`crate::messages_model::held_counts`]):
    /// `✉N` on its row.
    pub held_messages: Option<&'a HashMap<String, usize>>,
}

/// UTF-16 length as a JS number (widths here go negative).
fn jlen(text: &str) -> i64 {
    i64::try_from(js_len(text)).unwrap_or(i64::MAX)
}

fn jnum(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// `truncate(text, width)` with a JS width (zero or less: nothing).
fn cut(text: &str, width: i64) -> String {
    usize::try_from(width).map_or_else(|_| String::new(), |width| truncate(text, width))
}

/// A JS-truthy optional string (set and not empty).
fn truthy(value: Option<&String>) -> bool {
    value.is_some_and(|text| !text.is_empty())
}

fn is_merged(session: &SessionRecord) -> bool {
    truthy(
        session
            .worktree
            .as_ref()
            .and_then(|worktree| worktree.merged_at.as_ref()),
    ) || truthy(session.merged_at.as_ref())
}

/// The session's `worktree.id`, when truthy.
fn worktree_id(session: &SessionRecord) -> Option<&str> {
    session
        .worktree
        .as_ref()
        .and_then(|worktree| worktree.id.as_deref())
        .filter(|id| !id.is_empty())
}

/// Not in the TS: for each worktree others are stacked on, how many of the worktrees directly on it are merged (into
/// it), of how many. Sessions sharing a worktree count it once. A worktree deleted without being merged no longer
/// counts; one merged and then deleted (cleaned up) stays in. A worktree moved up when this one was merged or deleted
/// targets another, so it drops out by itself.
fn stacked_counts<'a, I>(sessions: I) -> HashMap<&'a str, (usize, usize)>
where
    I: IntoIterator<Item = &'a SessionRecord>,
{
    let mut children: HashMap<&str, HashMap<&str, bool>> = HashMap::new();
    for session in sessions {
        let (Some(worktree), Some(id)) = (session.worktree.as_ref(), worktree_id(session)) else {
            continue;
        };
        let Some(target) = worktree
            .target_worktree_id
            .as_deref()
            .filter(|target| !target.is_empty() && *target != id)
        else {
            continue;
        };
        let merged = truthy(worktree.merged_at.as_ref());
        if truthy(worktree.deleted_at.as_ref()) && !merged {
            continue;
        }
        *children.entry(target).or_default().entry(id).or_default() |= merged;
    }
    children
        .into_iter()
        .map(|(target, children)| {
            let merged = children.values().filter(|merged| **merged).count();
            (target, (merged, children.len()))
        })
        .collect()
}

/// A worktree others can be stacked on: linked (not the main checkout) and not deleted.
fn stackable(session: &SessionRecord) -> bool {
    session
        .worktree
        .as_ref()
        .is_some_and(|worktree| worktree.is_main != Some(true) && !truthy(worktree.deleted_at.as_ref()))
}

/// Not in the TS: `(merged, total)` of the worktrees stacked directly on the session's worktree (the row's `2/3 in`),
/// or None when none is.
pub fn stacked_children_in<S: SessionLike>(session: &SessionRecord, all_sessions: &[S]) -> Option<(usize, usize)> {
    let id = worktree_id(session).filter(|_| stackable(session))?;
    stacked_counts(all_sessions.iter().map(SessionLike::session))
        .get(id)
        .copied()
}

/// Not in the TS: the session whose row shows each stacked-on worktree's `2/3 in`: the first of `listed` in that
/// worktree without a listed ancestor in it, so a parent and its sub-sessions in its worktree do not all repeat it.
fn integration_rows<'a>(
    listed: &[&'a SessionRecord],
    all_sessions: &[&SessionRecord],
    counts: &HashMap<&str, (usize, usize)>,
) -> HashMap<&'a str, &'a str> {
    let listed_ids: HashSet<&str> = listed.iter().map(|session| session.id.as_str()).collect();
    let mut rows = HashMap::new();
    for &session in listed {
        let Some(id) = worktree_id(session).filter(|id| counts.contains_key(id) && !rows.contains_key(id)) else {
            continue;
        };
        if !stackable(session) {
            continue;
        }
        let mut seen: HashSet<&str> = HashSet::from([session.id.as_str()]);
        let mut current = session;
        let mut under_one = false;
        while let Some(parent) = parent_of(current, all_sessions).filter(|parent| seen.insert(parent.id.as_str())) {
            if listed_ids.contains(parent.id.as_str()) && worktree_id(parent) == Some(id) {
                under_one = true;
                break;
            }
            current = parent;
        }
        if !under_one {
            rows.insert(id, session.id.as_str());
        }
    }
    rows
}

/// The parent of a sub-session, when it is among `sessions`.
fn parent_of<'a>(session: &SessionRecord, sessions: &[&'a SessionRecord]) -> Option<&'a SessionRecord> {
    let parent = session.parent_session_id.as_deref().filter(|id| !id.is_empty())?;
    sessions.iter().copied().find(|candidate| candidate.id == parent)
}

/// Columns of indent before a row's ↳ ⑂: for each ancestor `listed` shows, its status glyph and its own ↳ ⑂ (a
/// top-level session has no ↳ ⑂), so a sub-session's marker starts under its parent's title at every depth (the ▾ ▸
/// follow the title, not in front of it). `apart` (the state view's row under a line naming its parent) adds one
/// step.
fn tree_indent(session: &SessionRecord, listed: &[&SessionRecord], apart: bool) -> usize {
    let mut indent = if apart { 2 } else { 0 };
    let mut seen: HashSet<&str> = HashSet::from([session.id.as_str()]);
    let mut current = session;
    while let Some(parent) = parent_of(current, listed).filter(|parent| seen.insert(parent.id.as_str())) {
        // Its status glyph, then its own ↳ ⑂.
        let kind = if parent.sub_session_kind.is_some() { 2 } else { 0 };
        indent += 2 + kind;
        current = parent;
    }
    indent
}

/// The sessions `filter` lists (as ▾ ▸ and +N count them, whatever the search), and in the state view each section's.
fn listed_sessions<'a>(
    all_sessions: &[&'a SessionRecord],
    filter: SessionFilter,
    sectioned: bool,
    shown: &HashSet<&str>,
) -> (Vec<&'a SessionRecord>, HashMap<SessionSection, Vec<&'a SessionRecord>>) {
    // Not in the TS: rows shown although the filter does not list them (`shown`: the selected one, kept until you move
    // off it; in the active view, what a search found in finished trees) are listed too, so they keep their place in
    // the tree.
    let filtered: HashSet<&str> = filter_session_list(all_sessions, filter, "", None)
        .into_iter()
        .map(|session| session.id.as_str())
        .collect();
    let listed: Vec<&SessionRecord> = all_sessions
        .iter()
        .copied()
        .filter(|session| filtered.contains(session.id.as_str()) || shown.contains(session.id.as_str()))
        .collect();
    let sections = if sectioned {
        SessionSection::ALL
            .into_iter()
            .map(|section| (section, in_section(&listed, section).into_iter().copied().collect()))
            .collect()
    } else {
        HashMap::new()
    };
    (listed, sections)
}

/// Not in the TS: the parent a session sits under in the state view when its section lists it apart from that parent
/// (the parent is in another section, or not listed): the parent of its topmost ancestor in `section`.
fn section_parent<'a, 'b>(
    session: &'b SessionRecord,
    section: &[&'b SessionRecord],
    all_sessions: &[&'a SessionRecord],
) -> Option<&'a SessionRecord> {
    let mut top = session;
    let mut seen: HashSet<&str> = HashSet::from([session.id.as_str()]);
    while let Some(parent) = parent_of(top, section).filter(|parent| seen.insert(parent.id.as_str())) {
        top = parent;
    }
    parent_of(top, all_sessions)
}

/// Not in the TS: for each of `rows` in the state view, the parent it sits under when its section lists it apart from
/// that parent. The sidebar heads each run of them with a line naming the parent, and indents them under it.
pub fn section_parents<'a>(
    rows: &[&SessionRecord],
    all_sessions: &[&'a SessionRecord],
    filter: SessionFilter,
) -> Vec<Option<&'a SessionRecord>> {
    let (listed, sections) = listed_sessions(all_sessions, filter, true, &HashSet::new());
    rows.iter()
        .map(|session| {
            let section = sections.get(&session_section(session)).unwrap_or(&listed);
            section_parent(session, section, all_sessions)
        })
        .collect()
}

/// TS: sidebarModel.ts rowDimmed (archived rows, except in the archived view, which lists nothing else).
pub fn row_dimmed(session: &SessionRecord, filter: SessionFilter) -> bool {
    filter != SessionFilter::Archived && truthy(session.archived_at.as_ref())
}

/// The installed version of the session's agent (`installedVersions[session.program]`).
fn installed_for<'a>(installed_versions: Option<&'a InstalledVersions>, session: &SessionRecord) -> Option<&'a str> {
    installed_versions
        .and_then(|versions| versions.get(&session.program))
        .map(String::as_str)
}

fn part(text: impl Into<String>, role: RowRole) -> RowPart {
    RowPart {
        text: text.into(),
        role,
    }
}

fn parts_width(parts: &[RowPart]) -> i64 {
    parts.iter().map(|part| jlen(&part.text)).sum()
}

/// TS: sidebarModel.ts sidebarRows.
pub fn sidebar_rows(input: &SidebarRowsInput<'_>) -> Vec<SidebarRow> {
    let empty = HashSet::new();
    let collapsed_ids = input.collapsed_session_ids.unwrap_or(&empty);
    let hidden_ids = input.hidden_session_ids.unwrap_or(&empty);
    let width = jnum(input.width);
    // `new Map(rows.map(...))`: the last row with an id wins.
    let mut keys: HashMap<&str, Option<String>> = HashMap::new();
    for session in input.rows {
        keys.insert(session.id.as_str(), workspace_key(session));
    }
    let key_of = |id: &str| keys.get(id).cloned().flatten();
    let selected_key = input
        .selected_id
        .filter(|selected| input.rows.iter().any(|session| session.id == *selected))
        .and_then(key_of);
    // Dev belongs to the workspace: ▶ on its first row on screen (and, with `shared_dev`, muted on the others).
    let mut dev_shown: HashSet<String> = HashSet::new();
    // ▾ ▸ and +N count the sub-sessions this view lists (an archived one is gone from the active view); depth and
    // titles still follow every ancestor.
    // The active view searches every unarchived session: what it shows is what it lists. Elsewhere only the kept row.
    let shown: HashSet<&str> = if input.filter == SessionFilter::Active {
        input.rows.iter().map(|row| row.id.as_str()).collect()
    } else {
        input
            .selected_id
            .filter(|selected| input.rows.iter().any(|row| row.id == *selected))
            .into_iter()
            .collect()
    };
    let (listed, sections) = listed_sessions(input.all_sessions, input.filter, input.sectioned, &shown);
    let all_listed = listed.clone();
    let stacked = stacked_counts(input.all_sessions.iter().copied());
    let integration = integration_rows(&listed, input.all_sessions, &stacked);
    let mut out = Vec::with_capacity(input.rows.len());
    for (index, &session) in input.rows.iter().enumerate() {
        let selected = input.selected_id == Some(session.id.as_str());
        let key = key_of(&session.id);
        let shares_selected = !selected && selected_key.is_some() && key == selected_key;
        // Indented under the parents the view lists (an archived sub-session of a live session is top level there). In
        // the state view, one listed apart from its parent sits one level in, under the line naming the parent.
        let listed = sections.get(&session_section(session)).unwrap_or(&listed);
        let apart = input.sectioned && section_parent(session, listed, input.all_sessions).is_some();
        let depth = session_depth(session, listed) + usize::from(apart);
        let has_children = session_has_children(&session.id, listed);
        let collapsed = collapsed_ids.contains(&session.id);
        let child_count = if collapsed && has_children {
            count_session_descendants(&session.id, listed)
        } else {
            count_hidden_session_descendants(&session.id, listed, hidden_ids)
        };
        let mut dev = None;
        if session.dev_running == Some(true) {
            let first = key.as_ref().is_none_or(|key| !dev_shown.contains(key));
            if let Some(key) = &key {
                dev_shown.insert(key.clone());
            }
            dev = if first {
                Some(RowRole::Dev)
            } else {
                input.shared_dev.then_some(RowRole::DevShared)
            };
        }
        let marks = match session.sub_session_kind {
            Some(SubSessionKind::Forked) => "⑂ ",
            Some(SubSessionKind::Clean) => "↳ ",
            None => "",
        }
        .to_owned();
        let mut prefix = vec![
            if selected {
                part("›", RowRole::Cursor)
            } else if shares_selected {
                part(GUTTER_MARKER, RowRole::Gutter)
            } else {
                part(" ", RowRole::Cursor)
            },
            part(
                format!(
                    " {} ",
                    js_pad_start(&(input.first_number + index).to_string(), input.number_width, " ")
                ),
                RowRole::Number,
            ),
        ];
        prefix.push(part(
            format!("{} ", status_glyph(session, input.spinner_frame)),
            RowRole::Status,
        ));
        // Each level's full step while the title keeps its few columns; never less than two columns a level up to four,
        // which rows always had (on a very narrow row that indent wins over the title and is cut with the row).
        let full_title = display_session_title(session, input.all_sessions);
        let min_title = jnum(MIN_TITLE).min(jlen(&full_title));
        // Not in the TS: an orchestrator's ◎ follows its title, so its title starts where any top-level title does.
        let role_part = (session.role == Some(SessionRole::Orchestrator))
            .then(|| part(format!(" {ORCHESTRATOR_MARKER}"), RowRole::Role));
        let role_width = role_part.as_ref().map_or(0, |part| jlen(&part.text));
        // Not in the TS: the ▾ ▸ after the title, with its gap: never dropped, so the indent leaves room for it.
        // Not in the TS: ▸ ▾ and how many sub-sessions it hides, as one token after the title (`▸3`, `▾1`, `▾`).
        let fold = has_children.then(|| {
            let glyph = if collapsed { "▸" } else { "▾" };
            if child_count > 0 {
                format!("{glyph}{child_count}")
            } else {
                glyph.to_owned()
            }
        });
        // The glyph is never dropped, so the indent leaves room for it (and its gap); its count may give way below.
        let fold_width = if has_children { 2 } else { 0 };
        let room = width
            - parts_width(&prefix)
            - jlen(&marks)
            - role_width
            - 1
            - jlen(program_glyph(session.program))
            - fold_width
            - min_title;
        let indent = tree_indent(session, listed, apart).min(usize::try_from(room).unwrap_or(0).max(2 * depth.min(4)));
        let tree = format!("{}{marks}", " ".repeat(indent));
        if !tree.is_empty() {
            prefix.insert(prefix.len() - 1, part(tree, RowRole::Tree));
        }
        let mut suffix = Vec::new();
        if let Some(held) = input
            .held_messages
            .and_then(|held| held.get(&session.id))
            .filter(|held| **held > 0)
        {
            suffix.push(part(format!("{MESSAGE_MARKER}{held}"), RowRole::Messages));
        }
        // The TS puts ▶ first; the port (`shared_dev`) puts it last, beside the agent glyph.
        if let Some(role) = dev.filter(|_| !input.shared_dev) {
            suffix.push(part("▶", role));
        }
        if truthy(session.archived_at.as_ref()) {
            suffix.push(part("▣", RowRole::Archived));
        }
        if truthy(session.cleanup_error.as_ref()) {
            suffix.push(part("!", RowRole::Cleanup));
        }
        if is_merged(session) {
            suffix.push(part("✓", RowRole::Merged));
        }
        if truthy(session.done_at.as_ref()) {
            suffix.push(part(DONE_MARKER, RowRole::Done));
        }
        if let Some((merged, total)) = worktree_id(session)
            .filter(|id| integration.get(id) == Some(&session.id.as_str()))
            .and_then(|id| stacked.get(id))
        {
            suffix.push(part(format!("{merged}/{total} in"), RowRole::Integrated));
        }
        if let Some(fold) = fold {
            suffix.push(part(fold, RowRole::Fold));
        }
        if session_outdated(session, installed_for(input.installed_versions, session)) {
            suffix.push(part(OUTDATED_MARKER, RowRole::Outdated));
        }
        if let Some(role) = dev.filter(|_| input.shared_dev) {
            suffix.push(part("▶", role));
        }
        suffix.push(part(program_glyph(session.program), RowRole::Agent));
        let suffix_width = |suffix: &[RowPart]| parts_width(suffix) + jnum(suffix.len()) - 1;
        // The ◎ goes with the title: it takes its columns before the title does, and is never dropped.
        let prefix_width = parts_width(&prefix) + role_width;
        for role in DROP_ORDER {
            if width - prefix_width - 1 - suffix_width(&suffix) >= min_title {
                break;
            }
            // Not in the TS: the count's turn is the ▸ ▾'s number (`▸3` → `▸`), where the `+N` it replaced went; the
            // glyph itself is never dropped.
            if role == RowRole::Count {
                if let Some(fold) = suffix.iter_mut().find(|part| part.role == RowRole::Fold) {
                    fold.text = fold.text.chars().take(1).collect();
                }
                continue;
            }
            if let Some(at) = suffix.iter().position(|part| part.role == role) {
                suffix.remove(at);
            }
        }
        let title = cut(&full_title, (width - prefix_width - 1 - suffix_width(&suffix)).max(0));
        // Not in the TS: outside the state view (which names it on a line of its own), a sub-session listed apart from
        // its parent (a search, the parent not listed) names it after its own title, in the room the title leaves:
        // the first thing cut. A parent outside this checkout's list, which has no such line, is named from the path
        // the daemon projected, in the state view too.
        let parent_part = (input.parent_names && depth == 0 && title == full_title)
            .then(|| match parent_of(session, input.all_sessions) {
                Some(parent) => (!input.sectioned).then(|| display_session_title(parent, input.all_sessions)),
                None => projected_parents(session),
            })
            .flatten()
            .filter(|parent| !parent.is_empty())
            .and_then(|parent| {
                let room = width - prefix_width - jlen(&title) - suffix_width(&suffix) - 1;
                (room >= 3 + jlen(&parent).min(4))
                    .then(|| part(format!(" · {}", cut(&parent, room - 3)), RowRole::Parent))
            });
        let parent_width = parent_part.as_ref().map_or(0, |part| jlen(&part.text));
        let gap = (width - prefix_width - jlen(&title) - parent_width - suffix_width(&suffix)).max(1);
        let mut parts = prefix;
        parts.push(part(title, RowRole::Title));
        parts.extend(role_part);
        parts.extend(parent_part);
        parts.push(part(" ".repeat(usize::try_from(gap).unwrap_or(1)), RowRole::Gap));
        for (at, item) in suffix.into_iter().enumerate() {
            if at > 0 {
                parts.push(part(" ", RowRole::Gap));
            }
            parts.push(item);
        }
        // Not in the TS: in the active view, the top of a tree listed for its live sub-sessions, its own work over.
        // Not in the TS: in the active view, the top of a tree listed for its live sub-sessions, its own work over (not
        // a finished tree a search found).
        let context = input.filter == SessionFilter::Active
            && !session_is_active(session)
            && session
                .parent_session_id
                .as_deref()
                .is_none_or(|parent| !all_listed.iter().any(|listed| listed.id == parent))
            && session_descendants(&session.id, input.all_sessions)
                .into_iter()
                .any(|below| session_is_active(below));
        let dimmed = !selected && (row_dimmed(session, input.filter) || context);
        out.push(SidebarRow {
            id: session.id.clone(),
            parts: fit_row(parts, width),
            selected,
            dimmed,
            done: !selected && !dimmed && truthy(session.done_at.as_ref()),
            unread: !selected && !dimmed && session_has_unread_reply(session),
            color: status_color(session),
        });
    }
    out
}

/// A part with text (row parts and detail parts are cut the same way).
trait TextPart: Clone {
    fn text(&self) -> &str;
    fn with_text(&self, text: String) -> Self;
}

impl TextPart for RowPart {
    fn text(&self) -> &str {
        &self.text
    }
    fn with_text(&self, text: String) -> Self {
        RowPart { text, role: self.role }
    }
}

impl TextPart for DetailPart {
    fn text(&self) -> &str {
        &self.text
    }
    fn with_text(&self, text: String) -> Self {
        DetailPart { text, ..self.clone() }
    }
}

/// Parts cut to `width` columns in total, in order.
fn cut_parts<T: TextPart>(parts: &[T], width: i64) -> Vec<T> {
    let mut shown = Vec::new();
    let mut room = width.max(0);
    for item in parts {
        if room <= 0 {
            break;
        }
        let text = if jlen(item.text()) > room {
            cut(item.text(), room)
        } else {
            item.text().to_owned()
        };
        room -= jlen(&text);
        if !text.is_empty() {
            shown.push(item.with_text(text));
        }
    }
    shown
}

/// A row exactly `width` columns wide (cutting only bites when the prefix alone is too wide).
fn fit_row(parts: Vec<RowPart>, width: i64) -> Vec<RowPart> {
    let mut shown = cut_parts(&parts, width);
    let room = width - parts_width(&shown);
    if room > 0 {
        shown.push(part(" ".repeat(usize::try_from(room).unwrap_or(0)), RowRole::Gap));
    }
    shown
}

/// TS: sidebarModel.ts SidebarHeader.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SidebarHeader {
    pub title: String,
    /// Filter and/or search with the count, or the plain count in the default view.
    pub label: String,
    /// `! N` when non-archived sessions are blocked on you (asking, failed, rate-limited, exited failed or
    /// interrupted), else empty.
    pub attention: String,
    /// Not in the TS: `◆ N` when other non-archived sessions have an unread reply, else empty (the TS counted them in
    /// `attention`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unread: String,
    /// A non-default filter or a search is active.
    pub highlighted: bool,
}

/// TS: sidebarModel.ts sidebarHeader argument.
#[derive(Clone, Copy)]
pub struct SidebarHeaderInput<'a> {
    pub width: usize,
    pub filter: SessionFilter,
    pub query: &'a str,
    pub shown: usize,
    pub total: usize,
    pub all_sessions: &'a [&'a SessionRecord],
}

/// TS: sidebarModel.ts sidebarHeader: the attention counts win over the label (count over filter/search), which
/// wins over the title.
pub fn sidebar_header(input: &SidebarHeaderInput<'_>) -> SidebarHeader {
    let listed = || {
        input
            .all_sessions
            .iter()
            .filter(|session| !truthy(session.archived_at.as_ref()))
    };
    let blocked = listed().filter(|session| session_blocked(session)).count();
    let unread = listed()
        .filter(|session| !session_blocked(session) && session_has_unread_reply(session))
        .count();
    let counted = |glyph: &str, count: usize| {
        if count > 0 {
            format!("{glyph} {count}")
        } else {
            String::new()
        }
    };
    let (attention, unread) = (counted("!", blocked), counted("◆", unread));
    let search = js_trim(input.query);
    let highlighted = input.filter != SessionFilter::Active || !search.is_empty();
    let tag = [
        if input.filter != SessionFilter::Active {
            input.filter.as_str().to_owned()
        } else {
            String::new()
        },
        if search.is_empty() {
            String::new()
        } else {
            format!("/{search}")
        },
    ]
    .into_iter()
    .filter(|item| !item.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    let count = if highlighted {
        format!("{}/{}", input.shown, input.total)
    } else {
        input.shown.to_string()
    };
    let room = [&attention, &unread]
        .into_iter()
        .filter(|count| !count.is_empty())
        .fold(jnum(input.width), |room, count| room - jlen(count) - 3);
    let mut label = if tag.is_empty() {
        count.clone()
    } else {
        format!("{tag} {count}")
    };
    if jlen(&label) > room {
        // Cut the filter/search, keep the count; below three columns of tag, drop it.
        let tag_room = room - jlen(&count) - 1;
        label = if !tag.is_empty() && tag_room >= 3 {
            format!("{} {count}", cut(&tag, tag_room))
        } else {
            count
        };
    }
    // The title goes first when the label needs its columns.
    let title = if room - jlen(&label) > jlen("Sessions") {
        "Sessions"
    } else {
        ""
    };
    SidebarHeader {
        title: title.to_owned(),
        label,
        attention,
        unread,
        highlighted,
    }
}

/// TS: sidebarModel.ts FilterMenuLine (`› a  active      12`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FilterMenuLine {
    pub filter: SessionFilter,
    pub selected: bool,
    pub cursor: String,
    pub key: String,
    pub label: String,
    pub count: String,
}

/// TS: sidebarModel.ts filterMenuLines (at `width` columns, the session rows' width: the label is cut before the
/// count).
pub fn filter_menu_lines(selected: SessionFilter, counts: &SessionFilterCounts, width: usize) -> Vec<FilterMenuLine> {
    SESSION_FILTERS
        .into_iter()
        .map(|filter| {
            let count = counts.get(filter).to_string();
            // `› a  ` before the label, one column before the count.
            let room = jnum(width) - 5 - jlen(&count) - 1;
            let name = filter.as_str();
            let label = if room >= jlen(name) {
                js_pad_end(name, usize::try_from(room).unwrap_or(0), " ")
            } else {
                cut(name, room.max(0))
            };
            FilterMenuLine {
                filter,
                selected: filter == selected,
                cursor: if filter == selected { "›" } else { " " }.to_owned(),
                key: session_filter_key(filter).to_owned(),
                label,
                count: if room >= 0 { format!(" {count}") } else { String::new() },
            }
        })
        .collect()
}

/// TS: sidebarModel.ts DetailPart.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DetailPart {
    pub text: String,
    pub color: Option<Color>,
    pub dim: Option<bool>,
}

/// TS: sidebarModel.ts DetailLine.
pub type DetailLine = Vec<DetailPart>;

fn detail(text: impl Into<String>, color: Color) -> DetailPart {
    DetailPart {
        text: text.into(),
        color: Some(color),
        dim: None,
    }
}

/// TS: sidebarModel.ts statusWords (the session's state in words, from the same inputs as statusGlyph; an unread reply
/// reads `unread reply`, the TS's `response ended`).
pub fn status_words(session: &SessionRecord) -> &'static str {
    let attention = session.attention.as_ref().map(|attention| attention.state);
    if session.status == SessionStatus::Running {
        match attention {
            Some(AttentionState::NeedsInput) => return "needs input",
            Some(AttentionState::ResponseEnded) if session.reply_read != Some(true) => return "unread reply",
            Some(AttentionState::Failed) => return "failed",
            Some(AttentionState::Limited) => return "rate-limited",
            Some(AttentionState::Working) => return "working",
            _ => {}
        }
    }
    match session.status {
        SessionStatus::Exited => match session.exit_reason {
            Some(ExitReason::Failed) => "exited (failed)",
            Some(ExitReason::Interrupted) => "interrupted",
            _ => "exited",
        },
        SessionStatus::Starting => "starting",
        SessionStatus::Running => match session.agent_status {
            Some(AgentActivityStatus::Active) if attention != Some(AttentionState::ResponseEnded) => "working",
            // Not in the TS: as statusGlyph, a screen changing after a read reply is background work.
            Some(AgentActivityStatus::Active) => "background",
            Some(AgentActivityStatus::Idle) => "idle",
            // Not in the TS (`running`): activity not known yet reads as starting (`still_starting`).
            _ => "starting",
        },
    }
}

/// Not in the TS: the agent is taking its turn, what the sidebar reads as `working` (a running session whose last
/// signal says it works, or whose screen changes without a turn having ended). Waiting for you, an ended turn and
/// background work after a read reply are not. A merge into a worktree waits for its agents to stop working.
pub fn agent_working(session: &SessionRecord) -> bool {
    status_words(session) == "working"
}

/// TS: sidebarModel.ts statusSince (when the state statusWords describes began: the attention signal while running,
/// else the last activity change, set on exit too).
pub fn status_since(session: &SessionRecord) -> Option<&str> {
    if session.status == SessionStatus::Running
        && let Some(attention) = &session.attention
        && attention.state != AttentionState::Unknown
    {
        return Some(&attention.at);
    }
    // Not in the TS: a relaunched session idle as it was before has been idle since then (a restart is not activity).
    if session.status == SessionStatus::Running
        && session.agent_status != Some(AgentActivityStatus::Active)
        && let Some(attention) = session
            .attention
            .as_ref()
            .filter(|attention| attention.carried == Some(Carried::Idle))
    {
        return Some(&attention.at);
    }
    Some(
        session
            .agent_status_updated_at
            .as_deref()
            .unwrap_or(&session.updated_at),
    )
}

const MINUTE: f64 = 60_000.0;
const HOUR: f64 = 60.0 * MINUTE;
const DAY: f64 = 24.0 * HOUR;

/// `String(n)` for the whole numbers `Math.floor` gives (`Infinity` included).
fn js_whole_number(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value == f64::INFINITY {
        "Infinity".to_owned()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".to_owned()
    } else if value.abs() < 1e21 {
        format!("{value:.0}")
    } else {
        // `1e+21` and up: JS writes the exponent form.
        let text = format!("{value:e}");
        text.replacen('e', "e+", 1)
    }
}

/// TS: sidebarModel.ts formatAge (`now`, `12m`, `3h`, `2d`). A JS number: NaN (an unreadable time) is `now`.
pub fn format_age(ms: f64) -> String {
    if ms.is_nan() || ms < MINUTE {
        return "now".to_owned();
    }
    if ms < HOUR {
        return format!("{}m", js_whole_number((ms / MINUTE).floor()));
    }
    if ms < DAY {
        return format!("{}h", js_whole_number((ms / HOUR).floor()));
    }
    format!("{}d", js_whole_number((ms / DAY).floor()))
}

/// TS: sidebarModel.ts msUntilAgeChanges (milliseconds until [`format_age`] changes, so a clock can re-render exactly
/// then).
pub fn ms_until_age_changes(ms: f64) -> f64 {
    if ms.is_nan() || ms < 0.0 {
        return MINUTE;
    }
    let unit = if ms < HOUR {
        MINUTE
    } else if ms < DAY {
        HOUR
    } else {
        DAY
    };
    unit - (ms % unit) + 50.0
}

fn session_branch<'a>(session: &'a SessionRecord, sharing: &[&'a SessionRecord]) -> Option<&'a str> {
    let own = session
        .worktree
        .as_ref()
        .and_then(|worktree| worktree.branch.as_deref())
        .filter(|branch| !branch.is_empty());
    own.or_else(|| {
        sharing
            .iter()
            .find_map(|other| {
                other.worktree.as_ref().filter(|worktree| {
                    worktree.branch.as_deref().is_some_and(|branch| !branch.is_empty())
                        && worktree.is_main != Some(true)
                })
            })
            .and_then(|worktree| worktree.branch.as_deref())
    })
}

/// `☑2d` (`☑` alone within a minute, without a clock or a readable time): the done marker with its age.
fn done_glyph(session: &SessionRecord, now_ms: Option<i64>) -> String {
    let at = session
        .done_at
        .as_deref()
        .filter(|at| !at.is_empty())
        .and_then(date::parse);
    let age = match (now_ms, at) {
        (Some(now), Some(at)) => format_age(now as f64 - at as f64),
        _ => "now".to_owned(),
    };
    if age == "now" {
        DONE_MARKER.to_owned()
    } else {
        format!("{DONE_MARKER}{age}")
    }
}

/// The branch (or place) keeps at least this many columns before markers are dropped.
const MIN_WHERE: i64 = 8;

/// TS: sidebarModel.ts locationText (`width`: TS `Infinity` by default; `now`: for the done marker's age).
///
/// Where the session runs, then its workspace markers as the sidebar's glyphs: `╎N` N other sessions share the
/// worktree, `▶` Dev runs, `✓` merged, `☑2d` done (and when), `▣` archived. A long branch is cut to keep the markers;
/// only below MIN_WHERE columns are markers dropped from the end, ` …` marking that.
pub fn location_text<S: SessionLike>(
    session: &SessionRecord,
    all_sessions: &[S],
    width: Option<usize>,
    now_ms: Option<i64>,
) -> String {
    let width = width.map_or(i64::MAX, jnum);
    let key = workspace_key(session);
    let sharing: Vec<&SessionRecord> = match &key {
        None => Vec::new(),
        Some(key) => all_sessions
            .iter()
            .map(SessionLike::session)
            .filter(|other| other.id != session.id && workspace_key(other).as_ref() == Some(key))
            .collect(),
    };
    let sharers = sharing
        .iter()
        .filter(|other| !truthy(other.archived_at.as_ref()))
        .count();
    let worktree = session.worktree.as_ref();
    let place = if worktree.is_some_and(|worktree| truthy(worktree.deleted_at.as_ref())) {
        "worktree deleted".to_owned()
    } else if let Some(key) = &key {
        let main_checkout = worktree.is_some_and(|worktree| worktree.is_main == Some(true))
            || (!truthy(worktree.and_then(|worktree| worktree.id.as_ref()))
                && worktree.is_none_or(|worktree| worktree.mode == SessionWorktreeMode::None));
        if main_checkout {
            "main checkout".to_owned()
        } else {
            match session_branch(session, &sharing) {
                Some(branch) => format!("⎇ {branch}"),
                None => format!("worktree {}", path::basename(key)),
            }
        }
    } else {
        "preparing worktree".to_owned()
    };
    let markers: Vec<String> = [
        if sharers > 0 {
            format!("{GUTTER_MARKER}{sharers}")
        } else {
            String::new()
        },
        if session.dev_running == Some(true) {
            "▶".to_owned()
        } else {
            String::new()
        },
        if is_merged(session) {
            "✓".to_owned()
        } else {
            String::new()
        },
        if truthy(session.done_at.as_ref()) {
            done_glyph(session, now_ms)
        } else {
            String::new()
        },
        if truthy(session.archived_at.as_ref()) {
            "▣".to_owned()
        } else {
            String::new()
        },
    ]
    .into_iter()
    .filter(|marker| !marker.is_empty())
    .collect();
    for shown in (0..=markers.len()).rev() {
        let cut_markers = shown < markers.len();
        if shown == 0 {
            return if cut_markers && jlen(&place).saturating_add(2) <= width {
                format!("{place} …")
            } else {
                cut(&place, width)
            };
        }
        let mut tail: Vec<&str> = markers[..shown].iter().map(String::as_str).collect();
        if cut_markers {
            tail.push("…");
        }
        let tail = tail.join(" ");
        let room = width.saturating_sub(jlen(&tail)).saturating_sub(1);
        if room >= MIN_WHERE.min(jlen(&place)) {
            return format!("{} {tail}", cut(&place, room));
        }
    }
    cut(&place, width)
}

/// Title lines: wrapped, at most `max`, the last one ending in … when cut.
fn title_lines(title: &str, width: usize, max: usize) -> Vec<String> {
    let mut lines = wrap_words(title, width);
    if lines.len() <= max {
        return lines;
    }
    // The rest is wider than `width` (it wrapped), so truncate ends it in ….
    let keep = max.saturating_sub(1);
    let rest = lines.split_off(keep).join(" ");
    lines.push(truncate(&rest, width));
    lines
}

/// TS: sidebarModel.ts sessionDetails `task` argument: the line the session is on (`session_lines::detail_line`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailTask {
    pub title: String,
    pub done: bool,
    /// `ticked/total` of the lines under it; `None` without any.
    pub steps: Option<LineCount>,
}

/// TS: sidebarModel.ts sessionDetails.
///
/// The selected session's details in the `free_rows` rows the list leaves: a separator, the full title (two lines
/// with five free rows, else one), `agent · state · age`, why it waits (two lines when the location still fits after
/// them), where it runs, the line it is on, and open checklist items of its note. Fewer rows drop the checklist
/// line first, then the location, and fewer than three hide it.
pub fn session_details<S: SessionLike>(
    session: Option<&SessionRecord>,
    all_sessions: &[S],
    width: usize,
    free_rows: usize,
    now_ms: i64,
    installed_versions: Option<&InstalledVersions>,
    task: Option<&DetailTask>,
) -> Vec<DetailLine> {
    details(
        session,
        all_sessions,
        width,
        free_rows,
        now_ms,
        installed_versions,
        task,
        None,
    )
}

/// Not in the TS: [`session_details`] with a sub-session's parent named after the location (`↳ sub-session of …`):
/// the sidebar lists a sub-session apart from its parent in sections by state. Also its messages
/// (`✉ 2 waiting · last from …`, [`crate::messages_model::brief_text`]), in a row the line it is on leaves, before the
/// checklist line.
#[allow(clippy::too_many_arguments)]
pub fn session_details_with_parent<S: SessionLike>(
    session: Option<&SessionRecord>,
    all_sessions: &[S],
    width: usize,
    free_rows: usize,
    now_ms: i64,
    installed_versions: Option<&InstalledVersions>,
    task: Option<&DetailTask>,
    messages: Option<&MessagesBrief>,
    plans_waiting: usize,
) -> Vec<DetailLine> {
    details(
        session,
        all_sessions,
        width,
        free_rows,
        now_ms,
        installed_versions,
        task,
        Some((messages, plans_waiting)),
    )
}

#[allow(clippy::too_many_arguments)]
fn details<S: SessionLike>(
    session: Option<&SessionRecord>,
    all_sessions: &[S],
    width: usize,
    free_rows: usize,
    now_ms: i64,
    installed_versions: Option<&InstalledVersions>,
    task: Option<&DetailTask>,
    // `Some` for the sidebar's details: the parent's line, the messages when it has any, and how many plans it
    // applied wait for the user's answer.
    sidebar: Option<(Option<&MessagesBrief>, usize)>,
) -> Vec<DetailLine> {
    let parents = sidebar.is_some();
    let Some(session) = session else {
        return Vec::new();
    };
    if free_rows < 3 || width < 1 {
        return Vec::new();
    }
    let mut title = display_session_title(session, all_sessions);
    if title.is_empty() {
        title = "(untitled)".to_owned();
    }
    let titles = title_lines(&title, width, if free_rows >= 5 { 2 } else { 1 });
    let since_ms = status_since(session)
        .filter(|since| !since.is_empty())
        .and_then(date::parse);
    let age = since_ms.map_or_else(String::new, |since| format_age(now_ms as f64 - since as f64));
    let state = status_words(session);
    let mut lines: Vec<DetailLine> = vec![vec![detail("─".repeat(width), THEME.border)]];
    lines.extend(titles.into_iter().map(|text| vec![detail(text, THEME.accent_soft)]));
    lines.push(state_line(
        session,
        state,
        &age,
        width,
        installed_for(installed_versions, session),
    ));
    let reason = attention_reason_lines(session, width, free_rows.saturating_sub(lines.len()));
    lines.extend(reason);
    let room = |lines: &Vec<DetailLine>| free_rows.saturating_sub(lines.len());
    if room(&lines) >= 1 {
        lines.push(vec![detail(
            location_text(session, all_sessions, Some(width), Some(now_ms)),
            THEME.muted,
        )]);
    }
    // Not in the TS: the orchestrator says what it is for (the sessions it started are its sub-sessions: their parent
    // line names it).
    let plans_waiting = sidebar.map_or(0, |(_, plans)| plans);
    if let Some(role) = role_line(session, plans_waiting, width)
        && room(&lines) >= 1
    {
        lines.push(role);
    }
    // Not in the TS: whose sub-session it is, and how that one is doing (a row can sit far from its parent).
    if let Some(parent) = parent_line(session, all_sessions, width).filter(|_| parents)
        && room(&lines) >= 1
    {
        lines.push(parent);
    }
    // Not in the TS: where a stacked worktree merges, and where it came from when it moved up.
    if let Some(target) = target_line(session, width)
        && room(&lines) >= 1
    {
        lines.push(target);
    }
    // The line it is on (b), and its steps ticked: kept longer than the checklist line below.
    if let Some(task) = task
        && room(&lines) >= 1
    {
        let tail = format!(
            "{}{}",
            if task.done { " ✓" } else { "" },
            match task.steps {
                Some(LineCount { ticked, total }) if total > 0 => format!(" {ticked}/{total}"),
                _ => String::new(),
            }
        );
        let head = cut(&format!("◆ {}", task.title), (jnum(width) - jlen(&tail)).max(1));
        lines.push(vec![detail(
            js_slice(&format!("{head}{tail}"), 0, Some(jnum(width))),
            THEME.accent_soft,
        )]);
    }
    // Not in the TS: messages waiting for it, and its latest; kept longer than the checklist line below.
    if let Some(brief) = sidebar.and_then(|(messages, _)| messages)
        && room(&lines) >= 1
    {
        let tone = if brief.held > 0 { THEME.accent } else { THEME.muted };
        lines.push(vec![detail(brief_text(brief, now_ms, width), tone)]);
        // Why they wait, in up to two lines.
        if let Some(reason) = brief.held_reason.as_ref().filter(|_| brief.held > 0)
            && room(&lines) >= 1
        {
            let text = held_reason_text(reason, now_ms);
            lines.extend(
                title_lines(&text, width, room(&lines).min(2))
                    .into_iter()
                    .map(|text| vec![detail(text, THEME.muted)]),
            );
        }
    }
    // Open checklist items of its note: the first line to go when rows are short.
    if let Some(checklist) = own_checklist_text(session, width).filter(|text| !text.is_empty())
        && room(&lines) >= 1
    {
        lines.push(vec![detail(checklist, THEME.muted)]);
    }
    // Not in the TS: the row's `2/3 in` in words, only in a row left over (the row already shows it).
    if let Some((merged, total)) = stacked_children_in(session, all_sessions)
        && room(&lines) >= 1
    {
        let text = format!("{merged} of {total} stacked worktrees in");
        lines.push(vec![detail(cut(&text, jnum(width)), THEME.muted)]);
    }
    lines
}

/// The details' checklist line: open checklist items of the session's own note (`☐ 3 open`), shortened to fit; `None`
/// without any. Worktrees no longer have a note of their own to count.
fn own_checklist_text(session: &SessionRecord, width: usize) -> Option<String> {
    let open = checklist_counts(session.notes.as_deref()).open;
    if open == 0 || width < 1 {
        return None;
    }
    Some(fit_first(&[format!("☐ {open} open"), format!("☐ {open}")], width))
}

/// Not in the TS: `→ into <target branch>` for a stacked worktree; after its target was merged or deleted,
/// `→ into <new target> (was <old>)`, or `→ into launch checkout (was <old>)` when nothing is left to stack on. None
/// for a flat worktree that never moved, and for a deleted one. Too wide, `into` goes first, then the end is cut.
fn target_line(session: &SessionRecord, width: usize) -> Option<DetailLine> {
    let worktree = session.worktree.as_ref()?;
    if truthy(worktree.deleted_at.as_ref()) {
        return None;
    }
    let nonempty = |value: Option<&String>| value.filter(|text| !text.is_empty()).cloned();
    let stacked = nonempty(worktree.target_worktree_id.as_ref()).is_some();
    let target = nonempty(worktree.target_branch.as_ref()).filter(|_| stacked);
    let was = nonempty(worktree.retargeted_from.as_ref());
    if !stacked && was.is_none() {
        return None;
    }
    let mut line = vec![
        detail("→ into ", THEME.muted),
        match target {
            Some(branch) => detail(branch, THEME.accent_soft),
            // A target recorded without its branch (edited state); flat merges into the launch checkout.
            None if stacked => detail("target worktree", THEME.muted),
            None => detail("launch checkout", THEME.muted),
        },
    ];
    if let Some(was) = was {
        line.push(DetailPart {
            text: format!(" (was {was})"),
            color: Some(THEME.muted),
            dim: Some(true),
        });
    }
    let width = jnum(width);
    if line.iter().map(|part| jlen(&part.text)).sum::<i64>() > width {
        line[0].text = "→ ".into();
    }
    Some(cut_parts(&line, width))
}

/// Not in the TS: `◎ orchestrator · plans and dispatches sessions` for an orchestrator, cut to `width`; while plans it
/// applied wait for the user's answer, `◎ 1 plan waiting · P` instead (short enough for a narrow sidebar).
fn role_line(session: &SessionRecord, plans_waiting: usize, width: usize) -> Option<DetailLine> {
    if session.role != Some(SessionRole::Orchestrator) {
        return None;
    }
    let mut line = vec![detail(format!("{ORCHESTRATOR_MARKER} "), THEME.accent_soft)];
    if plans_waiting > 0 {
        let plans = if plans_waiting == 1 { "plan" } else { "plans" };
        line.push(detail(format!("{plans_waiting} {plans} waiting · P"), THEME.warn));
    } else {
        line.push(detail("orchestrator · plans and dispatches sessions", THEME.muted));
    }
    Some(cut_parts(&line, jnum(width)))
}

/// Not in the TS: `↳ sub-session of <parent> · <its state>` (`⑂ fork of` for a fork), the parent's name cut to
/// fit (`◎ <idea>` for an orchestrator), its state dropped when even a short name would not. A top-level fork names the session it forked, while that
/// is listed; other top-level sessions have none.
fn parent_line<S: SessionLike>(session: &SessionRecord, all_sessions: &[S], width: usize) -> Option<DetailLine> {
    let find = |id: &str| {
        all_sessions
            .iter()
            .map(SessionLike::session)
            .find(|candidate| candidate.id == id)
    };
    let forked = session.sub_session_kind == Some(SubSessionKind::Forked);
    let (parent, head) = match crate::session_order::parent_of(session) {
        Some(parent_id) => (
            find(parent_id)?,
            if forked { "⑂ fork of " } else { "↳ sub-session of " },
        ),
        None if forked => (
            find(session.forked_from_session_id.as_deref().filter(|id| !id.is_empty())?)?,
            "⑂ fork of ",
        ),
        None => return None,
    };
    let mut name = display_session_title(parent, all_sessions);
    if name.is_empty() {
        name = "(untitled)".to_owned();
    }
    if parent.role == Some(SessionRole::Orchestrator) {
        name = format!("{ORCHESTRATOR_MARKER} {name}");
    }
    let state = status_words(parent);
    let width = jnum(width);
    let tail = format!(" · {state}");
    let with_state = width - jlen(head) - jlen(&tail) >= jlen(&name).min(8);
    let name_room = width - jlen(head) - if with_state { jlen(&tail) } else { 0 };
    let mut line = vec![
        detail(head, THEME.muted),
        detail(cut(&name, name_room.max(1)), THEME.accent_soft),
    ];
    if with_state {
        line.push(DetailPart {
            text: " · ".into(),
            color: Some(THEME.muted),
            dim: Some(true),
        });
        line.push(detail(state, status_color(parent)));
    }
    Some(line)
}

/// TS: sidebarModel.ts attentionReasonLines: what a running session waits on, from its agent signal's reason (`asks:
/// …`, `plan ready: …`, `wants to run: …`, `said: …`, a failure): up to two lines when `rows` leaves one for the
/// location after them, else one.
///
/// Not in the TS: a session relaunched while it waited on you is an unread reply until read, and says so first (`was
/// waiting on you before the restart`), then what it asked when known; once read, it says neither.
pub fn attention_reason_lines(session: &SessionRecord, width: usize, rows: usize) -> Vec<DetailLine> {
    let running = session.status == SessionStatus::Running;
    let attention = session.attention.as_ref().filter(|_| running);
    let waited = attention.is_some_and(|attention| attention.carried == Some(Carried::NeedsInput));
    if waited && !session_has_unread_reply(session) {
        return Vec::new();
    }
    let reason = attention.and_then(|attention| attention.reason.as_ref());
    if (reason.is_none() && !waited) || rows < 1 || width < 1 {
        return Vec::new();
    }
    let mut room = if rows >= 3 { 2 } else { 1 };
    let mut lines = Vec::new();
    if waited {
        lines.push(vec![detail(truncate(WAITED_BEFORE_RESTART, width), THEME.warn)]);
        room -= 1;
    }
    let Some(reason) = reason.filter(|_| room > 0) else {
        return lines;
    };
    let color = match reason.kind {
        AttentionReasonKind::Message => THEME.muted,
        AttentionReasonKind::Failure => status_color(session),
        _ => THEME.warn,
    };
    lines.extend(
        title_lines(&reason.text, width, room)
            .into_iter()
            .map(|text| vec![detail(text, color)]),
    );
    lines
}

/// Not in the TS: the details of a session relaunched while it waited on you, until its reply is read.
pub const WAITED_BEFORE_RESTART: &str = "was waiting on you before the restart";

/// `<glyph> <agent> · <state> · <age>`; when too wide, the agent's name goes first (its glyph stays), then the age.
/// An outdated session names both versions first (`claude 2.1.287 · 2.1.290 installed`, then `2.1.287 → 2.1.290`).
fn state_line(session: &SessionRecord, state: &str, age: &str, width: usize, installed: Option<&str>) -> DetailLine {
    let glyph = program_glyph(session.program);
    let program = program_name(session.program);
    let sep = DetailPart {
        text: " · ".into(),
        color: Some(THEME.muted),
        dim: Some(true),
    };
    let state_text = detail(state, status_color(session));
    let age_parts: Vec<DetailPart> = if age.is_empty() {
        Vec::new()
    } else {
        vec![sep.clone(), detail(age, THEME.muted)]
    };
    let with_age = |mut line: DetailLine| {
        line.extend(age_parts.iter().cloned());
        line
    };
    let mut candidates: Vec<DetailLine> = Vec::new();
    if session_outdated(session, installed) {
        let launched = session.agent_version.as_deref().unwrap_or("");
        let installed = installed.unwrap_or("");
        candidates.extend([
            with_age(vec![
                detail(format!("{glyph} {program} {launched}"), THEME.muted),
                sep.clone(),
                detail(format!("{installed} installed"), THEME.muted),
                sep.clone(),
                state_text.clone(),
            ]),
            with_age(vec![
                detail(format!("{glyph} {program} {launched} → {installed}"), THEME.muted),
                sep.clone(),
                state_text.clone(),
            ]),
            with_age(vec![
                detail(format!("{glyph} {launched} → {installed}"), THEME.muted),
                sep.clone(),
                state_text.clone(),
            ]),
            vec![
                detail(format!("{glyph} {launched} → {installed}"), THEME.muted),
                sep.clone(),
                state_text.clone(),
            ],
        ]);
    }
    candidates.extend([
        with_age(vec![
            detail(format!("{glyph} {program}"), THEME.muted),
            sep.clone(),
            state_text.clone(),
        ]),
        with_age(vec![detail(format!("{glyph} "), THEME.muted), state_text.clone()]),
        vec![detail(format!("{glyph} "), THEME.muted), state_text],
    ]);
    let line_width = |line: &DetailLine| line.iter().map(|part| jlen(&part.text)).sum::<i64>();
    let width = jnum(width);
    let chosen = candidates
        .iter()
        .find(|line| line_width(line) <= width)
        .or(candidates.last())
        .cloned()
        .unwrap_or_default();
    cut_parts(&chosen, width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_features::tests::{partial_session, sessions_arg};
    use deckhand_testkit::{Case, Outcome, replay, tags};
    use serde_json::Value;

    /// A width argument: every width at or below zero lays out the same in TS (nothing fits), so negatives are 0.
    fn width_of(value: &Value) -> Result<usize, String> {
        let number = value.as_f64().ok_or("width is not a number")?;
        Ok(if number <= 0.0 { 0 } else { number as usize })
    }

    fn arg_width(case: &Case, index: usize) -> Result<usize, String> {
        width_of(case.arg(index))
    }

    fn refs(sessions: &[SessionRecord]) -> Vec<&SessionRecord> {
        sessions.iter().collect()
    }

    fn installed_of(value: Option<&Value>) -> Result<Option<InstalledVersions>, String> {
        value
            .map(|value| serde_json::from_value(value.clone()).map_err(|error| error.to_string()))
            .transpose()
    }

    fn id_set(value: Option<&Value>) -> Result<Option<HashSet<String>>, String> {
        value
            .map(|value| serde_json::from_value(value.clone()).map_err(|error| error.to_string()))
            .transpose()
    }

    #[test]
    fn row_dimmed_parity() {
        replay("sidebarModel/rowDimmed", |case: &Case| {
            Ok::<_, String>(row_dimmed(&partial_session(case.arg(0))?, case.arg_as(1)?))
        });
    }

    #[test]
    fn status_words_parity() {
        replay("sidebarModel/statusWords", |case: &Case| {
            Ok::<_, String>(status_words(&partial_session(case.arg(0))?))
        });
    }

    #[test]
    fn an_agent_is_working_only_while_it_takes_its_turn() {
        let working = |value: Value| agent_working(&partial_session(&value).unwrap());
        assert!(working(
            serde_json::json!({"attention": {"state": "working", "event": "e", "at": "t"}})
        ));
        assert!(working(serde_json::json!({"agentStatus": "active"})));
        // An ended turn (read or not), a question and an idle or exited agent are not working.
        assert!(!working(serde_json::json!({
            "agentStatus": "active", "attention": {"state": "response-ended", "event": "e", "at": "t"}, "replyRead": true,
        })));
        assert!(!working(serde_json::json!({
            "agentStatus": "active", "attention": {"state": "needs-input", "event": "e", "at": "t"},
        })));
        assert!(!working(serde_json::json!({"agentStatus": "idle"})));
        assert!(!working(serde_json::json!({
            "status": "exited", "attention": {"state": "working", "event": "e", "at": "t"},
        })));
    }

    #[test]
    fn status_since_parity() {
        replay("sidebarModel/statusSince", |case: &Case| -> Outcome {
            match partial_session(case.arg(0)) {
                Ok(session) => match status_since(&session) {
                    Some(since) => Outcome::ret(since),
                    None => Outcome::ret(tags::undefined()),
                },
                Err(error) => Outcome::throws(error),
            }
        });
    }

    #[test]
    fn format_age_parity() {
        replay("sidebarModel/formatAge", |case: &Case| {
            Ok::<_, String>(format_age(case.arg_f64(0)?))
        });
    }

    #[test]
    fn ms_until_age_changes_parity() {
        replay("sidebarModel/msUntilAgeChanges", |case: &Case| {
            Ok::<_, String>(tags::number(ms_until_age_changes(case.arg_f64(0)?)))
        });
    }

    #[test]
    fn filter_menu_lines_parity() {
        replay("sidebarModel/filterMenuLines", |case: &Case| {
            Ok::<_, String>(filter_menu_lines(
                case.arg_as(0)?,
                &case.arg_as(1)?,
                arg_width(case, 2)?,
            ))
        });
    }

    #[test]
    fn sidebar_header_parity() {
        replay(
            "sidebarModel/sidebarHeader",
            |case: &Case| -> Result<SidebarHeader, String> {
                let input = tags::untag(case.arg(0));
                let field = |key: &str| input.get(key).cloned().unwrap_or(Value::Null);
                let all = sessions_arg(&field("allSessions"))?;
                let all = refs(&all);
                let count = |key: &str| -> Result<usize, String> {
                    serde_json::from_value(field(key)).map_err(|error| format!("{key}: {error}"))
                };
                Ok(sidebar_header(&SidebarHeaderInput {
                    width: width_of(&field("width"))?,
                    filter: serde_json::from_value(field("filter")).map_err(|error| error.to_string())?,
                    query: input.get("query").and_then(Value::as_str).ok_or("query")?,
                    shown: count("shown")?,
                    total: count("total")?,
                    all_sessions: &all,
                }))
            },
        );
    }

    #[test]
    fn sidebar_rows_parity() {
        replay(
            "sidebarModel/sidebarRows",
            |case: &Case| -> Result<Vec<SidebarRow>, String> {
                let input = tags::untag(case.arg(0));
                let field = |key: &str| input.get(key).cloned().unwrap_or(Value::Null);
                let rows = sessions_arg(&field("rows"))?;
                let all = sessions_arg(&field("allSessions"))?;
                let (rows, all) = (refs(&rows), refs(&all));
                let number = |key: &str| -> Result<usize, String> {
                    serde_json::from_value(field(key)).map_err(|error| format!("{key}: {error}"))
                };
                let collapsed = id_set(input.get("collapsedSessionIds"))?;
                let hidden = id_set(input.get("hiddenSessionIds"))?;
                let installed = installed_of(input.get("installedVersions"))?;
                Ok(sidebar_rows(&SidebarRowsInput {
                    rows: &rows,
                    all_sessions: &all,
                    first_number: number("firstNumber")?,
                    number_width: width_of(&field("numberWidth"))?,
                    selected_id: input.get("selectedId").and_then(Value::as_str),
                    width: width_of(&field("width"))?,
                    spinner_frame: input
                        .get("spinnerFrame")
                        .and_then(Value::as_str)
                        .ok_or("spinnerFrame")?,
                    filter: serde_json::from_value(field("filter")).map_err(|error| error.to_string())?,
                    collapsed_session_ids: collapsed.as_ref(),
                    hidden_session_ids: hidden.as_ref(),
                    installed_versions: installed.as_ref(),
                    shared_dev: false,
                    sectioned: false,
                    parent_names: false,
                    held_messages: None,
                }))
            },
        );
    }

    #[test]
    fn location_text_parity() {
        replay("sidebarModel/locationText", |case: &Case| -> Result<String, String> {
            let session = partial_session(case.arg(0))?;
            let all = sessions_arg(&tags::untag(case.arg(1)))?;
            let width = if case.arg_is_undefined(2) {
                None
            } else {
                let width = case.arg_f64(2)?;
                if width == f64::INFINITY {
                    None
                } else {
                    Some(width_of(&serde_json::json!(width))?)
                }
            };
            let now = if case.arg_is_undefined(3) {
                None
            } else {
                Some(case.arg_i64(3)?)
            };
            Ok(location_text(&session, &all, width, now))
        });
    }

    #[test]
    fn session_details_parity() {
        replay(
            "sidebarModel/sessionDetails",
            |case: &Case| -> Result<Vec<DetailLine>, String> {
                let session = if case.arg_is_undefined(0) {
                    None
                } else {
                    Some(partial_session(case.arg(0))?)
                };
                let all = sessions_arg(&tags::untag(case.arg(1)))?;
                let installed = if case.arg_is_undefined(5) {
                    None
                } else {
                    installed_of(Some(&tags::untag(case.arg(5))))?
                };
                let task = if case.arg_is_undefined(6) {
                    None
                } else {
                    let task = tags::untag(case.arg(6));
                    Some(DetailTask {
                        title: task
                            .get("title")
                            .and_then(Value::as_str)
                            .ok_or("task title")?
                            .to_owned(),
                        // A missing `done` is falsy, as in TS.
                        done: task.get("done").and_then(Value::as_bool).unwrap_or(false),
                        // Recorded with the count of the worktree's other open tasks (`more`), which went with the
                        // work-items model: a line shows its steps instead, which these cases don't have.
                        steps: None,
                    })
                };
                Ok(session_details(
                    session.as_ref(),
                    &all,
                    arg_width(case, 2)?,
                    arg_width(case, 3)?,
                    case.arg_i64(4)?,
                    installed.as_ref(),
                    task.as_ref(),
                ))
            },
        );
    }

    // --- tests/sidebarModel.test.ts -----------------------------------------------------------------------------

    use crate::session_order::sort_sessions_for_sidebar;
    use serde_json::json;
    use std::sync::atomic::{AtomicI64, Ordering};

    const NOW: i64 = 1_791_201_600_000; // 2026-10-05T12:00:00.000Z
    static ORDER: AtomicI64 = AtomicI64::new(0);

    fn ago(minutes: i64) -> String {
        date::to_iso_string(NOW - minutes * 60_000).unwrap_or_default()
    }

    /// tests/sidebarModel.test.ts `session(id, fields)`: a main-checkout claude session, idle for five minutes.
    fn sess(id: &str, fields: Value) -> SessionRecord {
        let mut base = json!({
            "id": id, "title": id, "program": "claude", "command": "claude", "cwd": "/repo", "repoRoot": "/repo",
            "launchWorktreeRoot": "/repo", "worktree": {"mode": "none"}, "status": "running", "agentStatus": "idle",
            "agentStatusUpdatedAt": ago(5), "createdAt": ago(300), "updatedAt": ago(5),
            "sidebarOrder": ORDER.fetch_add(1, Ordering::Relaxed),
        });
        if let (Some(base), Some(fields)) = (base.as_object_mut(), fields.as_object()) {
            base.extend(fields.clone());
        }
        partial_session(&base).expect("a session literal")
    }

    fn auth() -> Value {
        json!({"mode": "managed", "id": "w1", "path": "/wt/auth", "branch": "feat/auth"})
    }

    /// `{...inAuth, ...fields}`: a session in the auth worktree without its own record of it.
    fn in_auth(fields: Value) -> Value {
        let mut value =
            json!({"cwd": "/wt/auth", "launchWorktreeRoot": "/wt/auth", "worktree": {"mode": "none", "id": "w1"}});
        if let (Some(value), Some(fields)) = (value.as_object_mut(), fields.as_object()) {
            value.extend(fields.clone());
        }
        value
    }

    /// A parent with a clean and a forked child in one worktree running Dev, a codex session waiting for input, a
    /// failed exit, an archived merged session and one still starting.
    fn fixture() -> Vec<SessionRecord> {
        let list = vec![
            sess(
                "a",
                json!({"title": "auth refactor", "cwd": "/wt/auth", "worktree": auth(), "agentStatus": "active", "attention": {"state": "working", "event": "PreToolUse", "at": ago(1)}, "devRunning": true}),
            ),
            sess(
                "b",
                in_auth(
                    json!({"title": "auth refactor / write tests", "program": "pi", "parentSessionId": "a", "subSessionKind": "clean", "devRunning": true, "agentStatusUpdatedAt": ago(7)}),
                ),
            ),
            sess(
                "c",
                in_auth(
                    json!({"title": "auth refactor / try alt approach", "parentSessionId": "a", "subSessionKind": "forked", "devRunning": true, "status": "exited", "exitReason": "completed", "agentStatusUpdatedAt": ago(42)}),
                ),
            ),
            sess(
                "d",
                json!({"title": "fix flaky checkout e2e test on CI", "program": "codex", "attention": {"state": "needs-input", "event": "PermissionRequest", "at": ago(12)}}),
            ),
            sess(
                "e",
                json!({"title": "migrate billing webhooks to v2", "cwd": "/wt/billing", "worktree": {"mode": "managed", "id": "w2", "path": "/wt/billing", "branch": "feat/billing"}, "status": "exited", "exitReason": "failed", "agentStatusUpdatedAt": ago(190)}),
            ),
            sess(
                "f",
                json!({"title": "docs cleanup", "cwd": "/wt/docs", "worktree": {"mode": "managed", "id": "w3", "path": "/wt/docs", "branch": "docs/cleanup", "mergedAt": ago(3000)}, "status": "exited", "exitReason": "completed", "archivedAt": ago(2900), "agentStatusUpdatedAt": ago(3100)}),
            ),
            sess(
                "g",
                json!({"title": "bump deps", "program": "pi", "status": "starting", "agentStatus": null, "requestedWorktreeMode": "new", "worktree": null}),
            ),
        ];
        sort_sessions_for_sidebar(&list).into_iter().cloned().collect()
    }

    /// tests/sidebarModel.test.ts `rows(input)` overrides.
    #[derive(Default)]
    struct Opts<'a> {
        all: Option<&'a [&'a SessionRecord]>,
        selected: Option<&'a str>,
        width: Option<usize>,
        first: Option<usize>,
        number_width: Option<usize>,
        filter: Option<SessionFilter>,
        collapsed: Option<HashSet<String>>,
        shared_dev: bool,
        sectioned: bool,
        parent_names: bool,
        held: Option<HashMap<String, usize>>,
    }

    fn rows_of(rows: &[&SessionRecord], opts: Opts<'_>) -> Vec<SidebarRow> {
        sidebar_rows(&SidebarRowsInput {
            rows,
            all_sessions: opts.all.unwrap_or(rows),
            first_number: opts.first.unwrap_or(1),
            number_width: opts.number_width.unwrap_or_else(|| rows.len().to_string().len()),
            selected_id: opts.selected,
            width: opts.width.unwrap_or(45),
            spinner_frame: "⠋",
            filter: opts.filter.unwrap_or(SessionFilter::All),
            collapsed_session_ids: opts.collapsed.as_ref(),
            hidden_session_ids: None,
            installed_versions: None,
            shared_dev: opts.shared_dev,
            sectioned: opts.sectioned,
            parent_names: opts.parent_names,
            held_messages: opts.held.as_ref(),
        })
    }

    fn row_text(row: &SidebarRow) -> String {
        row.parts.iter().map(|part| part.text.as_str()).collect()
    }

    fn texts(rows: &[&SessionRecord], opts: Opts<'_>) -> Vec<String> {
        rows_of(rows, opts).iter().map(row_text).collect()
    }

    fn ids(values: &[&str]) -> HashSet<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn line_texts(lines: &[DetailLine]) -> Vec<String> {
        lines
            .iter()
            .map(|line| line.iter().map(|part| part.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn sidebar_rows_layout() {
        let list = fixture();
        let all = refs(&list);
        assert_eq!(
            texts(
                &all,
                Opts {
                    selected: Some("d"),
                    ..Opts::default()
                }
            ),
            [
                "  1 ⠋ auth refactor                     ▶ ▾ ✶",
                "  2   ↳ ● write tests                       π",
                "  3   ⑂ ○ try alt approach                  ✶",
                "› 4 ? fix flaky checkout e2e test on CI     ◇",
                "  5 ! migrate billing webhooks to v2        ✶",
                "  6 ○ docs cleanup                      ▣ ✓ ✶",
                "  7 ⠋ bump deps                             π",
            ]
        );
        // Narrow (24 columns: 21 with the cursor column): titles are cut, markers stay.
        let narrow = texts(
            &all,
            Opts {
                selected: Some("d"),
                width: Some(21),
                ..Opts::default()
            },
        );
        assert_eq!(
            narrow,
            [
                "  1 ⠋ auth ref… ▶ ▾ ✶",
                "  2   ↳ ● write te… π",
                "  3   ⑂ ○ try alt … ✶",
                "› 4 ? fix flaky ch… ◇",
                "  5 ! migrate bill… ✶",
                "  6 ○ docs cle… ▣ ✓ ✶",
                "  7 ⠋ bump deps     π",
            ]
        );
        for row in &narrow {
            assert_eq!(js_len(row), 21);
        }
        // Numbers are positions in the whole list, right-aligned to the widest; the parts carry roles for styling.
        let one = [all[3]];
        let rows = rows_of(
            &one,
            Opts {
                first: Some(12),
                number_width: Some(2),
                selected: Some("x"),
                ..Opts::default()
            },
        );
        assert_eq!(row_text(&rows[0]), "  12 ? fix flaky checkout e2e test on CI    ◇");
        let roles: Vec<RowRole> = rows[0]
            .parts
            .iter()
            .filter(|part| !js_trim(&part.text).is_empty())
            .map(|part| part.role)
            .collect();
        assert_eq!(
            roles,
            [RowRole::Number, RowRole::Status, RowRole::Title, RowRole::Agent]
        );
        // Deep nesting at a narrow width gives up the count, then other markers, then the full step of its levels.
        let mut deep = vec![sess("p0", json!({"cleanupError": "x"}))];
        for level in 1..=5 {
            deep.push(sess(
                &format!("p{level}"),
                json!({"parentSessionId": format!("p{}", level - 1), "subSessionKind": "clean", "mergedAt": ago(1)}),
            ));
        }
        let deep = refs(&deep);
        let collapsed = texts(
            &deep,
            Opts {
                width: Some(21),
                collapsed: Some(ids(&["p2", "p4"])),
                ..Opts::default()
            },
        );
        assert_eq!(collapsed[0], "  1 ● p0        ! ▾ ✶");
        // p2 (collapsed, merged) takes its full step and drops its ✓ and its ▸3's count (the glyph stays). At depth 4 a
        // full step would leave no title, so the row keeps the old two columns a level and the title gets what is left.
        assert_eq!(collapsed[2], "  3       ↳ ● p2  ▸ ✶");
        // The ▸ after the title is never dropped: the indent leaves room for it.
        assert_eq!(collapsed[4], "  5         ↳ ● p ▸ ✶");
    }

    #[test]
    fn a_sub_sessions_marker_starts_under_its_parents_title_at_every_depth() {
        // The shape that showed grandchildren at their parent's level. The ▾ follows the title, so every status glyph
        // and title of a level start in one column, and a sub-session's marker starts under its parent's title.
        let list = vec![
            sess("root", json!({})),
            sess("clean", json!({"parentSessionId": "root", "subSessionKind": "clean"})),
            sess("fork", json!({"parentSessionId": "root", "subSessionKind": "forked"})),
            sess(
                "grandfork",
                json!({"parentSessionId": "fork", "subSessionKind": "forked"}),
            ),
            sess(
                "grandclean",
                json!({"parentSessionId": "fork", "subSessionKind": "clean"}),
            ),
        ];
        let rows = texts(&refs(&list), Opts::default());
        let column = |row: &str, text: &str| row.find(text).map(|at| row[..at].chars().count());
        assert_eq!(column(&rows[0], "root"), column(&rows[1], "↳"));
        assert_eq!(column(&rows[0], "root"), column(&rows[2], "⑂"));
        assert!(column(&rows[2], "▾") > column(&rows[2], "fork"), "{}", rows[2]);
        assert_eq!(column(&rows[2], "fork"), column(&rows[3], "⑂"));
        assert_eq!(column(&rows[2], "fork"), column(&rows[4], "↳"));
        assert!(column(&rows[3], "grandfork") > column(&rows[2], "fork"));
        // A top-level fork has a ⑂ of its own, so its children step past it too.
        let list = vec![
            sess("top", json!({"subSessionKind": "forked"})),
            sess("child", json!({"parentSessionId": "top", "subSessionKind": "clean"})),
        ];
        let rows = texts(&refs(&list), Opts::default());
        assert_eq!(column(&rows[0], "top"), column(&rows[1], "↳"));
    }

    #[test]
    fn sidebar_rows_dev_and_gutter() {
        let list = fixture();
        let all = refs(&list);
        let mark = |row: &SidebarRow| {
            format!(
                "{}{}",
                row.parts[0].text,
                if row.parts.iter().any(|part| part.role == RowRole::Dev) {
                    "▶"
                } else {
                    ""
                }
            )
        };
        let marks = |selected: &str, rows: &[&SessionRecord]| -> Vec<String> {
            rows_of(
                rows,
                Opts {
                    selected: Some(selected),
                    all: Some(&all),
                    ..Opts::default()
                },
            )
            .iter()
            .map(mark)
            .collect()
        };
        assert_eq!(marks("b", &all), ["╎▶", "›", "╎", " ", " ", " ", " "]);
        // Scrolled past the parent: the first row of the workspace on screen carries ▶.
        assert_eq!(marks("c", &all[1..4]), ["╎▶", "›", " "]);
        // Main-checkout sessions share /repo; a session without a workspace keeps its own ▶.
        let main_a = sess("m1", json!({"devRunning": true}));
        let main_b = sess("m2", json!({"devRunning": true}));
        let loose = sess(
            "m3",
            json!({"devRunning": true, "requestedWorktreeMode": "new", "worktree": null}),
        );
        let loose2 = sess(
            "m4",
            json!({"devRunning": true, "worktree": {"mode": "managed", "path": "/wt/x", "deletedAt": ago(1)}}),
        );
        let mains = [&main_a, &main_b, &loose, &loose2];
        let got: Vec<String> = rows_of(
            &mains,
            Opts {
                selected: Some("m2"),
                ..Opts::default()
            },
        )
        .iter()
        .map(mark)
        .collect();
        assert_eq!(got, ["╎▶", "›", " ▶", " ▶"]);
        // No marker without a selection on screen, and none for an unshared workspace.
        assert_eq!(marks("none", &all), [" ▶", " ", " ", " ", " ", " ", " "]);
        assert_eq!(marks("e", &all), [" ▶", " ", " ", " ", "›", " ", " "]);
    }

    // Not in the TS: with shared_dev, every row sharing a running Dev shows ▶, muted after the first.
    #[test]
    fn shared_dev_marks_every_row_of_the_workspace() {
        let main_a = sess("m1", json!({"devRunning": true}));
        let main_b = sess("m2", json!({"devRunning": true}));
        let main_c = sess("m3", json!({"devRunning": false}));
        let rows = [&main_a, &main_b, &main_c];
        let roles: Vec<Option<RowRole>> = rows_of(
            &rows,
            Opts {
                shared_dev: true,
                sectioned: false,
                parent_names: false,
                ..Opts::default()
            },
        )
        .iter()
        .map(|row| row.parts.iter().find(|part| part.text == "▶").map(|part| part.role))
        .collect();
        assert_eq!(roles, [Some(RowRole::Dev), Some(RowRole::DevShared), None]);
        // The muted ones go first when the row is too narrow.
        assert_eq!(DROP_ORDER[0], RowRole::DevShared);
    }

    // Not in the TS: messages waiting to be typed into a session mark its row, and outlast ✓ and ☑ when it is narrow.
    #[test]
    fn held_messages_mark_the_row_and_outlast_merged_and_done() {
        let waiting = sess(
            "auth",
            json!({"title": "auth refactor", "mergedAt": ago(1), "doneAt": ago(1)}),
        );
        let quiet = sess("tests", json!({"title": "tests"}));
        let held = HashMap::from([("auth".to_owned(), 2), ("tests".to_owned(), 0)]);
        let rows = [&waiting, &quiet];
        let at = |width: usize| {
            texts(
                &rows,
                Opts {
                    width: Some(width),
                    held: Some(held.clone()),
                    ..Opts::default()
                },
            )
        };
        assert_eq!(
            at(32),
            ["  1 ● auth refactor     ✉2 ✓ ☑ ✶", "  2 ● tests                    ✶"]
        );
        let parts = rows_of(
            &rows,
            Opts {
                held: Some(held.clone()),
                ..Opts::default()
            },
        );
        assert!(
            parts[0]
                .parts
                .iter()
                .any(|part| part.text == "✉2" && part.role == RowRole::Messages)
        );
        // Narrower, the title is cut down to a few columns first; then ✓ goes, then ☑, and ✉ last.
        assert_eq!(at(26)[0], "  1 ● auth refac… ✉2 ✓ ☑ ✶");
        assert_eq!(at(18)[0], "  1 ● auth… ✉2 ☑ ✶");
        assert_eq!(at(16)[0], "  1 ● auth… ✉2 ✶");
        assert_eq!(at(13)[0], "  1 ● auth… ✶");
        assert!(
            DROP_ORDER.iter().position(|role| *role == RowRole::Messages)
                > DROP_ORDER.iter().position(|role| *role == RowRole::Done)
        );
        // Without the counts, nothing.
        assert_eq!(texts(&rows, Opts::default())[0].matches('✉').count(), 0);
    }

    // Not in the TS: the details say what messages wait for the session, before the checklist line, which goes first.
    #[test]
    fn the_details_say_what_messages_wait_before_the_checklist() {
        let session = sess(
            "auth",
            json!({"title": "auth refactor", "notes": "- [ ] one\n- [ ] two"}),
        );
        let all = [&session];
        let brief = MessagesBrief {
            held: 2,
            held_reason: None,
            last_direction: crate::messages_model::Direction::Received,
            last_party: "Login UI".to_owned(),
            last_created_at: ago(3),
            last_status: deckhand_protocol::data::MessageStatus::Answered,
        };
        let lines = |rows: usize, brief: Option<&MessagesBrief>| {
            line_texts(&session_details_with_parent(
                Some(&session),
                &all,
                48,
                rows,
                NOW,
                None,
                None,
                brief,
                0,
            ))
        };
        let full = lines(10, Some(&brief));
        assert_eq!(
            full[full.len() - 2..],
            ["✉ 2 waiting · last from Login UI 3m (answered)", "☐ 2 open"]
        );
        // One row short: the checklist gives way, the messages stay.
        let short = lines(full.len() - 1, Some(&brief));
        assert_eq!(
            short.last().map(String::as_str),
            Some("✉ 2 waiting · last from Login UI 3m (answered)")
        );
        // Why the next one waits, under it, in up to two lines.
        let waiting = MessagesBrief {
            held_reason: Some(deckhand_protocol::data::HeldReason {
                kind: deckhand_protocol::data::HeldReasonKind::UnsentText,
                until: Some(ago(-4)),
            }),
            ..brief.clone()
        };
        let full = lines(12, Some(&waiting));
        assert_eq!(
            full[full.len() - 4..],
            [
                "✉ 2 waiting · last from Login UI 3m (answered)",
                "unsent text in its input, delivers in 4 min, or",
                "press enter",
                "☐ 2 open"
            ]
        );
        // No messages: no line.
        assert!(!lines(10, None).iter().any(|line| line.contains('✉')));
        // The details outside the sidebar (session_details) never show it.
        assert!(
            !line_texts(&session_details(Some(&session), &all, 48, 10, NOW, None, None))
                .iter()
                .any(|line| line.contains('✉'))
        );
    }

    #[test]
    fn a_search_from_the_active_view_shows_finished_trees_as_trees() {
        let lead = sess("lead", json!({"title": "lead", "status": "exited", "doneAt": ago(1)}));
        let live = sess("live", json!({"parentSessionId": "lead", "subSessionKind": "clean"}));
        let over = sess("over", json!({"title": "over", "status": "exited", "doneAt": ago(1)}));
        let over_child = sess(
            "over-child",
            json!({"parentSessionId": "over", "subSessionKind": "clean", "status": "exited", "doneAt": ago(1)}),
        );
        let all = [&lead, &live, &over, &over_child];
        // A search found the finished tree; the live one is listed too.
        let rows = rows_of(
            &all,
            Opts {
                filter: Some(SessionFilter::Active),
                ..Opts::default()
            },
        );
        let flags: Vec<(bool, bool)> = rows
            .iter()
            .map(|row| (row.dimmed, row_text(row).contains("↳")))
            .collect();
        // The finished top of the live tree is dimmed; the found finished tree is not, and keeps its ▾ and indent.
        assert_eq!(flags, [(true, false), (false, true), (false, false), (false, true)]);
        assert!(row_text(&rows[2]).contains('▾'), "{}", row_text(&rows[2]));
        assert!(row_text(&rows[0]).contains('▾'), "{}", row_text(&rows[0]));
    }

    #[test]
    fn sidebar_rows_archived_dimming() {
        let parent = sess("parent", json!({"title": "parent"}));
        let archived_child = sess(
            "child",
            json!({"parentSessionId": "parent", "subSessionKind": "clean", "archivedAt": ago(1)}),
        );
        let archived = sess("old", json!({"archivedAt": ago(1)}));
        let list = [&parent, &archived_child, &archived];
        let dimmed = |filter: SessionFilter, selected: Option<&str>| -> Vec<bool> {
            rows_of(
                &list,
                Opts {
                    filter: Some(filter),
                    selected,
                    ..Opts::default()
                },
            )
            .iter()
            .map(|row| row.dimmed)
            .collect()
        };
        assert_eq!(dimmed(SessionFilter::All, None), [false, true, true]);
        // The archived view: no live parent brought along, nothing dimmed, the child not indented (↳ still says what it
        // is).
        let archived_view: Vec<&SessionRecord> = filter_session_list(&list, SessionFilter::Archived, "", None)
            .into_iter()
            .copied()
            .collect();
        assert_eq!(
            archived_view.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            ["child", "old"]
        );
        let shown = rows_of(
            &archived_view,
            Opts {
                all: Some(&list),
                filter: Some(SessionFilter::Archived),
                ..Opts::default()
            },
        );
        assert_eq!(shown.iter().map(|row| row.dimmed).collect::<Vec<_>>(), [false, false]);
        let tree_text = |row: &SidebarRow| {
            row.parts
                .iter()
                .find(|part| part.role == RowRole::Tree)
                .map(|part| part.text.clone())
        };
        assert_eq!(tree_text(&shown[0]).as_deref(), Some("↳ "));
        // An archived parent keeps its archived child under it.
        let archived_parent = SessionRecord {
            archived_at: Some(ago(2)),
            ..parent.clone()
        };
        let both = [&archived_parent, &archived_child];
        let both_view: Vec<&SessionRecord> = filter_session_list(&both, SessionFilter::Archived, "", None)
            .into_iter()
            .copied()
            .collect();
        let both_rows = rows_of(
            &both_view,
            Opts {
                all: Some(&both),
                filter: Some(SessionFilter::Archived),
                ..Opts::default()
            },
        );
        assert_eq!(tree_text(&both_rows[1]).as_deref(), Some("  ↳ "));
        // The selected row is never dimmed; ▣ stays.
        assert_eq!(dimmed(SessionFilter::All, Some("old")), [false, true, false]);
        assert!(
            rows_of(
                &list,
                Opts {
                    filter: Some(SessionFilter::All),
                    ..Opts::default()
                }
            )[2]
            .parts
            .iter()
            .any(|part| part.text == "▣")
        );
    }

    #[test]
    fn sidebar_rows_archived_sub_session() {
        let parent = sess("parent", in_auth(json!({"title": "parent", "worktree": auth()})));
        let child = sess(
            "child",
            in_auth(
                json!({"parentSessionId": "parent", "subSessionKind": "forked", "worktree": auth(), "status": "exited", "archivedAt": ago(1)}),
            ),
        );
        let all = [&parent, &child];
        let tree = |filter: SessionFilter, collapsed: &[&str]| -> Vec<String> {
            rows_of(
                &[&parent],
                Opts {
                    all: Some(&all),
                    filter: Some(filter),
                    collapsed: Some(ids(collapsed)),
                    ..Opts::default()
                },
            )[0]
            .parts
            .iter()
            .filter(|part| matches!(part.role, RowRole::Tree | RowRole::Fold | RowRole::Count))
            .map(|part| part.text.clone())
            .collect()
        };
        assert!(tree(SessionFilter::Active, &[]).is_empty());
        assert!(tree(SessionFilter::Active, &["parent"]).is_empty());
        assert_eq!(tree(SessionFilter::Archived, &[]), ["▾"]);
        assert_eq!(tree(SessionFilter::All, &["parent"]), ["▸1"]);
        assert_eq!(location_text(&parent, &all, None, None), "⎇ feat/auth");
        let unarchived = SessionRecord {
            archived_at: None,
            ..child.clone()
        };
        assert_eq!(
            location_text(&parent, &[&parent, &unarchived], None, None),
            "⎇ feat/auth ╎1"
        );
    }

    #[test]
    fn a_sub_session_whose_parent_works_elsewhere_names_it_from_its_path() {
        let child = sess(
            "child",
            json!({"title": "tests", "parentSessionId": "parent", "pathTitle": "Root / Fix login / tests"}),
        );
        let hint = |all: &[&SessionRecord], sectioned: bool| -> Option<String> {
            rows_of(
                &[&child],
                Opts {
                    all: Some(all),
                    parent_names: true,
                    sectioned,
                    ..Opts::default()
                },
            )[0]
            .parts
            .iter()
            .find(|part| part.role == RowRole::Parent)
            .map(|part| part.text.clone())
        };
        // Its parent not among this checkout's sessions (it works in another): the path's parents name it, in the
        // state view too (no line there names a parent it does not hold).
        assert_eq!(hint(&[&child], false).as_deref(), Some(" · Root/Fix login"));
        assert_eq!(hint(&[&child], true).as_deref(), Some(" · Root/Fix login"));
        // A parent held here: the state view names it on its own line, not after the title.
        let parent = sess("parent", json!({"title": "Fix login"}));
        assert_eq!(hint(&[&parent, &child], true), None);
        // A title that already holds the path (its parent removed) has nothing to add.
        let orphan = SessionRecord {
            title: "Root / Fix login / tests".into(),
            ..child.clone()
        };
        assert_eq!(projected_parents(&orphan), None);
    }

    #[test]
    fn sectioned_rows_nest_only_a_parent_and_child_in_one_section() {
        let list = fixture();
        let all = refs(&list);
        let ordered: Vec<&SessionRecord> = crate::session_sections::order_by_section(&all)
            .into_iter()
            .copied()
            .collect();
        let tree = |rows: &[&SessionRecord]| -> Vec<(String, String)> {
            rows_of(
                rows,
                Opts {
                    all: Some(&all),
                    sectioned: true,
                    ..Opts::default()
                },
            )
            .iter()
            .map(|row| {
                let part = |role| {
                    row.parts
                        .iter()
                        .filter(|part| part.role == role)
                        .map(|part| part.text.clone())
                        .collect::<String>()
                };
                (part(RowRole::Title), part(RowRole::Tree))
            })
            .collect()
        };
        // a works, its clean child b is idle and its fork c exited: no ▾ on a, and each child sits one level in, under
        // the line the sidebar adds to name a, glyphs kept and no parent after the title.
        let rows = tree(&ordered);
        let of = |title: &str| {
            rows.iter()
                .find(|row| row.0.starts_with(title))
                .map(|row| row.1.as_str())
        };
        assert_eq!(of("auth refactor").map(str::trim), Some(""));
        assert_eq!(of("write tests"), Some("  ↳ "));
        assert_eq!(of("try alt approach"), Some("  ⑂ "));
        let parents: Vec<Option<&str>> = section_parents(&ordered, &all, SessionFilter::All)
            .iter()
            .map(|parent| parent.map(|parent| parent.id.as_str()))
            .collect();
        let ids: Vec<&str> = ordered.iter().map(|session| session.id.as_str()).collect();
        let parent_of_id = |id: &str| ids.iter().position(|row| *row == id).and_then(|at| parents[at]);
        assert_eq!(parent_of_id("a"), None);
        assert_eq!(parent_of_id("b"), Some("a"));
        assert_eq!(parent_of_id("c"), Some("a"));
        assert_eq!(parent_of_id("d"), None);
        // Both idle: the child is indented under its parent as usual.
        let parent = sess("p", json!({"title": "parent"}));
        let child = sess(
            "k",
            json!({"title": "child", "parentSessionId": "p", "subSessionKind": "clean"}),
        );
        let both = [&parent, &child];
        let rows = rows_of(
            &both,
            Opts {
                sectioned: true,
                ..Opts::default()
            },
        );
        let trees: Vec<String> = rows
            .iter()
            .map(|row| {
                row.parts
                    .iter()
                    .filter(|part| part.role == RowRole::Tree)
                    .map(|part| part.text.clone())
                    .collect()
            })
            .collect();
        // The parent's ▾ follows its title (not a tree part); its child's ↳ starts under that title.
        assert_eq!(trees, ["", "  ↳ "]);
    }

    #[test]
    fn details_name_a_sub_sessions_parent_and_its_state() {
        let list = fixture();
        let all = refs(&list);
        let of = |id: &str, width: usize| -> Vec<String> {
            let session = all.iter().copied().find(|session| session.id == id);
            line_texts(&session_details_with_parent(
                session, &all, width, 10, NOW, None, None, None, 0,
            ))
        };
        // c is a fork of a (working); b a clean sub-session. Narrow, the state goes before the name is cut short.
        assert!(
            of("c", 48).contains(&"⑂ fork of auth refactor · working".to_owned()),
            "{:?}",
            of("c", 48)
        );
        assert!(
            of("b", 30).contains(&"↳ sub-session of auth refactor".to_owned()),
            "{:?}",
            of("b", 30)
        );
        // A top-level session has no such line, and the TS details never do.
        assert!(!of("a", 48).iter().any(|line| line.contains("sub-session of")));
        assert!(!of("a", 48).iter().any(|line| line.contains("fork of")));
        let b = all.iter().copied().find(|session| session.id == "b");
        let plain = line_texts(&session_details(b, &all, 48, 10, NOW, None, None));
        assert!(!plain.iter().any(|line| line.contains("sub-session of")));
    }

    #[test]
    fn the_orchestrator_is_marked_after_its_title_and_its_children_indent_as_under_any_parent() {
        let orchestrator = sess("o", json!({"title": "Orchestrator", "role": "orchestrator"}));
        let child = sess(
            "k",
            json!({"title": "Kid", "parentSessionId": "o", "subSessionKind": "clean"}),
        );
        let plain = sess("p", json!({"title": "Plain"}));
        let list = [orchestrator, child, plain];
        let all = refs(&list);
        let rows = texts(&all, Opts::default());
        assert_eq!(rows[0], "  1 ● Orchestrator ◎                      ▾ ✶");
        // The child's ↳ starts under the orchestrator's title, as under any parent's.
        assert_eq!(rows[1], "  2   ↳ ● Kid                               ✶");
        assert_eq!(rows[2], "  3 ● Plain                                 ✶");
        // Every row keeps the width the drop rules give it; the mark is its own part, after the title, not the tree.
        let parts = rows_of(&all, Opts::default());
        assert!(parts.iter().all(|row| js_len(&row_text(row)) == 45));
        let role = |role: RowRole| {
            parts[0]
                .parts
                .iter()
                .find(|part| part.role == role)
                .map(|part| part.text.as_str())
        };
        assert_eq!(role(RowRole::Tree), None);
        assert_eq!(role(RowRole::Fold), Some("▾"));
        assert_eq!(role(RowRole::Role), Some(" ◎"));
        // Narrow, the title keeps its minimum: the mark stays right after it, the title is cut.
        let narrow = texts(
            &all[..1],
            Opts {
                width: Some(16),
                ..Opts::default()
            },
        );
        assert_eq!(narrow[0], "  1 ● Orche… ◎ ✶");
    }

    #[test]
    fn details_say_what_the_orchestrator_is_for_and_its_sessions_name_it_as_their_parent() {
        let orchestrator = sess("o", json!({"title": "Rework auth", "role": "orchestrator"}));
        let child = sess(
            "c",
            json!({"title": "Token storage", "parentSessionId": "o", "subSessionKind": "clean", "spawnedBySessionId": "o"}),
        );
        // Started by a command, top-level: who started it is a record only, not a details line.
        let started = sess("s", json!({"title": "Tests", "spawnedBySessionId": "c"}));
        let list = [orchestrator, child, started];
        let all = refs(&list);
        let of = |id: &str, width: usize| -> Vec<String> {
            let session = all.iter().copied().find(|session| session.id == id);
            line_texts(&session_details_with_parent(
                session, &all, width, 10, NOW, None, None, None, 0,
            ))
        };
        assert!(
            of("o", 48).contains(&"◎ orchestrator · plans and dispatches sessions".to_owned()),
            "{:?}",
            of("o", 48)
        );
        assert!(
            of("o", 20).contains(&"◎ orchestrator · pl…".to_owned()),
            "{:?}",
            of("o", 20)
        );
        // While plans it applied wait for your answer, it says so, and which key opens one.
        let waiting = |plans: usize| -> Vec<String> {
            let session = all.iter().copied().find(|session| session.id == "o");
            line_texts(&session_details_with_parent(
                session, &all, 48, 10, NOW, None, None, None, plans,
            ))
        };
        assert!(
            waiting(1).contains(&"◎ 1 plan waiting · P".to_owned()),
            "{:?}",
            waiting(1)
        );
        assert!(waiting(2).contains(&"◎ 2 plans waiting · P".to_owned()));
        assert!(
            of("c", 48)
                .iter()
                .any(|line| line.starts_with("↳ sub-session of ◎ Rework auth · ")),
            "{:?}",
            of("c", 48)
        );
        for id in ["c", "s"] {
            assert!(
                !of(id, 48).iter().any(|line| line.contains("started by")),
                "{id}: {:?}",
                of(id, 48)
            );
        }
    }

    #[test]
    fn details_name_the_session_a_top_level_fork_copied() {
        let list = fixture();
        let fork = SessionRecord {
            id: "top-fork".into(),
            parent_session_id: None,
            sub_session_kind: Some(SubSessionKind::Forked),
            forked_from_session_id: Some("a".into()),
            ..list[0].clone()
        };
        let gone = SessionRecord {
            id: "gone-fork".into(),
            forked_from_session_id: Some("removed".into()),
            ..fork.clone()
        };
        let mut all = refs(&list);
        all.extend([&fork, &gone]);
        let of = |session: &SessionRecord| {
            line_texts(&session_details_with_parent(
                Some(session),
                &all,
                48,
                10,
                NOW,
                None,
                None,
                None,
                0,
            ))
        };
        assert!(
            of(&fork).contains(&"⑂ fork of auth refactor · working".to_owned()),
            "{:?}",
            of(&fork)
        );
        // Its source no longer listed: no line.
        assert!(!of(&gone).iter().any(|line| line.contains("fork of")));
    }

    #[test]
    fn sidebar_header_counts() {
        let list = fixture();
        let all = refs(&list);
        let header = |width: usize, filter: SessionFilter, query: &str, shown: usize, sessions: &[&SessionRecord]| {
            sidebar_header(&SidebarHeaderInput {
                width,
                filter,
                query,
                shown,
                total: 7,
                all_sessions: sessions,
            })
        };
        let expect = |title: &str, label: &str, attention: &str, highlighted: bool| SidebarHeader {
            title: title.into(),
            label: label.into(),
            attention: attention.into(),
            unread: String::new(),
            highlighted,
        };
        // d needs input and e failed; an archived session needing attention is not counted.
        assert_eq!(
            header(30, SessionFilter::Active, "", 6, &all),
            expect("Sessions", "6", "! 2", false)
        );
        let archived_e = SessionRecord {
            archived_at: Some(ago(1)),
            ..all[4].clone()
        };
        assert_eq!(
            header(30, SessionFilter::Active, "", 6, &[all[0], &archived_e]),
            expect("Sessions", "6", "", false)
        );
        assert_eq!(
            header(30, SessionFilter::Archived, "", 1, &all),
            expect("Sessions", "archived 1/7", "! 2", true)
        );
        assert_eq!(
            header(30, SessionFilter::Active, "auth", 3, &all),
            expect("Sessions", "/auth 3/7", "! 2", true)
        );
        assert_eq!(
            header(30, SessionFilter::Attention, " auth ", 2, &[]),
            expect("Sessions", "attention /auth 2/7", "", true)
        );
        // Narrow: the title goes first, then the filter/search is cut; the count and attention stay.
        assert_eq!(
            header(20, SessionFilter::Archived, "", 1, &all),
            expect("", "archived 1/7", "! 2", true)
        );
        assert_eq!(
            header(20, SessionFilter::Active, "checkout flake", 1, &all),
            expect("", "/checkout… 1/7", "! 2", true)
        );
        assert_eq!(
            header(12, SessionFilter::Active, "checkout flake", 1, &all),
            expect("", "1/7", "! 2", true)
        );
        // Unread replies are counted apart from the sessions blocked on you; a read one is not counted.
        let replied = |id: &str, read: bool| {
            sess(
                id,
                json!({"attention": {"state": "response-ended", "event": "Stop", "at": ago(1)}, "replyRead": read}),
            )
        };
        let (unread, read) = (replied("r1", false), replied("r2", true));
        let mut sessions = all.clone();
        sessions.extend([&unread, &read]);
        assert_eq!(
            header(30, SessionFilter::Active, "", 6, &sessions),
            SidebarHeader {
                unread: "◆ 1".into(),
                ..expect("Sessions", "6", "! 2", false)
            }
        );
    }

    #[test]
    fn sidebar_details_shrink() {
        let list = fixture();
        let all = refs(&list);
        let by_id = |id: &str| *all.iter().find(|item| item.id == id).expect("listed");
        let details_in = |id: Option<&str>, width: usize, free: usize, sessions: &[&SessionRecord]| {
            let session = id.and_then(|id| sessions.iter().find(|item| item.id == id).copied());
            line_texts(&session_details(session, sessions, width, free, NOW, None, None))
        };
        let details = |id: &str, width: usize, free: usize| details_in(Some(id), width, free, &all);
        let rule = "─".repeat(30);
        assert_eq!(
            details("d", 30, 10),
            [
                rule.as_str(),
                "fix flaky checkout e2e test on",
                "CI",
                "◇ codex · needs input · 12m",
                "main checkout"
            ]
        );
        // Title to one line with four free rows, the location dropped with three, nothing below that or without a
        // selection.
        assert_eq!(
            details("d", 30, 4),
            [
                rule.as_str(),
                "fix flaky checkout e2e test o…",
                "◇ codex · needs input · 12m",
                "main checkout"
            ]
        );
        assert_eq!(
            details("d", 30, 3),
            [
                rule.as_str(),
                "fix flaky checkout e2e test o…",
                "◇ codex · needs input · 12m"
            ]
        );
        assert!(details("d", 30, 2).is_empty());
        assert!(details_in(None, 30, 10, &all).is_empty());
        // More than two lines of title: the second ends in ….
        assert_eq!(details("d", 12, 10)[1..3], ["fix flaky", "checkout e2…"]);
        // Worktree sessions: the branch (a sub-session without its own takes the workspace's), who shares it, Dev.
        assert_eq!(details("b", 48, 10)[2..], ["π pi · idle · 7m", "⎇ feat/auth ╎2 ▶"]);
        assert_eq!(
            details("c", 48, 10)[2..],
            ["✶ claude · exited · 42m", "⎇ feat/auth ╎2 ▶"]
        );
        assert_eq!(
            details("e", 48, 10)[2..],
            ["✶ claude · exited (failed) · 3h", "⎇ feat/billing"]
        );
        assert_eq!(
            details("f", 48, 10)[2..],
            ["✶ claude · exited · 2d", "⎇ docs/cleanup ✓ ▣"]
        );
        assert_eq!(
            details("g", 48, 10)[2..],
            ["π pi · starting · 5m", "preparing worktree"]
        );
        // Narrow: the agent's name goes before the age, the age before the state.
        assert_eq!(details("e", 20, 10)[3..], ["✶ exited (failed)", "⎇ feat/billing"]);
        assert_eq!(details("c", 20, 10)[2..], ["✶ exited · 42m", "⎇ feat/auth ╎2 ▶"]);
        // Markers are glyphs, kept by cutting a long branch; only below 8 columns for it are they dropped (… marks that
        // when it fits).
        assert_eq!(location_text(by_id("b"), &all, Some(13), None), "⎇ feat/… ╎2 ▶");
        assert_eq!(location_text(by_id("b"), &all, Some(12), None), "⎇ feat/auth");
        assert_eq!(location_text(by_id("b"), &all, Some(10), None), "⎇ feat/au…");
        let mut long_tree = auth();
        long_tree["id"] = json!("w8");
        long_tree["path"] = json!("/wt/long");
        long_tree["branch"] = json!("feature/a-very-long-branch");
        let long = sess("long", json!({"worktree": long_tree, "archivedAt": ago(1)}));
        assert_eq!(
            location_text::<&SessionRecord>(&long, &[], Some(20), None),
            "⎇ feature/a-very-… ▣"
        );
        let mut deleted_tree = auth();
        deleted_tree["id"] = json!("w9");
        deleted_tree["deletedAt"] = json!(ago(1));
        let deleted = sess(
            "z",
            json!({"title": "gone", "worktree": deleted_tree, "status": "exited", "exitReason": "interrupted"}),
        );
        let mut with_deleted = all.clone();
        with_deleted.push(&deleted);
        assert_eq!(
            details_in(Some("z"), 48, 10, &with_deleted)[2..],
            ["✶ claude · interrupted · 5m", "worktree deleted"]
        );
        let d2 = sess("d2", json!({}));
        let mut with_d2 = all.clone();
        with_d2.push(&d2);
        assert_eq!(location_text(by_id("d"), &with_d2, None, None), "main checkout ╎1");
        let main = sess(
            "main",
            json!({"worktree": {"mode": "attached", "path": "/repo", "isMain": true, "branch": "main"}}),
        );
        assert_eq!(location_text::<&SessionRecord>(&main, &[], None, None), "main checkout");
        let no_branch = sess(
            "nb",
            json!({"cwd": "/wt/x", "launchWorktreeRoot": "/wt/x", "worktree": {"mode": "none", "id": "w7"}}),
        );
        assert_eq!(
            location_text::<&SessionRecord>(&no_branch, &[], None, None),
            "worktree x"
        );
    }

    #[test]
    fn sidebar_details_attention_reason() {
        let asking = sess(
            "q",
            json!({"title": "auth", "attention": {"state": "needs-input", "event": "PreToolUse", "at": ago(2), "reason": {"kind": "question", "text": "asks: Should sessions live in Redis or Postgres?", "options": ["Redis", "Postgres"]}}}),
        );
        let details = |item: &SessionRecord, free: usize| {
            line_texts(&session_details(Some(item), &[item], 30, free, NOW, None, None))
        };
        let rule = "─".repeat(30);
        assert_eq!(
            details(&asking, 10),
            [
                rule.as_str(),
                "auth",
                "✶ claude · needs input · 2m",
                "asks: Should sessions live in",
                "Redis or Postgres?",
                "main checkout"
            ]
        );
        // Short of rows: one line, cut; then the location goes.
        assert_eq!(
            details(&asking, 5),
            [
                rule.as_str(),
                "auth",
                "✶ claude · needs input · 2m",
                "asks: Should sessions live in…",
                "main checkout"
            ]
        );
        assert_eq!(
            details(&asking, 4),
            [
                rule.as_str(),
                "auth",
                "✶ claude · needs input · 2m",
                "asks: Should sessions live in…"
            ]
        );
        let lines = session_details(Some(&asking), &[&asking], 30, 10, NOW, None, None);
        assert_eq!(lines[3][0].color, Some("yellow"));
        // A reply's last line is muted; an exited session's leftover reason is not shown.
        let said = sess(
            "m",
            json!({"title": "auth", "attention": {"state": "response-ended", "event": "Stop", "at": ago(2), "reason": {"kind": "message", "text": "said: Shall I push?"}}}),
        );
        assert_eq!(details(&said, 10)[3..4], ["said: Shall I push?"]);
        assert_eq!(
            session_details(Some(&said), &[&said], 30, 10, NOW, None, None)[3][0].color,
            Some("gray")
        );
        let exited = SessionRecord {
            status: SessionStatus::Exited,
            exit_reason: Some(ExitReason::Stopped),
            ..said.clone()
        };
        assert_eq!(details(&exited, 10)[3..], ["main checkout"]);
    }

    #[test]
    fn a_read_turn_whose_screen_keeps_working_is_background_work() {
        // Sub-agents still at work after the turn ended and its reply was read: Working, but not the agent's turn.
        let ended = json!({"state": "response-ended", "event": "Stop", "at": ago(1)});
        let background = sess(
            "s",
            json!({"attention": ended, "agentStatus": "active", "replyRead": true}),
        );
        assert_eq!(
            crate::session_sections::session_section(&background),
            crate::session_sections::SessionSection::Working
        );
        assert_eq!(status_glyph(&background, "⠋"), "◐");
        assert_eq!(status_words(&background), "background");
        assert_eq!(crate::display::status_label(Some(&background)), "background");
        // Unread, the reply comes first.
        let unread = sess("s", json!({"attention": ended, "agentStatus": "active"}));
        assert_eq!(status_glyph(&unread, "⠋"), "◆");
        assert_eq!(status_words(&unread), "unread reply");
        // Once the screen settles it is idle.
        let idle = sess(
            "s",
            json!({"attention": ended, "agentStatus": "idle", "replyRead": true}),
        );
        assert_eq!(
            crate::session_sections::session_section(&idle),
            crate::session_sections::SessionSection::Idle
        );
        assert_eq!(status_glyph(&idle, "⠋"), "●");
        assert_eq!(status_words(&idle), "idle");
    }

    #[test]
    fn sidebar_details_state_words_and_ages() {
        let words = |fields: Value| status_words(&sess("s", fields));
        assert_eq!(words(json!({})), "idle");
        assert_eq!(words(json!({"agentStatus": "active"})), "working");
        // Activity not known yet reads as starting.
        assert_eq!(words(json!({"agentStatus": "unknown"})), "starting");
        assert_eq!(
            words(
                json!({"attention": {"state": "unknown", "event": "SessionStart", "at": ago(1)}, "agentStatus": null})
            ),
            "starting"
        );
        assert_eq!(
            words(json!({"attention": {"state": "response-ended", "event": "Stop", "at": ago(1)}})),
            "unread reply"
        );
        assert_eq!(
            words(json!({"attention": {"state": "response-ended", "event": "Stop", "at": ago(1)}, "replyRead": true})),
            "idle"
        );
        assert_eq!(
            words(json!({"attention": {"state": "failed", "event": "StopFailure", "at": ago(1)}})),
            "failed"
        );
        assert_eq!(
            words(json!({"attention": {"state": "limited", "event": "StopFailure", "at": ago(1)}})),
            "rate-limited"
        );
        assert_eq!(words(json!({"status": "starting"})), "starting");
        assert_eq!(
            words(
                json!({"status": "exited", "exitReason": "stopped", "attention": {"state": "needs-input", "event": "x", "at": ago(1)}})
            ),
            "exited"
        );
        let since = |fields: Value| status_since(&sess("s", fields)).map(str::to_owned);
        assert_eq!(
            since(json!({"attention": {"state": "needs-input", "event": "x", "at": ago(12)}})),
            Some(ago(12))
        );
        assert_eq!(
            since(json!({"status": "exited", "attention": {"state": "needs-input", "event": "x", "at": ago(12)}})),
            Some(ago(5))
        );
        assert_eq!(
            since(json!({"agentStatusUpdatedAt": null, "updatedAt": ago(3)})),
            Some(ago(3))
        );
        let ages: Vec<String> = [
            0.0,
            59_999.0,
            60_000.0,
            59.0 * 60_000.0,
            3_600_000.0,
            23.0 * 3_600_000.0 + 1.0,
            86_400_000.0 * 3.0,
            -5.0,
            f64::NAN,
        ]
        .into_iter()
        .map(format_age)
        .collect();
        assert_eq!(ages, ["now", "now", "1m", "59m", "1h", "23h", "3d", "now", "now"]);
        // The next change of the shown age: the next minute, hour or day boundary.
        assert_eq!(ms_until_age_changes(30_000.0), 30_050.0);
        assert_eq!(ms_until_age_changes(90.0 * 60_000.0), 30.0 * 60_000.0 + 50.0);
        assert_eq!(ms_until_age_changes(-1.0), 60_000.0);
    }

    #[test]
    fn sidebar_done_marker() {
        // A worktree session merged and done, a main-checkout session only done, an archived done one, and a plain one.
        let mut both_tree = auth();
        both_tree["mergedAt"] = json!(ago(10));
        let both = sess(
            "both",
            json!({"title": "ship auth", "cwd": "/wt/auth", "worktree": both_tree, "doneAt": ago(3000), "status": "exited", "exitReason": "completed"}),
        );
        let main = sess("main", json!({"title": "tidy readme", "doneAt": ago(30)}));
        let archived = sess(
            "old",
            json!({"title": "old idea", "doneAt": ago(60), "archivedAt": ago(50), "status": "exited"}),
        );
        let plain_row = sess("plain", json!({"title": "plain"}));
        let list = [&both, &main, &archived, &plain_row];
        assert_eq!(
            texts(
                &list,
                Opts {
                    width: Some(34),
                    ..Opts::default()
                }
            ),
            [
                "  1 ○ ship auth              ✓ ☑ ✶",
                "  2 ● tidy readme              ☑ ✶",
                "  3 ○ old idea               ▣ ☑ ✶",
                "  4 ● plain                      ✶",
            ]
        );
        assert!(
            rows_of(&[&main], Opts::default())[0]
                .parts
                .iter()
                .any(|part| part.role == RowRole::Done && part.text == "☑")
        );
        // Narrow: ✓ goes first, then ☑, then ▣; the agent glyph stays.
        assert_eq!(
            texts(
                &[&both],
                Opts {
                    width: Some(14),
                    ..Opts::default()
                }
            ),
            ["  1 ○ shi… ☑ ✶"]
        );
        assert_eq!(
            texts(
                &[&both],
                Opts {
                    width: Some(12),
                    ..Opts::default()
                }
            ),
            ["  1 ○ shi… ✶"]
        );
        assert_eq!(
            texts(
                &[&archived],
                Opts {
                    width: Some(14),
                    ..Opts::default()
                }
            ),
            ["  1 ○ old… ▣ ✶"]
        );
        // Dimming: done rows are `done` (muted title), never archive-dimmed for it; archived rules win, the selected row
        // is neither.
        let flags = |filter: SessionFilter, selected: Option<&str>| -> Vec<String> {
            rows_of(
                &list,
                Opts {
                    filter: Some(filter),
                    selected,
                    ..Opts::default()
                },
            )
            .iter()
            .map(|row| {
                let flag = format!(
                    "{}{}",
                    if row.dimmed { "dim" } else { "" },
                    if row.done { "done" } else { "" }
                );
                if flag.is_empty() { "-".to_owned() } else { flag }
            })
            .collect()
        };
        assert_eq!(flags(SessionFilter::All, None), ["done", "done", "dim", "-"]);
        // The archived view dims nothing (it lists only archived sessions).
        assert_eq!(flags(SessionFilter::Archived, None), ["done", "done", "done", "-"]);
        assert_eq!(flags(SessionFilter::All, Some("main")), ["done", "-", "dim", "-"]);
        // Details: ☑ with its age after ✓, before ▣; ☑ alone within a minute or without a time.
        let detail = |item: &SessionRecord| {
            line_texts(&session_details(Some(item), &[item], 48, 10, NOW, None, None))
                .pop()
                .unwrap_or_default()
        };
        assert_eq!(detail(&both), "⎇ feat/auth ✓ ☑2d");
        assert_eq!(detail(&main), "main checkout ☑30m");
        assert_eq!(detail(&archived), "main checkout ☑1h ▣");
        let fresh = sess("x", json!({"doneAt": ago(0)}));
        assert_eq!(
            location_text::<&SessionRecord>(&fresh, &[], None, Some(NOW)),
            "main checkout ☑"
        );
        assert_eq!(location_text(&main, &[&main], None, None), "main checkout ☑");
        assert_eq!(location_text(&both, &[&both], Some(14), Some(NOW)), "⎇ feat/… ✓ ☑2d");
        // The row styles (partStyle) and the rendered Sidebar are the sidebar pane's (U2); the model's part: the done
        // row's flags and its roles.
        let rows = rows_of(
            &list,
            Opts {
                filter: Some(SessionFilter::All),
                ..Opts::default()
            },
        );
        assert!(rows[1].done && !rows[1].dimmed);
        assert_eq!(rows[1].color, "green");
        assert!(rows[2].dimmed && !rows[2].done);
    }

    #[test]
    fn attention_reason_lines_parity() {
        replay("sidebarModel/attentionReasonLines", |case: &Case| {
            Ok::<_, String>(attention_reason_lines(
                &partial_session(case.arg(0))?,
                arg_width(case, 1)?,
                arg_width(case, 2)?,
            ))
        });
    }

    #[test]
    fn a_session_relaunched_while_it_waited_on_you_says_so_until_read() {
        let mut session = partial_session(&serde_json::json!({
            "id": "s", "title": "task", "program": "claude", "command": "claude", "cwd": "/repo", "repoRoot": "/repo",
            "status": "exited", "agentStatusUpdatedAt": "1970-01-01T00:00:00.000Z",
            "createdAt": "1970-01-01T00:00:00.000Z", "updatedAt": "1970-01-01T00:00:00.000Z",
            "attention": {"state": "needs-input", "event": "PermissionRequest", "at": "1970-01-01T00:00:00.000Z",
                "reason": {"kind": "permission", "text": "wants to run: npm test"}},
        }))
        .expect("a session literal");
        crate::agent_signals::carry_over(&mut session);
        session.status = SessionStatus::Running;
        session.agent_status = Some(AgentActivityStatus::Idle);
        let details = |session: &SessionRecord, free: usize| -> Vec<String> {
            let session = crate::session_features::with_reply_read(session.clone());
            session_details(Some(&session), &[&session], 40, free, 60_000, None, None)
                .iter()
                .map(|line| line.iter().map(|part| part.text.as_str()).collect())
                .collect()
        };
        assert_eq!(session_section(&session), SessionSection::Unread);
        assert_eq!(
            details(&session, 6)[2..],
            [
                "✶ claude · unread reply · 1m".to_owned(),
                "was waiting on you before the restart".to_owned(),
                "wants to run: npm test".to_owned(),
                "main checkout".to_owned(),
            ]
        );
        // With room for one line, the note.
        assert_eq!(details(&session, 4)[3], "was waiting on you before the restart");
        // Read: idle, and it says neither.
        session.reply_read_at = Some("1970-01-01T00:00:30.000Z".into());
        let read = crate::session_features::with_reply_read(session.clone());
        assert_eq!(session_section(&read), SessionSection::Idle);
        assert_eq!(
            details(&session, 6)[2..],
            ["✶ claude · idle · 1m".to_owned(), "main checkout".to_owned()]
        );
    }

    #[test]
    fn a_relaunched_idle_session_has_been_idle_since_before_the_restart() {
        let mut session = partial_session(&serde_json::json!({
            "id": "s", "title": "task", "program": "claude", "command": "claude", "cwd": "/repo", "repoRoot": "/repo",
            "status": "exited", "agentStatusUpdatedAt": "1970-01-01T00:00:00.000Z",
            "createdAt": "1970-01-01T00:00:00.000Z", "updatedAt": "1970-01-01T00:00:00.000Z",
        }))
        .expect("a session literal");
        crate::agent_signals::carry_over(&mut session);
        session.status = SessionStatus::Running;
        session.agent_status = Some(AgentActivityStatus::Idle);
        session.agent_status_updated_at = Some("1970-01-01T01:00:00.000Z".into());
        assert_eq!(status_since(&session), Some("1970-01-01T00:00:00.000Z"));
        // Busy again: since then.
        session.agent_status = Some(AgentActivityStatus::Active);
        assert_eq!(status_since(&session), Some("1970-01-01T01:00:00.000Z"));
    }

    #[test]
    fn details_show_the_line_its_steps_and_the_notes_open_checklist_items() {
        let with_notes = partial_session(&serde_json::json!({
            "id": "s", "title": "task", "program": "claude", "command": "claude", "cwd": "/repo", "repoRoot": "/repo",
            "status": "running", "agentStatus": "idle",
            "createdAt": "1970-01-01T00:00:00.000Z", "updatedAt": "1970-01-01T00:00:00.000Z",
            "notes": "- [ ] a\n- [ ] b\n- [x] c",
        }))
        .expect("a session literal");
        let line = DetailTask {
            title: "Token storage".into(),
            done: false,
            steps: Some(LineCount { ticked: 1, total: 3 }),
        };
        let details = |free: usize, task: Option<&DetailTask>| -> Vec<String> {
            session_details(Some(&with_notes), &[&with_notes], 30, free, 0, None, task)
                .iter()
                .map(|line| line.iter().map(|part| part.text.as_str()).collect())
                .collect()
        };
        let rule = "─".repeat(30);
        let full: Vec<String> = vec![
            rule.clone(),
            "task".into(),
            "✶ claude · idle · now".into(),
            "main checkout".into(),
            "◆ Token storage 1/3".into(),
            "☐ 2 open".into(),
        ];
        assert_eq!(details(6, Some(&line)), full);
        // The checklist line goes first, then the line.
        assert_eq!(details(5, Some(&line)), full[..5].to_vec());
        assert_eq!(details(4, Some(&line)), full[..4].to_vec());
        // A ticked line says so; a long title gives way to the count.
        let ticked = DetailTask {
            title: "A rather long line title that will not fit".into(),
            done: true,
            steps: Some(LineCount { ticked: 3, total: 3 }),
        };
        assert_eq!(details(6, Some(&ticked))[4], "◆ A rather long line ti… ✓ 3/3");
        // No line: no `◆` row.
        assert_eq!(details(6, None)[4], "☐ 2 open");
    }

    /// A managed worktree `w-<name>` at `/wt/<name>` on `feat/<name>`, with `fields` added.
    fn linked(name: &str, fields: Value) -> Value {
        let mut worktree = json!({
            "mode": "managed", "id": format!("w-{name}"), "path": format!("/wt/{name}"), "branch": format!("feat/{name}"),
        });
        if let (Some(worktree), Some(fields)) = (worktree.as_object_mut(), fields.as_object()) {
            worktree.extend(fields.clone());
        }
        worktree
    }

    /// The target fields of a worktree stacked on `w-<parent>`.
    fn on(parent: &str) -> Value {
        json!({"targetWorktreeId": format!("w-{parent}"), "targetBranch": format!("feat/{parent}")})
    }

    /// `<name>`, a clean sub-session of `parent` in a worktree of its own (`worktree`).
    fn child(name: &str, parent: &str, worktree: Value) -> SessionRecord {
        sess(
            name,
            json!({"parentSessionId": parent, "subSessionKind": "clean", "cwd": format!("/wt/{name}"), "worktree": worktree}),
        )
    }

    /// `auth` with a sub-session in its own worktree (`notes`) and three worktrees stacked on it, `tokens` merged.
    /// `refresh` was stacked on `tokens` and moved up to `auth` when `tokens` was merged.
    fn stack() -> Vec<SessionRecord> {
        let merged = |name: &str| {
            let mut fields = on("auth");
            fields["mergedAt"] = json!(ago(30));
            linked(name, fields)
        };
        vec![
            sess(
                "auth",
                json!({"cwd": "/wt/auth", "worktree": linked("auth", json!({}))}),
            ),
            sess(
                "notes",
                json!({"parentSessionId": "auth", "subSessionKind": "clean", "cwd": "/wt/auth", "worktree": {"mode": "none", "id": "w-auth"}}),
            ),
            child("tokens", "auth", merged("tokens")),
            child(
                "refresh",
                "tokens",
                linked(
                    "refresh",
                    json!({"targetWorktreeId": "w-auth", "targetBranch": "feat/auth", "retargetedFrom": "feat/tokens"}),
                ),
            ),
            child("login", "auth", linked("login", on("auth"))),
            child("oauth", "auth", linked("oauth", on("auth"))),
        ]
    }

    fn integrated(row: &SidebarRow) -> Option<String> {
        row.parts
            .iter()
            .find(|part| part.role == RowRole::Integrated)
            .map(|part| part.text.clone())
    }

    #[test]
    fn a_worktree_counts_the_worktrees_stacked_directly_on_it_that_are_merged_in() {
        let list = stack();
        let all = refs(&list);
        let of = |all: &[&SessionRecord], id: &str| {
            stacked_children_in(all.iter().find(|session| session.id == id).unwrap(), all)
        };
        // tokens is in; login, oauth and refresh (moved up from tokens) are not.
        assert_eq!(of(&all, "auth"), Some((1, 4)));
        // A sub-session in auth's worktree reads its worktree's count; nothing is stacked on the leaves.
        assert_eq!(of(&all, "notes"), Some((1, 4)));
        assert_eq!(of(&all, "login"), None);
        // Deleted without being merged: gone. Merged, then deleted (cleaned up): still in.
        let mut more = list.clone();
        more.push(child("dropped", "auth", {
            let mut fields = on("auth");
            fields["deletedAt"] = json!(ago(10));
            linked("dropped", fields)
        }));
        more.push(child("shipped", "auth", {
            let mut fields = on("auth");
            fields["mergedAt"] = json!(ago(20));
            fields["deletedAt"] = json!(ago(10));
            linked("shipped", fields)
        }));
        // Two sessions in login's worktree count it once; one stacked on login is login's, not auth's.
        more.push(child("login-2", "login", linked("login", on("auth"))));
        more.push(child("login-tests", "login", linked("login-tests", on("login"))));
        // Moved away from auth (auth's own target was merged): it targets another worktree and drops out.
        more.push(child(
            "moved",
            "auth",
            linked(
                "moved",
                json!({"targetWorktreeId": "w-root", "targetBranch": "feat/root", "retargetedFrom": "feat/auth"}),
            ),
        ));
        let more = refs(&more);
        assert_eq!(of(&more, "auth"), Some((2, 5)));
        assert_eq!(of(&more, "login"), Some((0, 1)));
        // A deleted worktree, or the main checkout, has nothing stacked on it to count.
        let deleted = SessionRecord {
            worktree: Some(serde_json::from_value(linked("auth", json!({"deletedAt": ago(1)}))).unwrap()),
            ..list[0].clone()
        };
        assert_eq!(stacked_children_in(&deleted, &all), None);
    }

    #[test]
    fn a_parents_row_shows_how_many_of_its_stacked_worktrees_are_in_once_per_worktree() {
        let list = stack();
        let all = refs(&list);
        let rows = rows_of(&all, Opts::default());
        let marks: Vec<Option<String>> = rows.iter().map(integrated).collect();
        // On auth's row only: not on notes (in auth's worktree, under it), not on the stacked children.
        assert_eq!(marks, [Some("1/4 in".into()), None, None, None, None, None]);
        // At sidebar widths of 37 and 40 (rows of 34 and 37 columns) the title keeps most of the row.
        let at = |width: usize| {
            texts(
                &all[..1],
                Opts {
                    all: Some(&all),
                    width: Some(width),
                    ..Opts::default()
                },
            )
        };
        assert_eq!(at(34), ["  1 ● auth              1/4 in ▾ ✶"]);
        assert_eq!(at(37), ["  1 ● auth                 1/4 in ▾ ✶"]);
        // Another top-level session that joined auth's worktree: the first listed carries it.
        let mut joined = list.clone();
        joined.push(sess(
            "review",
            json!({"cwd": "/wt/auth", "worktree": {"mode": "attached", "id": "w-auth", "path": "/wt/auth"}}),
        ));
        let joined = refs(&joined);
        let marks: Vec<Option<String>> = rows_of(&joined, Opts::default()).iter().map(integrated).collect();
        assert_eq!(marks[0].as_deref(), Some("1/4 in"));
        assert_eq!(marks[6], None);
        // The archived view lists only archived sessions: there an archived sub-session in the worktree carries it.
        let mut archived = list.clone();
        archived[1].archived_at = Some(ago(1));
        let archived = refs(&archived);
        let rows = rows_of(
            &archived[1..2],
            Opts {
                all: Some(&archived),
                filter: Some(SessionFilter::Archived),
                ..Opts::default()
            },
        );
        assert_eq!(integrated(&rows[0]).as_deref(), Some("1/4 in"));
    }

    #[test]
    fn the_stacked_count_gives_way_first_on_a_narrow_row() {
        let list = stack();
        let all = refs(&list);
        assert_eq!(DROP_ORDER[1], RowRole::Integrated);
        let row = |width: usize| {
            texts(
                &all[..1],
                Opts {
                    all: Some(&all),
                    width: Some(width),
                    ..Opts::default()
                },
            )[0]
            .clone()
        };
        assert_eq!(row(21), "  1 ● auth 1/4 in ▾ ✶");
        // One column less and the title would go under its minimum: the count goes, the title stays whole.
        assert_eq!(row(20), "  1 ● auth       ▾ ✶");
    }

    #[test]
    fn details_say_where_a_stacked_worktree_merges_and_where_it_moved_from() {
        let list = stack();
        let all = refs(&list);
        let lines = |session: &SessionRecord, all: &[&SessionRecord]| {
            line_texts(&session_details_with_parent(
                Some(session),
                all,
                34,
                10,
                NOW,
                None,
                None,
                None,
                0,
            ))
        };
        let find = |id: &str| all.iter().copied().find(|session| session.id == id).unwrap();
        let target = |lines: Vec<String>| lines.into_iter().find(|line| line.starts_with("→ "));
        assert_eq!(target(lines(find("login"), &all)).as_deref(), Some("→ into feat/auth"));
        assert_eq!(
            target(lines(find("refresh"), &all)).as_deref(),
            Some("→ into feat/auth (was feat/tokens)")
        );
        // Moved up with nothing left to stack on: it merges into the launch checkout. Narrower, `into` goes first.
        let flat = child("flat", "auth", linked("flat", json!({"retargetedFrom": "feat/auth"})));
        let wide = line_texts(&session_details_with_parent(
            Some(&flat),
            &[&flat],
            40,
            10,
            NOW,
            None,
            None,
            None,
            0,
        ));
        assert_eq!(target(wide).as_deref(), Some("→ into launch checkout (was feat/auth)"));
        assert_eq!(
            target(lines(&flat, &[&flat])).as_deref(),
            Some("→ launch checkout (was feat/auth)")
        );
        // A worktree that was always flat, a session without one and a deleted worktree say nothing.
        assert_eq!(target(lines(find("auth"), &all)), None);
        assert_eq!(target(lines(&sess("plain", json!({})), &all)), None);
        let deleted = child("gone", "auth", {
            let mut fields = on("auth");
            fields["deletedAt"] = json!(ago(1));
            linked("gone", fields)
        });
        assert_eq!(target(lines(&deleted, &[&deleted])), None);
        // Cut to the width, the target first.
        let narrow = line_texts(&session_details_with_parent(
            Some(find("refresh")),
            &all,
            16,
            10,
            NOW,
            None,
            None,
            None,
            0,
        ));
        assert!(narrow.iter().any(|line| line == "→ feat/auth (wa…"), "{narrow:?}");
    }

    #[test]
    fn a_parents_details_spell_out_its_stacked_count_in_a_spare_row() {
        let list = stack();
        let all = refs(&list);
        let details = |rows: usize| {
            line_texts(&session_details_with_parent(
                Some(all[0]),
                &all,
                34,
                rows,
                NOW,
                None,
                None,
                None,
                0,
            ))
        };
        assert_eq!(
            details(10),
            [
                "─".repeat(34).as_str(),
                "auth",
                "✶ claude · idle · 5m",
                "⎇ feat/auth",
                "1 of 4 stacked worktrees in",
            ]
        );
        // Without a row to spare it is the line left out.
        assert_eq!(details(4), details(10)[..4].to_vec());
    }
}
