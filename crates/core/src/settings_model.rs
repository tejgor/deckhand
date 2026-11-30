//! The Settings screen (C) as pure data: a grid with one row per setting and one column per layer (global defaults,
//! this repo's deckhand.json), each cell that layer's own value and whether it applies (from explainSettings); the
//! options of each control; and the edits as JSON written into the selected column's document.

use std::collections::HashSet;
use std::sync::LazyLock;

use indexmap::{IndexMap, IndexSet};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use serde_with::skip_serializing_none;

use crate::config_draft::format_config_json;
use crate::error::{DhError, Result, json_parse_message};
use crate::jsstr;
use crate::project_config::{MAX_DEV_PROCESSES, validate_project_config};
use crate::worktree_links::worktree_location;
use deckhand_protocol::data::{
    CandidateConfigured, CandidateSuggestion, CodexHookState, CodexHookStatus, ConfigTargetKind, ConfigTargets,
    JsNumber, NotificationPermission, ProjectConfigDocument, RepositoryState, SaveTrust, SettingRow, SettingSource,
    SettingsInfo, StringOrBool, TemplateVars, WorktreeCandidate,
};

/// TS: settingsModel.ts SettingId.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SettingId {
    #[serde(rename = "defaultAgent")]
    DefaultAgent,
    #[serde(rename = "defaultWorkspace")]
    DefaultWorkspace,
    #[serde(rename = "devCommand")]
    DevCommand,
    #[serde(rename = "setupCommand")]
    SetupCommand,
    #[serde(rename = "actions")]
    Actions,
    #[serde(rename = "worktree.location")]
    WorktreeLocation,
    #[serde(rename = "worktree.branchFrom")]
    WorktreeBranchFrom,
    #[serde(rename = "worktree.branchName")]
    WorktreeBranchName,
    #[serde(rename = "worktree.links")]
    WorktreeLinks,
    #[serde(rename = "agentHooks")]
    AgentHooks,
    #[serde(rename = "notifications")]
    Notifications,
    /// Not in the TS: `scroll_speed` (how far the mouse wheel scrolls).
    #[serde(rename = "scrollSpeed")]
    ScrollSpeed,
    /// Not in the TS: `update_check` (whether the daemon looks for a new Deckhand release).
    #[serde(rename = "updateCheck")]
    UpdateCheck,
    /// Not in the TS: `auto_archive_days` (after how long done or merged sessions are archived by themselves).
    #[serde(rename = "autoArchive")]
    AutoArchive,
    /// Not in the TS: `plan_confirmation` (whether an orchestrator's plan waits for your answer in Deckhand).
    #[serde(rename = "planConfirmation")]
    PlanConfirmation,
}

impl SettingId {
    /// The TS string (also the SettingRow key, for the settings explainSettings lists).
    pub fn as_str(self) -> &'static str {
        match self {
            SettingId::DefaultAgent => "defaultAgent",
            SettingId::DefaultWorkspace => "defaultWorkspace",
            SettingId::DevCommand => "devCommand",
            SettingId::SetupCommand => "setupCommand",
            SettingId::Actions => "actions",
            SettingId::WorktreeLocation => "worktree.location",
            SettingId::WorktreeBranchFrom => "worktree.branchFrom",
            SettingId::WorktreeBranchName => "worktree.branchName",
            SettingId::WorktreeLinks => "worktree.links",
            SettingId::AgentHooks => "agentHooks",
            SettingId::Notifications => "notifications",
            SettingId::ScrollSpeed => "scrollSpeed",
            SettingId::UpdateCheck => "updateCheck",
            SettingId::AutoArchive => "autoArchive",
            SettingId::PlanConfirmation => "planConfirmation",
        }
    }
}

/// TS: settingsModel.ts SettingControl.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SettingControl {
    #[serde(rename = "choice")]
    Choice,
    #[serde(rename = "text")]
    Text,
    #[serde(rename = "actions")]
    Actions,
    #[serde(rename = "links")]
    Links,
}

/// TS: settingsModel.ts SettingDef section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SettingSection {
    General,
    Commands,
    Worktrees,
    Agents,
    /// Not in the TS: Deckhand itself (its update check).
    Deckhand,
}

/// TS: settingsModel.ts SettingDef (`global_only`: stored in config.json itself, never set by a repository).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingDef {
    pub id: SettingId,
    pub label: &'static str,
    pub section: SettingSection,
    pub control: SettingControl,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub global_only: bool,
}

const fn def(id: SettingId, label: &'static str, section: SettingSection, control: SettingControl) -> SettingDef {
    SettingDef {
        id,
        label,
        section,
        control,
        global_only: false,
    }
}

/// TS: settingsModel.ts SETTINGS (screen order).
pub const SETTINGS: [SettingDef; 15] = [
    def(
        SettingId::DefaultAgent,
        "Default agent",
        SettingSection::General,
        SettingControl::Choice,
    ),
    def(
        SettingId::DefaultWorkspace,
        "Default workspace",
        SettingSection::General,
        SettingControl::Choice,
    ),
    def(
        SettingId::DevCommand,
        "Dev command",
        SettingSection::Commands,
        SettingControl::Text,
    ),
    def(
        SettingId::SetupCommand,
        "Setup command",
        SettingSection::Commands,
        SettingControl::Text,
    ),
    def(
        SettingId::Actions,
        "Actions",
        SettingSection::Commands,
        SettingControl::Actions,
    ),
    def(
        SettingId::WorktreeLocation,
        "Location",
        SettingSection::Worktrees,
        SettingControl::Choice,
    ),
    def(
        SettingId::WorktreeBranchFrom,
        "Branch from",
        SettingSection::Worktrees,
        SettingControl::Choice,
    ),
    def(
        SettingId::WorktreeBranchName,
        "Branch name",
        SettingSection::Worktrees,
        SettingControl::Text,
    ),
    def(
        SettingId::WorktreeLinks,
        "Linked items",
        SettingSection::Worktrees,
        SettingControl::Links,
    ),
    SettingDef {
        global_only: true,
        ..def(
            SettingId::AgentHooks,
            "Agent signals",
            SettingSection::Agents,
            SettingControl::Choice,
        )
    },
    SettingDef {
        global_only: true,
        ..def(
            SettingId::Notifications,
            "Notifications",
            SettingSection::Agents,
            SettingControl::Choice,
        )
    },
    SettingDef {
        global_only: true,
        ..def(
            SettingId::ScrollSpeed,
            "Scroll speed",
            SettingSection::Agents,
            SettingControl::Choice,
        )
    },
    SettingDef {
        global_only: true,
        ..def(
            SettingId::PlanConfirmation,
            "Plan confirmation",
            SettingSection::Agents,
            SettingControl::Choice,
        )
    },
    SettingDef {
        global_only: true,
        ..def(
            SettingId::UpdateCheck,
            "Update check",
            SettingSection::Deckhand,
            SettingControl::Choice,
        )
    },
    SettingDef {
        global_only: true,
        ..def(
            SettingId::AutoArchive,
            "Auto-archive",
            SettingSection::Deckhand,
            SettingControl::Choice,
        )
    },
];

/// TS: settingsModel.ts APP_FLAG (the config.json key of a global-only setting; Scroll speed, not in the TS, is a
/// number, not a flag).
pub const APP_FLAG: [(SettingId, &str); 6] = [
    (SettingId::AgentHooks, "agent_hooks"),
    (SettingId::Notifications, "notifications"),
    (SettingId::ScrollSpeed, "scroll_speed"),
    (SettingId::UpdateCheck, "update_check"),
    (SettingId::AutoArchive, "auto_archive_days"),
    (SettingId::PlanConfirmation, "plan_confirmation"),
];

/// Not in the TS: the Plan confirmation row's choices, as (`plan_confirmation`, label, what it does).
pub const PLAN_CONFIRMATION_CHOICES: [(&str, &str, &str); 3] = [
    (
        "off",
        "off",
        "the orchestrator creates a plan once you agree to it in its chat",
    ),
    (
        "large",
        "large plans",
        "a plan of more than 6 sessions waits for your answer in Deckhand",
    ),
    ("always", "always", "every plan waits for your answer in Deckhand"),
];

/// Not in the TS: `plan_confirmation` as config.json stores it (a known value), read from the global file's text.
fn stored_plan_confirmation(info: &SettingsInfo) -> Option<&'static str> {
    let raw = &info.targets.global.as_ref()?.raw;
    let stored = serde_json::from_str::<Value>(raw)
        .ok()?
        .get("plan_confirmation")?
        .as_str()?
        .to_owned();
    PLAN_CONFIRMATION_CHOICES
        .iter()
        .find(|(value, _, _)| *value == stored)
        .map(|(value, _, _)| *value)
}

/// Not in the TS: the Plan confirmation in effect (`off` unless set) and its label.
fn plan_confirmation(info: &SettingsInfo) -> (&'static str, &'static str, &'static str) {
    let value = stored_plan_confirmation(info).unwrap_or("off");
    PLAN_CONFIRMATION_CHOICES
        .iter()
        .copied()
        .find(|(known, _, _)| *known == value)
        .unwrap_or(PLAN_CONFIRMATION_CHOICES[0])
}

/// Not in the TS: the Auto-archive row's choices, as (days, what it does); 0 turns it off.
pub const AUTO_ARCHIVE_CHOICES: [(f64, &str); 5] = [
    (0.0, "archive them yourself (backspace or A)"),
    (3.0, "done or merged, untouched for 3 days"),
    (7.0, "done or merged, untouched for a week"),
    (14.0, "done or merged, untouched for two weeks"),
    (30.0, "done or merged, untouched for a month"),
];

/// Not in the TS: `auto_archive_days` as config.json stores it, read from the global file's text the settings info
/// carries (the daemon's settings info predates it).
fn stored_auto_archive_days(info: &SettingsInfo) -> Option<f64> {
    let raw = &info.targets.global.as_ref()?.raw;
    serde_json::from_str::<Value>(raw)
        .ok()?
        .get("auto_archive_days")?
        .as_f64()
        .filter(|days| days.is_finite() && *days >= 0.0)
}

/// Not in the TS: the Auto-archive days in effect (`auto_archive_days`, else a week).
pub fn auto_archive_days(info: &SettingsInfo) -> f64 {
    crate::auto_archive::auto_archive_days(stored_auto_archive_days(info))
}

/// Not in the TS: Auto-archive days for display (`off`, `1 day`, `7 days`).
pub fn auto_archive_text(days: f64) -> String {
    match days {
        0.0 => String::from("off"),
        1.0 => String::from("1 day"),
        days => format!("{} days", (days * 100.0).round() / 100.0),
    }
}

/// Not in the TS: what the Auto-archive in effect does (Global's detail line).
fn auto_archive_detail(info: &SettingsInfo) -> String {
    let days = auto_archive_days(info);
    let what = if days == 0.0 {
        String::from("off: exited sessions stay until you archive them (backspace or A)")
    } else {
        format!(
            "exited sessions marked done (☑) or in a merged worktree (✓) are archived after {} untouched · f A lists them, A brings one back",
            auto_archive_text(days)
        )
    };
    if stored_auto_archive_days(info).is_none() {
        format!("Not set: {what}")
    } else {
        what
    }
}

/// Not in the TS: the Scroll speed row's choices, as (speed, what it does).
pub const SCROLL_SPEED_CHOICES: [(f64, &str); 4] = [
    (0.5, "every other wheel event: slower"),
    (1.0, "each wheel event as your terminal sends it"),
    (2.0, "each wheel event twice: faster"),
    (3.0, "each wheel event three times: fastest"),
];

/// Not in the TS: why the choices are whole numbers (and a half): a speed between them forwards an uneven number of
/// wheel events (1.5: one, then two), and Claude moves one line per event.
pub const SCROLL_SPEED_EVEN: &str = "whole numbers scroll most evenly";

/// Not in the TS: a Scroll speed typed into its custom… field: a number from 0 to 3, kept to two decimals.
pub fn parse_scroll_speed(text: &str) -> std::result::Result<f64, String> {
    let speed = jsstr::js_trim(text)
        .parse::<f64>()
        .ok()
        .filter(|speed| speed.is_finite())
        .ok_or_else(|| String::from("A number from 0 to 3, e.g. 1.5"))?;
    if !(0.0..=crate::wheel::MAX_SCROLL_SENSITIVITY).contains(&speed) {
        return Err(String::from("From 0 to 3 (0 ignores the wheel)"));
    }
    Ok((speed * 100.0).round() / 100.0)
}

/// Not in the TS: the wheel speed in effect (`scroll_speed`, else the default).
pub fn scroll_speed(info: &SettingsInfo) -> f64 {
    crate::wheel::normalize_scroll_sensitivity(info.scroll_speed)
}

/// Not in the TS: a wheel speed for display, to two decimals (`1`, `0.5`, `0.7`).
pub fn scroll_speed_text(speed: f64) -> String {
    format!("{}", (speed * 100.0).round() / 100.0)
}

/// TS: settingsModel.ts isAppFlag.
pub fn is_app_flag(id: SettingId) -> bool {
    APP_FLAG.iter().any(|(flag, _)| *flag == id)
}

/// TS: settingsModel.ts LOCATION_PRESETS.next.
pub const LOCATION_NEXT_TO_REPO: &str = "{repoParent}/worktrees/{name}";

/// TS: settingsModel.ts LOCATION_PRESETS.inside.
pub const LOCATION_INSIDE_REPO: &str = "{repoRoot}/.worktrees/{name}";

/// TS: settingsModel.ts settingPath (the JSON path a setting is stored at).
pub fn setting_path(id: SettingId, entry: Option<&str>) -> Vec<String> {
    match id {
        SettingId::Actions => match entry {
            None => vec![String::from("actions")],
            Some(entry) => vec![String::from("actions"), entry.to_owned()],
        },
        SettingId::WorktreeLinks => vec![String::from("worktree"), String::from("symlink")],
        _ => id.as_str().split('.').map(str::to_owned).collect(),
    }
}

/// TS: settingsModel.ts Layer (a document's settings as written).
pub type Layer = Map<String, Value>;

/// TS: settingsModel.ts documentLayer. Errors: `<layer> not valid JSON; press E to repair it first`, `<layer> not a
/// JSON object; ...`.
pub fn document_layer(document: &ProjectConfigDocument) -> Result<Layer> {
    parsed_layer(document, Surrogates::Replace)
}

/// `document_layer`, with lone surrogates either replaced by U+FFFD (display) or carried as marks (editing).
fn parsed_layer(document: &ProjectConfigDocument, surrogates: Surrogates) -> Result<Layer> {
    let label = layer_label(document.kind);
    let value = if document.exists {
        js_json_parse(&document.raw, surrogates)
            .ok_or_else(|| DhError::msg(format!("{label} not valid JSON; press E to repair it first")))?
    } else {
        Value::Object(Map::new())
    };
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(DhError::msg(format!(
            "{label} not a JSON object; press E to repair it first"
        ))),
    }
}

/// TS: settingsModel.ts infoLayer.
pub fn info_layer(targets: &ConfigTargets, kind: ConfigTargetKind) -> Option<Layer> {
    target_document(targets, kind).and_then(|document| document_layer(document).ok())
}

/// TS: settingsModel.ts layerSets.
pub fn layer_sets(layer: Option<&Layer>, id: SettingId, entry: Option<&str>) -> bool {
    if id == SettingId::WorktreeLinks {
        return value_at(layer, &["worktree", "symlink"]).is_some()
            || value_at(layer, &["worktree", "files"]).is_some();
    }
    value_at(layer, &setting_path(id, entry)).is_some()
}

/// TS: settingsModel.ts otherTarget.
pub fn other_target(kind: ConfigTargetKind) -> ConfigTargetKind {
    match kind {
        ConfigTargetKind::Global => ConfigTargetKind::Repository,
        ConfigTargetKind::Repository => ConfigTargetKind::Global,
    }
}

/// TS: settingsModel.ts targetName.
pub fn target_name(kind: ConfigTargetKind) -> &'static str {
    match kind {
        ConfigTargetKind::Global => "global defaults",
        ConfigTargetKind::Repository => "this repo's deckhand.json",
    }
}

/// TS: settingsModel.ts SettingChange (`value` `None` removes the key).
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingChange {
    pub path: Vec<String>,
    pub value: Option<Value>,
}

/// TS: settingsModel.ts applyChange (the document's JSON with one key set or removed; validated like a save).
///
/// A Rust string cannot hold the lone surrogates JSON.parse keeps (and JSON.stringify writes back as `\udxxx`), so the
/// layer is edited with them carried as marks (`Surrogates::Mark`) that become escapes again in the output.
pub fn apply_change(document: &ProjectConfigDocument, change: &SettingChange) -> Result<String> {
    let mut next = parsed_layer(document, Surrogates::Mark)?;
    let path: Vec<String> = change.path.iter().map(|key| escape_mark(key)).collect();
    let value = change.value.as_ref().map(|value| map_strings(value, &escape_mark));
    if let Some((last, parents_path)) = path.split_last() {
        // `parents.length` in TS: how many objects along the path exist (or were created); the root is the first.
        let mut parents = 1;
        for (depth, key) in parents_path.iter().enumerate() {
            let Some(parent) = object_at_mut(&mut next, &path[..depth]) else {
                break;
            };
            match parent.get(key) {
                // `parent[key]` finds Object.prototype's methods: not an object.
                None if inherited_function(key) => return Err(not_an_object(&change.path, parents)),
                None => {
                    if value.is_none() {
                        break;
                    }
                    parent.insert(key.clone(), Value::Object(Map::new()));
                }
                Some(Value::Object(_)) => {}
                Some(_) => return Err(not_an_object(&change.path, parents)),
            }
            parents += 1;
        }
        if parents == path.len()
            && let Some(parent) = object_at_mut(&mut next, parents_path)
        {
            match value {
                None => {
                    parent.shift_remove(last);
                }
                // Assigning `__proto__` sets the prototype instead of an own property: nothing is written.
                Some(_) if last == "__proto__" && !parent.contains_key(last) => {}
                Some(value) => {
                    parent.insert(last.clone(), value);
                }
            }
        }
        for depth in (1..parents).rev() {
            let empty = object_at_mut(&mut next, &path[..depth]).is_some_and(|object| object.is_empty());
            if empty && let Some(parent) = object_at_mut(&mut next, &path[..depth - 1]) {
                parent.shift_remove(&path[depth - 1]);
            }
        }
    }
    let next = Value::Object(next);
    let label = (document.kind == ConfigTargetKind::Global).then_some("defaults");
    // Validated as before, with each lone surrogate read as U+FFFD (one UTF-16 unit, like the surrogate itself).
    validate_project_config(
        &map_strings(&next, &|text| unmark(text, |_| String::from("\u{FFFD}"))),
        label,
    )?;
    let text = format_config_json(&serde_json::to_string(&next)?)?;
    Ok(unmark(&text, |digits| format!("\\u{digits}")))
}

/// TS: settingsModel.ts ownValue.
pub fn own_value<'a>(layer: Option<&'a Layer>, id: SettingId, entry: Option<&str>) -> Option<&'a Value> {
    value_at(layer, &setting_path(id, entry))
}

/// TS: settingsModel.ts COLUMNS.
pub const COLUMNS: [ConfigTargetKind; 2] = [ConfigTargetKind::Global, ConfigTargetKind::Repository];

/// TS: settingsModel.ts COLUMN_TITLES (longest first).
pub fn column_titles(kind: ConfigTargetKind) -> &'static [&'static str] {
    match kind {
        ConfigTargetKind::Global => &["Global (all repos)", "Global"],
        ConfigTargetKind::Repository => &["This repo"],
    }
}

/// TS: settingsModel.ts layerName.
pub fn layer_name(kind: ConfigTargetKind) -> &'static str {
    match kind {
        ConfigTargetKind::Global => "Global",
        ConfigTargetKind::Repository => "This repo",
    }
}

/// TS: settingsModel.ts initialColumn.
pub fn initial_column(targets: &ConfigTargets) -> ConfigTargetKind {
    if targets.repository.is_some() {
        ConfigTargetKind::Repository
    } else {
        ConfigTargetKind::Global
    }
}

/// TS: settingsModel.ts columnProblem.
pub fn column_problem(targets: &ConfigTargets, column: ConfigTargetKind) -> Option<String> {
    match column {
        ConfigTargetKind::Repository if targets.repository.is_none() => Some(format!(
            "No repository layer here: {}",
            targets.repository_error.as_deref().unwrap_or("no deckhand.json")
        )),
        ConfigTargetKind::Global if targets.global.is_none() => Some(
            targets
                .global_error
                .clone()
                .unwrap_or_else(|| String::from("Global defaults are unavailable")),
        ),
        _ => None,
    }
}

/// TS: settingsModel.ts GridCell.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GridCell {
    /// The layer's value for display (`—` when unset).
    pub text: String,
    pub full: Option<String>,
    pub template: Option<String>,
    pub set: bool,
    pub effective: bool,
    pub built_in: Option<bool>,
    pub legacy: Option<bool>,
    pub needs_trust: Option<bool>,
    pub global_only: Option<bool>,
    pub warning: Option<String>,
}

/// TS: settingsModel.ts GridRow `cells` (`Record<ConfigTargetKind, GridCell>`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridCells {
    pub global: GridCell,
    pub repository: GridCell,
}

impl GridCells {
    /// `cells[kind]`.
    pub fn get(&self, kind: ConfigTargetKind) -> &GridCell {
        match kind {
            ConfigTargetKind::Global => &self.global,
            ConfigTargetKind::Repository => &self.repository,
        }
    }
}

/// TS: settingsModel.ts GridRow.
#[skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GridRow {
    pub def: SettingDef,
    pub cells: GridCells,
    pub note: Option<String>,
    pub warn: Option<bool>,
}

/// TS: settingsModel.ts homePath (`~` for the home directory).
pub fn home_path(value: &str, home: Option<&str>) -> String {
    match home {
        Some(home)
            if !home.is_empty()
                && (value == home || value.strip_prefix(home).is_some_and(|rest| rest.starts_with('/'))) =>
        {
            format!("~{}", &value[home.len()..])
        }
        _ => value.to_owned(),
    }
}

/// TS: settingsModel.ts codexHookNote.
pub fn codex_hook_note(status: &CodexHookStatus, home: Option<&str>) -> String {
    let file = home_path(&status.file, home);
    if status.state == CodexHookState::Other {
        return format!(
            "Codex hooks call another Deckhand install: redo {}, then /hooks in Codex",
            status.command
        );
    }
    let target = if status.file_exists {
        format!("→ merge into {file}")
    } else {
        format!("> {file}")
    };
    format!(
        "Codex hooks not set up: {} {target}, then /hooks in Codex",
        status.command
    )
}

/// Not in the TS: how to let macOS show Deckhand's notifications, when it doesn't (Settings and `deckhand doctor`).
pub fn notification_permission_note(permission: NotificationPermission) -> Option<&'static str> {
    match permission {
        NotificationPermission::Allowed => None,
        NotificationPermission::Blocked => Some(
            "macOS blocks Deckhand's notifications: System Settings › Notifications › Deckhand › Allow Notifications",
        ),
        NotificationPermission::NotAsked => Some(
            "macOS is waiting for an answer: allow Deckhand in its prompt, or in System Settings › Notifications › Deckhand",
        ),
    }
}

/// TS: settingsModel.ts settingsGrid.
pub fn settings_grid(info: &SettingsInfo) -> Vec<GridRow> {
    let home = info.vars.as_ref().map(|vars| vars.home.as_str());
    let global_layer = info_layer(&info.targets, ConfigTargetKind::Global);
    let repository_layer = info_layer(&info.targets, ConfigTargetKind::Repository);
    let layers = |kind: ConfigTargetKind| match kind {
        ConfigTargetKind::Global => global_layer.as_ref(),
        ConfigTargetKind::Repository => repository_layer.as_ref(),
    };
    SETTINGS
        .iter()
        .map(|def| {
            if def.id == SettingId::PlanConfirmation {
                let set = stored_plan_confirmation(info).is_some();
                return GridRow {
                    def: *def,
                    cells: GridCells {
                        global: GridCell {
                            text: plan_confirmation(info).1.to_owned(),
                            set,
                            effective: true,
                            built_in: (!set).then_some(true),
                            ..GridCell::default()
                        },
                        repository: global_only_cell(),
                    },
                    note: None,
                    warn: None,
                };
            }
            if def.id == SettingId::AutoArchive {
                let set = stored_auto_archive_days(info).is_some();
                return GridRow {
                    def: *def,
                    cells: GridCells {
                        global: GridCell {
                            text: auto_archive_text(auto_archive_days(info)),
                            set,
                            effective: true,
                            built_in: (!set).then_some(true),
                            ..GridCell::default()
                        },
                        repository: global_only_cell(),
                    },
                    note: None,
                    warn: None,
                };
            }
            if def.id == SettingId::ScrollSpeed {
                let set = info.scroll_speed.is_some();
                return GridRow {
                    def: *def,
                    cells: GridCells {
                        global: GridCell {
                            text: scroll_speed_text(scroll_speed(info)),
                            set,
                            effective: true,
                            built_in: (!set).then_some(true),
                            ..GridCell::default()
                        },
                        repository: global_only_cell(),
                    },
                    note: None,
                    warn: None,
                };
            }
            if is_app_flag(def.id) {
                let on = app_flag(info, def.id);
                let set = stored_flag(info, def.id).is_some();
                let codex = if def.id == SettingId::AgentHooks && info.agent_hooks == Some(true) {
                    info.codex_hooks.as_ref()
                } else {
                    None
                };
                let (warning, note) = match codex {
                    Some(codex) => (Some("Codex"), Some(codex_hook_note(codex, home))),
                    None if def.id == SettingId::Notifications && on => {
                        let note = info.notification_permission.and_then(notification_permission_note);
                        (note.map(|_| "macOS"), note.map(str::to_owned))
                    }
                    None => (None, None),
                };
                let global = GridCell {
                    text: String::from(if on { "on" } else { "off" }),
                    set,
                    effective: true,
                    built_in: (!set).then_some(true),
                    warning: warning.map(String::from),
                    ..GridCell::default()
                };
                return GridRow {
                    def: *def,
                    cells: GridCells {
                        global,
                        repository: global_only_cell(),
                    },
                    warn: note.as_ref().map(|_| true),
                    note,
                };
            }
            if matches!(def.control, SettingControl::Actions | SettingControl::Links) {
                let actions = def.control == SettingControl::Actions;
                let keys: &[&str] = if actions {
                    &["actions"]
                } else {
                    &["worktree.symlink", "worktree.files"]
                };
                let rows: Vec<&SettingRow> = info
                    .rows
                    .iter()
                    .filter(|row| keys.contains(&row.key.as_str()) && row.entry.is_some())
                    .collect();
                let cell = |kind: ConfigTargetKind| -> GridCell {
                    let layer = layers(kind);
                    let own: Vec<String> = if actions {
                        record_keys(own_value(layer, SettingId::Actions, None))
                    } else {
                        let mut own = strings(value_at(layer, &["worktree", "symlink"]));
                        own.extend(record_keys(value_at(layer, &["worktree", "files"])));
                        own
                    };
                    let text = if own.is_empty() {
                        String::from("—")
                    } else if actions {
                        own.join(", ")
                    } else {
                        format!("{} item{}", own.len(), if own.len() == 1 { "" } else { "s" })
                    };
                    let pending = kind == ConfigTargetKind::Repository && rows.iter().any(|row| row.pending.is_some());
                    GridCell {
                        text,
                        full: Some(own.join(", ")),
                        set: !own.is_empty(),
                        effective: rows.iter().any(|row| row.source.as_str() == source_of(kind)),
                        needs_trust: pending.then_some(true),
                        ..GridCell::default()
                    }
                };
                return GridRow {
                    def: *def,
                    cells: GridCells {
                        global: cell(ConfigTargetKind::Global),
                        repository: cell(ConfigTargetKind::Repository),
                    },
                    note: None,
                    warn: None,
                };
            }
            let row = info.rows.iter().find(|entry| entry.key == def.id.as_str());
            let source = row.map_or("not set", |row| row.source.as_str());
            let cell = |kind: ConfigTargetKind| -> GridCell {
                let effective = source == source_of(kind);
                if let Some(own) = own_value(layers(kind), def.id, None) {
                    let needs_trust = kind == ConfigTargetKind::Repository
                        && !effective
                        && row.is_some_and(|row| row.pending.is_some());
                    return GridCell {
                        set: true,
                        effective,
                        needs_trust: needs_trust.then_some(true),
                        ..show(info, def.id, own)
                    };
                }
                if kind == ConfigTargetKind::Global
                    && source == "legacy dev_command"
                    && let Some(StringOrBool::String(raw)) = row.and_then(|row| row.raw.as_ref())
                {
                    return GridCell {
                        set: false,
                        effective: true,
                        legacy: Some(true),
                        ..show(info, def.id, &Value::String(raw.clone()))
                    };
                }
                if kind == ConfigTargetKind::Global && source == "built-in default" {
                    if def.id == SettingId::WorktreeLocation {
                        let text = home_path(&info.default_location, home);
                        return GridCell {
                            full: Some(text.clone()),
                            text,
                            set: false,
                            effective: true,
                            built_in: Some(true),
                            ..GridCell::default()
                        };
                    }
                    if let Some(value) = built_in_value(def.id) {
                        return GridCell {
                            set: false,
                            effective: true,
                            built_in: Some(true),
                            ..show(info, def.id, &value)
                        };
                    }
                }
                GridCell {
                    text: String::from("—"),
                    set: false,
                    effective: false,
                    ..GridCell::default()
                }
            };
            GridRow {
                def: *def,
                cells: GridCells {
                    global: cell(ConfigTargetKind::Global),
                    repository: cell(ConfigTargetKind::Repository),
                },
                note: None,
                warn: None,
            }
        })
        .collect()
}

/// The This repo cell of a global-only row: empty (the TS said `global only`; the cursor never stops there, Global is
/// selected instead).
fn global_only_cell() -> GridCell {
    GridCell {
        text: String::new(),
        set: false,
        effective: false,
        global_only: Some(true),
        ..GridCell::default()
    }
}

/// TS: settingsModel.ts NEEDS_TRUST_DETAIL.
pub const NEEDS_TRUST_DETAIL: &str = "Applies once trusted — you'll be asked the first time it runs (or press T)";

/// TS: settingsModel.ts CellDetail.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CellDetail {
    pub head: String,
    pub layer: Option<ConfigTargetKind>,
    pub relation: String,
    pub warn: Option<bool>,
    pub error: Option<bool>,
}

/// TS: settingsModel.ts cellDetail.
pub fn cell_detail(info: &SettingsInfo, row: &GridRow, column: ConfigTargetKind) -> CellDetail {
    let id = row.def.id;
    let base = |relation: String| CellDetail {
        head: layer_name(column).to_owned(),
        layer: Some(column),
        relation,
        ..CellDetail::default()
    };
    if is_app_flag(id) {
        return match column {
            ConfigTargetKind::Repository => base(String::from("global only: it is about your machine, not the repo")),
            ConfigTargetKind::Global if id == SettingId::ScrollSpeed => base(scroll_speed_detail(info)),
            ConfigTargetKind::Global if id == SettingId::AutoArchive => base(auto_archive_detail(info)),
            ConfigTargetKind::Global if id == SettingId::PlanConfirmation => {
                let (_, _, what) = plan_confirmation(info);
                base(if stored_plan_confirmation(info).is_some() {
                    what.to_owned()
                } else {
                    format!("Not set: {what}")
                })
            }
            ConfigTargetKind::Global => base(app_flag_detail(info, id).to_owned()),
        };
    }
    if let Some(problem) = column_problem(&info.targets, column) {
        return CellDetail {
            error: Some(true),
            ..base(problem)
        };
    }
    if column == ConfigTargetKind::Repository && info.repository.state == RepositoryState::Invalid {
        return CellDetail {
            error: Some(true),
            ..base(format!(
                "invalid ({}): e repairs it",
                info.repository.error.as_deref().unwrap_or("unknown error")
            ))
        };
    }
    let cell = row.cells.get(column);
    let other = row.cells.get(other_target(column));
    let list = matches!(row.def.control, SettingControl::Actions | SettingControl::Links);
    let truthy = |flag: Option<bool>| flag == Some(true);
    if truthy(cell.built_in) {
        return CellDetail {
            head: String::from("Built-in default"),
            relation: built_in_detail(id).to_owned(),
            ..CellDetail::default()
        };
    }
    if truthy(cell.legacy) {
        return base(String::from(
            "the legacy dev_command in config.json; setting a global Dev command replaces it",
        ));
    }
    if truthy(cell.needs_trust) {
        return CellDetail {
            warn: Some(true),
            ..base(NEEDS_TRUST_DETAIL.to_owned())
        };
    }
    if !cell.set {
        let relation = match column {
            ConfigTargetKind::Global if other.effective => "not set; this repo sets it",
            ConfigTargetKind::Global => built_in_detail(id),
            ConfigTargetKind::Repository if truthy(other.built_in) => "not set: the built-in default applies",
            ConfigTargetKind::Repository if other.effective => "not set: inherits global",
            ConfigTargetKind::Repository => "not set",
        };
        return base(relation.to_owned());
    }
    if !cell.effective {
        return base(String::from(match column {
            ConfigTargetKind::Global => "overridden by this repo",
            ConfigTargetKind::Repository => "not in effect",
        }));
    }
    if column == ConfigTargetKind::Repository {
        let relation = if list && other.effective {
            "merged with global (same names: this repo wins)"
        } else if other.set || truthy(other.legacy) {
            "overrides global"
        } else {
            "applies here"
        };
        // What an untrusted file may still do: preselect the n picker.
        let untrusted = if info.repository.state == RepositoryState::Trusted {
            None
        } else if row.def.section == SettingSection::General {
            Some("it only preselects n")
        } else {
            None
        };
        return base(match untrusted {
            Some(untrusted) => format!("{relation}, untrusted too: {untrusted}"),
            None => relation.to_owned(),
        });
    }
    base(String::from(if list && other.effective {
        "merged with this repo"
    } else if truthy(other.needs_trust) {
        "applies until this repo's value is trusted"
    } else {
        "inherited by this repo"
    }))
}

/// TS: settingsModel.ts ActionEntry.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionEntry {
    pub name: String,
    pub command: String,
    pub status: Option<String>,
    pub needs_trust: Option<bool>,
}

/// TS: settingsModel.ts layerActions result.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LayerActions {
    pub own: Vec<ActionEntry>,
    pub context: Vec<ActionEntry>,
}

/// TS: settingsModel.ts layerActions.
pub fn layer_actions(info: &SettingsInfo, kind: ConfigTargetKind) -> LayerActions {
    layer_entries(info, SettingId::Actions, kind)
}

/// [`layer_actions`] of a named-command list: `actions`, or (not in the TS) the Dev processes of `devCommand` (see
/// [`dev_processes_of`]). Dev does not merge across layers: the other layer's processes are context only while this
/// one sets none.
pub fn layer_entries(info: &SettingsInfo, id: SettingId, kind: ConfigTargetKind) -> LayerActions {
    let dev = id == SettingId::DevCommand;
    let commands = |layer: ConfigTargetKind| -> Vec<(String, String)> {
        let layer = info_layer(&info.targets, layer);
        match own_value(layer.as_ref(), id, None) {
            Some(Value::Object(map)) => map
                .iter()
                .filter_map(|(name, command)| command.as_str().map(|command| (name.clone(), command.to_owned())))
                .collect(),
            Some(Value::String(command)) if dev => vec![(derive_process_name(command, &[]), command.clone())],
            _ => Vec::new(),
        }
    };
    let pending: Vec<String> = info
        .rows
        .iter()
        .filter(|row| row.key == id.as_str() && row.pending.is_some())
        .map(|row| match (&row.entry, &row.pending) {
            (Some(entry), _) => entry.clone(),
            (None, Some(pending)) => derive_process_name(&pending.value, &[]),
            (None, None) => String::new(),
        })
        .collect();
    let pending: HashSet<&str> = pending.iter().map(String::as_str).collect();
    let mine = commands(kind);
    let mut theirs = commands(other_target(kind));
    if dev && !mine.is_empty() {
        theirs.clear();
    }
    let has = |list: &[(String, String)], name: &str| list.iter().any(|(entry, _)| entry == name);
    let repository = kind == ConfigTargetKind::Repository;
    let own = mine
        .iter()
        .map(|(name, command)| {
            if repository && pending.contains(name.as_str()) {
                return ActionEntry {
                    name: name.clone(),
                    command: command.clone(),
                    status: Some(String::from("⚠ needs trust")),
                    needs_trust: Some(true),
                };
            }
            let status = has(&theirs, name).then(|| {
                String::from(if repository {
                    "overrides global"
                } else {
                    "this repo overrides it"
                })
            });
            let status = status.filter(|_| !dev);
            ActionEntry {
                name: name.clone(),
                command: command.clone(),
                status,
                needs_trust: None,
            }
        })
        .collect();
    let context = theirs
        .iter()
        .filter(|(name, _)| !has(&mine, name))
        .map(|(name, command)| {
            let status = if repository {
                "global"
            } else if pending.contains(name.as_str()) {
                "this repo · ⚠ needs trust"
            } else {
                "this repo"
            };
            ActionEntry {
                name: name.clone(),
                command: command.clone(),
                status: Some(status.to_owned()),
                needs_trust: None,
            }
        })
        .collect();
    LayerActions { own, context }
}

/// TS: settingsModel.ts ChoiceOption.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub label: String,
    pub value: Option<StringOrBool>,
    pub detail: Option<String>,
    /// `detail` is a path (cut from the front).
    pub path: Option<bool>,
    /// Shown on its own line under the option.
    pub warning: Option<String>,
    /// Opens a text input (custom location).
    pub custom: Option<bool>,
}

/// TS: settingsModel.ts previewLocation.
pub fn preview_location(template: &str, vars: Option<&TemplateVars>) -> String {
    let Some(vars) = vars else {
        return template.to_owned();
    };
    match worktree_location(template, vars) {
        Ok(location) => home_path(&location, Some(&vars.home)),
        Err(error) => format!("invalid: {error}"),
    }
}

/// TS: settingsModel.ts choiceOptions.
pub fn choice_options(info: &SettingsInfo, id: SettingId, target: ConfigTargetKind) -> Vec<ChoiceOption> {
    let option = |label: &str, value: Option<StringOrBool>, detail: Option<&str>| ChoiceOption {
        label: label.to_owned(),
        value,
        detail: detail.map(str::to_owned),
        ..ChoiceOption::default()
    };
    let text = |value: &str| Some(StringOrBool::String(value.to_owned()));
    let flag = |value: bool| Some(StringOrBool::Bool(value));
    match id {
        SettingId::DefaultAgent => ["claude", "pi", "codex", "agy"]
            .iter()
            .map(|value| option(agent_label(value), text(value), None))
            .collect(),
        SettingId::DefaultWorkspace => ["none", "new", "existing"]
            .iter()
            .map(|value| option(workspace_label(value).unwrap_or(value), text(value), None))
            .collect(),
        SettingId::WorktreeBranchFrom => ["current", "default", "origin"]
            .iter()
            .map(|value| option(&branch_from_label(value, info), text(value), None))
            .collect(),
        SettingId::AgentHooks => vec![
            option(
                "on",
                flag(true),
                Some("Claude: automatic · Codex: needs its hooks set up"),
            ),
            option("off", flag(false), Some("attention from terminal activity only")),
        ],
        SettingId::Notifications => vec![
            option(
                "on",
                flag(true),
                Some("desktop notification when a session needs you or exits"),
            ),
            option("off", flag(false), None),
        ],
        SettingId::UpdateCheck => vec![
            option("on", flag(true), Some("look for a new Deckhand release once a day")),
            option("off", flag(false), Some("deckhand update still looks when you run it")),
        ],
        SettingId::PlanConfirmation => PLAN_CONFIRMATION_CHOICES
            .iter()
            .map(|(value, label, detail)| option(label, text(value), Some(detail)))
            .collect(),
        SettingId::AutoArchive => AUTO_ARCHIVE_CHOICES
            .iter()
            .map(|(days, detail)| option(&auto_archive_text(*days), text(&days.to_string()), Some(detail)))
            .collect(),
        SettingId::ScrollSpeed => {
            let current = scroll_speed_text(scroll_speed(info));
            let mut options: Vec<ChoiceOption> = SCROLL_SPEED_CHOICES
                .iter()
                .map(|(speed, detail)| {
                    let label = scroll_speed_text(*speed);
                    option(&label, text(&label), Some(detail))
                })
                .collect();
            // Any other speed, typed (Enter opens a text field) or set with + / − in Preview focus.
            let preset = options.iter().any(|option| option.label == current);
            options.push(match info.scroll_speed {
                Some(_) if !preset => ChoiceOption {
                    custom: Some(true),
                    ..option(
                        "custom…",
                        text(&current),
                        Some(&format!("{current} · {SCROLL_SPEED_EVEN}")),
                    )
                },
                _ => ChoiceOption {
                    custom: Some(true),
                    ..option(
                        "custom…",
                        None,
                        Some(&format!("type a number from 0 to 3 · {SCROLL_SPEED_EVEN}")),
                    )
                },
            });
            options
        }
        SettingId::WorktreeLocation => {
            let vars = info.vars.as_ref();
            let global_layer = if target == ConfigTargetKind::Repository {
                info_layer(&info.targets, ConfigTargetKind::Global)
            } else {
                None
            };
            let inherited = match own_value(global_layer.as_ref(), SettingId::WorktreeLocation, None) {
                Some(Value::String(global)) => ChoiceOption {
                    path: Some(true),
                    ..option("global default", None, Some(&preview_location(global, vars)))
                },
                _ => ChoiceOption {
                    path: Some(true),
                    ..option(
                        "Deckhand default",
                        None,
                        Some(&home_path(&info.default_location, vars.map(|vars| vars.home.as_str()))),
                    )
                },
            };
            let target_layer = info_layer(&info.targets, target);
            let custom = match own_value(target_layer.as_ref(), id, None) {
                Some(Value::String(own))
                    if !own.is_empty() && own != LOCATION_NEXT_TO_REPO && own != LOCATION_INSIDE_REPO =>
                {
                    ChoiceOption {
                        custom: Some(true),
                        path: Some(true),
                        ..option("custom…", text(own), Some(own))
                    }
                }
                _ => ChoiceOption {
                    custom: Some(true),
                    ..option("custom…", None, Some("type a template with {name}"))
                },
            };
            vec![
                inherited,
                ChoiceOption {
                    path: Some(true),
                    ..option(
                        "next to repo",
                        text(LOCATION_NEXT_TO_REPO),
                        Some(&preview_location(LOCATION_NEXT_TO_REPO, vars)),
                    )
                },
                ChoiceOption {
                    path: Some(true),
                    warning: (!info.inside_ignored).then(|| {
                        String::from("⚠ .worktrees/ is not gitignored — worktrees would show up as untracked files")
                    }),
                    ..option(
                        "inside repo",
                        text(LOCATION_INSIDE_REPO),
                        Some(&preview_location(LOCATION_INSIDE_REPO, vars)),
                    )
                },
                custom,
            ]
        }
        _ => Vec::new(),
    }
}

/// TS: settingsModel.ts currentChoice result (TS -1: `None`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CurrentChoice {
    /// The option to highlight first.
    pub index: Option<usize>,
    /// The option this layer stores (◉).
    pub current: Option<usize>,
}

/// TS: settingsModel.ts currentChoice.
pub fn current_choice(
    info: &SettingsInfo,
    id: SettingId,
    target: ConfigTargetKind,
    options: &[ChoiceOption],
) -> CurrentChoice {
    let position = |found: &dyn Fn(&ChoiceOption) -> bool| options.iter().position(found);
    if id == SettingId::PlanConfirmation {
        let current = Some(StringOrBool::String(plan_confirmation(info).0.to_owned()));
        let index = position(&|option| option.value == current);
        return CurrentChoice {
            index,
            current: stored_plan_confirmation(info).and(index),
        };
    }
    if id == SettingId::AutoArchive {
        let current = Some(StringOrBool::String(auto_archive_days(info).to_string()));
        let index = position(&|option| option.value == current);
        return CurrentChoice {
            index,
            current: stored_auto_archive_days(info).and(index),
        };
    }
    if id == SettingId::ScrollSpeed {
        let current = Some(StringOrBool::String(scroll_speed_text(scroll_speed(info))));
        let index = position(&|option| option.value == current);
        return CurrentChoice {
            index,
            current: info.scroll_speed.and(index),
        };
    }
    if is_app_flag(id) {
        let on = app_flag(info, id);
        let index = position(&|option| option.value == Some(StringOrBool::Bool(on)));
        return CurrentChoice {
            index,
            current: stored_flag(info, id).and(index),
        };
    }
    let layer = info_layer(&info.targets, target);
    let own = own_value(layer.as_ref(), id, None);
    if id == SettingId::WorktreeLocation {
        let Some(own) = own else {
            return CurrentChoice {
                index: Some(0),
                current: Some(0),
            };
        };
        let found = position(&|option| option.custom != Some(true) && same_value(option.value.as_ref(), Some(own)));
        let index = found.or_else(|| options.len().checked_sub(1));
        return CurrentChoice { index, current: index };
    }
    if let Some(own) = own {
        let index = position(&|option| same_value(option.value.as_ref(), Some(own)));
        return CurrentChoice {
            index: Some(index.unwrap_or(0)),
            current: index,
        };
    }
    let row = info.rows.iter().find(|entry| entry.key == id.as_str());
    let value = match row.and_then(|row| row.raw.as_ref()) {
        Some(raw) => Some(or_bool_value(raw)),
        None => row.map(|row| Value::String(row.value.clone())),
    };
    let index = position(&|option| same_value(option.value.as_ref(), value.as_ref()));
    CurrentChoice {
        index: Some(index.unwrap_or(0)),
        current: None,
    }
}

/// TS: settingsModel.ts choiceChange (`None` when the target already has that value).
pub fn choice_change(
    info: &SettingsInfo,
    id: SettingId,
    target: ConfigTargetKind,
    option: &ChoiceOption,
) -> Option<SettingChange> {
    let value = option.value.as_ref().map(or_bool_value);
    if id == SettingId::PlanConfirmation {
        let Some(StringOrBool::String(text)) = &option.value else {
            return None;
        };
        let unchanged = stored_plan_confirmation(info) == Some(text.as_str());
        return (!unchanged).then(|| SettingChange {
            path: vec![String::from("plan_confirmation")],
            value: Some(Value::String(text.clone())),
        });
    }
    if id == SettingId::AutoArchive {
        let Some(StringOrBool::String(text)) = &option.value else {
            return None;
        };
        let days = text.parse::<f64>().ok()?;
        let unchanged = stored_auto_archive_days(info) == Some(days);
        return (!unchanged).then(|| SettingChange {
            path: vec![String::from("auto_archive_days")],
            value: serde_json::Number::from_f64(days).map(Value::Number),
        });
    }
    if id == SettingId::ScrollSpeed {
        let Some(StringOrBool::String(text)) = &option.value else {
            return None;
        };
        let speed = text.parse::<f64>().ok()?;
        let unchanged = info.scroll_speed.is_some() && scroll_speed_text(scroll_speed(info)) == *text;
        return (!unchanged).then(|| SettingChange {
            path: vec![String::from("scroll_speed")],
            value: serde_json::Number::from_f64(speed).map(Value::Number),
        });
    }
    if let Some(flag) = app_flag_key(id) {
        // Agent signals not set stores either choice (on adds Codex); otherwise picking the current value changes nothing.
        let unchanged = if id == SettingId::AgentHooks {
            info.agent_hooks.map(StringOrBool::Bool) == option.value
        } else {
            Some(StringOrBool::Bool(app_flag(info, id))) == option.value
        };
        return (!unchanged).then(|| SettingChange {
            path: vec![flag.to_owned()],
            value,
        });
    }
    let layer = info_layer(&info.targets, target);
    if same_value(option.value.as_ref(), own_value(layer.as_ref(), id, None)) {
        return None;
    }
    Some(SettingChange {
        path: setting_path(id, None),
        value,
    })
}

/// TS: settingsModel.ts initialText.
pub fn initial_text(targets: &ConfigTargets, id: SettingId, target: ConfigTargetKind, entry: Option<&str>) -> String {
    let layer = info_layer(targets, target);
    match own_value(layer.as_ref(), id, entry) {
        Some(Value::String(own)) => own.clone(),
        _ => String::new(),
    }
}

/// TS: settingsModel.ts inheritedHint.
pub fn inherited_hint(
    info: &SettingsInfo,
    id: SettingId,
    target: ConfigTargetKind,
    entry: Option<&str>,
) -> Option<String> {
    if target == ConfigTargetKind::Repository {
        let global_layer = info_layer(&info.targets, ConfigTargetKind::Global);
        if let Some(Value::String(global)) = own_value(global_layer.as_ref(), id, entry) {
            return Some(format!("global: {global}"));
        }
        if id == SettingId::DevCommand
            && let Some(row) = info
                .rows
                .iter()
                .find(|row| row.key == "devCommand" && row.source == SettingSource::LegacyDevCommand)
            && let Some(StringOrBool::String(raw)) = &row.raw
        {
            return Some(format!("global: {raw} (legacy)"));
        }
    }
    match id {
        SettingId::DevCommand => Some(String::from("built-in: dev")),
        SettingId::WorktreeBranchName => Some(String::from("built-in: {name}")),
        _ => None,
    }
}

/// TS: settingsModel.ts MAX_ACTIONS.
pub const MAX_ACTIONS: usize = 30;

/// TS: settingsModel.ts MAX_ACTION_NAME.
pub const MAX_ACTION_NAME: usize = 48;

/// TS: settingsModel.ts ACTIONS_INTRO.
pub const ACTIONS_INTRO: &str = "Named shell commands you run with e on a session; they run in that session's worktree and show on its Terminal tab, beside the shell.";

/// TS: settingsModel.ts ACTION_NAME_RULES.
pub const ACTION_NAME_RULES: &str =
    "letters, numbers, spaces, _ . - · starts with a letter or number · up to 48 characters";

/// TS: settingsModel.ts ACTION_NAME_EXAMPLES.
pub const ACTION_NAME_EXAMPLES: &str = "e.g. test · lint frontend · db.migrate";

/// TS: settingsModel.ts ACTION_COMMAND_HELP.
pub const ACTION_COMMAND_HELP: &str =
    "Runs with your shell in the session's worktree, like typing it in a terminal · && pipes cd env vars all work";

/// TS: settingsModel.ts ACTION_COMMAND_EXAMPLES.
pub const ACTION_COMMAND_EXAMPLES: &str = "e.g. npm test · cd backend && .venv/bin/pytest -x · make lint";

/// TS: settingsModel.ts actionNameProblem.
pub fn action_name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some(String::from("type a name first"));
    }
    if name.starts_with(' ') {
        return Some(String::from("can't start with a space"));
    }
    if !name.starts_with(|ch: char| ch.is_ascii_alphanumeric()) {
        return Some(String::from("must start with a letter or number"));
    }
    if let Some(bad) = name
        .chars()
        .find(|ch| !(ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '_' | '.' | '-')))
    {
        let shown = if bad == '\t' {
            String::from("a tab")
        } else if VISIBLE_CHAR.is_match(bad.encode_utf8(&mut [0; 4])) {
            format!("\"{bad}\"")
        } else {
            format!("U+{:04X}", u32::from(bad))
        };
        return Some(format!("can't contain {shown}"));
    }
    if name.ends_with(' ') {
        return Some(String::from("can't end with a space"));
    }
    let length = jsstr::js_len(name);
    if length > MAX_ACTION_NAME {
        return Some(format!("too long: {length} characters (up to {MAX_ACTION_NAME})"));
    }
    let mut actions = Map::new();
    actions.insert(name.to_owned(), Value::String(String::from("x")));
    let mut probe = Map::new();
    probe.insert(String::from("actions"), Value::Object(actions));
    match validate_project_config(&Value::Object(probe), None) {
        Ok(_) => None,
        Err(_) => Some(format!("{name} is a reserved name")),
    }
}

/// TS: settingsModel.ts actionCount.
pub fn action_count(targets: &ConfigTargets, kind: ConfigTargetKind) -> usize {
    entry_count(targets, SettingId::Actions, kind)
}

/// [`action_count`] of a named-command list (`actions`, or the Dev processes: a single Dev command is one).
pub fn entry_count(targets: &ConfigTargets, id: SettingId, kind: ConfigTargetKind) -> usize {
    let layer = info_layer(targets, kind);
    match own_value(layer.as_ref(), id, None) {
        Some(Value::Object(entries)) => entries.len(),
        Some(Value::String(_)) if id == SettingId::DevCommand => 1,
        _ => 0,
    }
}

/// The most entries one layer's list may hold.
pub fn max_entries(id: SettingId) -> usize {
    if id == SettingId::DevCommand {
        MAX_DEV_PROCESSES
    } else {
        MAX_ACTIONS
    }
}

/// What one entry of a named-command list is called (`action`, `Dev process`).
pub fn entry_noun(id: SettingId) -> &'static str {
    if id == SettingId::DevCommand {
        "Dev process"
    } else {
        "action"
    }
}

/// Not in the TS: a name for the Dev process running `command`, unlike any of `taken`: the directory it `cd`s into
/// (`cd frontend && npm run dev` → `frontend`), else what it runs (`python3 server.py` → `server`, `npm run dev` →
/// `dev`, `make worker` → `worker`), else `dev`; `-2`, `-3`, … when taken.
pub fn derive_process_name(command: &str, taken: &[&str]) -> String {
    /// Commands that run what the next word names (`npm run dev`, `python3 server.py`).
    const RUNNERS: &[&str] = &[
        "npm", "pnpm", "yarn", "bun", "npx", "bunx", "deno", "node", "python", "python3", "uv", "poetry", "pipenv",
        "make", "just", "cargo", "go", "ruby", "bundle", "rails", "php", "dotnet", "mix",
    ];
    /// Words between a runner and what it runs.
    const VERBS: &[&str] = &["run", "exec", "start", "-m", "x"];
    let words: Vec<&str> = command.split_whitespace().collect();
    let base = |word: &str| -> String {
        let last = word.trim_end_matches('/').rsplit('/').next().unwrap_or(word);
        let stem = match last.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem,
            _ => last,
        };
        stem.to_owned()
    };
    let mut candidate = None;
    if words.first() == Some(&"cd")
        && let Some(dir) = words.get(1)
    {
        candidate = Some(base(dir.trim_end_matches(';')));
    }
    if candidate.is_none() {
        let mut rest = words
            .iter()
            .copied()
            .skip_while(|word| word.contains('=') || matches!(*word, "exec" | "sudo" | "env"));
        if let Some(first) = rest.next() {
            let program = base(first);
            let runs = RUNNERS
                .contains(&program.as_str())
                .then(|| rest.find(|word| !word.starts_with('-') && !VERBS.contains(word)))
                .flatten();
            candidate = Some(runs.map_or(program, base));
        }
    }
    let clean: String = candidate
        .unwrap_or_default()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
        .collect();
    let clean = clean.trim_start_matches(|ch: char| !ch.is_ascii_alphanumeric());
    let name: String = clean.chars().take(MAX_ACTION_NAME - 3).collect();
    let name = if name.is_empty() { String::from("dev") } else { name };
    if !taken.contains(&name.as_str()) {
        return name;
    }
    (2..)
        .map(|n| format!("{name}-{n}"))
        .find(|candidate| !taken.contains(&candidate.as_str()))
        .unwrap_or(name)
}

/// Not in the TS: `target`'s Dev processes as (name, command), in order. A single Dev command is one process, named
/// by [`derive_process_name`] (the name it keeps once a second process joins it).
pub fn dev_processes_of(targets: &ConfigTargets, target: ConfigTargetKind) -> Vec<(String, String)> {
    let layer = info_layer(targets, target);
    match own_value(layer.as_ref(), SettingId::DevCommand, None) {
        Some(Value::Object(processes)) => processes
            .iter()
            .filter_map(|(name, command)| command.as_str().map(|command| (name.clone(), command.to_owned())))
            .collect(),
        Some(Value::String(command)) => vec![(derive_process_name(command, &[]), command.clone())],
        _ => Vec::new(),
    }
}

/// Not in the TS: what is wrong with `name` for a Dev process of `target` (`renaming`: the process being renamed,
/// which may keep its own name).
pub fn dev_name_problem(
    targets: &ConfigTargets,
    target: ConfigTargetKind,
    name: &str,
    renaming: Option<&str>,
) -> Option<String> {
    if let Some(problem) = action_name_problem(name) {
        return Some(problem);
    }
    let taken = dev_processes_of(targets, target)
        .iter()
        .any(|(existing, _)| existing == name && Some(existing.as_str()) != renaming);
    taken.then(|| format!("{name} is already a Dev process here"))
}

/// Not in the TS: one edit of a layer's Dev processes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevEdit {
    /// A new process.
    Add {
        name: String,
        command: String,
    },
    /// An existing process (`name`), with its new name and command.
    Update {
        name: String,
        new_name: String,
        command: String,
    },
    Remove {
        name: String,
    },
}

/// Not in the TS: the change `edit` makes to `target`'s `devCommand`, written whole as a name → command map. A plain
/// command (written by hand) is the one process named by [`derive_process_name`]; it stays plain only while edits
/// keep that name and add nothing.
pub fn dev_command_change(
    targets: &ConfigTargets,
    target: ConfigTargetKind,
    edit: &DevEdit,
) -> std::result::Result<SettingChange, String> {
    let layer = info_layer(targets, target);
    let single = matches!(
        own_value(layer.as_ref(), SettingId::DevCommand, None),
        Some(Value::String(_))
    );
    let mut processes = dev_processes_of(targets, target);
    let check_command = |command: &str| match command_problem(command) {
        Some(_) if jsstr::js_trim(command).is_empty() => Err(String::from("Type a command")),
        Some(problem) => Err(problem),
        None => Ok(()),
    };
    let position = |processes: &[(String, String)], name: &str| {
        processes
            .iter()
            .position(|(entry, _)| entry == name)
            .ok_or_else(|| format!("{name} is not a Dev process here"))
    };
    let mut keep_single = single;
    match edit {
        DevEdit::Add { name, command } => {
            check_command(command)?;
            if processes.len() >= MAX_DEV_PROCESSES {
                return Err(format!(
                    "{} already has {MAX_DEV_PROCESSES} Dev processes, the most allowed: remove one (x) first",
                    layer_short(target)
                ));
            }
            if let Some(problem) = dev_name_problem(targets, target, name, None) {
                return Err(problem);
            }
            processes.push((name.clone(), command.clone()));
            keep_single = false;
        }
        DevEdit::Update {
            name,
            new_name,
            command,
        } => {
            check_command(command)?;
            if let Some(problem) = dev_name_problem(targets, target, new_name, Some(name)) {
                return Err(problem);
            }
            let at = position(&processes, name)?;
            processes[at] = (new_name.clone(), command.clone());
            keep_single = keep_single && new_name == name;
        }
        DevEdit::Remove { name } => {
            let at = position(&processes, name)?;
            processes.remove(at);
        }
    }
    let value = match processes.as_slice() {
        [] => None,
        [(_, command)] if keep_single => Some(Value::String(command.clone())),
        _ => Some(Value::Object(
            processes
                .into_iter()
                .map(|(name, command)| (name, Value::String(command)))
                .collect(),
        )),
    };
    Ok(SettingChange {
        path: setting_path(SettingId::DevCommand, None),
        value,
    })
}

/// Not in the TS: [`action_saved_message`] of a Dev process.
pub fn dev_process_saved_message(name: &str, target: ConfigTargetKind, trust: Option<SaveTrust>) -> String {
    format!(
        "Saved Dev process {name} to {}{} · D starts Dev",
        layer_short(target),
        repository_trust(target, trust)
    )
}

/// TS: settingsModel.ts actionNameCheck result.
#[skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NameCheck {
    pub error: Option<String>,
    pub note: Option<String>,
}

/// TS: settingsModel.ts actionNameCheck.
pub fn action_name_check(targets: &ConfigTargets, target: ConfigTargetKind, name: &str) -> NameCheck {
    let other = other_target(target);
    let full = (action_count(targets, target) >= MAX_ACTIONS).then(|| {
        format!(
            "{} already has {MAX_ACTIONS} actions, the most allowed: remove one (x) first",
            layer_short(target)
        )
    });
    if name.is_empty() {
        return NameCheck {
            error: full,
            note: None,
        };
    }
    let error = |error: String| NameCheck {
        error: Some(error),
        note: None,
    };
    let note = |note: String| NameCheck {
        error: None,
        note: Some(note),
    };
    if let Some(problem) = action_name_problem(name) {
        return error(problem);
    }
    if layer_sets(info_layer(targets, target).as_ref(), SettingId::Actions, Some(name)) {
        return note(format!("replaces the existing {name} action ({})", layer_short(target)));
    }
    if let Some(full) = full {
        return error(full);
    }
    if layer_sets(info_layer(targets, other).as_ref(), SettingId::Actions, Some(name)) {
        return note(if target == ConfigTargetKind::Repository {
            format!("overrides the global {name} action in this repo")
        } else {
            format!("adds a global {name} action; this repo's {name} action still wins here")
        });
    }
    note(format!("adds a new action to {}", layer_short(target)))
}

/// TS: settingsModel.ts commandProblem.
pub fn command_problem(text: &str) -> Option<String> {
    if jsstr::js_trim(text).is_empty() {
        return Some(String::from("type a command"));
    }
    if text.contains('\0') {
        return Some(String::from("can't contain a NUL character"));
    }
    let length = jsstr::js_len(text);
    if length > 8192 {
        return Some(format!("too long: {length} characters (up to 8192)"));
    }
    None
}

/// TS: settingsModel.ts textChange (`{change}` or `{error}`: the validation error to show while the input stays open).
pub fn text_change(id: SettingId, text: &str, entry: Option<&str>) -> std::result::Result<SettingChange, String> {
    let path = setting_path(id, entry);
    let blank = jsstr::js_trim(text).is_empty();
    if id == SettingId::Actions && blank {
        return Err(String::from("Type a command for the action"));
    }
    if matches!(id, SettingId::DevCommand | SettingId::SetupCommand) && blank {
        return Err(String::from("Type a command (x clears the setting instead)"));
    }
    let probe = path.iter().rev().fold(Value::String(text.to_owned()), |inner, key| {
        let mut object = Map::new();
        object.insert(key.clone(), inner);
        Value::Object(object)
    });
    if let Err(error) = validate_project_config(&probe, None) {
        return Err(error.to_string());
    }
    Ok(SettingChange {
        path,
        value: Some(Value::String(text.to_owned())),
    })
}

/// TS: settingsModel.ts initialLinks (`suggest` defaults to true).
pub fn initial_links(candidates: &[WorktreeCandidate], suggest: bool) -> IndexMap<String, bool> {
    candidates
        .iter()
        .map(|candidate| {
            let linked =
                candidate.configured.is_some() || (suggest && candidate.suggestion == CandidateSuggestion::Link);
            (candidate.path.clone(), linked)
        })
        .collect()
}

/// TS: settingsModel.ts LinkSelection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSelection {
    pub symlink: Vec<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Unlinked here but still linked by the other layer.
    pub still_linked: Vec<String>,
}

/// TS: settingsModel.ts linkSelection.
pub fn link_selection(
    target: Option<&Layer>,
    other: Option<&Layer>,
    candidates: &[WorktreeCandidate],
    links: &IndexMap<String, bool>,
) -> LinkSelection {
    let list = |layer: Option<&Layer>| -> Vec<String> { strings(own_value(layer, SettingId::WorktreeLinks, None)) };
    let own = list(target);
    let others: IndexSet<String> = list(other).into_iter().collect();
    let mut known: IndexMap<String, bool> = IndexMap::new();
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.configured != Some(CandidateConfigured::Files))
    {
        known.insert(
            candidate.path.clone(),
            links.get(&candidate.path).copied().unwrap_or(false),
        );
    }
    let unlinked = |entry: &String| known.get(entry) == Some(&false);
    let kept: Vec<String> = own.iter().filter(|entry| !unlinked(entry)).cloned().collect();
    let added: Vec<String> = known
        .iter()
        .filter(|(entry, linked)| **linked && !own.contains(entry) && !others.contains(*entry))
        .map(|(entry, _)| entry.clone())
        .collect();
    LinkSelection {
        symlink: kept.into_iter().chain(added.iter().cloned()).collect(),
        removed: own.iter().filter(|entry| unlinked(entry)).cloned().collect(),
        still_linked: others.iter().filter(|entry| unlinked(entry)).cloned().collect(),
        added,
    }
}

/// TS: settingsModel.ts trustNote.
pub fn trust_note(trust: Option<SaveTrust>) -> &'static str {
    match trust {
        Some(SaveTrust::Kept) => "still trusted",
        Some(SaveTrust::Created) => "created and trusted",
        Some(SaveTrust::Unreviewed) => "review required (the file had changes you haven't reviewed)",
        None => "reviewed before anything from it runs",
    }
}

/// TS: settingsModel.ts savedMessage options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SavedMessageOptions {
    pub cleared: bool,
    pub trust: Option<SaveTrust>,
}

/// TS: settingsModel.ts savedMessage.
pub fn saved_message(label: &str, target: ConfigTargetKind, options: SavedMessageOptions) -> String {
    let (verb, preposition) = if options.cleared {
        ("Cleared", "in")
    } else {
        ("Saved", "to")
    };
    format!(
        "{verb} {label} {preposition} {}{}",
        layer_short(target),
        repository_trust(target, options.trust)
    )
}

/// TS: settingsModel.ts actionSavedMessage.
pub fn action_saved_message(name: &str, target: ConfigTargetKind, trust: Option<SaveTrust>) -> String {
    format!(
        "Saved action {name} to {}{} · run it with e on a session",
        layer_short(target),
        repository_trust(target, trust)
    )
}

// Helpers -------------------------------------------------------------------------------------------------------

/// A character `actionNameProblem` quotes as itself (`/^[\p{L}\p{N}\p{P}\p{S}]$/u`); others are shown as `U+XXXX`.
static VISIBLE_CHAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}\p{P}\p{S}]$").expect("valid regex"));

/// TS WORKSPACE_LABELS.
fn workspace_label(value: &str) -> Option<&'static str> {
    match value {
        "none" => Some("no worktree"),
        "new" => Some("new worktree"),
        "existing" => Some("existing worktree"),
        _ => None,
    }
}

/// A `defaultAgent` option's label: the stored key, except Antigravity, whose key (`agy`, its binary) is not its name.
fn agent_label(value: &str) -> &str {
    match value {
        "agy" => crate::agents::agent_spec(deckhand_protocol::data::ProgramKey::Agy).label,
        _ => value,
    }
}

/// The config.json key of a global-only setting (TS `APP_FLAG[id]`).
fn app_flag_key(id: SettingId) -> Option<&'static str> {
    APP_FLAG.iter().find(|(flag, _)| *flag == id).map(|(_, key)| *key)
}

/// Not in the TS: `update_check` as config.json stores it. The daemon's settings info predates it, so it is read from
/// the global file's text the info carries.
fn stored_update_check(info: &SettingsInfo) -> Option<bool> {
    let raw = &info.targets.global.as_ref()?.raw;
    serde_json::from_str::<Value>(raw).ok()?.get("update_check")?.as_bool()
}

/// TS appFlag: Agent signals are on unless switched off (unset: Claude only, see hooksEnabled); Notifications are
/// off unless switched on; the Update check (not in the TS) is on unless switched off.
fn app_flag(info: &SettingsInfo, id: SettingId) -> bool {
    match id {
        SettingId::AgentHooks => info.agent_hooks != Some(false),
        SettingId::UpdateCheck => stored_update_check(info) != Some(false),
        _ => info.notifications,
    }
}

/// TS storedFlag: the value config.json stores for the flag, `None` when it stores none (Notifications off counts as
/// none).
fn stored_flag(info: &SettingsInfo, id: SettingId) -> Option<bool> {
    match id {
        SettingId::AgentHooks => info.agent_hooks,
        SettingId::UpdateCheck => stored_update_check(info),
        _ => info.notifications.then_some(true),
    }
}

fn layer_label(kind: ConfigTargetKind) -> &'static str {
    match kind {
        ConfigTargetKind::Global => "Global defaults are",
        ConfigTargetKind::Repository => "deckhand.json is",
    }
}

fn layer_short(kind: ConfigTargetKind) -> &'static str {
    match kind {
        ConfigTargetKind::Global => "global defaults",
        ConfigTargetKind::Repository => "this repo",
    }
}

/// ` · <trust note>` after a save to the repository file.
fn repository_trust(target: ConfigTargetKind, trust: Option<SaveTrust>) -> String {
    match target {
        ConfigTargetKind::Repository => format!(" · {}", trust_note(trust)),
        ConfigTargetKind::Global => String::new(),
    }
}

/// The explainSettings `source` of a layer's values.
fn source_of(kind: ConfigTargetKind) -> &'static str {
    match kind {
        ConfigTargetKind::Global => "global",
        ConfigTargetKind::Repository => "repo",
    }
}

fn target_document(targets: &ConfigTargets, kind: ConfigTargetKind) -> Option<&ProjectConfigDocument> {
    match kind {
        ConfigTargetKind::Global => targets.global.as_ref(),
        ConfigTargetKind::Repository => targets.repository.as_ref(),
    }
}

/// `JSON.parse(raw.replace(/^﻿/, ''))` with JS object semantics (key order, duplicate keys, number
/// normalisation); `None` when JSON.parse throws.
fn js_json_parse(raw: &str, surrogates: Surrogates) -> Option<Value> {
    let text = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    if json_parse_message(text).is_some() {
        return None;
    }
    // The normalised text writes each lone surrogate as a `\udxxx` escape and every other non-control character raw.
    let normalized = format_config_json(text).ok()?;
    serde_json::from_str(&rewrite_lone_surrogates(&normalized, surrogates)).ok()
}

/// What `js_json_parse` does with the lone surrogates JSON.parse keeps but a Rust string cannot hold.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Surrogates {
    /// Each becomes U+FFFD (lossy: for reading the layer).
    Replace,
    /// Each becomes `MARK` + its 4 lowercase hex digits, and a raw `MARK` becomes `MARK` + `fdd0`: reversible by
    /// `unmark`, and keys that differ only in their lone surrogates stay distinct.
    Mark,
}

/// A noncharacter that introduces a carried lone surrogate (or, followed by `fdd0`, stands for itself).
const MARK: char = '\u{FDD0}';

/// JSON `text` with the `\uD800`-`\uDFFF` escapes that do not form a pair rewritten per `surrogates`.
fn rewrite_lone_surrogates(text: &str, surrogates: Surrogates) -> String {
    let chars: Vec<char> = text.chars().collect();
    let unit_at = |at: usize| -> Option<u32> {
        if chars.get(at) != Some(&'\\') || chars.get(at + 1) != Some(&'u') {
            return None;
        }
        chars
            .get(at + 2..at + 6)?
            .iter()
            .try_fold(0, |unit, digit| Some(unit * 16 + digit.to_digit(16)?))
    };
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(&ch) = chars.get(i) {
        if ch != '\\' {
            if ch == MARK && surrogates == Surrogates::Mark {
                out.push_str(&format!("{MARK}fdd0"));
            } else {
                out.push(ch);
            }
            i += 1;
            continue;
        }
        let pair = matches!(unit_at(i), Some(0xD800..=0xDBFF)) && matches!(unit_at(i + 6), Some(0xDC00..=0xDFFF));
        let (take, lone) = match unit_at(i) {
            _ if pair => (12, None),
            Some(unit @ 0xD800..=0xDFFF) => (6, Some(unit)),
            Some(_) => (6, None),
            None => (2, None),
        };
        match (lone, surrogates) {
            (Some(_), Surrogates::Replace) => out.push_str("\\ufffd"),
            (Some(unit), Surrogates::Mark) => out.push_str(&format!("{MARK}{unit:04x}")),
            (None, _) => out.extend(chars.iter().skip(i).take(take)),
        }
        i += take;
    }
    out
}

/// `text` with each raw `MARK` written as `MARK` + `fdd0` (for strings that join a marked layer from outside).
fn escape_mark(text: &str) -> String {
    text.replace(MARK, &format!("{MARK}fdd0"))
}

/// `text` with marks undone: `MARK` + `fdd0` is `MARK` again; `MARK` + a surrogate's digits becomes `lone(digits)`.
fn unmark(text: &str, lone: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(MARK) {
        out.push_str(&rest[..at]);
        let after = &rest[at + MARK.len_utf8()..];
        // Marks are only ever followed by 4 ASCII hex digits.
        let digits = after.get(..4).unwrap_or(after);
        if digits == "fdd0" {
            out.push(MARK);
        } else {
            out.push_str(&lone(digits));
        }
        rest = &after[digits.len()..];
    }
    out.push_str(rest);
    out
}

/// `value` with `rewrite` applied to every string and object key (key order kept).
fn map_strings(value: &Value, rewrite: &impl Fn(&str) -> String) -> Value {
    match value {
        Value::String(text) => Value::String(rewrite(text)),
        Value::Array(items) => Value::Array(items.iter().map(|item| map_strings(item, rewrite)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (rewrite(key), map_strings(item, rewrite)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// TS valueAt: the value at `keys` through own properties of plain objects only.
fn value_at<'a, S: AsRef<str>>(layer: Option<&'a Layer>, keys: &[S]) -> Option<&'a Value> {
    let (last, parents) = keys.split_last()?;
    let mut current = layer?;
    for key in parents {
        current = current.get(key.as_ref())?.as_object()?;
    }
    current.get(last.as_ref())
}

/// The object at `keys` under `root` (`root` itself for no keys).
fn object_at_mut<'a>(root: &'a mut Layer, keys: &[String]) -> Option<&'a mut Layer> {
    let mut current = root;
    for key in keys {
        current = current.get_mut(key)?.as_object_mut()?;
    }
    Some(current)
}

/// A method every JS object inherits from Object.prototype (`parent[key]` is a function, not undefined).
fn inherited_function(key: &str) -> bool {
    matches!(
        key,
        "constructor"
            | "hasOwnProperty"
            | "isPrototypeOf"
            | "propertyIsEnumerable"
            | "toString"
            | "toLocaleString"
            | "valueOf"
            | "__defineGetter__"
            | "__defineSetter__"
            | "__lookupGetter__"
            | "__lookupSetter__"
    )
}

/// TS: `${change.path.slice(0, parents.length).join('.')} is not an object; ...`.
fn not_an_object(path: &[String], parents: usize) -> DhError {
    let shown: Vec<&str> = path.iter().take(parents).map(String::as_str).collect();
    DhError::msg(format!(
        "{} is not an object; press E to repair it first",
        shown.join(".")
    ))
}

/// `Object.keys(record(value))`.
fn record_keys(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// The string entries of an array (TS `strings`).
fn strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// JS `String(value)` for a JSON value.
fn js_string(value: &Value) -> String {
    match value {
        Value::Null => String::from("null"),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => JsNumber(number.as_f64().unwrap_or(f64::NAN)).to_js_string(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                item => js_string(item),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => String::from("[object Object]"),
    }
}

fn or_bool_value(value: &StringOrBool) -> Value {
    match value {
        StringOrBool::String(text) => Value::String(text.clone()),
        StringOrBool::Bool(flag) => Value::Bool(*flag),
    }
}

/// `option.value === value` (both may be undefined).
fn same_value(option: Option<&StringOrBool>, value: Option<&Value>) -> bool {
    match (option, value) {
        (None, None) => true,
        (Some(StringOrBool::String(a)), Some(Value::String(b))) => a == b,
        (Some(StringOrBool::Bool(a)), Some(Value::Bool(b))) => a == b,
        _ => false,
    }
}

fn branch_from_label(value: &str, info: &SettingsInfo) -> String {
    match value {
        "default" => format!(
            "default branch ({})",
            info.default_branch.as_deref().unwrap_or("none found")
        ),
        "origin" => match info.origin_branch.as_deref() {
            Some(branch) if !branch.is_empty() => format!("origin/{branch}, fetched"),
            _ => String::from("origin (no remote found)"),
        },
        _ => String::from("current checkout"),
    }
}

/// TS BUILT_IN_VALUE.
fn built_in_value(id: SettingId) -> Option<Value> {
    match id {
        SettingId::DefaultAgent => Some(Value::from("claude")),
        SettingId::DefaultWorkspace => Some(Value::from("none")),
        SettingId::DevCommand => Some(Value::from("dev")),
        SettingId::WorktreeBranchFrom => Some(Value::from("current")),
        SettingId::WorktreeBranchName => Some(Value::from("{name}")),
        _ => None,
    }
}

/// TS settingsGrid `show`: a value for display (`text`, `full`, `template`; the other fields default).
fn show(info: &SettingsInfo, id: SettingId, value: &Value) -> GridCell {
    let text = js_string(value);
    match id {
        SettingId::DefaultWorkspace => GridCell {
            text: workspace_label(&text).map_or(text.clone(), str::to_owned),
            ..GridCell::default()
        },
        // Not in the TS: Antigravity by name, not its key `agy`.
        SettingId::DefaultAgent if text == "agy" => GridCell {
            text: agent_label(&text).to_owned(),
            ..GridCell::default()
        },
        SettingId::WorktreeBranchFrom => GridCell {
            text: branch_from_label(&text, info),
            ..GridCell::default()
        },
        // Not in the TS: Dev's named processes, by name.
        SettingId::DevCommand if value.is_object() => {
            let names = record_keys(Some(value)).join(", ");
            GridCell {
                text: names.clone(),
                full: Some(names),
                ..GridCell::default()
            }
        }
        SettingId::WorktreeLocation => {
            let preview = preview_location(&text, info.vars.as_ref());
            GridCell {
                text: preview.clone(),
                full: Some(preview),
                template: Some(text),
                ..GridCell::default()
            }
        }
        _ => GridCell {
            text: text.clone(),
            full: Some(text),
            ..GridCell::default()
        },
    }
}

/// TS BUILT_IN: what a built-in value (or a setting nothing sets) means in practice.
fn built_in_detail(id: SettingId) -> &'static str {
    match id {
        SettingId::DefaultAgent => "Nothing sets it, so new sessions (n) start on claude.",
        SettingId::DefaultWorkspace => "Nothing sets it, so n offers \"no worktree\" (this checkout).",
        SettingId::DevCommand => "No Dev command is set, so d runs a shell command named `dev`.",
        SettingId::SetupCommand => "No setup command: new worktrees start the agent right away.",
        SettingId::Actions => "No actions yet: named commands you run with e on a session.",
        SettingId::WorktreeLocation => "Nothing sets it: new worktrees go in Deckhand's own folder.",
        SettingId::WorktreeBranchFrom => "Nothing sets it: new branches start at the current checkout.",
        SettingId::WorktreeBranchName => "Nothing sets it: new branches are named after the session.",
        SettingId::WorktreeLinks => "Nothing linked: new worktrees start without untracked files.",
        SettingId::AgentHooks => "Off: attention (! and the session markers) comes from terminal activity only.",
        SettingId::Notifications => "Off: no desktop notifications.",
        SettingId::ScrollSpeed => "Not set: 1, each wheel event as your terminal sends it.",
        SettingId::UpdateCheck => "Off: Deckhand doesn't look for new releases (deckhand update still does).",
        SettingId::AutoArchive => "Not set: done or merged sessions are archived after a week untouched.",
        SettingId::PlanConfirmation => "Not set: the orchestrator creates a plan once you agree to it in its chat.",
    }
}

/// Not in the TS: what the Scroll speed in effect does (Global's detail line).
fn scroll_speed_detail(info: &SettingsInfo) -> String {
    if info.scroll_speed.is_none() {
        return format!(
            "{} · when attached and in Preview focus (+ / − there change it too)",
            built_in_detail(SettingId::ScrollSpeed)
        );
    }
    let speed = scroll_speed_text(scroll_speed(info));
    format!("{speed}× the wheel events your terminal sends · when attached and in Preview focus (+ / − there too)")
}

/// TS appFlagDetail: what a global-only setting does when on (Notifications also says what Agent signals adds).
fn app_flag_detail(info: &SettingsInfo, id: SettingId) -> &'static str {
    if id == SettingId::AgentHooks && info.agent_hooks.is_none() {
        return "Not set: on for Claude (its state and what it asks), Pi, and Antigravity with its plugin · on adds Codex, \
                with its hooks set up";
    }
    if !app_flag(info, id) {
        return built_in_detail(id);
    }
    if id == SettingId::AgentHooks {
        return "new sessions report state and what they ask · Claude automatically, Codex via its own hooks";
    }
    if id == SettingId::UpdateCheck {
        return "once a day the daemon asks GitHub for the latest release · a new one shows in the header and on G";
    }
    if app_flag(info, SettingId::AgentHooks) {
        "a desktop notification when a session needs you or exits"
    } else {
        "a desktop notification when a session exits (Agent signals adds needs input / done)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_config::{
        ExplainContext, UserSettings, explain_settings, parse_project_config, trust_project_config,
    };
    use deckhand_protocol::Ordered;
    use deckhand_protocol::data::{LoadedProject, ProjectConfig, RepositoryInfo};
    use deckhand_testkit::{Case, Outcome, replay, tags};
    use serde_json::json;

    // Fixture arguments ---------------------------------------------------------------------------------------

    /// `Pick<SettingsInfo, 'targets'>`.
    #[derive(Deserialize)]
    struct WithTargets {
        targets: ConfigTargets,
    }

    /// `Pick<ProjectConfigDocument, 'raw' | 'exists' | 'kind'>`.
    #[derive(Deserialize)]
    struct DocumentArg {
        kind: ConfigTargetKind,
        raw: String,
        exists: bool,
    }

    #[derive(Deserialize)]
    struct RowArg {
        def: RowDefArg,
        cells: GridCells,
        note: Option<String>,
        warn: Option<bool>,
    }

    #[derive(Deserialize)]
    struct RowDefArg {
        id: SettingId,
    }

    #[derive(Deserialize, Default)]
    struct SavedOptionsArg {
        cleared: Option<bool>,
        trust: Option<SaveTrust>,
    }

    fn info_arg(case: &Case, index: usize) -> std::result::Result<SettingsInfo, String> {
        case.arg_as(index)
    }

    fn targets_arg(case: &Case, index: usize) -> std::result::Result<ConfigTargets, String> {
        Ok(case.arg_as::<WithTargets>(index)?.targets)
    }

    fn kind_arg(case: &Case, index: usize) -> std::result::Result<ConfigTargetKind, String> {
        case.arg_as(index)
    }

    fn id_arg(case: &Case, index: usize) -> std::result::Result<SettingId, String> {
        case.arg_as(index)
    }

    fn opt_str_arg(case: &Case, index: usize) -> std::result::Result<Option<String>, String> {
        if case.arg_is_undefined(index) {
            Ok(None)
        } else {
            Ok(Some(case.arg_str(index)?.to_owned()))
        }
    }

    fn layer_arg(case: &Case, index: usize) -> std::result::Result<Option<Layer>, String> {
        if case.arg_is_undefined(index) {
            Ok(None)
        } else {
            case.arg_as(index).map(Some)
        }
    }

    fn row_arg(case: &Case, index: usize) -> std::result::Result<GridRow, String> {
        let row: RowArg = case.arg_as(index)?;
        let def = SETTINGS
            .iter()
            .find(|def| def.id == row.def.id)
            .copied()
            .ok_or_else(|| String::from("unknown setting"))?;
        Ok(GridRow {
            def,
            cells: row.cells,
            note: row.note,
            warn: row.warn,
        })
    }

    /// WorktreeCandidates as the gen script builds them (`reason` may be missing).
    fn candidates_arg(case: &Case, index: usize) -> std::result::Result<Vec<WorktreeCandidate>, String> {
        let mut list = tags::untag(case.arg(index));
        if let Value::Array(items) = &mut list {
            for item in items {
                if let Value::Object(map) = item {
                    map.entry("reason").or_insert_with(|| Value::from(""));
                }
            }
        }
        serde_json::from_value(list).map_err(|error| error.to_string())
    }

    fn undefined_or<T: Serialize>(value: Option<T>) -> Value {
        match value {
            Some(value) => serde_json::to_value(value).unwrap_or(Value::Null),
            None => tags::undefined(),
        }
    }

    fn index(value: Option<usize>) -> i64 {
        value.map_or(-1, |value| value as i64)
    }

    // Fixture replays -----------------------------------------------------------------------------------------

    #[test]
    fn simple_parity() {
        replay(
            "settingsModel/isAppFlag",
            |case: &Case| -> std::result::Result<bool, String> { Ok(is_app_flag(id_arg(case, 0)?)) },
        );
        replay(
            "settingsModel/settingPath",
            |case: &Case| -> std::result::Result<Vec<String>, String> {
                Ok(setting_path(id_arg(case, 0)?, opt_str_arg(case, 1)?.as_deref()))
            },
        );
        replay(
            "settingsModel/otherTarget",
            |case: &Case| -> std::result::Result<ConfigTargetKind, String> { Ok(other_target(kind_arg(case, 0)?)) },
        );
        replay(
            "settingsModel/targetName",
            |case: &Case| -> std::result::Result<&str, String> { Ok(target_name(kind_arg(case, 0)?)) },
        );
        replay(
            "settingsModel/layerName",
            |case: &Case| -> std::result::Result<&str, String> { Ok(layer_name(kind_arg(case, 0)?)) },
        );
        replay(
            "settingsModel/homePath",
            |case: &Case| -> std::result::Result<String, String> {
                Ok(home_path(case.arg_str(0)?, opt_str_arg(case, 1)?.as_deref()))
            },
        );
        replay(
            "settingsModel/codexHookNote",
            |case: &Case| -> std::result::Result<String, String> {
                let status: CodexHookStatus = case.arg_as(0)?;
                Ok(codex_hook_note(&status, opt_str_arg(case, 1)?.as_deref()))
            },
        );
        replay(
            "settingsModel/previewLocation",
            |case: &Case| -> std::result::Result<String, String> {
                let vars: Option<TemplateVars> = if case.arg_is_undefined(1) {
                    None
                } else {
                    Some(case.arg_as(1)?)
                };
                Ok(preview_location(case.arg_str(0)?, vars.as_ref()))
            },
        );
    }

    #[test]
    fn layer_parity() {
        replay(
            "settingsModel/infoLayer",
            |case: &Case| -> std::result::Result<Value, String> {
                Ok(undefined_or(info_layer(&targets_arg(case, 0)?, kind_arg(case, 1)?)))
            },
        );
        replay(
            "settingsModel/layerSets",
            |case: &Case| -> std::result::Result<bool, String> {
                let layer = layer_arg(case, 0)?;
                Ok(layer_sets(
                    layer.as_ref(),
                    id_arg(case, 1)?,
                    opt_str_arg(case, 2)?.as_deref(),
                ))
            },
        );
        replay(
            "settingsModel/ownValue",
            |case: &Case| -> std::result::Result<Value, String> {
                let layer = layer_arg(case, 0)?;
                Ok(undefined_or(own_value(
                    layer.as_ref(),
                    id_arg(case, 1)?,
                    opt_str_arg(case, 2)?.as_deref(),
                )))
            },
        );
        replay("settingsModel/applyChange", |case: &Case| -> Outcome {
            let run = || -> std::result::Result<Result<String>, String> {
                let document: DocumentArg = case.arg_as(0)?;
                let document = ProjectConfigDocument {
                    kind: document.kind,
                    root: String::new(),
                    path: String::new(),
                    raw: document.raw,
                    revision: None,
                    exists: document.exists,
                };
                let change: SettingChange = case.arg_as(1)?;
                Ok(apply_change(&document, &change))
            };
            match run() {
                Ok(result) => result.into(),
                Err(error) => Outcome::throws(format!("bad args: {error}")),
            }
        });
    }

    #[test]
    fn grid_parity() {
        replay(
            "settingsModel/cellDetail",
            |case: &Case| -> std::result::Result<CellDetail, String> {
                Ok(cell_detail(&info_arg(case, 0)?, &row_arg(case, 1)?, kind_arg(case, 2)?))
            },
        );
        replay(
            "settingsModel/layerActions",
            |case: &Case| -> std::result::Result<LayerActions, String> {
                Ok(layer_actions(&info_arg(case, 0)?, kind_arg(case, 1)?))
            },
        );
        replay(
            "settingsModel/actionCount",
            |case: &Case| -> std::result::Result<usize, String> {
                Ok(action_count(&targets_arg(case, 0)?, kind_arg(case, 1)?))
            },
        );
        replay(
            "settingsModel/columnProblem",
            |case: &Case| -> std::result::Result<Value, String> {
                Ok(undefined_or(column_problem(&targets_arg(case, 0)?, kind_arg(case, 1)?)))
            },
        );
        replay(
            "settingsModel/initialColumn",
            |case: &Case| -> std::result::Result<ConfigTargetKind, String> {
                Ok(initial_column(&targets_arg(case, 0)?))
            },
        );
    }

    #[test]
    fn control_parity() {
        replay(
            "settingsModel/choiceOptions",
            |case: &Case| -> std::result::Result<Vec<ChoiceOption>, String> {
                Ok(choice_options(
                    &info_arg(case, 0)?,
                    id_arg(case, 1)?,
                    kind_arg(case, 2)?,
                ))
            },
        );
        replay(
            "settingsModel/currentChoice",
            |case: &Case| -> std::result::Result<Value, String> {
                let options: Vec<ChoiceOption> = case.arg_as(3)?;
                let choice = current_choice(&info_arg(case, 0)?, id_arg(case, 1)?, kind_arg(case, 2)?, &options);
                Ok(json!({"index": index(choice.index), "current": index(choice.current)}))
            },
        );
        replay(
            "settingsModel/choiceChange",
            |case: &Case| -> std::result::Result<Value, String> {
                let option: ChoiceOption = case.arg_as(3)?;
                Ok(undefined_or(choice_change(
                    &info_arg(case, 0)?,
                    id_arg(case, 1)?,
                    kind_arg(case, 2)?,
                    &option,
                )))
            },
        );
        replay(
            "settingsModel/initialText",
            |case: &Case| -> std::result::Result<String, String> {
                Ok(initial_text(
                    &targets_arg(case, 0)?,
                    id_arg(case, 1)?,
                    kind_arg(case, 2)?,
                    opt_str_arg(case, 3)?.as_deref(),
                ))
            },
        );
        replay(
            "settingsModel/inheritedHint",
            |case: &Case| -> std::result::Result<Value, String> {
                Ok(undefined_or(inherited_hint(
                    &info_arg(case, 0)?,
                    id_arg(case, 1)?,
                    kind_arg(case, 2)?,
                    opt_str_arg(case, 3)?.as_deref(),
                )))
            },
        );
    }

    #[test]
    fn action_parity() {
        replay(
            "settingsModel/actionNameProblem",
            |case: &Case| -> std::result::Result<Value, String> {
                Ok(undefined_or(action_name_problem(case.arg_str(0)?)))
            },
        );
        replay(
            "settingsModel/actionNameCheck",
            |case: &Case| -> std::result::Result<NameCheck, String> {
                Ok(action_name_check(
                    &targets_arg(case, 0)?,
                    kind_arg(case, 1)?,
                    case.arg_str(2)?,
                ))
            },
        );
        replay(
            "settingsModel/commandProblem",
            |case: &Case| -> std::result::Result<Value, String> { Ok(undefined_or(command_problem(case.arg_str(0)?))) },
        );
        replay(
            "settingsModel/textChange",
            |case: &Case| -> std::result::Result<Value, String> {
                Ok(
                    match text_change(id_arg(case, 0)?, case.arg_str(1)?, opt_str_arg(case, 2)?.as_deref()) {
                        Ok(change) => json!({"change": change}),
                        Err(error) => json!({"error": error}),
                    },
                )
            },
        );
    }

    #[test]
    fn link_and_message_parity() {
        replay(
            "settingsModel/initialLinks",
            |case: &Case| -> std::result::Result<IndexMap<String, bool>, String> {
                let suggest = if case.arg_is_undefined(1) {
                    true
                } else {
                    case.arg_bool(1)?
                };
                Ok(initial_links(&candidates_arg(case, 0)?, suggest))
            },
        );
        replay(
            "settingsModel/linkSelection",
            |case: &Case| -> std::result::Result<LinkSelection, String> {
                let (target, other) = (layer_arg(case, 0)?, layer_arg(case, 1)?);
                let links: IndexMap<String, bool> = case.arg_as(3)?;
                Ok(link_selection(
                    target.as_ref(),
                    other.as_ref(),
                    &candidates_arg(case, 2)?,
                    &links,
                ))
            },
        );
        replay(
            "settingsModel/trustNote",
            |case: &Case| -> std::result::Result<&str, String> {
                let trust: Option<SaveTrust> = if case.arg_is_undefined(0) {
                    None
                } else {
                    Some(case.arg_as(0)?)
                };
                Ok(trust_note(trust))
            },
        );
        replay(
            "settingsModel/savedMessage",
            |case: &Case| -> std::result::Result<String, String> {
                let options: SavedOptionsArg = if case.arg_is_undefined(2) {
                    SavedOptionsArg::default()
                } else {
                    case.arg_as(2)?
                };
                let options = SavedMessageOptions {
                    cleared: options.cleared.unwrap_or(false),
                    trust: options.trust,
                };
                Ok(saved_message(case.arg_str(0)?, kind_arg(case, 1)?, options))
            },
        );
        replay(
            "settingsModel/actionSavedMessage",
            |case: &Case| -> std::result::Result<String, String> {
                let trust: Option<SaveTrust> = if case.arg_is_undefined(2) {
                    None
                } else {
                    Some(case.arg_as(2)?)
                };
                Ok(action_saved_message(case.arg_str(0)?, kind_arg(case, 1)?, trust))
            },
        );
    }

    // Ported TS tests -----------------------------------------------------------------------------------------

    use ConfigTargetKind::{Global, Repository};

    fn vars() -> TemplateVars {
        TemplateVars {
            name: String::from("<name>"),
            repo: String::from("mono"),
            repo_parent: String::from("/dev"),
            repo_root: String::from("/dev/mono"),
            home: String::from("/home/me"),
        }
    }

    /// A SettingsInfo as the daemon builds it: explainSettings rows plus both documents as written.
    fn settings_info(
        repo_raw: Option<&str>,
        defaults: Option<Value>,
        trusted: bool,
        legacy_dev: Option<&str>,
    ) -> SettingsInfo {
        let config = match repo_raw {
            Some(raw) => parse_project_config(raw, None).expect("valid deckhand.json"),
            None => Ordered::new(ProjectConfig::default()),
        };
        let project = LoadedProject {
            root: String::from("/dev/mono"),
            trust_root: String::from("/dev/mono"),
            path: Some(String::from("/dev/mono/deckhand.json")),
            config,
            exists: repo_raw.is_some(),
            fingerprint: String::from("f"),
        };
        let mut user = UserSettings {
            defaults: defaults.clone(),
            dev_command: legacy_dev.map(str::to_owned),
            ..UserSettings::default()
        };
        if trusted {
            user.trusted_projects = Some(trust_project_config("/dev/mono", "f", user.trusted_projects.as_ref()));
        }
        let context = ExplainContext {
            vars: Some(vars()),
            user: Some(String::from("me")),
            config_dir: String::from("/state"),
            location_config_dir: Some(String::from("/state")),
        };
        let document = |kind: ConfigTargetKind, raw: Option<String>| ProjectConfigDocument {
            kind,
            root: String::from("/r"),
            path: String::from(if kind == Global {
                "/home/me/.deckhand/config.json"
            } else {
                "/dev/mono/deckhand.json"
            }),
            revision: raw.as_ref().map(|_| "x".repeat(64)),
            exists: raw.is_some(),
            raw: raw.unwrap_or_else(|| String::from("{}")),
        };
        let state = match (repo_raw, trusted) {
            (None, _) => RepositoryState::Absent,
            (Some(_), true) => RepositoryState::Trusted,
            (Some(_), false) => RepositoryState::Untrusted,
        };
        SettingsInfo {
            cwd: String::from("/dev/mono"),
            repo: String::from("mono"),
            repository: RepositoryInfo {
                state,
                path: Some(String::from("/dev/mono/deckhand.json")),
                error: None,
            },
            needs_review: !trusted && repo_raw.is_some(),
            global_error: None,
            rows: explain_settings(Some(&project), &user, &context).rows,
            targets: ConfigTargets {
                global: Some(document(Global, defaults.map(|defaults| defaults.to_string()))),
                global_error: None,
                repository: Some(document(Repository, repo_raw.map(str::to_owned))),
                repository_error: None,
            },
            vars: Some(vars()),
            default_location: String::from("/state/worktrees/<name>"),
            inside_ignored: false,
            default_branch: None,
            origin_branch: None,
            user: String::from("me"),
            agent_hooks: None,
            notifications: false,
            codex_hooks: None,
            notification_permission: None,
            scroll_speed: None,
        }
    }

    const REPO: &str = r#"{"devCommand":"npm run dev","actions":{"test":"npm test"},"worktree":{"location":"{repoParent}/worktrees/{name}","files":{"backend/.env":"{repoParent}/b.env"}}}"#;

    fn global() -> Value {
        json!({"defaultAgent": "pi", "worktree": {"symlink": ["shared"], "branchFrom": "origin"}})
    }

    fn with(mut base: Value, key: &str, value: Value) -> Value {
        if let Value::Object(map) = &mut base {
            map.insert(key.to_owned(), value);
        }
        base
    }

    fn row(info: &SettingsInfo, id: SettingId) -> GridRow {
        settings_grid(info)
            .into_iter()
            .find(|row| row.def.id == id)
            .expect("row")
    }

    fn cell(info: &SettingsInfo, id: SettingId, kind: ConfigTargetKind) -> Value {
        serde_json::to_value(row(info, id).cells.get(kind)).expect("cell")
    }

    fn detail(info: &SettingsInfo, id: SettingId, kind: ConfigTargetKind) -> CellDetail {
        cell_detail(info, &row(info, id), kind)
    }

    fn parse(raw: &str) -> Value {
        serde_json::from_str(raw).expect("json")
    }

    fn opt(label: &str, value: Option<StringOrBool>) -> ChoiceOption {
        ChoiceOption {
            label: label.to_owned(),
            value,
            ..ChoiceOption::default()
        }
    }

    fn text_value(value: &str) -> Option<StringOrBool> {
        Some(StringOrBool::String(value.to_owned()))
    }

    #[test]
    fn grid_lists_settings_in_screen_order() {
        let info = settings_info(Some(REPO), Some(global()), false, None);
        let labels: Vec<String> = settings_grid(&info)
            .iter()
            .map(|row| {
                format!(
                    "{}/{}",
                    serde_json::to_value(row.def.section).unwrap().as_str().unwrap(),
                    row.def.label
                )
            })
            .collect();
        assert_eq!(
            labels,
            [
                "General/Default agent",
                "General/Default workspace",
                "Commands/Dev command",
                "Commands/Setup command",
                "Commands/Actions",
                "Worktrees/Location",
                "Worktrees/Branch from",
                "Worktrees/Branch name",
                "Worktrees/Linked items",
                "Agents/Agent signals",
                "Agents/Notifications",
                "Agents/Scroll speed",
                "Agents/Plan confirmation",
                "Deckhand/Update check",
                "Deckhand/Auto-archive",
            ]
        );
    }

    #[test]
    fn untrusted_repository_values_stay_visible_while_global_or_built_in_values_apply() {
        use SettingId::*;
        let info = settings_info(Some(REPO), Some(global()), false, None);
        // Untrusted: the repository's Dev command sits in its cell (needs trust) while the built-in dev applies.
        assert_eq!(
            cell(&info, DevCommand, Repository),
            json!({"text": "npm run dev", "full": "npm run dev", "set": true, "effective": false, "needsTrust": true})
        );
        assert_eq!(
            cell(&info, DevCommand, Global),
            json!({"text": "dev", "full": "dev", "set": false, "effective": true, "builtIn": true})
        );
        assert_eq!(
            cell(&info, DefaultAgent, Global),
            json!({"text": "pi", "full": "pi", "set": true, "effective": true})
        );
        assert_eq!(
            cell(&info, DefaultAgent, Repository),
            json!({"text": "—", "set": false, "effective": false})
        );
        // Antigravity shows by name; `agy` is only what the file stores.
        let agy = settings_info(
            Some(REPO),
            Some(with(global(), "defaultAgent", json!("agy"))),
            false,
            None,
        );
        assert_eq!(cell(&agy, DefaultAgent, Global)["text"], "Antigravity");
        let setup = cell(&info, SetupCommand, Global);
        assert_eq!(
            (setup["text"].clone(), setup["effective"].clone()),
            (json!("—"), json!(false))
        );
        assert_eq!(
            cell(&info, WorktreeLocation, Repository),
            json!({"text": "/dev/worktrees/<name>", "full": "/dev/worktrees/<name>", "template": "{repoParent}/worktrees/{name}", "set": true, "effective": false, "needsTrust": true})
        );
        let location = cell(&info, WorktreeLocation, Global);
        assert_eq!(
            (location["text"].clone(), location["builtIn"].clone()),
            (json!("/state/worktrees/<name>"), json!(true))
        );
        let branch_from = cell(&info, WorktreeBranchFrom, Global);
        assert_eq!(
            (branch_from["text"].clone(), branch_from["effective"].clone()),
            (json!("origin (no remote found)"), json!(true))
        );
        // Lists: a compact summary per layer (action names, a count of linked items).
        let actions = cell(&info, Actions, Repository);
        assert_eq!(
            (
                actions["text"].clone(),
                actions["needsTrust"].clone(),
                cell(&info, Actions, Global)["text"].clone()
            ),
            (json!("test"), json!(true), json!("—"))
        );
        let (links_global, links_repo) = (
            cell(&info, WorktreeLinks, Global),
            cell(&info, WorktreeLinks, Repository),
        );
        assert_eq!(
            [
                links_global["text"].clone(),
                links_global["effective"].clone(),
                links_repo["text"].clone(),
                links_repo["full"].clone()
            ],
            [json!("1 item"), json!(true), json!("1 item"), json!("backend/.env")]
        );
        // The details line names the layer and how it relates to the other one, or what the built-in means.
        assert_eq!(
            serde_json::to_value(detail(&info, DevCommand, Repository)).unwrap(),
            json!({"head": "This repo", "layer": "repository", "relation": "Applies once trusted — you'll be asked the first time it runs (or press T)", "warn": true})
        );
        assert_eq!(
            serde_json::to_value(detail(&info, DevCommand, Global)).unwrap(),
            json!({"head": "Built-in default", "relation": "No Dev command is set, so d runs a shell command named `dev`."})
        );
        assert_eq!(detail(&info, DefaultAgent, Global).relation, "inherited by this repo");
        assert_eq!(
            detail(&info, DefaultAgent, Repository).relation,
            "not set: inherits global"
        );
        assert_eq!(detail(&info, DevCommand, Global).head, "Built-in default");
    }

    #[test]
    fn trusted_repository_scalars_override_global_values_and_lists_merge() {
        use SettingId::*;
        let trusted_global = with(global(), "devCommand", json!("printf global"));
        let trusted = settings_info(Some(REPO), Some(trusted_global.clone()), true, None);
        assert_eq!(
            [
                cell(&trusted, DevCommand, Repository)["effective"].clone(),
                cell(&trusted, DevCommand, Global)["effective"].clone(),
                cell(&trusted, DevCommand, Global)["text"].clone()
            ],
            [json!(true), json!(false), json!("printf global")]
        );
        assert_eq!(detail(&trusted, DevCommand, Repository).relation, "overrides global");
        assert_eq!(detail(&trusted, DevCommand, Global).relation, "overridden by this repo");
        assert_eq!(
            [
                cell(&trusted, WorktreeLocation, Global)["text"].clone(),
                cell(&trusted, WorktreeLocation, Repository)["effective"].clone()
            ],
            [json!("—"), json!(true)]
        );
        assert_eq!(
            [
                cell(&trusted, WorktreeLinks, Global)["effective"].clone(),
                cell(&trusted, WorktreeLinks, Repository)["effective"].clone()
            ],
            [json!(true), json!(true)]
        );
    }

    #[test]
    fn repository_suggestions_do_not_require_trust() {
        use SettingId::*;
        let suggestion = settings_info(
            Some(r#"{"defaultAgent":"codex","worktree":{"hook":false}}"#),
            Some(global()),
            false,
            None,
        );
        let agent = cell(&suggestion, DefaultAgent, Repository);
        assert_eq!(
            [
                agent["effective"].clone(),
                agent.get("needsTrust").cloned().unwrap_or(Value::Null),
                cell(&suggestion, DefaultAgent, Global)["effective"].clone()
            ],
            [json!(true), Value::Null, json!(false)]
        );
        assert_eq!(
            detail(&suggestion, DefaultAgent, Repository).relation,
            "overrides global, untrusted too: it only preselects n"
        );
        // A legacy worktree.hook is ignored: no row shows it.
        assert!(
            settings_grid(&suggestion)
                .iter()
                .all(|row| row.def.label != "Creation hook")
        );
    }

    #[test]
    fn legacy_dev_command_stays_visible_in_the_global_cell() {
        use SettingId::*;
        let legacy = settings_info(Some("{}"), None, false, Some("make dev"));
        assert_eq!(
            cell(&legacy, DevCommand, Global),
            json!({"text": "make dev", "full": "make dev", "set": false, "effective": true, "legacy": true})
        );
    }

    #[test]
    fn clearing_a_repository_value_restores_the_global_value() {
        use SettingId::*;
        let trusted_global = with(global(), "devCommand", json!("printf global"));
        let trusted = settings_info(Some(REPO), Some(trusted_global.clone()), true, None);
        let raw = apply_change(
            trusted.targets.repository.as_ref().unwrap(),
            &SettingChange {
                path: vec![String::from("devCommand")],
                value: None,
            },
        )
        .unwrap();
        let cleared = settings_info(Some(&raw), Some(trusted_global), true, None);
        assert_eq!(
            [
                cell(&cleared, DevCommand, Repository)["text"].clone(),
                cell(&cleared, DevCommand, Global)["effective"].clone()
            ],
            [json!("—"), json!(true)]
        );
    }

    #[test]
    fn global_only_settings_leave_the_repository_cells_empty() {
        let info = settings_info(Some(REPO), Some(global()), false, None);
        for id in [
            SettingId::AgentHooks,
            SettingId::Notifications,
            SettingId::ScrollSpeed,
            SettingId::UpdateCheck,
        ] {
            let row = row(&info, id);
            assert!(row.def.global_only, "{id:?}");
            assert_eq!(row.def.control, SettingControl::Choice, "{id:?}");
            assert_eq!(
                row.cells.repository,
                GridCell {
                    global_only: Some(true),
                    ..GridCell::default()
                },
                "{id:?}"
            );
            assert!(row.cells.global.effective, "{id:?}");
        }
    }

    // Not in the TS: the Update check is on unless config.json says `update_check: false`, read from the global
    // file's text (the daemon's settings info does not carry it).
    #[test]
    fn update_check_row() {
        use SettingId::UpdateCheck;
        let unset = settings_info(Some(REPO), Some(global()), false, None);
        let cell = row(&unset, UpdateCheck).cells.global;
        assert_eq!((cell.text.as_str(), cell.set, cell.built_in), ("on", false, Some(true)));
        assert!(detail(&unset, UpdateCheck, Global).relation.starts_with("once a day"));
        let options = choice_options(&unset, UpdateCheck, Global);
        assert_eq!(
            choice_change(&unset, UpdateCheck, Global, &options[1]),
            Some(SettingChange {
                path: vec![String::from("update_check")],
                value: Some(json!(false)),
            })
        );
        let off = settings_info(
            Some(REPO),
            Some(with(global(), "update_check", json!(false))),
            false,
            None,
        );
        let cell = row(&off, UpdateCheck).cells.global;
        assert_eq!((cell.text.as_str(), cell.set), ("off", true));
        assert!(
            detail(&off, UpdateCheck, Global)
                .relation
                .starts_with("Off: Deckhand doesn't look")
        );
        assert_eq!(choice_change(&off, UpdateCheck, Global, &options[1]), None);
    }

    // Not in the TS: Plan confirmation is global only: off unless set, then large plans or always.
    #[test]
    fn plan_confirmation_row() {
        use SettingId::PlanConfirmation;
        let unset = settings_info(Some(REPO), Some(global()), false, None);
        let cell = row(&unset, PlanConfirmation).cells.global;
        assert_eq!(
            (cell.text.as_str(), cell.set, cell.built_in),
            ("off", false, Some(true))
        );
        assert!(
            detail(&unset, PlanConfirmation, Global)
                .relation
                .starts_with("Not set: the orchestrator creates a plan")
        );
        let options = choice_options(&unset, PlanConfirmation, Global);
        let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, ["off", "large plans", "always"]);
        assert_eq!(
            choice_change(&unset, PlanConfirmation, Global, &options[2]),
            Some(SettingChange {
                path: vec![String::from("plan_confirmation")],
                value: Some(json!("always")),
            })
        );
        let large = settings_info(
            Some(REPO),
            Some(with(global(), "plan_confirmation", json!("large"))),
            false,
            None,
        );
        let cell = row(&large, PlanConfirmation).cells.global;
        assert_eq!((cell.text.as_str(), cell.set), ("large plans", true));
        assert_eq!(
            current_choice(&large, PlanConfirmation, Global, &options).current,
            Some(1)
        );
        assert_eq!(choice_change(&large, PlanConfirmation, Global, &options[1]), None);
    }

    // Not in the TS: Auto-archive is a global-only number of days, a week unless set, 0 for off.
    #[test]
    fn auto_archive_row() {
        use SettingId::AutoArchive;
        let unset = settings_info(Some(REPO), Some(global()), false, None);
        let cell = row(&unset, AutoArchive).cells.global;
        assert_eq!(
            (cell.text.as_str(), cell.set, cell.built_in),
            ("7 days", false, Some(true))
        );
        assert!(
            detail(&unset, AutoArchive, Global)
                .relation
                .starts_with("Not set: exited sessions marked done")
        );
        let options = choice_options(&unset, AutoArchive, Global);
        let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, ["off", "3 days", "7 days", "14 days", "30 days"]);
        let current = current_choice(&unset, AutoArchive, Global, &options);
        assert_eq!((current.index, current.current), (Some(2), None));
        assert_eq!(
            choice_change(&unset, AutoArchive, Global, &options[0]),
            Some(SettingChange {
                path: vec![String::from("auto_archive_days")],
                value: Some(json!(0.0)),
            })
        );
        let off = settings_info(
            Some(REPO),
            Some(with(global(), "auto_archive_days", json!(0))),
            false,
            None,
        );
        let cell = row(&off, AutoArchive).cells.global;
        assert_eq!((cell.text.as_str(), cell.set), ("off", true));
        assert!(
            detail(&off, AutoArchive, Global)
                .relation
                .starts_with("off: exited sessions stay")
        );
        assert_eq!(choice_change(&off, AutoArchive, Global, &options[0]), None);
    }

    // Not in the TS: Scroll speed is a global-only number with a few choices, plus one set with + / −.
    #[test]
    fn scroll_speed_row() {
        use SettingId::ScrollSpeed;
        let mut info = settings_info(Some(REPO), Some(global()), false, None);
        assert_eq!(
            serde_json::to_value(row(&info, ScrollSpeed).cells).unwrap(),
            json!({"global": {"text": "1", "set": false, "effective": true, "builtIn": true}, "repository": {"text": "", "set": false, "effective": false, "globalOnly": true}})
        );
        assert!(detail(&info, ScrollSpeed, Global).relation.starts_with("Not set: 1"));
        let labels = |info: &SettingsInfo| -> Vec<String> {
            choice_options(info, ScrollSpeed, Global)
                .into_iter()
                .map(|option| option.label)
                .collect()
        };
        assert_eq!(labels(&info), ["0.5", "1", "2", "3", "custom…"]);
        let options = choice_options(&info, ScrollSpeed, Global);
        // Unset: 1 is highlighted but not stored, so picking it saves it.
        assert_eq!(
            current_choice(&info, ScrollSpeed, Global, &options),
            CurrentChoice {
                index: Some(1),
                current: None
            }
        );
        assert_eq!(
            choice_change(&info, ScrollSpeed, Global, &options[1]),
            Some(SettingChange {
                path: vec![String::from("scroll_speed")],
                value: Some(json!(1.0)),
            })
        );
        // Stored: picking it again changes nothing, another choice is a number.
        info.scroll_speed = Some(2.0);
        assert_eq!(row(&info, ScrollSpeed).cells.global.text, "2");
        assert_eq!(choice_change(&info, ScrollSpeed, Global, &options[2]), None);
        assert_eq!(
            choice_change(&info, ScrollSpeed, Global, &options[0]).and_then(|change| change.value),
            Some(json!(0.5))
        );
        // custom… opens a text field: empty for a preset, else the speed in effect (typed, or from + / −).
        assert_eq!(options[4].custom, Some(true));
        assert_eq!(options[4].value, None);
        info.scroll_speed = Some(0.7000000000000001);
        assert_eq!(row(&info, ScrollSpeed).cells.global.text, "0.7");
        let options = choice_options(&info, ScrollSpeed, Global);
        assert_eq!(options[4].value, Some(StringOrBool::String(String::from("0.7"))));
        assert_eq!(
            options[4].detail.as_deref(),
            Some("0.7 · whole numbers scroll most evenly")
        );
        assert_eq!(current_choice(&info, ScrollSpeed, Global, &options).current, Some(4));
        // Out of range: shown as used.
        info.scroll_speed = Some(9.0);
        assert_eq!(row(&info, ScrollSpeed).cells.global.text, "3");
    }

    // Not in the TS: what custom… accepts for Scroll speed.
    #[test]
    fn typed_scroll_speeds() {
        assert_eq!(parse_scroll_speed("1.5"), Ok(1.5));
        assert_eq!(parse_scroll_speed(" 0.25 "), Ok(0.25));
        assert_eq!(parse_scroll_speed("0"), Ok(0.0));
        assert_eq!(parse_scroll_speed("3"), Ok(3.0));
        assert_eq!(parse_scroll_speed("1.234"), Ok(1.23));
        for bad in ["", "fast", "1,5", "NaN", "inf"] {
            assert_eq!(
                parse_scroll_speed(bad),
                Err(String::from("A number from 0 to 3, e.g. 1.5")),
                "{bad}"
            );
        }
        for out in ["3.5", "-1"] {
            assert_eq!(
                parse_scroll_speed(out),
                Err(String::from("From 0 to 3 (0 ignores the wheel)")),
                "{out}"
            );
        }
    }

    #[test]
    fn global_only_flags() {
        // Detection (codexHookCommands / codexHookState) is settingsInfo.ts, ported and tested with I7.
        use SettingId::*;
        // Agent signals not set: on (built in) for Claude; either choice is stored (on adds Codex).
        let unset = settings_info(Some(REPO), Some(global()), false, None);
        assert_eq!(
            serde_json::to_value(row(&unset, AgentHooks).cells).unwrap(),
            json!({"global": {"text": "on", "set": false, "effective": true, "builtIn": true}, "repository": {"text": "", "set": false, "effective": false, "globalOnly": true}})
        );
        assert!(
            detail(&unset, AgentHooks, Global)
                .relation
                .starts_with("Not set: on for Claude")
        );
        assert!(
            detail(&unset, AgentHooks, Repository)
                .relation
                .starts_with("global only")
        );
        let options = choice_options(&unset, AgentHooks, Global);
        assert_eq!(
            current_choice(&unset, AgentHooks, Global, &options),
            CurrentChoice {
                index: Some(0),
                current: None
            }
        );
        assert_eq!(
            choice_change(&unset, AgentHooks, Global, &opt("on", Some(StringOrBool::Bool(true)))),
            Some(SettingChange {
                path: vec![String::from("agent_hooks")],
                value: Some(json!(true))
            })
        );
        assert_eq!(
            choice_change(&unset, AgentHooks, Global, &opt("off", Some(StringOrBool::Bool(false)))),
            Some(SettingChange {
                path: vec![String::from("agent_hooks")],
                value: Some(json!(false))
            })
        );
        assert_eq!(
            choice_change(
                &unset,
                Notifications,
                Global,
                &opt("off", Some(StringOrBool::Bool(false)))
            ),
            None
        );
        // Switched off: stored, so it is no built-in.
        let off = SettingsInfo {
            agent_hooks: Some(false),
            ..unset.clone()
        };
        assert_eq!(
            serde_json::to_value(&row(&off, AgentHooks).cells.global).unwrap(),
            json!({"text": "off", "set": true, "effective": true})
        );
        assert!(detail(&off, AgentHooks, Global).relation.starts_with("Off: attention"));
        let options = choice_options(&off, AgentHooks, Global);
        assert_eq!(
            current_choice(&off, AgentHooks, Global, &options),
            CurrentChoice {
                index: Some(1),
                current: Some(1)
            }
        );
        assert_eq!(
            choice_change(&off, AgentHooks, Global, &opt("off", Some(StringOrBool::Bool(false)))),
            None
        );

        let codex = CodexHookStatus {
            state: CodexHookState::Missing,
            file: String::from("/home/me/.codex/hooks.json"),
            file_exists: false,
            command: String::from("deckhand hooks codex"),
        };
        let on = SettingsInfo {
            agent_hooks: Some(true),
            codex_hooks: Some(codex.clone()),
            ..off.clone()
        };
        assert_eq!(
            serde_json::to_value(&row(&on, AgentHooks).cells.global).unwrap(),
            json!({"text": "on", "set": true, "effective": true, "warning": "Codex"})
        );
        let on_row = row(&on, AgentHooks);
        assert_eq!(
            (on_row.note.as_deref(), on_row.warn),
            (
                Some("Codex hooks not set up: deckhand hooks codex > ~/.codex/hooks.json, then /hooks in Codex"),
                Some(true)
            )
        );
        assert_eq!(
            codex_hook_note(
                &CodexHookStatus {
                    file_exists: true,
                    ..codex
                },
                Some("/home/me")
            ),
            "Codex hooks not set up: deckhand hooks codex → merge into ~/.codex/hooks.json, then /hooks in Codex"
        );
        // Notifications alone cover exits; Agent signals adds needs input / done.
        let notify = SettingsInfo {
            notifications: true,
            ..off.clone()
        };
        assert!(
            cell_detail(&notify, &row(&off, Notifications), Global)
                .relation
                .contains("exits (Agent signals adds")
        );
    }

    // Not in the TS: the Notifications row says when macOS blocks them or never got an answer.
    #[test]
    fn notifications_say_when_macos_does_not_allow_them() {
        let base = SettingsInfo {
            notifications: true,
            ..settings_info(None, None, true, None)
        };
        let with = |permission: Option<NotificationPermission>| {
            row(
                &SettingsInfo {
                    notification_permission: permission,
                    ..base.clone()
                },
                SettingId::Notifications,
            )
        };
        for quiet in [None, Some(NotificationPermission::Allowed)] {
            let row = with(quiet);
            assert_eq!((row.note, row.warn, row.cells.global.warning), (None, None, None));
        }
        let blocked = with(Some(NotificationPermission::Blocked));
        assert_eq!(blocked.cells.global.warning.as_deref(), Some("macOS"));
        assert_eq!(blocked.warn, Some(true));
        assert!(
            blocked
                .note
                .unwrap()
                .contains("System Settings › Notifications › Deckhand › Allow Notifications")
        );
        let waiting = with(Some(NotificationPermission::NotAsked));
        assert!(waiting.note.unwrap().starts_with("macOS is waiting for an answer"));
        // Off: whatever macOS says, there is nothing to fix.
        let off = row(
            &SettingsInfo {
                notifications: false,
                notification_permission: Some(NotificationPermission::Blocked),
                ..base.clone()
            },
            SettingId::Notifications,
        );
        assert_eq!((off.note, off.warn), (None, None));
    }

    // Not in the TS: a Dev process is named from its command.
    #[test]
    fn dev_process_names_come_from_their_commands() {
        let name = |command: &str| derive_process_name(command, &[]);
        assert_eq!(name("cd frontend && npm run dev"), "frontend");
        assert_eq!(name("cd ./apps/web/ && pnpm dev"), "web");
        assert_eq!(name("python3 server.py"), "server");
        assert_eq!(name("PORT=8000 exec python3 -m uvicorn app:main"), "uvicorn");
        assert_eq!(name("npm run dev"), "dev");
        assert_eq!(name("make worker"), "worker");
        assert_eq!(name("docker compose up"), "docker");
        assert_eq!(name("./bin/tunnel.sh --port 9000"), "tunnel");
        assert_eq!(name("cargo run"), "cargo");
        assert_eq!(name("$(echo hi)"), "echo");
        assert_eq!(name("   "), "dev");
        assert_eq!(derive_process_name("npm run dev", &["dev", "dev-2"]), "dev-3");
    }

    // Not in the TS: Dev edits write the whole devCommand as a map; a hand-written plain command stays plain while
    // an edit keeps its name.
    #[test]
    fn dev_edits_write_the_whole_dev_command() {
        let info = |config: Value| settings_info(Some(&config.to_string()), None, true, None);
        let apply = |config: Value, edit: DevEdit| -> std::result::Result<Option<Value>, String> {
            dev_command_change(&info(config).targets, Repository, &edit).map(|change| change.value)
        };
        let add = |name: &str, command: &str| DevEdit::Add {
            name: name.to_owned(),
            command: command.to_owned(),
        };
        let update = |name: &str, new_name: &str, command: &str| DevEdit::Update {
            name: name.to_owned(),
            new_name: new_name.to_owned(),
            command: command.to_owned(),
        };
        assert_eq!(
            apply(json!({}), add("web", "npm run dev")),
            Ok(Some(json!({"web": "npm run dev"})))
        );
        assert_eq!(
            apply(json!({"devCommand": "npm run dev"}), add("web", "cd web && npm start")),
            Ok(Some(json!({"dev": "npm run dev", "web": "cd web && npm start"})))
        );
        assert_eq!(
            apply(json!({"devCommand": "npm run dev"}), add("dev", "x")),
            Err(String::from("dev is already a Dev process here"))
        );
        assert_eq!(
            apply(json!({"devCommand": "npm run dev"}), update("dev", "dev", "npm start")),
            Ok(Some(json!("npm start")))
        );
        assert_eq!(
            apply(
                json!({"devCommand": "npm run dev"}),
                update("dev", "api", "npm run dev")
            ),
            Ok(Some(json!({"api": "npm run dev"})))
        );
        assert_eq!(
            apply(json!({"devCommand": {"a": "1", "b": "2"}}), update("a", "b", "1")),
            Err(String::from("b is already a Dev process here"))
        );
        assert_eq!(
            apply(
                json!({"devCommand": {"a": "1", "b": "2"}}),
                DevEdit::Remove {
                    name: String::from("a")
                }
            ),
            Ok(Some(json!({"b": "2"})))
        );
        assert_eq!(
            apply(
                json!({"devCommand": "npm run dev"}),
                DevEdit::Remove {
                    name: String::from("dev")
                }
            ),
            Ok(None)
        );
        assert_eq!(apply(json!({}), add("web", "  ")), Err(String::from("Type a command")));
    }

    #[test]
    fn initial_column_and_layer_actions() {
        let info = settings_info(Some(REPO), Some(global()), false, None);
        assert_eq!(initial_column(&info.targets), Repository);
        assert_eq!(column_problem(&info.targets, Global), None);
        // Outside a repository (or in a bare one) only global defaults exist.
        let bare = SettingsInfo {
            targets: ConfigTargets {
                global: info.targets.global.clone(),
                repository_error: Some(String::from("Bare repositories have no main checkout")),
                ..ConfigTargets::default()
            },
            ..info.clone()
        };
        assert_eq!(initial_column(&bare.targets), Global);
        assert!(
            column_problem(&bare.targets, Repository)
                .unwrap_or_default()
                .contains("Bare repositories")
        );
        assert!(
            cell_detail(&bare, &settings_grid(&bare)[2], Repository)
                .relation
                .contains("No repository layer here")
        );
        // A repository file that does not exist yet is created with just the edited key.
        let absent = settings_info(None, None, false, None);
        assert_eq!(initial_column(&absent.targets), Repository);
        assert_eq!(
            apply_change(
                absent.targets.repository.as_ref().unwrap(),
                &SettingChange {
                    path: vec![String::from("defaultAgent")],
                    value: Some(json!("codex"))
                }
            )
            .unwrap(),
            "{\n  \"defaultAgent\": \"codex\"\n}\n"
        );
        let actions = settings_info(
            Some(r#"{"actions":{"test":"npm test","lint":"npm run lint"}}"#),
            Some(json!({"actions": {"test": "npm t", "fmt": "npm run fmt"}})),
            false,
            None,
        );
        assert_eq!(
            serde_json::to_value(layer_actions(&actions, Repository)).unwrap(),
            json!({
                "own": [{"name": "test", "command": "npm test", "status": "⚠ needs trust", "needsTrust": true}, {"name": "lint", "command": "npm run lint", "status": "⚠ needs trust", "needsTrust": true}],
                "context": [{"name": "fmt", "command": "npm run fmt", "status": "global"}],
            })
        );
        assert_eq!(
            serde_json::to_value(layer_actions(&actions, Global)).unwrap(),
            json!({
                "own": [{"name": "test", "command": "npm t", "status": "this repo overrides it"}, {"name": "fmt", "command": "npm run fmt"}],
                "context": [{"name": "lint", "command": "npm run lint", "status": "this repo · ⚠ needs trust"}],
            })
        );
    }

    #[test]
    fn edits_preserve_other_keys() {
        use SettingId::*;
        let info = settings_info(Some(REPO), Some(global()), false, None);
        let repository = info.targets.repository.clone().unwrap();
        let global_doc = info.targets.global.clone().unwrap();
        let keys = |raw: &str| -> Vec<String> { parse(raw).as_object().unwrap().keys().cloned().collect() };
        // Choice.
        let agent = choice_options(&info, DefaultAgent, Repository);
        assert_eq!(
            agent.iter().map(|option| option.label.as_str()).collect::<Vec<_>>(),
            ["claude", "pi", "codex", "Antigravity"]
        );
        // In effect: global pi; the repo stores none.
        assert_eq!(
            current_choice(&info, DefaultAgent, Repository, &agent),
            CurrentChoice {
                index: Some(1),
                current: None
            }
        );
        assert_eq!(
            current_choice(&info, DefaultAgent, Global, &agent),
            CurrentChoice {
                index: Some(1),
                current: Some(1)
            }
        );
        let codex = choice_change(&info, DefaultAgent, Repository, &agent[2]).unwrap();
        assert_eq!(
            parse(&apply_change(&repository, &codex).unwrap()),
            with(parse(REPO), "defaultAgent", json!("codex"))
        );
        assert_eq!(
            keys(&apply_change(&repository, &codex).unwrap()),
            ["devCommand", "actions", "worktree", "defaultAgent"]
        );
        // Global already has pi.
        assert_eq!(choice_change(&info, DefaultAgent, Global, &agent[1]), None);
        assert_eq!(
            choice_options(&info, WorktreeBranchFrom, Global)
                .into_iter()
                .map(|option| option.value)
                .collect::<Vec<_>>(),
            [text_value("current"), text_value("default"), text_value("origin")]
        );
        // Location presets: the repository's own template is preselected; the first option removes it, custom… types one.
        let location = choice_options(&info, WorktreeLocation, Repository);
        assert_eq!(
            location
                .iter()
                .map(|option| (option.label.as_str(), option.value.clone()))
                .collect::<Vec<_>>(),
            [
                ("Deckhand default", None),
                ("next to repo", text_value("{repoParent}/worktrees/{name}")),
                ("inside repo", text_value("{repoRoot}/.worktrees/{name}")),
                ("custom…", None),
            ]
        );
        assert_eq!(
            [
                location[0].detail.as_deref(),
                location[2].detail.as_deref(),
                location[2].warning.as_deref()
            ],
            [
                Some("/state/worktrees/<name>"),
                Some("/dev/mono/.worktrees/<name>"),
                Some("⚠ .worktrees/ is not gitignored — worktrees would show up as untracked files"),
            ]
        );
        assert_eq!(
            current_choice(&info, WorktreeLocation, Repository, &location),
            CurrentChoice {
                index: Some(1),
                current: Some(1)
            }
        );
        let global_location = choice_options(&info, WorktreeLocation, Global);
        assert_eq!(
            current_choice(&info, WorktreeLocation, Global, &global_location),
            CurrentChoice {
                index: Some(0),
                current: Some(0)
            }
        );
        let change = choice_change(&info, WorktreeLocation, Repository, &location[0]).unwrap();
        assert_eq!(
            parse(&apply_change(&repository, &change).unwrap())["worktree"],
            json!({"files": {"backend/.env": "{repoParent}/b.env"}})
        );
        assert_eq!(
            initial_text(&info.targets, WorktreeLocation, Repository, None),
            "{repoParent}/worktrees/{name}"
        );
        assert!(
            text_change(WorktreeLocation, "~/wt/{repo}", None)
                .unwrap_err()
                .contains("must contain {name}")
        );
        assert_eq!(
            text_change(WorktreeLocation, "~/wt/{repo}/{name}", None),
            Ok(SettingChange {
                path: vec![String::from("worktree"), String::from("location")],
                value: Some(json!("~/wt/{repo}/{name}")),
            })
        );
        // Text with validation errors kept for the open input.
        // A text input starts from the layer's own value, empty when it stores none (the inherited value is a hint).
        assert_eq!(initial_text(&info.targets, WorktreeBranchName, Global, None), "");
        assert_eq!(
            inherited_hint(&info, WorktreeBranchName, Global, None).as_deref(),
            Some("built-in: {name}")
        );
        assert_eq!(initial_text(&info.targets, DevCommand, Repository, None), "npm run dev");
        assert_eq!(initial_text(&info.targets, DevCommand, Global, None), "");
        assert_eq!(
            inherited_hint(&info, DevCommand, Global, None).as_deref(),
            Some("built-in: dev")
        );
        let make_dev = settings_info(Some(REPO), Some(json!({"devCommand": "make dev"})), false, None);
        assert_eq!(
            inherited_hint(&make_dev, DevCommand, Repository, None).as_deref(),
            Some("global: make dev")
        );
        for bad in ["feat/x", "bad name/{name}", "{name}..x"] {
            assert!(text_change(WorktreeBranchName, bad, None).is_err(), "{bad}");
        }
        assert!(text_change(DevCommand, "  ", None).unwrap_err().contains("x clears"));
        assert_eq!(
            text_change(Actions, "", Some("lint")),
            Err(String::from("Type a command for the action"))
        );
        let dev = text_change(DevCommand, "printf global", None).unwrap();
        assert_eq!(
            parse(&apply_change(&global_doc, &dev).unwrap()),
            with(global(), "devCommand", json!("printf global"))
        );
        // Actions: add (name, then command), edit, remove; an emptied actions object is dropped.
        let long = "a".repeat(49);
        for (name, problem) in [
            ("", "type a name first"),
            (" lint", "can't start with a space"),
            ("-lint", "must start with a letter or number"),
            ("bad/name", "can't contain \"/\""),
            ("lint ", "can't end with a space"),
            (long.as_str(), "too long: 49 characters (up to 48)"),
            ("constructor", "constructor is a reserved name"),
        ] {
            assert_eq!(action_name_problem(name).as_deref(), Some(problem), "{name}");
        }
        let max = "a".repeat(48);
        for name in ["test", "lint frontend", "db.migrate", max.as_str()] {
            assert_eq!(action_name_problem(name), None, "{name}");
        }
        let added = apply_change(
            &repository,
            &text_change(Actions, "npm run lint", Some("lint")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            parse(&added)["actions"],
            json!({"test": "npm test", "lint": "npm run lint"})
        );
        let edit = SettingChange {
            path: vec![String::from("actions"), String::from("test")],
            value: Some(json!("pytest")),
        };
        assert_eq!(
            parse(&apply_change(&repository, &edit).unwrap())["actions"],
            json!({"test": "pytest"})
        );
        let remove = SettingChange {
            path: vec![String::from("actions"), String::from("test")],
            value: None,
        };
        assert_eq!(
            keys(&apply_change(&repository, &remove).unwrap()),
            ["devCommand", "worktree"]
        );
        // Saving re-validates the whole layer and refuses to edit through malformed JSON.
        let broken = ProjectConfigDocument {
            raw: String::from("{"),
            ..repository.clone()
        };
        assert!(
            apply_change(&broken, &codex)
                .unwrap_err()
                .to_string()
                .contains("press E to repair")
        );
        let array = ProjectConfigDocument {
            raw: String::from(r#"{"worktree":[]}"#),
            ..repository.clone()
        };
        let hook_off = SettingChange {
            path: vec![String::from("worktree"), String::from("hook")],
            value: Some(json!(false)),
        };
        assert!(
            apply_change(&array, &hook_off)
                .unwrap_err()
                .to_string()
                .contains("not an object")
        );
    }

    // Review R #1: JSON.parse keeps lone surrogates and JSON.stringify writes them back as `\udxxx`, so saving one
    // setting leaves every other key's lone-surrogate escapes (in values and keys) byte-for-byte as they were.
    #[test]
    fn apply_change_keeps_lone_surrogate_escapes() {
        let document = |raw: &str| ProjectConfigDocument {
            kind: ConfigTargetKind::Repository,
            root: String::from("/repo"),
            path: String::from("/repo/deckhand.json"),
            raw: raw.to_owned(),
            revision: None,
            exists: true,
        };
        let agent = SettingChange {
            path: vec![String::from("defaultAgent")],
            value: Some(json!("pi")),
        };
        assert_eq!(
            apply_change(&document(r#"{"devCommand":"a\ud800b"}"#), &agent).unwrap(),
            "{\n  \"devCommand\": \"a\\ud800b\",\n  \"defaultAgent\": \"pi\"\n}\n"
        );
        // Replayed from TS: an escaped backslash, a lone low surrogate, U+FDD0 kept raw (in the document and the new
        // value), and a lone surrogate in a key.
        let raw =
            "{\"devCommand\":\"a\\ud800b\\\\ud800\\udfff\u{FDD0}x\",\"worktree\":{\"files\":{\"x\\udc00\":\"y\"}}}";
        let action = SettingChange {
            path: vec![String::from("actions"), String::from("n")],
            value: Some(json!("go\u{FDD0}")),
        };
        assert_eq!(
            apply_change(&document(raw), &action).unwrap(),
            "{\n  \"devCommand\": \"a\\ud800b\\\\ud800\\udfff\u{FDD0}x\",\n  \"worktree\": {\n    \"files\": {\n      \"x\\udc00\": \"y\"\n    }\n  },\n  \"actions\": {\n    \"n\": \"go\u{FDD0}\"\n  }\n}\n"
        );
        // Two keys that differ only in their lone surrogate stay two keys.
        let raw = r#"{"worktree":{"files":{"a\ud800":"x","a\ud801":"y"}}}"#;
        assert_eq!(
            apply_change(&document(raw), &agent).unwrap(),
            "{\n  \"worktree\": {\n    \"files\": {\n      \"a\\ud800\": \"x\",\n      \"a\\ud801\": \"y\"\n    }\n  },\n  \"defaultAgent\": \"pi\"\n}\n"
        );
    }

    #[test]
    fn action_name_checks() {
        let info = settings_info(
            Some(r#"{"actions":{"test":"npm test"}}"#),
            Some(json!({"actions": {"lint": "npm run lint"}})),
            false,
            None,
        );
        let check = |info: &SettingsInfo, target, name| action_name_check(&info.targets, target, name);
        let note = |text: &str| NameCheck {
            error: None,
            note: Some(text.to_owned()),
        };
        assert_eq!(check(&info, Repository, ""), NameCheck::default());
        assert_eq!(
            check(&info, Repository, " x"),
            NameCheck {
                error: Some(String::from("can't start with a space")),
                note: None
            }
        );
        assert_eq!(
            check(&info, Repository, "test"),
            note("replaces the existing test action (this repo)")
        );
        assert_eq!(
            check(&info, Repository, "lint"),
            note("overrides the global lint action in this repo")
        );
        assert_eq!(
            check(&info, Global, "test"),
            note("adds a global test action; this repo's test action still wins here")
        );
        assert_eq!(
            check(&info, Global, "fmt"),
            note("adds a new action to global defaults")
        );
        let many: Map<String, Value> = (0..MAX_ACTIONS)
            .map(|index| (format!("a{index}"), json!("true")))
            .collect();
        let full = settings_info(Some(&json!({"actions": many}).to_string()), None, false, None);
        assert_eq!(
            check(&full, Repository, "").error.as_deref(),
            Some("this repo already has 30 actions, the most allowed: remove one (x) first")
        );
        assert!(
            check(&full, Repository, "new")
                .error
                .unwrap_or_default()
                .contains("30 actions")
        );
        assert_eq!(
            check(&full, Repository, "a1"),
            note("replaces the existing a1 action (this repo)")
        );
        assert_eq!(
            check(&full, Global, "new"),
            note("adds a new action to global defaults")
        );
        assert_eq!(command_problem("  ").as_deref(), Some("type a command"));
        assert_eq!(
            command_problem(&"x".repeat(8193)).as_deref(),
            Some("too long: 8193 characters (up to 8192)")
        );
        assert_eq!(command_problem("cd backend && .venv/bin/pytest -x"), None);
        assert_eq!(
            action_saved_message("lint frontend", Repository, Some(SaveTrust::Kept)),
            "Saved action lint frontend to this repo · still trusted · run it with e on a session"
        );
        assert_eq!(
            action_saved_message("lint", Global, None),
            "Saved action lint to global defaults · run it with e on a session"
        );
    }

    #[test]
    fn saved_messages() {
        let trust = |trust| SavedMessageOptions {
            cleared: false,
            trust: Some(trust),
        };
        assert_eq!(
            saved_message("Location", Repository, trust(SaveTrust::Kept)),
            "Saved Location to this repo · still trusted"
        );
        assert_eq!(
            saved_message("Dev command", Repository, trust(SaveTrust::Created)),
            "Saved Dev command to this repo · created and trusted"
        );
        assert_eq!(
            saved_message("Dev command", Repository, trust(SaveTrust::Unreviewed)),
            "Saved Dev command to this repo · review required (the file had changes you haven't reviewed)"
        );
        assert_eq!(
            saved_message(
                "Default agent",
                Repository,
                SavedMessageOptions {
                    cleared: true,
                    trust: Some(SaveTrust::Kept)
                }
            ),
            "Cleared Default agent in this repo · still trusted"
        );
        assert_eq!(
            saved_message("Dev command", Global, SavedMessageOptions::default()),
            "Saved Dev command to global defaults"
        );
    }

    #[test]
    fn link_picker_selection() {
        // classifyCandidate (settingsInfo.ts) is ported and tested with I7; its results for these entries are spelled out.
        let candidate = |path: &str, kind: &str, suggestion: &str, extra: Value| -> WorktreeCandidate {
            let mut value =
                json!({"path": path, "kind": kind, "ignored": true, "suggestion": suggestion, "reason": ""});
            if let (Value::Object(map), Value::Object(extra)) = (&mut value, extra) {
                map.extend(extra);
            }
            serde_json::from_value(value).expect("candidate")
        };
        let candidates = vec![
            candidate(
                "shared",
                "dir",
                "skip",
                json!({"configured": "symlink", "layers": ["global"]}),
            ),
            candidate(
                "keep",
                "dir",
                "skip",
                json!({"configured": "symlink", "layers": ["repository"]}),
            ),
            candidate(
                "backend/.env",
                "file",
                "link",
                json!({"configured": "files", "source": "{repoParent}/b.env", "layers": ["repository"]}),
            ),
            candidate("node_modules", "dir", "link", json!({})),
            candidate("dist", "dir", "skip", json!({})),
        ];
        let links = initial_links(&candidates, true);
        assert_eq!(
            serde_json::to_value(&links).unwrap(),
            json!({"shared": true, "keep": true, "backend/.env": true, "node_modules": true, "dist": false})
        );
        let info = settings_info(
            Some(
                r#"{"devCommand":"npm run dev","worktree":{"symlink":["unknown","keep"],"files":{"backend/.env":"{repoParent}/b.env"}}}"#,
            ),
            Some(global()),
            false,
            None,
        );
        let repository = info_layer(&info.targets, Repository);
        let global_layer = info_layer(&info.targets, Global);
        // Repository target: its entries stay in order (unknown ones too), new links are appended unless global already links them.
        let mut picked = links.clone();
        picked.insert(String::from("shared"), false);
        picked.insert(String::from("dist"), true);
        let selection = link_selection(repository.as_ref(), global_layer.as_ref(), &candidates, &picked);
        assert_eq!(
            serde_json::to_value(&selection).unwrap(),
            json!({"symlink": ["unknown", "keep", "node_modules", "dist"], "added": ["node_modules", "dist"], "removed": [], "stillLinked": ["shared"]})
        );
        let change = SettingChange {
            path: vec![String::from("worktree"), String::from("symlink")],
            value: Some(json!(selection.symlink)),
        };
        let raw = apply_change(info.targets.repository.as_ref().unwrap(), &change).unwrap();
        assert_eq!(
            parse(&raw),
            json!({"devCommand": "npm run dev", "worktree": {"symlink": ["unknown", "keep", "node_modules", "dist"], "files": {"backend/.env": "{repoParent}/b.env"}}})
        );
        // Global target: unlinking its entry removes it; files entries are never written to symlink.
        let mut picked = links;
        picked.insert(String::from("shared"), false);
        picked.insert(String::from("keep"), false);
        assert_eq!(
            serde_json::to_value(link_selection(
                global_layer.as_ref(),
                repository.as_ref(),
                &candidates,
                &picked
            ))
            .unwrap(),
            json!({"symlink": ["node_modules"], "added": ["node_modules"], "removed": ["shared"], "stillLinked": ["keep"]})
        );
    }
}
