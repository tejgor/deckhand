# Choosing a session's model and effort: what is still open

**Status:** v1 built 2026-12-16 (protocol v69): `deckhand new --model/--effort`, a plan session's `model`/`effort`, and `deckhand models`. What users see is in `docs/features.md` (*Choosing the model*); how it works, the per-agent flags and the resume probes behind them, in `HANDOFF.md` (*Launch model and effort*). Open: the checks and follow-ups below.

## Not verified yet

- **Antigravity TUI resume.** Its fallback to the default on resume was seen headless only (`agy -p --conversation`); the interactive `agy --conversation <id>` Deckhand launches is assumed to behave the same. Check by launching it from the dev build on a base name with `--effort`, resuming, and reading the conversation's *Model Selection* note. (Claude and Codex were checked through Deckhand itself: see `HANDOFF.md`.)
- **Claude effort on resume.** From the docs only (`--effort` is session-scoped); the transcript doesn't record effort, so it was not observed.

## Later

- **The `n`/`N` form**: a model and effort row after the agent, fed by `deckhand models`' lists (left out to keep the form small).
- **Config defaults** (a default model per agent, or per role: orchestrators on one model, sub-sessions on another). Global-only or trust-gated if added: unlike `defaultAgent`, `deckhand new` and plans have no confirmation step, and a Pi `provider/id` can send a repository's code to another provider.
- **`deckhand do --model/--effort`** for the orchestrator itself; today it runs on Claude's default and only its plan's sessions take a model.
- **Showing the model in the sidebar details** (it is in `deckhand ls` and plan trees only).
- **`plan check` warnings** for a Pi or Antigravity model not in the agent's list (left out: `agy models` lists only levelled names, and asking it takes seconds over the network).

## Codex profiles

Shipped 2026-12-22 (`HANDOFF.md`, *Codex profiles*): Codex's instructions, tool and effort moved from the deprecated `-c` to a profile per session. Open:

- **Flags instead of files**, should Codex get dedicated ones for instructions, MCP servers and effort: then nothing needs writing to its home.
- **Dropping the `-c` fallback** once Codex older than 0.134.0 no longer matters. If Codex removes `-c` first, only a launch whose profile can't be written is affected.
