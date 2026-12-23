# Changelog

Notable changes to Deckhand, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Changes before 3.3.0 are in the git log and the [GitHub releases](https://github.com/tejgor/deckhand/releases).

## [Unreleased]

### Added

- **All projects** (`L`): a list of your projects, whichever folder you opened Deckhand in, with what needs you first. `enter` goes on in one without quitting: its sidebar, tasks, notes and worktrees. `c` shows a project's sessions in the list and `*` every project's at once, to preview one, attach to it and come back; `!` goes to the next one that needs you in any project, `f` adds exited and archived ones and `/` searches. Needs a daemon restart. See [All projects](docs/features.md#all-projects-l).
- **Start a session in any folder**: in All projects (`L`), `n` starts one in the selected project, and `a` opens a folder Deckhand has no sessions in: type part of its name, or a path from `~` with `tab` to complete. It can also make a new folder, with a Git repository and a first commit (`enter` twice). See [Opening another folder](docs/features.md#opening-another-folder-or-a-new-one).
- **Plans can use an existing worktree**: a plan entry's `worktree` may be the path of a worktree the repository already has, the main checkout included, so an orchestrator can put a session in work that is already under way, as **Existing worktree** in the new-session form and `deckhand new --worktree <path>` already could. A path Git doesn't list is refused when the plan is checked; a new worktree planned under it stacks on its branch. Needs a daemon restart. See [The orchestrator](docs/features.md#the-orchestrator).
- **Choosing a session's model and effort**: `deckhand new --model <model> --effort <level>`, and `model` and `effort` in each session of an orchestrator plan, launch the agent on that model instead of its default (Claude `--model`/`--effort`, Codex `-m` and its session's profile, Pi `--model`/`--thinking`, Antigravity `--model`/`--effort`). A relaunch passes again only what the agent would otherwise lose: Claude, Pi and Codex (0.179.0 and later) keep the model they were on, Antigravity gets it again. `deckhand models` lists the models each agent offers, and `deckhand ls` shows them after the agent (`claude (sonnet, low)`). The new-session form is unchanged. Needs a daemon restart. See [Choosing the model](docs/features.md#choosing-the-model).
- **Search in long lists**: `/` searches the Tasks board (`b`: lines by title, note and brief, finished ones too) and its Notes view, the Git tab's files (after `→`, by path) and the Worktrees screen (`W`: by branch, path and session), as it does the session list. Every word must match; `enter` keeps the search and `esc` clears it. Under a search, `a`/`A` on the Git tab and `x` on the *Merged · safe to delete* heading wait until it is cleared, since they act on hidden rows too. See [Git changes](docs/features.md#git-changes), [Tasks](docs/features.md#tasks) and [Worktrees](docs/features.md#worktrees-w).
- **Plain folders**: Deckhand opens in a folder that is not a Git repository, for scratch work. Sessions and sub-sessions run in the folder itself (no worktrees, so they share its files); the task list, notes, messages, Dev and Settings work as in a repository, and the keys for Git, worktrees, merges, orchestrators and plans say why they do nothing. It refuses your home folder and `/`. Needs a daemon restart. See [Plain folders](docs/features.md#plain-folders).
- **Messages that don't wait for the turn to end**: `deckhand send --now` types a message into a session while its agent works on a turn, so it can take it in during that turn: to redirect a sub-session without waiting for it to finish the wrong work. It goes ahead of messages waiting for the session to be idle, and still never into a question, permission or menu, nor over text you have not sent; Enter waits until the screen shows the message at the input. Only for agents that report turns (Claude, Codex with hooks); to the others it waits as before. Needs a daemon restart. See [Messages between sessions](docs/features.md#messages-between-sessions).

### Changed

- **Codex gets its instructions from a profile, not `-c`**: Codex deprecated `-c` and warns about it at launch, so Deckhand now writes each Codex session a small profile in `~/.codex` while it runs and deletes it when the agent ends. Your `config.toml` is untouched; folders you trust and interface settings you change inside a session are remembered for later ones, and a model saved as the default there applies to that session only. Codex older than 0.134.0 keeps `-c`. Needs a daemon restart. See [Codex profiles](docs/features.md#codex-profiles).
- **The orchestrator's `◎` follows its name**: in the session list an orchestrator is marked `Rework auth ◎` instead of `◎ Rework auth`, so its name starts where any top-level session's does instead of one level in, and its sub-sessions indent as under any parent. See [Sidebar](docs/keys.md#sidebar).
- **The `▾` / `▸` follows the title, with the hidden count**: on a session with sub-sessions it now sits after the title instead of before the status glyph, joined with how many it hides (`▸3`, `▾1`, a lone `▾`; it replaces the `+N`), so every status glyph and title of a level start in the same column and a sub-session's `↳` starts under its parent's title. See [Sessions and sub-sessions](docs/features.md#sessions-and-sub-sessions).
- **Sub-sessions leave the list only when you press `c`**: under a parent hiding its exited or done sub-sessions, one that exits or that you mark done stays listed until the next `c`, which hides those first and keeps the step. One that comes back (resumed, or needing you) still shows at once. See [Sessions and sub-sessions](docs/features.md#sessions-and-sub-sessions).
- **Mark unread is now `u`**: marking a finished reply unread or read again uses lowercase `u` instead of `U` (no Shift). See [Keys](docs/keys.md#session-list).

### Fixed

- **Retry failed resumes**: the next daemon's resume checklist also offers saved conversations that failed to start, marked *resume failed*. Skipping one dismisses it. Needs a daemon restart. See [Resume and handoffs](docs/features.md#resume-and-handoffs).
- **Starting sessions after a large resume**: the daemon raises a low open-file limit at startup so macOS's default of 256 no longer blocks new or resumed sessions with `EMFILE: too many open files`. Needs a daemon restart. See [Resume and handoffs](docs/features.md#resume-and-handoffs).
- **No blank rows above the sidebar's details**: a list too long for the sidebar kept rows for the tallest details of any session, so most sessions left several of them blank between the list and their details while others hid under a `↓ … more` line. It now keeps the rows most sessions' details use, and a session with more takes the rows it needs from the bottom of the list while it is selected, so its details still show in full. See [Organizing and inspecting sessions](docs/features.md#organizing-and-inspecting-sessions).
- **A sub-session's `c` overrides its parent's**: when a parent hid its done (or exited) sub-sessions, it hid them at every depth, and `c` on a sub-session with its own couldn't bring them back. Now the nearest parent with a setting decides: `c` on that sub-session steps on from what it inherits (collapse, show all, …), and showing all keeps its done ones listed while its parent still hides its own. See [Sessions and sub-sessions](docs/features.md#sessions-and-sub-sessions).
- **Slow trackpad scrolling in the Preview no longer shakes**: while typing to an agent in the Preview, sideways scrolling counted as up and down, so the sideways drift of a slow two-finger scroll (which Ghostty reports) moved the view back and forth instead of scrolling it. Sideways scrolling is now ignored there.
- **A repository inside another keeps its sessions and plans to itself**: Deckhand opened in a folder that is a Git repository listed every session working in a project folder inside it that is its own repository (all of `~/Developer/Tools/deckhand`'s sessions from `~/Developer/Tools`, say), starting Dev there stopped Dev in those projects, and a Deckhand opened in such a project heard of plans waiting in the repository around it (and `P` could open one). Their sessions and plans stay in their own checkout now; sessions in a subfolder or an in-repository worktree (`.worktrees/`) of the checkout are still listed. Needs a daemon restart. See [Checkouts and the session list](docs/features.md#checkouts-and-the-session-list).

## [3.7.0] - 2026-11-30

### Added

- **Antigravity's latest version**: the Agents screen (`G`) shows Antigravity's latest release, read from the manifest its own auto-updater reads (one plain request with each version check, nothing about you), instead of always *latest unknown*. Needs a daemon restart.
- **Auto-archive**: the daemon archives exited sessions marked done or whose worktree is merged once they have been untouched for a week (checked at start and every five minutes; `A` brings one back, and unarchiving starts its week again). **Auto-archive** in Settings (`C`) sets the days, or turns it off. Needs a daemon restart. See [Organizing and inspecting sessions](docs/features.md#organizing-and-inspecting-sessions).
- **A Done view**: `f d` lists the finished sessions (exited and done or merged, not archived yet), what the active view leaves out.
- **Do it to the sub-sessions too**: after `space`, `A`, `backspace` or a stop on a session with sub-sessions, the status line offers `y` to do the same to every sub-session it would change (a stop keeps their worktrees). See [Merging and done](docs/features.md#merging-and-done).
- **Agent signals for Pi**: Pi sessions now say when they finish (with the reply's last line), fail (*rate limited* for a rate limit) or are interrupted, and when one of Pi's extensions opens a dialog that waits for you, through an extension Deckhand loads at each launch (nothing is installed in Pi). On unless Agent signals are switched off. See [Lifecycle signals](docs/features.md#lifecycle-signals-and-notifications).
- **Antigravity as a fourth agent**: Google's Antigravity CLI (`agy`) is in the new-session picker (`Λ Antigravity`), `deckhand new --agent agy`, `defaultAgent` and plans. Its first message goes as `-i`, each launch trusts its worktree for that session only (its own settings are never written), `s` resumes the conversation its exit hint names, and the Agents screen (`G`) shows its version and runs `agy update`. No forks or signals yet: its state comes from screen activity, like Pi. Needs a daemon restart. See [Agent identity](docs/features.md#agent-identity).
- **`deckhand plugin agy`**: installs Deckhand's plugin for Antigravity in `~/.gemini/config/plugins/deckhand` (`--remove` removes it): the `deckhand` skill, the `deckhand` MCP tool, which agy sessions Deckhand starts may then run without asking (unless `allow_deckhand_commands` is false), and agent signals: working, done and failed, and the conversation ID as soon as a conversation starts (no *needs you*: agy has no event for it). `deckhand doctor` says whether it is installed. See [What agents are told](docs/features.md#what-agents-are-told).
- **Choose where a merge goes**: `t` in the merge confirmation lists the repository's other checkouts that are on a branch (the main checkout and every other worktree) and merges into the one you pick, instead of always the launch checkout. It replaces the stacked-only `t` that switched between two targets. See [Merging and done](docs/features.md#merging-and-done).
- **Why a message waits**: a session's details and its messages view (`e`) say why the next held message waits: the session is starting, working, asking a question, showing a menu, has a task draft waiting, has *unsent text in its input, delivers in 4 min, or press enter*, or an earlier message did not start a turn (Enter releases it). The daemon's log says it too. See [Messages between sessions](docs/features.md#messages-between-sessions).

### Changed

- **Orchestrators apply their plans themselves**: once you agree to a plan in the orchestrator's chat (its instructions now require it), `deckhand plan apply` creates the sessions at once and prints them with their IDs, and the top of the screen says `◎ <idea> started N sessions`. No **Create this plan?** dialog, no detach, no waiting turn. To keep confirming in Deckhand, set **Plan confirmation** in Settings (`C`) to `large plans` (more than 6 sessions) or `always`. Needs a daemon restart. See [The orchestrator](docs/features.md#the-orchestrator).
- **Merges show up within seconds**: a merge into the default branch (after a pull) or into a stacked worktree's target, such as a parent's agent merging a sub-session with Git, is found within about ten seconds instead of at the next five-minute check, and opening a Deckhand window checks too. Needs a daemon restart. See [Merging and done](docs/features.md#merging-and-done).
- **Resume progress shows at the top**: resuming sessions after a restart (or restarting them on a new agent version) counts them in the top bar (`Resuming 7 of 23…`) instead of the status line; the status line still says how it went.
- **The running filter is now working** (`f w`): it lists sessions whose agent is busy (its turn or background work), since the active view lists every running session too. A saved running filter opens as working.
- **One home for each thing that runs**: `r` lists only your actions now, and the last one's output shows under the list, live while it runs (`J`/`K` scroll it; `enter` or `o` on the running one opens it full screen). The Terminal tab shows only your shells, and `T` lists them (+ New shell, close, restart). On the Dev tab `T` lists Dev's processes to start or stop one alone; `D` still starts and stops them all. Dev and the shells are no longer rows in `r`. See [Run list](docs/keys.md#run-list).
- **Active lists open work**: the default view no longer lists every unarchived session. It lists the trees in which some session is not finished; a session is finished once it has exited and is marked done or its worktree is merged. A running session marked done stays until it exits, and an exited one stays until it is done or merged, however it ended. Finished trees are in the new **Done** view (`f d`). Inside a listed tree every sub-session is listed for `c` to hide, the top of a tree listed only for its sub-sessions is dimmed, and a session that stops matching stays until you move off it. See [Organizing and inspecting sessions](docs/features.md#organizing-and-inspecting-sessions).
- **`c` hides done sub-sessions too**: on a parent, `c` now steps through hiding the exited sub-sessions, hiding the done ones too, collapsing them all and expanding, skipping a step that changes nothing; the status line says what is hidden and what the next `c` does. On a sub-session it acts on its parent. See [Sessions and sub-sessions](docs/features.md#sessions-and-sub-sessions).
- **A plan opens only where its orchestrator runs**: a waiting plan no longer opens by itself, detaches you or interrupts your typing in a Deckhand opened in another checkout of the repository; its header says quietly where the plan waits (`◎ 1 plan waiting in ⎇ fix-coaching-tone`), and `P` opens it there only when that checkout has none of its own, with the dialog naming its checkout. See [The orchestrator](docs/features.md#the-orchestrator).
- **`D` toggles Dev in place**: starting Dev with `D` no longer switches to the Dev tab, so you stay with the agent; the status line says `d shows it`. `D` again stops it.

### Fixed

- **Finished lines can be opened on the board**: a finished line under **Done** showed only its top line, with no way to see the lines under it. It now shows `▸` with its count, and `c` shows its lines (and folds them again).
- **Finished sessions no longer wait on you**: a session stopped while it was asking something, or a failed or interrupted one you marked done, still counted as needing you (`! N`, `!` and the attention filter) until you archived it. An exited session now needs you only when it failed, was interrupted or its setup did not finish, and is not marked done; marking an exited session done also clears its unread reply.
- **Search from the active view finds finished sessions**: since the active view lists open work only, `/` there looked only through live trees; it looks through every unarchived session again.
- **The resume offer after a restart no longer comes back**: a session you chose to resume that could not be resumed (an Antigravity session sharing its directory with another, a deleted worktree) kept being offered in every new Deckhand window, and `esc` did not stop it. Now a session is no longer offered once you resume or skip it, whether or not it could resume, nor while it waits its turn to boot. Needs a daemon restart. See [Resuming after a restart](docs/features.md#resuming-after-a-restart).
- **The selection stays where you were**: when the selected session leaves the list (archived, removed or hidden), the one below it is selected (or the one above at the end of the list), instead of the first session.
- **Collapsed sub-sessions follow what they are now**: hiding a parent's exited sub-sessions (`c`) hid the ones that had exited then, so one that exited later still showed and one you resumed stayed hidden; a hidden sub-session also hid a running one under it, and a parent hiding them all showed `▾` over nothing. What is hidden now follows each sub-session as it is, takes nothing still running with it, and a parent hiding them all shows `▸`. A Deckhand that hid some keeps them hidden.
- **Messages no longer wait forever on text you deleted**: text typed into a session and removed with backspace, `esc` or a word delete, or a letter typed into a menu, held its messages until you pressed Enter, for days if you never did. Deckhand now follows what you typed key by key (deleting it all releases the message at once), and unsent text holds a message for at most 5 minutes after your last key, unless your last words are still on the session's screen. Needs a daemon restart. See [Messages between sessions](docs/features.md#messages-between-sessions).
- **A prompt starting `1.` no longer reads as a menu**: Claude shows your earlier prompts in its transcript (`❯ 1. b`), and a session whose screen still showed one held its messages as *showing a menu*, and didn't count what you typed into it as unsent text. A menu or question now counts only below the session's input line, where a real one replaces it; the same check decides when a task draft is typed. Needs a daemon restart.
- **`m` on a sub-session in its parent's worktree**: it said *Not in a worktree, so there is nothing to merge*, although `m` on the parent worked. It now merges the worktree the sub-session works in. Needs a daemon restart (`deckhand restart`).

### Upgrading

- **Daemon restart required**: the daemon protocol changed (65 to 67). `deckhand update` offers the restart; or run `deckhand restart`. Held messages are kept across it.
- **Auto-archive on the first start**: the restarted daemon archives at once every exited session marked done or merged that has been untouched for a week. `f A` lists them and `A` brings one back; to keep them, set **Auto-archive** to off in Settings (`C`) before restarting, or add `"auto_archive_days": 0` to `~/.deckhand/config.json`.

## [3.6.0] - 2026-11-18

### Added

- **Copy from the Preview while typing to the agent**: drag across the agent's screen to select it (shown reversed, kept inside the Preview) and let go to copy it to the clipboard; the status line says what was copied. Terminals can't select while Deckhand reports the mouse, so before you had to attach. See [Typing to an agent in the Preview](docs/features.md#typing-to-an-agent-in-the-preview).

## [3.5.0] - 2026-11-18

### Changed

- **Plan sessions report back**: each session an orchestrator's plan starts is told to message its parent with an update once it has finished: a sub-session its parent session, a top-level entry the orchestrator, which tells you in a line. See [The orchestrator](docs/features.md#the-orchestrator).

## [3.4.5] - 2026-11-15

### Changed

- **Plans no longer hold you or the orchestrator up**: `deckhand plan apply` returns at once and the orchestrator ends its turn; your answer reaches it as a message (`[The user approved your plan …]` with what was created, or `[The user cancelled your plan …]` with your note). In **Create this plan?**, `esc` now puts the plan aside to look at other sessions first (the header says `◎ 1 plan waiting · P`, and `P` opens it again), and `x` twice cancels it, optionally with a note typed between. Plans no longer expire: one waits until you answer it or its orchestrator exits, and through a daemon restart. Needs a daemon restart (`deckhand restart`). See [The orchestrator](docs/features.md#the-orchestrator).
- **`O` opens a dialog**: **New orchestrator** asks for the name and *What do you want to do?* in a pop-up over the session pane instead of the footer, so the idea can be a paragraph: `enter` starts a new line in it, a paste keeps its lines, `ctrl+s` starts the orchestrator, and `esc` keeps what you typed for the next `O`. See [The orchestrator](docs/features.md#the-orchestrator).
- **Orchestrators are listed by their state**: sections by state (`V`) no longer pin orchestrators in an **Orchestrator** section at the top. Each is listed like any session, so one asking you something is under **Needs you**, and idle ones no longer pile up at the top. See [Organizing and inspecting sessions](docs/features.md#organizing-and-inspecting-sessions).

### Upgrading

- **Daemon restart required**: the daemon protocol changed (64 to 65). `deckhand update` offers the restart; or run `deckhand restart`. Plans waiting for your answer are kept across it.

## [3.4.0] - 2026-11-15

### Added

- **`deckhand update`** updates Deckhand the way you installed it (Homebrew, the installer script or `cargo install --git`), asking first, then offers to restart the daemon when the running one is an older build. Other installs get the steps to follow. See [Updating Deckhand](docs/features.md#updating-deckhand).
- **New release check**: once a day the daemon asks GitHub for the latest release; a newer one shows in the header (`deckhand 3.3.0 → 3.4.0 · G`), on the Agents screen (`G`) and in `deckhand doctor`. Settings (`C`) › Deckhand › Update check turns it off.

### Changed

- **`deckhand ls` in a session lists its whole tree**: its top-level session and every session under it, in any checkout, indented under their parents, the sessions it can message. `--all`, or running it by hand, lists the checkout's sessions as before. See [Deckhand commands for agents](docs/features.md#deckhand-commands-for-agents).
- **One rule for long text**: `deckhand new --prompt -`, `task add --details -`, `note add -` and `do -` now read the text from stdin, as `send -` and `reply -` already did, so a quoted heredoc works for every long text. The guide agents read shows the exact form. See [Deckhand commands for agents](docs/features.md#deckhand-commands-for-agents).
- **Short session names**: the guides tell agents and orchestrators to name every session (and parked task) in 2 to 4 words naming the work, not a sentence, and to always pass `--title` to `deckhand new`. Without one, a session is named after its prompt's first sentence, not its whole first line. See [Starting a session from a command](docs/features.md#starting-a-session-from-a-command).
- **Codex replies through its tool**: a message that wants an answer tells a Codex that has the `deckhand` tool to reply with the tool rather than a shell command its sandbox would block.
- **`O` asks for a name, then the idea**: two fields, `tab` between them. The name (2–4 words, optional) names the orchestrator and its idea's line instead of the idea's first line; `deckhand do --title <name>` does the same. See [The orchestrator](docs/features.md#the-orchestrator).
- **One update hint**: the header shows Deckhand's and the agents' updates in one `· G` hint (`deckhand → 3.4.0 + codex · G`).
- **Older daemon**: an older daemon still running after an update now shows in the header (`daemon 3.3.0 · deckhand restart`) for as long as it runs, instead of once in the footer. The Agents screen says it in full.

### Fixed

- **`deckhand new --prompt -` sent the literal `-`** as the new session's prompt. It now reads the prompt from stdin, and a `-` with nothing piped in is refused before anything starts.
- **Mistakes refused, not ignored**: a blank `--prompt`, `--title` or `--details` (once silently dropped), and `-` as a title or step (never read from stdin), are refused with what to do instead. Through Codex's `deckhand` tool, which has no stdin, a `-` is refused with the call to make, the text as one word.

### Upgrading

- **Daemon restart required**: the daemon protocol changed (63 to 64). Run `deckhand restart` after updating; running sessions are interrupted and Deckhand offers to resume them. From now on, `deckhand update` does the update and offers the restart for you.

## [3.3.0] - 2026-11-15

### Added

- **Orchestrators**: `O` (or `deckhand do "<idea>"`) starts a session whose job is to split one idea into sessions. There is one per idea, and several can run at once. See [The orchestrator](docs/features.md#the-orchestrator).
- **Plans you confirm**: an orchestrator proposes a tree of sessions in its chat; Deckhand creates it only after you confirm it (**Create this plan?**). Each new session starts on its brief, and the idea gets a line in Tasks with the plan's lines under it.
- **Stacked sub-sessions**: a sub-session in a new worktree, under a parent with a worktree of its own, branches from the parent's branch and merges back into it. See [Stacked sub-sessions](docs/features.md#stacked-sub-sessions).
- **Merging a stacked worktree** goes one hop, into its parent's branch. `t` in the merge dialog switches the target to the launch checkout. See [Merging and done](docs/features.md#merging-and-done).
- **Moving up**: when a worktree is merged or deleted, the worktrees stacked on it now target the next one up.
- **`--flat`** on `deckhand new` (or another base in the create form) keeps a sub-session's worktree unstacked.
- **Sidebar `N/M in`**: a parent's row counts how many of the worktrees stacked on it are merged into it.
- **Orchestrator section**: sections by state (`V`) list every running orchestrator at the top. Its sessions are listed by their own state, under a line naming the idea. See [Organizing and inspecting sessions](docs/features.md#organizing-and-inspecting-sessions).
- **Messages between sessions**: `deckhand send <id> "<message>"` types a message into another session's agent once it is idle. `--wait` waits for the first reply and prints it; `deckhand reply` answers. See [Messages between sessions](docs/features.md#messages-between-sessions).
- **Held messages**: a message waits while the receiving agent is working, asking a question, or while you type to it. The session shows `✉N`; `e` lists its messages, and `x` twice cancels a held one ([keys](docs/keys.md#messages)).
- **Who may message whom**: a session can send to any session under the same top-level session as itself. Run by hand, `deckhand send` reaches any session. See [The caller](docs/features.md#the-caller).
- **Steps from agents**: `deckhand step add|done|reopen|list` manages the calling session's steps. See [Deckhand commands for agents](docs/features.md#deckhand-commands-for-agents).
- **`deckhand new --parent <id>`** starts a sub-session under a session in the caller's tree. See [Starting a session from a command](docs/features.md#starting-a-session-from-a-command).
- **`deckhand plan check|apply`** checks a plan of sessions, or creates it once you confirm it in Deckhand.
- **Briefs**: a line can keep a brief, what it was set up to do. An orchestrator's plan writes one for each session it starts and one for the idea. See [Notes](docs/features.md#notes).

### Changed

- **Tasks are one nested list** per repository. A session takes on at most one line (its task), and the lines under it are its steps. The backlog is the top-level lines nobody is on. See [Tasks](docs/features.md#tasks).
- **A line ticks itself** once every line under it is ticked, and reopens if one of them reopens.
- **Lines on demand**: a session started without a line gets one only when it needs it (a step, a line note or a brief).
- **Notes have separate jobs**: a line note for the work, shared by whoever works on the line; a session note for your own reminders; and one scratchpad per repository. See [Notes](docs/features.md#notes).
- **Worktree notes are gone**: their checkboxes became steps and their prose became line notes. The `↗` links, and sending note items to the backlog, are gone too: `ctrl+p` on a checkbox now makes it a step.
- **The Notes tab** (`a`) shows the session's line and steps, the brief, the line note and the session note. The Tasks board (`b`) shows the list as a tree, and its Notes view (`tab`) lists every note.
- **Merging** ticks the lines of the worktree's sessions. Their open steps move up to the line above (or the backlog) unless you keep them.
- **`deckhand note add`** now adds a paragraph to the calling session's line note, not a checkbox to its worktree note. Use `deckhand step add` for steps.
- **Sidebar nesting**: sub-sessions are indented by their real depth, each level under its parent's status glyph. See [Sessions and sub-sessions](docs/features.md#sessions-and-sub-sessions).
- **Relaunching is not activity**: after `s`, a new agent version or a daemon restart, an unread reply stays unread and sections by state keep their order. A session that was waiting on you is listed under **Unread**. See [Relaunching is not activity](docs/features.md#relaunching-is-not-activity).

### Upgrading

- **Daemon restart required**: the daemon protocol changed (57 to 63). Run `deckhand restart` after updating. Running sessions are interrupted; Deckhand offers to resume them.
- **One-time migration**: the first daemon start moves old tasks and worktree notes into the new list. It copies everything first to `~/.deckhand/notes/trash/work-items-migration-<time>/`, with a `migration-report.txt` saying what moved where. If it fails, Deckhand keeps running and tries again at the next start. See [Upgrading from tasks and worktree notes](docs/features.md#upgrading-from-tasks-and-worktree-notes).
- **Update together**: every Deckhand that shares a state directory (a stable and a dev build pointed at the same one, say) must be updated at the same time. An older one would show the new list wrongly.

[Unreleased]: https://github.com/tejgor/deckhand/compare/v3.7.0...HEAD
[3.7.0]: https://github.com/tejgor/deckhand/compare/v3.6.0...v3.7.0
[3.6.0]: https://github.com/tejgor/deckhand/compare/v3.5.0...v3.6.0
[3.5.0]: https://github.com/tejgor/deckhand/compare/v3.4.5...v3.5.0
[3.4.5]: https://github.com/tejgor/deckhand/compare/v3.4.0...v3.4.5
[3.4.0]: https://github.com/tejgor/deckhand/compare/v3.3.0...v3.4.0
[3.3.0]: https://github.com/tejgor/deckhand/compare/v3.2.0...v3.3.0
