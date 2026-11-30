# Orchestrator, stacked sub-sessions and sidebar depth

**Status:** built: part 1 (stacked sub-sessions, protocol v58), part 2 (sidebar depth), part 3 (the orchestrator, protocol v59) and 3b (one orchestrator per idea, protocol v61, on the work-items model of `work-items.md`); *3b as built* below says how and where it differs. What parts 1 and 2 do is in `docs/features.md` (*Stacked sub-sessions*, *Merging and done*); what is below for them is the design record. Three parts that build on each other: sub-sessions that branch from and merge into their parent (1), a sidebar that shows how deep they nest (2), and an orchestrator that turns a described problem into a tree of sessions (3). 1 and 2 are useful without 3.

## Why

Today, to have Deckhand split work into sessions you start a session, wait for the agent, then ask it, and its guide says to take Deckhand actions only when asked. What is wanted instead: describe a problem once, have it split into sessions and sub-sessions with complete briefs, then do the actual work inside those sessions. The orchestrator is a **planner and dispatcher, not a supervisor**: it never waits on or watches its sessions, so it stays small. Since 2026-11-18 each plan session is told to message its parent once it has finished (a top-level entry the orchestrator), so a short update does flow back, by message. Supervising (waiting on children, reading results, sending follow-ups) stays in `deckhand-cli.md`, *Later: orchestration*, and is not needed here.

For a tree of sessions to mean anything in Git, a parent has to be where its children's work comes together. That is part 1.

## 1. Stacked sub-sessions

### Today

Before stacking, a sub-session's parent was organisational only. A sub-session in a new worktree branched from `worktree.branchFrom` (by default the launch checkout's HEAD — which, as a sub-session is created from its parent's directory, was already the parent's branch; `default` and `origin` were not), and `m` merges every worktree into the launch checkout's branch (`docs/features.md`, *Merging and done*). Two sub-sessions of **Auth rework** are siblings of it in Git and each merges straight into main.

### The model

- **Each worktree records its target**, the branch it integrates into, when it is created. This is a new field, separate from `mergeTargetBranch`, which records where a merge went.
- **Stacked by default, everywhere** (`N`, `deckhand new`, the orchestrator), so sub-sessions behave the same however they are made:
  - parent has its own worktree branch: the child starts from the parent's branch and targets it;
  - parent in the main checkout or without a worktree: the parent's branch is the launch branch, so stacked and flat are the same thing;
  - child in the parent's worktree (`same`): nothing to merge; it commits on the parent's branch, as today.
- **Switchable** in the create form (as the base is today), in the orchestrator's plan, and in the merge dialog (a key on `Into <branch>` toggles between the parent's branch and the launch branch).
- **Any depth.** Merging works the same at every level; the rules below keep deep stacks readable.
- **Parents are usually containers** (they integrate and test their children) **but may write code.**

### One hop at a time

Every message about a session concerns its own target and its direct children. Deeper descendants are folded into the child they sit under.

- **The path, with the hop marked.** `Into` shows the chain, the hop being merged underlined:
  ```
  Into  auth-rework  →  main
        ‾‾‾‾‾‾‾‾‾‾‾
  ```
- **Integration state before the dialog.** A parent's row shows `2/3 in`, how many of its direct children have merged into it, so the dialog tells you nothing new.
- **Consequences, not warnings.** Merging a parent whose children are not all in says what happens to them, and blocks nothing:
  ```
  Not in this branch yet:
    Login UI (+2 under it)   → will merge into main directly afterwards
  ```
- **Quiet retargeting.** When a target is merged or deleted, its children move to the next target up (as stacked pull requests are retargeted). The session's details say `→ into main (was auth-rework)`; no dialog.
- **Merged means in its target.** A child shows `✓` once its tip is in its target branch; whether its commits reached main is the parent's `✓`. Merged detection (today: tip in the default branch, see *Merging and done*) checks the target instead, falling back to any target further up.
- **Tasks tick at the target.** Merging a child into its parent ticks the child's task; the parent's task tracks shipping.

### Merging into a parent's branch

The parent's branch is checked out in the parent's worktree, so the merge runs there, possibly under a running agent.

- Refused while the parent's agent is working, saying so.
- While it is idle, the existing warning about uncommitted files the merge would touch applies.
- Children start from the parent's committed tip: its uncommitted changes are not in them (the caveat forks into new worktrees already have).

### Elsewhere

- Cleanup and pull requests compare against the session's base already. A stacked child's PR (`i` → `c`) targets its parent's branch, giving stacked PRs on GitHub.
- Handoffs and merge commit messages already name sub-sessions by their path.

## 2. Sidebar depth (built 2026-11-13)

Grandchildren used to render at their parent's level: each level stepped two columns, and a parent's `▾` took those two columns. Each row's indent now counts its listed ancestors' `▾` and `↳`/`⑂` (`tree_indent` in `crates/core/src/sidebar_model.rs`), with no four-level cap; on a narrow row deeper levels fall back to the old two columns a level so the title keeps its minimum. Behaviour is in `docs/features.md`, *Sessions and sub-sessions*. Still open: thin `│` guides instead of blank indentation, if deep trees get hard to scan.

## 3. The orchestrator

### How it is used

1. Open the repository's orchestrator (a key in the TUI, or `deckhand do "<problem>"`) and describe the problem.
2. It reads the code enough to split it well, using its own subagent for broad exploration so file contents do not stay in its context.
3. It proposes a tree, for example:
   ```
   ◇ Auth rework                    new worktree from main
     ├ Token storage                stacked · claude
     └ Login UI                     stacked · claude
   ◇ Migration script               no worktree · codex
   ☐ Backlog: remove legacy endpoint (after Auth rework merges)
   ```
   You revise it in conversation.
4. On your go, it creates the tree in one call. Each session gets a complete brief as its first message; work that must wait goes to the backlog as a task.
5. It is done. You work in the sessions.

### Stateless by design

It never relies on remembering what it made. Asked to "add a sub-session to the auth work for the tests", it reads `deckhand ls` and `deckhand task list`. Clearing its context loses nothing, so one long-lived orchestrator per repository stays small.

### What it needs

- **A role.** A session marked as the orchestrator, top-level, without a worktree, with its own guide: plan and dispatch, do not implement; write each brief so it stands alone; read state from Deckhand, not memory; propose before creating.
- **Building trees: `deckhand new --parent <id>`.** Today a command run in a session can only make the caller's own sub-sessions or a top-level one (`docs/features.md`, *The caller*). The orchestrator must put **Token storage** under **Auth rework**. Record who started a session (`spawnedBy`) separately from its parent; `--parent`, `kill` and `remove` are allowed on sessions the caller started and their descendants.
- **Placement.** Its sessions are real top-level sessions (with a small *from orchestrator* marker), not its sub-sessions, so it does not become the parent of everything.
- **`deckhand plan apply <json>`.** Validates the whole tree (parents, worktree modes, targets, agents, tasks) before creating anything, then creates it, instead of a run of `new` calls that can fail halfway. The natural place for a confirmation in the TUI too.

## 3b. The orchestrator, reworked: one per idea (designed 2026-11-14, built)

What is built (one long-lived orchestrator per repository, its sessions top-level) turned out wrong in use: the natural unit is **an idea**, which begins (you describe it), is refined (the tree), and ends (the plan is applied), and a per-repository conversation makes you clear it by hand between ideas. The rework builds on the work-items redesign (`work-items.md`) and comes after it.

- **One orchestrator per idea.** `O` asks "What do you want to do?" in a one-line prompt and starts a fresh orchestrator, `◎ <idea>`, with that as its first message; `deckhand do "<idea>"` does the same. Several can be open at once, each with a clean context. The one-per-repository rule and delivering to a running orchestrator go.
- **The orchestrator is on the idea's line** (`work-items.md`): the idea is a line, the plan adds lines under it; lines that can start now get sessions, the rest are parked lines under the idea, waiting (their notes say what for). Parked work is no longer a backlog task.
- **Its sessions are its children.** The plan's top-level entries become sub-sessions of the orchestrator (no worktree of its own, so they are flat and merge into the launch checkout; stacking below them is as built). The sidebar tree and the list line up; in sections by state, its children sit in their state sections under the parent line naming the idea. The parent tree is the permission rule (an orchestrator acts on its own tree); `spawnedBySessionId` stays only as a record, for a plan that adds work under an existing session outside its tree. The `◎ started by` details line goes: the parent line says it.
- **It stays alive** after applying (one per idea, so nothing piles up into one conversation); `s` resumes an exited one to extend its idea, and a plan from it joins its tree.
- **Briefs.** When it applies a plan, what was agreed (the problem, approach, decisions, what was ruled out) becomes the idea's line's brief, and each session's brief is kept as its line's brief (`work-items.md`, *Briefs*), apart from the notes.
- **Done.** The idea ticks when every line under it is ticked; it can be reopened.
- **Unchanged:** `plan check` / `plan apply`, the confirmation and auto-detach, stacking, the merge dialog, the Orchestrator section.

### 3b as built (protocol v61)

- **`O`** opens a one-line prompt in the footer, `What do you want to do? <idea>▏ • enter start • esc cancel` (a new mode, `enter-idea`, `crates/ui/src/app/modes/idea.rs`, after the search's footer pattern). `enter` sends `open-orchestrator {cwd, prompt}`; the new orchestrator is selected and the status line says `◎ <idea> is starting · enter attaches once it runs` (as `n` leaves a new session: no automatic attach). A pasted line break is a space; an enter read with the typing still submits. A failed start keeps the text for the next `O`.
- **`open-orchestrator`** always starts a new one (`prompt` required: `Say what you want to do: …`). Its title is `deckhand_core::plan::idea_title`: the first line with text, controls dropped, spaces collapsed, past 64 characters cut at a word (when that keeps half) and ended with `…`; numbered ` 2`, ` 3`… (`numbered_title`) while an active session of the repository has it. The idea is its first message; then `ensure_session_line` makes its line: top-level, the same title, the orchestrator on it. The answer is `OrchestratorResult {session, lineId}` (`started` and `delivered` are gone). `deckhand do` prints `Started an orchestrator <id> for your idea: ◎ <idea>.` Gone with delivering: `Daemon::deliver_prompt`, `SUBMIT_AFTER_PASTE`, `running_orchestrator`, and the one-per-repository refusals of `create` and `restart`.
- **Plans** (`crates/core/src/plan.rs`, `crates/daemon/src/plans.rs`): `PlanContext::orchestrator` is the caller when it is an orchestrator (any other caller checks as by hand). Its plan's entries without a parent stay parentless in the validated plan; `create_plan` puts them under the orchestrator (flat, as `stack_target` decides for a main-checkout parent), so `ensure_session_line` puts their lines under the idea's line. Name clashes are checked on `<idea> / <title>`. Tasks become lines under the idea's line (`add` with `parent`), their details their notes. The plan's optional `brief` (at most `MAX_NOTES_CHARS`, 50 000; a problem in a plan without an orchestrator) is written first, as the idea's line's brief from `◎ <idea>`; a later plan's replaces it. The idea's line is made if the orchestrator has none (an older orchestrator, or its line removed). A plan of only a brief is valid. `Plan` gained `brief`; `PlanSummary` gained `idea` and `brief`. `plan check` prints `Under ◎ <idea>:` first, `☐ Parked: …` for tasks and `✎ The idea's brief (N lines)`; the confirmation says `A plan for ◎ <idea>: …`, heads the tasks *Parked under the idea* and shows the brief's first four lines.
- **Permissions** (`Daemon::descendants_of`, replacing `started_by`): `--parent`, `kill` and `remove` from a session act on the sessions under it by parent links, at any depth. `spawnedBySessionId` is still recorded, a record only: a session a command started `--top-level`, or a plan put under a session outside the caller's tree, is outside it. The agents' guide says *under one below you* / *end a session below you*.
- **Sidebar**: the `◎ started by` details line is gone; a sub-session's parent line names an orchestrator `↳ sub-session of ◎ <idea> · <state>`, and in sections by state the line naming the parent is `◎ <idea> ┄┄┄`. The Orchestrator section already listed every running orchestrator.
- **Lifecycle**: nothing ends an orchestrator after a plan; `s` resumes one whatever else runs. The idea ticks by the list's roll-up (`auto=lines`) when every line under it is ticked, and reopens with one of them (tested through the daemon and `deckhand task done`).
- **Guide** (`crates/core/src/orchestrator_guide.rs`, 3 600-byte budget kept): one idea per conversation (press `O` for an unrelated one), `null` parent = its own sub-session (flat), tasks parked under the idea's line, the plan's `brief`, and reading `deckhand ls` / `deckhand task list` (its sub-sessions, its idea's line and the lines under it) to extend the idea later.

## Decided (2026-11-13)

- **Briefs are sent.** Each session starts on its brief at once: that is the orchestrator's initial push. The further work after it is what you do in the sessions.
- **Start what can run in parallel now; park the rest** as backlog tasks. Starting a session from a task links them, so merging ticks it.
- **Claude only** for the orchestrator at first. Codex would need the `deckhand mcp` path, since its sandbox keeps the CLI from the daemon.
- **Confirmation in Deckhand, to start with.** The plan is discussed and revised in chat; `plan apply` then opens a confirmation in Deckhand (the tree, what will be created, validation errors; `enter` creates, `x` twice cancels, `esc` puts it aside; since protocol 65 `plan apply` returns at once and the orchestrator hears the answer as a message), so no plan launches sessions without a keypress even though `deckhand` commands are pre-allowed. No editing in that dialog. **Since protocol 67 the dialog is a setting** (`plan_confirmation`: off by default, `large` or `always`): the extra keypress was friction, since the orchestrator already asks in chat, and the guide now says never to apply a plan the user has not agreed to there. `plan apply` then creates the plan in the request and prints what was created.

## Open questions

1. **The task system, later.** Parking work an orchestrator splits off puts more structure into the backlog than it holds today: dependencies ("after Auth rework merges"), where it belongs in a tree (a future sub-session of a given parent, stacked on its branch), and which plan it came from. Today a task is a flat checklist item with details. Revisit the task model before or alongside the orchestrator; until then a parked task carries this in its details as text.
2. **`enter` to start in the New orchestrator dialog.** `ctrl+s` starts it today, because the idea field is multi-line and `enter` is a new line (as in the Tasks board's note editor). Considered: `enter` starts, `shift+enter` / `ctrl+j` for a new line, as in an agent's prompt. Kept `ctrl+s` for now (2026-11-15).

## Build order

1. ~~Sidebar depth (part 2)~~ built.
2. ~~Stacked sub-sessions (part 1)~~ built (protocol v58). Left out: undoing a retarget when a merge is unmarked; a deeper "working" guard (a session waiting on input does not count as working).
3. ~~`--parent`, `spawnedBy` and `plan apply`~~ built.
4. ~~The orchestrator role, entry points and guide~~ built (`O`, `deckhand do`). Not yet checked against the real `claude`: that the `Bash(deckhand:*)` rule lets the orchestrator run `deckhand plan apply - <<'EOF'` without a permission prompt.
5. ~~3b, one orchestrator per idea~~ built (protocol v61).
