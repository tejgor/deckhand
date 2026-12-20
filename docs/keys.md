# Keys

Every Deckhand key, screen by screen; press `?` in Deckhand for the in-app guide. Back to the [README](../README.md).

## Session list

**Layout**: Deckhand has two places, the session list on the left and the pane on the right. `→` or `l` steps into the pane, and `←`, `h` or `esc` steps back out, except where you type: typing to the agent or a shell leaves with `ctrl+]`, and the notes editor with `esc` (`←` and `h` are text there). The same keys mean the same thing on every screen: `enter` opens or chooses, `space` toggles and `E` opens your editor. In lists, `a` adds and `x` removes. On the session list itself, `a` opens the Notes tab and `x` stops a session. `o` (or `enter`) attaches: it opens what the tab shows full screen, and `ctrl+]` comes back ([Attach](#attach)).

| Key | Action |
| --- | --- |
| `j`, `↓` | Select the next visible session |
| `k`, `↑` | Select the previous visible session |
| `1`–`9` | Select that numbered session |
| `0` | Select session 10 (while 10 or fewer are visible) |
| a number | With more than 10 visible, type it: `enter` or a short pause selects, `esc` clears |
| `/` | Search titles, notes, tasks, agent, branch and path. While typing, `↑`/`↓`, `ctrl+n`/`ctrl+p` or `ctrl+j`/`ctrl+k` move the selection, `enter` keeps the search and `esc` clears it |
| `f` | Open the filter menu: `a` active (open work), `w` working, `!` attention, `e` exited, `d` done (finished, not archived yet), `A` archived, `*` all |
| `f` `f` | Go back to the active filter |
| `!`, `;` | Select the next session that needs you, switching to the attention filter |
| `ctrl+d` / `ctrl+u` | Half a list down / up (`pgdn` / `pgup` too). In every list and scroll area, not in text fields |
| `V` | Switch the list between your own order (the default) and [sections by state](features.md#organizing-and-inspecting-sessions) (needs you, unread, working, idle, exited) |
| `J` | Move the selected session down past the sibling below it (in the state view, within its section; Needs you, Unread and Idle are ordered by time instead) |
| `K` | Move the selected session up past the sibling above it (in the state view, within its section; Needs you, Unread and Idle are ordered by time instead) |
| `c` | In your own order: step through its sub-sessions: hide the exited ones, hide the done ones too, collapse, expand (a step that would change nothing, or hide them all, is skipped). Only `c` hides: one that exits or is marked done later stays listed until the next `c`, which hides those first and keeps the step, while one that comes back (resumed, or needing you) shows at once. A step reaches every depth until a sub-session has its own (the nearest decides); the selected one stays until you move off it. On a sub-session with its own, `c` steps from what it inherits; on one without, it acts on its parent. In sections by state: fold or unfold the **Exited** section (`▸` / `▾`); the selected session stays until you move off it. In the active and all (`*`) views; searches and the other filters show every match |
| `<` | Narrow the sidebar: 2% less of the terminal, saved as your width for every repository ([sidebar width](features.md#organizing-and-inspecting-sessions)) |
| `>` | Widen the sidebar: 2% more of the terminal, saved |
| `=` | Fit the sidebar to the sessions again (forgets your width) |
| `tab`, `]` | Next tab: Preview, Terminal, Git, Dev, Notes (no Git in a [plain folder](features.md#plain-folders)) |
| `shift+tab`, `[` | Previous tab |
| `p` | Show the Preview tab |
| `t` | Show the Terminal tab |
| `g` | Show the Git tab (in a [plain folder](features.md#plain-folders) the status line says there is none) |
| `d` | Show the Dev tab |
| `D` | Start or stop the worktree's Dev command without leaving the tab you're on (`d` shows it); starting it stops Dev in the repository's other worktrees |
| `a` | Show the Notes tab |
| `→`, `l` | Step into the pane: [type to the agent or a shell](#typing-to-the-agent), browse [Git changes](#git-changes) or [edit the notes](#notes-editor) |
| `←`, `h`, `esc` | Step back out to the session list (typing to the agent: `ctrl+]`; the notes editor: `esc`) |
| `enter`, `o` | Open full screen what the tab shows: the agent, the shell, lazygit or Dev |
| `enter` *(on Notes)* | Step into the tab: edit the note you last worked on (this session's at first), or the steps |
| `o` *(on Notes)* | Edit that note in your terminal editor ([in vim](features.md#notes)) |
| `v` *(on Terminal)* | Show the next of the worktree's [shells](features.md#several-shells) |
| `v` *(on Dev)* | Select the next [Dev process](features.md#several-dev-processes); `enter` opens the selected one |
| `E` | Open the session's directory in Cursor or VS Code (on Notes: the note you last worked on) |
| `n` | New top-level session, or a `⑂` fork of the selected one ([forks](features.md#sessions-and-sub-sessions)) |
| `N` | New sub-session: clean, a `⑂` fork or `↳` from the handoff ([sub-sessions](features.md#sessions-and-sub-sessions)) |
| `O` | A new [orchestrator](features.md#the-orchestrator) (`◎`) for an idea: the **New orchestrator** dialog asks for a **Name** and *What do you want to do?* ([its keys](#new-orchestrator-dialog); `ctrl+s` starts it and selects it, `esc` cancels; `enter` on it attaches once it runs). One per idea: every idea starts another. See [Plan confirmation](#plan-confirmation) |
| `P` | Open the oldest orchestrator plan waiting for your answer, one you put aside too (the header says `◎ 1 plan waiting · P`); only when this checkout has none, the oldest of another checkout (the header says `◎ 1 plan waiting in ⎇ <branch>`); see [Plan confirmation](#plan-confirmation) |
| `x` | Stop the selected session, asking first (and whether to delete its worktree and branch) |
| `X` | Force-stop the selected session, keeping its worktree: asks first, with the force kill chosen (one `enter`) |
| `s` | Resume the selected exited session (or retry a failed setup) |
| `S` `S` | Restart the selected exited session with a fresh conversation (press twice: the old conversation can't be resumed from Deckhand afterwards) |
| `space` | Mark the selected session done or not done (`☑`) |
| `y` | After `space`, `A`, `backspace` or a stop on a session with sub-sessions, while the status line offers it: do the same to its sub-sessions (any other key lets it go) |
| `u` | Mark the selected session's finished reply unread (`◆`), or read again ([unread replies](features.md#organizing-and-inspecting-sessions)) |
| `m` | Merge the selected session's worktree into the current branch, uncommitted; `t` in the confirmation chooses another checkout ([merging](features.md#merging-and-done)) |
| `M` | Set or clear the worktree's merged marker without merging |
| `r` | Open your [actions](#run-list), with the last one's output under the list |
| `T` | List the worktree's [shells](#run-list) (new, show, close, restart); on the Dev tab, Dev's processes (start or stop one alone) |
| `A` | Archive or unarchive the selected session (it keeps running) |
| `backspace` | Archive the selected exited session; on an archived one, remove it for good ([archiving](features.md#organizing-and-inspecting-sessions)) |
| `H` | Export and open a handoff ([handoffs](features.md#resume-and-handoffs)) |
| `e` | Show the selected session's [messages](#messages): what it sent and was sent, and the answers to messages you sent it by hand |
| `i` | Show the worktree's Git summary and PR lookups ([inspecting](features.md#organizing-and-inspecting-sessions)) |
| `b` | Open the repository's list ([Tasks](#tasks)) |
| `W` | Open the Worktrees screen ([Worktrees](#worktrees)) |
| `L` | Open [All projects](#all-projects): pick another project, or see every session |
| `C` | Open Settings ([Settings](features.md#settings-c)) |
| `G` | Open the Agents screen ([versions and updates](features.md#agent-versions-and-updates)) |
| `R` | Reload the session list (it updates live, so this is rarely needed) |
| `?` | Open the in-app guide |
| `q` | Quit the UI; running sessions continue in the daemon |
| `ctrl+c` | Quit from any screen. In a text field (a search, a name, a note, a task, a DELETE prompt, a Settings edit) the first press acts as `esc`; while [typing to the agent](#typing-to-the-agent) it goes to the agent |

`q` works only on the session list: every other screen closes with `esc`.

**Ctrl and letters**: outside a text field, `ctrl` plus a letter never does what the letter does (`ctrl+x` doesn't stop a session, `ctrl+a` doesn't open Notes). The exceptions are `ctrl+d` / `ctrl+u`, which page wherever `pgdn` / `pgup` do, since a laptop has no page keys without `fn`.

**Press twice**: a few keys that are hard to undo but don't need a dialog act on the second press. The first press says in the status line what the second will do; press the same key again within 2 seconds to do it, and any other key cancels. These are `S` (fresh restart), `x` in the [run list](#run-list), in [Tasks](#tasks) and in [Messages](#messages), and `a` / `A` in [Git changes](#git-changes) while a file is partly staged. `x` in the [plan confirmation](#plan-confirmation) also takes two presses, with an optional note typed between them and no time limit.

**In the guide** (`?`): `↑`/`↓` or `1`–`9` pick a topic (`g`/`G` the first or last), `/` searches every topic (while typing, `↑`/`↓`, `ctrl+p`/`ctrl+n` or `ctrl+k`/`ctrl+j` scroll the matches), `J`/`K` (or `pgdn`/`pgup`, `ctrl+d`/`ctrl+u`, `space`) scroll and `esc` closes.

**Dialogs and the merge screen**: when what they show does not fit, `J`/`K` (or `pgdn`/`pgup`, `ctrl+d`/`ctrl+u`) scroll it, and the border says how much more there is (`↓ 12 more · J`). In `i`, the trust review and the DELETE prompt, `J`/`K` scroll a page. In Settings lists, `J`/`K` move five rows and `g`/`G` go to the first or last. In a DELETE prompt, `esc` goes back to the choices.

> [!NOTE]
> Deletion is conservative. Unknown or unsafe Git state needs `DELETE` typed, and `X` never authorises data loss. The protections for the main checkout, the current worktree and an actively shared worktree can't be overridden. See [Cleanup](features.md#cleanup).

## New session

`n` (or `N` for a sub-session) opens the new-session form in two steps. First pick the agent:

| Key | Action |
| --- | --- |
| `j`, `↓` / `k`, `↑` | Next / previous agent (for `n`, also **⑂ Fork** the selected session; for `N`, **⑂ Fork parent** and **↳ From its handoff**) |
| `enter` | Continue to the name |
| `esc` | Cancel |

The list starts on your default agent (Claude unless [`defaultAgent`](features.md#configuration) says otherwise), or on the parent's agent for `N`. Then name the session:

| Key | Action |
| --- | --- |
| typing | The session's name, which can't be empty. With a new worktree, it also names the worktree's folder and branch, sanitised ([worktree settings](features.md#worktree-settings)) |
| `tab` | Next workspace: **no worktree** (the launch checkout), **new worktree**, **existing worktree** ([modes](features.md#sessions-and-sub-sessions)) |
| `↑` / `↓`, `ctrl+p` / `ctrl+n`, `ctrl+k` / `ctrl+j` | With a new worktree: the branch it starts from |
| `enter` | Create the session (with an existing worktree: pick it first) |
| `esc` | Back to the agent |

The form opens on **no worktree** unless [`defaultWorkspace`](features.md#configuration) says otherwise. With **existing worktree**, `enter` lists the repository's worktrees: `j`/`k` pick one, `/` searches (while typing, `↑`/`↓`, `ctrl+p`/`ctrl+n` or `ctrl+k`/`ctrl+j` move), `enter` creates the session there and `esc` goes back.

The agent starts with no task: attach (`o`) and type it, or start the session on a line (`n` in [Tasks](#tasks)) to have the line typed for you.

## Sidebar

```text
│ Sessions         all 7/7 · ! 2 │   filter/search and count; ! N need you
│╎ 1 ▾ ⠋ auth refactor       ▶ ✶ │   ╎ shares the selected session's worktree
│› 2   ↳ ● write tests         π │   › selected
│╎ 3   ⑂ ○ try alt approach    ✶ │
│  4 ? fix flaky checkout e2e… ◇ │
│ ────────────────────────────── │
│ write tests                    │   the selected session, when there is room
│ π pi · idle · 7m               │
│ ⎇ feat/auth ╎2 ▶               │   branch; ╎2 two others share it, ▶ Dev runs
```

| Glyph | Meaning |
| --- | --- |
| `⠋` (spinner) | Before the title: starting or working |
| `◐` | Before the title: background: its turn is over and read, but sub-agents or a background process still work (listed under Working) |
| `●` | Before the title: idle |
| `○` | Before the title: exited |
| `?` | Before the title: needs you (agent signals) |
| `◆` | Before the title: response ended, unread until you attach to the agent or press `u` (agent signals) |
| `!` | Before the title: failed (red) or interrupted (yellow) |
| `⌛` | Before the title: rate-limited (agent signals) |
| `▾` / `▸` | After the title: has sub-sessions, expanded / collapsed (`c`); with a number, how many are hidden (`▸3`, `▾1`) |
| `↳` | Clean sub-session |
| `⑂` | Forked sub-session |
| `◎` | Right after the title: an orchestrator (`O`), named after its idea (cut before the mark when narrow). Its details say `◎ orchestrator · plans and dispatches sessions`; its sub-sessions' say `↳ sub-session of ◎ <idea>`, and in sections by state they sit under a line naming it (`◎ Rework auth ┄┄┄`) |
| `· name` | After a sub-session's title: its parent, when it isn't listed right above it (another section, a search); cut first when narrow |
| `▶` | After the title: the worktree's Dev command runs (on its first row; muted on the worktree's other rows, which share it) |
| `✉N` | After the title: N [messages](features.md#messages-between-sessions) wait to be typed into it once it is idle (`e` lists them) |
| `▣` | After the title: archived |
| `!` | After the title: cleanup error |
| `✓` | After the title: merged (by `m`, `M` or found merged elsewhere) |
| `☑` | After the title: done (`space`) |
| `↑` | Runs an older agent version than the one installed: restart it (`x`, then `s`) to update |
| `✶` | Agent: Claude |
| `π` | Agent: Pi |
| `◇` | Agent: Codex |
| `Λ` | Agent: Antigravity |
| `╎` | Left edge: shares the selected session's worktree (and its Terminal, Git and Dev) |
| `›` | Left edge: the selected session |
| `! N` | Header: N sessions need you (`!` or `;` jumps to them) |
| `╎N` | Details: N other sessions share the worktree |
| `☑2d` | Details: done 2 days ago |

The sketch shows your own order, the default. With `V` the rows sit under section headers instead, **Orchestrator**, **Needs you**, **Unread**, **Working**, **Idle** and **Exited**, each with its count (`  Idle 3 ───`); a sub-session is indented under its parent when both are in the same section, and otherwise under a muted line naming its parent (`auth refactor ┄┄┄`) at the head of its run. `c` folds **Exited** to its header (`Exited 4 ▸`). While you type to an agent or shell, every row but the selected one is dimmed.

Archived rows are dimmed. The archived view (`f` `A`) lists only archived sessions. Done rows have a muted title, while their markers and status stay readable. Below the branch, the details repeat the row's markers as glyphs (`╎N`, `▶`, `✓`, `☑2d`, `▣`), then its messages (`✉ 2 waiting · last from Login UI 3m (answered)`), then `☐ N open` checklist items. A long branch is shortened to keep them. When `↑` shows, the details line names both versions, for example `✶ claude 2.1.287 · 2.1.290 installed`. In the app, `?` → Sidebar lists all of this.

## Typing to the agent

`→` (or `l`) on the Preview tab of a running session types to the agent without attaching; [Typing to an agent in the Preview](features.md#typing-to-an-agent-in-the-preview) describes it. On the Terminal tab, `→` types into the shell shown the same way.

| Key | Action |
| --- | --- |
| `ctrl+]`, `ctrl+space` | Back to the session list |
| `h` `h` (quickly, after a pause) | Typing to the agent: back to the session list too. An `h` after a 0.4 s pause in typing waits 0.3 s for a second one, then goes to the agent; mid-typing (`withhold`), in a paste or in a shell, `h` is just text |
| any other key | Goes to the agent (or the shell), `esc`, `ctrl+c` and the arrows included. The first `ctrl+c` of each stint says so in the status line |
| mouse wheel | On Preview: scroll the agent's view (or the preview's history); the [scroll speed](features.md#scroll-speed) is set in Settings |
| mouse drag | On Preview: select the agent's screen and copy it to the clipboard when you let go; a plain click clears it ([how](features.md#typing-to-an-agent-in-the-preview)) |

While you type, the rest of the sidebar is dimmed (the selected row stays bright) and the pane's header shows a filled *typing to the agent* (or *typing into shell N*). When typing ends by itself, because the agent exited or the shell closed, keys you were still typing are held back until you pause for 0.75 s, so they can't run list commands.

## Attach

`enter` or `o` attaches to the selected pane: the agent, the shell, lazygit or Dev. A running action opens full screen from `r` (`enter` on its row, or `o`). Every attached view gets a Deckhand status line, with a rule separating it from the pane: the session, the agent's state or the pane's name, how many other sessions need you and the detach key. It sits on the bottom row of every view, so the shell's and Dev's output still reaches your terminal's scrollback. A note opened in Vim or Neovim (`o` on Notes) shows the same bar in its status line, with the note keys (Ctrl+X toggles a checkbox, Ctrl+T adds an item) when there is room.

| Key | Action |
| --- | --- |
| any other key | Sent to the attached pane |
| `ctrl+space` | Detach and return to Deckhand |
| `ctrl+]` | Detach and return to Deckhand |
| mouse wheel | Scroll the pane, scaled by the [scroll speed](features.md#scroll-speed) |

Both detach keys still work when the attached program switches the terminal to an enhanced keyboard mode (kitty's or xterm's modifyOtherKeys, as Codex can).

When an orchestrator applies a plan, Deckhand detaches by itself to show the [plan confirmation](#plan-confirmation), and attaches you again once you answer the plan or put it aside. A plan you put aside does not detach you again, nor does a plan whose orchestrator runs in another checkout than the Deckhand you attached from.

## New orchestrator dialog

`O` opens **New orchestrator** over the session pane, with two fields, as a line in the Tasks board has a title and a note: **Name** (one line, optional, 2–4 words; without one, the idea's first line names the orchestrator) and **What do you want to do?**, the idea, which can be a paragraph or several. It opens in the name, or where you left it.

| Key | Action |
| --- | --- |
| `tab`, `shift+tab` | Switch between the name and the idea |
| `enter` | In the name: go to the idea. In the idea: a new line |
| `ctrl+s` | Start the orchestrator, from either field (with no idea yet, the dialog says so) |
| `esc` | Cancel: nothing starts; what you typed is kept, and the next `O` opens with it |
| `←` `→` `↑` `↓`, `backspace`, `ctrl+w` | Edit the field you are in, as in a note |

A pasted line break stays a line break in the idea (in the name it is a space). The name is at most 64 characters. Once an orchestrator starts, the dialog is empty again; if starting fails, the footer says why and `O` opens the dialog with what you typed.

## Plan confirmation

An orchestrator's plan (`deckhand plan apply`) is created once you agree to it in the orchestrator's chat. With **Plan confirmation** set in Settings (`large plans` or `always`), it creates nothing until you answer it in Deckhand: the command returns at once, and the orchestrator is told your answer in a message ([The orchestrator](features.md#the-orchestrator)). The dialog shows the idea it is for, the sessions it would create as a tree, its parked work (backlog tasks, for a plan run by hand), the start of the idea's brief and how many more plans wait. A new plan opens it on the session list and while you type to an agent or a shell (typing resumes after you close it), and detaches an attach for it; on any other screen it waits until you close that screen, with `◎ 1 plan waiting · P` in the header. All this only in the Deckhand of the checkout its orchestrator runs in: in another checkout of the repository the header just says where it waits (`◎ 1 plan waiting in ⎇ <branch>`), and `P` opens it when that checkout has none of its own. Several new plans are shown one at a time, oldest first.

| Key | Action |
| --- | --- |
| `enter` | Create the plan: its sessions start on their briefs (the orchestrator's sub-sessions), its tasks are parked under the idea's line (by hand: the backlog) |
| `esc`, `←`, `h` | Put it aside: the plan keeps waiting, unanswered, and the header says so (`◎ 1 plan waiting · P`, also in the orchestrator's details); `P` on the session list opens it again |
| `x` `x` | Cancel the plan: nothing is created. After the first `x`, type a note for the orchestrator if you like (`x` is then a letter), and `enter` cancels with it; `esc` goes back to the plan. A plan run by hand takes no note |
| `J` / `K` | Scroll a plan that does not fit (`pgdn` / `pgup` too) |

No other key acts while it shows. When a plan opens by itself, keys typed on as it opens are ignored until you pause for 0.75 s, so a sentence you were typing to the agent can't answer it. Answered in another Deckhand, or dropped because its orchestrator exited, it closes by itself.

## Messages

`e` shows the selected session's [messages](features.md#messages-between-sessions), newest first: what it sent (`→`) and was sent (`←`), each with the other end (`you` for a message you sent by hand, and for the answer to one), how long ago, its status (held, delivered, answered, cancelled, dropped, returned), its ID and its replies' IDs, then its text; the next held message also says why it waits (`held: …`). The selected message shows whole; the others show their first three lines. A reply to a message you sent by hand comes back to you (`returned`): this is where you read it, in the messages of the session that answered. Nothing is sent from here: type to the agent.

| Key | Action |
| --- | --- |
| `j`, `↓` / `k`, `↑` | Next / previous message |
| `g`, `home` / `G`, `end` | Newest / oldest message |
| `x` `x` | Cancel the selected message while it is held (not yet typed into its session) |
| `J` / `K` | Scroll a long message (`pgdn` / `pgup` too) |
| `esc`, `h`, `←` | Back |

## All projects

`L` in the session list. See [All projects](features.md#all-projects-l).

| Key | Action |
| --- | --- |
| `j`, `↓` / `k`, `↑` | Next / previous row (`g` / `G`, `home` / `end`: first / last) |
| `J` / `K` | Next / previous project |
| `enter`, `o` | On a project, or a session that is not running: open the project; on a running session: attach to its agent (`ctrl+]` comes back here) |
| `→`, `l` | Open the project, with the session selected |
| `n` | New session in the selected project (opens it) |
| `a` | [Open another folder](features.md#opening-another-folder-or-a-new-one), or make one |
| `!`, `;` | Next session that needs you, in any project |
| `c` | Show or hide the project's sessions |
| `*` | Show every project's sessions, or only the projects (the default) |
| `f` | List exited sessions too, then archived ones too, then running ones only |
| `/` | Search; `enter` keeps it, `esc` clears it |
| `esc`, `←`, `h`, `L` | Back to the project that is open |

### Open a folder

`a` in All projects. Letters are text here.

| Key | Action |
| --- | --- |
| typing | Part of a folder's name, or a path from `/` or `~` |
| `↑` / `↓`, `ctrl+p` / `ctrl+n`, `ctrl+k` / `ctrl+j` | Select a folder |
| `tab` | Complete the selected folder's path |
| `enter` | Open the folder; one that does not exist: press twice to make it |
| `ctrl+g` | Make the new folder without (or with) a Git repository |
| `ctrl+u` | Clear the field |
| `esc` | Cancel |

## Notes editor

The Notes tab shows, top to bottom: the session's line (`◆ title · 1/3 steps`) and its steps, the line's brief folded to one row (`▸ Brief · from … · 14 Nov`), the line's note (shared with whoever works on that line), this session's own note, and for a sub-session its parent's line note, folded and read-only here. [Notes](features.md#notes) explains where each is stored.

Press `enter` (or `→`) on the Notes tab to step in: you edit the note you last worked on (this session's at first). `tab` moves on to the next part: the steps, the brief while it is open, the line's note, this session's note; `shift+tab` goes back. A note saves itself as you type, and `esc` saves and steps out. A save never replaces a note somebody changed meanwhile: your text stays in the editor, and your next edit saves it over theirs.

A session on no line gets one, named after it, as soon as you add a step or write its line's note.

**On the steps:**

| Key | Action |
| --- | --- |
| `j`, `↓` / `k`, `↑` | Next / previous step |
| `space` | Tick the step, or reopen it |
| `a` | Add a step under the session's line (`enter` saves it, `esc` cancels) |
| `enter` | Rename the step |
| `b` | Open or fold the line's brief |
| `p` | Open or fold the parent session's line note (a sub-session) |
| `E`, `ctrl+o` | Open the line's note in Cursor or VS Code |
| `tab` / `shift+tab` | Next / previous part |
| `esc` | Step out |

**In a note:**

| Key | Action |
| --- | --- |
| typing, paste | Insert at the cursor (multi-line paste works) |
| `enter` | New line (on a `- [ ]` item, start the next item) |
| `backspace` | Delete the character before the cursor |
| `delete` | Delete the character after the cursor |
| `←` / `→` | Move a character |
| `↑` / `↓` | Move a line, following wrapped lines |
| `home`, `ctrl+a` | Go to the start of the line |
| `end`, `ctrl+e` | Go to the end of the line |
| `alt+←`, `ctrl+←`, `alt+b` | Jump a word back (Option+← on macOS) |
| `alt+→`, `ctrl+→`, `alt+f` | Jump a word forward (Option+→ on macOS) |
| `alt+backspace`, `ctrl+w` | Delete the word before the cursor |
| `alt+delete` | Delete the word after the cursor |
| `pgup` / `pgdn` | Move a screen |
| `ctrl+home` / `ctrl+end` | Go to the start / end of the note |
| `tab` / `shift+tab` | Next / previous part (the steps, the brief while open, the line's note, this session's) |
| `ctrl+b` | Open or fold the line's brief (open, `tab` reaches it and it can be edited) |
| `ctrl+x` | Check or uncheck the line's item, or make the line a `- [ ]` item |
| `ctrl+t` | Add a checklist item below |
| `ctrl+o` | Open the note in Cursor or VS Code |
| `ctrl+p` | Make the open checkbox under the cursor a step of the session's line (in the line's note or this session's; a brief's checkboxes stay in it) |
| `esc` | Stop editing (saves) |

An editor's integrated terminal (Cursor, VS Code) may keep some `ctrl` keys for itself. Every line and word key has a non-`ctrl` alternative.

## Run list

`r` lists your [actions](features.md#setup-and-actions). The last one's output shows under the list, live while it runs, and its row says how it is doing (`● running`, `✓ exit 0`, `✗ exit 1`). `T` lists what the tab shows: on the Dev tab, Dev's [named processes](features.md#several-dev-processes); on any other tab, the worktree's [shells](features.md#several-shells) and **+ New shell**. Every list follows one rule: `enter` starts what is stopped and shows what runs, and `x` twice stops it.

| Key | Action |
| --- | --- |
| `j`, `↓` / `k`, `↑` | Next / previous row |
| `g`, `home` / `G`, `end` | First / last row |
| `enter` | Start the row if it is stopped (an action or Dev process from an untrusted `deckhand.json` is shown for review first). On the running action: open it full screen; on a running process or a shell: show it on its tab. On **+ New shell**: open another shell |
| `o` | In `r`: open the running action full screen |
| `J` / `K` (`pgdn` / `pgup`) | In `r`: scroll the last action's output newer / older |
| `x` `x` | Stop the selected row (the running action or a Dev process). On an extra shell: close it. On the first shell: restart it, killing whatever is stuck in it ([restarting](features.md#terminal-git-and-dev-panes)) |
| `x` `x`, then `enter` | Restart an action or a Dev process |
| `esc`, `h`, `←` | Close the list |

Starting Dev, or one of its processes, stops it in the repository's [other worktrees](features.md#dev-in-one-worktree-at-a-time).

## Agents

`G` lists the installed agents with their versions; [Agent versions and updates](features.md#agent-versions-and-updates) explains what an update runs.

| Key | Action |
| --- | --- |
| `j`, `↓` / `k`, `↑` | Next / previous agent |
| `enter` | Update the selected agent (asks first while it has running sessions) |
| `s` | Restart the selected agent's sessions on an older version (a checklist) |
| `R` | Look the latest releases up again |
| `esc`, `h`, `←` | Back |

The restart checklist (also shown on connecting after the daemon stopped with sessions running; see [Resuming after a restart](features.md#resuming-after-a-restart)):

| Key | Action |
| --- | --- |
| `j`, `↓` / `k`, `↑` | Next / previous session |
| `space` | Tick or untick the session |
| `a` | Tick every session (or none, when all are) |
| `enter` | Resume (or restart) the ticked sessions |
| `esc` | Leave them as they are |

## Tasks

`b` opens the repository's list. Lines nest: a session is on at most one line, and the lines under it are its steps; the backlog is the top-level lines nobody is on ([the model](future/work-items.md)). The board shows the open lines as a tree in list order, who is on each (the session's name and state), `ticked/total` for a line with lines under it and `✎` for one with a brief, then **Done · this week** and the older finished lines folded into one row.

| Key | Action |
| --- | --- |
| `j`, `↓` | Select the next row |
| `k`, `↑` | Select the previous row |
| `g`, `home` | Select the first row |
| `G`, `end` | Select the last row |
| `a` | Add a line under the selected one (on an empty row, or a finished line: at the top level) |
| `A` | Add a top-level line (the backlog), wherever the selection is |
| `enter` | Edit the selected line: its title, then `tab` for its note |
| `enter`, `space` *(on the older-done row)* | Show or hide the older finished lines |
| `space` | Tick the line, or reopen it |
| `x` | Remove the line and every line under it (press twice; the status line says how many) |
| `J` | Move the line down among its siblings (not finished lines) |
| `K` | Move the line up among its siblings (not finished lines) |
| `n` | Start a session on a line nobody is on: the usual form in a new worktree, or, under a session's line, a sub-session of that session (stacked on its branch) |
| `w` | Move the line: to the backlog, under another line (**Lines**), or onto a session (**Sessions**: its line, or a step of it when it has one); `tab` switches, `/` searches |
| `o` | Select the session on the line |
| `c` | Hide or show the line's lines (on a line without any: its parent's). A finished tree under **Done** shows only its top line until `c` shows its lines |
| `/` | Search the lines by title, note and brief, finished ones too, each shown under the lines above it (in the Notes view: the notes). While typing, `↑`/`↓`, `ctrl+p`/`ctrl+n` or `ctrl+k`/`ctrl+j` move; `enter` keeps the search and `esc` clears it |
| `v` | Show only the selected session's line (or its nearest ancestor's), or everything again |
| `tab` | Switch to the Notes view, and back |
| `E` | Open the line's note in Cursor or VS Code (on an empty row: the list's file) |
| `pgdn` / `pgup`, `ctrl+d` / `ctrl+u` | Half a list down / up |
| `esc`, `h`, `←` | Back (`esc` clears a search first) |

While editing, `enter` saves from the title and `ctrl+s` from the note; `esc` saves too (as in the notes editor), and with an empty title it just closes. A note is saved only if nobody changed it meanwhile; if somebody did, the editor keeps your text and `ctrl+s` saves it over theirs. `ctrl+p` in a note makes the open checkbox under the cursor a line (under the note's line; from the scratchpad, in the backlog).

**In the Notes view** (`tab`): the scratchpad, the line notes under their lines' titles (list order: every line with a note or a brief, and the open lines, so one can be written), and the sessions' notes.

| Key | Action |
| --- | --- |
| `enter` | Open the note where it is edited: the scratchpad or a line's note in the board's editor, a session's note in its Notes tab |
| `f` | Show only notes with text, or every note again |
| `v` | Show only the selected session's line and notes, or all of them |
| `/` | Search the notes by name and text (each shows only its lines that hold a word of the search); the board's search carries over with `tab` |
| `E` | Open the note in Cursor or VS Code |
| `tab`, `esc`, `h`, `←` | Back to the list |

## Worktrees

`W` lists every worktree of the repository; [Worktrees](features.md#worktrees-w) explains the groups and what deleting checks.

| Key | Action |
| --- | --- |
| `j`, `↓` | Select the next worktree |
| `k`, `↑` | Select the previous worktree |
| `pgdn` / `pgup`, `ctrl+d` / `ctrl+u` | Move ten rows |
| `g`, `home` | Select the first worktree |
| `G`, `end` | Select the last worktree |
| `x` | Delete the selected worktree, asking first (on a missing one: prune or forget it) |
| `x` *(on the "Merged · safe to delete" heading)* | Delete every worktree in that group after one confirmation |
| `space` *(in a confirmation)* | Keep the note's open items in the note, or send them to the backlog |
| `J` / `K` *(in a confirmation)* | Scroll it when it does not fit (`pgdn` / `pgup` too) |
| `enter`, `o` | Select its session in the sidebar |
| `M` | Mark it merged, or clear the marker |
| `E` | Open it in Cursor or VS Code |
| `R` | Check them all again |
| `/` | Search by branch, path or the names of its sessions (while typing, `↑`/`↓` move; `enter` keeps it, `esc` clears it). `x` on the **Merged · safe to delete** heading waits until the search is cleared |
| `esc`, `h`, `←` | Back (`esc` clears a search first; in a DELETE prompt, `esc` goes back to the choices) |

## Git changes

On the Git tab, `→` (or `l`) browses the worktree's changes and the files its branch committed; [Git changes](features.md#git-changes) describes the groups, rows and diff preview.

| Key | Action |
| --- | --- |
| `j`, `↓` | Select the next file (across groups) |
| `k`, `↑` | Select the previous file |
| `g`, `home` | Select the first file |
| `G`, `end` | Select the last file |
| `space` | Stage the selected file, or unstage it if staged (staging a conflict marks it resolved; a committed file is left as it is) |
| `a` | Stage everything except conflicted files (press twice when a file is partly staged) |
| `A` | Unstage everything (press twice when a file is partly staged) |
| `enter`, `E` | Open the file in Cursor or VS Code at its first changed line |
| `J` | Scroll the diff preview down |
| `K` | Scroll the diff preview up |
| `pgdn` / `pgup`, `ctrl+d` / `ctrl+u` | Scroll the diff preview a page |
| `/` | Search the files by path (a rename's old path too): only the matches are listed and selected. While typing, `↑`/`↓`, `ctrl+p`/`ctrl+n` or `ctrl+k`/`ctrl+j` move; `enter` keeps the search and `esc` clears it. `a` and `A` wait until it is cleared, since they act on every file |
| `o` | Attach lazygit (commits, discards, hunks, branches, history) |
| `esc`, `←`, `h` | Back to the session list (`esc` clears a search first) |
