# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Claybroom: a free, MIT-licensed disk cleaner for macOS, Windows and Linux, in Rust + egui (eframe).
Crate name `claybroom`.

## Commands

```sh
cargo build --release && ./target/release/claybroom
cargo test                                   # unit tests + mechanics.json check
cargo test <name>                            # single test, e.g. cargo test system_folder_is_protected
cargo test -- --ignored --nocapture          # read-only scans of the real computer
./target/release/claybroom --page clutter    # open a screen directly (quick|clutter|browser|duplicates|photos|apps|startup|monitor|stats|settings|tray)
./target/release/claybroom --page clutter --scan --screenshot out.png   # screenshot after the scan (--during: while scanning)
./target/release/claybroom --mechanics out.json   # measure what the build does, no window
./target/release/claybroom --mcp [--privacy minimal|names|full]   # MCP server on stdio for AI tools (scans; cleaning once the person allows it)
./target/release/claybroom --connect [--list|--remove] [tool…]   # add itself to AI tools' configs (src/connect.rs), then self-test
cargo test --test mcp_clean                  # drives --mcp end to end over stdio, cleaning included, in a temp home
./target/release/claybroom --archive-sessions [days|--list|--restore <file>]   # pack old Claude Code sessions (src/archive.rs)
./target/release/claybroom --undo [id]           # list cleans that Trashed things, or put one back (src/undo.rs)
cargo test --no-default-features --features mcp   # the read-only MCP build (no cleaning tools)
# Debug builds read CLAYBROOM_TEST_HOME as the home folder on every OS (Windows ignores HOME); the stdio tests use it.
sh packaging/macos-dmg.sh                    # universal .app + dist/Claybroom-v<version>.dmg
sh packaging/homebrew-cask.sh                # dist/claybroom.rb for the dmg (own tap; homebrew/cask needs notarisation)
sh packaging/winget.sh                       # dist/winget/*.yaml + zip, from dist/claybroom.exe
sh packaging/linux-appimage.sh               # x86_64 Linux, after cargo build --release
sh packaging/linux-deb.sh                    # same, dist/Claybroom-v<version>-linux-x64.deb (Depends list in the script)
# shell::exe() is the path anything that relaunches Claybroom must use ($APPIMAGE inside an AppImage).
```

Other CLI modes in `src/main.rs`: `--scheduled-clean` (what the hourly background job runs) and
`--write-icon <png> <size>` (the icon is drawn in code by `kit::app_icon`; used by the DMG script).

Releases: `.github/workflows/release.yml` runs `cargo test` and builds on macOS/Windows/Ubuntu when a `v*` tag
is pushed. To cut one, follow the `release` skill (`.claude/skills/release/SKILL.md`), which drives
`sh packaging/cut-release.sh prepare|publish|notes <version>` and writes the notes. Linux builds need GTK 3 / appindicator dev packages (list in the workflow).
Its `publish` job then commits the new cask to SherifMoShalaby/homebrew-claybroom and opens a microsoft/winget-pkgs
PR from the SherifMoShalaby/winget-pkgs fork, using the `PACKAGES_TOKEN` secret (classic token, `public_repo`); it skips both without it.

## Architecture

- **One egui app struct** `Sweep` in `src/main.rs` (`impl eframe::App`), with a `Page` enum for screens.
  Long work runs off the UI thread via `spawn(ctx, f) -> Receiver<T>` and is collected each frame with
  `poll(&mut job)`; follow that pattern for new scans.
- **Engine vs UI split**: `clean.rs` is the scanning/removal engine (clutter categories, browsers, large files,
  BLAKE3 duplicates); `photos.rs`, `apps.rs` (uninstall + startup items per OS), `browser_pro.rs` (edits browser
  SQLite DBs row by row: cookie allowlist, history-older-than), `schedule.rs`, `sensors.rs`, `update.rs` are
  other engines. `screens.rs` (scan/results/done) and `tabs.rs` (photos, apps, startup, monitor, stats,
  settings) are UI. `kit.rs` = theme, fonts, icons, widgets; `illus.rs` = code-drawn animated illustrations.
- `super_clean.rs` runs every scanner at once and splits results into "Safe to clean now" vs "Your call"
  (never pre-ticked); its "See all" reuses the existing screens with the same results.
- `mcp.rs` (Cargo feature `mcp`, on by default): `--mcp` serves read-only scan tools with rmcp; tokio only starts in that mode. The cleaning tools (`plan_clean`/`commit_clean`/`cancel_plan`) are in `mcp_clean.rs` behind the `mcp-clean` feature (default, shipped since v0.1.13); they remove nothing until the person turns on "Let AI tools clean junk". `mcp_broker.rs` (same feature, macOS): `--mcp` pipes to a `--mcp-broker` process started via `open` so Claybroom's own Full Disk Access applies. Nothing in an MCP scan path may write to stdout (it's the protocol stream).
- `tray.rs` + `panel.rs`: menu-bar/tray icon; the main window turns into the panel (`--page tray`) and keeps
  running when closed. `tour.rs`: first run (macOS Full Disk Access guide). `shell.rs`: Finder Quick Action /
  Explorer menu / GNOME script and notifications.
- Per-OS code is `#[cfg(target_os = ...)]` inline, not separate modules.

## Rules that must hold

- **Safety**: all removal goes through `clean::remove_path`, which refuses anything `protected()` (`/System/`,
  `/`, plus estimated Windows/Linux system dirs). Personal files go to the Trash (`trash` crate); only
  regenerable junk is deleted for good. Nothing is removed without a confirmation (the one exception: regenerable junk via AI tools, once the person turned on "Let AI tools clean junk"). Cleans take `clean::CleanLock` (`clean.lock`, shared by the window, the scheduled job and MCP). Saved passwords/autofill are
  never ticked for you or cleaned on a schedule; running browsers are skipped.
- **Mechanics sheet**: cleaning rules and thresholds are described in `MECHANICS.md`; unchecked values are
  marked *estimated* (all Windows/Linux paths).
  `mechanics.json` lists the values; `src/mechanics.rs` measures what the build actually does, and `cargo test`
  fails if they disagree. When changing a rule or default, update `MECHANICS.md`, `mechanics.json` and the code
  together.
- **Privacy**: the only network call is the opt-in update check (`update.rs`, via the system `curl`, off by
  default). Don't add network dependencies.
- Size labels are decimal (1 KB = 1000 bytes).
