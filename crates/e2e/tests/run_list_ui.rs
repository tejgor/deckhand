//! The run list (r) in a real PTY, driving the isolated dev launcher.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use deckhand_e2e::harness::{Sandbox, launcher, wait_for};
use deckhand_e2e::ui::{Ui, UiOptions};

/// A stand-in agent (never a real one): stays alive and prints a marker. Installs claude, pi and codex in `dir`.
fn install_fake_agents(dir: &Path) {
    fs::create_dir_all(dir).expect("agent bin dir");
    let script = "#!/bin/sh\n\
        for arg in \"$@\"; do\n\
        \tcase \"$arg\" in\n\
        \t--help) echo 'PROMPT --settings --no-daemon resume'; exit 0;;\n\
        \t--version) echo '1.0.0'; exit 0;;\n\
        \tesac\n\
        done\n\
        echo 'fake agent ready'\n\
        exec sleep 100000\n";
    for agent in ["claude", "pi", "codex"] {
        let file = dir.join(agent);
        fs::write(&file, script).expect("write agent");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("chmod agent");
    }
}

fn path_with(bin: &Path) -> String {
    let existing = std::env::var("PATH").unwrap_or_default();
    format!("{}:{existing}", bin.display())
}

// ported from tests/runListUi.test.ts. Not in the TS: the run list holds only actions; the running one's output
// shows under it, and x twice on its row stops it.
#[test]
fn r_runs_an_action_shows_its_output_under_the_list_and_x_stops_it() {
    let sandbox = Sandbox::new("ui");
    let home = sandbox.dev_home();
    let bin = home.join("bin");
    install_fake_agents(&bin);
    fs::write(
        home.join("config.json"),
        r#"{"defaults":{"actions":{"slow":"echo slow-started; sleep 60"}}}"#,
    )
    .expect("config");
    let path = path_with(&bin);
    let launcher_script = launcher().display().to_string();
    let mut ui = Ui::spawn(
        &sandbox,
        UiOptions {
            program: Path::new("/bin/sh"),
            args: &[launcher_script.as_str(), "--sandbox"],
            cwd: &home,
            env: &[("PATH", &path)],
            dev: true,
        },
    );
    ui.screen("DEV (isolated)");
    ui.screen("● ready");
    ui.press("n");
    ui.screen("Choose an agent");
    ui.press("\r");
    ui.screen("Workspace: new worktree");
    ui.press("runs");
    ui.screen("Name: runs");
    ui.press("\r");
    ui.screen("fake agent ready");
    ui.press("r");
    ui.screen("❯ slow");
    ui.screen("enter run • esc close");
    ui.press("\r");
    // Its output under the list, live (not the command line, which starts with `$`).
    ui.screen("│ slow-started");
    // Starting it holds the UI busy (keys are dropped then): wait for the list's idle hint for the running action.
    wait_for(
        || ui.screen_text(),
        |frame| frame.contains("x stop") && !frame.contains("Working…"),
        Duration::from_secs(30),
    );
    ui.press("x");
    ui.screen("x again stops slow");
    ui.press("x");
    ui.screen("Stopped slow");
}
