# Choosing a session's model and effort: what is still open

**Status:** v1 built 2026-12-16 (protocol v69): `deckhand new --model/--effort`, a plan session's `model`/`effort`, and `deckhand models`. What users see is in `docs/features.md` (*Choosing the model*); how it works, the per-agent flags and the resume probes behind them, in `HANDOFF.md` (*Launch model and effort*). Open: the checks and follow-ups below.

## Not verified yet

- **Antigravity TUI resume.** Its fallback to the default on resume was seen headless only (`agy -p --conversation`); the interactive `agy --conversation <id>` Deckhand launches is assumed to behave the same. Check by launching it from the dev build on a base name with `--effort`, resuming, and reading the conversation's *Model Selection* note. (Claude and Codex were checked through Deckhand itself: see `HANDOFF.md`.)
- **Codex fork model.** Not probed: Deckhand gives a Codex fork without a model its source's launch model, assuming `codex fork` starts on `config.toml`'s model as `resume` does.
- **Claude effort on resume.** From the docs only (`--effort` is session-scoped); the transcript doesn't record effort, so it was not observed.

## Later

- **The `n`/`N` form**: a model and effort row after the agent, fed by `deckhand models`' lists (left out to keep the form small).
- **Config defaults** (a default model per agent, or per role: orchestrators on one model, sub-sessions on another). Global-only or trust-gated if added: unlike `defaultAgent`, `deckhand new` and plans have no confirmation step, and a Pi `provider/id` can send a repository's code to another provider.
- **`deckhand do --model/--effort`** for the orchestrator itself; today it runs on Claude's default and only its plan's sessions take a model.
- **Codex effort**, if Codex gets a dedicated flag (today only a config key through `-c`; see *Codex's `-c` is deprecated* below).
- **Keeping an in-session switch for Codex**: pass the model of the rollout's last `turn_context` on resume instead of the launch model, so `/model` inside Codex survives a relaunch as it does for Claude and Pi.
- **Showing the model in the sidebar details** (it is in `deckhand ls` and plan trees only).
- **`plan check` warnings** for a Pi or Antigravity model not in the agent's list (left out: `agy models` lists only levelled names, and asking it takes seconds over the network).

## Codex's `-c` is deprecated

Codex 0.177.4's `--help` says: *`-c, --config <key=value>` Deprecated. Override a legacy configuration key. Prefer a dedicated flag or set the key in `config.toml`.* Its online docs (Config basics, checked 2026-12-16) don't call it deprecated yet: *"Prefer dedicated flags when they exist (for example, `--model`)"*, *"Use `-c` / `--config` when you need to override an arbitrary key."* It still works in 0.177.4.

This matters beyond effort: Deckhand passes Codex its short instructions (`developer_instructions`) and the `deckhand` MCP tool (`mcp_servers.deckhand`) with `-c` at every launch (see `docs/features.md`, *What agents are told*). What Codex offers instead, and why none fits yet:

- **Dedicated flags**: `-m`, `-s`, `-a`, `--search`, `--add-dir`, `--enable`/`--disable` (feature flags). None covers reasoning effort, `developer_instructions` or `mcp_servers.*`.
- **`--profile <name>`**: layers `$CODEX_HOME/<name>.config.toml` over `config.toml`. It takes a plain name only (a path is refused: *pass a plain name such as `work`*), so the file must live in the user's Codex home: Deckhand would be writing into an agent's own configuration, which it otherwise never does but for Antigravity's plugin. It appears to take one profile per launch, so a Deckhand profile would clash with a user's own. Per-session values (effort) would need a file per value.
- **A project's `.codex/config.toml`**: read only in trusted folders, from the project root down to the working folder; it would mean writing into the user's repositories.

**Plan**: keep `-c` while Codex accepts it, and watch its release notes for removal or for dedicated flags (`--effort`, instructions, MCP servers). If it is removed first, the fallback is a Deckhand-owned profile (`~/.codex/deckhand.config.toml` and `-p deckhand`), installed and removed as `deckhand plugin agy` does Antigravity's plugin, with `deckhand doctor` saying whether it is current. That needs its own design: the clash with a user's own `--profile`, what goes in it (per-session values can't), and the effort levels.
