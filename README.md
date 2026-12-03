<div align="center">

<img src="docs/images/icon.png" width="112" alt="Claybroom icon">

# Claybroom

**Your AI can clean your disk. Only you can say yes to your files.**<br>
A free, open-source cleaner for macOS, Windows and Linux: junk, browser data, duplicates and blurry photos.<br>
Ask Claude, Codex or Cursor to free up space. You choose what they see and what they may touch.

[![Latest release](https://img.shields.io/github/v/release/SherifMoShalaby/claybroom?style=flat-square&color=c8623f&label=release)](https://github.com/SherifMoShalaby/claybroom/releases/latest)
[![Build](https://img.shields.io/github/actions/workflow/status/SherifMoShalaby/claybroom/release.yml?style=flat-square&label=build)](https://github.com/SherifMoShalaby/claybroom/actions/workflows/release.yml)
[![Downloads](https://img.shields.io/github/downloads/SherifMoShalaby/claybroom/total?style=flat-square&color=8a9a5b)](https://github.com/SherifMoShalaby/claybroom/releases)
[![Licence: MIT](https://img.shields.io/badge/licence-MIT-6b5b4e?style=flat-square)](LICENSE)
<br>
![macOS](https://img.shields.io/badge/macOS-Apple%20silicon%20%7C%20Intel-2b2b2b?style=flat-square&logo=apple&logoColor=white)
![Windows](https://img.shields.io/badge/Windows-x64-2b2b2b?style=flat-square&logo=windows&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-x64-2b2b2b?style=flat-square&logo=linux&logoColor=white)
![Rust](https://img.shields.io/badge/built%20with-Rust-2b2b2b?style=flat-square&logo=rust&logoColor=white)

[**Install**](#install) · [Website](https://sherifmoshalaby.github.io/claybroom/) · [Ask your AI](#ask-your-ai) · [How it stays safe](#safe-by-default) · [FAQ](#faq)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/super-dark.jpg">
  <img src="docs/images/super-light.jpg" width="860" alt="Super Clean results: what's safe to clean now, and what's your call">
</picture>

</div>

## Why Claybroom

- **Your AI asks, you decide.** Your AI can clean junk that apps rebuild by themselves. Anything personal, like downloads, duplicates or photos, needs your yes in the AI tool's own prompt, every time. The AI can't say yes for you.
- **You choose what your AI sees.** Sizes only, file names, or full paths. File contents and photos are never sent, and one switch turns AI access off.
- **One scan, two answers.** Super Clean checks junk, browsers, duplicates, photos, unused apps and startup items at once, then splits the results: **safe to clean now**, and **your call** for anything personal.
- **Browser privacy like CCleaner.** Keep the sites you stay signed in to, and delete only history older than a set age, in Safari, Chrome, Firefox, Edge, Brave, Opera and Vivaldi.
- **Photo review.** Finds blurry, dark and look-alike shots, including your Photos library on macOS, and always keeps the sharpest.
- **Free, local, no account.** Every feature on three systems, with no telemetry and no upsell.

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

Three steps, about a minute:

1. Install Claybroom (below) and open it.
2. **Settings › AI tools › CONNECT**. Claybroom adds itself to Claude Code, Claude Desktop, Codex, Cursor, VS Code and more, then checks that it answers.
3. Ask your AI.

```text
You:    What's taking space on my Mac, and what's safe to clean?
Claude: 18.3 GB is junk that apps rebuild by themselves: app caches (9.1 GB), Xcode's
        DerivedData (6.4 GB) and logs. Your Downloads hold 14.6 GB of duplicate copies.
        Want me to clean the junk, and show you the duplicates?
You:    Yes, the junk. And move the duplicate installers in Downloads to the Trash.
Claude: Junk cleaned: 18.3 GB freed. For the duplicates, Claybroom is asking you to confirm.
        [ Claybroom: Move 6 files (2.1 GB) to the Trash? One copy of each stays.  Yes / No ]
```

*An example conversation. Your numbers will differ.*

AI tools can only look until you turn on **Let AI tools clean junk** in the same place. Details: [docs/ai-tools.md](docs/ai-tools.md).

## Safe by default

- **Nothing personal goes without your yes.** Only junk that apps rebuild is ticked for you. Personal files go to the **Trash**, and one copy of every duplicate is always kept.
- **Your AI can't go around Claybroom.** It never names a file: it picks items from Claybroom's own scan, and Claybroom checks each one again just before cleaning. Saved passwords, apps and startup items are off-limits to AI tools, and large files or duplicates inside app data and the Photos library are never offered.
- **The rules are written down and tested.** [`MECHANICS.md`](MECHANICS.md) lists every folder, limit and default, and the test suite fails if the app does something else. AI cleaning had a [security review](docs/security-review.md) before it shipped.
- **Nothing leaves your computer.** The only network request is an update check, off by default.

## FAQ

<details>
<summary><b>Can my AI delete my files?</b></summary>
<br>
Not without you. With <b>Let AI tools clean junk</b> on, an AI tool can clean caches and logs that apps rebuild. Downloads, large files, duplicates, photos, browser history and the Trash each need your yes in the AI tool's prompt, every time. Personal files go to the Trash, not away for good. Saved passwords, apps and startup items are never cleaned by an AI tool.
</details>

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

If Claybroom freed up space for you, a ⭐ helps others find it.

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers building from source and the rules every change keeps. Windows and Linux testers are especially helpful right now.

[MIT](LICENSE) licence. Bundled fonts: Roboto (Apache 2.0) and Source Serif 4 (SIL OFL 1.1); see [`assets/FONTS-LICENSE.txt`](assets/FONTS-LICENSE.txt).
