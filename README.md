<div align="center">

<img src="docs/images/icon.png" width="112" alt="Claybroom icon">

# Claybroom

**Free up space on macOS, Windows and Linux, and let your AI help on your terms.**<br>
A free, open-source cleaner for junk, browser data, duplicates and blurry photos.<br>
Ask Claude, Codex or Cursor what's taking space; you decide how much of your files they see.

[![Latest release](https://img.shields.io/github/v/release/SherifMoShalaby/claybroom?style=flat-square&color=c8623f&label=release)](https://github.com/SherifMoShalaby/claybroom/releases/latest)
[![Build](https://img.shields.io/github/actions/workflow/status/SherifMoShalaby/claybroom/release.yml?style=flat-square&label=build)](https://github.com/SherifMoShalaby/claybroom/actions/workflows/release.yml)
[![Downloads](https://img.shields.io/github/downloads/SherifMoShalaby/claybroom/total?style=flat-square&color=8a9a5b)](https://github.com/SherifMoShalaby/claybroom/releases)
[![Licence: MIT](https://img.shields.io/badge/licence-MIT-6b5b4e?style=flat-square)](LICENSE)
<br>
![macOS](https://img.shields.io/badge/macOS-Apple%20silicon%20%7C%20Intel-2b2b2b?style=flat-square&logo=apple&logoColor=white)
![Windows](https://img.shields.io/badge/Windows-x64-2b2b2b?style=flat-square&logo=windows&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-x64-2b2b2b?style=flat-square&logo=linux&logoColor=white)
![Rust](https://img.shields.io/badge/built%20with-Rust-2b2b2b?style=flat-square&logo=rust&logoColor=white)

[**Install**](#install) · [AI tools](#ask-your-ai) · [Safety](#safe-by-default) · [FAQ](#faq)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/super-dark.jpg">
  <img src="docs/images/super-light.jpg" width="860" alt="Super Clean results: what's safe to clean now, and what's your call">
</picture>

</div>

## Why Claybroom

- **One scan, two answers.** Super Clean checks junk, browsers, duplicates, photos, unused apps and startup items at once, then splits the results: **safe to clean now**, and **your call** for anything personal.
- **Your AI can ask, not snoop.** AI tools see sizes only, file names, or full paths: you pick. One switch turns them off.
- **Browser privacy like CCleaner.** Keep the sites you stay signed in to, and delete only history older than a set age, in Safari, Chrome, Firefox, Edge, Brave, Opera and Vivaldi.
- **Photo review.** Finds blurry, dark and look-alike shots, including your Photos library on macOS, and always keeps the sharpest.
- **Free, local, no account.** Every feature, on three systems, with no telemetry.

<details>
<summary><b>Everything it does</b></summary>
<br>

| | |
|---|---|
| **Clean clutter** | App caches, logs, the Trash, old downloads, developer leftovers (Xcode, npm), junk on external drives, large files |
| **Find duplicates** | Files and whole folders with identical content (BLAKE3); keep the newest or oldest copy in one click |
| **Analyze photos** | Blurry, too dark or bright, low-contrast and look-alike shots, HEIC included |
| **Clean browsers** | Caches, history and cookies, on a schedule if you like, with a cookie allowlist |
| **Apps and startup** | Uninstall apps with their leftovers; turn off items that start with your computer |
| **System monitor** | CPU, memory, temperatures, fans, disks and battery, also from the menu bar or tray |
| **Also** | Quick Clean, hourly scheduled cleaning, statistics, and a "Find duplicates with Claybroom" item on folders' right-click menu |

<p align="center"><img src="docs/images/tour.gif" width="760" alt="A tour of Claybroom's screens"></p>
</details>

## Install

| | |
|---|---|
| **macOS** | `brew install --cask sherifmoshalaby/claybroom/claybroom`, or the `.dmg` |
| **Windows** | The `.exe` (also as [`claybroom.exe`](https://github.com/SherifMoShalaby/claybroom/releases/latest/download/claybroom.exe), a name that never changes) |
| **Debian / Ubuntu** | `sudo apt install ./Claybroom-v<version>-linux-x64.deb` |
| **Other Linux** | The `.AppImage` or `.tar.gz` |

All files are on the **[latest release](https://github.com/SherifMoShalaby/claybroom/releases/latest)**. The app isn't signed yet: on macOS, right-click it › **Open** the first time; on Windows, **More info › Run anyway**. On macOS, allow **Full Disk Access** when the app asks, so it can see the Trash, Mail downloads and every browser.

## Ask your AI

Add Claybroom to Claude Code, Claude Desktop, Codex or Cursor, then ask "what's taking space?" or "which duplicates can go?". **Settings › AI tools › CONNECT** adds Claybroom to every AI tool it finds and checks that it answers. Turn on **Let AI tools clean junk** and the AI can clean too: junk right away, anything personal only after your yes in its own prompt. Details: [docs/ai-tools.md](docs/ai-tools.md).

## Safe by default

Nothing is removed without your confirmation (or, for junk only, your switch that lets AI tools clean it). Only junk that apps rebuild is ticked for you. Personal files go to the **Trash**, system folders are never touched, and saved passwords are never ticked. The exact rules are in [`MECHANICS.md`](MECHANICS.md), and the test suite checks the build against them. The only network request is an update check, off by default.

## FAQ

<details>
<summary><b>Why does it want Full Disk Access on macOS?</b></summary>
<br>
Without it, macOS hides the Trash, Mail downloads and some browser folders from every app, so Claybroom would find less. It reads those folders only to show you what can be cleaned.
</details>

<details>
<summary><b>Is it the first cleaner that works with AI tools?</b></summary>
<br>
No. Several open-source cleaners have MCP servers. Claybroom's take: a full cleaner on three systems, where you choose how much your AI sees, and where your personal files are only cleaned after your own yes.
</details>

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers building from source and the rules every change keeps. Windows and Linux testers are especially helpful right now.

[MIT](LICENSE) licence. Bundled fonts: Roboto (Apache 2.0) and Source Serif 4 (SIL OFL 1.1); see [`assets/FONTS-LICENSE.txt`](assets/FONTS-LICENSE.txt).
