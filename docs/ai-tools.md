# Using Claybroom with AI tools (MCP)

Claybroom answers questions from AI tools like Claude Code, Claude Desktop, Codex and Cursor through the [Model Context Protocol](https://modelcontextprotocol.io): "what's taking space?", "which duplicates can go?". The AI can scan and list. It can also clean, but only after you turn that on, and personal files still need your yes every time.

## Set it up

The easiest way: open **Settings › AI tools** in Claybroom and press **CONNECT**. Claybroom adds itself to every AI tool it finds on this computer, then starts itself the way an AI tool would to check that it answers:

| Tool | Where |
|---|---|
| Claude Code | `claude mcp add --scope user` |
| Claude Desktop | `claude_desktop_config.json` |
| Codex | `~/.codex/config.toml` |
| Cursor | `~/.cursor/mcp.json` |
| VS Code | the user `mcp.json` |
| Windsurf | `~/.codeium/windsurf/mcp_config.json` |
| Gemini CLI | `~/.gemini/settings.json` |
| LM Studio | `~/.lmstudio/mcp.json` |

Their other settings stay as they were. The first original of each file is kept next to it as `….claybroom-backup`. A file that's a link or isn't plain JSON is left alone, and so is a "claybroom" entry that runs some other program. **CHECK** shows what's connected, and **DISCONNECT** takes Claybroom out again. Restart the AI tools afterwards.

From a terminal (macOS and Linux):

```sh
claybroom --connect            # every tool found; or name them: claybroom --connect codex cursor
claybroom --connect --list
claybroom --connect --remove
```

The same page also has each tool's setup ready to copy, and a switch to turn AI tools off.

By hand, point the tool at `claybroom --mcp`. For example, Claude Code on macOS:

```sh
claude mcp add --transport stdio --scope user claybroom -- /Applications/Claybroom.app/Contents/MacOS/claybroom --mcp
```

- **Windows:** use `claybroom.exe` from the release. Its name never changes, so the setting survives updates.
- **Linux:** use `/usr/bin/claybroom` (the .deb) or the path of your AppImage.

If you move or replace Claybroom, press CONNECT again (or copy the setup again).

## What AI tools can ask

- **What can be cleaned:** a scan (`scan_start`), then one `scan_summary` that says what each category is, whether it comes back by itself, and its biggest items. `list_items`, `list_duplicates`, `list_photos`, `list_apps` and `list_startup_items` give details.
- **Where the space goes:** `space_by_folder` lists the biggest folders in your home folder, and one level further in (scan scope `space`, or `all`).
- **Status:** `claybroom_status` and `disk_usage`.

## What the AI sees

By default the AI sees file names and `~/`-relative locations. In Settings › AI tools you can choose:
- **sizes and counts only**;
- **names**, the default;
- **full paths**.

You can also pass `--privacy minimal|names|full` in a tool's setup, which wins over the setting.

Whatever the AI sees goes to that tool's model. File contents and photos are never sent.

An AI tool can narrow a duplicate or large-file scan to folders inside your home folder, never outside it.

## macOS: Full Disk Access

The scan runs with the AI tool's permissions. Without Full Disk Access for that tool (Terminal, Claude…), the Trash, Mail downloads and some browser data stay hidden. Claybroom says so in its results.

## Cleaning from an AI tool

Off until you turn on **Settings › AI tools › Let AI tools clean junk**. Then:

- **Junk** (app caches, logs, developer leftovers, web caches, AI tools' caches) is cleaned without asking, except temp folders that changed in the last 7 days (Windows): a program may still use them, so only you can clean those, in the Claybroom window.
- **Personal things** (downloads, large files, duplicates, photos, browsing history, cookies) and **emptying the Trash** need your yes every time, in the AI tool's own prompt. Personal files go to the Trash, and one copy of every duplicate or look-alike group is always kept.
- **Never by an AI tool:** saved passwords, autofill, apps, startup items and AI models. Clean those in the Claybroom window.
- Large files and duplicates inside `~/Library`, `AppData` and the Photos library are never offered (caches and logs there are junk and can be). The AI can't name a path itself: it picks items from Claybroom's own scan, and Claybroom checks each one again just before it cleans.
- A plan expires after 10 minutes, and cleans are at least 30 seconds apart.

Every clean is listed under **What AI tools cleaned** in Settings › AI tools. Anything that went to the Trash can be put back from the Trash. An AI tool that can't show a prompt can still clean junk, but never anything personal.

On macOS, **Let AI tools use Claybroom's Full Disk Access** (off) lets an AI tool's scans see what Claybroom itself can see, without giving the AI tool Full Disk Access.

The design and its safety review are in [`mcp-design.md`](mcp-design.md) and [`security-review.md`](security-review.md).
