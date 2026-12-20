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

/// A Deckhand opened in `alpha` of a fresh sandbox, with `beta` beside it, neither with a session.
fn opened_in_alpha(sandbox: &Sandbox, env: &[(&str, &str)]) -> (Ui, std::path::PathBuf) {
    let bin = install_sandbox_agents(sandbox, "echo \"agent in $(basename \"$PWD\")\"");
    let root = sandbox.root().canonicalize().expect("sandbox root");
    repository(&root.join("alpha"));
    repository(&root.join("beta"));
    let path = deckhand_e2e::daemon::path_with(&bin);
    let mut vars = vec![("PATH", path.as_str())];
    vars.extend_from_slice(env);
    let ui = spawn_launcher_env(sandbox, &[], &root.join("alpha"), &vars);
    ui.screen("● ready");
    (ui, root)
}

/// The project Deckhand is open in, as the header's second row says.
fn open_in(ui: &Ui, name: &str, shown: &[&str]) {
    wait_for(
        || ui.screen_text(),
        |frame| {
            shown.iter().all(|text| frame.contains(text))
                && frame
                    .lines()
                    .nth(1)
                    .is_some_and(|line| line.ends_with(&format!("/{name}")))
        },
        Duration::from_secs(20),
    );
}

#[test]
fn a_session_starts_in_a_folder_found_by_name_and_in_a_new_one() {
    let sandbox = Sandbox::new("folders-ui");
    let identity = [
        ("GIT_AUTHOR_NAME", "Test"),
        ("GIT_AUTHOR_EMAIL", "test@example.com"),
        ("GIT_COMMITTER_NAME", "Test"),
        ("GIT_COMMITTER_EMAIL", "test@example.com"),
    ];
    let (mut ui, root) = opened_in_alpha(&sandbox, &identity);

    // beta has no session, so it is not a project on the list yet: a suggests it, and opens it on the form.
    ui.press("L");
    ui.screen("All projects");
    ui.press("a");
    frame(&ui, &["Open a folder", "› beta", "Opens this repository"], &[]);
    ui.press("bet");
    frame(&ui, &["› beta", "+ bet"], &[]);
    ui.press("\r");
    open_in(&ui, "beta", &["Choose an agent"]);
    ui.press("\x1b");
    frame(&ui, &["q quit"], &["Choose an agent"]);

    // A new folder beside it, with its repository and first commit: a session in a new worktree can start at once.
    ui.press("L");
    ui.screen("All projects");
    ui.press("a");
    ui.screen("Open a folder");
    ui.press("gamma");
    frame(
        &ui,
        &[
            "› + gamma",
            "Makes this folder with a Git repository",
            "enter twice make it",
        ],
        &[],
    );
    let gamma = root.join("gamma");
    ui.press("\r");
    ui.screen("enter again makes the folder");
    assert!(!gamma.exists(), "asked, not made");
    ui.press("\r");
    open_in(&ui, "gamma", &["Choose an agent"]);
    assert_eq!(git(&gamma, &["log", "--format=%s"]).trim(), "Initial commit");
    ui.press("\r");
    ui.screen("Workspace:");
    ui.press("hello");
    ui.screen("Name: hello");
    for _ in 0..3 {
        if ui.screen_text().contains("Workspace: new worktree") {
            break;
        }
        ui.press("\t");
        ui.screen("Workspace:");
    }
    frame(&ui, &["Workspace: new worktree"], &[]);
    ui.press("\r");
    frame(&ui, &["agent in hello", "q quit"], &[]);
}

#[test]
fn without_a_git_identity_the_new_folder_is_kept_and_the_missing_commit_said() {
    let sandbox = Sandbox::new("folders-identity-ui");
    // Git may otherwise make an email up from the machine's host name.
    let no_guess = [
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "user.useConfigOnly"),
        ("GIT_CONFIG_VALUE_0", "true"),
    ];
    let (mut ui, root) = opened_in_alpha(&sandbox, &no_guess);
    let delta = root.join("delta");
    ui.press("L");
    ui.screen("All projects");
    ui.press("a");
    ui.screen("Open a folder");
    ui.press(&p(&delta));
    frame(&ui, &["Makes this folder with a Git repository"], &[]);
    ui.press("\r");
    ui.screen("enter again makes the folder");
    ui.press("\r");
    frame(
        &ui,
        &["Made delta, but Git made no first commit", "enter open"],
        &["Choose an agent"],
    );
    assert!(delta.join(".git").is_dir(), "what was made stays");
    ui.press("\r");
    open_in(&ui, "delta", &["Choose an agent"]);
}
