//! Orchestrator plans (`deckhand plan check|apply`, not in the TS): the JSON an orchestrator writes, validated against
//! the repository's sessions and tasks, ordered for creation (parents first) and summarised for the confirmation.
//!
//! ```json
//! {"sessions": [{"key": "auth", "title": "Auth rework", "prompt": "…", "agent": "claude", "parent": null,
//!                "worktree": "new", "base": null, "flat": false, "task": null},
//!               {"key": "tokens", "title": "Token storage", "prompt": "…", "parent": "auth"}],
//!  "tasks": [{"title": "Remove legacy endpoint", "details": "After Auth rework merges: …"}],
//!  "brief": "What was agreed: …"}
//! ```
//!
//! An orchestrator's plan ([`PlanContext::orchestrator`]) belongs to its idea: entries without a parent become the
//! orchestrator's sub-sessions, tasks become lines under the idea's line and `brief` is that line's brief. Run by
//! hand, entries without a parent are top-level, tasks go to the backlog, and there is no idea for a brief.
//!
//! `worktree` is `new` (the default), `same` (the parent's worktree), `none` (the launch checkout) or the absolute path
//! of a worktree the repository already has, which validates as [`PlanWorktree::Existing`] with that worktree's path
//! as Git lists it.
//!
//! Validation reports every problem at once, each naming its entry, so a plan is fixed in one go. Nothing here does
//! I/O: what it needs from Git and the daemon comes in [`PlanContext`].

use std::collections::{HashMap, HashSet};

use deckhand_protocol::data::{
    Plan, PlanOutcome, PlanSession, PlanStatus, PlanSummary, PlanSummaryEntry, PlanTask, PlanWorktree, ProgramKey,
    SessionRecord, SessionStatus, SessionWorktreeMode, Task, WorktreeMode,
};
use serde_json::{Map, Value};

use crate::agent_model::{agent_with_model, check_model};
use crate::jsstr::{js_collapse_whitespace, js_len, js_trim};
use crate::notes::{MAX_NOTES_CHARS, MAX_NOTES_LABEL};

/// The longest session title the daemon takes (UTF-16 units).
pub const MAX_TITLE: usize = 64;

/// The keys a plan may have.
pub const PLAN_KEYS: &[&str] = &["sessions", "tasks", "brief"];

/// The keys a plan session may have.
pub const SESSION_KEYS: &[&str] = &[
    "key", "title", "prompt", "agent", "model", "effort", "parent", "worktree", "base", "flat", "task",
];

/// The keys a plan task may have.
pub const TASK_KEYS: &[&str] = &["title", "details"];

/// What validation needs besides the plan.
#[derive(Clone, Copy, Debug)]
pub struct PlanContext<'a> {
    /// The repository's sessions (with their paths projected, as the daemon holds them).
    pub sessions: &'a [SessionRecord],
    /// The repository's lines, at every depth (a session may start on any open line nobody is on).
    pub tasks: &'a [Task],
    /// The repository's `defaultAgent`.
    pub default_agent: Option<ProgramKey>,
    /// For existing sessions: the branch a new worktree under them stacks on (their live linked worktree's branch).
    pub stack_branches: &'a HashMap<String, String>,
    /// `base` values that name no commit in the repository.
    pub missing_bases: &'a [String],
    /// The `worktree` paths the plan names that are worktrees of the repository, by the text the plan gives (a path
    /// it names that is missing here is not one).
    pub existing_worktrees: &'a HashMap<String, ExistingWorktree>,
    /// The orchestrator applying (or checking) the plan, whose idea it belongs to; `None` run by hand, or from a
    /// session that is not an orchestrator.
    pub orchestrator: Option<&'a SessionRecord>,
}

/// A worktree of the repository a plan session can join (`"worktree": "<path>"`), as `git worktree list` gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExistingWorktree {
    pub path: String,
    /// Empty when its HEAD is detached.
    pub branch: String,
    /// The branch a new worktree under a session there stacks on: its branch, unless it is the main checkout, is
    /// detached or Deckhand marked it merged (a session there gets no stack target then).
    pub stack_branch: Option<String>,
}

/// Whether a plan's `worktree` names a worktree by its path rather than a mode: absolute, or under `~/`.
pub fn is_worktree_path(value: &str) -> bool {
    value.starts_with('/') || value.starts_with("~/")
}

/// A validated plan session's parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanParent {
    /// Another session of the plan, by its index in [`ValidPlan::plan`] (always earlier).
    Entry(usize),
    /// An existing session, by its full ID.
    Session(String),
}

/// A plan that passed validation (a session's parent `None`: top-level, or in an orchestrator's plan under the
/// orchestrator): sessions in creation order (each after its parent), their parents resolved, and
/// the summary (its sessions in the same order).
#[derive(Clone, Debug, PartialEq)]
pub struct ValidPlan {
    pub plan: Plan,
    pub parents: Vec<Option<PlanParent>>,
    pub summary: PlanSummary,
}

/// A plan session as read, before its parent is resolved.
#[derive(Clone, Debug, Default)]
struct Entry {
    label: String,
    key: Option<String>,
    title: Option<String>,
    prompt: Option<String>,
    agent: Option<ProgramKey>,
    model: Option<String>,
    effort: Option<String>,
    parent: Option<String>,
    worktree: Option<PlanWorktree>,
    /// For worktree `existing`: the path as the plan gives it.
    worktree_path: Option<String>,
    base: Option<String>,
    flat: Option<bool>,
    task: Option<String>,
}

/// A parent as named, resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Named {
    Entry(usize),
    Session(String),
}

/// `text` with its first letter lowered, to follow an entry's label (`sessions[0] (auth): the model …`).
fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |first| first.to_lowercase().chain(chars).collect())
}

/// `sessions[1] (tokens)`.
fn label(index: usize, key: Option<&str>) -> String {
    match key {
        Some(key) => format!("sessions[{index}] ({key})"),
        None => format!("sessions[{index}]"),
    }
}

/// A string field: absent and `null` are none; anything but text is a problem.
fn text_field(object: &Map<String, Value>, name: &str, at: &str, problems: &mut Vec<String>) -> Option<String> {
    match object.get(name) {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => {
            problems.push(format!("{at}: {name} must be text"));
            None
        }
    }
}

/// Keys of `object` not in `allowed`.
fn unknown_keys(object: &Map<String, Value>, allowed: &[&str], at: &str, problems: &mut Vec<String>) {
    for key in object.keys().filter(|key| !allowed.contains(&key.as_str())) {
        problems.push(format!("{at}: unknown key \"{key}\" (allowed: {})", allowed.join(", ")));
    }
}

/// The item whose ID is `id`, or the only one it is a prefix of; `Err` says why not.
fn find_by_id<'a, T>(id: &str, items: &'a [T], id_of: impl Fn(&T) -> &str) -> Result<&'a T, &'static str> {
    if let Some(exact) = items.iter().find(|item| id_of(item) == id) {
        return Ok(exact);
    }
    let mut matches = items
        .iter()
        .filter(|item| !id.is_empty() && id_of(item).starts_with(id));
    match (matches.next(), matches.next()) {
        (Some(only), None) => Ok(only),
        (Some(_), Some(_)) => Err("ambiguous"),
        _ => Err("missing"),
    }
}

/// A session's path (`parent / child`).
fn path_of(session: &SessionRecord) -> &str {
    session.path_title.as_deref().unwrap_or(&session.title)
}

/// Reads one plan session, adding what is wrong with it to `problems`.
fn read_session(index: usize, value: &Value, problems: &mut Vec<String>) -> Entry {
    let Some(object) = value.as_object() else {
        problems.push(format!("{}: must be an object", label(index, None)));
        return Entry {
            label: label(index, None),
            ..Entry::default()
        };
    };
    let key = match object.get("key") {
        Some(Value::String(key)) if !js_trim(key).is_empty() => Some(js_trim(key).to_owned()),
        _ => None,
    };
    let at = label(index, key.as_deref());
    if key.is_none() {
        problems.push(format!(
            "{at}: key is required (a short name other sessions use as their parent)"
        ));
    }
    unknown_keys(object, SESSION_KEYS, &at, problems);
    let title = text_field(object, "title", &at, problems).map(|title| js_collapse_whitespace(js_trim(&title)));
    match title.as_deref() {
        None | Some("") => problems.push(format!("{at}: title is required")),
        Some(title) if js_len(title) > MAX_TITLE => {
            problems.push(format!("{at}: title is longer than {MAX_TITLE} characters"));
        }
        Some(_) => {}
    }
    let prompt = text_field(object, "prompt", &at, problems);
    if prompt.as_deref().is_none_or(|prompt| js_trim(prompt).is_empty()) {
        problems.push(format!(
            "{at}: prompt is required (the session's complete brief, sent as its first message)"
        ));
    }
    let agent = text_field(object, "agent", &at, problems).and_then(|agent| {
        let found = ProgramKey::ALL
            .iter()
            .copied()
            .find(|program| program.as_str() == agent);
        if found.is_none() {
            problems.push(format!("{at}: unknown agent \"{agent}\" (claude, codex, pi or agy)"));
        }
        found
    });
    // A mode, or an existing worktree's path (`existing` is how a validated plan records that, not a mode to write).
    let worktree_text = text_field(object, "worktree", &at, problems);
    let worktree_path = worktree_text.clone().filter(|value| is_worktree_path(value));
    let worktree = worktree_text.and_then(|mode| {
        if worktree_path.is_some() {
            return Some(PlanWorktree::Existing);
        }
        let found = [PlanWorktree::New, PlanWorktree::Same, PlanWorktree::None]
            .into_iter()
            .find(|known| known.as_str() == mode);
        if found.is_none() {
            problems.push(format!(
                "{at}: unknown worktree \"{mode}\" (new, same, none or an existing worktree's absolute path)"
            ));
        }
        found
    });
    let flat = match object.get("flat") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(flat)) => Some(*flat),
        Some(_) => {
            problems.push(format!("{at}: flat must be true or false"));
            None
        }
    };
    Entry {
        label: at.clone(),
        key,
        title,
        prompt,
        agent,
        model: text_field(object, "model", &at, problems),
        effort: text_field(object, "effort", &at, problems),
        parent: text_field(object, "parent", &at, problems).filter(|parent| !parent.is_empty()),
        worktree,
        worktree_path,
        base: text_field(object, "base", &at, problems).filter(|base| !base.is_empty()),
        flat,
        task: text_field(object, "task", &at, problems).filter(|task| !task.is_empty()),
    }
}

/// Reads one plan task.
fn read_task(index: usize, value: &Value, problems: &mut Vec<String>) -> Option<PlanTask> {
    let at = format!("tasks[{index}]");
    let Some(object) = value.as_object() else {
        problems.push(format!("{at}: must be an object"));
        return None;
    };
    unknown_keys(object, TASK_KEYS, &at, problems);
    let title = text_field(object, "title", &at, problems)
        .map(|title| js_collapse_whitespace(js_trim(&title)))
        .filter(|title| !title.is_empty());
    if title.is_none() {
        problems.push(format!("{at}: title is required"));
    }
    let details = text_field(object, "details", &at, problems).filter(|details| !js_trim(details).is_empty());
    title.map(|title| PlanTask { title, details })
}

/// What a new worktree under a session stacks on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Stack {
    /// Nothing: it is flat.
    Flat,
    /// The new branch of the plan session with this title (created by the plan).
    NewBranch(String),
    /// An existing branch.
    Branch(String),
}

/// Validates `raw` (the plan JSON) against the repository (see the module docs for the format). Every problem is
/// reported, each naming its entry.
pub fn validate_plan(raw: &Value, cx: &PlanContext<'_>) -> Result<ValidPlan, Vec<String>> {
    let mut problems = Vec::new();
    let Some(top) = raw.as_object() else {
        return Err(vec![
            "the plan must be a JSON object with \"sessions\" and \"tasks\"".to_owned(),
        ]);
    };
    unknown_keys(top, PLAN_KEYS, "the plan", &mut problems);
    let list = |name: &str, problems: &mut Vec<String>| match top.get(name) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(_) => {
            problems.push(format!("the plan: {name} must be a list"));
            Vec::new()
        }
    };
    let raw_sessions = list("sessions", &mut problems);
    let raw_tasks = list("tasks", &mut problems);
    let brief = text_field(top, "brief", "the plan", &mut problems).filter(|brief| !js_trim(brief).is_empty());
    if let Some(brief) = brief.as_deref() {
        if cx.orchestrator.is_none() {
            problems.push(
                "the plan: brief is the idea's brief, so only an orchestrator's plan has one (leave it out)".to_owned(),
            );
        }
        if js_len(brief) > MAX_NOTES_CHARS {
            problems.push(format!("the plan: brief is longer than {MAX_NOTES_LABEL}"));
        }
    }
    if raw_sessions.is_empty() && raw_tasks.is_empty() && brief.is_none() && problems.is_empty() {
        problems.push("the plan has no sessions and no tasks".to_owned());
    }
    let entries: Vec<Entry> = raw_sessions
        .iter()
        .enumerate()
        .map(|(index, value)| read_session(index, value, &mut problems))
        .collect();
    // A model and effort are checked against the agent the session gets (its own, else the repository's default).
    for entry in &entries {
        let agent = entry.agent.unwrap_or(cx.default_agent.unwrap_or(ProgramKey::Claude));
        if let Err(problem) = check_model(agent, entry.model.as_deref(), entry.effort.as_deref()) {
            problems.push(format!("{}: {}", entry.label, lower_first(&problem)));
        }
    }
    let tasks: Vec<PlanTask> = raw_tasks
        .iter()
        .enumerate()
        .filter_map(|(index, value)| read_task(index, value, &mut problems))
        .collect();

    // Keys are unique.
    let mut by_key: HashMap<&str, usize> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let Some(key) = entry.key.as_deref() else { continue };
        if let Some(first) = by_key.get(key) {
            problems.push(format!(
                "{}: key \"{key}\" is already used by sessions[{first}]",
                entry.label
            ));
        } else {
            by_key.insert(key, index);
        }
    }

    // Parents: a key of this plan, else an existing session of the repository (any of them: the user confirms).
    let named: Vec<Option<Named>> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let parent = entry.parent.as_deref()?;
            if let Some(&found) = by_key.get(parent) {
                if found == index {
                    problems.push(format!("{}: its parent is itself", entry.label));
                    return None;
                }
                return Some(Named::Entry(found));
            }
            match find_by_id(parent, cx.sessions, |session| &session.id) {
                Ok(session) => Some(Named::Session(session.id.clone())),
                Err("ambiguous") => {
                    problems.push(format!(
                        "{}: parent \"{parent}\" is the start of more than one session ID; give more of it",
                        entry.label
                    ));
                    None
                }
                Err(_) => {
                    problems.push(format!(
                        "{}: parent \"{parent}\" is neither a key in this plan nor a session of this repository (see \
                         deckhand ls)",
                        entry.label
                    ));
                    None
                }
            }
        })
        .collect();

    // No loops through parents: each loop is reported once, at its first entry.
    let mut in_loop: HashSet<usize> = HashSet::new();
    for start in 0..entries.len() {
        if in_loop.contains(&start) {
            continue;
        }
        let mut chain = vec![start];
        let mut at = start;
        while let Some(Named::Entry(next)) = named.get(at).cloned().flatten() {
            if let Some(position) = chain.iter().position(|seen| *seen == next) {
                let cycle: Vec<usize> = chain[position..].to_vec();
                if cycle.iter().all(|index| !in_loop.contains(index)) {
                    let keys: Vec<&str> = cycle
                        .iter()
                        .chain(std::iter::once(&next))
                        .map(|index| entries[*index].key.as_deref().unwrap_or("?"))
                        .collect();
                    problems.push(format!(
                        "{}: parents go round in a loop ({})",
                        entries[cycle[0]].label,
                        keys.join(" → ")
                    ));
                    in_loop.extend(cycle);
                }
                break;
            }
            chain.push(next);
            at = next;
        }
    }

    // Worktree modes, bases, flat and tasks.
    let mut used_tasks: HashMap<String, usize> = HashMap::new();
    let mut resolved_tasks: Vec<Option<(String, String)>> = vec![None; entries.len()];
    for (index, entry) in entries.iter().enumerate() {
        let worktree = entry.worktree.unwrap_or(PlanWorktree::New);
        let has_parent = entry.parent.is_some();
        if worktree == PlanWorktree::Same && !has_parent {
            problems.push(format!(
                "{}: worktree \"same\" needs a parent (it runs in its parent's worktree)",
                entry.label
            ));
        }
        if let Some(path) = entry.worktree_path.as_deref()
            && !cx.existing_worktrees.contains_key(path)
        {
            problems.push(format!(
                "{}: worktree \"{path}\" is not a worktree of this repository (see git worktree list)",
                entry.label
            ));
        }
        if worktree != PlanWorktree::New {
            if entry.base.is_some() {
                problems.push(format!("{}: base applies only to worktree \"new\"", entry.label));
            }
            if entry.flat.is_some() {
                problems.push(format!("{}: flat applies only to worktree \"new\"", entry.label));
            }
        }
        if let Some(base) = entry.base.as_deref()
            && cx.missing_bases.iter().any(|missing| missing == base)
        {
            problems.push(format!(
                "{}: base \"{base}\" is not a branch or commit of this repository",
                entry.label
            ));
        }
        let Some(task_id) = entry.task.as_deref() else { continue };
        match find_by_id(task_id, cx.tasks, |task| &task.id) {
            Err("ambiguous") => problems.push(format!(
                "{}: task \"{task_id}\" is the start of more than one task ID; give more of it",
                entry.label
            )),
            Err(_) => problems.push(format!(
                "{}: no task \"{task_id}\" (see deckhand task list)",
                entry.label
            )),
            Ok(task) if task.done => {
                problems.push(format!("{}: task \"{}\" is done", entry.label, task.title));
            }
            Ok(task)
                if task.meta.wt.as_deref().is_some_and(|wt| !wt.is_empty())
                    || task.meta.s.as_deref().is_some_and(|s| !s.is_empty()) =>
            {
                problems.push(format!(
                    "{}: task \"{}\" is already being worked on",
                    entry.label, task.title
                ));
            }
            Ok(task) => {
                if let Some(first) = used_tasks.get(&task.id) {
                    problems.push(format!(
                        "{}: task \"{}\" is already started by sessions[{first}]",
                        entry.label, task.title
                    ));
                } else {
                    used_tasks.insert(task.id.clone(), index);
                    resolved_tasks[index] = Some((task.id.clone(), task.title.clone()));
                }
            }
        }
    }

    if !problems.is_empty() {
        return Err(problems);
    }

    // Tree order: roots in plan order (top-level, or under an existing session), each followed by its children.
    let mut order = Vec::with_capacity(entries.len());
    let mut depths = vec![0u32; entries.len()];
    fn visit(at: usize, depth: u32, named: &[Option<Named>], order: &mut Vec<usize>, depths: &mut [u32]) {
        order.push(at);
        depths[at] = depth;
        for (child, parent) in named.iter().enumerate() {
            if *parent == Some(Named::Entry(at)) {
                visit(child, depth + 1, named, order, depths);
            }
        }
    }
    for (index, parent) in named.iter().enumerate() {
        if !matches!(parent, Some(Named::Entry(_))) {
            visit(index, 0, &named, &mut order, &mut depths);
        }
    }
    let position: HashMap<usize, usize> = order.iter().enumerate().map(|(at, index)| (*index, at)).collect();

    // Paths, for clashes with active sessions and between siblings. In an orchestrator's plan, a root goes under it.
    let mut paths: Vec<String> = vec![String::new(); entries.len()];
    for &index in &order {
        let title = entries[index].title.clone().unwrap_or_default();
        paths[index] = match &named[index] {
            None => match cx.orchestrator {
                Some(orchestrator) => format!("{} / {title}", path_of(orchestrator)),
                None => title,
            },
            Some(Named::Entry(parent)) => format!("{} / {title}", paths[*parent]),
            Some(Named::Session(id)) => {
                let parent = cx.sessions.iter().find(|session| session.id == *id);
                format!("{} / {title}", parent.map(path_of).unwrap_or_default())
            }
        };
    }
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for &index in &order {
        let path = paths[index].as_str();
        if let Some(first) = seen.get(path) {
            problems.push(format!(
                "{}: sessions[{first}] has the same name under the same parent (\"{path}\")",
                entries[index].label
            ));
            continue;
        }
        seen.insert(path, index);
        if cx
            .sessions
            .iter()
            .any(|session| session.status != SessionStatus::Exited && path_of(session) == path)
        {
            problems.push(format!(
                "{}: an active session named \"{path}\" already exists in this repository",
                entries[index].label
            ));
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }

    let agent_default = cx.default_agent.unwrap_or(ProgramKey::Claude);
    let mut sessions = Vec::with_capacity(order.len());
    let mut parents = Vec::with_capacity(order.len());
    let mut summary_entries = Vec::with_capacity(order.len());
    // How a new worktree under each entry stacks: on its own new branch (its title), on an existing branch, or not.
    let mut child_stack: HashMap<usize, Stack> = HashMap::new();
    for &index in &order {
        let entry = &entries[index];
        let worktree = entry.worktree.unwrap_or(PlanWorktree::New);
        let parent = named[index].clone();
        let session_parent = match &parent {
            Some(Named::Session(id)) => cx.sessions.iter().find(|session| session.id == *id),
            _ => None,
        };
        let inherited = |parent: &Option<Named>| match parent {
            Some(Named::Entry(parent)) => child_stack.get(parent).cloned().unwrap_or(Stack::Flat),
            Some(Named::Session(id)) => match cx.stack_branches.get(id) {
                Some(branch) => Stack::Branch(branch.clone()),
                None => Stack::Flat,
            },
            None => Stack::Flat,
        };
        let under = inherited(&parent);
        let existing = entry
            .worktree_path
            .as_deref()
            .and_then(|path| cx.existing_worktrees.get(path));
        let own = match worktree {
            PlanWorktree::New => Stack::NewBranch(entry.title.clone().unwrap_or_default()),
            PlanWorktree::Same => under.clone(),
            PlanWorktree::None => Stack::Flat,
            // A new worktree under it stacks as under a session already there.
            PlanWorktree::Existing => match existing.and_then(|existing| existing.stack_branch.clone()) {
                Some(branch) => Stack::Branch(branch),
                None => Stack::Flat,
            },
        };
        let (stacked, stacked_on, stacked_on_title) = if worktree != PlanWorktree::New {
            (None, None, None)
        } else if entry.flat == Some(true) || parent.is_none() {
            (Some(false), None, None)
        } else {
            match under {
                // A parent's new branch does not exist yet: a base names another start, so flat.
                Stack::NewBranch(title) if entry.base.is_none() => (Some(true), None, Some(title)),
                Stack::Branch(branch) if entry.base.as_deref().is_none_or(|base| base == branch) => {
                    (Some(true), Some(branch), None)
                }
                _ => (Some(false), None, None),
            }
        };
        child_stack.insert(index, own);
        let parent_title = match &parent {
            Some(Named::Entry(parent)) => entries[*parent].title.clone(),
            Some(Named::Session(_)) => session_parent.map(|session| path_of(session).to_owned()),
            None => None,
        };
        let task = resolved_tasks[index].clone();
        let key = entry.key.clone().unwrap_or_default();
        let title = entry.title.clone().unwrap_or_default();
        let agent = entry.agent.unwrap_or(agent_default);
        summary_entries.push(PlanSummaryEntry {
            key: key.clone(),
            title: title.clone(),
            depth: depths[index],
            agent,
            model: entry.model.clone(),
            effort: entry.effort.clone(),
            worktree,
            worktree_path: existing.map(|existing| existing.path.clone()),
            worktree_branch: existing
                .map(|existing| existing.branch.clone())
                .filter(|branch| !branch.is_empty()),
            parent_key: match &parent {
                Some(Named::Entry(parent)) => entries[*parent].key.clone(),
                _ => None,
            },
            parent_session_id: match &parent {
                Some(Named::Session(id)) => Some(id.clone()),
                _ => None,
            },
            parent_title,
            base: entry.base.clone(),
            stacked,
            stacked_on,
            stacked_on_title,
            task_id: task.as_ref().map(|(id, _)| id.clone()),
            task_title: task.as_ref().map(|(_, title)| title.clone()),
        });
        parents.push(match &parent {
            None => None,
            Some(Named::Entry(parent)) => Some(PlanParent::Entry(position[parent])),
            Some(Named::Session(id)) => Some(PlanParent::Session(id.clone())),
        });
        sessions.push(PlanSession {
            key,
            title,
            prompt: entry.prompt.clone().unwrap_or_default(),
            agent,
            parent: match &parent {
                None => None,
                Some(Named::Entry(parent)) => entries[*parent].key.clone(),
                Some(Named::Session(id)) => Some(id.clone()),
            },
            worktree,
            worktree_path: existing.map(|existing| existing.path.clone()),
            base: entry.base.clone(),
            flat: entry.flat,
            task: task.map(|(id, _)| id),
            model: entry.model.clone(),
            effort: entry.effort.clone(),
        });
    }
    let counts = plan_counts(sessions.len(), tasks.len());
    Ok(ValidPlan {
        summary: PlanSummary {
            sessions: summary_entries,
            tasks: tasks.clone(),
            counts,
            idea: cx.orchestrator.map(|orchestrator| path_of(orchestrator).to_owned()),
            brief: brief.clone(),
        },
        plan: Plan { sessions, tasks, brief },
        parents,
    })
}

/// An orchestrator's title from its idea: the first line with text, control characters dropped and spaces
/// collapsed. Past [`MAX_TITLE`] it is cut at a word (where that keeps at least half of it) and ends with `…`.
/// `Orchestrator` when there is no text.
pub fn idea_title(idea: &str) -> String {
    let line = idea
        .lines()
        .map(|line| line.chars().filter(|c| !c.is_control()).collect::<String>())
        .map(|line| js_collapse_whitespace(js_trim(&line)))
        .find(|line| !line.is_empty());
    let Some(line) = line else {
        return "Orchestrator".to_owned();
    };
    if js_len(&line) <= MAX_TITLE {
        return line;
    }
    format!("{}…", cut_at_word(&line, MAX_TITLE - 1))
}

/// An orchestrator's title from the name it was given (`O`'s *Name*, `deckhand do --title`): one line (line breaks
/// and tabs as spaces, other control characters dropped), spaces collapsed, and past [`MAX_TITLE`] cut at a word
/// (where that keeps at least half of it), as `deckhand new --title` cuts a name. `None` when it has no text: the
/// idea names it then ([`idea_title`]).
pub fn name_title(name: &str) -> Option<String> {
    let line: String = name
        .chars()
        .map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let line = js_collapse_whitespace(js_trim(&line));
    if line.is_empty() {
        return None;
    }
    if js_len(&line) <= MAX_TITLE {
        return Some(line);
    }
    Some(cut_at_word(&line, MAX_TITLE))
}

/// A new orchestrator's title: its name when it was given one with text, else its idea's ([`idea_title`]).
pub fn orchestrator_title(name: Option<&str>, idea: &str) -> String {
    name.and_then(name_title).unwrap_or_else(|| idea_title(idea))
}

/// The start of `line` that fits in `room` UTF-16 units, cut at its last space when that keeps at least half (and
/// the limit does not already fall between two words).
fn cut_at_word(line: &str, room: usize) -> String {
    let mut units = 0;
    let mut kept = String::new();
    let mut next = None;
    for c in line.chars() {
        units += c.len_utf16();
        if units > room {
            next = Some(c);
            break;
        }
        kept.push(c);
    }
    if next == Some(' ') {
        return kept.trim_end().to_owned();
    }
    if let Some(space) = kept.rfind(' ')
        && js_len(&kept[..space]) >= room / 2
    {
        kept.truncate(space);
    }
    kept.trim_end().to_owned()
}

/// `base` numbered `n` (`Rework auth 2`), cut so the number fits in [`MAX_TITLE`]: for a title an active session
/// already has.
pub fn numbered_title(base: &str, n: usize) -> String {
    let suffix = format!(" {n}");
    let room = MAX_TITLE.saturating_sub(js_len(&suffix));
    let mut units = 0;
    let cut: String = base
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= room
        })
        .collect();
    format!("{}{suffix}", cut.trim_end())
}

/// `3 sessions, 1 task` (a zero count is left out, unless both are).
pub fn plan_counts(sessions: usize, tasks: usize) -> String {
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match (sessions, tasks) {
        (0, 0) => "nothing".to_owned(),
        (sessions, 0) => count(sessions, "session", "sessions"),
        (0, tasks) => count(tasks, "task", "tasks"),
        (sessions, tasks) => format!(
            "{}, {}",
            count(sessions, "session", "sessions"),
            count(tasks, "task", "tasks")
        ),
    }
}

/// The message for a plan that did not validate: how many problems, then one per line.
pub fn plan_problems_message(problems: &[String]) -> String {
    let heading = if problems.len() == 1 {
        "The plan has a problem (nothing was created):".to_owned()
    } else {
        format!("The plan has {} problems (nothing was created):", problems.len())
    };
    let mut lines = vec![heading];
    lines.extend(problems.iter().map(|problem| format!("- {problem}")));
    lines.join("\n")
}

/// Where a summary entry works, in words: `new worktree from main`, `stacked on auth`, `same worktree`, ...
pub fn entry_placement(entry: &PlanSummaryEntry) -> String {
    match entry.worktree {
        PlanWorktree::Same => "in its parent's worktree".to_owned(),
        PlanWorktree::None => "no worktree".to_owned(),
        PlanWorktree::Existing => match (entry.worktree_branch.as_deref(), entry.worktree_path.as_deref()) {
            (Some(branch), _) => format!("in existing worktree ⎇ {branch}"),
            (None, Some(path)) => format!("in existing worktree {path}"),
            (None, None) => "in an existing worktree".to_owned(),
        },
        PlanWorktree::New => match entry.stacked {
            Some(true) => match (entry.stacked_on.as_deref(), entry.stacked_on_title.as_deref()) {
                (Some(branch), _) => format!("stacked on {branch}"),
                (None, Some(owner)) => format!("stacked on {owner}'s branch"),
                (None, None) => "stacked".to_owned(),
            },
            _ => {
                let flat = if entry.parent_key.is_some() || entry.parent_session_id.is_some() {
                    "flat new worktree"
                } else {
                    "new worktree"
                };
                match entry.base.as_deref() {
                    Some(base) => format!("{flat} from {base}"),
                    None => flat.to_owned(),
                }
            }
        },
    }
}

/// One session of a plan's tree as the confirmation lays it out: `indent` columns, then the marker (`◇` for a root,
/// `↳` for a child), the title, and in `detail` where it works, its agent and its task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanEntryLine {
    pub indent: usize,
    pub marker: &'static str,
    pub title: String,
    /// `new worktree · claude`, `under Fix login · stacked on fix-login · codex · task: …`.
    pub detail: String,
}

/// [`PlanEntryLine`] of `entry`: two columns a level.
pub fn entry_line(entry: &PlanSummaryEntry) -> PlanEntryLine {
    let mut words = Vec::new();
    if entry.depth == 0
        && let Some(parent) = entry.parent_title.as_deref()
    {
        words.push(format!("under {parent}"));
    }
    words.push(entry_placement(entry));
    words.push(agent_with_model(
        crate::display::program_name(entry.agent),
        entry.model.as_deref(),
        entry.effort.as_deref(),
    ));
    if let Some(task) = entry.task_title.as_deref() {
        words.push(format!("task: {task}"));
    }
    PlanEntryLine {
        indent: 2 * usize::try_from(entry.depth).unwrap_or(0),
        marker: if entry.depth == 0 { "◇" } else { "↳" },
        title: entry.title.clone(),
        detail: words.join(" · "),
    }
}

/// The summary as text lines, for the terminal: the idea it goes under, if any; the tree ([`entry_line`]: `◇ Title
/// (where · agent)`); the tasks (parked under the idea, or for the backlog); the idea's brief; the counts.
pub fn summary_lines(summary: &PlanSummary) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(idea) = summary.idea.as_deref() {
        lines.push(format!("Under ◎ {idea}:"));
    }
    for entry in &summary.sessions {
        let line = entry_line(entry);
        lines.push(format!(
            "{}{} {}  ({})",
            " ".repeat(line.indent),
            line.marker,
            line.title,
            line.detail
        ));
    }
    let parked = if summary.idea.is_some() { "Parked" } else { "Backlog" };
    for task in &summary.tasks {
        lines.push(format!("☐ {parked}: {}", task.title));
    }
    if let Some(brief) = summary.brief.as_deref() {
        let count = brief.trim_end().lines().count();
        lines.push(format!(
            "✎ The idea's brief ({count} {})",
            if count == 1 { "line" } else { "lines" }
        ));
    }
    lines.push(summary.counts.clone());
    lines
}

impl ValidPlan {
    /// A plan validated before (a pending plan, as `plans.json` keeps it), its parents found again: a validated
    /// session's `parent` is an earlier entry's key (keys come first, as validation found them), else an existing
    /// session's full ID.
    pub fn from_validated(plan: Plan, summary: PlanSummary) -> ValidPlan {
        let parents = plan
            .sessions
            .iter()
            .enumerate()
            .map(|(index, session)| {
                let parent = session.parent.as_deref()?;
                Some(
                    match plan.sessions[..index].iter().position(|earlier| earlier.key == parent) {
                        Some(entry) => PlanParent::Entry(entry),
                        None => PlanParent::Session(parent.to_owned()),
                    },
                )
            })
            .collect();
        ValidPlan { plan, parents, summary }
    }
}

/// How much of an ID the messages show (as the commands' text output does).
const SHORT_ID: usize = 8;

fn short_id(id: &str) -> &str {
    id.char_indices().nth(SHORT_ID).map_or(id, |(at, _)| &id[..at])
}

/// Where a session a plan created works: its worktree's branch and what it merges into, or no worktree.
pub fn created_placement(session: &SessionRecord) -> String {
    match session.worktree.as_ref() {
        Some(worktree) if worktree.mode != SessionWorktreeMode::None => {
            let place = match worktree.branch.as_deref().filter(|branch| !branch.is_empty()) {
                Some(branch) => format!("⎇ {branch}"),
                None => worktree.path.clone().unwrap_or_else(|| "a worktree".to_owned()),
            };
            match worktree.target_branch.as_deref().filter(|target| !target.is_empty()) {
                Some(target) => format!("{place}, stacked into {target}"),
                None => format!("{place}, flat"),
            }
        }
        _ if session.requested_worktree_mode == Some(WorktreeMode::New) => "a new worktree being created".to_owned(),
        _ if session.requested_worktree_mode == Some(WorktreeMode::Existing) => {
            "an existing worktree being joined".to_owned()
        }
        _ if session.parent_session_id.is_some() && session.cwd != session.repo_root => {
            "its parent's worktree".to_owned()
        }
        _ => "no worktree (the repository's checkout)".to_owned(),
    }
}

/// What the orchestrator is told once the user approved its plan `outcome.plan_id` and creating it is done: a line
/// per session (`path` names it, `parent / child`) and parked line created, and, when creation stopped, where and why.
pub fn approved_text(outcome: &PlanOutcome, path: impl Fn(&SessionRecord) -> String) -> String {
    outcome_text(outcome, path, "The user approved your plan")
}

/// Not in the TS: what `deckhand plan apply` prints once it created a plan nobody had to answer (the user agreed it
/// in the conversation): the same lines as [`approved_text`].
pub fn applied_text(outcome: &PlanOutcome, path: impl Fn(&SessionRecord) -> String) -> String {
    outcome_text(outcome, path, "Created your plan")
}

/// [`approved_text`] and [`applied_text`], after `lead` (`The user approved your plan`).
fn outcome_text(outcome: &PlanOutcome, path: impl Fn(&SessionRecord) -> String, lead: &str) -> String {
    let id = &outcome.plan_id;
    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let made = format!(
        "{} and {}",
        count(outcome.sessions.len(), "session"),
        count(outcome.tasks.len(), "task")
    );
    let mut lines = Vec::new();
    match (outcome.status, outcome.failed.as_ref()) {
        (PlanStatus::Failed, Some(failed)) => {
            let at = match failed.key.as_deref() {
                Some(key) => format!("{} ({key})", failed.title),
                None => format!("the task {}", failed.title),
            };
            lines.push(format!("[{lead} {id}, but creating it stopped at {at}]"));
            lines.push(format!("Why: {}", failed.error));
            lines.push(format!(
                "Created before that, and kept (nothing is rolled back): {made}:"
            ));
        }
        _ => {
            lines.push(format!("[{lead} {id}]"));
            lines.push(format!(
                "Created {made}; each session got its brief as its first message:"
            ));
        }
    }
    for created in &outcome.sessions {
        let session = &created.session;
        lines.push(format!(
            "{}  {}  ({} · {})",
            short_id(&session.id),
            path(session),
            created_placement(session),
            agent_with_model(
                session.program.as_str(),
                session.model.as_deref(),
                session.effort.as_deref()
            )
        ));
    }
    for task in &outcome.tasks {
        lines.push(format!(
            "{}  ☐ {}  (parked under your idea)",
            short_id(&task.id),
            task.title
        ));
    }
    if outcome.status == PlanStatus::Failed {
        lines.push("See deckhand ls, and apply a plan for the rest.".to_owned());
    }
    lines.join("\n")
}

/// What the orchestrator is told when the user cancelled its plan `plan_id`, with their note to it, if any.
pub fn cancelled_text(plan_id: &str, note: Option<&str>) -> String {
    let header = format!("[The user cancelled your plan {plan_id}: nothing was created]");
    match note.map(str::trim).filter(|note| !note.is_empty()) {
        Some(note) => format!("{header}\nTheir note: {note}"),
        None => header,
    }
}

/// What an orchestrator that exited is told when it runs again: its plan `plan_id` was dropped unanswered.
pub fn dropped_text(plan_id: &str) -> String {
    format!("[Your plan {plan_id} was dropped: this session exited before the user answered it. Nothing was created.]")
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckhand_protocol::data::TaskMeta;
    use serde_json::json;

    fn session(id: &str, title: &str, status: &str) -> SessionRecord {
        serde_json::from_value(json!({
            "id": id, "title": title, "program": "claude", "command": "claude", "cwd": "/r", "repoRoot": "/r",
            "status": status, "createdAt": "", "updatedAt": "",
        }))
        .expect("a session")
    }

    fn task(id: &str, title: &str) -> Task {
        Task {
            id: id.to_owned(),
            title: title.to_owned(),
            done: false,
            body: String::new(),
            meta: TaskMeta {
                t: Some(id.to_owned()),
                ..TaskMeta::default()
            },
        }
    }

    struct Fixture {
        sessions: Vec<SessionRecord>,
        tasks: Vec<Task>,
        stack: HashMap<String, String>,
        missing: Vec<String>,
        existing: HashMap<String, ExistingWorktree>,
        default_agent: Option<ProgramKey>,
        orchestrator: Option<SessionRecord>,
    }

    impl Fixture {
        fn new() -> Self {
            let mut lead = session("1f2e3d4c-lead", "Fix login", "running");
            lead.path_title = Some("Fix login".into());
            Fixture {
                sessions: vec![lead, session("9a8b7c6d-old", "Old", "exited")],
                tasks: vec![task("ab12cd34", "Remove the legacy endpoint")],
                stack: HashMap::from([("1f2e3d4c-lead".to_owned(), "fix-login".to_owned())]),
                missing: vec!["nope".to_owned()],
                // A linked worktree, and the main checkout named under `~/`.
                existing: HashMap::from([
                    (
                        "/wt/login".to_owned(),
                        ExistingWorktree {
                            path: "/wt/login".into(),
                            branch: "fix-login".into(),
                            stack_branch: Some("fix-login".into()),
                        },
                    ),
                    (
                        "~/r".to_owned(),
                        ExistingWorktree {
                            path: "/home/r".into(),
                            branch: "main".into(),
                            stack_branch: None,
                        },
                    ),
                    (
                        "/wt/detached".to_owned(),
                        ExistingWorktree {
                            path: "/wt/detached".into(),
                            branch: String::new(),
                            stack_branch: None,
                        },
                    ),
                ]),
                default_agent: None,
                orchestrator: None,
            }
        }

        fn cx(&self) -> PlanContext<'_> {
            PlanContext {
                sessions: &self.sessions,
                tasks: &self.tasks,
                default_agent: self.default_agent,
                stack_branches: &self.stack,
                missing_bases: &self.missing,
                existing_worktrees: &self.existing,
                orchestrator: self.orchestrator.as_ref(),
            }
        }

        /// As the orchestrator `Rework auth` checks it.
        fn of_idea() -> Self {
            let mut fixture = Fixture::new();
            let mut orchestrator = session("0rch-idea", "Rework auth", "running");
            orchestrator.role = Some(deckhand_protocol::data::SessionRole::Orchestrator);
            fixture.sessions.push(orchestrator.clone());
            fixture.orchestrator = Some(orchestrator);
            fixture
        }

        fn valid(&self, plan: Value) -> ValidPlan {
            validate_plan(&plan, &self.cx()).unwrap_or_else(|problems| panic!("{problems:#?}"))
        }

        fn problems(&self, plan: Value) -> Vec<String> {
            match validate_plan(&plan, &self.cx()) {
                Ok(valid) => panic!("valid: {valid:#?}"),
                Err(problems) => problems,
            }
        }
    }

    fn entry(key: &str, extra: Value) -> Value {
        let mut value = json!({"key": key, "title": key, "prompt": format!("Brief for {key}")});
        if let (Some(value), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            value.extend(extra.clone());
        }
        value
    }

    #[test]
    fn a_plan_is_ordered_parents_first_with_defaults_filled_in() {
        let fixture = Fixture::new();
        let valid = fixture.valid(json!({
            "sessions": [
                entry("tokens", json!({"parent": "auth", "agent": "codex"})),
                entry("auth", json!({"title": "  Auth   rework "})),
                entry("ui", json!({"parent": "auth", "worktree": "same"})),
                entry("tests", json!({"parent": "1f2e", "task": "ab12"})),
            ],
            "tasks": [{"title": "Remove legacy endpoint", "details": "After Auth rework merges"}],
        }));
        let keys: Vec<&str> = valid.plan.sessions.iter().map(|session| session.key.as_str()).collect();
        assert_eq!(keys, ["auth", "tokens", "ui", "tests"]);
        assert_eq!(
            valid.parents,
            [
                None,
                Some(PlanParent::Entry(0)),
                Some(PlanParent::Entry(0)),
                Some(PlanParent::Session("1f2e3d4c-lead".into()))
            ]
        );
        let auth = &valid.plan.sessions[0];
        assert_eq!(auth.title, "Auth rework");
        assert_eq!((auth.agent, auth.worktree), (ProgramKey::Claude, PlanWorktree::New));
        assert_eq!(valid.plan.sessions[1].agent, ProgramKey::Codex);
        assert_eq!(valid.plan.sessions[1].parent.as_deref(), Some("auth"));
        // An existing parent and a task are named by their full IDs.
        assert_eq!(valid.plan.sessions[3].parent.as_deref(), Some("1f2e3d4c-lead"));
        assert_eq!(valid.plan.sessions[3].task.as_deref(), Some("ab12cd34"));
        assert_eq!(valid.plan.tasks.len(), 1);
    }

    #[test]
    fn the_agent_defaults_to_the_repositorys_default_agent() {
        let mut fixture = Fixture::new();
        fixture.default_agent = Some(ProgramKey::Pi);
        let valid = fixture.valid(json!({"sessions": [entry("a", json!({}))]}));
        assert_eq!(valid.plan.sessions[0].agent, ProgramKey::Pi);
    }

    #[test]
    fn a_sessions_model_and_effort_are_kept_and_shown_after_its_agent() {
        let fixture = Fixture::new();
        let valid = fixture.valid(json!({"sessions": [
            entry("design", json!({"model": "opus", "effort": "high"})),
            entry("edits", json!({"agent": "codex", "model": "gpt-6-luna"})),
            entry("plain", json!({})),
        ]}));
        let [design, edits, plain] = &valid.plan.sessions[..] else {
            panic!("three sessions");
        };
        assert_eq!(
            (design.model.as_deref(), design.effort.as_deref()),
            (Some("opus"), Some("high"))
        );
        assert_eq!(
            (edits.model.as_deref(), edits.effort.as_deref()),
            (Some("gpt-6-luna"), None)
        );
        assert_eq!((plain.model.as_deref(), plain.effort.as_deref()), (None, None));
        let details: Vec<String> = valid
            .summary
            .sessions
            .iter()
            .map(|entry| entry_line(entry).detail)
            .collect();
        assert_eq!(
            details,
            [
                "new worktree · claude (opus, high)",
                "new worktree · codex (gpt-6-luna)",
                "new worktree · claude"
            ]
        );
    }

    #[test]
    fn a_model_or_effort_is_checked_against_the_agent_the_session_gets() {
        let mut fixture = Fixture::new();
        fixture.default_agent = Some(ProgramKey::Codex);
        let problems = fixture.problems(json!({"sessions": [
            // The repository's default agent, Codex, has no such level.
            entry("a", json!({"effort": "off"})),
            entry("b", json!({"agent": "claude", "effort": "off"})),
            entry("c", json!({"agent": "claude", "model": "--dangerously-skip-permissions"})),
            entry("d", json!({"agent": "claude", "model": 5})),
            entry("e", json!({"agent": "claude", "model": "sonnet", "effort": "low"})),
        ]}));
        assert_eq!(
            problems,
            [
                "sessions[3] (d): model must be text",
                "sessions[0] (a): unknown effort off for Codex (low, medium, high, xhigh, max, ultra)",
                "sessions[1] (b): unknown effort off for Claude (low, medium, high, xhigh, max)",
                "sessions[2] (c): the model cannot start with -: --dangerously-skip-permissions",
            ]
        );
    }

    #[test]
    fn every_problem_is_reported_at_once_naming_its_entry() {
        let fixture = Fixture::new();
        let problems = fixture.problems(json!({
            "sessions": [
                {"title": "No key", "prompt": "x"},
                {"key": "a", "title": "", "prompt": " "},
                {"key": "b", "title": "x".repeat(65), "prompt": "x", "agent": "gpt", "worktree": "copy", "colour": 1},
                entry("b", json!({})),
                entry("c", json!({"parent": "zz"})),
                entry("d", json!({"worktree": "same"})),
                entry("e", json!({"worktree": "none", "base": "main", "flat": true})),
                entry("f", json!({"base": "nope", "flat": "yes"})),
                entry("g", json!({"task": "zz"})),
                entry("h", json!({"parent": "1f2e", "worktree": "same", "task": "ab12"})),
                entry("i", json!({"parent": "i"})),
            ],
            "tasks": [{"details": "x"}, {"title": "ok", "when": "later"}],
            "notes": "",
        }));
        let expected = [
            "the plan: unknown key \"notes\" (allowed: sessions, tasks, brief)",
            "sessions[0]: key is required (a short name other sessions use as their parent)",
            "sessions[1] (a): title is required",
            "sessions[1] (a): prompt is required (the session's complete brief, sent as its first message)",
            "sessions[2] (b): unknown key \"colour\" (allowed: key, title, prompt, agent, model, effort, parent, worktree, base, flat, task)",
            "sessions[2] (b): title is longer than 64 characters",
            "sessions[2] (b): unknown agent \"gpt\" (claude, codex, pi or agy)",
            "sessions[2] (b): unknown worktree \"copy\" (new, same, none or an existing worktree's absolute path)",
            "sessions[7] (f): flat must be true or false",
            "tasks[0]: title is required",
            "tasks[1]: unknown key \"when\" (allowed: title, details)",
            "sessions[3] (b): key \"b\" is already used by sessions[2]",
            "sessions[4] (c): parent \"zz\" is neither a key in this plan nor a session of this repository (see deckhand ls)",
            "sessions[10] (i): its parent is itself",
            "sessions[5] (d): worktree \"same\" needs a parent (it runs in its parent's worktree)",
            "sessions[6] (e): base applies only to worktree \"new\"",
            "sessions[6] (e): flat applies only to worktree \"new\"",
            "sessions[7] (f): base \"nope\" is not a branch or commit of this repository",
            "sessions[8] (g): no task \"zz\" (see deckhand task list)",
        ];
        assert_eq!(problems, expected);
    }

    #[test]
    fn a_session_joins_an_existing_worktree_named_by_its_path() {
        let fixture = Fixture::new();
        let valid = fixture.valid(json!({
            "sessions": [
                entry("review", json!({"worktree": "/wt/login"})),
                entry("docs", json!({"parent": "review", "worktree": "same"})),
                entry("ui", json!({"parent": "review"})),
                entry("main", json!({"worktree": "~/r"})),
                entry("side", json!({"parent": "main"})),
                entry("bisect", json!({"parent": "1f2e", "worktree": "/wt/detached"})),
            ],
        }));
        let review = &valid.plan.sessions[0];
        assert_eq!(review.worktree, PlanWorktree::Existing);
        // The path as Git lists it, which creating the session matches exactly.
        assert_eq!(review.worktree_path.as_deref(), Some("/wt/login"));
        assert_eq!(valid.plan.sessions[3].worktree_path.as_deref(), Some("/home/r"));
        assert_eq!(valid.plan.sessions[1].worktree_path, None);
        let lines = summary_lines(&valid.summary);
        assert_eq!(
            lines,
            [
                "◇ review  (in existing worktree ⎇ fix-login · claude)",
                "  ↳ docs  (in its parent's worktree · claude)",
                // A new worktree under it stacks on its branch, as under a session there; never on the main checkout.
                "  ↳ ui  (stacked on fix-login · claude)",
                "◇ main  (in existing worktree ⎇ main · claude)",
                "  ↳ side  (flat new worktree · claude)",
                "◇ bisect  (under Fix login · in existing worktree /wt/detached · claude)",
                "6 sessions",
            ]
        );
    }

    #[test]
    fn an_existing_worktree_must_be_one_of_the_repositorys_named_by_an_absolute_path() {
        let fixture = Fixture::new();
        let problems = fixture.problems(json!({
            "sessions": [
                entry("a", json!({"worktree": "/elsewhere", "base": "main", "flat": true})),
                entry("b", json!({"worktree": "wt/login"})),
                entry("c", json!({"worktree": "existing"})),
            ],
        }));
        assert_eq!(
            problems,
            [
                "sessions[1] (b): unknown worktree \"wt/login\" (new, same, none or an existing worktree's absolute path)",
                "sessions[2] (c): unknown worktree \"existing\" (new, same, none or an existing worktree's absolute path)",
                "sessions[0] (a): worktree \"/elsewhere\" is not a worktree of this repository (see git worktree list)",
                "sessions[0] (a): base applies only to worktree \"new\"",
                "sessions[0] (a): flat applies only to worktree \"new\"",
            ]
        );
    }

    #[test]
    fn a_plan_must_be_an_object_with_something_in_it() {
        let fixture = Fixture::new();
        assert_eq!(
            fixture.problems(json!([1])),
            ["the plan must be a JSON object with \"sessions\" and \"tasks\""]
        );
        assert_eq!(fixture.problems(json!({})), ["the plan has no sessions and no tasks"]);
        assert_eq!(
            fixture.problems(json!({"sessions": {}, "tasks": [5]})),
            ["the plan: sessions must be a list", "tasks[0]: must be an object"]
        );
    }

    #[test]
    fn parents_may_not_loop() {
        let fixture = Fixture::new();
        let problems = fixture.problems(json!({"sessions": [
            entry("a", json!({"parent": "b"})),
            entry("b", json!({"parent": "c"})),
            entry("c", json!({"parent": "a"})),
            entry("d", json!({"parent": "a"})),
        ]}));
        assert_eq!(
            problems,
            ["sessions[0] (a): parents go round in a loop (a → b → c → a)"]
        );
    }

    #[test]
    fn tasks_must_be_open_free_and_started_once() {
        let mut fixture = Fixture::new();
        let mut done = task("dd000001", "Done one");
        done.done = true;
        let mut taken = task("ee000001", "Taken one");
        taken.meta.wt = Some("wt-1".into());
        fixture.tasks.extend([done, taken, task("ab99", "Other")]);
        let problems = fixture.problems(json!({"sessions": [
            entry("a", json!({"task": "dd"})),
            entry("b", json!({"task": "ee"})),
            entry("c", json!({"task": "ab12cd34"})),
            entry("d", json!({"task": "ab12"})),
            entry("e", json!({"task": "ab"})),
        ]}));
        assert_eq!(
            problems,
            [
                "sessions[0] (a): task \"Done one\" is done",
                "sessions[1] (b): task \"Taken one\" is already being worked on",
                "sessions[3] (d): task \"Remove the legacy endpoint\" is already started by sessions[2]",
                "sessions[4] (e): task \"ab\" is the start of more than one task ID; give more of it",
            ]
        );
    }

    #[test]
    fn names_may_not_clash_with_active_sessions_or_each_other() {
        let fixture = Fixture::new();
        let problems = fixture.problems(json!({"sessions": [
            entry("a", json!({"title": "Fix login"})),
            entry("b", json!({"title": "Tests", "parent": "1f2e"})),
            entry("c", json!({"title": "Tests", "parent": "1f2e"})),
            // An exited session's name is free again.
            entry("d", json!({"title": "Old"})),
        ]}));
        assert_eq!(
            problems,
            [
                "sessions[0] (a): an active session named \"Fix login\" already exists in this repository",
                "sessions[2] (c): sessions[1] has the same name under the same parent (\"Fix login / Tests\")",
            ]
        );
    }

    #[test]
    fn an_ambiguous_parent_prefix_is_refused() {
        let mut fixture = Fixture::new();
        fixture.sessions.push(session("1f2e9999", "Other", "running"));
        let problems = fixture.problems(json!({"sessions": [entry("a", json!({"parent": "1f2e"}))]}));
        assert_eq!(
            problems,
            ["sessions[0] (a): parent \"1f2e\" is the start of more than one session ID; give more of it"]
        );
    }

    #[test]
    fn the_summary_shows_the_tree_and_how_each_session_stacks() {
        let fixture = Fixture::new();
        let valid = fixture.valid(json!({
            "sessions": [
                entry("auth", json!({"title": "Auth rework", "base": "main"})),
                entry("tokens", json!({"title": "Token storage", "parent": "auth"})),
                entry("ui", json!({"title": "Login UI", "parent": "auth", "worktree": "same", "agent": "codex"})),
                entry("deep", json!({"title": "Deep", "parent": "ui"})),
                entry("flat", json!({"title": "Flat", "parent": "auth", "flat": true})),
                entry("tests", json!({"title": "Tests", "parent": "1f2e", "task": "ab12"})),
                entry("other", json!({"title": "Other base", "parent": "1f2e", "base": "main"})),
                entry("script", json!({"title": "Migration script", "worktree": "none"})),
            ],
            "tasks": [{"title": "Remove legacy endpoint", "details": "After Auth rework merges"}],
        }));
        let stacked: Vec<(&str, u32, Option<bool>, Option<&str>)> = valid
            .summary
            .sessions
            .iter()
            .map(|entry| {
                (
                    entry.key.as_str(),
                    entry.depth,
                    entry.stacked,
                    entry.stacked_on.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            stacked,
            [
                ("auth", 0, Some(false), None),
                ("tokens", 1, Some(true), None),
                ("ui", 1, None, None),
                // Under a session sharing its parent's new worktree: stacked on that worktree's branch.
                ("deep", 2, Some(true), None),
                ("flat", 1, Some(false), None),
                ("tests", 0, Some(true), Some("fix-login")),
                ("other", 0, Some(false), None),
                ("script", 0, None, None),
            ]
        );
        assert_eq!(valid.summary.counts, "8 sessions, 1 task");
        assert_eq!(
            summary_lines(&valid.summary),
            [
                "◇ Auth rework  (new worktree from main · claude)",
                "  ↳ Token storage  (stacked on Auth rework's branch · claude)",
                "  ↳ Login UI  (in its parent's worktree · codex)",
                "    ↳ Deep  (stacked on Auth rework's branch · claude)",
                "  ↳ Flat  (flat new worktree · claude)",
                "◇ Tests  (under Fix login · stacked on fix-login · claude · task: Remove the legacy endpoint)",
                "◇ Other base  (under Fix login · flat new worktree from main · claude)",
                "◇ Migration script  (no worktree · claude)",
                "☐ Backlog: Remove legacy endpoint",
                "8 sessions, 1 task",
            ]
        );
        let tests = &valid.summary.sessions[5];
        assert_eq!(tests.parent_title.as_deref(), Some("Fix login"));
        assert_eq!(tests.parent_session_id.as_deref(), Some("1f2e3d4c-lead"));
        assert_eq!(tests.task_title.as_deref(), Some("Remove the legacy endpoint"));
        assert_eq!(valid.summary.sessions[1].parent_key.as_deref(), Some("auth"));
        // The confirmation lays the same tree out in parts: indent, marker, title, then the rest muted.
        assert_eq!(
            entry_line(&valid.summary.sessions[3]),
            PlanEntryLine {
                indent: 4,
                marker: "↳",
                title: "Deep".to_owned(),
                detail: "stacked on Auth rework's branch · claude".to_owned(),
            }
        );
    }

    #[test]
    fn an_orchestrators_plan_goes_under_its_idea_with_its_brief() {
        let mut fixture = Fixture::of_idea();
        // A child of the orchestrator's already has the name: an entry without a parent goes under it too.
        let mut taken = session("5e55-taken", "Login UI", "running");
        taken.parent_session_id = Some("0rch-idea".into());
        taken.path_title = Some("Rework auth / Login UI".into());
        fixture.sessions.push(taken);
        let problems = fixture.problems(json!({"sessions": [
            entry("tokens", json!({"title": "Token storage"})),
            entry("ui", json!({"title": "Login UI"})),
        ]}));
        assert_eq!(
            problems,
            ["sessions[1] (ui): an active session named \"Rework auth / Login UI\" already exists in this repository"]
        );
        let valid = fixture.valid(json!({
            "sessions": [
                entry("tokens", json!({"title": "Token storage"})),
                entry("schema", json!({"title": "Schema", "parent": "tokens"})),
            ],
            "tasks": [{"title": "Remove legacy endpoint", "details": "Waits for Token storage to merge"}],
            "brief": "Problem: sessions leak.\nApproach: store tokens encrypted.\n",
        }));
        // Its roots stay without a parent in the plan (the daemon puts them under the orchestrator), flat: the
        // orchestrator has no worktree to stack on.
        assert_eq!(valid.parents, [None, Some(PlanParent::Entry(0))]);
        assert_eq!(valid.summary.sessions[0].stacked, Some(false));
        assert_eq!(
            valid.plan.brief.as_deref(),
            Some("Problem: sessions leak.\nApproach: store tokens encrypted.\n")
        );
        assert_eq!(valid.summary.idea.as_deref(), Some("Rework auth"));
        assert_eq!(
            summary_lines(&valid.summary),
            [
                "Under ◎ Rework auth:",
                "◇ Token storage  (new worktree · claude)",
                "  ↳ Schema  (stacked on Token storage's branch · claude)",
                "☐ Parked: Remove legacy endpoint",
                "✎ The idea's brief (2 lines)",
                "2 sessions, 1 task",
            ]
        );
        // A brief alone extends the idea.
        let brief_only = fixture.valid(json!({"brief": "Decided: no SSO."}));
        assert_eq!(
            summary_lines(&brief_only.summary).last().map(String::as_str),
            Some("nothing")
        );
    }

    #[test]
    fn only_an_orchestrators_plan_has_a_brief_and_it_is_as_long_as_a_note_at_most() {
        let fixture = Fixture::new();
        assert_eq!(
            fixture.problems(json!({"tasks": [{"title": "x"}], "brief": "Agreed"})),
            ["the plan: brief is the idea's brief, so only an orchestrator's plan has one (leave it out)"]
        );
        // An empty brief is none.
        let valid = fixture.valid(json!({"tasks": [{"title": "x"}], "brief": "  "}));
        assert_eq!((valid.plan.brief, valid.summary.idea), (None, None));
        let idea = Fixture::of_idea();
        assert_eq!(
            idea.problems(json!({"brief": "x".repeat(MAX_NOTES_CHARS + 1)})),
            ["the plan: brief is longer than 50 000 characters"]
        );
        assert_eq!(idea.problems(json!({"brief": 5})), ["the plan: brief must be text"]);
        assert_eq!(idea.problems(json!({})), ["the plan has no sessions and no tasks"]);
    }

    #[test]
    fn an_idea_titles_its_orchestrator_by_its_first_line_cut_at_a_word() {
        assert_eq!(idea_title("\n  Rework   auth\nso tokens are safe"), "Rework auth");
        assert_eq!(idea_title(" \t\n "), "Orchestrator");
        assert_eq!(idea_title("Fix\u{1b}[31m the bug"), "Fix[31m the bug");
        let long = "Move the session store to an encrypted file so that tokens never sit in plain text on disk";
        let title = idea_title(long);
        assert_eq!(title, "Move the session store to an encrypted file so that tokens…");
        assert!(js_len(&title) <= MAX_TITLE);
        // One long word: cut where the limit falls.
        let word = idea_title(&"a".repeat(100));
        assert_eq!((js_len(&word), word.ends_with('…')), (MAX_TITLE, true));
        assert_eq!(numbered_title("Rework auth", 2), "Rework auth 2");
        let numbered = numbered_title(&"b".repeat(64), 12);
        assert_eq!((js_len(&numbered), numbered.ends_with(" 12")), (MAX_TITLE, true));
    }

    #[test]
    fn a_name_titles_its_orchestrator_instead_of_the_idea() {
        let idea = "Rework auth so tokens are stored encrypted";
        assert_eq!(orchestrator_title(Some("  Auth   tokens "), idea), "Auth tokens");
        // No name, or one without text: the idea's first line, as before.
        assert_eq!(orchestrator_title(None, idea), idea);
        assert_eq!(orchestrator_title(Some(" \t "), idea), idea);
        // One line: a pasted line break is a space, other control characters go.
        assert_eq!(name_title("Auth\r\ntokens\u{1b}"), Some("Auth tokens".to_owned()));
        // Past 64 characters it is cut at a word, without an ellipsis (as `deckhand new --title`).
        let long = "Move the session store to an encrypted file so that tokens never sit in plain text";
        let title = name_title(long).unwrap_or_default();
        assert_eq!(
            title,
            "Move the session store to an encrypted file so that tokens never"
        );
        assert!(js_len(&title) <= MAX_TITLE);
        let word = name_title(&"a".repeat(100)).unwrap_or_default();
        assert_eq!(word, "a".repeat(MAX_TITLE));
    }

    #[test]
    fn counts_leave_out_what_there_is_none_of() {
        assert_eq!(plan_counts(1, 0), "1 session");
        assert_eq!(plan_counts(0, 2), "2 tasks");
        assert_eq!(plan_counts(3, 1), "3 sessions, 1 task");
        assert_eq!(
            plan_problems_message(&["a".into(), "b".into()]),
            "The plan has 2 problems (nothing was created):\n- a\n- b"
        );
    }

    #[test]
    fn a_kept_plan_finds_its_parents_again_as_validation_did() {
        let fixture = Fixture::new();
        let valid = fixture.valid(json!({
            "sessions": [
                entry("tokens", json!({"parent": "auth"})),
                entry("auth", json!({})),
                entry("tests", json!({"parent": "1f2e", "task": "ab12"})),
            ],
        }));
        // As plans.json keeps it: the validated plan and its summary, through JSON.
        let plan: Plan = serde_json::from_value(serde_json::to_value(&valid.plan).unwrap_or_default())
            .unwrap_or_else(|error| panic!("{error}"));
        let kept = ValidPlan::from_validated(plan, valid.summary.clone());
        assert_eq!(kept, valid);
    }

    /// A session a plan created, `extra` over a running Claude in /repo.
    fn created(key: &str, extra: Value) -> deckhand_protocol::data::PlanCreatedSession {
        let mut record = json!({
            "id": "1a2b3c4d-0000-4000-8000-000000000000", "title": "Fix auth", "program": "claude",
            "command": "claude", "cwd": "/repo", "repoRoot": "/repo", "status": "running", "createdAt": "",
            "updatedAt": "",
        });
        if let (Some(record), Some(extra)) = (record.as_object_mut(), extra.as_object()) {
            record.extend(extra.clone());
        }
        let session: SessionRecord = serde_json::from_value(record).unwrap_or_else(|error| panic!("{error}"));
        deckhand_protocol::data::PlanCreatedSession {
            key: key.to_owned(),
            session: session.into(),
        }
    }

    #[test]
    fn the_approval_message_lists_what_was_created_and_where_creation_stopped() {
        use deckhand_protocol::data::{PlanCreatedTask, PlanFailure};
        let path = |session: &SessionRecord| session.path_title.clone().unwrap_or_else(|| session.title.clone());
        let mut outcome = PlanOutcome {
            plan_id: "3f2a1c9b".into(),
            status: PlanStatus::Created,
            sessions: vec![
                created(
                    "auth",
                    json!({"title": "Auth rework", "pathTitle": "Rework auth / Auth rework", "parentSessionId": "0rch",
                        "requestedWorktreeMode": "new",
                        "worktree": {"mode": "managed", "path": "/wt/auth", "branch": "auth-rework"}}),
                ),
                created(
                    "tokens",
                    json!({"id": "2b3c4d5e-1111", "title": "Token storage",
                        "pathTitle": "Rework auth / Auth rework / Token storage", "parentSessionId": "1a2b",
                        "program": "codex", "requestedWorktreeMode": "new",
                        "worktree": {"mode": "managed", "path": "/wt/tokens", "branch": "auth-rework-token_storage",
                            "targetBranch": "auth-rework"}}),
                ),
                created(
                    "ui",
                    json!({"id": "3c4d5e6f-2222", "title": "Login UI", "parentSessionId": "1a2b", "cwd": "/wt/auth",
                        "requestedWorktreeMode": "none", "worktree": {"mode": "none"}}),
                ),
                created(
                    "setup",
                    json!({"id": "4d5e6f70-3333", "title": "Setup", "requestedWorktreeMode": "new"}),
                ),
            ],
            tasks: vec![PlanCreatedTask {
                id: "ab12cd34-0000".into(),
                title: "Remove legacy endpoint".into(),
            }],
            failed: None,
        };
        assert_eq!(
            approved_text(&outcome, path),
            "[The user approved your plan 3f2a1c9b]\n\
             Created 4 sessions and 1 task; each session got its brief as its first message:\n\
             1a2b3c4d  Rework auth / Auth rework  (⎇ auth-rework, flat · claude)\n\
             2b3c4d5e  Rework auth / Auth rework / Token storage  (⎇ auth-rework-token_storage, stacked into \
             auth-rework · codex)\n\
             3c4d5e6f  Login UI  (its parent's worktree · claude)\n\
             4d5e6f70  Setup  (a new worktree being created · claude)\n\
             ab12cd34  ☐ Remove legacy endpoint  (parked under your idea)"
        );
        // A session joining an existing worktree: there once joined (Deckhand did not make it, so it targets nothing),
        // and until then not mistaken for the checkout.
        let mut joining = session("5e6f7081-4444", "Review", "running");
        joining.requested_worktree_mode = Some(WorktreeMode::Existing);
        assert_eq!(created_placement(&joining), "an existing worktree being joined");
        let mut joined = deckhand_protocol::data::SessionWorktreeRecord::new(SessionWorktreeMode::Attached);
        joined.branch = Some("review".into());
        joining.worktree = Some(joined);
        assert_eq!(created_placement(&joining), "⎇ review, flat");
        // Created without asking (agreed in the conversation): the same lines, led by what happened.
        assert!(
            applied_text(&outcome, path)
                .starts_with("[Created your plan 3f2a1c9b]\nCreated 4 sessions and 1 task; each session got its brief")
        );
        // Stopped midway: where and why, what was kept.
        outcome.status = PlanStatus::Failed;
        outcome.sessions.truncate(1);
        outcome.tasks.clear();
        outcome.failed = Some(PlanFailure {
            key: Some("tokens".into()),
            title: "Token storage".into(),
            error: "its parent Auth rework did not start: setup failed".into(),
        });
        assert_eq!(
            approved_text(&outcome, path),
            "[The user approved your plan 3f2a1c9b, but creating it stopped at Token storage (tokens)]\n\
             Why: its parent Auth rework did not start: setup failed\n\
             Created before that, and kept (nothing is rolled back): 1 session and 0 tasks:\n\
             1a2b3c4d  Rework auth / Auth rework  (⎇ auth-rework, flat · claude)\n\
             See deckhand ls, and apply a plan for the rest."
        );
        outcome.sessions.clear();
        outcome.failed = Some(PlanFailure {
            key: None,
            title: "Remove legacy endpoint".into(),
            error: "the list is unreadable".into(),
        });
        assert!(
            approved_text(&outcome, path).starts_with(
                "[The user approved your plan 3f2a1c9b, but creating it stopped at the task Remove legacy"
            ),
        );
    }

    #[test]
    fn a_cancelled_plan_passes_on_the_users_note() {
        assert_eq!(
            cancelled_text("3f2a1c9b", Some("  Split the tests into their own session. ")),
            "[The user cancelled your plan 3f2a1c9b: nothing was created]\n\
             Their note: Split the tests into their own session."
        );
        // No note, or a blank one: the header alone.
        for note in [None, Some(" ")] {
            assert_eq!(
                cancelled_text("3f2a1c9b", note),
                "[The user cancelled your plan 3f2a1c9b: nothing was created]"
            );
        }
        assert!(dropped_text("3f2a1c9b").starts_with("[Your plan 3f2a1c9b was dropped: this session exited"));
    }
}
