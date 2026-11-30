# Using Claybroom with AI tools (MCP)

Claybroom answers questions from AI tools like Claude Code, Claude Desktop, Codex and Cursor through the [Model Context Protocol](https://modelcontextprotocol.io): "what's taking space?", "which duplicates can go?". It's **read-only for now**: the AI can scan and list, and you clean in the Claybroom window.

## Set it up

The easiest way: open **Settings › AI tools** in Claybroom. It has the exact setup for each tool, filled in with where Claybroom is on your computer, ready to copy. The same page has a switch to turn AI tools off.

By hand, point the tool at `claybroom --mcp`. For example, Claude Code on macOS:

```sh
claude mcp add --transport stdio --scope user claybroom -- /Applications/Claybroom.app/Contents/MacOS/claybroom --mcp
```

- **Windows:** use `claybroom.exe` from the release. Its name never changes, so the setting survives updates.
- **Linux:** use `/usr/bin/claybroom` (the .deb) or the path of your AppImage.

If you move or replace Claybroom, copy the setup again.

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
