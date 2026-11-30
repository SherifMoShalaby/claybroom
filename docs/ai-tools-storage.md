# AI tools' storage: what they keep, what's safe, and archiving old sessions

Research for CLAY-49, measured on one Mac (Apple silicon, macOS 27) on 2026-11-30. Sizes are from `du`.

**Privacy of this research:** only sizes, counts and dates were measured. For the compression test, session files were copied into a scratch folder, compressed, then deleted. No session content was printed or stored.

## Summary

- **About 60 GB on this Mac belongs to AI tools.** The biggest items:

  | Item | Size | Kind |
  |---|---|---|
  | Claude Desktop's VM disk | 11 GB | Rebuildable, probably |
  | Claude Code sessions | 14.5 GB | Personal |
  | Ollama models | 12 GB | Personal, re-downloadable |
  | Hugging Face models | 12 GB | Personal, re-downloadable |
  | VS Code and its extensions | 6 GB | Mostly caches |

- **Old Claude Code sessions compress 3.2×** with `zstd -9 --long=27`, in 24 s for 5.5 GB. Archiving sessions older than 60 days would turn 5.5 GB into 1.7 GB, and the round trip is byte-exact. **Go**, with the conditions under "Archive and restore".
- **Claude Code deletes its own old sessions by default** after 30 days (`cleanupPeriodDays`), according to its docs and many bug reports. This Mac keeps sessions back to 2026-06-30 with no setting found, so the default isn't behaving as documented here. That's unverified. Either way, archiving is a gentler alternative to that hard delete.
- **Never touch:** `~/.ollama/id_ed25519` (Ollama's private key), settings files, `~/.claude.json`, credentials, MCP configs, skills and plugins people installed.

## What each tool keeps (macOS)

Sizes are from this Mac. "—" means it isn't installed here; those paths come from documentation and are *estimated*.

### Claude Code (CLI)

| Path | Size | What it is | Kind |
|---|---|---|---|
| `~/.claude/projects/<project>/<session>.jsonl` | 14.5 GB, 9,272 files (median 0.5 MB, largest 1.2 GB) | Full session transcripts; `claude --resume` reads them | **Personal** |
| `~/.claude/projects/**/` (tool-results, subagents) | 0.14 GB, 11,956 files | Large tool outputs saved beside sessions | Personal; goes with its session |
| `~/.claude/file-history/` | 24 MB | File snapshots for undo/rewind | Personal; goes with its session |
| `~/.claude/shell-snapshots/`, `cache/`, `telemetry/`, `backups/` | about 7 MB | Caches and logs | Regenerable |
| `~/.claude/plugins/`, `skills/` | 93 MB | Installed by the person | **Never touch** |
| `~/.claude.json`, `~/.claude/settings*.json`, `history.jsonl` | small | Settings, MCP config, prompt history | **Never touch** |
| `~/Library/Caches/claude-cli-nodejs` | 0.9 MB | Cache | Regenerable |

How sessions age on this Mac:

| Age | Files | Size |
|---|---|---|
| Older than 60 days | 6,383 | 5.5 GB |
| Older than 90 days | 3,603 | 2.5 GB |
| Oldest | 2026-06-30 | |

Claude Code's own retention is `cleanupPeriodDays` in `~/.claude/settings.json`, documented as 30 days by default. At startup it deletes transcripts, tool results and file history older than that. `desktopSessionCleanupPeriodDays` covers Desktop/Cowork sessions in v2.1.248 and later.

### Claude Desktop

| Path | Size | What it is | Kind |
|---|---|---|---|
| `~/Library/Application Support/Claude/vm_bundles/claudevm.bundle/rootfs.img` | 10 GB | Unpacked Linux VM disk for agent mode, next to its own compressed copy `rootfs.img.zst` (1.2 GB) | Likely regenerable from the `.zst` or a re-download. **Unverified.** Test before treating it as junk, and skip while Claude runs |
| `…/Claude/Cache`, `Code Cache`, `GPUCache`, `GraphiteDawnCache`, `Shared Dictionary` | 1.3 GB | Electron caches | Regenerable |
| `…/Claude/claude-code`, `claude-code-vm` | 0.74 GB | Bundled Claude Code versions; old versions pile up | Old versions regenerable |
| `…/Claude/simulator-builds` | 330 MB | Build output | Probably regenerable (verify) |
| `…/Claude/local-agent-mode-sessions`, `claude-code-sessions` | 222 MB | Agent session data | **Personal** |
| `…/Claude/Claude Extensions`, `uv-runtime` | 204 MB | Installed extensions, a runtime | Never touch / regenerable runtime |

### Codex

| Path | Size | What it is | Kind |
|---|---|---|---|
| `~/.codex/sessions/**.jsonl` | 0.3 MB (4 files) | Session transcripts | **Personal** |
| `~/.codex/history.jsonl` | small | Prompt history; trimmed when `[history] max_bytes` is set | Personal |
| `~/.codex/cache`, `logs_2.sqlite*`, `models_cache.json` | 26 MB | Caches and logs | Regenerable (logs while Codex is closed) |
| `~/.codex/plugins`, `computer-use`, `skills` | 379 MB | Installed by the person or the app | Never touch |
| `~/Library/Application Support/Codex` | 171 MB | Desktop app: component caches, TTS engine, profile | Caches regenerable; `Default/` is personal |

### Ollama

| Path | Size | What it is | Kind |
|---|---|---|---|
| `~/.ollama/models` (blobs + manifests) | 12 GB | Downloaded models (here: qwen2.5) | **Personal**, re-downloadable. Remove only with `ollama rm` semantics (manifest and blobs together), never blobs alone |
| `~/.ollama/logs` | 6.5 MB | Logs | Regenerable |
| `~/.ollama/id_ed25519*` | tiny | Ollama's identity key | **Never touch** |

`OLLAMA_MODELS` can move the models folder; read it from the environment or Ollama's settings.

### LM Studio

| Path | Size | What it is | Kind |
|---|---|---|---|
| `~/.lmstudio/models` (older builds: `~/.cache/lm-studio/models`) | none here | Downloaded models; folder can be changed in Settings › Models | Personal, re-downloadable |
| `~/.lmstudio/extensions` | 1.4 GB | Runtimes and engines (llama.cpp, MLX) | Regenerable, but needs a re-download; old engine versions are the safe part |
| `~/.lmstudio/conversations` | 32 KB | Chats | **Personal** |
| `~/.lmstudio/server-logs` | 36 KB | Logs | Regenerable |

### Hugging Face cache (used by MLX, transformers, many AI apps)

| Path | Size | What it is | Kind |
|---|---|---|---|
| `~/.cache/huggingface/hub/models--*/` + `blobs/` | 12 GB | Downloaded models (largest here: Qwen2.5-7B-Instruct-4bit, 4 GB) | Personal, re-downloadable. Remove a whole `models--…` entry and its blobs (as `huggingface-cli delete-cache` does), never single blobs |

### VS Code (Copilot and AI extensions live here)

| Path | Size | What it is | Kind |
|---|---|---|---|
| `~/Library/Application Support/Code/Cache`, `CachedData`, `CachedExtensionVSIXs`, `logs` | 1.4 GB | Caches, old extension installers, logs | Regenerable |
| `…/Code/User/globalStorage/<extension>` | 956 MB (737 MB is a .NET runtime) | Extension data; for AI extensions this includes chat history | Mixed: per extension |
| `…/Code/User/workspaceStorage` | 527 MB | Per-workspace state, including Copilot chat sessions | Mixed; entries for deleted folders are safe |
| `~/.vscode/extensions` | 1.8 GB | Installed extensions; old versions linger | Old versions regenerable |

### Cursor (not installed here: paths *estimated*)

`~/.cursor/` (extensions, MCP config) and `~/Library/Application Support/Cursor/` follow the VS Code layout above: `Cache`, `CachedData`, `logs`, plus `User/workspaceStorage` with chat history.

## What's safe to clean, by kind

| Kind | Examples | Claybroom default |
|---|---|---|
| **Caches and logs** | Electron caches, `logs/`, `telemetry/`, `cache/` | Ticked; deleted for good (same rule as other app caches) |
| **Old versions** | Old Claude Code builds in Claude Desktop, old VS Code extension versions, old LM Studio engines | Ticked only when a newer version sits next to them |
| **Rebuildable big files** | Claude Desktop's unpacked VM disk | **Not ticked** until verified; "your call" |
| **Models** | Ollama, Hugging Face, LM Studio | Never ticked; shown with name, size, last used; removed as a whole model; Trash |
| **Sessions and chats** | Claude Code, Codex, Claude Desktop agent sessions, Copilot chats | Never ticked; **archive** (below), or Trash |
| **Never touch** | Keys, settings, MCP configs, installed plugins/skills/extensions | Not shown as cleanable |

Every tool here is skipped while it runs, like browsers today. Claude Code has no app to check, so Claybroom should look for a running `claude` process whose session file is open, and skip that file.

## Archive and restore old sessions

**Measured:** all 6,383 Claude Code sessions older than 60 days, 5.55 GB, packed into one tar.

| Method | Archive | Saves | Ratio | Time |
|---|---|---|---|---|
| gzip -6 | 2.84 GB | 49% | 2.0× | 170 s |
| zstd -3 | 2.46 GB | 56% | 2.3× | 8 s |
| **zstd -9 --long=27** | **1.72 GB** | **69%** | **3.2×** | **24 s** |
| zstd -12 --long=27 | 1.71 GB | 69% | 3.3× | 44 s |
| zstd -19 --long=27 | 1.68 GB | 70% | 3.3× | 438 s |
| xz -6 | 2.14 GB | 61% | 2.6× | 489 s |

Byte-exact round trip: the restored tar's SHA-256 matched the original. Restoring all 5.5 GB took about 1 minute.

Why only about 3×, when text JSON usually does 5–10×: many sessions carry base64 screenshots and images (68 of a 300-session sample), which barely compress. Long-range matching (`--long`) is what helps, because sessions repeat the same system prompts and tool definitions.

**Recommendation: go**, with:
- **Format:** `zstd -9 --long=27` (the `zstd` crate, no system tool needed). Use one archive per month of sessions, so a restore doesn't unpack everything. Inside it, keep a small index of original path, size, mtime, project and SHA-256.
- **Where:** `~/Library/Application Support/Claybroom/archives/` (and the matching folders on Windows and Linux). It stays local and is excluded from MCP results except as counts and sizes.
- **Default:** offer "archive sessions older than 60 days" (Claude Code's own default deletes after 30, so 60 days is already gentler). Never ticked for you; a "your call" item in Super Clean and a card in Clutter.
- **Restore:** pick a project or a month, and files go back to the exact path with the original mtime. Refuse to overwrite a file that exists. Then `claude --resume` sees them again.
- **Safety:**
  - Write the archive, verify it by decompressing and checking hashes, and only then move the originals to the Trash, not delete them. That gives two copies until the Trash is emptied.
  - Take `CleanLock`, and skip open session files.
- **Warn:** if `cleanupPeriodDays` is set, a restored session older than that will be deleted again by Claude Code at its next start. The restore screen should say so and offer to raise the setting. It must never change the setting silently.
- **Unknowns to test before building:**
  - Do restored sessions resume correctly across Claude Code versions?
  - Do Codex and Copilot sessions restore the same way? They're too small here to measure.
  - Does Claude Desktop rebuild `rootfs.img` from `rootfs.img.zst`?

## Next tickets (proposed)

1. **CLAY-47, narrowed by this research:** an "AI tools" category in Clutter with caches, logs and old versions only. Use the paths above, with Windows/Linux marked *estimated*, plus MECHANICS.md and mechanics.json rules.
2. **Models view:** Ollama, Hugging Face and LM Studio models, removed as whole models, to the Trash.
3. **Session archive and restore** for Claude Code, per the recommendation above.
4. **Verify the Claude Desktop VM disk:** delete `rootfs.img` on a test account and see whether Claude rebuilds it.

## Sources

- [Claude Code: cleanup and retention (docs mirror)](https://brewpirate.github.io/claude-code-docs/sessions/cleanup-retention/)
- [Classmethod: Claude Code history retention](https://dev.classmethod.jp/en/articles/claude-code-conversation-history-retention/)
- [claude-code issue 2543](https://github.com/anthropics/claude-code/issues/2543)
- [Codex advanced configuration](https://developers.openai.com/codex/config-advanced)
- [Ollama FAQ (model location, `OLLAMA_MODELS`)](https://docs.ollama.com/faq)
- [LM Studio model folder (bug tracker 1371)](https://github.com/lmstudio-ai/lmstudio-bug-tracker/issues/1371)
