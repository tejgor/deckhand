use super::unsent::{Guard, Unsent};
use super::*;

use std::cell::RefCell;
use std::path::Path;

use deckhand_protocol::Ordered;
use deckhand_protocol::wire::{AgentCaller, AgentHook};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

use crate::hooks::tests::Home;
use crate::launch::Draft;
use crate::server::tests::{hello_line, local, session, test_client, test_daemon};
use crate::server::{Client, ClientId};
use crate::worker_channel::{ChannelEvents, ProcessExit, WorkerChannel, WorkerKind};

/// The other end of a session's fake worker: what the daemon types into its agent.
struct Fake {
    theirs: BufReader<UnixStream>,
    _events: ChannelEvents,
}

impl Fake {
    /// The next `input` the daemon sent, within 2 s.
    async fn typed(&mut self) -> String {
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(2), self.theirs.read_line(&mut line))
            .await
            .expect("something was typed")
            .unwrap();
        let event: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(event["type"], "input", "{event}");
        assert_eq!(event["target"], "agent", "{event}");
        event["data"].as_str().unwrap_or_default().to_owned()
    }

    /// A message: its paste, then the Enter that submits it. The pasted text.
    async fn delivered(&mut self) -> String {
        let pasted = self.typed().await;
        assert_eq!(self.typed().await, "\r");
        pasted
            .strip_prefix("\x1b[200~")
            .and_then(|text| text.strip_suffix("\x1b[201~"))
            .unwrap_or_else(|| panic!("one bracketed paste: {pasted:?}"))
            .to_owned()
    }

    /// Nothing is typed for a while.
    async fn nothing_typed(&mut self) {
        let mut line = String::new();
        let read = tokio::time::timeout(Duration::from_millis(300), self.theirs.read_line(&mut line)).await;
        assert!(read.is_err(), "typed: {line}");
    }
}

/// Session `id` (titled `title`, under `parent`), running at launch `launch-<id>` with token `token-<id>`, idle at
/// its input, and its fake worker.
async fn running(daemon: &Daemon, id: &str, title: &str, parent: Option<&str>) -> (Rc<WorkerRuntime>, Fake) {
    let mut record = session(id, "/r", "/r");
    record.title = title.to_owned();
    record.launch_id = Some(format!("launch-{id}"));
    record.parent_session_id = parent.map(str::to_owned);
    record.agent_status = Some(AgentActivityStatus::Idle);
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
        hook_token: format!("token-{id}"),
        launch_id: format!("launch-{id}"),
        allow_data_loss: Cell::new(false),
        screen: RefCell::new(Some("╭───╮\n│ > │\n╰───╯".into())),
        draft: RefCell::new(None),
        last_hook_at: Cell::new(None),
        preview_styled: Cell::new(false),
        working_settle: RefCell::new(None),
        inbox: Inbox::default(),
    });
    daemon.launch.borrow_mut().workers.insert(id.into(), Rc::clone(&worker));
    (
        worker,
        Fake {
            theirs,
            _events: events,
        },
    )
}

/// A session of the list that is not running (no worker).
fn stopped(daemon: &Daemon, id: &str, title: &str, parent: Option<&str>, status: SessionStatus) {
    let mut record = session(id, "/r", "/r");
    record.title = title.to_owned();
    record.parent_session_id = parent.map(str::to_owned);
    record.status = status;
    daemon.set_session(record);
}

fn daemon_in(dir: &Path) -> Daemon {
    let daemon = test_daemon(dir);
    daemon.notes_tasks.borrow_mut().notes = None;
    daemon
}

fn caller(id: &str) -> AgentCaller {
    AgentCaller {
        session_id: id.to_owned(),
        launch_id: format!("launch-{id}"),
        token: format!("token-{id}"),
    }
}

fn send(to: &str, text: &str, from: Option<&str>, wait: Option<i64>) -> SendMessage {
    SendMessage {
        request_id: "r".into(),
        session_id: to.to_owned(),
        text: Some(text.to_owned()),
        wait: wait.map(|_| true),
        timeout_ms: wait,
        now: None,
        caller: from.map(caller),
    }
}

fn reply(id: &str, text: &str, from: &str) -> ReplyMessage {
    ReplyMessage {
        request_id: "r".into(),
        message_id: id.to_owned(),
        text: Some(text.to_owned()),
        caller: Some(caller(from)),
    }
}

/// A lifecycle hook from session `id`'s agent.
async fn hook(daemon: &Daemon, id: &str, payload: Value) {
    daemon
        .handle_agent_hook(&AgentHook {
            request_id: "h".into(),
            session_id: id.to_owned(),
            launch_id: format!("launch-{id}"),
            token: format!("token-{id}"),
            payload,
            sent_at: None,
        })
        .await
        .unwrap();
}

async fn send_ok(daemon: &Daemon, request: SendMessage) -> SendMessageResult {
    let (client, _rx) = test_client(9);
    daemon.handle_send_message(&client, &request).await.unwrap()
}

async fn send_refused(daemon: &Daemon, request: SendMessage) -> String {
    let (client, _rx) = test_client(9);
    daemon
        .handle_send_message(&client, &request)
        .await
        .unwrap_err()
        .to_string()
}

/// `send --wait` running in the background (the test acts meanwhile, then awaits it).
fn waiting(daemon: &Daemon, request: SendMessage) -> deckhand_sys::async_util::Task<Result<SendMessageResult>> {
    let daemon = daemon.clone();
    spawn(async move {
        let (client, _rx) = test_client(8);
        daemon.handle_send_message(&client, &request).await
    })
}

/// Lets spawned work (deliveries, saves) run.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
}

fn status_of(daemon: &Daemon, id: &str) -> MessageStatus {
    daemon.message(id).unwrap().status
}

fn set_attention(daemon: &Daemon, id: &str, state: AttentionState) {
    daemon.patch_session(id, |session| {
        session.touch("attention");
        session.attention = Some(
            serde_json::from_value(json!({"state": state.as_str(), "event": "Seed", "at": "2026-01-01T00:00:00.000Z"}))
                .unwrap(),
        );
    });
}

fn record(id: &str, from: Option<&str>, to: &str, status: MessageStatus) -> MessageRecord {
    MessageRecord {
        id: id.to_owned(),
        kind: MessageKind::Message,
        from_session_id: from.map(str::to_owned),
        from_title: from.map(str::to_owned),
        to_session_id: Some(to.to_owned()),
        to_title: Some(to.to_owned()),
        text: "hi".into(),
        text_truncated: None,
        wants_answer: None,
        now: None,
        in_reply_to: None,
        replies: None,
        status,
        created_at: "2026-01-01T00:00:00.000Z".into(),
        delivered_at: None,
        updated_at: "2026-01-01T00:00:00.000Z".into(),
        note: None,
        held_reason: None,
        extra: IndexMap::new(),
    }
}

#[test]
fn a_codex_with_the_deckhand_tool_is_told_to_reply_through_it_and_every_other_agent_by_shell() {
    let with = |program: ProgramKey, version: Option<&str>| {
        let mut target = (*session("b", "/r", "/r")).clone();
        target.program = program;
        target.agent_version = version.map(str::to_owned);
        ReplyBy::of(&target)
    };
    assert_eq!(with(ProgramKey::Codex, Some("0.163.0")), ReplyBy::Tool);
    // Too old for the tool, or a version Deckhand could not read: no tool was given, so its shell.
    assert_eq!(with(ProgramKey::Codex, Some("0.121.0")), ReplyBy::Shell);
    assert_eq!(with(ProgramKey::Codex, None), ReplyBy::Shell);
    assert_eq!(with(ProgramKey::Claude, Some("2.1.0")), ReplyBy::Shell);
    assert_eq!(with(ProgramKey::Pi, Some("1.0.0")), ReplyBy::Shell);
}

#[test]
fn headers_say_who_sent_it_and_how_to_answer() {
    let mut message = record("7a3f01", Some("a"), "b", MessageStatus::Held);
    message.from_title = Some("Login UI".into());
    message.text = "Which token store?".into();
    assert_eq!(
        rendered(&message, ReplyBy::Shell),
        "[Message 7a3f01 from \"Login UI\" via deckhand]\nWhich token store?"
    );
    message.wants_answer = Some(true);
    assert_eq!(
        rendered(&message, ReplyBy::Shell),
        "[Message 7a3f01 from \"Login UI\", which wants an answer.\n Reply once you have it: deckhand reply 7a3f01 \
         \"<answer>\"]\nWhich token store?"
    );
    // A Codex with the deckhand tool replies through it: its shell cannot reach the daemon.
    assert_eq!(
        rendered(&message, ReplyBy::Tool),
        "[Message 7a3f01 from \"Login UI\", which wants an answer.\n Reply once you have it: the deckhand tool, args \
         [\"reply\", \"7a3f01\", \"<answer>\"]]\nWhich token store?"
    );
    let mut by_hand = record("7a3f02", None, "b", MessageStatus::Held);
    by_hand.text = "Rebase first".into();
    assert_eq!(
        rendered(&by_hand, ReplyBy::Shell),
        "[Message 7a3f02 from you (the user) via deckhand]\nRebase first"
    );
    let mut answer = record("9c0d11", Some("b"), "a", MessageStatus::Held);
    answer.kind = MessageKind::Reply;
    answer.from_title = Some("Token storage".into());
    answer.in_reply_to = Some("7a3f01".into());
    answer.text = "The keychain".into();
    assert_eq!(
        rendered(&answer, ReplyBy::Shell),
        "[Reply from \"Token storage\" to your message 7a3f01]\nThe keychain"
    );
    let mut notice = record("5e6f22", None, "a", MessageStatus::Held);
    notice.kind = MessageKind::Notice;
    notice.text = "[Not delivered: \"Token storage\" exited]\nYour message 7a3f01: Which token store?".into();
    assert_eq!(rendered(&notice, ReplyBy::Shell), notice.text);
}

/// The unsent text after typing each of `keys` (at the input, no dialog).
fn typed(keys: &[&str]) -> Unsent {
    let mut unsent = Unsent::default();
    for key in keys {
        unsent.type_keys(key, false);
    }
    unsent
}

#[test]
fn typed_text_holds_the_queue_until_it_is_sent_or_cleared() {
    assert!(typed(&["fix the"]).holds());
    assert_eq!(typed(&["fix the"]).count, 7);
    assert!(typed(&["\x1b[200~pasted\rlines\x1b[201~"]).holds());
    for cleared in ["fix it\r", "\r", "\x03", "\x15", "\x1b[13u"] {
        let mut unsent = typed(&["fix the"]);
        assert!(unsent.type_keys(cleared, false).cleared, "{cleared:?}");
        assert!(!unsent.holds(), "{cleared:?}");
    }
    assert!(typed(&["\rnext"]).holds());
    // Mouse reports, focus changes, shift+tab and the function keys leave the input as it was.
    for nothing in ["\x1b[<64;1;5M", "\x1b[I", "\x1b[O", "\x1b[Z", "\x1bOP", "\x1b[15~"] {
        assert_eq!(typed(&[nothing]), Unsent::default(), "{nothing:?}");
    }
}

#[test]
fn typed_then_backspaced_to_empty_holds_nothing() {
    let mut unsent = typed(&["fix"]);
    unsent.type_keys("\x7f\x7f", false);
    assert_eq!((unsent.count, unsent.holds()), (1, true));
    // ctrl+h is a backspace too; at zero nothing is left to hold.
    unsent.type_keys("\x08", false);
    assert!(!unsent.holds());
    assert_eq!(unsent, Unsent::default());
    // Never below zero.
    unsent.type_keys("\x7f\x7fa", false);
    assert_eq!(unsent.count, 1);
}

#[test]
fn a_letter_typed_into_a_question_or_menu_is_not_counted() {
    let mut unsent = Unsent::default();
    unsent.type_keys("2", true);
    unsent.type_keys("yes\x1b[B", true);
    unsent.type_keys("\x1b[200~an answer\x1b[201~", true);
    assert!(!unsent.holds(), "{unsent:?}");
    // Your draft stays what it was: Enter answers the dialog, not the input.
    let mut unsent = typed(&["draft"]);
    unsent.type_keys("1\r", true);
    assert_eq!(unsent.count, 5);
}

#[test]
fn esc_word_deletes_history_tab_and_edits_after_the_cursor_moved_are_uncertain() {
    for keys in [
        &["fix the", "\x1b"][..],
        &["fix the", "\x17"],
        &["fix the", "\x1b\x7f"],
        &["fix the", "\x1b[A"],
        &["\x1b[A"],
        &["fix the", "\t"],
        &["fix the", "\x1b[D", "x"],
        &["fix the", "\x01", "\x7f"],
        &["fix the", "\x1b[H", "\x1b[3~"],
        &["fix the", "\x1b[1;5D", "\x0b"],
        &["\x1b[200~fix the\x1b[201~"],
    ] {
        let unsent = typed(keys);
        assert!(unsent.uncertain && unsent.holds(), "{keys:?}");
        // Uncertain survives backspacing to what the count says is empty.
        let mut unsent = unsent;
        unsent.type_keys(&"\x7f".repeat(20), false);
        assert!(unsent.holds(), "{keys:?}");
    }
    // The cursor moving alone changes nothing yet; an edit after it does.
    let mut unsent = typed(&["fix the", "\x1b[D", "\x1b[C"]);
    assert!(!unsent.uncertain);
    unsent.type_keys("s", false);
    assert!(unsent.uncertain);
    assert!(typed(&["\x1b[200~x\x1b[201~"]).pasted);
}

/// A Claude-like screen: the agent's last words, the input box holding `input` (wrapped at 24 columns), a footer.
fn screen_with(input: &str) -> String {
    let mut lines = vec!["⏺ Done. The tests pass.".to_owned(), String::new()];
    lines.push(format!("╭{}╮", "─".repeat(28)));
    let chars: Vec<char> = input.chars().collect();
    let rows: Vec<String> = if chars.is_empty() {
        vec![String::new()]
    } else {
        chars.chunks(24).map(|row| row.iter().collect()).collect()
    };
    for (at, row) in rows.iter().enumerate() {
        let lead = if at == 0 { "> " } else { "  " };
        lines.push(format!("│ {lead}{row:<24} │"));
    }
    lines.push(format!("╰{}╯", "─".repeat(28)));
    lines.push("  ⏵⏵ accept edits on (shift+tab to cycle)".to_owned());
    lines.join("\n")
}

#[test]
fn the_guard_finds_typed_words_on_the_screen_however_they_wrap() {
    let unsent = typed(&["Please rebase onto main first, then run the tests", "\x1b"]);
    assert_eq!(
        unsent.guard(&screen_with("Please rebase onto main first, then run the tests")),
        Guard::Visible
    );
    assert_eq!(unsent.guard(&screen_with("")), Guard::Gone);
    // A word or two deleted from the end: the rest is still a draft.
    let unsent = typed(&["Please rebase onto main first", "\x17", "\x17"]);
    assert_eq!(unsent.guard(&screen_with("Please rebase onto ")), Guard::Visible);
    // Too little typed to check.
    assert_eq!(typed(&["ok", "\x1b"]).guard(&screen_with("ok")), Guard::Short);
    // A paste the agent shows as a placeholder can't be checked; one it shows is a draft.
    let pasted = typed(&["\x1b[200~line one\nline two\nline three\x1b[201~"]);
    assert_eq!(
        pasted.guard(&screen_with("[Pasted text #1 +2 lines]")),
        Guard::Unverifiable
    );
    assert_eq!(
        pasted.guard(&screen_with("line one line two line three")),
        Guard::Visible
    );
    // A task draft holds without the guard.
    let mut draft = Unsent::default();
    draft.draft_typed("Fix the login");
    assert!(draft.holds());
}

#[test]
fn the_log_keeps_held_messages_and_the_last_50_of_each_session() {
    let known: HashSet<String> = ["a", "b", "c"].map(str::to_owned).into_iter().collect();
    let mut messages: Vec<MessageRecord> = (0..60)
        .map(|n| record(&format!("{n:06}"), Some("a"), "b", MessageStatus::Delivered))
        .collect();
    messages.insert(0, record("held00", Some("c"), "b", MessageStatus::Held));
    messages.push(record("gone00", Some("x"), "y", MessageStatus::Delivered));
    prune(&mut messages, &known);
    let ids: Vec<&str> = messages.iter().map(|message| message.id.as_str()).collect();
    // The held one stays however old; of a's and b's, the newest 50; one of no known session goes.
    assert_eq!(ids.first(), Some(&"held00"));
    assert_eq!(ids.len(), 51, "{ids:?}");
    assert_eq!(ids.get(1), Some(&"000010"));
    assert!(!ids.contains(&"gone00"));
}

#[test]
fn messages_to_a_session_are_typed_one_at_a_time_in_the_order_sent() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, _) = running(&daemon, "a", "Login UI", Some("o")).await;
        let (b, mut fake) = running(&daemon, "b", "Token storage", Some("o")).await;
        stopped(&daemon, "o", "Orchestrator", None, SessionStatus::Running);
        b.inbox.signals.set(true);
        let first = send_ok(&daemon, send("b", "First", Some("a"), None)).await.message;
        let second = send_ok(&daemon, send("b", "Second", None, None)).await.message;
        // The first is typed at once; the second waits for the turn the first starts to end.
        assert!(fake.delivered().await.ends_with("\nFirst"));
        assert_eq!(status_of(&daemon, &first.id), MessageStatus::Delivered);
        assert_eq!(status_of(&daemon, &second.id), MessageStatus::Held);
        hook(&daemon, "b", json!({"hook_event_name": "UserPromptSubmit"})).await;
        fake.nothing_typed().await;
        hook(&daemon, "b", json!({"hook_event_name": "Stop"})).await;
        assert_eq!(
            fake.delivered().await,
            format!("[Message {} from you (the user) via deckhand]\nSecond", second.id)
        );
        assert_eq!(status_of(&daemon, &second.id), MessageStatus::Delivered);
    });
}

#[test]
fn an_idle_target_gets_one_paste_under_its_header_then_enter() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (_b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        let (client, mut rx) = test_client(1);
        daemon.server.borrow_mut().clients.insert(
            ClientId(1),
            Client {
                handle: client,
                subscription: ClientSubscription {
                    repo_root: Some("/r".into()),
                    ..ClientSubscription::default()
                },
            },
        );
        let sent = send_ok(
            &daemon,
            send("b", "Store tokens in the keychain.\nSay when done.", Some("a"), None),
        )
        .await;
        let id = sent.message.id.clone();
        assert_eq!(id.len(), 6);
        assert_eq!(
            fake.delivered().await,
            format!("[Message {id} from \"Login UI\" via deckhand]\nStore tokens in the keychain.\nSay when done.")
        );
        let message = daemon.message(&id).unwrap();
        assert_eq!(message.status, MessageStatus::Delivered);
        assert!(message.delivered_at.is_some());
        // The UIs of the repository heard of it, queued then delivered.
        let mut updates = Vec::new();
        while let Ok(line) = rx.try_recv() {
            let event: Value = serde_json::from_str(&line).unwrap();
            if event["type"] == "messages-updated" {
                updates.push(event["messages"][0]["status"].as_str().unwrap_or_default().to_owned());
            }
        }
        assert_eq!(updates, ["held", "delivered"]);
        // And the file has it.
        daemon.save_messages().await.unwrap();
        let file: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(MESSAGES_FILE)).unwrap()).unwrap();
        assert_eq!(file["messages"][0]["id"], id.as_str());
    });
}

#[test]
fn a_message_is_held_while_its_target_starts_works_waits_or_you_type() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        // Starting.
        daemon.patch_session("b", |session| session.status = SessionStatus::Starting);
        let id = send_ok(&daemon, send("b", "Hello", None, None)).await.message.id;
        fake.nothing_typed().await;
        daemon.patch_session("b", |session| session.status = SessionStatus::Running);
        // Working on a turn (a signal, or a screen that keeps changing).
        set_attention(&daemon, "b", AttentionState::Working);
        daemon.pump_messages("b");
        fake.nothing_typed().await;
        set_attention(&daemon, "b", AttentionState::Unknown);
        daemon.patch_session("b", |session| session.agent_status = Some(AgentActivityStatus::Active));
        daemon.pump_messages("b");
        fake.nothing_typed().await;
        daemon.patch_session("b", |session| session.agent_status = Some(AgentActivityStatus::Idle));
        // Waiting on a question or permission: never typed into a dialog.
        set_attention(&daemon, "b", AttentionState::NeedsInput);
        daemon.pump_messages("b");
        fake.nothing_typed().await;
        set_attention(&daemon, "b", AttentionState::ResponseEnded);
        // A menu on the screen.
        *b.screen.borrow_mut() = Some("Do you trust the files in this folder?\n❯ 1. Yes".into());
        daemon.pump_messages("b");
        fake.nothing_typed().await;
        *b.screen.borrow_mut() = Some("> ".into());
        // A task draft waiting to be typed.
        *b.draft.borrow_mut() = Some(Draft {
            text: "Task".into(),
            timer: Timer::after(Duration::from_secs(60), || {}),
            settle: None,
        });
        daemon.pump_messages("b");
        fake.nothing_typed().await;
        *b.draft.borrow_mut() = None;
        // You typed text you have not sent: held until Enter, and for a moment after any key.
        daemon.messages_on_input("b", "half a sente");
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        daemon.pump_messages("b");
        fake.nothing_typed().await;
        assert_eq!(status_of(&daemon, &id), MessageStatus::Held);
        daemon.messages_on_input("b", "nce\r");
        assert!(!b.inbox.unsent.borrow().holds());
        fake.nothing_typed().await;
        // Once the typing pause is over, it is typed.
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        daemon.pump_messages("b");
        assert!(fake.delivered().await.ends_with("\nHello"));
        assert_eq!(status_of(&daemon, &id), MessageStatus::Delivered);
    });
}

#[test]
fn a_session_messages_only_its_tree_and_never_itself() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        // root ─ a, b ─ c; another tree: t ─ u.
        stopped(&daemon, "root", "Orchestrator", None, SessionStatus::Running);
        let (_a, _) = running(&daemon, "a", "Login UI", Some("root")).await;
        stopped(&daemon, "b", "Token storage", Some("root"), SessionStatus::Starting);
        stopped(&daemon, "c", "Keychain", Some("b"), SessionStatus::Starting);
        stopped(&daemon, "t", "Other idea", None, SessionStatus::Starting);
        stopped(&daemon, "u", "Other work", Some("t"), SessionStatus::Starting);
        for to in ["root", "b", "c"] {
            send_ok(&daemon, send(to, "hi", Some("a"), None)).await;
        }
        for to in ["t", "u"] {
            assert_eq!(
                send_refused(&daemon, send(to, "hi", Some("a"), None)).await,
                NOT_IN_TREE
            );
        }
        assert_eq!(send_refused(&daemon, send("a", "hi", Some("a"), None)).await, TO_ITSELF);
        // A stale caller is refused before anything else.
        let mut stale = send("b", "hi", Some("a"), None);
        stale.caller = Some(AgentCaller {
            token: "other".into(),
            ..caller("a")
        });
        assert_eq!(send_refused(&daemon, stale).await, crate::hooks::STALE_CALLER);
        // By hand: any session.
        send_ok(&daemon, send("u", "hi", None, None)).await;
        // An exited target is refused; nothing is queued.
        stopped(&daemon, "x", "Done", Some("root"), SessionStatus::Exited);
        assert_eq!(
            send_refused(&daemon, send("x", "hi", Some("a"), None)).await,
            "\"Done\" has exited: nothing was sent"
        );
        assert_eq!(daemon.messages.borrow().messages.len(), 4);
    });
}

#[test]
fn a_message_past_20_kb_is_refused_with_a_hint() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        stopped(&daemon, "b", "Token storage", None, SessionStatus::Starting);
        let long = "x".repeat(MAX_MESSAGE_BYTES + 1);
        let refused = send_refused(&daemon, send("b", &long, None, None)).await;
        assert!(
            refused.starts_with("The message is 21 KB; at most 20 KB fits."),
            "{refused}"
        );
        assert!(refused.contains("deckhand note add"), "{refused}");
        assert_eq!(
            send_refused(&daemon, send("b", " \n", None, None)).await,
            "The message is empty"
        );
        send_ok(&daemon, send("b", &"x".repeat(MAX_MESSAGE_BYTES), None, None)).await;
    });
}

#[test]
fn a_reply_goes_to_the_waiting_send_and_is_not_typed_into_the_sender() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        stopped(&daemon, "o", "Orchestrator", None, SessionStatus::Running);
        let (_a, mut sender) = running(&daemon, "a", "Login UI", Some("o")).await;
        let (_b, mut fake) = running(&daemon, "b", "Token storage", Some("o")).await;
        let waited = waiting(&daemon, send("b", "Which store?", Some("a"), Some(60_000)));
        let typed = fake.delivered().await;
        let id = daemon.messages.borrow().messages[0].id.clone();
        assert!(typed.starts_with(&format!("[Message {id} from \"Login UI\", which wants an answer.")));
        let answer = daemon
            .handle_reply_message(&reply(&id, "The keychain", "b"))
            .await
            .unwrap();
        assert_eq!(answer.status, MessageStatus::Returned);
        let result = waited.await.unwrap();
        let outcome = result.outcome.unwrap();
        assert_eq!(outcome.kind, WaitOutcomeKind::Replied);
        assert_eq!(outcome.reply.unwrap().text, "The keychain");
        assert_eq!(result.message.status, MessageStatus::Answered);
        assert_eq!(result.message.replies, Some(vec![answer.id.clone()]));
        // Not typed into the sender as well.
        sender.nothing_typed().await;
        // A second reply has no waiting command left: it is queued to the sender and typed in.
        let again = daemon
            .handle_reply_message(&reply(&id[..4], "Or a file", "b"))
            .await
            .unwrap();
        assert_eq!(
            sender.delivered().await,
            format!("[Reply from \"Token storage\" to your message {id}]\nOr a file")
        );
        assert_eq!(status_of(&daemon, &again.id), MessageStatus::Delivered);
        assert_eq!(daemon.message(&id).unwrap().replies.unwrap().len(), 2);
    });
}

#[test]
fn a_reply_without_a_waiting_send_is_queued_to_the_sender() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (a, mut sender) = running(&daemon, "a", "Login UI", None).await;
        let (_b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        let id = send_ok(&daemon, send("b", "Tell me when done", Some("a"), None))
            .await
            .message
            .id;
        fake.delivered().await;
        // The sender works on something else: the reply waits for it.
        set_attention(&daemon, "a", AttentionState::Working);
        let answer = daemon.handle_reply_message(&reply(&id, "Done", "b")).await.unwrap();
        assert_eq!(answer.status, MessageStatus::Held);
        sender.nothing_typed().await;
        a.inbox.signals.set(true);
        hook(&daemon, "a", json!({"hook_event_name": "Stop"})).await;
        assert_eq!(
            sender.delivered().await,
            format!("[Reply from \"Token storage\" to your message {id}]\nDone")
        );
    });
}

#[test]
fn only_the_session_a_message_was_sent_to_may_reply() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (_b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        let (_c, _) = running(&daemon, "c", "Docs", Some("a")).await;
        let id = send_ok(&daemon, send("b", "Question", Some("a"), None))
            .await
            .message
            .id;
        fake.delivered().await;
        let refused = daemon.handle_reply_message(&reply(&id, "Me!", "c")).await.unwrap_err();
        assert!(
            refused
                .to_string()
                .starts_with(&format!("Message {id} was not sent to this session"))
        );
        let mut by_hand = reply(&id, "Me!", "b");
        by_hand.caller = None;
        let refused = daemon.handle_reply_message(&by_hand).await.unwrap_err();
        assert_eq!(refused.to_string(), REPLY_BY_HAND);
        let refused = daemon
            .handle_reply_message(&reply("zzzz", "Me!", "b"))
            .await
            .unwrap_err();
        assert_eq!(refused.to_string(), "No message zzzz");
        // A held message has not reached it.
        set_attention(&daemon, "b", AttentionState::Working);
        let held = send_ok(&daemon, send("b", "Later", Some("a"), None)).await.message.id;
        let refused = daemon
            .handle_reply_message(&reply(&held, "Early", "b"))
            .await
            .unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!("Message {held} has not reached this session")
        );
        daemon.handle_reply_message(&reply(&id, "Fine", "b")).await.unwrap();
    });
}

#[test]
fn a_reply_to_a_message_sent_by_hand_goes_back_to_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        let id = send_ok(&daemon, send("b", "Status?", None, None)).await.message.id;
        fake.delivered().await;
        let answer = daemon.handle_reply_message(&reply(&id, "Halfway", "b")).await.unwrap();
        assert_eq!(answer.status, MessageStatus::Returned);
        assert_eq!(answer.to_session_id, None);
        assert_eq!(status_of(&daemon, &id), MessageStatus::Answered);
    });
}

#[test]
fn send_wait_returns_early_when_the_target_waits_on_a_question() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (_b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        // Already waiting when it is sent: told at once; the message stays queued.
        hook(
            &daemon,
            "b",
            json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": {"command": "rm -rf build"}}),
        )
        .await;
        let result = send_ok(&daemon, send("b", "Hi", Some("a"), Some(60_000))).await;
        let outcome = result.outcome.unwrap();
        assert_eq!(outcome.kind, WaitOutcomeKind::Waiting);
        assert_eq!(outcome.reason.as_deref(), Some("wants to run: rm -rf build"));
        assert_eq!(result.message.status, MessageStatus::Held);
        fake.nothing_typed().await;
        // Asked after the message was typed: the wait ends with what it asks.
        hook(&daemon, "b", json!({"hook_event_name": "UserPromptSubmit"})).await;
        hook(&daemon, "b", json!({"hook_event_name": "Stop"})).await;
        fake.delivered().await;
        let waited = waiting(&daemon, send("b", "Another", Some("a"), Some(60_000)));
        settle().await;
        hook(&daemon, "b", json!({"hook_event_name": "UserPromptSubmit"})).await;
        hook(&daemon, "b", json!({"hook_event_name": "Stop"})).await;
        fake.delivered().await;
        hook(&daemon, "b", json!({"hook_event_name": "UserPromptSubmit"})).await;
        hook(
            &daemon,
            "b",
            json!({"hook_event_name": "PreToolUse", "tool_name": "AskUserQuestion",
                "tool_input": {"questions": [{"question": "Which store?", "options": [{"label": "Keychain"}]}]}}),
        )
        .await;
        let outcome = waited.await.unwrap().outcome.unwrap();
        assert_eq!(outcome.kind, WaitOutcomeKind::Waiting);
        assert!(outcome.reason.unwrap_or_default().contains("Which store?"));
    });
}

#[test]
fn send_wait_returns_when_the_target_ends_its_turn_without_replying() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        b.inbox.signals.set(true);
        let waited = waiting(&daemon, send("b", "Which store?", Some("a"), Some(60_000)));
        fake.delivered().await;
        hook(&daemon, "b", json!({"hook_event_name": "UserPromptSubmit"})).await;
        hook(&daemon, "b", json!({"hook_event_name": "Stop"})).await;
        let result = waited.await.unwrap();
        assert_eq!(result.outcome.unwrap().kind, WaitOutcomeKind::Ended);
        assert_eq!(result.message.status, MessageStatus::Delivered);
    });
}

#[test]
fn without_turn_signals_an_ended_turn_is_not_taken_for_no_reply() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (b, mut fake) = running(&daemon, "b", "Pi helper", Some("a")).await;
        let waited = waiting(&daemon, send("b", "Which store?", Some("a"), Some(1_000)));
        fake.delivered().await;
        // Activity stands in for the turn: it starts and ends, and the wait goes on to its timeout.
        daemon
            .set_worker_agent_status("b", AgentActivityStatus::Active)
            .await
            .unwrap();
        assert!(b.inbox.turn.borrow().as_ref().is_some_and(|turn| turn.started));
        daemon
            .set_worker_agent_status("b", AgentActivityStatus::Idle)
            .await
            .unwrap();
        assert!(b.inbox.turn.borrow().is_none());
        assert_eq!(waited.await.unwrap().outcome.unwrap().kind, WaitOutcomeKind::Timeout);
    });
}

#[test]
fn send_wait_returns_when_the_target_exits_and_a_held_message_is_dropped_with_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, mut sender) = running(&daemon, "a", "Login UI", None).await;
        let (_b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        set_attention(&daemon, "b", AttentionState::Working);
        let waited = waiting(&daemon, send("b", "Waited for", Some("a"), Some(60_000)));
        settle().await;
        let queued = send_ok(&daemon, send("b", "Queued and forgotten", Some("a"), None))
            .await
            .message
            .id;
        fake.nothing_typed().await;
        daemon.handle_worker_session_exit("b", Some(0), None, "").await.unwrap();
        // The waiting command learns it exited; no notice for that one.
        let result = waited.await.unwrap();
        assert_eq!(result.outcome.unwrap().kind, WaitOutcomeKind::Exited);
        assert_eq!(result.message.status, MessageStatus::Dropped);
        assert_eq!(status_of(&daemon, &queued), MessageStatus::Dropped);
        assert_eq!(
            daemon.message(&queued).unwrap().note.as_deref(),
            Some("\"Token storage\" exited before it was delivered")
        );
        // The other's sender gets a notice in its queue.
        assert_eq!(
            sender.delivered().await,
            format!("[Not delivered: \"Token storage\" exited]\nYour message {queued}: Queued and forgotten")
        );
        // A later message to it is refused.
        assert!(
            send_refused(&daemon, send("b", "Again", Some("a"), None))
                .await
                .contains("has exited")
        );
    });
}

#[test]
fn send_wait_times_out_and_a_later_reply_is_queued_to_the_sender() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, mut sender) = running(&daemon, "a", "Login UI", None).await;
        let (_b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        let waited = waiting(&daemon, send("b", "Which store?", Some("a"), Some(300)));
        fake.delivered().await;
        let result = waited.await.unwrap();
        assert_eq!(result.outcome.unwrap().kind, WaitOutcomeKind::Timeout);
        assert!(daemon.messages.borrow().waiters.is_empty());
        let id = result.message.id;
        // Queued to the sender (and typed in at once, as it is idle).
        let answer = daemon.handle_reply_message(&reply(&id, "Keychain", "b")).await.unwrap();
        assert_ne!(answer.status, MessageStatus::Returned);
        assert_eq!(
            sender.delivered().await,
            format!("[Reply from \"Token storage\" to your message {id}]\nKeychain")
        );
    });
}

#[test]
fn a_waiting_command_that_went_away_leaves_later_replies_to_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, mut sender) = running(&daemon, "a", "Login UI", None).await;
        let (_b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        let (client, _rx) = test_client(3);
        let gone = client.clone();
        let task = {
            let daemon = daemon.clone();
            spawn(async move {
                daemon
                    .handle_send_message(&client, &send("b", "Which store?", Some("a"), Some(60_000)))
                    .await
            })
        };
        fake.delivered().await;
        gone.destroy();
        let id = daemon.messages.borrow().messages[0].id.clone();
        let answer = daemon.handle_reply_message(&reply(&id, "Keychain", "b")).await.unwrap();
        assert_ne!(answer.status, MessageStatus::Returned);
        sender.delivered().await;
        assert!(task.await.is_err());
    });
}

#[test]
fn no_turn_after_a_delivery_stops_the_queue_and_tells_the_waiting_sender() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        daemon.messages.borrow_mut().turn_start_wait = Duration::from_millis(200);
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        b.inbox.signals.set(true);
        let waited = waiting(&daemon, send("b", "First", Some("a"), Some(60_000)));
        fake.delivered().await;
        let result = waited.await.unwrap();
        assert_eq!(result.outcome.unwrap().kind, WaitOutcomeKind::NotStarted);
        assert!(
            result
                .message
                .note
                .unwrap_or_default()
                .starts_with("Typed, but no turn started")
        );
        // The next message is not typed blindly after it, and says so.
        let second = send_ok(&daemon, send("b", "Second", Some("a"), None)).await.message.id;
        fake.nothing_typed().await;
        assert_eq!(kind_of(&daemon, &second), Some(HeldReasonKind::Stalled));
        // Once you sent what was in the input, the queue goes on.
        daemon.messages_on_input("b", "\r");
        b.inbox.typed_at.set(None);
        daemon.pump_messages("b");
        assert!(fake.delivered().await.ends_with("\nSecond"));
    });
}

#[test]
fn a_held_message_is_cancelled_only_by_its_sender() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (_c, _) = running(&daemon, "c", "Docs", Some("a")).await;
        let (_b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        set_attention(&daemon, "b", AttentionState::Working);
        let waited = waiting(&daemon, send("b", "Never mind", Some("a"), Some(60_000)));
        settle().await;
        let id = daemon.messages.borrow().messages[0].id.clone();
        let cancel = |from: Option<&str>| CancelMessage {
            request_id: "r".into(),
            message_id: id.clone(),
            caller: from.map(caller),
        };
        let refused = daemon.handle_cancel_message(&cancel(Some("c"))).await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!("Message {id} was not sent by this session")
        );
        let cancelled = daemon.handle_cancel_message(&cancel(Some("a"))).await.unwrap();
        assert_eq!(cancelled.status, MessageStatus::Cancelled);
        assert_eq!(waited.await.unwrap().outcome.unwrap().kind, WaitOutcomeKind::Cancelled);
        // Never typed, and not cancelled twice.
        set_attention(&daemon, "b", AttentionState::ResponseEnded);
        daemon.pump_messages("b");
        fake.nothing_typed().await;
        let refused = daemon.handle_cancel_message(&cancel(None)).await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!("Message {id} is cancelled: only a held message can be cancelled")
        );
    });
}

#[test]
fn held_messages_survive_a_daemon_restart_and_are_delivered_when_idle() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let id = {
            let daemon = daemon_in(dir.path());
            stopped(&daemon, "b", "Token storage", None, SessionStatus::Starting);
            let id = send_ok(&daemon, send("b", "After the restart", None, None))
                .await
                .message
                .id;
            daemon.save_messages().await.unwrap();
            id
        };
        // A newer Deckhand's record and key come back as they were.
        let path = dir.path().join(MESSAGES_FILE);
        let mut file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        file["messages"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "future", "status": "bounced"}));
        file["version"] = json!(2);
        std::fs::write(&path, file.to_string()).unwrap();

        let daemon = daemon_in(dir.path());
        // The previous daemon's sessions are back (exited by the recovery), the target among them.
        stopped(&daemon, "b", "Token storage", None, SessionStatus::Exited);
        daemon.load_messages().await.unwrap();
        assert_eq!(status_of(&daemon, &id), MessageStatus::Held);
        // Resumed and idle: delivered.
        let (_b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        daemon.pump_messages("b");
        assert!(fake.delivered().await.ends_with("\nAfter the restart"));
        daemon.save_messages().await.unwrap();
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(file["version"], 2);
        assert_eq!(file["messages"][1], json!({"id": "future", "status": "bounced"}));
        assert_eq!(file["messages"][0]["status"], "delivered");

        // A held message whose session is gone at startup is dropped.
        let daemon = daemon_in(dir.path());
        stopped(&daemon, "a", "Login UI", None, SessionStatus::Running);
        let mut stored: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        stored["messages"][0]["status"] = json!("held");
        stored["messages"][0]["fromSessionId"] = json!("a");
        std::fs::write(&path, stored.to_string()).unwrap();
        daemon.load_messages().await.unwrap();
        assert_eq!(status_of(&daemon, &id), MessageStatus::Dropped);
    });
}

#[test]
fn list_messages_keeps_to_the_repository_or_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        stopped(&daemon, "b", "Token storage", None, SessionStatus::Starting);
        let mut other: Ordered<SessionRecord> = session("z", "/elsewhere", "/elsewhere");
        other.status = SessionStatus::Starting;
        daemon.set_session(other);
        let here = send_ok(&daemon, send("b", "Here", None, None)).await.message.id;
        send_ok(&daemon, send("z", "There", None, None)).await;
        let list = |repo_root: Option<&str>, session_id: Option<&str>| {
            daemon
                .handle_list_messages(&ListMessages {
                    request_id: "r".into(),
                    repo_root: repo_root.map(str::to_owned),
                    session_id: session_id.map(str::to_owned),
                })
                .unwrap()
                .into_iter()
                .map(|message| message.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(list(Some("/r"), None), std::slice::from_ref(&here));
        assert_eq!(list(None, Some("b")), [here]);
        assert_eq!(list(None, None).len(), 2);
    });
}

#[test]
fn a_session_relaunched_with_an_unread_reply_or_a_question_takes_its_messages() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        for state in [AttentionState::NeedsInput, AttentionState::ResponseEnded] {
            // Carried over a relaunch: the agent no longer asks, and an unread reply never held a message.
            set_attention(&daemon, "b", state);
            daemon.patch_session("b", |session| deckhand_core::agent_signals::carry_over(session));
            assert!(
                daemon
                    .get_session("b")
                    .unwrap()
                    .attention
                    .as_ref()
                    .unwrap()
                    .carried
                    .is_some()
            );
            let id = send_ok(&daemon, send("b", "Hello", None, None)).await.message.id;
            assert!(fake.delivered().await.ends_with("\nHello"), "{state:?}");
            assert_eq!(status_of(&daemon, &id), MessageStatus::Delivered);
            // Its turn ends before the next one is typed.
            let worker = daemon.launch.borrow().workers.get("b").cloned().unwrap();
            worker.inbox.turn.borrow_mut().take();
        }
    });
}

/// The held message's reason now.
fn reason_of(daemon: &Daemon, id: &str) -> Option<HeldReason> {
    daemon.message(id).unwrap().held_reason
}

fn kind_of(daemon: &Daemon, id: &str) -> Option<HeldReasonKind> {
    reason_of(daemon, id).map(|reason| reason.kind)
}

/// The daemon's log so far (its lines without their times).
async fn logged(dir: &Path) -> Vec<String> {
    settle().await;
    std::fs::read_to_string(dir.join("daemon.log"))
        .unwrap_or_default()
        .lines()
        .map(|line| line.split_once("] daemon ").map_or(line, |(_, rest)| rest).to_owned())
        .collect()
}

/// Session `b` with text typed into it `TYPING_QUIET` ago and the unsent-text limit 300 ms after that: the limit
/// passes 300 ms from now.
async fn typed_into(daemon: &Daemon, screen: &str, keys: &[&str]) -> (Rc<WorkerRuntime>, Fake) {
    daemon.messages.borrow_mut().unsent_limit = TYPING_QUIET + Duration::from_millis(300);
    let (b, fake) = running(daemon, "b", "Token storage", None).await;
    *b.screen.borrow_mut() = Some(screen.to_owned());
    for keys in keys {
        daemon.messages_on_input("b", keys);
    }
    b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
    (b, fake)
}

#[test]
fn a_letter_typed_into_a_menu_does_not_hold_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        *b.screen.borrow_mut() = Some("Do you trust the files in this folder?\n❯ 1. Yes\n  2. No".into());
        daemon.messages_on_input("b", "y");
        assert!(!b.inbox.unsent.borrow().holds());
        // Or into a question, which the attention says.
        *b.screen.borrow_mut() = Some(screen_with(""));
        set_attention(&daemon, "b", AttentionState::NeedsInput);
        daemon.messages_on_input("b", "use the keychain");
        assert!(!b.inbox.unsent.borrow().holds());
        set_attention(&daemon, "b", AttentionState::ResponseEnded);
        b.inbox.typed_at.set(None);
        let id = send_ok(&daemon, send("b", "Hello", None, None)).await.message.id;
        assert!(fake.delivered().await.ends_with("\nHello"));
        assert_eq!(status_of(&daemon, &id), MessageStatus::Delivered);
    });
}

#[test]
fn text_typed_then_backspaced_to_empty_releases_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        // Long enough to find on the screen: shorter text would be released once the limit passes.
        let (b, mut fake) = typed_into(&daemon, &screen_with("fix it"), &["fix it"]).await;
        let id = send_ok(&daemon, send("b", "Hello", None, None)).await.message.id;
        fake.nothing_typed().await;
        assert_eq!(kind_of(&daemon, &id), Some(HeldReasonKind::UnsentText));
        daemon.messages_on_input("b", "\x7f\x7f\x7f\x7f\x7f\x7f");
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        daemon.pump_messages("b");
        assert!(fake.delivered().await.ends_with("\nHello"));
    });
}

#[test]
fn a_turn_starting_empties_the_input_and_a_tool_signal_within_it_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (b, mut fake) = typed_into(&daemon, &screen_with("half a thought"), &["half a thought"]).await;
        let id = send_ok(&daemon, send("b", "Hello", None, None)).await.message.id;
        fake.nothing_typed().await;
        hook(&daemon, "b", json!({"hook_event_name": "UserPromptSubmit"})).await;
        assert!(!b.inbox.unsent.borrow().holds());
        // Typed while it works: a tool's working signal is not a new turn.
        daemon.messages_on_input("b", "next");
        hook(&daemon, "b", json!({"hook_event_name": "PostToolUse"})).await;
        assert!(b.inbox.unsent.borrow().holds());
        daemon.messages_on_input("b", "\x15");
        hook(&daemon, "b", json!({"hook_event_name": "Stop"})).await;
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        daemon.pump_messages("b");
        assert!(fake.delivered().await.ends_with("\nHello"));
        assert_eq!(status_of(&daemon, &id), MessageStatus::Delivered);
    });
}

#[test]
fn past_the_limit_an_uncertain_hold_ends_once_the_typed_words_leave_the_screen() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let text = "rebase onto main first";
        let (b, mut fake) = typed_into(&daemon, &screen_with(text), &[text, "\x1b"]).await;
        let id = send_ok(&daemon, send("b", "Hello", None, None)).await.message.id;
        let reason = reason_of(&daemon, &id).unwrap();
        assert_eq!(reason.kind, HeldReasonKind::UnsentText);
        assert!(reason.until.is_some());
        // Past the limit (its timer looks again), the words are still on the screen: a real draft, held.
        tokio::time::sleep(Duration::from_millis(500)).await;
        fake.nothing_typed().await;
        assert_eq!(
            reason_of(&daemon, &id),
            Some(HeldReason {
                kind: HeldReasonKind::UnsentText,
                until: None
            })
        );
        // They go (a second esc cleared the input): the next screen update delivers it.
        *b.screen.borrow_mut() = Some(screen_with(""));
        daemon.messages_on_screen("b", &b);
        assert!(fake.delivered().await.ends_with("\nHello"));
        assert!(!b.inbox.unsent.borrow().holds());
        let log = logged(dir.path()).await;
        assert!(
            log.contains(&format!(
                "message {id} to b: the unsent text in its input no longer holds it after 3300 ms: what was typed is \
                 no longer on its screen"
            )),
            "{log:#?}"
        );
    });
}

#[test]
fn a_stale_mark_is_released_by_its_timer_without_any_event() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        // Typed, then cleared by keys whose effect is unknown (esc twice): the input is empty.
        let (_b, mut fake) = typed_into(&daemon, &screen_with(""), &["fix the login tests", "\x1b", "\x1b"]).await;
        send_ok(&daemon, send("b", "Hello", None, None)).await;
        assert!(fake.delivered().await.ends_with("\nHello"));
    });
}

#[test]
fn past_the_limit_short_text_is_released() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_b, mut fake) = typed_into(&daemon, &screen_with("ok"), &["ok", "\x1b[D", "!"]).await;
        send_ok(&daemon, send("b", "Short", None, None)).await;
        assert!(fake.delivered().await.ends_with("\nShort"));
    });
}

#[test]
fn past_the_limit_an_unverifiable_paste_keeps_holding() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let paste = "\x1b[200~line one\nline two\nline three\x1b[201~";
        let (b, mut fake) = typed_into(&daemon, &screen_with("[Pasted text #1 +2 lines]"), &[paste]).await;
        let id = send_ok(&daemon, send("b", "Hello", None, None)).await.message.id;
        tokio::time::sleep(Duration::from_millis(500)).await;
        fake.nothing_typed().await;
        assert_eq!(kind_of(&daemon, &id), Some(HeldReasonKind::UnsentPaste));
        // Clearing it releases it.
        daemon.messages_on_input("b", "\x15");
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        daemon.pump_messages("b");
        assert!(fake.delivered().await.ends_with("\nHello"));
    });
}

#[test]
fn a_message_sent_long_after_the_last_key_is_checked_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        *b.screen.borrow_mut() = Some(screen_with(""));
        daemon.messages_on_input("b", "fix the login tests");
        daemon.messages_on_input("b", "\x17\x17\x17\x17");
        b.inbox
            .typed_at
            .set(Some(Instant::now() - UNSENT_LIMIT - Duration::from_secs(60)));
        send_ok(&daemon, send("b", "Hello", None, None)).await;
        assert!(fake.delivered().await.ends_with("\nHello"));
    });
}

#[test]
fn a_held_message_says_why_and_the_log_says_when_that_changes() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        daemon.patch_session("b", |session| session.status = SessionStatus::Starting);
        let id = send_ok(&daemon, send("b", "Hello", None, None)).await.message.id;
        let mut seen = vec![kind_of(&daemon, &id)];
        let mut look = |daemon: &Daemon| {
            daemon.pump_messages("b");
            seen.push(kind_of(daemon, &id));
        };
        daemon.patch_session("b", |session| session.status = SessionStatus::Running);
        set_attention(&daemon, "b", AttentionState::Working);
        look(&daemon);
        look(&daemon);
        set_attention(&daemon, "b", AttentionState::NeedsInput);
        look(&daemon);
        set_attention(&daemon, "b", AttentionState::ResponseEnded);
        *b.screen.borrow_mut() = Some("Do you trust the files in this folder?\n❯ 1. Yes".into());
        look(&daemon);
        *b.screen.borrow_mut() = Some(screen_with("Fix the login"));
        daemon.messages_on_draft_typed(&b, "Fix the login");
        look(&daemon);
        b.inbox.unsent.borrow_mut().clear();
        daemon.messages_on_input("b", "half a thought");
        look(&daemon);
        daemon.patch_session("b", |session| session.status = SessionStatus::Exited);
        look(&daemon);
        use HeldReasonKind::*;
        assert_eq!(
            seen,
            [
                Starting, Working, Working, Question, Menu, Draft, UnsentText, NotRunning
            ]
            .map(Some)
        );
        fake.nothing_typed().await;
        // The unsent text says when it delivers, as the UI shows it.
        daemon.patch_session("b", |session| session.status = SessionStatus::Running);
        daemon.pump_messages("b");
        let reason = reason_of(&daemon, &id).unwrap();
        assert_eq!(
            deckhand_core::messages_model::held_reason_text(&reason, deckhand_core::jsstr::date::now_ms()),
            "unsent text in its input, delivers in 5 min, or press enter"
        );
        // Logged once per change, never on every look (written in the background, so in any order).
        let mut held: Vec<String> = logged(dir.path())
            .await
            .into_iter()
            .filter_map(|line| {
                line.strip_prefix(&format!("message {id} to b held: "))
                    .map(str::to_owned)
            })
            .collect();
        held.sort();
        let mut expected = [
            "the session is starting",
            "the session is working on a turn",
            "the session waits on a question or permission",
            "the session shows a menu",
            "a task draft waits in its input: send or clear it",
            "unsent text in its input, delivers in 5 min, or press enter",
            "the session is not running: delivered once it runs again",
            "unsent text in its input, delivers in 5 min, or press enter",
        ];
        expected.sort();
        assert_eq!(held, expected);
        // Not kept in the file: it is the daemon's view now.
        daemon.save_messages().await.unwrap();
        let file = std::fs::read_to_string(dir.path().join(MESSAGES_FILE)).unwrap();
        assert!(!file.contains("heldReason"), "{file}");
    });
}

/// A Claude screen idle at its input (holding `input`), under a prompt you sent that started `1. b`, which it echoes.
fn under_an_echoed_answer(input: &str) -> String {
    format!(
        "❯ 1. b\n  2. not yet\n\n⏺ Got it: option b.\n\n──────── dh-class-field ─\n❯ {input}\n────────\n  ? for shortcuts"
    )
}

#[test]
fn a_numbered_prompt_echoed_above_the_input_is_no_menu() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (b, mut fake) = running(&daemon, "b", "class-field", None).await;
        // What you type there goes to the input, so it holds the queue.
        *b.screen.borrow_mut() = Some(under_an_echoed_answer(""));
        daemon.messages_on_input("b", "and the memory page");
        assert_eq!(b.inbox.unsent.borrow().count, 19);
        *b.screen.borrow_mut() = Some(under_an_echoed_answer("and the memory page"));
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        let id = send_ok(&daemon, send("b", "Plan approved", None, None))
            .await
            .message
            .id;
        fake.nothing_typed().await;
        assert_eq!(kind_of(&daemon, &id), Some(HeldReasonKind::UnsentText));
        // Sent: the message is typed, not held as a menu.
        daemon.messages_on_input("b", "\r");
        *b.screen.borrow_mut() = Some(under_an_echoed_answer(""));
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        daemon.pump_messages("b");
        assert!(fake.delivered().await.ends_with("\nPlan approved"));
    });
}

/// `send --now`.
fn now(request: SendMessage) -> SendMessage {
    SendMessage {
        now: Some(true),
        ..request
    }
}

/// Typed in while `b` works: its paste, a screen drawn after it showing the input, then the Enter. The pasted text.
async fn delivered_mid_turn(daemon: &Daemon, b: &WorkerRuntime, fake: &mut Fake) -> String {
    let pasted = fake.typed().await;
    daemon.messages_on_screen("b", b);
    assert_eq!(fake.typed().await, "\r");
    pasted
        .strip_prefix("\x1b[200~")
        .and_then(|text| text.strip_suffix("\x1b[201~"))
        .unwrap_or_else(|| panic!("one bracketed paste: {pasted:?}"))
        .to_owned()
}

/// Session `b` works on a turn you started (signals), and is shown busy.
async fn working_turn(daemon: &Daemon, b: &WorkerRuntime) {
    b.inbox.signals.set(true);
    hook(daemon, "b", json!({"hook_event_name": "UserPromptSubmit"})).await;
    daemon.patch_session("b", |session| session.agent_status = Some(AgentActivityStatus::Active));
}

#[test]
fn a_now_message_is_typed_into_a_turn_ahead_of_those_waiting_for_idle() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        working_turn(&daemon, &b).await;
        let later = send_ok(&daemon, send("b", "Later", None, None)).await.message.id;
        fake.nothing_typed().await;
        // Typed in at once, though the screen keeps changing, ahead of the one sent first.
        b.inbox.screen_at.set(Some(Instant::now()));
        let steer = send_ok(&daemon, now(send("b", "Stop: the API changed", None, None)))
            .await
            .message;
        assert_eq!(steer.now, Some(true));
        assert!(
            delivered_mid_turn(&daemon, &b, &mut fake)
                .await
                .ends_with("\nStop: the API changed")
        );
        assert_eq!(status_of(&daemon, &steer.id), MessageStatus::Delivered);
        assert_eq!(kind_of(&daemon, &later), Some(HeldReasonKind::Working));
        // The agent submits it as the turn after (it had not read it): the other waits for that one too.
        hook(&daemon, "b", json!({"hook_event_name": "Stop"})).await;
        daemon.patch_session("b", |session| session.agent_status = Some(AgentActivityStatus::Idle));
        hook(&daemon, "b", json!({"hook_event_name": "UserPromptSubmit"})).await;
        fake.nothing_typed().await;
        assert_eq!(status_of(&daemon, &later), MessageStatus::Held);
        hook(&daemon, "b", json!({"hook_event_name": "Stop"})).await;
        assert!(fake.delivered().await.ends_with("\nLater"));
    });
}

#[test]
fn a_now_message_read_in_its_turn_ends_the_wait_once_no_turn_follows() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        daemon.messages.borrow_mut().turn_start_wait = Duration::from_millis(200);
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        working_turn(&daemon, &b).await;
        let waited = waiting(&daemon, now(send("b", "Use the keychain", Some("a"), Some(60_000))));
        delivered_mid_turn(&daemon, &b, &mut fake).await;
        // Its turn ends and none follows: it was read in that one, and nothing stalls.
        hook(&daemon, "b", json!({"hook_event_name": "Stop"})).await;
        daemon.patch_session("b", |session| session.agent_status = Some(AgentActivityStatus::Idle));
        let result = waited.await.unwrap();
        assert_eq!(result.outcome.unwrap().kind, WaitOutcomeKind::Ended);
        assert_eq!(result.message.note, None);
        send_ok(&daemon, send("b", "Next", Some("a"), None)).await;
        assert!(fake.delivered().await.ends_with("\nNext"));
    });
}

#[test]
fn a_now_message_submitted_as_the_next_turn_is_answered_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        working_turn(&daemon, &b).await;
        let waited = waiting(&daemon, now(send("b", "Which store?", Some("a"), Some(60_000))));
        delivered_mid_turn(&daemon, &b, &mut fake).await;
        let id = daemon.messages.borrow().messages[0].id.clone();
        // The turn it was typed into ends without a reply: the wait goes on into the next turn, which answers.
        hook(&daemon, "b", json!({"hook_event_name": "Stop"})).await;
        hook(&daemon, "b", json!({"hook_event_name": "UserPromptSubmit"})).await;
        daemon
            .handle_reply_message(&reply(&id, "The keychain", "b"))
            .await
            .unwrap();
        let outcome = waited.await.unwrap().outcome.unwrap();
        assert_eq!(outcome.kind, WaitOutcomeKind::Replied);
    });
}

#[test]
fn a_now_message_waits_as_any_without_signals_and_never_goes_into_a_question_or_over_your_text() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        // No turn signals: a busy screen can't be told from a dialog about to show.
        daemon.patch_session("b", |session| session.agent_status = Some(AgentActivityStatus::Active));
        let id = send_ok(&daemon, now(send("b", "Stop", None, None))).await.message.id;
        fake.nothing_typed().await;
        assert_eq!(kind_of(&daemon, &id), Some(HeldReasonKind::Working));
        // A question or permission.
        b.inbox.signals.set(true);
        set_attention(&daemon, "b", AttentionState::NeedsInput);
        daemon.pump_messages("b");
        fake.nothing_typed().await;
        assert_eq!(kind_of(&daemon, &id), Some(HeldReasonKind::Question));
        // Text you have not sent.
        set_attention(&daemon, "b", AttentionState::Working);
        daemon.messages_on_input("b", "half a sente");
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        daemon.pump_messages("b");
        fake.nothing_typed().await;
        assert_eq!(kind_of(&daemon, &id), Some(HeldReasonKind::UnsentText));
        daemon.messages_on_input("b", "\x15");
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        daemon.pump_messages("b");
        assert!(delivered_mid_turn(&daemon, &b, &mut fake).await.ends_with("\nStop"));
    });
}

#[test]
fn a_now_message_is_not_submitted_when_a_question_shows_before_its_enter() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_a, _) = running(&daemon, "a", "Login UI", None).await;
        let (b, mut fake) = running(&daemon, "b", "Token storage", Some("a")).await;
        working_turn(&daemon, &b).await;
        let waited = waiting(&daemon, now(send("b", "Stop", Some("a"), Some(60_000))));
        assert!(fake.typed().await.starts_with("\x1b[200~"));
        // A permission prompt shows after the paste, before its hook: an Enter would answer it.
        *b.screen.borrow_mut() = Some("Do you want to proceed?\n❯ 1. Yes\n  2. No".into());
        daemon.messages_on_screen("b", &b);
        fake.nothing_typed().await;
        let result = waited.await.unwrap();
        assert_eq!(result.outcome.unwrap().kind, WaitOutcomeKind::NotStarted);
        assert!(
            result
                .message
                .note
                .unwrap_or_default()
                .starts_with("Typed while it worked")
        );
        // It may still be in the input: nothing is typed onto it, even once the agent works again, until you press
        // Enter in the session.
        *b.screen.borrow_mut() = Some("╭───╮\n│ > │\n╰───╯".into());
        hook(&daemon, "b", json!({"hook_event_name": "PostToolUse"})).await;
        let next = send_ok(&daemon, now(send("b", "Next", Some("a"), None)))
            .await
            .message
            .id;
        fake.nothing_typed().await;
        assert_eq!(kind_of(&daemon, &next), Some(HeldReasonKind::Stalled));
        daemon.messages_on_input("b", "\r");
        b.inbox.typed_at.set(Some(Instant::now() - TYPING_QUIET));
        daemon.pump_messages("b");
        assert!(delivered_mid_turn(&daemon, &b, &mut fake).await.ends_with("\nNext"));
    });
}

#[test]
fn without_a_screen_showing_it_at_the_input_a_now_message_is_not_submitted() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        working_turn(&daemon, &b).await;
        let id = send_ok(&daemon, now(send("b", "Stop", None, None))).await.message.id;
        assert!(fake.typed().await.starts_with("\x1b[200~"));
        // No screen is drawn after the paste: no Enter.
        tokio::time::sleep(SCREEN_AFTER_PASTE).await;
        fake.nothing_typed().await;
        assert!(
            daemon
                .message(&id)
                .unwrap()
                .note
                .unwrap_or_default()
                .starts_with("Typed while it worked")
        );
    });
}

#[test]
fn a_message_overtaken_by_a_now_one_no_longer_says_why_it_waits() {
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    local(async {
        let daemon = daemon_in(dir.path());
        let (_b, mut fake) = running(&daemon, "b", "Token storage", None).await;
        // No signals: both wait for the turn to end, and only the next one, the `--now` one, says why.
        daemon.patch_session("b", |session| session.agent_status = Some(AgentActivityStatus::Active));
        let later = send_ok(&daemon, send("b", "Later", None, None)).await.message.id;
        assert_eq!(kind_of(&daemon, &later), Some(HeldReasonKind::Working));
        let steer = send_ok(&daemon, now(send("b", "Stop", None, None))).await.message.id;
        fake.nothing_typed().await;
        assert_eq!(kind_of(&daemon, &steer), Some(HeldReasonKind::Working));
        assert_eq!(kind_of(&daemon, &later), None);
    });
}
