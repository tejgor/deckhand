//! The daemon's handling of hook events from `deckhand hook`.
//!
//! Agents report their lifecycle through hooks (`deckhand hook`, relayed as `agent-hook` requests authenticated by
//! the launch's token): the session's attention state (working, needs input, ended, ...), its conversation ID, and
//! desktop notifications. The worker's activity heuristic (`agent-status`) settles stale states. A session started
//! from a task gets the task typed (never sent) into its agent once the screen settles at its input (the draft).

use std::rc::Rc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use deckhand_core::agent_signals::{attention_message, carried, hooks_enabled, needs_attention, normalize_hook};
use deckhand_core::agents::{agent_spec, same_agent_session_ref};
use deckhand_core::error::{DhError, Result};
use deckhand_core::jsstr::{date, js_trim};
use deckhand_protocol::Ordered;
use deckhand_protocol::data::{
    AgentActivityStatus, AgentSessionRef, AttentionReasonKind, AttentionState, Carried, ProgramKey, SessionAttention,
    SessionRecord, SessionStatus, SubSessionKind,
};
use deckhand_protocol::wire::{AgentCaller, AgentHook};
use deckhand_sys::async_util::{Timer, spawn};
use deckhand_sys::notify::{self, Delivery};
use deckhand_sys::storage::load_app_config;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value};

use crate::daemon::Daemon;
use crate::launch::WorkerRuntime;

/// TS: daemon.ts DRAFT_WAIT_MS: how long a task's draft waits for the agent to settle at its input.
pub const DRAFT_WAIT: Duration = Duration::from_millis(120_000);

/// TS: daemon.ts DRAFT_SETTLE_MS: the screen has settled once unchanged this long.
pub const DRAFT_SETTLE: Duration = Duration::from_millis(700);

/// Not in the TS: a **working** signal is stale once the screen has not changed for this long after it (Claude sends
/// no hook when Esc interrupts it). Each screen update and each signal restarts the wait.
pub const STALE_WORKING_AFTER: Duration = Duration::from_secs(5);

/// TS: daemon.ts AGENT_PROMPT_PATTERN (`/do you trust|trust (?:the files|the contents|this folder|this
/// directory)|press enter to continue|^\s*[❯›>]\s*1\.\s/im`): a menu or question on the agent's screen, where a draft
/// is never typed (folder-trust prompts, update offers).
///
/// Written for the regex crate with the JS semantics kept: `i` without `u` folds ASCII letters only (so `ſ` is no
/// `s`), `\s` is the JS whitespace set (with U+FEFF, without U+0085), and a multiline `^` also follows `\r`, U+2028
/// and U+2029 (taking that terminator into the match changes nothing for a test, as `\s*` would take it anyway).
pub const AGENT_PROMPT_PATTERN: &str = concat!(
    r"(?i-u:do you trust|trust (?:the files|the contents|this folder|this directory)|press enter to continue)",
    r"|(?:^|[\n\r\u{2028}\u{2029}])",
    r"[\t\n\x0B\x0C\r \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}]*",
    r"[❯›>]",
    r"[\t\n\x0B\x0C\r \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}]*",
    r"1\.",
    r"[\t\n\x0B\x0C\r \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}]",
);

/// A blocked or unanswered permission is logged once per daemon, not on every notification.
static BLOCKED_LOGGED: AtomicBool = AtomicBool::new(false);
static NOT_ASKED_LOGGED: AtomicBool = AtomicBool::new(false);

static AGENT_PROMPT: LazyLock<Regex> = LazyLock::new(|| Regex::new(AGENT_PROMPT_PATTERN).expect("valid regex"));

/// `/\x1b\[[0-?]*[ -/]*[@-~]/g`: CSI sequences.
static CSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").expect("valid regex"));

/// `/\x1b./g`: any other escape (JS `.` stops at line terminators).
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b[^\n\r\u{2028}\u{2029}]").expect("valid regex"));

/// `/\p{L}/u`.
static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}").expect("valid regex"));

/// The hooks' part of the daemon state (the per-launch hook state lives on the session's worker).
#[derive(Debug, Default)]
pub struct HooksState {}

/// `text` as one bracketed paste, so no character of it acts as a key.
pub fn paste(text: &str) -> String {
    format!("\x1b[200~{text}\x1b[201~")
}

/// The worker event typing `data` into the agent.
pub(crate) fn agent_input(data: &str) -> Map<String, Value> {
    let mut payload = Map::new();
    payload.insert("type".to_owned(), Value::String("input".to_owned()));
    payload.insert("target".to_owned(), Value::String("agent".to_owned()));
    payload.insert("data".to_owned(), Value::String(data.to_owned()));
    payload
}

/// TS: `AGENT_PROMPT_PATTERN.test(screen)`, on what the screen shows below its last input line only (not in the TS).
///
/// An agent echoes your earlier prompts in its transcript (`❯ 1. b` for a reply that started `1. b`), above the input
/// it is idle at; a real menu or question replaces the input. So the pattern counts only below the last line where the
/// agent takes typing ([`is_input_line`]).
pub fn shows_agent_prompt(screen: &str) -> bool {
    let mut below = screen;
    let mut rest = screen;
    while !rest.is_empty() {
        let (line, next) = rest.split_once('\n').unwrap_or((rest, ""));
        if is_input_line(line) {
            below = next;
        }
        rest = next;
    }
    AGENT_PROMPT.is_match(below)
}

/// Not in the TS: the agent shows its input (a line where it takes typing), and no menu or question below it.
pub fn shows_agent_input(screen: &str) -> bool {
    screen.lines().any(is_input_line) && !shows_agent_prompt(screen)
}

/// Not in the TS: a line where the agent takes typing: a prompt glyph (`❯`, `›`, `>`), after a box border (`│`) if any,
/// not followed by a numbered option (`❯ 1. Yes` is a menu's choice, or a prompt you sent, echoed).
fn is_input_line(line: &str) -> bool {
    let line = line.trim_start_matches(|c: char| c.is_whitespace() || c == '│');
    let Some(after) = line.strip_prefix(['❯', '›', '>']) else {
        return false;
    };
    let after = after.trim_start();
    let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    !(digits > 0 && after[digits..].starts_with('.'))
}

/// TS: handleRequest `input`'s draft check: the data, without escape sequences, contains a letter (`/\p{L}/u`).
pub fn types_letters(data: &str) -> bool {
    let without_csi = CSI.replace_all(data, "");
    let plain = ESCAPE.replace_all(&without_csi, "");
    LETTER.is_match(&plain)
}

/// `new Date().toISOString()`.
fn now_iso() -> String {
    date::to_iso_string(date::now_ms()).unwrap_or_default()
}

/// A JS-truthy optional string (set and not empty).
fn truthy(value: Option<&str>) -> bool {
    value.is_some_and(|text| !text.is_empty())
}

/// Not in the TS: the refusal of a `deckhand` command whose caller is not a running session's current launch.
pub const STALE_CALLER: &str = "Stale or unauthorized deckhand caller";

/// Whether `launch_id` and `token` are the current launch's of a session that has not exited: its worker's hook token
/// and launch ID, and the session's launch ID. Authenticates hook callbacks and `deckhand` commands.
fn is_current_launch(worker: &WorkerRuntime, session: &SessionRecord, launch_id: &str, token: &str) -> bool {
    worker.hook_token == token
        && worker.launch_id == launch_id
        && session.launch_id.as_deref() == Some(launch_id)
        && session.status != SessionStatus::Exited
}

/// `{state, event, at}`: an attention record without a reason.
/// A running session whose last signal says it works.
fn is_working(session: &SessionRecord) -> bool {
    session.status == SessionStatus::Running
        && session.attention.as_ref().map(|attention| attention.state) == Some(AttentionState::Working)
}

fn plain_attention(state: AttentionState, event: &str, at: String) -> SessionAttention {
    SessionAttention {
        state,
        event: event.to_owned(),
        at,
        reason: None,
        carried: None,
        extra: IndexMap::new(),
    }
}

impl Daemon {
    /// TS: `this.workers.get(id)`.
    fn session_worker(&self, session_id: &str) -> Option<Rc<WorkerRuntime>> {
        self.launch.borrow().workers.get(session_id).cloned()
    }

    /// The session `caller` names, when its launch ID and token are those of its current launch and it has not
    /// exited (as a hook callback is checked): a `deckhand` command run inside a session acts for that session. Not in
    /// the TS. Otherwise [`STALE_CALLER`], also for a session that does not exist.
    pub fn authenticate_caller(&self, caller: &AgentCaller) -> Result<Ordered<SessionRecord>> {
        let worker = self.session_worker(&caller.session_id);
        match (worker, self.get_session(&caller.session_id)) {
            (Some(worker), Some(session)) if is_current_launch(&worker, &session, &caller.launch_id, &caller.token) => {
                Ok(session)
            }
            _ => Err(DhError::msg(STALE_CALLER)),
        }
    }

    /// TS: InkDaemon.handleAgentHook (`Stale or unauthorized lifecycle callback`): applies the hook's signal to the
    /// session's attention (stale and repeated signals are dropped), adopts a new conversation ID, and notifies when
    /// the session newly needs attention.
    pub async fn handle_agent_hook(&self, message: &AgentHook) -> Result<()> {
        let worker = self.session_worker(&message.session_id);
        let session = self.require_session(&message.session_id)?;
        let Some(worker) =
            worker.filter(|worker| is_current_launch(worker, &session, &message.launch_id, &message.token))
        else {
            return Err(DhError::msg("Stale or unauthorized lifecycle callback"));
        };
        // Not in the TS: Antigravity's hooks come from a global plugin, so they arrive whatever the setting; with
        // Agent signals off they are dropped (Claude's and Codex's are never passed then).
        if session.program == ProgramKey::Agy
            && !hooks_enabled(
                load_app_config().await.ok().and_then(|config| config.agent_hooks),
                ProgramKey::Agy,
            )
        {
            return Ok(());
        }
        let Some(signal) = normalize_hook(session.program, &message.payload)? else {
            return Ok(());
        };
        // Async hooks race each other: one that started before the last applied signal is stale.
        if let Some(sent_at) = message.sent_at {
            if worker.last_hook_at.get().is_some_and(|last| sent_at < last) {
                return Ok(());
            }
            worker.last_hook_at.set(Some(sent_at));
        }
        let previous = session.attention.clone();
        let previous_state = previous.as_ref().map(|previous| previous.state);
        // Not in the TS: a relaunched session shows what it showed before (an unread reply, when it went idle) until
        // real activity. Starting up (`SessionStart`, as a resumed agent sends it), an interrupt or the idle prompt is
        // not: only the conversation ID such a signal reports is taken.
        if previous.as_ref().is_some_and(|previous| previous.carried.is_some())
            && (signal.state == AttentionState::Unknown || signal.idle == Some(true))
        {
            if let Some(native_ref) = self.accepted_native_ref(&session, signal.native_ref.as_ref(), &signal.event) {
                let mut updated = session;
                updated.touch("agentSessionRef");
                updated.agent_session_ref = Some(native_ref);
                self.save_session(updated).await?;
            }
            self.messages_on_signal(&message.session_id);
            return Ok(());
        }
        // What a carried attention said was the previous launch's: a notification's text does not fall back to it.
        let previous_reason = previous
            .as_ref()
            .filter(|previous| previous.carried.is_none())
            .and_then(|previous| previous.reason.clone());
        if signal.idle == Some(true)
            && previous_state.is_some_and(|state| state != AttentionState::Working && state != AttentionState::Unknown)
        {
            return Ok(());
        }
        // A native subagent's tool use only shows that the prompt it raised was answered; otherwise the root's state stands.
        if signal.from_subagent == Some(true)
            && signal.state == AttentionState::Working
            && previous_state != Some(AttentionState::NeedsInput)
        {
            return Ok(());
        }
        let native_ref = self.accepted_native_ref(&session, signal.native_ref.as_ref(), &signal.event);
        if let (Some(native_ref), Some(current)) = (&native_ref, &session.agent_session_ref) {
            self.log_soon(format!(
                "{} moved to conversation {} (was {}, {})",
                session.id, native_ref.value, current.value, signal.event
            ));
        }
        // A notification's generic text ("Claude is waiting for your input") never replaces the reason it follows.
        let reason = match (&signal.reason, previous_reason) {
            (Some(reason), Some(previous_reason)) if reason.kind == AttentionReasonKind::Notice => {
                Some(previous_reason)
            }
            _ => signal.reason.clone(),
        };
        let mut attention = plain_attention(signal.state, &signal.event, now_iso());
        attention.reason.clone_from(&reason);
        let previous_text = previous
            .as_ref()
            .and_then(|previous| previous.reason.as_ref())
            .map(|reason| reason.text.as_str());
        let reason_changed = reason.as_ref().map(|reason| reason.text.as_str()) != previous_text;
        if native_ref.is_none() && previous_state == Some(signal.state) && !reason_changed {
            // Tool-use events repeat constantly without changing anything visible; keep them off disk and the wire.
            if let Some(previous) = &previous {
                attention.at.clone_from(&previous.at);
            }
            let mut held = session;
            held.touch("attention");
            held.attention = Some(attention);
            self.set_session(held);
            self.settle_working(&message.session_id);
            self.messages_on_signal(&message.session_id);
            return Ok(());
        }
        let mut updated = session;
        if let Some(native_ref) = native_ref {
            updated.touch("agentSessionRef");
            updated.agent_session_ref = Some(native_ref);
        }
        updated.touch("attention");
        updated.attention = Some(attention);
        let updated = self.save_session(updated).await?;
        self.settle_working(&message.session_id);
        self.messages_on_signal(&message.session_id);
        if needs_attention(Some(signal.state)) && (previous_state != Some(signal.state) || reason_changed) {
            let text = attention_message(signal.state, reason.as_ref());
            let daemon = self.clone();
            drop(spawn(async move { daemon.notify(&updated, &text).await }));
        }
        Ok(())
    }

    /// TS: InkDaemon.markAnswered: input answering a prompt makes a session that needs input work again.
    ///
    /// You answered what the agent asked (Enter, a digit or Esc typed into it while it needs input): it works again.
    /// Claude sends no hook until the tool you allowed ends, which can take minutes; hooks that started before the
    /// answer are stale. A settled screen makes it unknown, as for any working state.
    ///
    /// TS calls it without awaiting, so its part before the save's first await runs as the answer arrives: the
    /// answer's time and the working state are in place when this returns (before any hook queued behind the
    /// input), and the returned future only persists and broadcasts. Call it where the input is handled; spawn
    /// only the future.
    pub fn mark_answered(&self, session_id: &str) -> impl Future<Output = Result<()>> + 'static {
        let answered = self.answer(session_id);
        let daemon = self.clone();
        async move {
            let Some(session) = answered else {
                return Ok(());
            };
            // The rest of saveSession (sessions.rs `save_session`), whose synchronous part `answer` ran.
            daemon.persist().await?;
            daemon.broadcast_session_updated(&session);
            daemon.sync_change_watches();
            daemon.require_session(&session.id)?;
            Ok(())
        }
    }

    /// markAnswered up to saveSession's first await: the answered session, held as working.
    fn answer(&self, session_id: &str) -> Option<Ordered<SessionRecord>> {
        let (Some(mut session), Some(worker)) = (self.get_session(session_id), self.session_worker(session_id)) else {
            return None;
        };
        let needs_input =
            session.attention.as_ref().map(|attention| attention.state) == Some(AttentionState::NeedsInput);
        if session.status != SessionStatus::Running || !needs_input {
            return None;
        }
        worker
            .last_hook_at
            .set(Some(worker.last_hook_at.get().unwrap_or(0).max(date::now_ms())));
        session.touch("attention");
        session.attention = Some(plain_attention(AttentionState::Working, "Answered", now_iso()));
        self.set_session_in_workspace(session.clone());
        self.settle_working(session_id);
        Some(session)
    }

    /// TS: InkDaemon.acceptedNativeRef: the conversation ID a hook reports, when the session should adopt it.
    pub fn accepted_native_ref(
        &self,
        session: &SessionRecord,
        native_ref: Option<&AgentSessionRef>,
        event: &str,
    ) -> Option<AgentSessionRef> {
        let native_ref = native_ref?;
        if same_agent_session_ref(Some(native_ref), session.agent_session_ref.as_ref()) {
            return None;
        }
        // Claude moves to a new conversation ID without exiting (accepting a plan with "clear context", /clear,
        // /resume, /branch), and s must resume the one on screen. Plan acceptance has sent no SessionStart, so any
        // root event's ID counts; a native subagent's never reaches here. Others: identity is established at
        // SessionStart, and later events may only fill in a missing ref.
        if !agent_spec(session.program).id_at_launch && event != "SessionStart" && session.agent_session_ref.is_some() {
            return None;
        }
        if session.sub_session_kind == Some(SubSessionKind::Forked) {
            // A fork (e.g. a Codex child, which reports its own ID, or a legacy /branch child) never adopts its
            // parent's identity.
            let parent = session
                .forked_from_session_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .and_then(|id| self.get_session(id));
            let parent_value = parent
                .as_ref()
                .and_then(|parent| parent.agent_session_ref.as_ref())
                .map(|r| r.value.as_str());
            let forked_value = session.forked_from_agent_session_ref.as_ref().map(|r| r.value.as_str());
            if forked_value == Some(native_ref.value.as_str()) || parent_value == Some(native_ref.value.as_str()) {
                return None;
            }
        }
        Some(native_ref.clone())
    }

    /// TS: InkDaemon.notify: a desktop notification when enabled (osascript on macOS, notify-send elsewhere, 2 s
    /// timeout); failures are ignored. The port titles it `Deckhand: <repo> · <name>` where the TS had `Deckhand:
    /// <title>` (see [`Daemon::notification_title`]), posts from Deckhand.app on macOS so the notification shows
    /// Deckhand's icon (see `deckhand_sys::notify`), and logs, once per daemon, when macOS blocks it or still waits for
    /// an answer, which Settings and `deckhand doctor` then explain.
    pub async fn notify(&self, session: &SessionRecord, message: &str) {
        // Headless machines and denied notification permissions are normal.
        let enabled = load_app_config()
            .await
            .is_ok_and(|config| config.notifications == Some(true));
        if !enabled {
            return;
        }
        let title = self.notification_title(session);
        let note = match notify::send(&title, message).await {
            Delivery::Sent => None,
            Delivery::Blocked => (!BLOCKED_LOGGED.swap(true, Ordering::Relaxed))
                .then(|| "notifications are blocked for Deckhand in System Settings › Notifications".to_owned()),
            Delivery::NotAsked => (!NOT_ASKED_LOGGED.swap(true, Ordering::Relaxed))
                .then(|| "notifications wait for an answer to macOS's permission prompt".to_owned()),
            Delivery::Fallback(reason) => Some(reason),
        };
        if let Some(note) = note {
            self.log(&note).await;
        }
    }

    /// TS: InkDaemon.setWorkerAgentStatus: records the activity status (a working signal on an idle screen becomes
    /// unknown) and types a pending draft once idle.
    pub async fn set_worker_agent_status(&self, session_id: &str, agent_status: AgentActivityStatus) -> Result<()> {
        let Some(session) = self.get_session(session_id) else {
            return Ok(());
        };
        if session.status == SessionStatus::Exited || session.agent_status == Some(agent_status) {
            return Ok(());
        }
        // A stale working signal is ended by `settle_working`, not here: the screen can settle without ever having
        // counted as active (Esc within a second of a prompt), so no change of activity would come.
        // Not in the TS: a relaunched agent booting is not activity, but one that settled and is busy again is: an idle
        // session carried over a relaunch no longer keeps when it went idle before.
        let active_again = agent_status == AgentActivityStatus::Active
            && session.agent_status == Some(AgentActivityStatus::Idle)
            && carried(&session) == Some(Carried::Idle);
        let mut updated = session;
        if active_again {
            updated.touch("attention");
            updated.attention = None;
        }
        updated.touch("agentStatus");
        updated.agent_status = Some(agent_status);
        updated.touch("agentStatusUpdatedAt");
        updated.agent_status_updated_at = Some(now_iso());
        self.save_session(updated).await?;
        if agent_status == AgentActivityStatus::Idle {
            self.type_draft(session_id).await?;
        }
        self.messages_on_activity(session_id, agent_status);
        Ok(())
    }

    /// Not in the TS: (re)starts the wait after which a working signal is stale ([`STALE_WORKING_AFTER`]) while the
    /// session works, and drops it otherwise. Called on every screen update and every applied signal.
    ///
    /// Agents animate while they work, so a screen that stays still after a working signal means they stopped; the
    /// next hook says what's next.
    pub fn settle_working(&self, session_id: &str) {
        let Some(worker) = self.session_worker(session_id) else {
            return;
        };
        let working = self.get_session(session_id).is_some_and(|session| is_working(&session));
        let timer = working.then(|| {
            let daemon = self.downgrade();
            let id = session_id.to_owned();
            Timer::after(STALE_WORKING_AFTER, move || {
                let Some(daemon) = daemon.upgrade() else {
                    return;
                };
                drop(spawn(async move {
                    if let Err(error) = daemon.end_stale_working(&id).await {
                        daemon.log_soon(format!("ending a stale working signal failed: {error}"));
                    }
                }));
            })
        });
        // Replacing the timer clears the previous one.
        *worker.working_settle.borrow_mut() = timer;
    }

    /// Not in the TS: a working signal the screen has not followed for [`STALE_WORKING_AFTER`] becomes unknown
    /// (`ScreenIdle`), so the session shows idle.
    pub async fn end_stale_working(&self, session_id: &str) -> Result<()> {
        let Some(session) = self.get_session(session_id).filter(|session| is_working(session)) else {
            return Ok(());
        };
        let mut updated = session;
        updated.touch("attention");
        updated.attention = Some(plain_attention(AttentionState::Unknown, "ScreenIdle", now_iso()));
        self.save_session(updated).await?;
        self.messages_on_attention(session_id);
        Ok(())
    }

    /// TS: InkDaemon.typeDraft: types the pending draft as one bracketed paste once the screen shows no prompt.
    ///
    /// A session started from a task gets the task typed into its agent's input, not sent: once the agent's screen
    /// first settles (unchanged for DRAFT_SETTLE, or activity idle) with no menu or question on it, as one bracketed
    /// paste (so no character is taken as a shortcut and nothing submits). It waits through prompts (e.g. folder
    /// trust) for DRAFT_WAIT at most.
    pub async fn type_draft(&self, session_id: &str) -> Result<()> {
        let Some(worker) = self.session_worker(session_id) else {
            return Ok(());
        };
        let Some(text) = worker.draft.borrow().as_ref().map(|draft| draft.text.clone()) else {
            return Ok(());
        };
        if worker.channel.is_exited() {
            return Ok(());
        }
        let settled = worker
            .screen
            .borrow()
            .as_deref()
            .is_some_and(|screen| !js_trim(screen).is_empty() && !shows_agent_prompt(screen));
        if !settled {
            return Ok(());
        }
        self.drop_draft(session_id, None, true);
        self.send_worker_event(session_id, agent_input(&paste(&text)));
        self.messages_on_draft_typed(&worker, &text);
        self.log(&format!("typed the task draft into {session_id}")).await;
        Ok(())
    }

    /// TS: InkDaemon.dropDraft: forgets the draft (`save`: also clear the session's `startPrompt`); `reason` is logged
    /// when it was not typed.
    pub fn drop_draft(&self, session_id: &str, reason: Option<&str>, save: bool) {
        let Some(worker) = self.session_worker(session_id) else {
            return;
        };
        let draft = worker.draft.borrow_mut().take();
        let Some(draft) = draft else {
            return;
        };
        // Dropping the timers clears them.
        drop(draft);
        if save
            && let Some(mut session) = self.get_session(session_id)
            && truthy(session.start_prompt.as_deref())
        {
            session.start_prompt = None;
            self.save_session_soon(session);
        }
        if let Some(reason) = reason {
            self.log_soon(format!("task draft for {session_id} not typed: {reason}"));
        }
    }

    /// TS `void this.saveSession(session).catch(() => {})`: the session is held at once (as the TS sets it before its
    /// first await), then persisted and broadcast in the background; failures are ignored.
    fn save_session_soon(&self, session: Ordered<SessionRecord>) {
        self.set_session_in_workspace(session.clone());
        let persisted = self.persist();
        let daemon = self.clone();
        drop(spawn(async move {
            if persisted.await.is_ok() {
                daemon.broadcast_session_updated(&session);
                daemon.sync_change_watches();
            }
        }));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::launch::Draft;
    use crate::server::tests::{hello_line, local, session, test_client, test_daemon};
    use crate::server::{Client, ClientId, ClientSubscription};
    use crate::worker_channel::{ChannelEvents, ProcessExit, WorkerChannel, WorkerKind};
    use deckhand_sys::async_util::Timer;
    use serde_json::json;
    use std::cell::{Cell, RefCell};
    use std::path::Path;
    use std::sync::MutexGuard;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;
    use tokio::sync::mpsc;

    /// DECKHAND_HOME = `dir` while this lives.
    pub(crate) struct Home {
        _guard: MutexGuard<'static, ()>,
        previous: Option<std::ffi::OsString>,
    }

    impl Home {
        pub(crate) fn set(dir: &Path) -> Home {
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

    /// The other end of a fake session worker's channel.
    pub(crate) struct FakeWorker {
        theirs: BufReader<UnixStream>,
        _events: ChannelEvents,
    }

    impl FakeWorker {
        /// The next message the daemon sent.
        async fn next(&mut self) -> Value {
            let mut line = String::new();
            self.theirs.read_line(&mut line).await.unwrap();
            serde_json::from_str(&line).unwrap()
        }
    }

    /// A daemon in `dir` without a notes store, with session `s` (running, launch `launch-1`) and its fake worker
    /// (token `token`).
    pub(crate) async fn setup(dir: &Path) -> (Daemon, Rc<WorkerRuntime>, FakeWorker) {
        let daemon = test_daemon(dir);
        daemon.notes_tasks.borrow_mut().notes = None;
        let mut record = session("s", "/r", "/r");
        record.launch_id = Some("launch-1".into());
        daemon.set_session(record);
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (channel, events) =
            WorkerChannel::attach(WorkerKind::Session, None, ours, std::future::pending::<ProcessExit>());
        let mut theirs = BufReader::new(theirs);
        theirs
            .get_mut()
            .write_all(format!("{}\n", hello_line()).as_bytes())
            .await
            .unwrap();
        let worker = Rc::new(WorkerRuntime {
            channel,
            attached_agent: RefCell::new(None),
            delete_worktree_on_exit: Cell::new(false),
            delete_branch_on_exit: Cell::new(false),
            hook_token: "token".into(),
            launch_id: "launch-1".into(),
            allow_data_loss: Cell::new(false),
            screen: RefCell::new(None),
            draft: RefCell::new(None),
            last_hook_at: Cell::new(None),
            preview_styled: Cell::new(false),
            working_settle: RefCell::new(None),
            inbox: crate::messages::Inbox::default(),
        });
        daemon
            .launch
            .borrow_mut()
            .workers
            .insert("s".into(), Rc::clone(&worker));
        let fake = FakeWorker {
            theirs,
            _events: events,
        };
        (daemon, worker, fake)
    }

    /// A client subscribed to `/r`.
    pub(crate) fn subscribe(daemon: &Daemon, id: u64) -> mpsc::UnboundedReceiver<String> {
        let (handle, rx) = test_client(id);
        daemon.server.borrow_mut().clients.insert(
            ClientId(id),
            Client {
                handle,
                subscription: ClientSubscription {
                    repo_root: Some("/r".into()),
                    ..ClientSubscription::default()
                },
            },
        );
        rx
    }

    pub(crate) fn received(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(line) = rx.try_recv() {
            out.push(serde_json::from_str(&line).unwrap());
        }
        out
    }

    fn hook(payload: Value, sent_at: Option<i64>) -> AgentHook {
        AgentHook {
            request_id: "r".into(),
            session_id: "s".into(),
            launch_id: "launch-1".into(),
            token: "token".into(),
            payload,
            sent_at,
        }
    }

    fn attention(daemon: &Daemon) -> Option<SessionAttention> {
        daemon.get_session("s").unwrap().attention.clone()
    }

    fn state(daemon: &Daemon) -> Option<AttentionState> {
        attention(daemon).map(|attention| attention.state)
    }

    /// Lets spawned work (saves, logs) run.
    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    /// The daemon log in `dir` once it contains `needle` (tokio's file writes land in the background, so a line
    /// logged may reach the file a moment later), else as it is after 5 s.
    pub(crate) async fn log_containing(dir: &Path, needle: &str) -> String {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let log = std::fs::read_to_string(dir.join("daemon.log")).unwrap_or_default();
            if log.contains(needle) || std::time::Instant::now() > deadline {
                return log;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[test]
    fn the_prompt_pattern_matches_like_the_js_regex() {
        assert!(shows_agent_prompt("Do you trust the files in this folder?"));
        assert!(shows_agent_prompt("Claude Code may read files.\nTrust this folder"));
        assert!(shows_agent_prompt("Update available! PRESS ENTER TO CONTINUE"));
        assert!(shows_agent_prompt("Pick one:\n  ❯ 1. Yes\n    2. No"));
        assert!(shows_agent_prompt("› 1. Trust"));
        assert!(shows_agent_prompt("x\r> 1. a"));
        assert!(shows_agent_prompt("x\u{2028}❯ 1. a"));
        assert!(shows_agent_prompt("\u{FEFF}❯ 1.\u{3000}a"));
        assert!(!shows_agent_prompt(""));
        assert!(!shows_agent_prompt("> fix the login bug"));
        assert!(!shows_agent_prompt("text ❯ 1. not at a line start"));
        assert!(!shows_agent_prompt("❯ 1.x"));
        // JS `\s` has no U+0085; `i` without `u` folds ASCII only.
        assert!(!shows_agent_prompt("❯ 1.\u{85}"));
        assert!(!shows_agent_prompt("do you tru\u{17F}t"));
        assert!(!shows_agent_prompt("\u{85}❯ 1. a"));
    }

    /// A Claude screen at its input, below the reply to a prompt you started with `1.`, which it echoes as `❯ 1. b`.
    const ECHOED_ANSWER: &str = "❯ 1. b\n  2. not yet and backfill has not run.\n\n⏺ Got it: archive, option b.\n\n\
✻ Cogitated for 42s · done 2:59 PM\n\n──────────────── dh-class-field ─\n❯ \n────────────────\n  ? for shortcuts";

    #[test]
    fn a_numbered_prompt_you_sent_is_not_taken_for_a_menu() {
        assert!(!shows_agent_prompt(ECHOED_ANSWER));
        // With text in the input, or in the old boxed input, the same.
        assert!(!shows_agent_prompt(
            &ECHOED_ANSWER.replace("❯ \n", "❯ and the memory page\n")
        ));
        assert!(!shows_agent_prompt(
            "> 1. b\n  2. not yet\n\n⏺ Got it.\n╭───────╮\n│ >     │\n╰───────╯"
        ));
        // Words of a trust prompt in the transcript above the input don't count either.
        assert!(!shows_agent_prompt(
            "⏺ It asks: do you trust the files in this folder?\n❯ \n"
        ));
        // A real menu or question replaces the input: still one, its choice included.
        assert!(shows_agent_prompt(
            &format!(
                "{ECHOED_ANSWER}\n⏺ Bash(npm test)\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n Esc to cancel"
            )
            .replace("❯ \n", "")
        ));
        assert!(shows_agent_prompt(
            "Do you trust the files in this folder?\n\n❯ 1. Yes, proceed\n  2. No, exit\n\nEnter to confirm"
        ));
        assert!(shows_agent_prompt(
            "› 1. Yes, proceed\n  2. No\n\nPress enter to confirm"
        ));
    }

    #[test]
    fn typed_letters_ignore_escape_sequences() {
        assert!(types_letters("fix"));
        assert!(types_letters("é"));
        assert!(types_letters("日本"));
        assert!(types_letters("\x1b[200~text\x1b[201~"));
        assert!(!types_letters("\r"));
        assert!(!types_letters("12"));
        assert!(!types_letters("\x1b[A\x1b[1;5D"));
        assert!(!types_letters("\x1bO"));
        assert!(!types_letters("\x1bb"));
        // Only the character after a non-CSI escape goes (as in the TS, SS3's final `P` stays a letter).
        assert!(types_letters("\x1bOP"));
        assert!(!types_letters(" !?"));
        // `.` stops at a line terminator, so the letter after it stays.
        assert!(types_letters("\x1b\na"));
    }

    #[test]
    fn hooks_from_another_launch_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            let payload = json!({"hook_event_name": "UserPromptSubmit"});
            let mut wrong = hook(payload.clone(), None);
            wrong.token = "other".into();
            let error = daemon.handle_agent_hook(&wrong).await.unwrap_err();
            assert_eq!(error.to_string(), "Stale or unauthorized lifecycle callback");
            let mut wrong = hook(payload.clone(), None);
            wrong.launch_id = "launch-0".into();
            let error = daemon.handle_agent_hook(&wrong).await.unwrap_err();
            assert_eq!(error.to_string(), "Stale or unauthorized lifecycle callback");
            let mut missing = hook(payload.clone(), None);
            missing.session_id = "nope".into();
            let error = daemon.handle_agent_hook(&missing).await.unwrap_err();
            assert_eq!(error.to_string(), "Session does not exist");
            let error = daemon.handle_agent_hook(&hook(json!([]), None)).await.unwrap_err();
            assert_eq!(error.to_string(), "Hook input must be an object");
            // An event that says nothing about attention changes nothing.
            daemon
                .handle_agent_hook(&hook(json!({"hook_event_name": "SubagentStop"}), None))
                .await
                .unwrap();
            assert_eq!(state(&daemon), None);
            daemon.patch_session("s", |session| session.status = SessionStatus::Exited);
            let error = daemon.handle_agent_hook(&hook(payload, None)).await.unwrap_err();
            assert_eq!(error.to_string(), "Stale or unauthorized lifecycle callback");
        });
    }

    fn caller(token: &str) -> Value {
        json!({"sessionId": "s", "launchId": "launch-1", "token": token})
    }

    fn create(caller: Value) -> deckhand_protocol::wire::Create {
        serde_json::from_value(json!({"requestId": "r", "caller": caller})).unwrap()
    }

    fn kill(session_id: &str, caller: Value, flags: Value) -> deckhand_protocol::wire::Kill {
        let mut request = json!({"requestId": "r", "sessionId": session_id, "caller": caller});
        if let (Value::Object(map), Value::Object(flags)) = (&mut request, flags) {
            map.extend(flags);
        }
        serde_json::from_value(request).unwrap()
    }

    fn remove(session_id: &str, caller: Value) -> deckhand_protocol::wire::Remove {
        serde_json::from_value(json!({"requestId": "r", "sessionId": session_id, "caller": caller})).unwrap()
    }

    #[test]
    fn a_deckhand_caller_is_checked_as_hooks_are() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            let good: AgentCaller = serde_json::from_value(caller("token")).unwrap();
            assert_eq!(daemon.authenticate_caller(&good).unwrap().id, "s");
            let refused = |value: Value| {
                let caller: AgentCaller = serde_json::from_value(value).unwrap();
                daemon.authenticate_caller(&caller).unwrap_err().to_string()
            };
            assert_eq!(refused(caller("other")), STALE_CALLER);
            assert_eq!(
                refused(json!({"sessionId": "s", "launchId": "launch-0", "token": "token"})),
                STALE_CALLER
            );
            // An unknown session is refused alike (a caller learns nothing from it).
            assert_eq!(
                refused(json!({"sessionId": "nope", "launchId": "launch-1", "token": "token"})),
                STALE_CALLER
            );
            assert_eq!(refused(json!({})), STALE_CALLER);
            // `create` is refused before its input is read; an authenticated one goes on to it.
            let error = daemon.handle_create(&create(caller("other"))).await.unwrap_err();
            assert_eq!(error.to_string(), STALE_CALLER);
            let error = daemon.handle_create(&create(caller("token"))).await.unwrap_err();
            assert_eq!(
                error.to_string(),
                "Cannot read properties of undefined (reading 'program')"
            );
            // It forks and hands off only itself, and starts sessions only under itself or sessions under it.
            for (key, refusal) in [
                ("parentSessionId", crate::sessions::NOT_CALLERS_PARENT),
                ("forkFromSessionId", crate::sessions::NOT_CALLERS_CHILD),
                ("handoffFromSessionId", crate::sessions::NOT_CALLERS_CHILD),
            ] {
                let mut request = create(caller("token"));
                request.input = Some(json!({ key: "other" }));
                let error = daemon.handle_create(&request).await.unwrap_err();
                assert_eq!(error.to_string(), refusal, "{key}");
            }
            // Once the session exited, its launch's credentials no longer work.
            daemon.patch_session("s", |session| session.status = SessionStatus::Exited);
            assert_eq!(refused(caller("token")), STALE_CALLER);
        });
    }

    #[test]
    fn a_caller_stops_and_removes_only_its_own_sub_sessions() {
        use crate::sessions::{CALLER_CANNOT_DELETE, NOT_CALLERS_SUB_SESSION};
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            for (id, parent) in [("mine", Some("s")), ("theirs", Some("other")), ("top", None)] {
                let mut child = session(id, "/r", "/r");
                child.status = SessionStatus::Exited;
                child.parent_session_id = parent.map(str::to_owned);
                daemon.set_session(child);
            }
            let kill_error = |id: &str, caller: Value, flags: Value| {
                let request = kill(id, caller, flags);
                let daemon = daemon.clone();
                async move { daemon.handle_kill(&request).await.unwrap_err().to_string() }
            };
            let none = json!({});
            // Not its sub-session (another's, a top-level one, itself): refused before anything else.
            for id in ["theirs", "top", "s"] {
                assert_eq!(
                    kill_error(id, caller("token"), none.clone()).await,
                    NOT_CALLERS_SUB_SESSION
                );
                let error = daemon.handle_remove(&remove(id, caller("token"))).await.unwrap_err();
                assert_eq!(error.to_string(), NOT_CALLERS_SUB_SESSION);
            }
            assert_eq!(kill_error("mine", caller("other"), none.clone()).await, STALE_CALLER);
            // Its own: the request's own checks apply (this one has exited already).
            assert_eq!(
                kill_error("mine", caller("token"), none.clone()).await,
                "session is not running"
            );
            assert_eq!(
                kill_error("gone", caller("token"), none.clone()).await,
                "Session does not exist"
            );
            // Deleting stays with the user, even for its own sub-session.
            for flag in ["deleteWorktree", "deleteBranch", "force", "allowDataLoss"] {
                let flags = json!({ flag: true });
                assert_eq!(
                    kill_error("mine", caller("token"), flags).await,
                    CALLER_CANNOT_DELETE,
                    "{flag}"
                );
            }
            // Without a caller (the UI), the same flags reach the kill as before.
            let request = kill("mine", Value::Null, json!({"deleteWorktree": true}));
            let error = daemon.handle_kill(&request).await.unwrap_err();
            assert_eq!(error.to_string(), "session is not running");
            daemon.handle_remove(&remove("mine", caller("token"))).await.unwrap();
            assert!(daemon.get_session("mine").is_none());
            let error = daemon
                .handle_remove(&remove("gone", caller("token")))
                .await
                .unwrap_err();
            assert_eq!(error.to_string(), "session does not exist");
            daemon.handle_remove(&remove("theirs", Value::Null)).await.unwrap();
            assert!(daemon.get_session("theirs").is_none());
        });
    }

    /// Sessions around caller `s`: `sub` (its sub-session), `deep` (under `sub`), `spawned` (started by it but
    /// top-level, as `--top-level` makes one), `outside` (started by it under another's session, as a plan may),
    /// `theirs` (another's) and `top` (the user's).
    fn family(daemon: &Daemon) {
        for (id, parent, spawned_by) in [
            ("sub", Some("s"), Some("s")),
            ("deep", Some("sub"), None),
            ("spawned", None, Some("s")),
            ("outside", Some("top"), Some("s")),
            ("theirs", Some("other"), None),
            ("top", None, None),
        ] {
            let mut member = session(id, "/r", "/r");
            member.title = id.to_owned();
            member.status = SessionStatus::Exited;
            member.parent_session_id = parent.map(str::to_owned);
            member.spawned_by_session_id = spawned_by.map(str::to_owned);
            daemon.set_session(member);
        }
    }

    /// A `create` input for a clean session titled `title` under `parent`.
    fn child_input(title: &str, parent: Option<&str>) -> Value {
        json!({"title": title, "program": "claude", "cwd": "/r", "repoRoot": "/r", "cols": 80, "rows": 24,
            "worktreeMode": "none", "parentSessionId": parent, "subSessionKind": parent.map(|_| "clean")})
    }

    #[test]
    fn a_caller_starts_sessions_under_itself_and_its_descendants_and_is_recorded_as_their_starter() {
        use crate::sessions::{CALLER_CANNOT_ORCHESTRATE, NOT_CALLERS_PARENT};
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            // The agent is resolved after validation; a cached name keeps the test off PATH.
            daemon
                .launch
                .borrow_mut()
                .program_command_cache
                .insert(deckhand_protocol::data::ProgramKey::Claude, "claude".into());
            family(&daemon);
            // Its tree, by parent links: who started a session is a record only.
            assert_eq!(
                daemon.descendants_of("s"),
                ["sub", "deep"].map(str::to_owned).into_iter().collect()
            );
            let as_caller = |input: Value| {
                let mut request = create(caller("token"));
                request.input = Some(input);
                let daemon = daemon.clone();
                async move { daemon.handle_create(&request).await }
            };
            for (title, parent) in [
                ("under itself", Some("s")),
                ("under deep", Some("deep")),
                ("under sub", Some("sub")),
                ("top level", None),
            ] {
                let created = as_caller(child_input(title, parent)).await.unwrap();
                assert_eq!(created.parent_session_id.as_deref(), parent, "{title}");
                // Who started it is recorded from the authenticated caller.
                assert_eq!(created.spawned_by_session_id.as_deref(), Some("s"), "{title}");
            }
            for parent in ["spawned", "outside", "theirs", "top"] {
                let error = as_caller(child_input("refused", Some(parent))).await.unwrap_err();
                assert_eq!(error.to_string(), NOT_CALLERS_PARENT, "{parent}");
            }
            let mut orchestrator = child_input("Orchestrator", None);
            orchestrator["role"] = json!("orchestrator");
            let error = as_caller(orchestrator).await.unwrap_err();
            assert_eq!(error.to_string(), CALLER_CANNOT_ORCHESTRATE);
            // Run by hand (no caller): any parent of the repository, and nobody recorded as its starter, whatever the
            // input says.
            let mut input = child_input("by hand", Some("theirs"));
            input["spawnedBySessionId"] = json!("s");
            let request: deckhand_protocol::wire::Create =
                serde_json::from_value(json!({"requestId": "r", "input": input})).unwrap();
            let created = daemon.handle_create(&request).await.unwrap();
            assert_eq!(created.parent_session_id.as_deref(), Some("theirs"));
            assert_eq!(created.spawned_by_session_id, None);
        });
    }

    #[test]
    fn a_caller_stops_and_removes_only_the_sessions_under_it() {
        use crate::sessions::NOT_CALLERS_SUB_SESSION;
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            family(&daemon);
            for id in ["sub", "deep"] {
                // Allowed: the kill's own check answers (they have exited).
                let error = daemon
                    .handle_kill(&kill(id, caller("token"), json!({})))
                    .await
                    .unwrap_err();
                assert_eq!(error.to_string(), "session is not running", "{id}");
            }
            for id in ["spawned", "outside", "theirs", "top", "s"] {
                let error = daemon
                    .handle_kill(&kill(id, caller("token"), json!({})))
                    .await
                    .unwrap_err();
                assert_eq!(error.to_string(), NOT_CALLERS_SUB_SESSION, "{id}");
                let error = daemon.handle_remove(&remove(id, caller("token"))).await.unwrap_err();
                assert_eq!(error.to_string(), NOT_CALLERS_SUB_SESSION, "{id}");
            }
            daemon.handle_remove(&remove("deep", caller("token"))).await.unwrap();
            daemon.handle_remove(&remove("sub", caller("token"))).await.unwrap();
            assert!(daemon.get_session("deep").is_none() && daemon.get_session("sub").is_none());
        });
    }

    // Saving a session runs the workspace (D6) and Changes (D7) bookkeeping, which are not ported yet; these tests
    // take the paths that hold the session without saving it (the TS daemon suites cover the rest end to end).

    /// Sets session `s`'s attention (and agent ref) as if earlier hooks had.
    fn seed(daemon: &Daemon, state: AttentionState, reason: Option<&str>, agent_ref: Option<&str>) {
        daemon.patch_session("s", |session| {
            let mut attention = plain_attention(state, "Seed", "2026-01-01T00:00:00.000Z".into());
            attention.reason =
                reason.map(|text| serde_json::from_value(json!({"kind": "failure", "text": text})).unwrap());
            session.touch("attention");
            session.attention = Some(attention);
            session.agent_session_ref = agent_ref.map(|value| {
                serde_json::from_value(json!({"provider": "claude", "kind": "id", "value": value})).unwrap()
            });
        });
    }

    #[test]
    fn antigravity_hooks_name_the_conversation_and_follow_the_setting() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            daemon.patch_session("s", |session| {
                session.touch("program");
                session.program = ProgramKey::Agy;
            });
            // What `deckhand hook` forwards from agy's own payloads.
            let forwarded =
                |payload: Value| Value::Object(deckhand_core::agent_signals::hook_payload_fields(&payload).unwrap());
            let conversation = "45f00f5e-6857-4af9-b50b-9c55c33fadf3";
            daemon
                .handle_agent_hook(&hook(
                    forwarded(json!({"hookEventName": "SessionStart", "conversationId": conversation})),
                    None,
                ))
                .await
                .unwrap();
            let reference = daemon.get_session("s").unwrap().agent_session_ref.clone().unwrap();
            assert_eq!(
                (reference.provider, reference.value.as_str()),
                (ProgramKey::Agy, conversation)
            );
            daemon
                .handle_agent_hook(&hook(
                    forwarded(
                        json!({"hookEventName": "PreInvocation", "invocationNum": 0, "conversationId": conversation}),
                    ),
                    None,
                ))
                .await
                .unwrap();
            assert_eq!(state(&daemon), Some(AttentionState::Working));
            // Agent signals off: the plugin's hooks still run, and the daemon drops them.
            std::fs::write(deckhand_sys::paths::config_path(), r#"{"agent_hooks": false}"#).unwrap();
            daemon
                .handle_agent_hook(&hook(
                    forwarded(json!({"hookEventName": "Stop", "terminationReason": "NO_TOOL_CALL"})),
                    None,
                ))
                .await
                .unwrap();
            assert_eq!(state(&daemon), Some(AttentionState::Working));
        });
    }

    #[test]
    fn repeated_and_stale_hooks_stay_off_disk_and_the_wire() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, worker, _fake) = setup(dir.path()).await;
            let mut rx = subscribe(&daemon, 1);
            seed(&daemon, AttentionState::Working, None, Some("conv-1"));
            // The same state again: held with its time kept, never saved or broadcast.
            daemon
                .handle_agent_hook(&hook(
                    json!({"hook_event_name": "PostToolUse", "session_id": "conv-1"}),
                    Some(100),
                ))
                .await
                .unwrap();
            let repeated = attention(&daemon).unwrap();
            assert_eq!(repeated.state, AttentionState::Working);
            assert_eq!(repeated.event, "PostToolUse");
            assert_eq!(repeated.at, "2026-01-01T00:00:00.000Z");
            assert_eq!(worker.last_hook_at.get(), Some(100));
            // A hook that started before the last applied one is stale.
            daemon
                .handle_agent_hook(&hook(json!({"hook_event_name": "Stop"}), Some(99)))
                .await
                .unwrap();
            assert_eq!(state(&daemon), Some(AttentionState::Working));
            assert_eq!(worker.last_hook_at.get(), Some(100));
            // One without a start time is never stale.
            daemon
                .handle_agent_hook(&hook(json!({"hook_event_name": "UserPromptSubmit"}), None))
                .await
                .unwrap();
            assert_eq!(attention(&daemon).unwrap().event, "UserPromptSubmit");
            assert_eq!(worker.last_hook_at.get(), Some(100));
            settle().await;
            assert!(received(&mut rx).is_empty());
            assert!(!deckhand_sys::paths::state_path().exists());
        });
    }

    #[test]
    fn notices_keep_the_reason_they_follow_and_idle_prompts_never_hide_a_question() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            seed(&daemon, AttentionState::NeedsInput, Some("Allow Bash?"), None);
            // A notification's generic text never replaces the reason it follows (so nothing changed).
            daemon
                .handle_agent_hook(&hook(
                    json!({"hook_event_name": "Notification", "notification_type": "permission_prompt", "message": "Claude needs your permission"}),
                    None,
                ))
                .await
                .unwrap();
            let held = attention(&daemon).unwrap();
            assert_eq!(held.state, AttentionState::NeedsInput);
            assert_eq!(held.event, "Notification");
            assert_eq!(held.reason.unwrap().text, "Allow Bash?");
            // The idle prompt only ends a working or unknown state.
            daemon
                .handle_agent_hook(&hook(
                    json!({"hook_event_name": "Notification", "notification_type": "idle_prompt", "message": "Claude is waiting for your input"}),
                    None,
                ))
                .await
                .unwrap();
            assert_eq!(attention(&daemon).unwrap().event, "Notification");
            assert_eq!(state(&daemon), Some(AttentionState::NeedsInput));
            // A native subagent's tool use only counts as answering a question; otherwise the root's state stands.
            seed(&daemon, AttentionState::ResponseEnded, None, None);
            daemon
                .handle_agent_hook(&hook(json!({"hook_event_name": "PostToolUse", "agent_id": "a1"}), None))
                .await
                .unwrap();
            assert_eq!(attention(&daemon).unwrap().event, "Seed");
            for previous in [
                AttentionState::ResponseEnded,
                AttentionState::Failed,
                AttentionState::Limited,
            ] {
                seed(&daemon, previous, Some("request failed"), None);
                daemon
                    .handle_agent_hook(&hook(
                        json!({"hook_event_name": "Notification", "notification_type": "idle_prompt"}),
                        None,
                    ))
                    .await
                    .unwrap();
                assert_eq!(attention(&daemon).unwrap().event, "Seed");
            }
            assert!(!deckhand_sys::paths::state_path().exists());
        });
    }

    #[test]
    fn native_refs_are_adopted_only_when_the_session_should_move() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = test_daemon(dir.path());
        daemon.notes_tasks.borrow_mut().notes = None;
        let reference = |provider: &str, value: &str| -> AgentSessionRef {
            serde_json::from_value(json!({"provider": provider, "kind": "id", "value": value})).unwrap()
        };
        let mut claude = session("c", "/r", "/r");
        assert_eq!(daemon.accepted_native_ref(&claude, None, "Stop"), None);
        assert_eq!(
            daemon.accepted_native_ref(&claude, Some(&reference("claude", "a")), "Stop"),
            Some(reference("claude", "a"))
        );
        claude.agent_session_ref = Some(reference("claude", "a"));
        assert_eq!(
            daemon.accepted_native_ref(&claude, Some(&reference("claude", "a")), "Stop"),
            None
        );
        assert_eq!(
            daemon.accepted_native_ref(&claude, Some(&reference("claude", "b")), "Stop"),
            Some(reference("claude", "b"))
        );

        // Codex: identity comes at SessionStart; later events only fill in a missing ref.
        let mut codex = session("x", "/r", "/r");
        codex.program = deckhand_protocol::data::ProgramKey::Codex;
        assert_eq!(
            daemon.accepted_native_ref(&codex, Some(&reference("codex", "a")), "Stop"),
            Some(reference("codex", "a"))
        );
        codex.agent_session_ref = Some(reference("codex", "a"));
        assert_eq!(
            daemon.accepted_native_ref(&codex, Some(&reference("codex", "b")), "Stop"),
            None
        );
        assert_eq!(
            daemon.accepted_native_ref(&codex, Some(&reference("codex", "b")), "SessionStart"),
            Some(reference("codex", "b"))
        );

        // A fork never adopts its parent's identity.
        let mut parent = session("p", "/r", "/r");
        parent.agent_session_ref = Some(reference("codex", "parent"));
        daemon.set_session(parent);
        let mut fork = codex.clone();
        fork.agent_session_ref = None;
        fork.sub_session_kind = Some(SubSessionKind::Forked);
        fork.forked_from_session_id = Some("p".into());
        fork.forked_from_agent_session_ref = Some(reference("codex", "origin"));
        assert_eq!(
            daemon.accepted_native_ref(&fork, Some(&reference("codex", "parent")), "SessionStart"),
            None
        );
        assert_eq!(
            daemon.accepted_native_ref(&fork, Some(&reference("codex", "origin")), "SessionStart"),
            None
        );
        assert_eq!(
            daemon.accepted_native_ref(&fork, Some(&reference("codex", "child")), "SessionStart"),
            Some(reference("codex", "child"))
        );
    }

    #[test]
    fn only_a_running_session_that_needs_input_is_answered() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, worker, _fake) = setup(dir.path()).await;
            daemon.mark_answered("missing").await.unwrap();
            // Not waiting on you: nothing changes.
            daemon.mark_answered("s").await.unwrap();
            assert_eq!(state(&daemon), None);
            seed(&daemon, AttentionState::ResponseEnded, None, None);
            daemon.mark_answered("s").await.unwrap();
            assert_eq!(state(&daemon), Some(AttentionState::ResponseEnded));
            seed(&daemon, AttentionState::NeedsInput, None, None);
            daemon.patch_session("s", |session| session.status = SessionStatus::Starting);
            daemon.mark_answered("s").await.unwrap();
            assert_eq!(state(&daemon), Some(AttentionState::NeedsInput));
            assert_eq!(worker.last_hook_at.get(), None);
        });
    }

    #[test]
    fn an_answer_makes_hooks_that_started_before_it_stale_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, worker, _fake) = setup(dir.path()).await;
            seed(&daemon, AttentionState::NeedsInput, Some("Allow Bash?"), None);
            let before = date::now_ms();
            // TS starts markAnswered without awaiting it: its part up to the save runs as the answer arrives, before
            // any hook queued behind the input. Saving runs the workspace bookkeeping (D6), not ported yet, which
            // panics after the session is held; the state this test checks is in place by then.
            let answered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| daemon.mark_answered("s")));
            assert!(worker.last_hook_at.get().is_some_and(|last| last >= before));
            let held = attention(&daemon).unwrap();
            assert_eq!(held.state, AttentionState::Working);
            assert_eq!(held.event, "Answered");
            assert_eq!(held.reason, None);
            // A hook that started before the answer is stale (this Stop would end the response).
            daemon
                .handle_agent_hook(&hook(json!({"hook_event_name": "Stop"}), Some(before - 1000)))
                .await
                .unwrap();
            assert_eq!(attention(&daemon).unwrap().event, "Answered");
            assert!(worker.last_hook_at.get().is_some_and(|last| last >= before));
            drop(answered);
        });
    }

    #[test]
    fn an_answer_typed_as_input_is_recorded_before_the_input_handler_returns() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, worker, _fake) = setup(dir.path()).await;
            seed(&daemon, AttentionState::NeedsInput, Some("Allow Bash?"), None);
            let before = date::now_ms();
            // TS `input` calls markAnswered (unawaited) right there: an agent-hook request handled next, before any
            // background task runs, must already see the answer.
            daemon
                .handle_input(&deckhand_protocol::wire::Input {
                    session_id: "s".into(),
                    data: "\r".into(),
                    shell: None,
                })
                .unwrap();
            assert!(worker.last_hook_at.get().is_some_and(|last| last >= before));
            assert_eq!(attention(&daemon).unwrap().event, "Answered");
            daemon
                .handle_agent_hook(&hook(json!({"hook_event_name": "Stop"}), Some(before - 1000)))
                .await
                .unwrap();
            assert_eq!(attention(&daemon).unwrap().event, "Answered");
        });
    }

    #[test]
    fn activity_of_exited_sessions_and_unchanged_activity_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            daemon.patch_session("s", |session| {
                session.touch("agentStatus");
                session.agent_status = Some(AgentActivityStatus::Idle);
            });
            seed(&daemon, AttentionState::Working, None, None);
            daemon
                .set_worker_agent_status("s", AgentActivityStatus::Idle)
                .await
                .unwrap();
            assert_eq!(state(&daemon), Some(AttentionState::Working));
            assert_eq!(daemon.get_session("s").unwrap().agent_status_updated_at, None);
            daemon.patch_session("s", |session| session.status = SessionStatus::Exited);
            daemon
                .set_worker_agent_status("s", AgentActivityStatus::Active)
                .await
                .unwrap();
            assert_eq!(
                daemon.get_session("s").unwrap().agent_status,
                Some(AgentActivityStatus::Idle)
            );
            daemon
                .set_worker_agent_status("missing", AgentActivityStatus::Active)
                .await
                .unwrap();
        });
    }

    #[test]
    fn a_working_signal_the_screen_does_not_follow_ends() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, worker, _fake) = setup(dir.path()).await;
            // A working signal starts the wait, and the activity going idle no longer ends it: Esc within a second of
            // a prompt never counts as active, so no change of activity would come.
            daemon
                .handle_agent_hook(&hook(json!({"hook_event_name": "UserPromptSubmit"}), None))
                .await
                .unwrap();
            assert_eq!(state(&daemon), Some(AttentionState::Working));
            assert!(worker.working_settle.borrow().is_some());
            daemon.patch_session("s", |session| {
                session.touch("agentStatus");
                session.agent_status = Some(AgentActivityStatus::Active);
            });
            daemon
                .set_worker_agent_status("s", AgentActivityStatus::Idle)
                .await
                .unwrap();
            assert_eq!(state(&daemon), Some(AttentionState::Working));
            // Once the screen has stayed still for the wait, the signal is stale.
            daemon.end_stale_working("s").await.unwrap();
            let ended = attention(&daemon).unwrap();
            assert_eq!(
                (ended.state, ended.event.as_str()),
                (AttentionState::Unknown, "ScreenIdle")
            );
            // Not working: no wait, and nothing to end.
            daemon.settle_working("s");
            assert!(worker.working_settle.borrow().is_none());
            seed(&daemon, AttentionState::NeedsInput, None, None);
            daemon.end_stale_working("s").await.unwrap();
            assert_eq!(state(&daemon), Some(AttentionState::NeedsInput));
            // Answering a prompt works again, so it waits too.
            drop(daemon.mark_answered("s"));
            assert_eq!(state(&daemon), Some(AttentionState::Working));
            assert!(worker.working_settle.borrow().is_some());
        });
    }

    #[test]
    fn a_draft_is_typed_once_the_screen_shows_no_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, worker, mut fake) = setup(dir.path()).await;
            // No draft, or no screen yet: nothing happens.
            daemon.type_draft("s").await.unwrap();
            *worker.draft.borrow_mut() = Some(Draft {
                text: "Fix the bug".into(),
                timer: Timer::after(DRAFT_WAIT, || {}),
                settle: None,
            });
            daemon.type_draft("s").await.unwrap();
            assert!(worker.draft.borrow().is_some());
            // A prompt on screen: the draft waits.
            *worker.screen.borrow_mut() = Some("Do you trust the files in this folder?\n❯ 1. Yes".into());
            daemon.type_draft("s").await.unwrap();
            assert!(worker.draft.borrow().is_some());
            // A blank screen (JS trim: U+FEFF is blank too): still waiting.
            *worker.screen.borrow_mut() = Some(" \n\u{FEFF}".into());
            daemon.type_draft("s").await.unwrap();
            assert!(worker.draft.borrow().is_some());
            // Settled at the input: typed as one bracketed paste, never sent.
            *worker.screen.borrow_mut() = Some("╭───╮\n│ > │\n╰───╯".into());
            daemon.type_draft("s").await.unwrap();
            assert!(worker.draft.borrow().is_none());
            assert_eq!(
                fake.next().await.to_string(),
                r#"{"type":"input","target":"agent","data":"\u001b[200~Fix the bug\u001b[201~"}"#
            );
            let log = log_containing(dir.path(), "daemon typed the task draft into s\n").await;
            assert!(log.contains("daemon typed the task draft into s\n"));
            assert!(!log.contains("not typed"));
            // An exited worker types nothing.
            *worker.draft.borrow_mut() = Some(Draft {
                text: "Again".into(),
                timer: Timer::after(DRAFT_WAIT, || {}),
                settle: None,
            });
            worker.channel.mark_exited();
            daemon.type_draft("s").await.unwrap();
            assert!(worker.draft.borrow().is_some());
        });
    }

    #[test]
    fn dropped_drafts_clear_their_timers_and_log_why() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, worker, _fake) = setup(dir.path()).await;
            daemon.patch_session("s", |session| {
                session.touch("startPrompt");
                session.start_prompt = Some("Task".into());
            });
            let fired = Rc::new(Cell::new(false));
            let flag = Rc::clone(&fired);
            *worker.draft.borrow_mut() = Some(Draft {
                text: "Task".into(),
                timer: Timer::after(Duration::from_millis(10), move || flag.set(true)),
                settle: Some(Timer::after(Duration::from_millis(10), || {})),
            });
            daemon.drop_draft("s", Some("the agent exited"), false);
            assert!(worker.draft.borrow().is_none());
            // Not saved: the start prompt stays.
            assert_eq!(daemon.get_session("s").unwrap().start_prompt.as_deref(), Some("Task"));
            // Nothing to drop: nothing logged.
            daemon.drop_draft("s", Some("again"), true);
            daemon.drop_draft("missing", Some("gone"), true);
            settle().await;
            assert!(!fired.get());
            let log = log_containing(dir.path(), "daemon task draft for s not typed: the agent exited\n").await;
            assert!(log.contains("daemon task draft for s not typed: the agent exited\n"));
            assert!(!log.contains("again"));
            assert!(!log.contains("gone"));
        });
    }

    #[test]
    fn notifications_are_off_unless_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let daemon = test_daemon(dir.path());
            // No config: returns without running anything.
            daemon.notify(&session("s", "/r", "/r"), "needs input").await;
        });
    }

    /// What a relaunch of session `s` carries over now (as `s` or a restart does).
    fn relaunch(daemon: &Daemon) {
        daemon.patch_session("s", |session| {
            session.touch("attention");
            deckhand_core::agent_signals::carry_over(session);
            session.touch("agentStatus");
            session.agent_status = Some(AgentActivityStatus::Unknown);
        });
    }

    #[test]
    fn a_carried_unread_reply_outlasts_the_relaunched_agent_starting_until_a_new_turn() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            seed(
                &daemon,
                AttentionState::ResponseEnded,
                Some("said: All tests pass."),
                Some("conv-1"),
            );
            relaunch(&daemon);
            let carried = attention(&daemon).unwrap();
            assert_eq!(carried.carried, Some(Carried::Unread));
            // The resumed agent starting, an interrupt and the idle prompt are not activity: only the conversation ID
            // is taken.
            for payload in [
                json!({"hook_event_name": "SessionStart", "session_id": "conv-2"}),
                json!({"hook_event_name": "Interrupt"}),
                json!({"hook_event_name": "Notification", "notification_type": "idle_prompt", "message": "Waiting"}),
            ] {
                daemon.handle_agent_hook(&hook(payload.clone(), None)).await.unwrap();
                assert_eq!(attention(&daemon), Some(carried.clone()), "{payload}");
            }
            let session = daemon.get_session("s").unwrap();
            assert_eq!(
                session.agent_session_ref.as_ref().map(|r| r.value.as_str()),
                Some("conv-2")
            );
            // A new turn replaces it.
            daemon
                .handle_agent_hook(&hook(json!({"hook_event_name": "UserPromptSubmit"}), None))
                .await
                .unwrap();
            let working = attention(&daemon).unwrap();
            assert_eq!(
                (working.state, working.carried, working.reason),
                (AttentionState::Working, None, None)
            );
        });
    }

    #[test]
    fn a_question_carried_over_a_relaunch_is_not_what_a_new_prompt_asks() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            seed(
                &daemon,
                AttentionState::NeedsInput,
                Some("asks: Which token store?"),
                None,
            );
            relaunch(&daemon);
            assert_eq!(state(&daemon), Some(AttentionState::ResponseEnded));
            daemon
                .handle_agent_hook(&hook(
                    json!({"hook_event_name": "Notification", "notification_type": "permission_prompt", "message": "Claude needs your permission"}),
                    None,
                ))
                .await
                .unwrap();
            let asks = attention(&daemon).unwrap();
            assert_eq!(asks.state, AttentionState::NeedsInput);
            assert_eq!(asks.carried, None);
            assert_eq!(asks.reason.unwrap().text, "Claude needs your permission");
        });
    }

    #[test]
    fn a_relaunched_idle_session_keeps_when_it_went_idle_until_its_agent_is_busy_again() {
        let dir = tempfile::tempdir().unwrap();
        let _home = Home::set(dir.path());
        local(async {
            let (daemon, _worker, _fake) = setup(dir.path()).await;
            daemon.patch_session("s", |session| {
                session.touch("agentStatusUpdatedAt");
                session.agent_status_updated_at = Some("2026-01-01T00:00:00.000Z".into());
            });
            relaunch(&daemon);
            let carried = attention(&daemon).unwrap();
            assert_eq!(
                (carried.carried, carried.at.as_str()),
                (Some(Carried::Idle), "2026-01-01T00:00:00.000Z")
            );
            // Booting (its screen busy, then still) is not activity.
            for status in [AgentActivityStatus::Active, AgentActivityStatus::Idle] {
                daemon.set_worker_agent_status("s", status).await.unwrap();
                assert_eq!(attention(&daemon), Some(carried.clone()), "{status:?}");
            }
            // Busy once it had settled is.
            daemon
                .set_worker_agent_status("s", AgentActivityStatus::Active)
                .await
                .unwrap();
            assert_eq!(attention(&daemon), None);
        });
    }
}
