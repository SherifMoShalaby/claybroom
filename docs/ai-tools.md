# Using Claybroom with AI tools (MCP)

Claybroom answers questions from AI tools like Claude Code, Claude Desktop, Codex and Cursor through the [Model Context Protocol](https://modelcontextprotocol.io): "what's taking space?", "which duplicates can go?". It's **read-only for now**: the AI can scan and list, and you clean in the Claybroom window.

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

## What's next

Safe cleaning from AI tools is built and tested, but it stays out of releases until an outside security review. With it, the AI can clean junk, and only you can say yes to personal files, in the AI tool's own prompt. The design is in [`mcp-design.md`](mcp-design.md).
