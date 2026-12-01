//! Deckhand opened in a plain folder (in no Git repository), in a real PTY: no Git tab, a new session runs in the
//! folder, the keys that need Git say why, and Settings has the folder's own column.

use std::fs;
use std::time::Duration;

use deckhand_e2e::fakes::install_sandbox_agents;
use deckhand_e2e::harness::{Sandbox, wait_for};
use deckhand_e2e::ui::spawn_launcher_env;

#[test]
fn a_plain_folder_opens_without_git_and_its_sessions_run_in_it() {
    let sandbox = Sandbox::new("plain-ui");
    let bin = install_sandbox_agents(&sandbox, "echo 'fake agent ready'");
    let folder = sandbox.root().join("scratch");
    fs::create_dir_all(&folder).expect("folder");
    let path = deckhand_e2e::daemon::path_with(&bin);
    let mut ui = spawn_launcher_env(&sandbox, &[], &folder, &[("PATH", path.as_str())]);
    ui.screen("DEV (isolated)");
    ui.screen("● ready");

    ui.press("n");
    ui.screen("Choose an agent");
    ui.press("\r");
    ui.screen("Workspace: this folder (not a Git repository)");
    ui.press("notes");
    ui.screen("Name: notes");
    ui.press("\r");
    ui.screen("fake agent ready");
    let frame = wait_for(
        || ui.screen_text(),
        |frame| frame.contains("p:Preview") && frame.contains("q quit"),
        Duration::from_secs(15),
    );
    assert!(!frame.contains("g:Git"), "no Git tab: {frame}");
    assert!(!frame.contains("W worktrees"), "no worktrees hint: {frame}");

    ui.press("W");
    ui.screen("This folder is not a Git repository, so there are no worktrees");

    ui.press("C");
    let settings = wait_for(
        || ui.screen_text(),
        |frame| frame.contains("Global") && frame.contains("This repo"),
        Duration::from_secs(15),
    );
    assert!(
        !settings.contains("not a Git repo"),
        "the folder has its own column: {settings}"
    );
}
