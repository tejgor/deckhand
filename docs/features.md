# Project configuration, trust and workflow features

How Deckhand's features behave, in detail. Back to the [README](../README.md).

Deckhand owns processes, worktrees and navigation. The agents own conversations, approvals and execution. The in-app guide (`?`) lists every key, including the config editor's, and [Keys](keys.md) lists them by screen. To try changes without touching your real Deckhand, use [the isolated dev build](dev-build.md).

## Checkouts and the session list

These docs use two names for places in a repository:

- **Main checkout**: the repository's original working tree, the one that holds `.git`, as opposed to the linked worktrees made from it. It is a place, not the `main` branch.
- **Launch checkout**: the checkout you ran `deckhand` in, the main checkout or a linked worktree, taken at its root even if you ran it from a subdirectory. New worktrees branch from its HEAD by default, `m` merges into its branch and sessions without a worktree run in it.

The sidebar lists the sessions started from the launch checkout, plus any session working inside it (except in another repository whose checkout sits inside this one, such as a project folder inside a folder that is itself a Git repository: those are listed in their own checkout), and the sub-sessions of those wherever they work (one started in a new worktree stays under its parent). Run `deckhand` in the main checkout to see your usual list. Run it inside one of your worktrees and you get a separate list for that worktree. [All projects](#all-projects-l) (`L`) lists every checkout of every repository. One daemon serves every Deckhand you have open, in several terminals or several checkouts, so a session shows the same state in each of them. The task list (`b`) is the exception: it shows every checkout of the repository.

### All projects (L)

`L` lists your projects, whichever folder you opened Deckhand in, and you pick the one to work in. A project is a repository with all its checkouts, or a [plain folder](#plain-folders). The list takes the sidebar's place, starts on the project that is open (`here`) and updates live:

- **Projects** are one row each, with what waits on you (`! N` needs you, `◆ N` unread replies) and how many sessions run. Those with a session that needs you come first, then those with an unread reply, then the rest by name, with the ones where nothing runs last. Beside the list are the selected project's folder and sessions.
- **Opening a project**: `enter` goes on in it as if you had run `deckhand` there: its sidebar, tasks, notes, worktrees and Settings, with its own saved view. `L` takes you to any other. Quitting and running `deckhand` opens the folder you run it in, as always.
- **One project's sessions here**: `c` lists the selected project's sessions under it, worktrees' included, and hides them again.
- **Every session at once**: `*` lists every project's sessions, and `*` again only the projects. Sessions are ordered as in [sections by state](#organizing-and-inspecting-sessions), and `J`/`K` go from project to project.
- **On a session** you see its Preview. `enter` attaches to its agent, and detaching comes back to the list; the status line counts the sessions of that session's checkout. `→` opens its project with the session selected, in the checkout it was started from, since [each checkout has its own list](#checkouts-and-the-session-list). On an exited session `enter` does that too.
- **`!`** (or `;`) goes to the next session that needs you, in any project.
- **Search**: `/` finds a project by name, or sessions by title, agent and branch.
- **Finished sessions**: `f` adds exited sessions, then archived ones, then goes back to running ones.

- **A session in another project**: `n` opens the selected project on the new-session form.

Stopping, merging, notes and the rest act only in the project that is open. A project whose folder was deleted is listed while it has sessions to show, but can't be opened. What the list shows and the filter are kept until you quit.

#### Opening another folder, or a new one

`a` in All projects opens a folder that has no sessions yet, without leaving Deckhand. Type in its one field:

- **Part of a name** finds folders you opened before and Git repositories near your projects (up to two levels below the folder each one is in; only one in your home folder, leaving out Documents, Downloads and the like). Before you type, it lists those that are not projects on the list yet.
- **A path** from `/` or `~` lists the folders inside as you type; `tab` completes the selected one.

Under the list it says what `enter` does: a folder inside a repository opens the whole repository, and one outside any opens as a [plain folder](#plain-folders). A folder without sessions opens on the new-session form. It shows as a project once it has a session; until then it is suggested here.

**A new folder**: a path that does not exist yet, or the `+ name` row (beside the project that is open), makes one. `enter` asks, and `enter` again makes it, with a Git repository and an empty first commit, since a new worktree needs a commit to start from. `ctrl+g` makes it without Git, except inside another repository, where it needs its own. Only that one folder is made (its parent must exist), nothing that exists is changed, and nothing is deleted if a step fails. If Git cannot make the commit (no `user.name` and `user.email` set, say), the folder and its repository stay and the dialog says why. The commit runs no hooks and is not signed.

### Plain folders

Deckhand also opens in a folder that is in no Git repository, for scratch work. The folder you open is the launch checkout: its list holds the sessions started in it or working inside it (a Git repository inside it keeps its own), and new sessions and sub-sessions run in the folder itself, so several agents there share its files. Everything that needs Git is left out: there are no worktrees to choose in the new-session form, no Git tab, no merge (`m`), worktree manager (`W`), Git and pull request overview (`i`), orchestrators (`O`) or plans; those keys say why on the status line. The task list, notes, messages, Dev, shells and actions work as in a repository, and the folder has its own `deckhand.json` and trust in Settings (`C`). `deckhand new` from a session there starts its sub-session in the folder too; `--worktree new` and `deckhand do` are refused. Deckhand does not open in your home folder or in `/`, where everything below would be one list.

## Configuration

Deckhand reads its configuration from `~/.deckhand/config.json`. `DECKHAND_HOME` selects a separate state directory; [the isolated dev build](dev-build.md) manages one for preview testing.

Settings come from two layers with the same schema: your global defaults and a repository's `deckhand.json` (both below). In `deckhand.json` the keys are top-level, as in this example. In `~/.deckhand/config.json` the same object goes under `defaults`. Every setting is optional. Unknown keys, invalid values, empty commands and malformed JSON are rejected.

```json
{
  "defaultAgent": "claude",
  "defaultWorkspace": "new",
  "devCommand": "npm run dev",
  "setupCommand": "npm ci",
  "actions": {"test": "npm test", "typecheck": "npm run typecheck"}
}
```

| Setting | Effect |
| --- | --- |
| `defaultAgent` | `claude`, `pi`, `codex` or `agy` (Antigravity), preselected for new top-level sessions |
| `defaultWorkspace` | `none`, `new` or `existing`, preselected for new top-level sessions |
| `devCommand` | The Dev command (see [Terminal, Git and Dev panes](#terminal-git-and-dev-panes)), or a name → command map of processes that run side by side, such as a backend and a frontend (see [Several Dev processes](#several-dev-processes)); without one, Dev runs a command named `dev` |
| `setupCommand` | Runs in a newly created worktree before the agent starts |
| `actions` | Named commands offered by `r` |
| `worktree` | Where new worktrees go, what their branch starts from and is called, and what is symlinked into them; see [Worktree settings](#worktree-settings) |

- **Global defaults**: the `defaults` object in your user config (`~/.deckhand/config.json`). You wrote them, so they never need trust. If they are invalid, whatever uses them (new worktree setup, Dev, actions) reports the error. Settings (`C`) shows it too: `←` (the Global column), then `E`, opens them for repair.
- **Repository override**: one `deckhand.json` at the root of the repository's main checkout. It is read live, so uncommitted edits apply at once to every worktree of that repository. Copies of `deckhand.json` inside linked worktrees are ignored. Bare repositories have no main checkout and use global defaults only. The file is limited to 64 KiB and must not be a symlink.
- **Effective settings**: the global defaults, overlaid field by field by the repository override, but only while the override is trusted. `actions` merge by name, with the repository winning, and `worktree` merges per field (below). Untrusted, only global defaults apply. The exceptions are the repository's `defaultAgent` and `defaultWorkspace`: they only preselect the new-session picker, and you confirm them, so nothing runs. They apply untrusted too, and Settings shows them in effect without *needs trust*.

A sub-session's form preselects its parent's agent and directory instead of these defaults.

### Worktree settings

`worktree` describes new worktrees declaratively. A typical setup keeps worktrees beside the repository, shares heavy directories from the launch checkout and links private env files from one canonical place:

```json
{
  "worktree": {
    "location": "{repoParent}/worktrees/{name}",
    "symlink": ["frontend/node_modules", "frontend/.vercel", "backend/.venv"],
    "files": {
      "backend/.env": "{repoParent}/backend.env",
      "frontend/.env.local": "{repoParent}/frontend.env.local"
    }
  }
}
```

| Field | Effect |
| --- | --- |
| `location` | Template for a new worktree's path. Default: the state directory's `worktrees/{name}` (normally `~/.deckhand/worktrees/{name}`). An existing worktree at that path, or an existing branch of the new branch's name, is reused. |
| `branchFrom` | Where a new branch starts. `"current"` (default) is the launch checkout's HEAD. `"default"` is the repository's default branch as a local branch: origin/HEAD's target, else `main`, else `master`, and an error if none exists. `"origin"` runs `git fetch origin <default>` non-interactively with a one-minute timeout, then starts from `origin/<default>`; if the fetch fails, creation fails rather than using a stale ref. The new branch does not track `origin`. The base actually used becomes the session's base, so cleanup and creating a PR (`i`, then `c`, which passes it as `--base`) compare against it. A [stacked sub-session](#stacked-sub-sessions) starts from its parent's branch instead. |
| `branchName` | Template for the new branch's name. Default `"{name}"`. Placeholders: `{name}` (required; the sanitised worktree name) and `{user}` (your OS username, slugified), for example `"feat/{name}"` or `"{user}/{name}"`. Obviously invalid templates are rejected when the settings are validated. The expanded name is checked with `git check-ref-format --branch` at creation. |
| `symlink` | Paths relative to the launch checkout's root. Each is linked into the new worktree at the same relative path, pointing at the source's real path (an existing symlink is resolved). Missing sources are skipped. |
| `files` | Destination (relative, inside the new worktree) → source. Sources may use placeholders, be absolute or be relative to the launch checkout. Linked when the source exists, skipped otherwise. |

- **Placeholders** (in `location` and `files` sources): `{name}` (the sanitised worktree name), `{repo}` (the main checkout's folder name), `{repoParent}` (its parent directory), `{repoRoot}` (the main checkout) and `{home}`. A leading `~/` is your home directory. Unknown placeholders are rejected. `location` must contain `{name}` and expand to an absolute path.
- **Validation**: `symlink` entries and `files` destinations must be normalised relative paths (no `..`, `.`, leading `/`, trailing `/` or `.git`). At most 50 entries each.
- **Merging**: a repository `location`, `branchFrom` and `branchName` replace the global ones. `symlink` is the union (global first, duplicates dropped). `files` merge by destination, the repository winning. As with every repository setting, these apply only while `deckhand.json` is trusted.
- **When links apply**: only to a worktree Deckhand just created, never to a reused or selected one. Existing content is never replaced: a destination that exists and is not a symlink is kept, while an existing symlink is replaced. Parent directories are created inside the worktree. Deckhand refuses to go through a parent that leads outside the worktree. Skipped or failed links never fail the session; `i` lists them under **Worktree links**.
- **Cleanup**: a symlink holds no data of its own. Links (any untracked or ignored entry that is a symlink) never block safe deletion, and deleting the worktree removes the links, never their targets.

### Settings (C)

`C` opens one Settings screen for the current repository (the selected session's, else the launch checkout's), using the full width of the terminal. It is a grid: one row per setting, in five sections, and two value columns side by side, **Global (all repos)** and **This repo**:

```text
                       Global (all repos)          This repo
 General
❯ Default agent      ● pi                          —
  Default workspace    —                         ● new worktree
 Commands
  Dev command        ● npm run dev:all             npm run dev ⚠ needs trust
  Actions            ● fmt, test                   test ⚠ needs trust
 Worktrees
  Location           ● ~/Dev/worktrees/app/<name>  —
  Branch from        ● current checkout (built-in) —
```

- **General**: Default agent, Default workspace.
- **Commands**: Dev command (or the names of its processes), Setup command, Actions (the names).
- **Worktrees**: Location, Branch from, Branch name, Linked items (`worktree.symlink` plus `worktree.files`, as a count).
- **Agents**: Agent signals (`agent_hooks`), Notifications (`notifications`), [Scroll speed](#scroll-speed) (`scroll_speed`) and Plan confirmation (`plan_confirmation`: whether an orchestrator's plan waits for your answer, see [The orchestrator](#the-orchestrator)). These are global only: they describe your machine and your agent CLIs, not a project. They are stored in `config.json` itself (not under `defaults`), and a repository can never set them. Their This repo cell is empty and can't be selected. On these rows the cursor moves to Global, then returns to This repo when you leave the row. See [Lifecycle signals and notifications](#lifecycle-signals-and-notifications).
- **Deckhand**: Update check (`update_check`), global only like the Agents rows: whether the daemon looks for a new Deckhand release once a day. On unless set to off. Auto-archive (`auto_archive_days`), global only: after how many days untouched the daemon archives exited sessions marked done or merged (see [Organizing and inspecting sessions](#organizing-and-inspecting-sessions)); 7 unless set, 0 for off. See [Updating Deckhand](#updating-deckhand).

Each cell shows that layer's own stored value (`—` when it sets none). Templates show their expansion for this repository, with the template in the details box. `●` marks the value in effect, shown bold; a value the other layer overrides is dimmed. When neither layer sets a value, the Global column shows the built-in default in italics, for example *dev (built-in)*. A value this repository's `deckhand.json` sets while the file is untrusted stays in its cell with `⚠` (*⚠ needs trust* when there is room). The emphasis stays on what applies now. The value applies once you trust the file: you're asked the first time it runs, or press `T`. `defaultAgent` and `defaultWorkspace` apply untrusted too. Lists show a compact summary per layer: action names, or a count of linked items.

The cursor is a cell. `↑`/`↓` (or `j`/`k`) move between settings, `pgup`/`pgdn` and `home`/`end` jump and `←`/`→` (or `tab`) move between the columns. The column stays put while you move up and down. Settings opens on This repo, or on Global outside a Git repository or in a bare one, where only global defaults exist. Below 64 columns of width only the selected column is shown, with a *◂ Global | This repo ▸* indicator; `←`/`→` still switch it. The header shows the file's state (*trusted ✓*, *needs trust*, *not present* or *invalid*) and invalid global defaults. Rows are cut to fit, never wrapped, and the grid scrolls to keep the selection visible.

The box under the grid describes the selected cell in one line (two in narrow terminals). It names the cell's layer and file (`~` for your home) and how it relates to the other column: *overrides global*, *inherited by this repo*, *overridden by this repo* or *not set: inherits global*. For a built-in value it says what that means (*No Dev command is set, so d runs a shell command named `dev`.*). For an untrusted value it says *Applies once trusted — you'll be asked the first time it runs (or press T)*. A value the cell had to cut is shown there in full.

**Keys**: `enter` edits the selected cell, starting from that layer's stored value (an empty input shows the inherited value as a hint), and saves to that layer. `x` clears the cell after a confirmation, and the other layer (or the built-in default) takes over. `E` opens the selected column's raw JSON and returns to Settings. `T` opens the trust review and returns. `esc` closes Settings.

**Edit controls**: the control opens under the grid, titled *<Setting> · <Layer>*; `esc` cancels it.

- **Choices** (`↑`/`↓`, `enter` saves; `◉` marks the layer's own value): agent (`claude`, `pi`, `codex`, **Antigravity**), default workspace (no / new / existing worktree), and branch from (current checkout, default branch, fetch `origin/<default>` first). Location offers four: inherit (the global location when editing This repo, else Deckhand's default; removes the layer's own `location`), next to the repository (`{repoParent}/worktrees/{name}`), inside it (`{repoRoot}/.worktrees/{name}`, with a warning when `.worktrees/` is not gitignored) or **custom…** (a template). Each location shows the path it resolves to.
- **Text** (one line; `←`/`→` and `home`/`end` move, `ctrl+a`/`ctrl+e` go to line start/end): Setup command, Branch name (with an example for `my-task`) and a custom location (with a preview). Invalid values show the error inline and keep the input open.
- **Actions** (`enter` on the Actions cell): that column's actions only, name → command, with the other layer's actions dimmed underneath as context. Actions are named shell commands you run with `r` on a session. They run in that session's worktree and show on its Terminal tab. `enter` edits the command, `a` adds one in two titled steps and `x` removes it.
  - *Step 1 of 2: name*: letters, numbers, spaces and `_ . -`, starting with a letter or number, up to 48 characters (`test`, `lint frontend`, `db.migrate`). It is checked as you type (*can't start with a space*, *can't contain "/"*, …), and `enter` keeps the step open while it is invalid. It also says what saving does: *adds a new action to this repo*, *replaces the existing test action (this repo)* or *overrides the global test action in this repo*. A layer holds at most 30 actions; at the limit the step says so.
  - *Step 2 of 2: command for <name>*: runs with your shell (`$SHELL -ic`) in the session's worktree, like typing it in a terminal, so `&&`, pipes, `cd` and env vars work. For example `npm test`, `cd backend && .venv/bin/pytest -x` or `make lint`. It must not be empty (at most 8192 characters).
- **Dev command** (`enter` on the Dev command cell): a list of what Dev runs in that column, the other layer's shown dimmed underneath while this one sets none. With nothing set it holds only **+ Add a process**. Adding or editing a process takes two steps: its command, then its name, pre-filled from the command when adding (`cd frontend && npm run dev` → `frontend`, `python3 server.py` → `server`) and with its own name when editing, so `enter` twice keeps the suggestion. One process is the [Dev command](#terminal-git-and-dev-panes); more run as [several Dev processes](#several-dev-processes). `x` removes one. A layer holds at most 8, and one layer's Dev replaces the other's whole. Settings saves `devCommand` as a name → command map; a plain command you write by hand still works, listed under its derived name.
- **Linked items** (`enter` on the Linked items cell): the untracked and ignored entries of the main checkout (`git status --ignored=matching --untracked-files=normal`, so directories collapse; at most 200, then "+N more"). Sizes are computed in the background (`…` while pending, `?` when unknown or too slow), and symlink targets are shown. Configured entries are marked as link, with the layers that list them. Configured entries that no longer exist show as "missing in checkout". Everything else is suggested. Dependencies and env files (`node_modules`, `.venv`, `venv`, `vendor`, `.vercel`, `.env`, `.env.*`, `*.env`) are suggested as link. Build output, caches and clutter (`dist`, `build`, `out`, `coverage`, `.next`, `.turbo`, `.cache`, `__pycache__`, `.pytest_cache`, `.DS_Store`, `*.log`) and everything else are suggested as skip. `space` toggles link/skip, `a` adds a path that isn't listed, and `enter` saves the column's `worktree.symlink`. Its own entries keep their order, and entries the other layer links stay linked. `worktree.files` entries are listed read-only: edit them in the raw JSON.

Each confirmed edit saves immediately through the same safe save as the JSON editor, preserving every other key. The status line says where it saved and what happened to trust: *Saved Dev command to this repo · still trusted*, *· created and trusted* or *· review required (the file had changes you haven't reviewed)*. Global saves never involve trust. A file that changed on disk since Settings read it rejects the edit; Settings reloads and says what was not saved.

**Raw JSON editor** (`E`): a missing file opens from a starter draft, and nothing is written until `ctrl+s`. `ctrl+f` formats the JSON. Malformed JSON can be opened for repair, and the repository file keeps its permissions. `esc` or `ctrl+c` returns and asks before discarding edits. A second `ctrl+c` at that prompt, or `ctrl+c` while a save is in flight, quits the UI (unsaved edits are lost).

Saving never runs anything or commits. Edits you make in Deckhand keep `deckhand.json` trusted if it was trusted (or new); changes from outside need review (see [Trust](#trust-inline-review)).

### Trust (inline review)

A repository's `deckhand.json` is trusted by its exact content. A repository without one has nothing to trust. Trust gates running, not seeing or choosing: every list shows every option, and you're asked when something from the repository is about to run. Deckhand then shows its exact bytes inline, with what is about to run on top:

- **New sessions** (`n` and `N`) open the picker at once, with the repository's `defaultAgent`/`defaultWorkspace` preselected even untrusted. Only confirming a new worktree that would use untrusted repository parts reviews first: its `setupCommand` or `worktree` location, branch or link settings. `enter` trusts and creates, `s` creates with global settings only and `esc` returns to the form. No-worktree and existing-worktree sessions never ask.
- **Actions** (`r`) lists the global and all repository actions. Untrusted repository ones are marked *· needs trust*. Choosing one reviews first: `enter` trusts and runs it, `s` cancels that run (or runs the global action of the same name, if there is one) and `esc` returns to the list. Global and trusted actions run at once.
- **Starting Dev** (`D`, or one of its processes from `T` on the Dev tab), when the override defines a `devCommand` (one command or several processes): `enter` trusts and starts it, and `s` starts the global (or built-in) Dev command instead.
- **Retrying setup** (`s` on a session whose setup has not completed), when the override defines a `setupCommand`: `s` in the review retries without it.

`esc` always backs out without running anything. In Settings (`C`), `T` opens the same review. Tabs are shown as spaces, and invisible or bidirectional characters as `<U+XXXX>`.

- Trust lives in your user `config.json`, never in the repository. It is keyed per repository: by its main checkout, or by its Git common directory for bare repositories. It keeps the 20 most recently trusted fingerprints, so any change to the bytes needs a fresh review, except your own edits made in Deckhand (next point).
- **Edits you make in Deckhand keep the file trusted if it was trusted (or new); changes from outside need review.** A save through Settings, its Actions and Linked items editors or the raw JSON editor (`E`) trusts the new bytes in two cases: the version it replaced was trusted, or there was no `deckhand.json` to review. The check uses exactly the bytes you edited from (the save's revision check), so a file changed since you last trusted it does not carry over. The status then says *review required (the file had changes you haven't reviewed)*, and you're asked once, with the whole file shown. Edits from outside Deckhand (your editor, `git pull`, an agent) always need a review.
- A trust request is checked against the reviewed fingerprint. If the file changed after you opened the review, the request is refused and the review shows the new bytes.
- The daemon enforces trust independently of the prompt: untrusted repository setup, Dev and action commands never run.

> [!WARNING]
> Trust is permission to run these strings, not a sandbox. Commands run as you, with your files and environment. Cancellation and timeouts signal the command's process group, but background processes a command detaches are not tracked.

### Setup and actions

- **Setup** runs only for sessions that create a new worktree, before the agent launches, with a ten-minute timeout. While it runs, Preview shows the most recent output. If you continued without trusting the override, only the global `setupCommand` (if any) runs. If the override changed after review, setup does not run and the session says so. If setup fails or you cancel it (`x` or `X` while starting), the worktree is kept and the agent is not started. `s` retries setup with the current effective settings, reviewing first if needed. Sessions in an existing worktree or the current directory never run setup.
- **Actions** (`r`) run a named command from the effective settings in the session's worktree, in a process of their own. They never run in your shell or in Dev, so a running dev server is untouched. `r` lists them, and the last one's output shows under the list, live while it runs (newest at the bottom; `J`/`K` scroll it), with its state on its row: `● running`, then `✓ exit 0` or `✗ exit 1`. `enter` runs the selected action and the list stays open on its output; on the running one, `enter` (or `o`) opens it full screen. Every session in that worktree shares it, whether or not the session's agent is running. One action runs at a time per worktree, and nothing is queued: running another while one runs is refused. `x` twice on the running action's row stops it. Its output and exit code stay until the next action replaces them. Deckhand keeps only the last action's, so the other rows show none. Actions never show on the Terminal tab, which is only your shells.
- **New worktrees** are created with `git worktree add` at the effective `worktree.location`, using `branchFrom` and `branchName`; `worktree` links are applied afterwards.
- If a new worktree could not be registered, the session can't be restarted in the original checkout; create a new session instead.

Known limitation: a `deckhand.json` that is not valid UTF-8 can't be opened in the editor; fix it outside Deckhand.

## Cleanup

When you stop a worktree session with `x`, Deckhand inspects the worktree before offering deletion, and checks again at deletion time. `x` asks before stopping any session and can delete the worktree and its branch too. `X` force-stops and never deletes anything; it asks too, with the force kill chosen, so one `enter` confirms.

- **Structural protections can never be overridden**: the main checkout, the session's launch checkout (where you ran `deckhand` when you created it), a worktree used by another active session, sessions without a worktree, a worktree Git no longer lists and (when deleting the branch) `main`/`master` or a branch that changed since inspection. Deletion is not offered for them.
- **Data that blocks safe deletion**: modified or staged files, untracked files and ignored files other than `node_modules` (for example `.env` or build output). Entries that are symlinks (for example links from [worktree settings](#worktree-settings)) do not count. Commits matter only when the branch is deleted too or HEAD is detached. Then commits not reachable from any other local branch or remote-tracking ref block deletion. If any of this can't be determined, deletion is blocked.
- Typing `DELETE` authorises data loss and overrides every data check above, including dirty files. `esc` in that prompt goes back to the choices. Force-stopping with `X` does not authorise data loss.
- Git evidence is local: there is no implicit fetch, so unknown upstreams stay conservative. A squash merge leaves the branch's commits "unmerged" as far as Git knows. So the merged marker (`✓`, see [Merging and done](#merging-and-done)) records the commit that was merged: Deckhand's own merge, a kept conflicted one or the head of a PR found merged. Marking a worktree merged by hand with `M` records none, since Deckhand can't verify it. That commit and its ancestors count as integrated when deleting the branch. Commits made after it still need `DELETE`, and clearing the marker (`M`) makes them all count again.
- A failed removal is reported as **Worktree retained…** with the Git error; it never silently succeeds.
- Deleting a worktree sends nothing anywhere. Deleted unmerged, the lines its sessions are on stay where they are on the list, with nobody on them, marked *tried in ⎇ branch*; their steps stay under them. The confirmation says so when there are any: `If deleted: ◆ <line> goes back to the list marked tried`.

Deletion applies to the worktree, not just the stopped session. Every session that was in it (including sessions that joined it with **Existing worktree**, and sub-sessions) can no longer be resumed or merged, and its Terminal, Git and Dev tabs say the worktree was deleted. A worktree created later at the same path is a new one: those sessions don't join it, and it starts without their markers.

Review and stage changes in the Git tab (`g`, see [Git changes](#git-changes)); attach lazygit there (`o`) for commits and everything else.

### Worktrees (W)

`W` lists every worktree of the repository in the right pane. It shows Git's list, including worktrees made with `git worktree add` (marked *not from Deckhand*), plus worktrees Deckhand had that Git no longer lists. It runs merge detection first. Then it checks each linked worktree (up to 60, four at a time) for what deleting it with its branch would lose (the same inspection as `x`), its last commit and its commits not in the default branch (local or `origin/`, never fetched). Groups:

- **Merged · safe to delete**: merged (Deckhand's merge, found merged into the default branch, a merged PR or `M`), or clean with no commits beyond the default branch. Deleting it with its branch loses nothing.
- **Merged · has leftovers**: merged, but something is still there: uncommitted, untracked or valuable ignored files, commits made after the merge or work that is not verifiably merged (for example a squash marked with `M`).
- **In progress** and **Idle**: not merged. Idle means nothing running and no commit, session or record activity for 14 days.
- **Missing**: Git lists it but the directory is gone, or only Deckhand's record is left.
- **Main checkout**: listed last for its sessions, never deleted.

Each row shows its sessions (or how many run), changed files, commits of its own and age. The details below the list name the sessions, the path and what deleting it would lose. `enter` selects its session, `M` sets or clears the merged marker, `E` opens it in your editor and `R` checks again. `/` searches by branch, path and the names of its sessions: each group lists only its matches and counts them, and the search takes the status line. `esc` clears it. While a search is on, `x` on the **Merged · safe to delete** heading says to clear it first, since it would delete the whole group.

`x` asks first: delete the worktree and keep its branch, or delete both. Deleting an unmerged worktree names the lines of its sessions that go back to the list marked tried (see [Cleanup](#cleanup)). Deleting both is offered first for merged work, and never applies to `main`, `master` or the default branch. Sessions still running in it are named in the confirmation and stopped before anything is deleted. Deckhand then checks again, since they may have written files. The data checks are those of [Cleanup](#cleanup): anything that would be lost needs `DELETE` typed. Never deleted from here: the main checkout, this Deckhand's launch checkout, the launch checkout of another open Deckhand, a locked worktree and one with a session still starting. `x` on a missing worktree does what its state allows, and you don't choose. It is pruned (`git worktree prune`; its branch stays) while Git still lists it, or forgotten when only Deckhand's record is left.

`x` on the **Merged · safe to delete** heading (not on a row) deletes every worktree in the group and its branch. One confirmation lists them and the sessions it stops. Each is checked again on its own, and any that fail are named.

After a deletion, the worktree is marked deleted for every session of it (as with `x` on a session), and its exited sessions are archived. They can't be resumed, and `f` `A` shows them with their notes, still readable.

## Merging and done

`m` merges (or squash-merges) the worktree the selected session works in into the branch of the [launch checkout](#checkouts-and-the-session-list), or a [stacked](#stacked-sub-sessions) worktree into its target's branch, in the target's worktree, without committing, so you review and commit the result. A sub-session started in its parent's worktree has no worktree of its own, so `m` on it merges that shared worktree, as `m` on its parent does. The confirmation offers **Merge**, **Squash merge** and **Cancel**, and shows, before anything runs:

- `Into <branch> · <path>`: in yellow when the target is not the repository's main checkout or not on its default branch, so a surprising target stands out.
- The commits that would be merged (count, then each one's short hash, age and subject, up to 100 before `+N more`) and the diff stat of `<target>...<source>`. A long list scrolls with `J`/`K`.
- `N uncommitted files` when the worktree has uncommitted (or untracked, not ignored) files, with a toggle that is on by default: `☑ commit them first ("<session title>")`. `space` switches it; off, they stay in the worktree. On, Deckhand runs `git add -A` and `git commit -m "<session title>"` in the worktree first, and your Git hooks run. If that fails, its output is shown and nothing is merged. A worktree with only uncommitted work is merged this way.
- The lines the merge ticks: `◆ <line> will be ticked`, the line of each session in the worktree (see [Tasks](#tasks)).
- The open steps under those lines, on a row of their own: `↑ 2 open steps move up to <the line above | the backlog> · space keeps them under the line`. They move out of the ticked line, beside it, marked *left open in ⎇ branch*. `space` or `enter` on that row switches it to `☑ keep 2 open steps under the line`. The result says how many moved (`· 2 open steps moved up`).
- A warning when the target has uncommitted changes in files the merge would touch, since Git would refuse or mix them. Unrelated uncommitted files are fine. A merge, rebase, cherry-pick or revert in progress in the target (or unresolved conflicts) is named, and the merge is refused until it is finished.
- The notes, which give way first when the pane is short.

`t` in the confirmation chooses another target. It lists the repository's other checkouts that are on a branch: the main checkout and every other worktree, each with its branch and path. A stacked worktree's target comes first (`its target`), then the launch checkout, then the main checkout; one where an agent is working says so. `j`/`k` move, `enter` merges into that checkout instead and previews it again, and `esc` goes back. A branch that is checked out nowhere is not offered, because the merge is left uncommitted in a working tree for you to review. If Deckhand was started inside the worktree being merged and it is stacked on nothing, there is no default target, so the confirmation opens on this list.

For a stacked worktree, the merge goes one hop at a time:

- `Into feature → main`: the branch this merge goes into first (bold), then where that one merges after it (muted). Merging into its own target is not shown in yellow. After `t` chooses another checkout, the line names that one alone.
- `⚠ <session> is working in <branch>; merging waits until it is idle` when an agent in the target's worktree is working. Deckhand refuses the merge until it is idle, so it doesn't change files under a running agent. The same applies to any merge into a linked worktree, from the confirmation or not.
- **Not in this branch yet**: merging a worktree that has worktrees stacked on it lists the ones not merged into it yet, each with how many more are stacked under it (`Login UI (+1 under it)`) and where it will merge afterwards. Nothing is blocked: they move one hop up when this merge is done.

`M` marks a stacked worktree merged into its target's branch.

On conflicts, one small view lists the conflicted files and offers two keys. `enter` (or `esc`) keeps the merge in progress, with conflict markers in the files, and marks the worktree merged now. Resolve the conflicts in your editor or the Git tab's Merge Conflicts group, then commit. `x` aborts it with `git merge --abort`. A squash is not tracked by Git as a merge, so for a squash Deckhand restores the target with `git reset --merge`, keeping your unrelated uncommitted edits. It does that only for a squash it started itself on an unchanged HEAD; otherwise it refuses and says so.

`✓` (merged) belongs to the worktree: every session in a linked worktree shows it, and `M` from any of them sets or clears it. It is also set by itself when the branch was merged outside Deckhand. That means its tip is in its target's branch, for a [stacked](#stacked-sub-sessions) worktree whose target is still there, or else in the default branch (local, or `origin/<default>` as last fetched; Deckhand never fetches) and it has at least one commit of its own beyond where it started. A fresh branch, or one only fast-forwarded to a newer main, never counts. `i` → `P` finding its PR merged also sets it (GitHub squash merges included). This is checked at daemon start, every five minutes, whenever `i` runs and when a Deckhand window opens, and within about ten seconds of a branch merges land in moving: the default branch (local or `origin/`, after a pull or fetch) or the branch a stacked worktree merges into, so a sub-session its parent's agent merged with Git shows as in at once. A commit on any other branch triggers nothing. A squash merge done with Git, or on GitHub, is not something Git can see: `i` then `P` finds it through its PR, and `M` marks it by hand. It never unmarks, and after `M` clears a found marker it stays cleared until the branch gets new commits. Sessions in the main checkout have nothing to merge: `M` says so and points at `space`.

`space` marks any session done (or not done): `☑` in its row, a muted title and `☑2d` (done 2 days ago) after the branch in the details. It is independent of merged (a worktree session can be both) and of archiving; handoffs mention it. If an older Deckhand marked a main-checkout session merged with `M`, it shows as done instead.

**Sub-sessions too**: after `space`, `A`, `backspace` or a stop (`x`, `X`) on a session whose sub-sessions it would change, the status line offers to do the same to them (`Marked done: auth · y marks its 2 sub-sessions done too`). `y` does it to every sub-session at any depth that it would change, collapsed and hidden ones included: the ones not done yet (or done, for not done), not archived yet (or archived), the exited ones for `backspace`, the running ones for a stop. A stop keeps their worktrees and branches. The offer stays on the status line until your next key; any other key lets it go (and does what it does). If some fail, the status says how many it did (`Archived 2 of 3 sub-sessions: …`).

## Organizing and inspecting sessions

- **Archiving**: `A` archives or unarchives a session without stopping it. The footer offers it for exited and archived sessions, and archiving from the active view says where the session went.
- **Auto-archive**: the daemon archives an exited session you marked done (`☑`) or whose worktree is merged (`✓`) once it has been untouched for a week (the latest of its last change, being marked done and the merge). It checks at start and every five minutes, and logs each one in `daemon.log`. A session with a sub-session still running waits for it. Sessions that only exited stay in `e` exited until you archive them. `f` `A` lists the archived sessions and `A` brings one back. The days are **Auto-archive** in Settings (`C`, `auto_archive_days` in config.json): off, 3, 7 (the default), 14 or 30.
- **Removing**: `backspace` archives an exited session; nothing is lost, and `f` `A` shows the archived view. `backspace` on an archived session removes it for good, and always asks first: `enter` removes it, `esc` keeps it. Its note moves to `notes/trash/` (see [Notes](#notes)). When something is still open in it (all but its ticked checkboxes), the confirmation shows it in full: `enter` moves it into the note of the session's line first (made for it when it has none), and `x` removes the session without moving it. Its line, when open, stays on the list with nobody on it, marked *tried* unless its worktree was merged.
- **Sections**: by default the sidebar lists sessions in your own order, the tree as you arranged it, where `c` collapses sub-sessions. `V` switches to sections by state and back; the choice is kept per repository. In sections the sidebar lists sessions each under a header with its count: **Needs you** (a question, a permission prompt, a failure or a usage limit), **Unread** (a finished reply you have not read), **Working** (the agent's turn, or, shown `◐` and read as *background*, sub-agents or a background process still at work after a turn whose reply you read), **Idle** and **Exited**. Empty sections are left out. **Needs you** and **Unread** list the session that has waited longest first, so a new one joins at the bottom. **Idle** lists the one that went idle last first (the later of reading its reply and its agent stopping), so a reply you just read moves to the top of Idle; a parent counts the sub-sessions listed under it, so one whose sub-session just went idle is not left below sessions idle for less long. **Working** and **Exited** keep your order (`J`/`K`); in the other sections `J`/`K` only say they are ordered by time. The time order is only how the sections list sessions: your own order is never changed by it. A move shows at once and is saved once you stop moving (about half a second later, or straight away when you quit or attach), so a run of moves is one write. Your order is one order for every checkout: each Deckhand shows the sessions it lists in it, and a new session goes last. A sub-session sits indented under its parent when both are in the same section; otherwise the sub-sessions its section lists are indented, with their `↳` or `⑂`, under a muted line naming the parent (`auth refactor ┄┄┄`), which you can't select. The selected sub-session's details say whose it is and how that one is doing (`↳ sub-session of auth refactor · working`, `⑂ fork of …`). When the list scrolls, the selected section's header, and the line naming the parent above a run of sub-sessions, stay on top. A "more" line (`↑ 12 more`, `↓ 3 more · ! 1`) shows only on a side with sessions out of view, and the selected session's details stay at the bottom of the sidebar. A list that scrolls keeps as many rows for the details as most listed sessions use, so it stays put while you move through it; while a session with more details is selected, they take the rows they need from the bottom of the list. `c` folds the **Exited** section to its header (`Exited 4 ▸`, `▾` while open) and back; the selected session stays listed until you move off it, so one that exits under you doesn't vanish. Searches and filters other than active and all show every exited session. The fold is kept per repository.
- **Filter**: `f` opens the filter menu at the top of the sidebar, listing each filter with its key and how many rows it would list. One key picks it: `a` active, `w` working, `!` attention, `e` exited, `d` done, `A` archived and `*` all. So any filter is two keys away (`f` `w`), and `f` `f` goes back to active. `j`/`k` show each filter as you move, `enter` keeps it and `esc` restores the one you had. **Active**, the default, lists open work: every unarchived session of a tree in which some session is not finished. A session is finished once it has exited and is marked done (`space`) or its worktree is merged (`✓`). Until then it stays, however it ended, so it can be picked up again (`s`); a running session marked done stays until it exits. A finished tree leaves the active view for **Done** (`f` `d`); after a week untouched, [auto-archive](#organizing-and-inspecting-sessions) moves them on to archived. A search from the active view looks through every unarchived session. **Exited** (`f` `e`) lists every unarchived exited session, done or not. **Working** lists the sessions whose agent is busy: its turn, or background work after it (`◐`); a running view saved by an older Deckhand opens as working. **Attention** (and `!`, and the header's `! N`) counts a session that has exited only when it failed, was interrupted or its setup did not finish, and it is not marked done: what it last showed before exiting no longer counts, so one stopped mid-question does not wait on you. Marking an exited session done also clears its unread reply (`◆`). Inside a tree it lists, every sub-session is listed, and `c` hides the exited and done ones; the top of a tree listed only for its sub-sessions is dimmed. A session you stop or mark done stays listed until you move off it. Going to a finished session (from the list of tasks, the Worktrees screen or a message) switches to done. The sidebar header names any other filter (or a search) in cyan with its `shown/total` count, and shows `! N` when N sessions need you. `!` selects the next of them (sessions blocked on you first, then unread replies), switching to the attention filter and clearing any search.
- **Unread replies**: when an agent finishes a turn, its reply is unread: `◆` before the title, the title bold, counted as `◆ N` in the sidebar header and the attached status line. Attaching to the agent reads it. `u` marks it unread again so you can come back to it, or marks it read without attaching. The daemon keeps this (the session's `replyReadAt`), so every Deckhand UI and the status line agree, and it survives restarts. A new reply is unread again.
- <a id="relaunching-is-not-activity"></a>**Relaunching is not activity**: a session relaunched (`s`, restarting it on a new agent version, resuming it after the daemon restarted) shows what it showed before until something really happens in it. A reply you had not read stays unread, from when its turn ended, with its `said:` line. A session that waited on you (a question, a permission or a plan) is listed in **Unread** rather than **Needs you**, since the agent no longer asks after a relaunch, from when it started waiting; its details say `was waiting on you before the restart` and what it asked, when that is known. Either stays so until you read it (attach, or `u`) or the agent starts a new turn. An idle session keeps the time **Idle** orders it by (when it went idle), however long its agent takes to boot, and its details count its idle time from then. So each section lists its sessions as before the relaunch. The agent starting up (its `SessionStart` hook, an interrupt, its idle prompt) changes nothing; a working signal, an ended turn, a question, or, without signals, its screen getting busy once it had settled, does. `S` starts a new conversation and carries nothing over.
- **Selection after an action**: a session that stops matching the view while you are on it (marked done after it exited, in the active view; answered, in the attention view; hidden by a collapse) stays listed until you move off it. One archived or removed leaves at once, and the session listed below it is selected, or the one above it at the end of the list, never the top of the list.
- **Search**: `/` searches title, the session's note, the title of the line it is on, agent, branch and path. `enter` keeps the query; `esc` clears it. Matching children keep their ancestors visible for context, and searches and the working, attention, exited and archived filters show matches inside collapsed trees. A search from the active view looks through every unarchived session, finished trees too.
- **Persistence**: selection, per-session tabs, collapsed parents and each partly collapsed one's step, the view (`V`), filter and search persist per repository in `ui-state.json`.
- **Terminal title**: Deckhand titles its terminal `deckhand · <repository>`. Quitting gives the terminal its previous title back where the terminal supports that.
- **Notes count**: the Notes tab reads `✎ a:Notes ☐ N` while the notes it shows (the session's and its worktree's) have open checklist items.
- **Sidebar width**: until you choose one, the sidebar is fitted to the sessions: 30% of the terminal, or less when every listed row fits in less (never under 24 columns). It is measured at launch and when the terminal is resized, not as sessions come and go. `<` and `>` move it 2% of the terminal from where it is (15% to 50%) and save that share as yours, for every repository, as `sidebar_width_percent` in `~/.deckhand/config.json`; from then on it is used exactly, even when titles need more or less. `=` forgets it and fits the sidebar to the sessions again.
- **Inspecting**: `i` shows the worktree's branch and HEAD, changed and untracked counts, diff size, the base comparison and the cached upstream ahead/behind. `↑`/`↓`, `j`/`k` and `pgup`/`pgdn` move through it, and `esc` closes it. Inside it, `P` asks the optional `gh` CLI for PR and check status, `b` opens the PR (https URLs only), `c` creates a PR and `g` opens the Git tab. Missing tools, auth or network are reported without blocking local use. Reopen `i` to refresh.
- **Creating a PR**: `c` first asks: *Push <branch> to <remote> and open GitHub's new-PR form in your browser?* Only `enter` proceeds; `esc` cancels. Deckhand then runs `git push -u <remote> <branch>`, never forced. The remote is the branch's upstream remote, else `origin`. Then it runs `gh pr create --web --head <branch>`, or `gh pr view --web` if an open PR already exists. `--base` is passed only when the session's base branch exists on that remote (for example `origin/main`); otherwise `gh` chooses. It refuses a detached HEAD, `main`/`master`, the session's base branch, sessions without a worktree branch and a branch that changed since you confirmed. Prompts are disabled and stdin is closed, so it never waits for input; push and `gh` failures are shown as errors. Press `P` afterwards to see the new PR.

## Typing to an agent in the Preview

To answer a question, approve a permission or type a short prompt, you don't need to attach: press `→` on a running session's Preview tab. Every key now goes to the agent, `esc` and `ctrl+c` included, and the Preview shows the agent's screen in its own colours, with its cursor (so an input method composes in place). The right pane's border, a filled `typing to the agent` badge and the dimmed sidebar (all but the selected row) show you are in it. `ctrl+]` or `ctrl+space` returns to the session list, the same keys that detach, and so does `h` pressed twice within 0.3 s after a 0.4 s pause in typing (a lone `h` then reaches the agent once that time is up, or with the next key; mid-typing, `h` `h` is text, as in *withhold*); a reply the agent finished meanwhile counts as read, as after detaching. The first `ctrl+c` of each stint says in the status line that it went to the agent. Selecting another session, or the agent exiting, also returns; then keys you were still typing are held back until a 0.75 s pause, so the rest of a sentence can't run list commands.

The agent keeps its size (its PTY is already sized to the Preview), so nothing redraws on the way in or out. Pastes reach it as one paste. The mouse wheel scrolls as it does outside (see [Scroll speed](#scroll-speed)); sideways scrolling is ignored. `enter` (or `o`) still attaches full screen, for long sessions or anything the Preview is too small for.

To copy from the agent's screen, drag across it with the mouse. While you type to the agent, Deckhand turns on mouse reporting so the wheel reaches it, and that stops most terminals selecting text themselves; so Deckhand selects instead, inside the Preview only, never the sidebar beside it. Press in the agent's screen and drag: the selection runs from that character to the pointer, line by line as a terminal selects, and shows reversed. A drag past the Preview's edge stops at the edge. When you let go, the text is copied to the clipboard, each line's trailing spaces trimmed, and the status line says `Copied 3 lines` or `Copied 42 characters`, or why it couldn't copy. Deckhand copies with `pbcopy` on macOS; on Linux with `wl-copy` (under Wayland), else `xclip`, else `xsel`, so one of them must be installed. A plain click clears the selection and copies nothing. So do a key, leaving, or the agent redrawing the selected text. Clicks don't reach the agent, and there is no double-click word selection or scrolling while you drag; it selects what the Preview shows, so scroll first.

Only the UI typing to an agent gets its colours: another UI watching the same session keeps the plain preview.

`→` on the Terminal tab does the same for the shell it shows: keys go to that shell, it shows its colours and cursor, and `ctrl+]` returns. It ends by itself if the shell exits or you switch away from it.

## Terminal, Git and Dev panes

Terminal (your `$SHELL`), Git (the Changes view, plus `lazygit` on `o`) and Dev belong to the session's worktree, or, for sessions without a worktree, to the checkout they run in. Every session in the same worktree sees the same shell, the same changes, the same lazygit and the same Dev command. Attaching (`o`) from any of them opens that one process, also after the session's agent has exited. Git state belongs to the worktree too, so agents sharing a worktree see the same changes.

- **Starting and stopping**: the shell starts the first time you view the Terminal tab, and lazygit the first time you attach it. One that exited (`exit`, `q`) starts again the next time you view (Terminal) or attach it. They stop when the worktree is deleted, when the worktree's last session is removed or when the daemon stops. While a new worktree is still being created, these tabs say so; a deleted worktree has none, for every session that was in it.
- **Restarting a stuck shell**: stopping a session (`x`, `X`) leaves the shell running, since other sessions in the worktree share it. When something is stuck in it and `ctrl+c` doesn't help, press `T` (the shells), select the first shell's row (**Shell**, or **Shell 1**) and press `x` twice. Deckhand closes the shell and everything running in it, background jobs included (not a process that already detached itself from the shell). Whatever ignores the hangup is killed 2 seconds later. Then a fresh shell opens on the Terminal tab. Every session in the worktree gets the new shell; Dev and actions keep running. A Deckhand attached to the shell full screen (`o`) is returned to its session list first, with its terminal restored, and `o` attaches to the new shell.
- <a id="several-shells"></a>**Several shells**: press `T` and choose **+ New shell** to open another `$SHELL` in the worktree, up to 4. The Terminal tab shows only your shells, one at a time, named `shell 1`, `shell 2`, … in its header: `v` shows the next one, `→` types into the one shown and `enter` attaches it; the footer says which `v` shows next. Every session in the worktree sees the same shells. An extra shell that exits (`exit`) is gone; `x` twice on its row in `T` closes it, stopping everything running in it. `enter` on a shell's row shows it. The first shell can't be closed, only restarted (`x` twice), and comes back on the next view.
- **Dev command**: press `D` to start or stop it, from any tab: you stay on the tab you're on. `d` shows the Dev tab and its output. `enter` opens Dev full screen only while it runs. Starting or stopping it from any session of the worktree acts on that one process. It keeps running after the agents exit (exited sessions still show it, attach to it and stop it). It runs until you stop it, delete the worktree or remove the worktree's last session, or until the daemon stops. The sidebar shows `▶` on the worktree's first row while it runs, and a muted `▶` on every other session that shares it.
- **Setting the command**: set `devCommand` in Settings (`C`), or by hand. In `deckhand.json` it is a top-level key:

  ```json
  {"devCommand": "npm run dev"}
  ```

  In your user `config.json` it goes under `defaults`, like every per-project setting: `{"defaults": {"devCommand": "npm run dev"}}`.

  With no Dev command set, Dev runs a literal `dev`. The older top-level `dev_command` still works, but only in the user `config.json` (never in `deckhand.json`): it is used when the global defaults set no `devCommand`.

### Several Dev processes

A project with a backend and a frontend (or a worker, a database, a tunnel) can run them all as Dev, each in its own process, with no tmux or wrapper script. Make `devCommand` a map of names to commands, in Settings (`C`, `enter` on the Dev command, then **+ Add a process**) or in `deckhand.json`:

```json
{
  "devCommand": {
    "backend": "cd backend && source .venv/bin/activate && exec python3 main.py",
    "frontend": "cd frontend && exec npm run dev"
  }
}
```

Each command runs with your shell (`$SHELL -ic`) in the session's worktree, so `cd` into a subdirectory first. Names follow the action rules (letters, numbers, spaces, `_ . -`), and a layer holds at most 8.

- **Starting and stopping**: `D` starts every process and stops them all. Like a single Dev command, they belong to the worktree, are shared by its sessions and keep running after the agents exit. The sidebar's `▶` and the tab's dot show while any of them runs.
- **The Dev tab** splits into one cell per process, each with its name, command and state (`● live`, `✓ exit 0`, `✗ exit 1`, `○ stopped`) over its live output. They sit side by side while each column is at least 40 wide, otherwise stacked. `v` selects the next process (`▸` marks it), and `enter` opens the selected one full screen; Deckhand selects it again when you come back.
- **One at a time**: `T` on the Dev tab lists the processes. `enter` starts a stopped one alone (reviewing an untrusted repository `devCommand` first, as `D` does), or shows a running one on the Dev tab; `x` twice stops it and leaves the others running. To restart one, stop it, then `enter` (it waits for the old process to exit, so its port is free). With a single Dev command, `T` says `D` starts it.
- **One worktree at a time**: see below; it applies to processes as a whole.

### Dev in one worktree at a time

Every worktree of a repository runs the same Dev config, so its servers want the same ports. Dev therefore runs in one worktree of a repository at a time: starting it in one worktree (`D`, or a process from `T` on the Dev tab) first stops it in the repository's other worktrees, and the status line says where (*Started Dev · stopped it in fix-login*). Other repositories are not affected.

## Scroll speed

While attached, and while you scroll the preview, Deckhand scales trackpad and mouse-wheel scrolling by the scroll speed. Pick it in Settings (`C` → **Scroll speed** in the Agents rows: 0.5, 1, 2 or 3, or **custom…** to type any number from 0 to 3). It is saved immediately and applies to both. Or edit the user config directly:

```json
{
  "scroll_speed": 1
}
```

The default, `1`, passes every wheel event on as your terminal sends it. Lower values scroll slower and `0` ignores vertical wheel events; values up to `3` scroll faster (each event is sent several times). Whole numbers scroll most evenly: Deckhand can only pass on whole wheel events, so a speed like `1.5` sends one, then two, in turn. Below `1`, the first notch of a scroll always moves, and a pause or a change of direction starts over, so a short flick never does nothing.

Version 2's `attach_scroll_sensitivity` (default `0.12`) is kept in `config.json` as it was but no longer read: its values were tuned to the old behaviour and would now scroll very slowly.

Every agent scrolls a fixed distance per wheel event, so the multiplier alone sets the speed:

- **Claude** is launched scrolling one line per event with its wheel acceleration off: `--settings` carries `CLAUDE_CODE_SCROLL_SPEED=1` in its `env` and `wheelScrollAccelerationEnabled: false` (Claude Code 2.1.174 or later), and the environment repeats the speed for a Claude without `--settings`. Claude otherwise guesses a speed from the terminal it was started in (for agents in Deckhand, whichever terminal started the daemon) and speeds up on fast scrolls, which the scaled event stream confused. This overrides a speed you saved with `/scroll-speed`, inside Deckhand only. To keep your own Claude scroll settings and acceleration in Deckhand, set this in the user config; it has no Settings (`C`) row and applies to sessions started after the change:

  ```json
  {
    "claude_scroll_override": false
  }
  ```

- **Codex** scrolls `tui.mouse_scroll_speed` rows per event (1 unless set) and does not accelerate.
- **Pi** scrolls one line per event on macOS; on Linux, or when started over SSH, it accelerates on fast scrolls unless `fullscreenWheelScrollLines` is set to a number in its settings.

To jump to the top of a fullscreen agent's conversation or back to its latest output, [type to it](#typing-to-an-agent-in-the-preview) Ctrl+Home / Ctrl+End, which all three understand.

## Colours

Deckhand uses your terminal's own colours, so it follows your terminal theme: magenta for the brand and focused boxes, cyan for the selection, yellow for what needs you, and green and red for success and errors.

It can also draw itself in the dusk palette of [the design system](brand/deckhand-design-system.html), on its own slate background. That is mainly for recording demos and screenshots in the brand's colours. It needs a terminal with 24-bit colour. Turn it on in the user config (`~/.deckhand/config.json`); there is no Settings (`C`) row for it:

```json
{
  "theme": "dusk"
}
```

Remove the key (or set `"terminal"`) to go back. Deckhand reads it when the UI starts and each time you come back from an attached session, so quit and reopen the UI after changing it. The status line of an attached view (and under a note in Vim) follows the same setting. Only Deckhand's own UI changes colour; agents' output keeps its own colours. The Preview shows an agent's colours only while you [type to it](#typing-to-an-agent-in-the-preview); otherwise it is plain text.

## Git changes

The Git tab (`g`) is a built-in, read-mostly take on VS Code's Source Control panel for the selected session's worktree. You rarely need to open the worktree in an editor just to see what changed. lazygit is still there for everything else: `o` attaches it, and it starts on that first attach, not when you open the tab.

- **Groups**: in VS Code's order, each with a count: **Merge Conflicts**, **Staged Changes**, **Changes** (unstaged changes to tracked files) and **Untracked**. Then **Committed on this branch**: every file the branch's commits changed since it left the branch the worktree was created from (for a worktree made by your creation script or attached, which records none, the default branch: local, else `origin`'s), so an agent that commits as it goes still shows its work. A file with staged and unstaged edits is listed in both Staged and Changes. Empty groups are hidden; with nothing to show, the tab says *No changes*. The header counts each group (`● clean · 12 committed` when only commits remain). Sessions in the main checkout have no Committed group. The list shows at most 2000 files in all, and a group that was cut ends with *+N more* (its count stays exact).
- **Rows**: the status letter (`M` modified, `A` added, `D` deleted, `R`/`C` renamed/copied, `T` type change, `U` conflict, `?` untracked), the file name with its directory dimmed after it, `old → new` for renames and `+added -removed` lines. Binary files show `bin`. Untracked files count their lines, up to 500 files of at most 1 MB.
- **Refresh**: while a Deckhand window shows the Git tab of a worktree, the daemon reads `git status` about every two seconds, without taking Git's index lock. It updates every window looking at any session of that worktree, but only when something changed. It reads again right after you stage or unstage. The Committed group is read again only when the branch or its base moves. Leaving the tab stops it.
- **Browse** (`→` or `l`, like Preview; keys in [Git changes](keys.md#git-changes)): the selection follows the file when the list refreshes. When the file moves to another group (you staged it), the selection goes to the next file of the group it left, or to the first file below that group once it is empty.
  - **Staging**: `space` stages the selected file from Changes, Untracked or Merge Conflicts; staging a conflict marks it resolved, as in VS Code. On a staged file it unstages it, and a rename unstages both paths. A committed file is already committed, so `space` says so.
  - **Everything**: `a` stages everything (`git add -A`). When a file is partly staged (some of its hunks, from lazygit say), `a` and `A` would undo that, so they ask for a second press, and the footer says how many files it affects. When there are merge conflicts it stages everything else and leaves the conflicted files for you to stage one by one once resolved. `A` unstages everything staged; an ongoing merge stays in progress.
  - **Opening**: `enter` or `E` opens the file in Cursor or VS Code at its first changed line (`-g file:line`; VS Code reuses its last active window by default). A deleted file can't be opened.
  - **Scrolling**: `J`/`K` scroll the diff preview by three lines, `pgup`/`pgdn` by a page.
  - **Searching**: `/` filters the list by path (a rename's old path too; every word must match, in any case). A line above the list shows the search and how many files match, and each group's count becomes its matches. The selection only rests on a match: `j`/`k`, `g`/`G` and `↑`/`↓` move among them, and a refresh that would select a hidden file selects the nearest match instead. `enter` keeps the search, `esc` clears it, and leaving the Git tab or changing session clears it too. `a` and `A` stage or unstage every file, the hidden ones too, so they wait until the search is cleared; `space` stages the selected match. Files past the 2000-file cap are not searched, and the search line says how many.
- **Diff preview**: beside the list from 100 columns of pane width, below it otherwise. Staged files show `git diff --cached`, changes and conflicts `git diff`, untracked files their contents as added lines (a symlink shows its target), and committed files everything the branch changed in them across its commits (`git diff <merge-base> HEAD`). Additions are green, deletions red and hunk headers cyan. It is read-only and cut at 256 KB; binary files say so.
- **Safety**: only paths in the current `git status` of that worktree can be staged or unstaged, passed literally (no globs). Before the first commit, unstaging removes the file from the index (`git rm --cached`). Deckhand never commits, discards, edits files, stages hunks or switches branches here; use lazygit (`o`) for that.

## Tasks

Work is one nested list per repository: lines, with lines under them. **A session is on at most one line**: that line is its task (`◆`), and the lines under it are its steps. Everything else is a position on that same list: the **backlog** is the top-level lines nobody is on, and **parked work** is lines nobody is on yet under a line someone is. An [orchestrator](#the-orchestrator)'s idea is a line too, with its sessions' lines under it. The list is the same in every Deckhand of the repository, whichever checkout it was opened in.

For example, after a plan for "Rework auth" and some work on it:

```
☐ Rework auth                          ◎ Rework auth · idle        1/3
  ☑ Token storage                      ✓ merged
  ☐ Login UI                           Login UI ● working          0/2
    ☐ form
    ☐ validation
  ☐ Remove legacy endpoint             (nobody yet)
```

- **The board** (`b`): the open lines as a tree in list order, each with who is on it (the session's name and state), `ticked/total` for a line with lines under it, `✎` for one with a [brief](#notes), and *tried in ⎇ branch* or *left open in ⎇ branch* where that applies. Then **Done · this week**, and the older finished lines folded into one row (`enter` or `space` shows them). A finished tree shows only its top line (`▸` and its count) until `c` shows the lines under it; `c` again folds it. Below the list, the selected line's details: where it sits, who is on it (`o` selects that session), its brief and its note. `v` shows only the selected session's line (or its nearest ancestor's), and back. The header shows `☐ N open · M with a session`. The keys are in [Tasks](keys.md#tasks).
- **Searching** (`/`): the board lists only the lines whose title, note or brief match (every word, in any case), each under the lines above it, whatever `c` folded and finished lines included (this week's and older ones, under **Done**). While typing, `↑`/`↓` move among the matches; `enter` keeps the search, so the board's keys act on the matches, and `esc` clears it. A line you add or rename under a search stays listed until you move off it. `c` waits until the search is cleared. `tab` carries the search to the Notes view, and opening the board (`b`) starts without one.
- **Adding and editing**: `a` adds a line under the selected one, `A` at the top level (the backlog). `enter` edits a line's title, then `tab` its note; `enter` saves from the title, `ctrl+s` from the note, and `esc` saves too, so nothing typed is lost. `x` twice removes a line and every line under it (their notes go to the trash). `J`/`K` reorder among its siblings, `c` hides or shows a line's lines, `E` opens its note in Cursor or VS Code.
- **Ticking**: `space` ticks a line or reopens it. **A line ticks itself once every line under it is ticked**, and reopens if one of those is reopened (one you ticked by hand stays ticked). So an idea, or any task broken into steps, finishes when its steps do.
- **Starting work is one action**: put a session on a line. `n` on a line nobody is on opens the new-session form named after it (a new worktree by default, with *Task:* and *Base:* lines); on a line under a session's line, it makes a sub-session of that session ([stacked](#stacked-sub-sessions) on its branch). The line's title, brief and note are typed into the agent's input but not sent, so you edit it and press `enter` yourself; Deckhand types it once the agent's screen has not changed for 0.7 s (or its activity turns idle) with no menu or question showing, as one bracketed paste, and not at all if you typed into the agent first or it doesn't settle within two minutes. An agent starts work on a line with `deckhand new --task`, and an orchestrator's plan does it for each session it creates.
- **Lines on demand**: a session started without a line gets one, named after it (under its parent session's line, else at the top level), only once something needs it: a step, a line note or a brief. Quick sessions don't fill the list.
- **Moving** (`w`): to the backlog, under another line (**Lines**), or onto a session (**Sessions**): the session goes on the line when it has none, and the line becomes a step of the session's line when it has one. Each row says which. `tab` switches lists, `/` searches.
- **The end of the work**: merging a worktree (`m`, `M` or merged found by Deckhand) ticks the lines of its sessions, and the merge confirmation says which. Their open steps move up to the line above (or the backlog), marked *left open in ⎇ branch*, unless you keep them under the line (`space` on the confirmation). Marking a session done (`space` in the sidebar) ticks its line. Undoing the merged marker or done reopens them. A worktree deleted unmerged, or a session removed, leaves its line where it is with nobody on it, marked *tried in ⎇ branch*.
- **Where the line shows**: the session's Notes tab starts with it and its steps; its sidebar details say `◆ title 1/3` (`✓` once ticked); `/` finds sessions by their line's title; handoffs (`H`) start with a **Task** section.
- **File**: `notes/tasks/<hash of the main checkout>.md` in the state directory, a nested Markdown checklist. A line is a checklist item, the items indented under it are its lines (two spaces a level when Deckhand writes), and every other line (headings, prose) is kept as written. Deckhand's bookkeeping is a `<!-- dh:t=… s=… done=… auto=… tried=… from=… added=… -->` comment at the end of the item's line: its ID, the session on it, and when it was added or ticked (`auto=lines` when it ticked because its lines did). Each change is applied to the file as it is on disk, never a stale copy, so edits made in an editor are kept. Items added there get an ID with Deckhand's next change.

## Notes

Notes are for thinking, kept apart from the list: prose, never ticked, never counted. Each kind has one job:

| Note | Belongs to | For |
| --- | --- | --- |
| **Line note** | a line | the work: context, the approach, decisions, findings. Shared with whoever works on the line, and kept as long as the line |
| **Session note** | a session | reminders and observations about this conversation: "review its diff before merging", "told it to skip the migration" |
| **Scratchpad** | the repository | loose thoughts not tied to any work yet |

A line can also have a **brief**: what the line was set up to be, written once at the start, kept apart so it doesn't bloat the note. An orchestrator's plan writes one for each line it puts a session on (exactly what that session was told) and one for the idea (what was agreed in the planning chat). You can write one yourself.

- **The Notes tab** (`a`) shows, top to bottom: the session's line (`◆ Token storage · 1/3 steps`) and its steps, the brief folded to one row (`▸ Brief · from ◎ Rework auth · 14 Nov`), the line's note (*shared with whoever works on it*), and this session's note (*only this conversation*). A sub-session also shows its parent's line note, folded and read-only. `enter` (or `→`) steps in, `tab` moves between the parts, and on the steps `space` ticks, `a` adds and `enter` renames. The keys are in [Notes editor](keys.md#notes-editor).
- **Passed on**: whoever takes a line on is given its brief and its note, so a retry or a handed-off step starts with what was known.
- **Agents** add findings to their line's note with `deckhand note add`, and steps with `deckhand step add`. A session's own note is yours: agents don't write to it.
- **Checklists**: lines like `- [ ] item` are text in a note, ticked in place with `ctrl+x` (`ctrl+t` adds one, `enter` on one starts the next). `ctrl+p` on an open one makes it a line: a step of the note's line (from a session or line note), or a backlog line (from the scratchpad). The sidebar's details show `☐ 2 open` for what is open in the selected session's note.
- **The Notes view** (`b`, then `tab`): the scratchpad, then line notes under their lines' titles in list order, then session notes. `enter` edits a line note or the scratchpad there, or opens a session's Notes tab; `f` shows only notes with text, `v` only the selected session's. `/` searches the notes by name and text, and each note found shows only its lines that hold a word of the search.
- **In vim**: `o` on the Notes tab opens the part you last worked on full screen in your terminal editor (`$VISUAL`, else `$EDITOR`, else `nvim`, `vim` or `vi`). Quit it (`:wq`, `ctrl+]` or `ctrl+space`) to come back, edits included. In vim and nvim, `ctrl+x`, `ctrl+t` and `enter` on an item work as in Deckhand's editor, in that note only.
- **Files**: Markdown in the state directory's `notes/`: `lines/<line id>.md` for line notes, `briefs/<line id>.md` for briefs, `sessions/<session id>.md` for session notes and `repos/<hash>.md` for the scratchpad. `E` (or `ctrl+o` while editing) opens one in Cursor or VS Code, creating it if needed; edits saved there appear in Deckhand within a second or two. Deckhand autosaves about 0.3 s after you stop typing, and only if the file is still the version you were editing: if somebody changed it meanwhile, your text stays in the editor and your next edit saves it over theirs. Each note holds up to 50 000 characters; a longer file is shown cut, and you edit it in your editor.
- **Lifetime**: removing a line moves its note and brief to `notes/trash/`. Removing a session moves its note there too; its confirmation offers to move what is still open in it into its line's note first. Empty notes are deleted instead. The scratchpad is never removed.
- **Where notes show up**: handoffs (`H`) include the brief, the line's note and the session's note, and the merge confirmation (`m`) shows the session's note.

### Upgrading from tasks and worktree notes

Older Deckhands linked a task to a worktree and kept its steps as checkboxes in the worktree's note. The first time the daemon starts after the upgrade, it moves everything over, once:

- A task linked to a worktree goes onto that worktree's session (the one that created it, else its oldest); its details become its line note.
- A worktree note's checkboxes become steps under that line (ticked ones stay ticked), and its prose becomes the line's note. A main-checkout session's note is handled the same way, under that session's line.
- Open steps of work that was already merged move to the backlog, marked *left open in ⎇ branch*. `↗` lines are dropped (their item is already a line).
- Lines are made only where there is something to put on them.
- Everything is copied to `notes/trash/work-items-migration-<time>/` first, with a `migration-report.txt` saying what moved where. If the migration fails, Deckhand says so, keeps running and tries again at the next start.

Every Deckhand that shares a state directory (a stable and a dev build pointed at the same one, say) must be updated together: an older one would show the new list wrongly.

## Sessions and sub-sessions

When you create a session (`n`), Deckhand launches it in one of three workspace modes; `tab` in the create form switches between them:

| Mode | Behaviour |
| --- | --- |
| **No worktree** | Runs in the [launch checkout](#checkouts-and-the-session-list) |
| **New worktree** | Creates or resolves a worktree for the session; `↑`/`↓` pick the branch it starts from |
| **Existing worktree** | Picks from the repository's existing worktrees, including the main checkout |

New worktrees are created with `git worktree add` at the configured `worktree.location`: by default the state directory's `worktrees/`, normally `~/.deckhand/worktrees/`. The `worktree` setting also chooses the new branch's start point and name and symlinks heavy directories and private files into each new worktree. Settings (`C`) shows what is in effect and edits it in place; see [Worktree settings](#worktree-settings).

`N` on a selected session creates a sub-session for related follow-up work. Sub-sessions render indented under their parent in the sidebar, at every depth: a sub-session's `↳`/`⑂` starts under its parent's title. A parent's `▾` (`▸` collapsed) follows its title with how many sub-sessions it hides (`▸3` collapsed, `▾1` one hidden, a lone `▾` when all show), so every status glyph and title of a level start in the same column. On a narrow row the number gives way among the first markers; the glyph always stays. On a row too narrow for that, deeper levels step two columns each, so the title keeps a few columns. `c` on a parent steps through its sub-sessions: hide the exited ones, hide the done ones too, collapse them all, expand. A step that would change nothing, or would hide them all (collapsing says that more plainly), is skipped, so a parent whose sub-sessions have all exited collapses at once. Only `c` hides a sub-session: one that exits (however it ended) or is marked done after it stays listed, looking as any other, until the next `c`, which hides those first and keeps the step (`Hiding 2 more exited or done sub-sessions`); with none waiting, `c` steps on. One that comes back shows again at once: one you resume, or a done one still running that needs you (a question, an unread reply). What waits is not kept across restarts: at launch each parent hides all its step does. A hidden sub-session takes everything under it, so one with a running sub-session of its own stays listed. What a parent hides reaches every depth until a sub-session has its own setting: the nearest one decides. `c` on a sub-session with sub-sessions of its own steps on from what it inherits, so under a parent hiding done ones the next `c` collapses its own and the one after shows them all, done ones too, while the parent still hides its own; once it is back at the parent's step it follows the parent again, and showing all from the parent clears it. The row you are on stays until you move off it, and the number after the parent's `▾` counts what is hidden (`▾1`; `▸3` once they all are). On a sub-session without its own, `c` acts on its parent. It works in the active and all (`*`) views; searches and the other filters show every match. A sub-session defaults to its parent's current directory, so it opens in the parent's worktree unless you choose a different mode. Its title stores only its own name. Where the parents matter it is shown with their names in front, as a path: `Fix login / tests` in search, the status line while attached, handoffs, merge commit messages and the create form. Notifications show only its own name, after the repository's (see [Lifecycle signals and notifications](#lifecycle-signals-and-notifications)). A new worktree for it is named after that path, `fix_login-tests` for **tests** under **Fix login**. Past 64 characters the oldest parents' names are dropped, so the session's own name is always whole. Two sub-sessions with the same name under different parents don't clash.

- **Clean**: choosing an agent (Claude, Pi, Codex or Antigravity) creates a clean sub-session: a fresh agent context in the parent's directory or worktree.
- **Fork**: choosing **⑂ Fork parent** forks the parent's conversation into a new one (Claude `--fork-session`, Pi `--fork`, `codex fork`). Nothing is typed into the agent. A fork copies the conversation as saved at that moment, so a turn still in progress in the parent isn't included.
- **Where forks run**: forks start in the parent's worktree. Claude and Pi forks can go into a new or existing worktree instead (`tab` in the create form). The child's first message then tells it which worktree it is in and not to touch the parent's. That is because the copied conversation's paths point at the parent's worktree, and the parent's uncommitted changes aren't in the new one. Codex forks always stay in the parent's worktree, because Codex may reopen a fork in the directory it was recorded in.
- **Forking Codex**: a Codex parent can be forked once its conversation ID is known, from Codex's SessionStart hook or its exit hint.
- **Antigravity can't be forked**: it forks only with its own `/fork` command, inside its TUI, so an Antigravity parent offers no **⑂ Fork** row and `deckhand new --fork` refuses it.
- **Top-level forks**: `n` with a session selected also offers **⑂ Fork <session>**. It forks that session's conversation into a new top-level session rather than a sub-session. The fork starts from the source's directory with `n`'s usual workspace default, and `tab` picks another. A Codex fork stays in the source's worktree, as above. Its details say `⑂ fork of <source>` while the source is listed.
- **From a handoff**: **↳ From its handoff** creates a clean child from the handoff exported with `H` (see [Resume and handoffs](#resume-and-handoffs)).

### Stacked sub-sessions

A sub-session in a new worktree whose parent has a worktree of its own is **stacked** on it: its branch starts from the parent's branch (whatever `worktree.branchFrom` says) and it merges back into the parent's branch, so a parent's worktree is where its children's work comes together before the parent merges on. It works at any depth.

- **When**: the parent's worktree is a linked worktree (not the main checkout) that is not merged or deleted, and its branch is known. A parent that shares its own parent's worktree stacks its children on that worktree. Otherwise the sub-session is flat, as a top-level session is.
- **In the create form**: the first base is `<parent's branch> · stacked`, with a line saying it merges back into it. `↑`/`↓` to another base makes it flat. `deckhand new` stacks the same way; `--flat` (or a `--base` other than the parent's branch) keeps it flat.
- **The session's base** is the parent's branch, so the Git tab, cleanup and creating a PR (`i`, then `c`) compare against it: a stacked worktree's PR targets its parent's branch.
- **In the sidebar**: the parent's row shows `1/3 in`, how many of the worktrees stacked directly on it are merged into it (a merged worktree still counts after it is deleted), and its details spell it out. A stacked session's details say `→ into <branch>`.
- **Moving up**: when a target is merged or deleted, the worktrees stacked on it move to its target, one hop up, or become flat at the top. Their details then say `→ into <branch> (was <old target>)`, or `→ into launch checkout (was …)`. Unmarking a merge doesn't move them back.
- **Merged**: a stacked worktree counts as merged once its branch is in its target's branch (by `m`, or found as below in [Merging and done](#merging-and-done)), and that ticks its task. Whether its commits reached the default branch is the parent's merge.

## Deckhand commands for agents

An agent in a Deckhand session can take Deckhand actions when you ask it to: "start sub-sessions for these three tasks", "park this in the backlog", "add a step for the tests". It runs `deckhand` commands in its shell to do it (Codex calls a `deckhand` tool that runs them, see [What agents are told](#what-agents-are-told)). The sessions it starts appear in the sidebar under it, and you watch them, attach to them and take over as with any other session. You can run the same commands yourself.

| Command | What it does |
| --- | --- |
| `deckhand new [options]` | Starts a session; see [Starting a session from a command](#starting-a-session-from-a-command) |
| `deckhand ls [--all]` | From a session: its tree, the sessions it can message, whichever checkout each is in: its top-level session and every session under it, indented under their parents (`◎` before an orchestrator, `*` before the caller), with ID, state, agent, name, branch and task. Run by hand, or with `--all`: the sessions of the checkout it runs in, as the sidebar there does, with each one's parent. Archived sessions are left out |
| `deckhand task list` | The repository's list as a tree: open lines, and those ticked in the last 7 days, with who is on each, `ticked/total` and `✎` for a brief |
| `deckhand task add <title> [--details <text>\|-]` | Adds a line to the backlog; `--details` becomes its note |
| `deckhand task done <id>`, `deckhand task reopen <id>` | Ticks a line, or reopens it |
| `deckhand task move <id> --to backlog\|<session id>\|<line id>` | Moves a line to the backlog (taking its session off), under a line, or onto a session by the rules of `w` on the board (see [Tasks](#tasks)) |
| `deckhand step add <text>`, `step done\|reopen <id>`, `step list` | The calling session's steps: lines under its line (made on demand) |
| `deckhand note add <text>\|-` | Adds a paragraph to the calling session's line note (its line is made on demand) |
| `deckhand send <id> <message>\|- [--now] [--wait [--timeout <time>]]` | Sends a message to another session, typed into its agent once it is idle (`--now`: while it works on a turn); `--wait` prints the first reply. See [Messages between sessions](#messages-between-sessions) |
| `deckhand send --cancel <message id>` | Cancels a message the calling session sent that is still queued (by hand: any) |
| `deckhand reply <message id> <answer>\|-` | Answers a message sent to the calling session: to the sender's waiting `--wait`, else queued to the sender |
| `deckhand kill <id>` | Ends a running session. Its worktree and branch are kept |
| `deckhand plan check\|apply [<file>\|-]` | Checks a plan of sessions, or hands it to you to confirm in Deckhand (it returns at once); see [The orchestrator](#the-orchestrator) |
| `deckhand do [--title <name>] <idea>\|-` | Starts a new [orchestrator](#the-orchestrator) for the idea, every time, named `<name>` (else after the idea); for you, not for agents |
| `deckhand remove <id>` | Removes an exited session from the list |
| `deckhand guide` | Prints the guide agents read (see [What agents are told](#what-agents-are-told)) |
| `deckhand models [--agent <agent>]` | Lists the models each agent can be launched on, for `new --model` and a plan's `model`; see [Choosing the model](#choosing-the-model) |

Every command takes `--json` for machine-readable output, and `deckhand <command> --help` describes it. IDs may be shortened to any unique prefix; the text output shows their first 8 characters. The commands reach the daemon as the UI does, and start it when it isn't running; `guide`, `models` and `--help` need no daemon. `deckhand help` lists them too.

**Long text**: a prompt (`new --prompt`), details (`task add --details`), a note, a message, an answer or an idea can be given as `-`, and the command reads it from stdin. From a shell that is a quoted heredoc, with `EOF` alone on its last line:

```sh
deckhand new --title "Fix login" --prompt - <<'EOF'
The whole brief, any length, "quotes" and $signs as they are.
EOF
```

- **Nothing piped in**: when stdin is a terminal or brings nothing but blank lines, the command is refused and nothing is done (no session is started, nothing is sent).
- **Titles and steps** are given inline, never from stdin: `-` as a title (`task add -`, `new --title -`) or a step (`step add -`) is refused.
- **Blank text** is refused too: `--prompt`, `--title` or `--details` with only spaces is a mistake, not a way to leave it out.
- **Options go anywhere**, also after the text: `deckhand send <id> hello --wiat` is refused as an unknown option. Text that starts with `-` goes after `--` (`deckhand send <id> -- --verbose is broken`), or comes from stdin.
- **Codex's `deckhand` tool** has no shell and no stdin: it takes the text itself as one word of `args`, newlines and quotes as they are. A `-` there is refused before anything runs, with the call to make instead.

### The caller

A command run inside a session acts for that session, the **caller**. It finds it from the `DECKHAND_SESSION_ID`, `DECKHAND_LAUNCH_ID` and `DECKHAND_HOOK_TOKEN` Deckhand gives every agent it launches, and the daemon checks them as it checks [agent signal callbacks](#lifecycle-signals-and-notifications): a wrong token, an earlier launch or an exited session is refused with *Stale or unauthorized deckhand caller*.

- **Its tree**: what a caller may act on follows the session tree: its sub-sessions and the sessions under them, at any depth.
- **Starting sessions**: from a session, a new session's parent can be the caller or a session under it (`--parent`): *A deckhand command starts sessions only under the session it runs in, or under one of its sub-sessions*. It forks or hands off only the caller. A session started by a command records who started it (`spawnedBySessionId`), as a record only: a top-level session it started (`--top-level`) is not in its tree.
- **Ending sessions**: from a session, `kill` and `remove` act only on the sessions under the caller. Anything else is refused: *Only the sessions under this session (its sub-sessions, at any depth) can be stopped or removed from it*. `kill` never deletes a worktree or branch, and `remove` doesn't send a note's open items to the backlog first (the choice `backspace`'s confirmation offers).
- **Left to you**: merging, deleting worktrees and branches, and anything on sessions outside the caller's tree. There are no commands for them.
- **Messages** reach further: a caller may send to every session under the same top-level session as itself (see [Messages between sessions](#messages-between-sessions)).
- **Run by hand**, outside a session, there is no caller: `new` starts a top-level session of the current repository, `kill`, `remove` and `send` act on any session, and `note add`, `reply`, `new --fork` and `new --worktree same` refuse.

### Starting a session from a command

Inside a session, `deckhand new` starts a **sub-session of the caller in a new worktree**, so sub-sessions working side by side don't edit the same checkout. It waits up to 20 seconds for the worktree, then prints the session (with `--json`, its record).

- **`--prompt <text>|-`**: the agent's first message, sent when it starts. It arrives whole, however long, as one message. `-` reads it from stdin (see **Long text** above), so a long brief needs no shell quoting. Only the session's first launch sends it; resuming never sends it again.
- **`--draft`**: types the prompt into the agent's input without sending it, as starting a task does (see [Tasks](#tasks)), for you to review and send. Prefer sending long prompts: Claude collapses a multi-line paste into a placeholder you can't edit.
- **`--worktree new|same|none|<path>`**: `same` runs in the caller's worktree (what `N` does by default), `none` runs without a worktree in the [launch checkout](#checkouts-and-the-session-list) and a path joins that existing worktree.
- **`--top-level`**: a top-level session instead of a sub-session.
- **`--fork`**: forks the caller's conversation, as **⑂ Fork parent** does. It keeps the caller's agent, and a Codex fork stays in the caller's worktree (see [Sessions and sub-sessions](#sessions-and-sub-sessions)).
- **`--agent claude|codex|pi|agy`**: by default the caller's agent (`agy` is Antigravity). Run by hand, the repository's `defaultAgent`, else Claude.
- **`--model <model>`, `--effort <level>`**: the model and effort to launch the agent with; by default the agent's own. See [Choosing the model](#choosing-the-model).
- **`--title <title>`**: the name, at most 64 characters, given inline. Keep it short: 2 to 4 words naming the work (`Token storage`, `Fix login redirect`), not a sentence; the guide tells agents to always pass one. By default the task's title, else the prompt's first sentence without its full stop (`Fix the login. Then test it.` is named `Fix the login`), else the agent's name (`fork` for a fork), with ` 2`, ` 3`… added while an active session of the same name and parent has it.
- **`--base <branch>`**: where the new worktree's branch starts, instead of `worktree.branchFrom`. Only for a new worktree.
- **`--flat`**: a new worktree that is not [stacked](#stacked-sub-sessions) on the caller's, starting from `worktree.branchFrom` and merging into the launch checkout. Only for a new worktree.
- **`--parent <id>`**: a sub-session of that session instead of the caller: one under the caller. Run by hand, any session of the repository. Not with `--top-level` or `--fork`.
- **`--task <id>`**: starts on a task from `deckhand task list` and links it, as `n` in the task list does, so merging or finishing the work ticks it. A prompt replaces the task's text as what the agent receives; without one, the task's text is typed as a draft, as usual. Only a top-level session or a sub-session in a new worktree can start from a task, so with any other `--worktree` the session is top-level. `--task` and `--fork` can't be combined.

#### Choosing the model

A session started by a command or a plan can run on a model and effort of your choosing instead of its agent's default, so a plan can put design work on Opus and routine edits on Sonnet without you switching each session by hand. Ask for it in words ("use Sonnet for the tests") and the agent passes `--model` (and `--effort`) to `deckhand new`, or `model` and `effort` in each plan session; it leaves both out otherwise. The new-session form (`n`, `N`) always uses the agent's default.

- **The model** is the agent's own name for it: a Claude alias (`opus`, `sonnet`, `fable`, `haiku`, `opusplan`, …) or full name (`claude-opus-5-5`), a Codex name (`gpt-6-luna`), Pi's `provider/id` (`openai-codex/gpt-6-luna`), an Antigravity name (`gemini-4-neon-high`). `deckhand models` lists them: Pi's, Antigravity's and Codex's own lists (Codex's with the efforts each model takes), and Claude's aliases.
- **The effort**: Claude `low`, `medium`, `high`, `xhigh`, `max`; Pi's thinking level `off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`; Antigravity `none`, `low`, `medium`, `high`, `xhigh`, `max`. Codex `low`, `medium`, `high`, `xhigh`, `max`, `ultra` (not every model takes all of them). An Antigravity name already sets an effort (`gemini-4-neon-high`): for another, pass its base name (`gemini-4-neon --effort low`). Likewise Pi's `model:<level>` sets the thinking level, so it can't be combined with `--effort`.
- **Checked before anything starts**: an unknown effort, or a model that is empty, longer than 128 characters, starts with `-` or contains spaces, is refused, naming the plan session it is in. Whether the agent knows the model is up to the agent: it says so when it starts. The flags are passed whatever the agent's version: one too old for `--model` or `--effort` refuses to start, and its screen says why.
- **Kept when the session relaunches** (`s`, a daemon restart, a version restart): Deckhand passes again only what the agent would otherwise lose. Claude, Pi and Codex (0.179.0 and later) keep the model they were on, so a model you switched to inside the session (`/model`) stays; Antigravity and an older Codex would fall back to their default, so they get the launch model and effort again, and a switch made inside them is undone by the relaunch. Claude's effort is passed again every launch; Pi and Codex keep their own. `S` (a fresh conversation) and forks get both. A Codex fork of a session started on a model gets that model and its effort too.
- **Shown** in `deckhand ls` after the agent (`claude (sonnet, low)`), in the output of `deckhand new`, and in a plan's tree.
- A Pi extension may set the thinking level itself when Pi starts, over the one Deckhand passed.

A new worktree runs setup as usual. A command can't review `deckhand.json` for you: when the repository's `deckhand.json` sets a `setupCommand` and is not trusted, setup doesn't run and the agent doesn't start. Select the session and press `s` to review the file and retry (see [Setup and actions](#setup-and-actions)).

### Messages between sessions

A session can ask another one something, or give it an instruction, without you relaying it: `deckhand send <id> "<message>"` (the message can also come from stdin with `-`, as a quoted heredoc: `deckhand send <id> - <<'EOF'`). It returns at once with the message's ID; the message is typed into the other session's agent later, under a header saying who sent it:

```
[Message 7a3f01 from "Login UI", which wants an answer.
 Reply once you have it: deckhand reply 7a3f01 "<answer>"]
Which token store does the login form read from?
```

Without `--wait` the header is `[Message 7a3f01 from "Login UI" via deckhand]` (it may still be answered), sent by hand `[Message 7a3f01 from you (the user) via deckhand]`, and an answer arrives as `[Reply from "Token storage" to your message 7a3f01]`. A Codex that has the `deckhand` tool (see [What agents are told](#what-agents-are-told)) is told to reply through it, since its shell can't reach Deckhand: `Reply once you have it: the deckhand tool, args ["reply", "7a3f01", "<answer>"]`.

- **Who to**: from a session, any session in its tree, every session under the same top-level session (for an orchestrator's idea, the orchestrator and everything under it), never itself (*A session sends messages only to the sessions in its tree*). `deckhand ls` run in a session lists exactly that tree, whichever checkout each session is in. By hand, any session. A session that has exited is refused: nothing is sent.
- **One queue per session**: messages, replies and notices to a session arrive one at a time, in the order sent. A message is **held** while that session starts, works on a turn, waits on a question or permission (it is never typed into a dialog) or shows a menu, has a task draft waiting, or while you are typing into it (and for 3 s after a key) or have typed text into it you have not sent. It is typed once the agent is idle at its input with its screen settled, as one bracketed paste, then Enter submits it. The next one waits for the turn it starts to end.
- **`--now`**: `deckhand send --now` doesn't wait for the turn to end. While the agent works on a turn, the message is typed in at once, ahead of messages waiting for the session to be idle, so a session busy with the wrong thing can be redirected. What the agent does with input typed while it works is up to the agent: Claude and Codex take it in during the turn or as the next prompt. Every other hold stands: it is never typed into a question, permission or menu, nor over text you have not sent. Enter is pressed only once the session's screen, drawn after the paste, shows its input with nothing asking below it, since a permission prompt can show at any moment and Enter would answer it. If not, the message is marked *not submitted* (it may still be in the input), a waiting `--wait` returns with 6, and the session's queue waits until you press Enter in it (or clear its input): nothing is typed onto it. It needs an agent that reports turns (Claude, Codex with hooks), since otherwise a busy screen can't be told from a dialog about to show: to the others, and to a session that is idle, it goes as any message. When the turn ends, the agent may submit a message it did not get to as its next turn; `--wait` waits for that turn, and without one, the turn that ended counts as the one that read it.
- **Text you have not sent** is followed from your keys alone: letters add to it, backspace takes them off, and once you have deleted all of it the message goes. Enter, `ctrl+c` or `ctrl+u` (`cmd+backspace` in most terminals) empty it, and so does a turn starting. Letters typed into a question, permission or menu don't count: they answer it. Keys whose effect Deckhand can't know (`esc`, `ctrl+w`, `alt+backspace`, `tab`, `↑`/`↓`, an edit after moving the cursor, a paste) keep the message held until the time limit.
- **At most 5 minutes**: text you have not sent holds a message for at most 5 minutes after the last key you typed into that session. Then Deckhand looks for the last words you typed on the session's screen (letters and digits only, so wrapping and borders don't matter): still there, the message keeps waiting for you (and Deckhand looks again each minute and as the screen changes); gone, or fewer than 4 letters and digits typed, it is delivered. A paste the agent shows as a placeholder (`[Pasted text #1]`) can't be checked, so it keeps the message held until you send or clear it. A task draft holds as before, until you send or clear it.
- **Checking it started**: for an agent that reports turn signals (Claude, Codex with hooks), a turn must start within 10 s of the Enter. If none does, the message is marked so, a waiting `--wait` returns, and that session's queue stops until a turn starts there or you press Enter in it: nothing is typed again blindly. Without signals, the screen's activity stands in.
- **`--wait`** waits for the first reply (9 minutes unless `--timeout 90s|5m|1h`) and prints it; that reply is not also typed into the sender. It returns early, with its own exit status, when the other session waits on a question or permission (`Token storage is waiting on: wants to run: …`, 3), ends its turn without replying (4, only with turn signals), exits (5) or did not start a turn (6); after the timeout it exits with 2. Later replies then reach the sender as ordinary queued messages, so nothing is lost. An agent runs it with a long tool timeout (Claude: `Bash` timeout 600000; Codex's `deckhand` tool allows it up to 9½ minutes).
- **Replies**: `deckhand reply <id> "<answer>"` (or `-` and a heredoc) answers only a message sent to the session it runs in, as often as needed. Each reply goes to the sender: to its waiting `--wait`, else into its queue. A reply to a message you sent by hand comes back to you: `e` on the session that answered shows it. The guide tells agents to answer a message that asks for an answer even though they otherwise act only when you ask.
- **Exits**: a session that exits with messages still held drops them; each sender is told, its waiting `--wait` returns, or a notice `[Not delivered: "Token storage" exited]` with the start of the message goes into its queue. A session Deckhand stops and resumes at once (restarting it on a new agent version) keeps them, and so does one the daemon left behind when it stopped (see **Kept**).
- **Cancelling**: `deckhand send --cancel <id>` cancels a held message the calling session sent (by hand, any).
- **Size**: at most 20 KB a message. For more, put it in your line's note (`deckhand note add`) and point at it.
- **In Deckhand**: a session with messages held for it shows `✉N` after its title, and its details say how many wait, what its latest message was, and why the next one waits: the session is starting, working on a turn, waits on a question or permission, shows a menu, has a task draft waiting, has *unsent text in its input, delivers in 4 min, or press enter* (past the limit, *unsent text still in its input*, or a paste that can't be checked), an earlier message was typed but no turn started (Enter in the session releases it), or the session is not running. `e` lists its messages, newest first, with their status and replies, and says the same under the next held one (`held: …`); `x` twice cancels a held one (see [Messages](keys.md#messages)). The daemon's log (`daemon.log`) says it too, once each time the reason changes, and when the time limit releases a message.
- **Kept**: the held messages and the last 50 of each session (sent or received, with their status: held, delivered, answered, cancelled, dropped, returned; and the IDs of their replies) are kept in `messages.json` in the state directory, so held messages wait through a daemon restart and are delivered once their session runs and is idle again. A waiting `--wait` ends with the daemon; later replies are queued to its sender. Messages between sessions never post a desktop notification.

### What agents are told

At every launch (creating, `s`, `S` and forks alike) Deckhand tells the agent about these commands, keeping what stays in its context small, since most sessions never use them. Always loaded is a sentence or two: use the commands only when the user asks for a Deckhand action, and read the guide once per conversation, unless it is still in context. The guide itself, `deckhand guide`, costs context only when the agent first reads it. It lists the commands and tells the agent never to start sessions, move tasks or end sessions on its own, with one exception: a message that asks for an answer is answered with `deckhand reply`. It also says to write a sub-session's prompt as a complete brief and give it a short `--title` (2 to 4 words, not a sentence), to park work it is told to leave for later with `task add`, and how to pass long text: `-` and a quoted heredoc, or through Codex's tool, the text as one word.

- **Claude** gets a plugin with a `deckhand` skill (`--plugin-dir`). Claude keeps only a skill's name and description in context until it uses it, and the skill's body is the guide. Without `--plugin-dir`, the short instruction goes in with `--append-system-prompt`.
- **Pi** gets the same skill (`--skill`), else the short instruction with `--append-system-prompt`.
- **Codex** gets the short instruction as `developer_instructions`, placed after your own top-level `developer_instructions` from `$CODEX_HOME/config.toml` (by default `~/.codex/config.toml`), which it would otherwise replace. It is set in a [profile](#codex-profiles) Deckhand writes for the session. Codex runs shell commands in a sandbox that keeps `deckhand` from reaching the daemon, so Codex 0.122.0 and later also get a small MCP server, `deckhand mcp`, added in the same profile (`mcp_servers.deckhand`, next to your own MCP servers, which stay as they are). Codex starts it itself, outside the sandbox, and its one tool, `deckhand`, runs the same commands for the session: the agent passes the command's words as `args`, as in `["task", "add", "Fix login"]`, a long text as one word (the tool has no stdin). The short instruction then says to call the tool with `["guide"]` once per conversation. An older Codex, or one whose version Deckhand couldn't read, gets only the instruction to run `deckhand guide`.
- **Antigravity** takes no skill, instructions or MCP server for a single launch, so it gets them from a plugin you install once: `deckhand plugin agy` writes `~/.gemini/config/plugins/deckhand/` (the `deckhand` skill, the same `deckhand` MCP tool Codex gets, started as `deckhand mcp`, and its [agent signals](#lifecycle-signals-and-notifications)). The skill tells it to use the tool, and its shell until the tool has loaded: agy loads a plugin's tools after the first turn has started, so a session's first message (its brief) still runs `deckhand` in the shell. That works, though agy may first try it in its command sandbox, which stops it. The plugin is active in every agy session; outside a Deckhand session the tool only says it works inside one (and without `deckhand` on `PATH`, agy's `/mcp` lists it as failed). Deckhand brings the plugin up to date at agy launches (a production Deckhand; a dev build never writes it), and never touches a folder of that name that isn't its own. `deckhand plugin agy --remove` removes it; `deckhand doctor` says whether it is installed. Without the plugin, Antigravity is told nothing, and you can ask it to run `deckhand guide`.

Each option is passed only when the installed agent's `--help` lists it. Nothing is written to the agents' own configuration, except Antigravity's plugin when you install it and Codex's profiles while its sessions run (below): Claude's and Pi's plugin lives in the state directory, in `~/.deckhand/agent-plugin/`, and is rewritten when a new version of Deckhand changes it.

The `deckhand` an agent runs is the Deckhand that launched it: the agent's `PATH` starts with `~/.deckhand/agent-plugin/bin`, which holds a link to the daemon's binary. Codex starts its MCP server from that link, by its full path.

#### Codex profiles

Codex has deprecated the `-c` option Deckhand used for its instructions and tool, so each Codex session gets a profile instead: a small file, `~/.codex/deckhand-<session id>.config.toml` (in `$CODEX_HOME` when set), that Codex reads on top of your own `config.toml`, which is never changed. It also carries the session's [effort](#choosing-the-model).

- **They don't pile up**: a profile is written when its session starts or resumes and deleted when the agent ends, however it ends. Any left by a crash go when Deckhand's daemon starts, or at the next Codex launch. Only files Deckhand wrote are deleted, never your own profiles.
- **Settings you change inside a session**: Codex saves them to its profile, not to your `config.toml`. Deckhand keeps the folders and hooks you trusted and the interface settings in `~/.deckhand/codex-settings.toml` and gives them to every later Codex session it starts; where your `config.toml` sets the same thing, yours wins. To forget them, delete that file. Anything else, such as a model saved as the default with `/model`, or approval settings, ends with the session (a resumed conversation still keeps its own model): to set it for good, use Codex outside Deckhand or edit `config.toml`.
- **Codex older than 0.134.0** has no such profiles and still gets `-c`.

### Running them without a prompt

So that asking for a Deckhand action doesn't come back as a permission prompt, Claude is launched with `deckhand` commands allowed (`--allowedTools "Bash(deckhand:*)"`). Pi doesn't ask before running commands. Codex runs the `deckhand` tool without asking (its MCP server is added with `default_tools_approval_mode = "approve"`); Antigravity runs the plugin's `deckhand` tool without asking: each launch adds `mcp(deckhand_deckhand/deckhand)` to the `allow` rules in its `--settings`, alongside your own permission rules from its `settings.json`, deny rules included (Deckhand never launches it with `--dangerously-skip-permissions`, and its shell commands ask as its own mode says); a Codex too old for the tool asks before each `deckhand` command as its own approval settings say, and its sandbox may stop the command anyway (see [Troubleshooting](troubleshooting.md)). With commands allowed, the guide's "only when the user asks" is what keeps an agent from using them unasked, and the limits under [The caller](#the-caller) are what the daemon enforces.

To have Claude ask before each `deckhand` command, and Codex and Antigravity before each call of the `deckhand` tool, set this in the user config (`~/.deckhand/config.json`). It has no Settings (`C`) row and applies to launches after the change; agents are still told about the commands:

```json
{
  "allow_deckhand_commands": false
}
```

## The orchestrator

An orchestrator is a session whose job is to split one idea into sessions. You say what you want to do; it reads the code as far as it needs to, proposes a tree of sessions in its chat, and you revise it there. When you agree, it hands Deckhand the plan and ends its turn; you confirm the plan in Deckhand, now or after looking around, the sessions are created, each starting on its brief at once, and the orchestrator is told what was created. The further work happens in those sessions, with you: the orchestrator never watches or waits on them, but each session messages its parent once it has finished (see **Reporting back**), and when you ask it can send them instructions (`deckhand send`, see [Messages between sessions](#messages-between-sessions)). There is one orchestrator per idea, so each starts with a clean conversation, and several can run at once.

- **Starting one**: `O` in the session list opens the **New orchestrator** dialog over the session pane, with two fields, as a line in the Tasks board has a title and a note: **Name** (where it starts) and *What do you want to do?*, the idea, as long as you need: it wraps, and `enter` starts a new line in it (a pasted text keeps its lines). `tab` or `shift+tab` switches between them, `enter` in the name goes on to the idea, and `ctrl+s` starts it from either field (not with an empty idea: the dialog says so). `esc` cancels and keeps what you typed for the next `O`; once one starts, the dialog is empty again. Give it a short name, 2–4 words such as *Auth tokens*, not a sentence: it is what the sidebar, the idea's line and its sessions' paths show. The name is optional: without one, the idea's first line names it. Every idea starts a new orchestrator, even while others run; it is selected, and `enter` attaches once it runs. From a terminal in the repository, `deckhand do --title "<name>" "<idea>"` does the same (`--title` optional). If starting fails, the footer says why and `O` offers what you typed again.
- **What it is**: a Claude session (only Claude for now), top-level, in the main checkout without a worktree, marked `◎` after its name in the sidebar. It is named by its name, else after the idea's first line (a name past 64 characters is cut at a word, an idea's first line too, ending with `…`; numbered ` 2`, ` 3`… while an active session has the name), and the idea is its first message. It cannot edit files (it is launched with `--disallowedTools Edit Write NotebookEdit` when Claude supports it) and is told its job at launch (`--append-system-prompt`). Only you start one: a `deckhand` command from a session can't.
- **The idea's line**: a new top-level line of the same name is made with the orchestrator on it (see [Tasks](#tasks)). The plan's lines go under it, so the list has the same shape as the sessions; once every line under it is ticked, the idea ticks (and reopens with any of them).
- **Its sessions are its sub-sessions**: a plan's top-level entries become the orchestrator's sub-sessions. It has no worktree, so they are flat: a new worktree starts from `worktree.branchFrom` and merges into the launch checkout. Their own sub-sessions are [stacked](#stacked-sub-sessions) on them unless flat. A plan's parent may also be another entry, or an existing session (outside its tree too: you confirm the plan).
- **Existing worktrees**: an entry's `worktree` may be the path of a worktree the repository already has, the main checkout included (`git worktree list` shows them; absolute or under `~/`, symlinks followed), so its session works there, as **Existing worktree** in the new-session form and `deckhand new --worktree <path>` do. A path Git doesn't list for the repository is refused when the plan is checked, and `base` and `flat` don't apply to it. A new worktree under such an entry stacks on that worktree's branch (not on the main checkout's, nor on one marked merged), and `same` under it works there too. The confirmation shows it as `in existing worktree ⎇ <branch>`. Setup never runs for it.
- **Parked work**: the plan's tasks, work that must wait for other work, become lines under the idea's line with nobody on them, their details (what they wait for) as their notes. When one can start, `n` on it in the Tasks board makes it a sub-session of the orchestrator, as the plan would have.
- **Reporting back**: each session a plan starts under a parent is told, after its brief, to send that parent an update once it has finished: `When you have finished this task, send your parent session, "Auth rework", an update (what you did, and anything left open): deckhand send <id> "<update>".` A sub-session planned under another entry reports to that session; the plan's top-level entries report to the orchestrator (`"◎ <idea>"`), which tells you in a line. The update arrives as a [message](#messages-between-sessions). A plan applied by hand has no parent for its top-level entries, so they are told nothing.
- **Briefs**: each session's first message (without the line about reporting back) is kept as its line's brief, and the plan's `brief` (what was agreed in the planning chat: the problem, the approach, decisions, what was ruled out) as the idea's line's brief, both from `◎ <idea>`. A later plan's brief replaces it.
- **Stays open**: after a plan it keeps running, for its idea only. Ask it to add to the idea later: it reads `deckhand ls` and `deckhand task list` rather than remembering. `s` resumes an exited one, and a plan from it joins its tree. Its tree is also what its commands may act on (see [The caller](#the-caller)).
- **Applying**: the orchestrator proposes the tree in its chat and applies it only once you agree there (its instructions say so). `deckhand plan apply` checks the whole plan first (every problem at once, nothing created), then creates it and prints what was created, with each session's ID; the orchestrator reports it, and the top of the screen says so for a moment (`◎ Rework auth started 4 sessions`). **Plan confirmation** in Settings (`C`, `plan_confirmation` in config.json) makes a plan wait for your answer in Deckhand instead: `large plans` (more than 6 sessions) or `always`; off is the default (if config.json can't be read, it asks). A plan that waits returns at once, and the orchestrator tells you so and ends its turn. Deckhand shows **Create this plan?** with the idea it is for, the tree, the parked work, the start of the idea's brief and how many more plans wait: `enter` creates it, `x` twice cancels it, `J`/`K` scroll a long plan; the orchestrator is told your answer in a message. It opens in the Deckhand of the checkout the orchestrator runs in, the one whose sidebar lists it. If you are attached to a session (the orchestrator, usually), Deckhand detaches to show it and attaches you again once you answer it or put it aside. In a form or another screen, the header says `◎ 1 plan waiting · P` and the dialog opens when you close it; nothing you typed is touched. Only an orchestrator, or you by hand, can apply a plan.
- **In other checkouts**: a Deckhand opened in another checkout of the same repository (the main checkout, while the orchestrator runs in a worktree, say) never opens the plan by itself, detaches you or interrupts your typing for it. Its header only says, quietly, where it waits: `◎ 1 plan waiting in ⎇ fix-coaching-tone` (the checkout's branch, else its directory; `in other checkouts` when they wait in several), after this checkout's own `◎ 1 plan waiting · P` as `1 more in ⎇ …`, and the first thing to go on a narrow header. `P` opens it when this checkout has no plan waiting; the dialog then says which checkout it is for (`A plan for ◎ <idea> in ⎇ fix-coaching-tone`), and answering it works as from its own checkout. `esc` just closes it there: it is not put aside, so it still opens by itself in its own checkout.
- **Putting it aside**: `esc` (or `←`, `h`) closes the dialog without answering, to look at other sessions first. The plan keeps waiting: the header says `◎ 1 plan waiting · P`, and so do the orchestrator's details. It no longer opens by itself or detaches you; `P` on the session list opens it again (the oldest of this checkout's, with several; another checkout's only when this one has none). A new plan still opens by itself.
- **Cancelling**: the first `x` asks *Cancel this plan?* and takes an optional note for the orchestrator (why, or what to change); `x` again (before any note) or `enter` cancels it, `esc` goes back. Nothing is created.
- **The answer reaches the orchestrator** as a message, typed into it once it is idle, as [messages between sessions](#messages-between-sessions) are: `[The user approved your plan 3f2a1c9b]` and a line per session created (its ID, its path, where it works: its branch, stacked or flat, and its agent) and parked line, or where creation stopped and why; `[The user cancelled your plan 3f2a1c9b: nothing was created]` with your note. Its `e` view lists them as notices from Deckhand. A plan applied by hand has nobody to tell.
- **How long a plan waits**: until you answer it. If its orchestrator exits first, or is removed, the plan is dropped and the dialog closes; an orchestrator that exited is told so when it runs again. Waiting plans are kept in `plans.json` in the state directory, so they wait through a daemon restart (the orchestrator then shows exited: the answer waits in its queue until you resume it with `s`).
- **Creating**: the idea's brief first, then the sessions, parents first, waiting for each parent's worktree so its children can stack on it; then the parked lines. If one fails, creation stops there; what was created is kept and the output says what failed.
- **By hand**: a plan applied from a terminal has no idea: its top-level entries are top-level sessions, its tasks go to the backlog, and it can't have a `brief`.
- **`deckhand plan check`** validates a plan and prints its tree without asking anything (from the orchestrator, under `Under ◎ <idea>:`). Plans are JSON (`deckhand guide` and the orchestrator's instructions describe it): `sessions` with `key`, `title` (2 to 4 words naming the work, not a sentence, as for parked tasks' titles), `prompt`, and optional `agent`, `model` and `effort` (as `deckhand new --model` and `--effort`, see [Choosing the model](#choosing-the-model)), `parent`, `worktree` (`new`, `same`, `none`, or an existing worktree's absolute path, as `deckhand new --worktree <path>`; see **Existing worktrees** above), `base`, `flat` and `task`; `tasks` with `title` and `details`; and `brief`, at most 50 000 characters.

## Agent identity

Claude and Pi sessions get an exact conversation ID (a UUID) chosen by Deckhand at launch. They also get a readable session label, `dh-{title}-{id}`: the session title (a sub-session's path, its parents' names first), sanitised and cut to 40 characters, then the first 8 characters of the Deckhand session ID. A fresh restart (`S`) adds a `-fresh-…` suffix. With agent signals on, Claude is also passed `--settings <hooks JSON>` (see [Lifecycle signals](#lifecycle-signals-and-notifications)).

**Claude**:

```text
create   claude --session-id <uuid> --name dh-{title}-{id}
resume   claude --resume <uuid>
fork     claude --resume <parent-uuid> --fork-session --session-id <child-uuid> --name dh-{title}-{id}
```

An unknown ID asks you to press `S`, which creates a fresh ID. Claude forks can go into any worktree.

**Pi**:

```text
create   pi --session-id <uuid> --name dh-{title}-{id}
resume   pi --session-id <uuid>
fork     pi --fork <parent-uuid> --session-id <child-uuid> --name dh-{title}-{id}
```

`S` creates a fresh ID. Pi forks can go into any worktree.

**Codex**:

```text
create   codex                      (the conversation ID is captured from its hook or exit hint)
resume   codex resume <id>          (only when the ID is known; otherwise press S)
fork     codex fork <parent-id>     (the parent's ID must be known; parent's worktree only)
```

**Antigravity** (`agy`):

```text
create   agy                        (the conversation ID is captured from its exit hint)
resume   agy --conversation <id>    (only when the ID is known; otherwise press S)
fork     (not supported)
```

Every Antigravity launch also passes `--settings '{"trustedWorkspaces":[<its directory>]}'`, so it doesn't stop to ask whether to trust each new worktree. That setting lasts for that session only: Antigravity's own `settings.json` is never written. A first message goes as `-i <text>`, since Antigravity takes no prompt otherwise.

- **Antigravity's exit hint**: when it exits, also when Deckhand stops it, Antigravity prints `agy --conversation=<id>`. Deckhand keeps that ID, so `s` resumes the conversation. A session that never got a message prints none. When Deckhand wasn't there to read it (`deckhand restart`, a daemon crash or a reboot), `s` resumes the conversation Antigravity itself last recorded for the session's directory, if it was used during the session's last launch and no other Antigravity session shares that directory: they would overwrite each other's record, so then only `S` works. If the conversation is gone, Antigravity opens a fresh one with a warning instead of exiting.

- **Pi's files**: Pi session files live in Pi's normal session tree at `~/.pi/agent/sessions/`, not under `~/.deckhand`. They stay visible in Pi's own `/resume` UI under the readable label, and survive deletion of Deckhand state.
- **Sessions from older versions**: sessions an older Deckhand recorded without an exact conversation ID keep resuming by their stored name (Claude, `claude --resume <name>`) or session path (Pi, `pi --session <path>`).
- **Claude's exit hint**: Claude prints a `claude --resume "..."` command when it exits. Deckhand parses that final preview and keeps the conversation ID when it finds one. If Claude reports `No conversation found with session ID`, Deckhand shows a hint to press `S` instead of starting fresh silently.
- **Fresh restarts**: `S` restarts an exited session without its previous conversation ID. It asks for a second `S`, since the old conversation can't be resumed from Deckhand afterwards.
- **Forks**: a forked sub-session stores the parent's conversation ID (a top-level fork, its source's). Claude and Pi children get their own exact ID at launch. A Codex child's ID is captured like any Codex session's, never the parent's. `s` resumes the child's own conversation. Some forks fork the parent again with a new child ID on `s`: one that never launched, one whose fork failed (the parent had no saved conversation yet; a conversation is saved once it has a message) and one whose Codex ID was never reported.
- **Forks from older versions**: forks an older Deckhand made before it used `--fork-session` keep working. One stored with its `/branch` name resumes by that name; one still holding the parent's conversation ID forks again.

## Resume and handoffs

Claude and Pi get an exact conversation ID at launch (see [Agent identity](#agent-identity)), so `s` reopens that conversation even after a rename, a duplicate name or a fork. Codex's conversation ID is captured from an authenticated SessionStart callback or its `codex resume <id>` exit hint, and Antigravity's from its `agy --conversation=<id>` exit hint. `s` resumes a known conversation and `S` starts a fresh one. An unknown ID is an error: if Claude reports no conversation for its ID, the exited session says to press `S`, and an unknown Codex or Antigravity ID refuses `s`. Deckhand never guesses with `--last` or starts a blank conversation silently. The one fallback is Antigravity's own record of the conversation in the session's directory, and only one written during the session's last launch (see [Agent identity](#agent-identity)).

After a daemon crash, sessions are marked interrupted and keep their conversation IDs, notes and archive state. This is conversation recovery, not reconnection to a live process.

**Running many sessions**: each worker needs a socket and two pipes. To leave room for new sessions after a large resume, the daemon raises a low open-file limit at startup to 4,096 or the hard limit, whichever is lower. It leaves higher limits and system settings alone.

**Retrying failed resumes**: if Deckhand couldn't start a saved conversation (for example, `EMFILE: too many open files`), the next daemon offers it once in the same checklist, ticked and marked *resume failed*. This also works for failed resumes from earlier versions. Skipping it dismisses that attempt; `s` still retries it. A failed first launch, a fresh start, an agent that started and then exited, an archived session or a deleted worktree isn't included.

<a id="resuming-after-a-restart"></a>**Resuming after a restart**: when the daemon stops with sessions running (`deckhand restart`, a crash, a reboot), the next one remembers which were running and what each was doing. The next time a Deckhand window connects, it opens a checklist of them: every session the daemon had running, from any repository, each named `repo · session` with *was working*, *was waiting for you* or *was idle*. All are ticked. `space` ticks or unticks one, `a` ticks all (or none), `enter` resumes the ticked ones (as `s` does) and `esc` skips them. They boot three at a time, so dozens of agents never load at once: the next one starts as soon as one of the three has settled (its screen still, or waiting on a prompt), or after 30 s if one never does. The daemon does this, so it goes on if you close the window, and the top of the screen counts them (`Resuming 7 of 23…`); the status line says how it went once they are all back. Any sessions you don't resume are no longer offered, and `s` still resumes each. The ones you resume are no longer offered either, from the moment you press `enter` (a Deckhand opened while they wait their turn does not offer them again), even if one fails to start. A failed start can be offered again after the next daemon restart, as above. Resuming reopens a conversation and waits for you: a session that was working does not carry on by itself. A resumed session keeps an unread reply unread, and one that was waiting for you is listed under Unread (see [Relaunching](#relaunching-is-not-activity)); this also holds after upgrading from a version that did not record it, from the state that version saved (without the `said:` line or the question, which it never stored). One that can't be resumed (a Codex or Antigravity session whose conversation ID is unknown, a deleted worktree) is reported with the reason; the others still resume. `deckhand restart` says what it is about to interrupt: `5 running session(s) (2 working, 1 waiting for you, 2 idle)`.

`H` writes a private Markdown handoff to the state directory's `handoffs/` and opens it in Cursor or VS Code when available. It holds the notes, worktree metadata and a **Workspace changes** section, not a transcript. After reviewing it, `N` → *↳ From its handoff* creates a clean child session whose initial prompt is the document's path. It is not a fork and never types into a running terminal; export again after notes change. A handoff never includes terminal output, because it may contain secrets.

**Workspace changes** is gathered from Git when the handoff is exported. It contains the base ref, commits since the base (up to 30, then "+N more"), uncommitted files with their status (up to 50) and a committed diff stat against the base (`<base>...HEAD`: files changed, insertions, deletions and per-file counts). It lists only file names and numbers, never diff content. If Git fails, the section says *Git information unavailable* and the export still succeeds. Sessions outside a Git repository, or whose worktree was deleted, have no such section.

## Agent versions and updates

`G` opens the Agents screen (full width, like Settings). It has one row per agent with:

- its installed version (`<agent> --version`, found on the daemon's PATH, the one sessions launch with);
- its latest release (the npm `latest` dist-tag of `@anthropic-ai/claude-code`, `@openai/codex` and `@earendil-works/pi-coding-agent`). Antigravity has no npm package: its latest is the `version` in the manifest its own auto-updater reads for this platform (`https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/<platform>.json`, e.g. `darwin_arm64`), one plain request with curl's own User-Agent and nothing about you. It is not a documented API, so if it moves the latest is unknown again. Antigravity also updates itself in the background when it starts;
- a status (`up to date`, `update available`, `not installed`, `latest unknown`);
- how many running sessions use an older version.

Opening it looks the latest releases up again, up to about 10 s each; `R` repeats that. The daemon also checks in the background when it starts and at most every 6 hours. Offline, or without npm (or curl, for Antigravity), the latest is just unknown: there is no error.

`enter` runs the selected agent's own updater, non-interactively (stdin closed, the daemon's environment, at most 5 minutes): `claude update`, `codex update`, `pi update --self` (Pi itself, not its packages) or `agy update`. If the agent has running sessions, you are asked first. The details box shows the running state, then the new version or the updater's exit code and the last lines of its output. Leaving the screen does not stop it, and the footer says when it finished. Only one update per agent runs at a time. Agents that are not installed are left to `deckhand setup`. `esc` (or `h`) goes back. A failed update says so in the status line wherever you are, and `G` shows its output.

Updating never restarts sessions by itself. Each launch (create, `s`, `S`) records the version it started with. A running session whose version is older than the one now installed shows a dim `↑` before its agent glyph (the first marker dropped on a narrow sidebar). Its details line names both versions (`claude 2.1.287 · 2.1.290 installed`). After an update that leaves sessions on the older version, the Agents screen offers to restart them in a checklist (the same one as [after a restart](#resuming-after-a-restart)); `s` on an agent's row opens it at any time, for instance after updating outside Deckhand. It lists that agent's running sessions on an older version, from every repository. Idle ones are ticked; one that is working or waiting for you is not, since restarting it ends what it is doing. `enter` stops each ticked session and resumes its conversation on the new version, three at a time as after a restart (each is stopped only when its turn comes). You can also restart one yourself (`x`, then `s`). Exited sessions are never marked: their next start uses the installed version. When Deckhand or any installed agent has a newer release, the header's right side says so quietly, in one hint: `codex update · G`, `2 agent updates · G`, `deckhand 3.3.0 → 3.4.0 · G`, or both together (`deckhand → 3.4.0 + codex · G`, `deckhand → 3.4.0 + 2 agents · G`). Below 100 columns the Deckhand part drops the version it replaces.

### Updating Deckhand

Once a day the daemon asks GitHub which release is the latest: one plain request to `https://github.com/tejgor/deckhand/releases/latest`, with curl's own User-Agent, reading where it redirects. Nothing about you or your install is sent, and no token is used. The first look is a minute after the daemon starts; the answer is kept in `~/.deckhand/update-check`, so restarting the daemon does not look again within the day. Offline, rate-limited or without curl, there is simply no answer: nothing is shown, and the daemon log says why. Settings (`C`) turns it off (**Deckhand › Update check**, `"update_check": false` in `config.json`), and so does `DECKHAND_NO_UPDATE_CHECK=1`. Development builds never look.

A newer release shows in the header (`deckhand 3.3.0 → 3.4.0 · G`, see above), on the Agents screen's first line (`Deckhand 3.3.0 → 3.4.0 available · run deckhand update`), and in `deckhand doctor`. The header and the Agents screen read the answer when Deckhand starts and when you open `G`.

`deckhand update` updates Deckhand the way it was installed:

| Installed with | `deckhand update` runs |
| --- | --- |
| Homebrew | `brew upgrade tejgor/tap/deckhand` |
| The installer script | that release's installer, into the same directory, without touching your shell profile |
| `cargo install --git` | `cargo install --git https://github.com/tejgor/deckhand --tag vX.Y.Z --locked --force deckhand` |

It tells the method from the running binary: Homebrew's `Cellar` path, cargo's record of its installs (`~/.cargo/.crates2.json`), or the installer's receipt (`~/.config/deckhand/deckhand-receipt.json`), each only when it names this very binary. It prints the command and asks `Run it? [Y/n]` (`--yes` skips the question; without a terminal to ask on, `--yes` is required). The command's output shows as it runs. If it fails, Deckhand says so and leaves you the command to run yourself. For a `cargo install --path` from a checkout it prints the steps to update there ([dev-build.md](dev-build.md#updating-your-own-deckhand-from-this-checkout)); for a release archive, an install it can't place, one two methods claim, or a development build, it says what to do and links the release, and changes nothing.

After updating, the new `deckhand` compares itself with the running daemon. Another protocol means Deckhand won't use that daemon (and agents' `deckhand` commands fail) until it restarts; another build of the same protocol keeps working. Either way it offers `deckhand restart`, which asks first when sessions would be interrupted (`[y/N]`). Already on the latest release, `deckhand update` still makes that offer when an older daemon runs.

### The daemon's build

A daemon keeps running the binary it started from, so after an update the old one may still run. While it is another build of the same protocol, the header says so quietly (`daemon 3.3.0 · deckhand restart`, or `daemon 3.4.0 is newer · deckhand update` when the daemon is newer than this `deckhand`), and the Agents screen spells it out. `deckhand restart` replaces it; see [Installing](install.md#updating).

## Lifecycle signals and notifications

Agent signals have three states. Change them in Settings (`C` → the Agents rows in the Global column) or as `agent_hooks` in the user config (`~/.deckhand/config.json`, or `~/.deckhand-dev/config.json` for the dev build), keeping existing settings:

| `agent_hooks` | Agents that report signals |
| --- | --- |
| not set (the default) | Claude, Pi, and Antigravity with its plugin |
| `true` | Claude, Pi, Codex (Codex needs its hooks, below) and Antigravity with its plugin |
| `false` | None |

Notifications (`notifications`) are off unless you switch them on:

```json
{"agent_hooks": true, "notifications": true}
```

Notifications on their own still notify when a session exits; agent signals add *needs you* and *response ended*. Enable agent signals before creating or restarting sessions, since running agents are not reconfigured.

A notification's title names the repository (its folder name) and the session, without a sub-session's parents: `Deckhand: my-app · tests`.

**Notifications on macOS** come from **Deckhand**, with its anchor icon. macOS asks once whether to allow them: see [Allowing notifications on macOS](#allowing-notifications-on-macos). Elsewhere, Deckhand uses `notify-send`. Either way, notifications are best effort.

- **States**: supported hooks report **working**, **needs-input**, **response-ended**, **failed** and **limited**. Everything else stays unknown or activity-based. **Response-ended is not task success**, and silence is not completion. `!` jumps to the next session that needs you, including failed or interrupted exits.
- **Why it waits**: the session details under the list, a started task's details in the task list and the notification say what a session waits on, in one or two lines. That is `asks: <question>` for a question tool (`(+N)` when it asks more), `plan ready: <first line>` for plan approval, or a permission prompt: `wants to run: <command>`, `wants to edit: <file>`, `wants to fetch: <host>` or `wants to use: <tool>`. When a turn ends it is `said: <last line of its reply>`, and on failure the failure (`rate limited`, `API overloaded`, …). The agent's own generic notification text never replaces one of these. A question or plan approval counts as needs input, not working. This text is held in memory only: `state.json` never stores it, with one exception: a session relaunched with its reply unread (see [Relaunching](#relaunching-is-not-activity)) keeps that one reason line (its `said:` line, or what it asked while it waited on you, bounded as always) in `state.json`, so its details still show it after a daemon restart, until you read the reply or a new turn starts. A daemon that stops on its own terms (`deckhand restart`, a signal) writes it for the sessions it leaves running; after a crash only the unread state and its time survive. No other agent text is ever stored.
- **Approvals**: the agent's own approvals stay in its terminal. Attach to it (`enter`) to answer.
- **Settling**: a **working** signal the screen doesn't follow (no change for 5 s after it) becomes unknown, so the session shows idle. Claude sends no hook when `esc` interrupts it, even straight after a prompt.
- **Activity**: without a signal, a session shows working once its screen has kept changing for about a second (agents animate while they work), and idle after 5 s without change. A single redraw doesn't count, nor the echo of what you type to it. A new session shows starting until its first screen has been still for a second, then idle.
- **Claude**: unless `agent_hooks` is false, new launches check `claude --help` and pass hook settings for the supported events with `--settings` (the same flag also carries the [scroll settings](#scroll-speed), with or without hooks). They are `async` hooks, so the agent never waits on Deckhand. Repository and user agent config is not modified. `deckhand hooks` (no argument) prints these Claude-style settings.
- **Codex**: with `agent_hooks: true`, launches add `--no-daemon` when the installed Codex supports it, so callback identity is not shared through a Codex daemon. The isolated dev build requires `--no-daemon` even with signals off, and refuses Codex versions without it. Codex hooks can't be passed at launch, so set them up once in Codex's own config:
  1. Run `deckhand hooks codex` (`scripts/deckhand-dev.sh hooks codex` for the dev build).
  2. Save its output as `$CODEX_HOME/hooks.json` (by default `~/.codex/hooks.json`). If the file exists, merge it into its `hooks` object, replacing stale Deckhand entries. Check `config.toml` in the same directory for stale entries too.
  3. Trust the hooks with `/hooks` in Codex.

  Deckhand never writes to the Codex home. Check your version's [Codex hooks reference](https://learn.chatgpt.com/docs/hooks) for which events it supports.
- **Checking Codex hooks**: Settings checks them only while agent signals are on and a Codex home exists. It then shows **⚠ Codex** on the row, with the command above, when no hook calls this Deckhand or one calls another Deckhand install. A hook that still calls the old Node bridge counts as another install. Settings never names stale `node … cli.js hook` entries; `deckhand doctor --check` (read-only) does, in `hooks.json` and `config.toml`, whether or not signals are on.
- **Pi**: unless `agent_hooks` is false, launches load Deckhand's Pi extension (`--extension ~/.deckhand/agent-plugin/pi/deckhand-signals.js`, written by Deckhand and rewritten when a new version changes it; nothing is installed in Pi's own configuration). On Pi's own events it runs `deckhand hook` without waiting for it, so Pi is never slowed down: a run starting and each model request (working), a dialog one of Pi's extensions opens (`confirm`, `select`, `input`…: *needs you*, with the dialog's title) and its end, and the run settling: done with the reply's last line, failed with Pi's error (*rate limited* for a rate limit or quota), or interrupted by Esc. Pi itself never asks before running a command, so a permission prompt can't happen. A Pi without `--extension` gets nothing, and works as before: screen activity only.
- **Antigravity**: its hooks come with Deckhand's plugin (`deckhand plugin agy`, see [What agents are told](#what-agents-are-told)), whose `hooks.json` runs `deckhand hook` on three of agy's events: a new conversation's start (which names its conversation, so `s` can resume it even if Deckhand never sees agy exit), each model call (working) and the end of a turn (done, or failed with agy's error). agy has no event for a permission prompt or a question, so there is no *needs you* from Antigravity, and an Esc that cancels a turn sends nothing (the screen settles it). The plugin is global, so its hooks run in every agy session, but outside a Deckhand session they answer at once without starting `deckhand`; with `agent_hooks` false the daemon ignores them. agy waits for each hook (`deckhand hook` takes about 40 ms), which is why there is none per tool call. Without the plugin: screen activity only, like Pi.
- **Callbacks** must carry the launch's secret token and launch ID. Stale and unauthorised callbacks are rejected, and one that started before the last applied callback is dropped (async hooks can arrive out of order). A native subagent's events are ignored except its permission prompts, which block the session's terminal, and the tool use after one (the prompt was answered).
- **The `deckhand hook` bridge** reads bounded input and forwards only lifecycle fields: event name, session and agent IDs, tool name, notification and error types. It also forwards, each bounded, what the reason line is made from: a question tool's questions and options, a plan, a permission prompt's command, file path or URL, the end of the last reply and a notification's text. Other tool input and all tool output stay in the hook process. It never starts a daemon and always prints `{}`, so it never approves, blocks or alters an agent action.
- **When notifications fire**: the daemon sends one when a session starts needing you (and when a waiting session's reason changes) and when a process exits. Their text is the reason line when there is one (a question, a command awaiting permission, the last line of a reply), never terminal output.

See also [Claude's hook guide](https://code.claude.com/docs/en/hooks-guide).

### Allowing notifications on macOS

macOS asks once whether Deckhand may show notifications. Deckhand makes sure you see that question:

1. Switch Notifications on in Settings (`C`, the Agents rows). Deckhand sends a test notification straight away, so macOS's prompt appears while you are looking.
2. Allow Deckhand in the prompt.

If you missed the prompt, dismissed it or chose not to allow:

- Open System Settings › Notifications › Deckhand and switch on **Allow Notifications**. Choose **Persistent** as the alert style if you want each one to stay until you dismiss it.
- Deckhand appears in that list only once it has asked. If it isn't there, switch Notifications off and on in Settings to send the test again.
- While macOS blocks Deckhand or still waits for an answer, the Notifications row in Settings shows `⚠ macOS` with the fix under it. `deckhand doctor --check` reports the same, and the daemon notes it once in `~/.deckhand/daemon.log`.

While the prompt is unanswered, or after you turn notifications off in System Settings, Deckhand shows nothing in their place.

**How it works**: the daemon keeps a small background app, `Deckhand.app`, in the state directory (`~/.deckhand/Deckhand.app`). It is a copy of the binary, signed ad hoc, registered with LaunchServices and rebuilt when the binary changes. Your answer carries over to new versions, because macOS remembers it by the app's identifier (`io.github.tejgor.deckhand`). If the app can't post at all (for example when the state directory is under a temporary directory, where macOS ignores apps), Deckhand falls back to `osascript`, which shows the Script Editor icon.
