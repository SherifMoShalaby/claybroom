# How Claybroom cleans

The rules Claybroom follows: what it scans, what it ticks for you, and what it never touches.
`mechanics.json` lists the same values in machine-readable form, and `cargo test` checks that the
build does what it says (see the end of this file). Values marked **estimated** are best guesses
that haven't been checked on that operating system yet.

## Safety

* Nothing is removed without a Clean button and a confirmation. The one exception: with AI cleaning
  (since v0.1.13), once the person turns on "Let AI tools clean junk", an AI tool may delete
  regenerable junk (caches, logs, developer leftovers) without a prompt each time; everything else still needs
  the person's yes.
* Personal files (Downloads, large files, duplicates, photos) go to the Trash. Regenerable junk
  (caches, logs, browser data) and the Trash itself are deleted permanently.
* Protected folders are never touched: `/System/` on macOS; `C:\Windows\System32` on Windows and
  `/usr /bin /sbin /etc /boot /lib` on Linux (estimated).
* Symbolic links are never followed; unreadable files are skipped and counted.
* Saved passwords and autofill are never ticked for you and never part of scheduled cleaning.
* Caches of open apps are left alone, and Claybroom says which apps to close: an App caches folder
  named by a running app's bundle id, the id's last part or the app's name, its vendor folder
  holding the app's folder (`Google/Chrome`), or anything inside its container. Elsewhere (estimated)
  process names stand in for bundle ids.

* Temp folders in use are left alone (Windows, where the temp folder holds programs' working files): an entry of
  `%TEMP%` or `C:\Windows\Temp` is ticked only when nothing inside it, at any depth, changed or was created in the
  last **7 days**. Newer ones are listed as "In use", stay out of "Suggested", "Select all" and the category's tick
  box, and can only be ticked one by one in the window; AI tools can't clean them. Ticked entries are checked again
  just before the clean.

## Clutter categories

| Category | Folder scanned (macOS) | Not cleaned |
|---|---|---|
| App caches | `~/Library/Caches`, each sandboxed app's `Data/Library/Caches` | `com.apple.Safari/Extensions`, `fontconfig`, `Java` |
| | `/Library/Caches` and `getconf DARWIN_USER_CACHE_DIR` (setting "Include system caches and logs") | `com.apple.FontRegistry`, `com.apple.metadata.mdworker` |
| Log files | `~/Library/Logs`, sandboxed apps' `Data/Library/Logs`; `/Library/Logs` (system setting) | |
| Trash | `~/.Trash` (empty folders removed too), and each external drive's `.Trashes` | `MobileBackups`; Mac OS Extended (HFS) drives |
| Downloads | `~/Downloads` (setting "Include Downloads") and Mail's download folders | |
| Developer leftovers | `~/Library/Developer/Xcode/{DerivedData,Simulators}`, npm's `_cacache` | |
| AI tools | Claude's `Cache`, `Code Cache`, `GPUCache`, `GraphiteDawnCache`, `Shared Dictionary`; `~/.claude/cache`; `~/.codex/cache`; Cursor's and VS Code's `Cache`, `CachedData`, `logs` (and VS Code's `CachedExtensionVSIXs`); `~/.lmstudio/server-logs`; `~/.ollama/logs`; old Claude Code versions in Claude's `claude-code` and `claude-code-vm` (all but the newest). Skipped while that tool runs. | Chats, sessions, models, keys and settings (never listed) |
| AI models | Ollama models (`~/.ollama/models` or `OLLAMA_MODELS`: a model is its manifest plus the data files no other model uses), Hugging Face `~/.cache/huggingface/hub/models--*`, LM Studio `~/.lmstudio/models/<publisher>/<model>` (older: `~/.cache/lm-studio/models`). **Never ticked; to the Trash.** Skipped while Ollama or LM Studio runs. | Ollama's key (`id_ed25519`), settings, shared data files |
| Junk on external drives | each `/Volumes/*`: `.DS_Store`, `._*` files, `.fseventsd`, `.Spotlight-V100`, `.TemporaryItems`, `.VolumeIcon.icns` | Mac OS Extended (HFS) drives |
| Large files | the home folder (or the whole computer, setting) | Applications; app data (`~/Library`, `AppData`) and any Photos library (`*.photoslibrary`) at any depth |

Windows (estimated): app caches = `%TEMP%`, `%LOCALAPPDATA%\Temp`; system cache = `C:\Windows\Temp` (ticked after
7 quiet days, see Safety);
logs = `%LOCALAPPDATA%\CrashDumps`, `C:\Windows\Logs`; Trash = `X:\$Recycle.Bin\<own SID>`.
AI tools (estimated): the same folders under `%APPDATA%` (Windows) or `~/.config` (Linux) instead of `~/Library/Application Support`.
Linux (estimated): app caches = `~/.cache`; system cache = `/var/cache`; logs = `/var/log`;
Trash = `~/.local/share/Trash/{files,info}`.

## Old Claude Code sessions (Settings › AI tools)

* A session is `~/.claude/projects/<project>/<id>.jsonl` with its `<id>/` folder and `~/.claude/file-history/<id>/`.
  It's offered when none of its files changed in the last **60 days**. Nothing is ticked or archived without
  pressing ARCHIVE twice.
* One archive per month in Claybroom's folder (`archives/claude-code-YYYY-MM.claybroom.zst`): zstd level 9
  with long-range matching, an index with each file's size, date and BLAKE3 hash.
* The archive is read back and checked against the index and the originals before the originals move to
  the **Trash**.
* Restore puts files back at the same place with their dates and never overwrites a file that exists (the
  archive is then kept). A fully restored archive goes to the Trash. Claude Code's own `cleanupPeriodDays`
  (30 days by default) is reported, never changed.

## Undo

* Every clean that moves things to the Trash is noted (path, size, date) for **90 days** in Claybroom's
  folder. The Done screen offers **PUT THEM BACK**; `claybroom --undo` lists the notes, `--undo <id>` uses one.
* An item is found in the Trash by name (Finder may add a time to a repeated name), size and date on macOS,
  and by the system Trash's record of its original place on Windows and Linux (estimated). It goes back only
  if nothing is in its place now. Items deleted for good (regenerable junk) can't be put back.
* On macOS this needs Full Disk Access: without it the Trash is hidden, and Claybroom says so.

## Thresholds and defaults

| Setting | Options | Default |
|---|---|---|
| Large files minimum size | 250 MB, 500 MB, 1 GB, 2 GB, 5 GB, 10 GB | 1 GB |
| Duplicates minimum size | 16 KB, 500 KB, 1 MB, 10 MB, 50 MB | 500 KB |
| Large apps | 500 MB, 1, 2, 5, 10, 15 GB | 1 GB |
| Unused apps | 1, 3, 6 months, 1 year | 6 months or more |

Skip hidden files when finding duplicates: **on**. Send removed copies to the Trash: **on**.
Include Downloads, external drives, system caches and logs: **on**.
Size labels use decimal units (1 KB = 1000 bytes).

## Browsers

Safari, Chrome, Firefox, Opera, Edge, Brave, Vivaldi. Categories: Cookies, Caches, Browsing
history, Saved form data, Autofill passwords. Suggested: caches ticked,
everything else unticked (history, cookies, form data and passwords are yours to decide on). A running browser is skipped and Claybroom says which ones to close.

Extras:
* **Cookie allowlist** (with import from bookmarks): Chrome-family and Firefox cookie rows of other
  sites are deleted; Safari's `Cookies.binarycookies` is rewritten keeping the allowlisted sites'
  records byte for byte. A file that doesn't rebuild exactly as read is left alone.
* **Only delete history older than…**: Chrome-family, Firefox and Safari history databases are
  edited row by row. Firefox bookmarks in `places.sqlite` are kept.
* **Scheduled cleaning** (Never / Daily / Weekly / Monthly per browser) and **automatic Trash
  emptying** (items older than 1/3/7/14/30 days, default off, 7 days): an hourly background job
  (launch agent on macOS, scheduled task on Windows, systemd user timer on Linux) runs
  `claybroom --scheduled-clean`. The job exists only while a schedule is on.

## Duplicates

* Duplicates are files with 100% identical content, names may differ. Same-size files are compared
  by a hash of their first 64 KB, then whole (BLAKE3). `node_modules`, app data (`~/Library`, `AppData`) and any
  Photos library (`*.photoslibrary`) are skipped, at any depth.
* Whole folders that are copies are listed too (every file inside has an identical twin at the same
  place; `.DS_Store`, `Thumbs.db`, `desktop.ini` don't count).
* Groups: Pictures, Songs, Videos, Documents, Others (by extension). Preselect: Keep newest
  (default) / Keep oldest / Select none. A warning appears when every copy in a group is ticked.
* When copies have the same date, the one kept is the one outside Downloads, the Desktop and the Trash.

## Photos

Looks in Pictures, Desktop, Documents, Downloads and (macOS, setting) the Photos library, read only.
JPEG, PNG and HEIC over 50 KB, at most 3000, read at 256 px:
* weak photo: brightness under 35 or over 225, variance of the Laplacian under 60 (blurry),
  brightness spread under 18 (poor contrast) (estimated);
* look-alikes: 64-bit difference hash at most 5 bits from the group's first photo, same shape,
  taken within 10 minutes (estimated). The sharpest stays unticked.

Photos-library photos are never deleted as files: Claybroom puts them in a Photos album to review.
HEIC is read through `sips` on macOS, or ImageMagick, `heif-convert`, ffmpeg or Windows' own HEIF
decoder elsewhere.

## Apps and startup items

* Apps are listed at once, then sizes, last-used dates and leftovers are measured in the background.
  macOS leftovers: `~/Library/{Caches, Preferences, Application Support, Logs, Containers, Saved
  Application State, HTTPStorages, WebKit, Cookies, LaunchAgents, Group Containers, Application
  Scripts}` and `$TMPDIR`, by bundle id or name. The app and its leftovers go to the Trash.
  Windows runs the app's own uninstaller. Linux removes Flatpak and Snap apps, and apps owned by
  dpkg/apt, rpm/dnf or pacman (through pkexec).
* macOS, apps removed some other way (dragged to the Trash, say): Claybroom remembers the bundle
  ids it has seen installed. One that's gone is listed on the Apps screen as "removed, files left
  behind", with only the leftovers above. Never ticked; they go to the Trash. A leftover that a
  still-installed app would also match is left alone, and apps without a bundle id aren't tracked.
  While Claybroom runs in the menu bar it checks **every second**. An app found in the Trash is
  asked about at once; one gone some other way after **3 seconds** (an update puts it back
  sooner). It asks once, in a small card that drops
  down from the menu-bar icon (inside the window when the window is open): **SHOW ME** opens
  Apps, **MAYBE LATER** closes it. Not a system notification, so Do Not Disturb doesn't hide it.
  Settings › Alerts: **Tell me when a removed app leaves files behind** is **on**. Apps
  removed before Claybroom first saw them aren't found.
* Startup items: login items, launch agents and launch daemons. Off moves the item to Claybroom's
  own store so On can put it back. System-wide items need an administrator.
* Items the system refuses for lack of permission can be removed with the system's own
  administrator prompt; only those exact items, never protected paths.

## Super Clean

One scan runs junk and browsers, duplicates, photos, unused apps and startup items at the same
time. Results come in two lanes:

* **Safe to clean now**: the recommended junk categories (caches, logs, developer leftovers, web
  cache, external-drive helper files and the Trash), ticked for you.
* **Your call**, never ticked for you: your own files and browser data (Downloads, large files,
  browsing history, cookies, form data, passwords), extra duplicate copies (the newest is kept),
  bad and look-alike photos, apps not opened for the period in Settings, and startup items that
  can be turned off without an administrator (login items are left to the Startup screen).

The headline shows what's safe to clean, and how much more there is to review. Before cleaning,
the confirmation lists each outcome with its count: deleted for good, moved to the Trash, apps
uninstalled with their leftovers, startup items turned off. Open browsers and apps are skipped.
Design notes: `docs/super-clean-options.md`.

## Statistics

All time or past month: space and items removed, as "enough space for about" N pictures (3 MB),
minutes of video (16 MB/min) or songs (4 MB). Includes what the background job cleaned.

## Privacy and updates

Claybroom sends nothing anywhere. The only network call is the update check (off by default): it
asks GitHub's releases API, through the system's `curl`, for the repository named in `Cargo.toml`.
Updates are downloaded by the person, never installed silently.

## AI tools (MCP)

`claybroom --mcp` answers AI tools over stdin/stdout. Settings › AI tools: **Let AI tools use
Claybroom** is **on** (when off, only a status saying so answers, checked on every request); what
they see when their setup passes no `--privacy` is **file names and `~/` locations** (also: sizes and
counts only, or full paths).

Cleaning by AI tools (since v0.1.13): **Let AI tools clean junk** is **off**. When on, an AI tool
may delete regenerable junk without a prompt; personal files, emptying the Trash and browser data
need the person's yes in the AI tool's own prompt every time, and passwords, apps, startup items and
AI models are never cleaned by AI tools. Personal files go to the Trash, and one copy of every
duplicate or look-alike group is always kept. A plan expires after **10 minutes** and holds at most
**2000 items** or **20 GB**; cleans are at least **30 seconds** apart, shared by every AI tool. Each
clean is written to `mcp-audit.jsonl` and listed in Settings › AI tools. macOS: **Let AI tools use
Claybroom's Full Disk Access** is **off**.

## How this file is checked against the build

`claybroom --mechanics mechanics-measured.json` runs the real scanners on throw-away files in the
temp folder and writes what the build actually does: size limits from files one byte below and at
each limit, excludes from folders holding the excluded names, selection rules from sample files,
and lists and defaults from the code the app uses. `cargo test` compares every measured value with
`mechanics.json` and fails on any difference.
