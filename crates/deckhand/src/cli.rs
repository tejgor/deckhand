//! Command-line dispatch.
//!
//! cli.ts `main` is an if-chain over argv; [`parse_args`] keeps its order of precedence and [`run`] carries out the
//! result. The UI loop (`runUi` and the attach / `$EDITOR` hand-off) is `crate::ui_loop` (unit A1); the hook bridge
//! is `crate::hook`, the hooks printer `crate::hooks`, setup and doctor `crate::setup` / `crate::doctor`, Codex's MCP
//! server `crate::mcp`.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use deckhand_client::client::request;
use deckhand_core::error::DhError;
use deckhand_protocol::data::PingResult;
use deckhand_protocol::wire::{Request, RequestOnly};
use deckhand_sys::paths;
use serde_json::Value;

use crate::hooks::HooksTarget;
use crate::{commands, doctor, hook, hooks, mcp, plugin, restart, setup, ui_loop, update};

/// TS: cli.ts `process.title` in the dev channel.
pub const DEV_PROCESS_TITLE: &str = "deckhand-dev";
/// TS: cli.ts `process.title` otherwise.
pub const PROCESS_TITLE: &str = "deckhand";
/// TS: cli.ts the timeout of the dev channel's `ping` and `shutdown` requests (ms).
pub const DEV_CONTROL_TIMEOUT_MS: u64 = 1500;

/// What argv asks for (TS: the branches of cli.ts `main`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `status` / `stop` in the dev channel (`DECKHAND_CHANNEL=dev`); elsewhere these words open the UI, as in TS.
    DevDaemon(DevDaemonAction),
    /// `hook`: relay an agent hook's stdin to the daemon (see `crate::hook`).
    Hook,
    /// `hooks [codex]`: print the hooks config (see `crate::hooks`).
    Hooks(HooksTarget),
    /// `mcp` (not in TS): the MCP server Codex is given at launch, whose one tool runs the agent commands (see
    /// `crate::mcp`). Not listed in [`HELP_TEXT`].
    Mcp,
    /// `new`, `ls`, `task`, `note`, `kill`, `remove`, `guide`, `plan`, `do` (not in TS): Deckhand actions for the agents
    /// it runs, the orchestrator's plans and your requests to it (see `crate::commands`). Holds argv from the command
    /// word on.
    Agent(Vec<String>),
    /// `--session-worker` anywhere in argv.
    SessionWorker,
    /// `--workspace-worker` anywhere in argv.
    WorkspaceWorker,
    /// `--daemon` anywhere in argv.
    Daemon,
    /// `setup [args...]` (args: `argv.slice(3)`).
    Setup(Vec<String>),
    /// `doctor [args...]` (TS: same as setup; the port adds the Codex hooks check, see `crate::doctor`).
    Doctor(Vec<String>),
    /// `plugin agy [--remove]` (not in TS): install or remove Deckhand's Antigravity plugin (see `crate::plugin`).
    Plugin(Vec<String>),
    /// `restart [--yes|-y]` (not in TS): replace the running daemon with this executable's (see `crate::restart`).
    Restart(Vec<String>),
    /// `update [--yes|-y]` (not in TS): update Deckhand the way it was installed (see `crate::update`).
    Update(Vec<String>),
    /// `--version` (not in TS): prints [`version_line`].
    Version,
    /// `help`, `--help` or `-h` (not in TS, where they opened the UI): prints [`HELP_TEXT`].
    Help,
    /// Anything else: the terminal UI for the current directory's repository.
    Ui,
}

/// `deckhand help` (not in TS). Lists what a user runs by hand: not the internal `--daemon`, `--session-worker`,
/// `--workspace-worker`, `--notify` and `mcp`, nor the dev channel's `status`/`stop`.
pub const HELP_TEXT: &str = "\
Usage: deckhand [command]

Commands:
  (none)                       Open the UI in the current Git repository
  setup [--check] [--yes|-y]   Check which agents are installed and offer to install missing ones
  doctor [--check] [--yes|-y]  The same as setup, then check Codex's hook config and the running daemon
  restart [--yes|-y]           Restart the daemon to run this version (running sessions are interrupted)
  update [--yes|-y]            Update Deckhand the way it was installed, then offer to restart the daemon
  hooks [codex]                Print the hooks config to save in an agent's settings (codex: for Codex)
  plugin agy [--remove]        Install (or remove) Deckhand's plugin for Antigravity: the deckhand skill and tool
  --version                    Print the version
  help, --help, -h             Show this help

Deckhand actions, for the agents in its sessions (and for you):
  new [options]                Start a session (inside one: a sub-session in a new worktree)
  ls [--all]                   List this session's tree, who it can message (by hand, --all: the checkout's)
  task list|add|done|reopen|move  List, add, tick or move the repository's tasks
  note add <item>              Add a step to this session's note
  send <id> <message> [--wait] Send a message to a session, typed in once it is idle (--wait: print its reply;
                               --now: while it works)
  reply <id> <answer>          Answer a message sent to this session
  kill <id>, remove <id>       End, or remove, a session (from inside one: only sessions under it)
  guide                        Print the guide to these commands for agents
  models [--agent <agent>]     List the models each agent can be launched on (new --model, a plan's model)
  plan check|apply [<file>]    Check an orchestrator plan, or create it
  do <idea>                    Start a new orchestrator for an idea, which splits it into sessions
Each takes --json; deckhand <command> --help describes it.

--check only reports; --yes (-y) installs, restarts or updates without asking.
deckhand hook is run by agents, not by hand.";

/// The dev channel's daemon controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevDaemonAction {
    /// `status`: says whether the isolated dev daemon runs, its protocol version and home.
    Status,
    /// `stop`: asks the isolated dev daemon to shut down.
    Stop,
}

/// TS: cli.ts `process.title = process.env.DECKHAND_CHANNEL === 'dev' ? 'deckhand-dev' : 'deckhand'`.
pub fn process_title(dev_channel: bool) -> &'static str {
    if dev_channel { DEV_PROCESS_TITLE } else { PROCESS_TITLE }
}

/// TS: cli.ts main's argv tests, in order: dev `status`/`stop` (first argument, dev channel only), `hook`, `hooks`
/// (second argument `codex` selects Codex), `mcp` (not in TS), the agent commands (first argument, not in TS: before the flags below, so a
/// `--prompt` may say `--daemon`), `--session-worker`, `--workspace-worker`, `--daemon` (anywhere), `setup`
/// / `doctor` / `restart` (first argument; the rest are passed on), `--version` (first argument), else the UI. `args` excludes
/// the program name (`process.argv.slice(2)`). The port adds `help` / `--help` / `-h` (first argument) beside
/// `--version`, so the worker and daemon flags still win over it.
pub fn parse_args(args: &[String], dev_channel: bool) -> Command {
    let first = args.first().map(String::as_str);
    match first {
        Some("status") if dev_channel => return Command::DevDaemon(DevDaemonAction::Status),
        Some("stop") if dev_channel => return Command::DevDaemon(DevDaemonAction::Stop),
        Some("hook") => return Command::Hook,
        Some("hooks") => return Command::Hooks(HooksTarget::from_arg(args.get(1).map(String::as_str))),
        Some("mcp") => return Command::Mcp,
        Some(word) if commands::args::COMMAND_WORDS.contains(&word) => return Command::Agent(args.to_vec()),
        _ => {}
    }
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    if has("--session-worker") {
        return Command::SessionWorker;
    }
    if has("--workspace-worker") {
        return Command::WorkspaceWorker;
    }
    if has("--daemon") {
        return Command::Daemon;
    }
    let rest = || args.get(1..).unwrap_or_default().to_vec();
    match first {
        Some("setup") => Command::Setup(rest()),
        Some("doctor") => Command::Doctor(rest()),
        Some("plugin") => Command::Plugin(rest()),
        Some("restart") => Command::Restart(rest()),
        Some("update") => Command::Update(rest()),
        Some("--version") => Command::Version,
        Some("help" | "--help" | "-h") => Command::Help,
        _ => Command::Ui,
    }
}

/// Sets the process name `ps`/`top` show where the platform allows it. Node's `process.title` rewrites argv; Linux's
/// `PR_SET_NAME` (the comm name) is the closest equivalent, and macOS has none.
fn set_process_title(title: &str) {
    #[cfg(target_os = "linux")]
    {
        if let Ok(name) = std::ffi::CString::new(title) {
            // SAFETY: PR_SET_NAME reads a NUL-terminated string (cut to 16 bytes) and keeps no pointer to it.
            unsafe {
                libc::prctl(libc::PR_SET_NAME, name.as_ptr() as libc::c_ulong, 0, 0, 0);
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = title;
}

/// `console.log(line)`: a closed stdout must not panic (as `println!` would).
pub(crate) fn print_line(line: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

/// TS: cli.ts main: sets the process title, then runs `command`. Errors are printed by `main` (message only) with
/// exit status 1. `Daemon` never returns.
pub async fn run(command: Command) -> Result<ExitCode, DhError> {
    set_process_title(process_title(paths::is_dev_channel()));
    match command {
        Command::DevDaemon(action) => run_dev_daemon(action).await?,
        Command::Hook => hook::run_hook().await,
        Command::Hooks(target) => hooks::run_hooks(target)?,
        Command::Mcp => return mcp::run().await,
        Command::Agent(args) => return commands::run(&args).await,
        Command::SessionWorker => run_session_worker().await?,
        Command::WorkspaceWorker => run_workspace_worker().await?,
        Command::Daemon => run_daemon().await?,
        Command::Setup(args) => setup::run_setup(&args).await?,
        Command::Doctor(args) => return Ok(doctor_exit_code(doctor::run_doctor(&args).await?)),
        Command::Plugin(args) => plugin::run_plugin(&args).await?,
        Command::Restart(args) => return restart::run_restart(&args).await,
        Command::Update(args) => return update::run_update(&args).await,
        Command::Version => print_line(&version_line()),
        Command::Help => print_line(HELP_TEXT),
        Command::Ui => ui_loop::run_ui_loop().await?,
    }
    Ok(ExitCode::SUCCESS)
}

/// The exit status of `deckhand doctor [--check]`. TS doctor is setup and exits 0 whatever it finds; the port's Codex
/// hooks check only adds its report, so problems found (e.g. stale Codex hooks) are not a failure either.
pub fn doctor_exit_code(status: doctor::DoctorStatus) -> ExitCode {
    match status {
        doctor::DoctorStatus::Healthy | doctor::DoctorStatus::Problems => ExitCode::SUCCESS,
    }
}

/// A fresh request id (TS `randomUUID()`).
pub(crate) fn request_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// TS: cli.ts main's dev `status`/`stop` branch: pings the daemon (1500 ms). No daemon: prints `No isolated dev
/// daemon running (<config dir>)` and succeeds. A daemon outside the isolated dev namespace is refused (see
/// [`check_dev_daemon`]). `stop` sends `shutdown` and prints `Stopping isolated dev daemon. Production daemon
/// untouched.`; `status` prints `Isolated dev daemon running (protocol v<version>): <home>`.
pub async fn run_dev_daemon(action: DevDaemonAction) -> Result<(), DhError> {
    let ping = Request::Ping(RequestOnly {
        request_id: request_id(),
    });
    let daemon: PingResult = match request(&ping, Some(DEV_CONTROL_TIMEOUT_MS)).await {
        Ok(daemon) => daemon,
        Err(_) => {
            print_line(&format!(
                "No isolated dev daemon running ({})",
                paths::config_dir().display()
            ));
            return Ok(());
        }
    };
    check_dev_daemon(&daemon)?;
    match action {
        DevDaemonAction::Stop => {
            let shutdown = Request::Shutdown(RequestOnly {
                request_id: request_id(),
            });
            request::<Value>(&shutdown, Some(DEV_CONTROL_TIMEOUT_MS)).await?;
            print_line("Stopping isolated dev daemon. Production daemon untouched.");
        }
        DevDaemonAction::Status => print_line(&status_line(&daemon)),
    }
    Ok(())
}

/// `Isolated dev daemon running (protocol v${daemon.version}): ${daemon.home}` (missing fields print `undefined`).
fn status_line(daemon: &PingResult) -> String {
    let version = daemon
        .version
        .map_or_else(|| "undefined".to_owned(), |version| version.to_string());
    let home = daemon.home.as_deref().unwrap_or("undefined");
    format!("Isolated dev daemon running (protocol v{version}): {home}")
}

/// TS: cli.ts the dev-namespace check on the `ping` answer: its home must be this config dir (by realpath,
/// `deckhand_sys::paths::is_same_config_dir`) and its channel `dev`, else `Refusing to control a daemon outside the
/// isolated dev namespace`.
pub fn check_dev_daemon(ping: &PingResult) -> Result<(), DhError> {
    // A ping without a home cannot be shown to be ours (TS fails resolving `undefined`); refuse it as well.
    let same_home = ping
        .home
        .as_deref()
        .is_some_and(|home| paths::is_same_config_dir(Path::new(home)));
    if !same_home || ping.channel.as_deref() != Some("dev") {
        return Err(DhError::msg(
            "Refusing to control a daemon outside the isolated dev namespace",
        ));
    }
    Ok(())
}

/// TS: cli.ts `--session-worker`: `runSessionWorker()` (deckhand-worker's session worker entry point).
pub async fn run_session_worker() -> Result<(), DhError> {
    deckhand_worker::session::run_session_worker().await
}

/// TS: cli.ts `--workspace-worker`: `runWorkspaceWorker()` (deckhand-worker's workspace worker entry point).
pub async fn run_workspace_worker() -> Result<(), DhError> {
    deckhand_worker::workspace::run_workspace_worker().await
}

/// TS: cli.ts `--daemon`: `new InkDaemon().start()`, then wait forever (deckhand-daemon's entry point). Returns only
/// when start fails.
pub async fn run_daemon() -> Result<(), DhError> {
    deckhand_daemon::daemon::run_daemon(deckhand_daemon::daemon::DaemonOptions::default()).await
}

/// `deckhand --version` (not in TS): `deckhand <crate version>`.
pub fn version_line() -> String {
    format!("deckhand {}", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn doctor_exits_zero_whatever_it_finds() {
        assert_eq!(doctor_exit_code(doctor::DoctorStatus::Healthy), ExitCode::SUCCESS);
        assert_eq!(doctor_exit_code(doctor::DoctorStatus::Problems), ExitCode::SUCCESS);
    }

    /// Set in the child process `doctor_check_with_stale_codex_hooks_exits_zero` re-runs itself in.
    const DOCTOR_CHILD_VAR: &str = "DECKHAND_DOCTOR_CHECK_CHILD";

    /// The environment it sets (HOME, PATH, SHELL, ...) is process-wide and never restored, which under `cargo test`
    /// (one process for every test) broke later tests (`true` no longer on PATH), so the body runs in a child copy of
    /// this test binary.
    #[test]
    fn doctor_check_with_stale_codex_hooks_exits_zero() {
        use std::os::unix::fs::PermissionsExt;
        const NAME: &str = "cli::tests::doctor_check_with_stale_codex_hooks_exits_zero";
        if std::env::var_os(DOCTOR_CHILD_VAR).is_none() {
            let output = std::process::Command::new(std::env::current_exe().expect("current_exe"))
                .args([NAME, "--exact", "--nocapture", "--test-threads=1"])
                .env(DOCTOR_CHILD_VAR, "1")
                .output()
                .expect("spawn child test");
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success(),
                "child failed:\n{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(stdout.contains("1 passed"), "child ran no test:\n{stdout}");
            return;
        }
        let root = tempfile::tempdir().expect("tempdir");
        let dir = |name: &str| {
            let path = root.path().join(name);
            std::fs::create_dir(&path).expect("mkdir");
            path
        };
        let (home, deckhand_home, codex_home, bin) = (dir("home"), dir("deckhand"), dir("codex"), dir("bin"));
        // A scratch login shell (setup probes `$SHELL -ic 'command -v <tool>'`) with an empty PATH: no rc files run
        // and no agent is found (nor started).
        let shell = root.path().join("sh");
        std::fs::write(
            &shell,
            "#!/bin/sh\n[ \"$1\" = -ic ] || exit 64\nexec /bin/sh -c \"$2\"\n",
        )
        .expect("shell");
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let stale = "'/usr/local/bin/node' '/Users/me/deckhand/dist/cli.js' 'hook'";
        let hooks = serde_json::json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": stale}]}]}});
        std::fs::write(codex_home.join(doctor::CODEX_HOOKS_FILE), hooks.to_string()).expect("hooks.json");
        // SAFETY: this runs alone in its child process (above), so nothing else reads the environment concurrently.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var(paths::HOME_ENV, &deckhand_home);
            std::env::set_var(doctor::CODEX_HOME_ENV, &codex_home);
            std::env::set_var("SHELL", &shell);
            std::env::set_var("PATH", &bin);
        }
        let status = crate::block_on_local(doctor::run_doctor(&args(&["--check"])))
            .expect("runtime")
            .expect("doctor");
        assert_eq!(status, doctor::DoctorStatus::Problems);
        let code = crate::block_on_local(run(Command::Doctor(args(&["--check"]))))
            .expect("runtime")
            .expect("doctor");
        assert_eq!(code, ExitCode::SUCCESS);
        // Doctor only reads the Codex home.
        assert_eq!(
            std::fs::read_to_string(codex_home.join(doctor::CODEX_HOOKS_FILE)).expect("hooks.json"),
            hooks.to_string()
        );
    }

    #[test]
    fn parse_args_keeps_the_ts_order_of_precedence() {
        assert_eq!(parse_args(&[], false), Command::Ui);
        assert_eq!(parse_args(&args(&["hook"]), false), Command::Hook);
        assert_eq!(parse_args(&args(&["hook", "--daemon"]), false), Command::Hook);
        assert_eq!(
            parse_args(&args(&["hooks"]), false),
            Command::Hooks(HooksTarget::Default)
        );
        assert_eq!(
            parse_args(&args(&["hooks", "codex"]), false),
            Command::Hooks(HooksTarget::Codex)
        );
        assert_eq!(
            parse_args(&args(&["plugin", "agy", "--remove"]), false),
            Command::Plugin(args(&["agy", "--remove"]))
        );
        assert_eq!(
            parse_args(&args(&["hooks", "claude"]), false),
            Command::Hooks(HooksTarget::Default)
        );
        assert_eq!(
            parse_args(&args(&["x", "--session-worker", "--daemon"]), false),
            Command::SessionWorker
        );
        assert_eq!(
            parse_args(&args(&["--daemon", "--workspace-worker"]), false),
            Command::WorkspaceWorker
        );
        assert_eq!(parse_args(&args(&["ui", "--daemon"]), false), Command::Daemon);
        assert_eq!(parse_args(&args(&["setup", "--daemon"]), false), Command::Daemon);
        assert_eq!(
            parse_args(&args(&["setup", "--check", "-y"]), false),
            Command::Setup(args(&["--check", "-y"]))
        );
        assert_eq!(parse_args(&args(&["doctor"]), false), Command::Doctor(Vec::new()));
        assert_eq!(
            parse_args(&args(&["restart", "--yes"]), false),
            Command::Restart(args(&["--yes"]))
        );
        assert_eq!(parse_args(&args(&["restart", "--daemon"]), false), Command::Daemon);
        assert_eq!(parse_args(&args(&["x", "restart"]), false), Command::Ui);
        assert_eq!(parse_args(&args(&["--version"]), false), Command::Version);
        assert_eq!(parse_args(&args(&["x", "--version"]), false), Command::Ui);
        assert_eq!(parse_args(&args(&["hook"]), true), Command::Hook);
    }

    #[test]
    fn agent_commands_are_the_first_argument_and_win_over_internal_flags() {
        for word in ["new", "ls", "task", "note", "kill", "remove", "guide"] {
            assert_eq!(parse_args(&args(&[word]), false), Command::Agent(args(&[word])));
            assert_eq!(parse_args(&args(&[word]), true), Command::Agent(args(&[word])));
        }
        // A prompt may hold any text, an internal flag included.
        let prompt = args(&["new", "--prompt", "--daemon", "--session-worker"]);
        assert_eq!(parse_args(&prompt, false), Command::Agent(prompt.clone()));
        assert_eq!(parse_args(&args(&["x", "new"]), false), Command::Ui);
        assert_eq!(parse_args(&args(&["--daemon", "new"]), false), Command::Daemon);
        assert_eq!(parse_args(&args(&["NEW"]), false), Command::Ui);
    }

    #[test]
    fn mcp_is_the_first_argument_and_wins_over_internal_flags() {
        assert_eq!(parse_args(&args(&["mcp"]), false), Command::Mcp);
        assert_eq!(parse_args(&args(&["mcp"]), true), Command::Mcp);
        assert_eq!(parse_args(&args(&["mcp", "--daemon"]), false), Command::Mcp);
        assert_eq!(parse_args(&args(&["x", "mcp"]), false), Command::Ui);
        assert_eq!(parse_args(&args(&["--daemon", "mcp"]), false), Command::Daemon);
        assert_eq!(parse_args(&args(&["MCP"]), false), Command::Ui);
    }

    #[test]
    fn help_is_the_first_argument_and_internal_flags_win_over_it() {
        for flag in ["help", "--help", "-h"] {
            assert_eq!(parse_args(&args(&[flag]), false), Command::Help);
            assert_eq!(parse_args(&args(&[flag]), true), Command::Help);
            assert_eq!(parse_args(&args(&[flag, "--version"]), false), Command::Help);
            assert_eq!(parse_args(&args(&["x", flag]), false), Command::Ui);
            assert_eq!(parse_args(&args(&[flag, "--daemon"]), false), Command::Daemon);
            assert_eq!(
                parse_args(&args(&[flag, "--session-worker"]), false),
                Command::SessionWorker
            );
            assert_eq!(
                parse_args(&args(&[flag, "--workspace-worker"]), false),
                Command::WorkspaceWorker
            );
            assert_eq!(
                parse_args(&args(&["setup", flag]), false),
                Command::Setup(args(&[flag]))
            );
            assert_eq!(parse_args(&args(&["hook", flag]), false), Command::Hook);
        }
        assert_eq!(parse_args(&args(&["--version", "--help"]), false), Command::Version);
        assert_eq!(parse_args(&args(&["--HELP"]), false), Command::Ui);
    }

    #[test]
    fn help_text_lists_the_user_commands_only() {
        for listed in [
            "setup [--check] [--yes|-y]",
            "doctor [--check] [--yes|-y]",
            "hooks [codex]",
            "restart [--yes|-y]",
            "--version",
            "new [options]",
            "task list|add|done|reopen|move",
            "note add <item>",
            "kill <id>, remove <id>",
            "guide",
            "models [--agent <agent>]",
            "plan check|apply [<file>]",
            "do <idea>",
            "deckhand <command> --help",
        ] {
            assert!(HELP_TEXT.contains(listed), "{listed}");
        }
        assert!(HELP_TEXT.contains("deckhand hook is run by agents, not by hand."));
        for internal in [
            "--daemon",
            "--session-worker",
            "--workspace-worker",
            "--notify",
            "mcp",
            "status",
            "stop",
        ] {
            assert!(!HELP_TEXT.contains(internal), "{internal}");
        }
        assert!(!HELP_TEXT.ends_with('\n'));
    }

    #[test]
    fn status_and_stop_are_dev_channel_only() {
        assert_eq!(parse_args(&args(&["status"]), false), Command::Ui);
        assert_eq!(parse_args(&args(&["stop"]), false), Command::Ui);
        assert_eq!(
            parse_args(&args(&["status"]), true),
            Command::DevDaemon(DevDaemonAction::Status)
        );
        assert_eq!(
            parse_args(&args(&["stop", "--daemon"]), true),
            Command::DevDaemon(DevDaemonAction::Stop)
        );
        assert_eq!(parse_args(&args(&["x", "status"]), true), Command::Ui);
    }

    #[test]
    fn process_title_follows_the_channel() {
        assert_eq!(process_title(true), "deckhand-dev");
        assert_eq!(process_title(false), "deckhand");
    }

    #[test]
    fn version_line_names_the_crate_version() {
        assert_eq!(version_line(), format!("deckhand {}", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn foreign_daemons_are_refused() {
        let refused = "Refusing to control a daemon outside the isolated dev namespace";
        let ping = |home: Option<&str>, channel: Option<&str>| PingResult {
            ok: true,
            version: Some(48),
            home: home.map(str::to_owned),
            channel: channel.map(str::to_owned),
            ..PingResult::default()
        };
        let other = tempfile::tempdir().ok();
        let other_home = other
            .as_ref()
            .map(|dir| dir.path().display().to_string())
            .unwrap_or_default();
        for daemon in [
            ping(None, Some("dev")),
            ping(Some(&other_home), Some("dev")),
            ping(Some(&other_home), None),
        ] {
            assert_eq!(
                check_dev_daemon(&daemon).map_err(|error| error.to_string()),
                Err(refused.to_owned())
            );
        }
        let ours = paths::config_dir().display().to_string();
        assert!(check_dev_daemon(&ping(Some(&ours), Some("dev"))).is_ok());
        assert_eq!(
            check_dev_daemon(&ping(Some(&ours), Some("stable"))).map_err(|error| error.to_string()),
            Err(refused.to_owned())
        );
    }

    #[test]
    fn status_line_prints_undefined_for_missing_fields() {
        let daemon = PingResult {
            ok: true,
            version: Some(48),
            home: Some("/tmp/x".into()),
            channel: Some("dev".into()),
            ..PingResult::default()
        };
        assert_eq!(
            status_line(&daemon),
            "Isolated dev daemon running (protocol v48): /tmp/x"
        );
        let bare = PingResult {
            ok: true,
            ..PingResult::default()
        };
        assert_eq!(
            status_line(&bare),
            "Isolated dev daemon running (protocol vundefined): undefined"
        );
    }
}
