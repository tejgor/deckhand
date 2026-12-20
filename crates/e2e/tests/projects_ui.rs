//! All projects (`L`) in a real PTY: a Deckhand opened in one repository lists the projects, shows every session (`*`),
//! attaches to another project's and comes back, then goes on in that project and returns.

use std::path::Path;
use std::time::Duration;

use deckhand_e2e::daemon::{create, id_of, p, running};
use deckhand_e2e::fakes::install_sandbox_agents;
use deckhand_e2e::harness::{Sandbox, git, wait_for};
use deckhand_e2e::ui::{Ui, spawn_launcher_env};
use serde_json::json;

fn repository(path: &Path) {
    std::fs::create_dir_all(path).expect("repository folder");
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["config", "user.name", "Test"]);
    git(path, &["config", "user.email", "test@example.com"]);
    git(path, &["commit", "-q", "--allow-empty", "-m", "first"]);
}

/// Waits for a frame with all of `shown` and none of `absent`.
fn frame(ui: &Ui, shown: &[&str], absent: &[&str]) -> String {
    wait_for(
        || ui.screen_text(),
        |frame| shown.iter().all(|text| frame.contains(text)) && !absent.iter().any(|text| frame.contains(text)),
        Duration::from_secs(20),
    )
}

#[test]
fn another_projects_session_is_listed_previewed_attached_and_its_project_opened() {
    let sandbox = Sandbox::new("projects-ui");
    let bin = install_sandbox_agents(&sandbox, "echo \"agent in $(basename \"$PWD\")\"");
    let root = sandbox.root().canonicalize().expect("sandbox root");
    let (alpha, beta) = (root.join("alpha"), root.join("beta"));
    repository(&alpha);
    repository(&beta);
    let path = deckhand_e2e::daemon::path_with(&bin);
    let mut ui = spawn_launcher_env(&sandbox, &[], &alpha, &[("PATH", path.as_str())]);
    ui.screen("● ready");
    let socket = sandbox.dev_home().join("daemon.sock");
    for (folder, title) in [(&alpha, "first-job"), (&beta, "second-job")] {
        let created = create(&socket, &p(folder), title, "none", json!({}));
        running(&socket, &id_of(&created));
    }
    // The sidebar is this repository's alone.
    frame(&ui, &["first-job", "agent in alpha"], &["second-job"]);

    // Only the projects, on this one, with its sessions beside them.
    ui.press("L");
    frame(
        &ui,
        &[
            "All projects",
            "▸ alpha · here",
            "▸ beta",
            "first-job",
            "enter open project",
        ],
        &["second-job", "▾"],
    );
    ui.press("j");
    frame(&ui, &["second-job", "enter opens this project"], &["first-job"]);

    // * lists every project's sessions; one is previewed, attached to, and shown again on the way back.
    ui.press("*");
    frame(&ui, &["▾ alpha · here", "▾ beta", "first-job", "second-job"], &[]);
    ui.press("j");
    frame(&ui, &["beta · second-job", "agent in beta", "enter attach"], &[]);
    ui.press("\r");
    frame(&ui, &["agent in beta", "second-job"], &["All projects"]);
    ui.press("\x1d");
    frame(&ui, &["All projects", "beta · second-job", "first-job"], &[]);

    // A session started meanwhile in another project appears by itself.
    let created = create(&socket, &p(&beta), "third-job", "none", json!({}));
    running(&socket, &id_of(&created));
    frame(&ui, &["third-job"], &[]);

    // Back to the projects alone; enter goes on in beta: its sidebar, not alpha's.
    ui.press("*");
    frame(
        &ui,
        &["▸ alpha · here", "▸ beta", "enter opens this project"],
        &["first-job"],
    );
    ui.press("\r");
    let opened = frame(
        &ui,
        &["q quit", "second-job", "third-job", "agent in beta"],
        &["first-job", "All projects"],
    );
    assert!(
        opened.lines().nth(1).is_some_and(|line| line.ends_with("/beta")),
        "{opened}"
    );

    // And back, found by its name.
    ui.press("L");
    frame(&ui, &["▸ alpha", "▸ beta · here"], &[]);
    ui.press("/");
    ui.screen("search: ▏");
    ui.press("alpha");
    frame(&ui, &["▸ alpha", "first-job"], &["▸ beta"]);
    ui.press("\r");
    frame(&ui, &["enter open project", "esc clear search"], &[]);
    ui.press("\r");
    let back = frame(
        &ui,
        &["q quit", "first-job", "agent in alpha"],
        &["second-job", "All projects"],
    );
    assert!(
        back.lines().nth(1).is_some_and(|line| line.ends_with("/alpha")),
        "{back}"
    );
}
