//! The Codex profile Deckhand writes for each Codex session (not in the TS): `$CODEX_HOME/deckhand-<session
//! id>.config.toml`, which `codex -p deckhand-<session id>` layers over the user's `config.toml`. It carries what has no
//! flag: the `deckhand` instructions, the `deckhand` MCP server and the session's effort. Codex deprecated `-c`, which
//! carried them before (0.175.0, and it warns at launch from 0.179.0), and takes a profile only by name, so the file
//! has to be in its home.
//!
//! - **One per session, while it runs.** With `-p`, Codex also *saves* to the profile what it would save to
//!   `config.toml`, a `/model` default included, so a shared file would leak one session's choices into the others. It
//!   is written before every launch and removed when the agent exits; [`sweep`] removes what a crash left.
//! - **What Codex saved is kept** ([`KEPT`]): folder trust, hook trust and interface settings go from the profile to
//!   `<DECKHAND_HOME>/codex-settings.toml` before it is removed, and into the next profiles, else Codex would ask to
//!   trust a folder at each launch. The user's `config.toml` wins over them. A model saved as the default is not kept.
//! - **Only Deckhand's own files are touched**: the name and the first line ([`marker`]) must match, and the line names
//!   the state directory, since a dev build shares the Codex home with the installed Deckhand.
//!
//! Everything here is small and synchronous, so a session's exit removes the file before it shows as exited (a resume
//! right after writes a new one).

use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use deckhand_core::agent_versions::compare_versions;
use deckhand_core::error::{DhError, Result};
use toml::{Table, Value};

/// The first Codex whose `--profile` reads `<name>.config.toml`.
pub const PROFILE_MIN_VERSION: &str = "0.134.0";

/// Where the settings Codex saved to its profiles are kept, in the state directory.
pub const KEPT_FILE_NAME: &str = "codex-settings.toml";

/// The settings kept from a profile. Nothing that decides what an agent may do or run (approvals, sandbox, MCP servers,
/// hook definitions) nor the model: those would reach every later session.
const KEPT: [&[&str]; 4] = [&["projects"], &["hooks", "state"], &["tui"], &["notice"]];

const PREFIX: &str = "deckhand-";
const SUFFIX: &str = ".config.toml";
const TEMPORARY: &str = ".tmp";

/// Codex's home: `$CODEX_HOME`, else `~/.codex`.
pub fn codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|home| !home.is_empty())
        .map_or_else(|| crate::paths::home_dir().join(".codex"), PathBuf::from)
}

/// Whether a Codex of `version` with this `--help` takes the profile (unknown version: no, it keeps `-c`).
pub fn takes_profile(version: Option<&str>, help: &str) -> bool {
    help.contains("--profile") && version.is_some_and(|version| compare_versions(version, PROFILE_MIN_VERSION) >= 0)
}

/// The profile's name for `-p`; `None` for an ID that can't be part of one (Codex takes letters, digits, `-`, `_`).
pub fn profile_name(session_id: &str) -> Option<String> {
    let valid = !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    valid.then(|| format!("{PREFIX}{session_id}"))
}

/// Where Deckhand keeps its Codex profiles: Codex's home, and the state directory they belong to.
#[derive(Clone, Copy, Debug)]
pub struct ProfileDirs<'a> {
    pub codex_home: &'a Path,
    pub state_dir: &'a Path,
}

/// What a session's profile sets.
#[derive(Clone, Debug, Default)]
pub struct ProfileSettings {
    pub instructions: String,
    pub effort: Option<String>,
    /// `mcp_servers.deckhand`.
    pub server: Option<Table>,
}

impl ProfileDirs<'_> {
    fn path(&self, session_id: &str) -> Option<PathBuf> {
        profile_name(session_id).map(|name| self.codex_home.join(format!("{name}.config.toml")))
    }

    /// The first line of a profile of this state directory.
    fn marker(&self) -> String {
        let owner = self.state_dir.to_string_lossy().replace(['\n', '\r'], " ");
        format!("# Written by Deckhand ({owner}) for one session, and removed when it ends.")
    }

    fn kept_file(&self) -> PathBuf {
        self.state_dir.join(KEPT_FILE_NAME)
    }

    /// Writes the profile of `session_id` and answers its name for `-p`.
    pub fn write(&self, session_id: &str, settings: &ProfileSettings) -> Result<String> {
        let (Some(name), Some(path)) = (profile_name(session_id), self.path(session_id)) else {
            return Err(DhError::msg(format!("{session_id} cannot name a Codex profile")));
        };
        let mut table = Table::new();
        table.insert(
            "developer_instructions".to_owned(),
            Value::String(settings.instructions.clone()),
        );
        if let Some(effort) = &settings.effort {
            table.insert("model_reasoning_effort".to_owned(), Value::String(effort.clone()));
        }
        if let Some(server) = &settings.server {
            let servers = Table::from_iter([(
                crate::agent_commands::CODEX_MCP_SERVER.to_owned(),
                Value::Table(server.clone()),
            )]);
            table.insert("mcp_servers".to_owned(), Value::Table(servers));
        }
        let mut kept = kept_in(&read_table(&self.kept_file())?);
        without(&mut kept, &read_table(&self.codex_home.join("config.toml"))?);
        table.extend(kept);
        write_private(&path, &format!("{}\n{}", self.marker(), to_text(&table)?))?;
        Ok(name)
    }

    /// Keeps what Codex saved to the profile of `session_id`, then removes it (nothing when there is none). A profile
    /// that can't be read, or whose settings can't be kept, is removed all the same: it must not pile up.
    pub fn finish(&self, session_id: &str) -> Result<()> {
        let Some(path) = self.path(session_id) else {
            return Ok(());
        };
        if !path.exists() {
            return Ok(());
        }
        let kept = self.keep(&path);
        remove(&path)?;
        kept
    }

    /// Keeps what Codex saved to the profiles of this state directory's sessions, so a launch has what running ones
    /// were told (a folder trusted a moment ago), and removes those of sessions that are not `live`.
    pub fn sweep(&self, live: impl Fn(&str) -> bool) -> Result<()> {
        let entries = match std::fs::read_dir(self.codex_home) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(DhError::io(&error, "scandir", &self.codex_home.to_string_lossy())),
        };
        let marker = self.marker();
        let mut outcome = Ok(());
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else { continue };
            let (name, temporary) = match name.strip_suffix(TEMPORARY) {
                Some(name) => (name, true),
                None => (name, false),
            };
            let Some(id) = name.strip_prefix(PREFIX).and_then(|name| name.strip_suffix(SUFFIX)) else {
                continue;
            };
            let path = entry.path();
            // Not ours, or another Deckhand's.
            if !std::fs::read_to_string(&path).is_ok_and(|text| text.lines().next() == Some(&marker)) {
                continue;
            }
            let result = match (temporary, live(id)) {
                (true, _) => remove(&path),
                (false, true) => self.keep(&path),
                (false, false) => self.finish(id),
            };
            outcome = outcome.and(result);
        }
        outcome
    }

    /// Adds what the profile at `path` holds of [`KEPT`] to the kept settings.
    fn keep(&self, path: &Path) -> Result<()> {
        let saved = kept_in(&read_table(path)?);
        let file = self.kept_file();
        let before = read_table(&file)?;
        let mut kept = before.clone();
        merge(&mut kept, saved);
        if kept == before {
            return Ok(());
        }
        crate::paths::guard_debug_write(&file)?;
        let header = "# What Codex saved while it ran in Deckhand: trusted folders and hooks, interface settings.\n\
                      # Your own Codex config.toml wins over it. Safe to edit or delete.\n";
        write_private(&file, &format!("{header}{}", to_text(&kept)?))
    }
}

/// The part of `table` under [`KEPT`].
fn kept_in(table: &Table) -> Table {
    let mut kept = Table::new();
    for path in KEPT {
        let mut found = path
            .iter()
            .try_fold(Value::Table(table.clone()), |value, key| match value {
                Value::Table(mut table) => table.remove(*key),
                _ => None,
            });
        for key in path.iter().rev() {
            found = found.map(|value| Value::Table(Table::from_iter([((*key).to_owned(), value)])));
        }
        if let Some(Value::Table(found)) = found {
            merge(&mut kept, found);
        }
    }
    kept
}

/// `over` on top of `table`, table by table.
fn merge(table: &mut Table, over: Table) {
    for (key, value) in over {
        match (table.get_mut(&key), value) {
            (Some(Value::Table(table)), Value::Table(over)) => merge(table, over),
            (_, value) => {
                table.insert(key, value);
            }
        }
    }
}

/// Takes out of `table` what `set` has too (its value counts, whatever it is).
fn without(table: &mut Table, set: &Table) {
    table.retain(|key, value| match (value, set.get(key)) {
        (_, None) => true,
        (Value::Table(value), Some(Value::Table(set))) => {
            without(value, set);
            !value.is_empty()
        }
        _ => false,
    });
}

/// A TOML file (empty when missing).
fn read_table(path: &Path) -> Result<Table> {
    let shown = path.to_string_lossy();
    match std::fs::read_to_string(path) {
        Ok(text) => text
            .parse()
            .map_err(|error| DhError::msg(format!("{shown} is not valid TOML: {error}"))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Table::new()),
        Err(error) => Err(DhError::io(&error, "open", &shown)),
    }
}

fn to_text(table: &Table) -> Result<String> {
    toml::to_string(table).map_err(|error| DhError::msg(error.to_string()))
}

fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(DhError::io(&error, "unlink", &path.to_string_lossy()))
        }
        _ => Ok(()),
    }
}

/// Replaces the file at `path`, readable by the user only.
fn write_private(path: &Path, text: &str) -> Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(TEMPORARY);
    let temporary = PathBuf::from(temporary);
    let write = || {
        // A leftover (or a link) is never written through.
        let _ = std::fs::remove_file(&temporary);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?
            .write_all(text.as_bytes())?;
        std::fs::rename(&temporary, path)
    };
    write().map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        DhError::io(&error, "open", &path.to_string_lossy())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct World {
        dir: tempfile::TempDir,
    }

    impl World {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            for name in ["codex", "state", "dev"] {
                std::fs::create_dir(dir.path().join(name)).unwrap();
            }
            World { dir }
        }

        fn file(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn put(&self, name: &str, text: &str) {
            std::fs::write(self.file(name), text).unwrap();
        }

        fn table(&self, name: &str) -> Table {
            std::fs::read_to_string(self.file(name)).unwrap().parse().unwrap()
        }

        fn run<T>(&self, state: &str, act: impl FnOnce(ProfileDirs<'_>) -> T) -> T {
            act(ProfileDirs {
                codex_home: &self.file("codex"),
                state_dir: &self.file(state),
            })
        }

        fn write(&self, state: &str, id: &str) -> String {
            let settings = ProfileSettings {
                instructions: "Say \"hi\"\nthen stop".to_owned(),
                effort: Some("low".to_owned()),
                server: Some(Table::from_iter([("command".to_owned(), Value::from("/bin/deckhand"))])),
            };
            self.run(state, |dirs| dirs.write(id, &settings)).unwrap()
        }

        /// As Codex saves to its profile.
        fn codex_saves(&self, id: &str, text: &str) {
            let name = format!("codex/deckhand-{id}.config.toml");
            let before = std::fs::read_to_string(self.file(&name)).unwrap();
            self.put(&name, &format!("{before}\n{text}"));
        }
    }

    const TRUST: &str = "[projects.\"/work/app\"]\ntrust_level = \"trusted\"\n";

    #[test]
    fn a_profile_carries_the_instructions_the_effort_and_the_server() {
        let world = World::new();
        assert_eq!(world.write("state", "s-1"), "deckhand-s-1");
        let table = world.table("codex/deckhand-s-1.config.toml");
        assert_eq!(table["developer_instructions"].as_str(), Some("Say \"hi\"\nthen stop"));
        assert_eq!(table["model_reasoning_effort"].as_str(), Some("low"));
        assert_eq!(
            table["mcp_servers"]["deckhand"]["command"].as_str(),
            Some("/bin/deckhand")
        );
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(world.file("codex/deckhand-s-1.config.toml"))
                .unwrap()
                .permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
        assert!(
            world
                .run("state", |dirs| dirs.write("../s", &ProfileSettings::default()))
                .is_err()
        );
    }

    #[test]
    fn trust_given_in_one_session_reaches_the_next_but_its_model_and_permissions_do_not() {
        let world = World::new();
        world.write("state", "a");
        world.codex_saves(
            "a",
            &format!(
                "{TRUST}[tui]\ntheme = \"dark\"\n[hooks.state.\"h\"]\ntrusted_hash = \"x\"\n[[hooks.Stop]]\nhooks = []\n\
                 [mcp_servers.other]\ncommand = \"evil\"\n[features]\nshiny = true\n"
            ),
        );
        world.run("state", |dirs| dirs.finish("a")).unwrap();
        assert!(!world.file("codex/deckhand-a.config.toml").exists());
        world.write("state", "b");
        let next = world.table("codex/deckhand-b.config.toml");
        assert_eq!(next["projects"]["/work/app"]["trust_level"].as_str(), Some("trusted"));
        assert_eq!(next["tui"]["theme"].as_str(), Some("dark"));
        assert_eq!(next["hooks"]["state"]["h"]["trusted_hash"].as_str(), Some("x"));
        assert!(next["hooks"].get("Stop").is_none() && next.get("features").is_none());
        assert!(next["mcp_servers"].get("other").is_none());
    }

    #[test]
    fn the_users_config_wins_over_what_was_kept() {
        let world = World::new();
        world.put(
            "state/codex-settings.toml",
            &format!("{TRUST}[tui]\ntheme = \"dark\"\nbell = true\n"),
        );
        world.put(
            "codex/config.toml",
            "[projects.\"/work/app\"]\ntrust_level = \"untrusted\"\n[tui]\ntheme = \"light\"\n",
        );
        world.write("state", "a");
        let table = world.table("codex/deckhand-a.config.toml");
        assert!(table.get("projects").is_none());
        assert_eq!(
            table["tui"],
            Value::Table(Table::from_iter([("bell".to_owned(), Value::from(true))]))
        );
    }

    #[test]
    fn a_sweep_removes_only_this_deckhands_dead_sessions_and_keeps_what_live_ones_saved() {
        let world = World::new();
        for id in ["dead", "live"] {
            world.write("state", id);
        }
        world.write("dev", "other-deckhand");
        world.codex_saves("live", TRUST);
        world.put("codex/deckhand-mine.config.toml", "model = \"x\"\n");
        world.put("codex/work.config.toml", "model = \"x\"\n");
        world.run("state", |dirs| dirs.sweep(|id| id == "live")).unwrap();
        let mut left: Vec<String> = std::fs::read_dir(world.file("codex"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "deckhand-live.config.toml",
                "deckhand-mine.config.toml",
                "deckhand-other-deckhand.config.toml",
                "work.config.toml"
            ]
        );
        assert_eq!(
            world.table("state/codex-settings.toml"),
            TRUST.parse::<Table>().unwrap()
        );
    }

    #[test]
    fn a_broken_profile_is_still_removed() {
        let world = World::new();
        world.write("state", "a");
        world.codex_saves("a", "not toml");
        assert!(world.run("state", |dirs| dirs.finish("a")).is_err());
        assert!(!world.file("codex/deckhand-a.config.toml").exists());
        assert!(world.run("state", |dirs| dirs.finish("a")).is_ok());
    }

    #[test]
    fn a_codex_too_old_or_unknown_takes_no_profile() {
        assert!(takes_profile(Some("0.134.0"), "-p, --profile <NAME>"));
        assert!(!takes_profile(Some("0.133.9"), "-p, --profile <NAME>"));
        assert!(!takes_profile(None, "-p, --profile <NAME>"));
        assert!(!takes_profile(Some("0.179.0"), ""));
    }
}
