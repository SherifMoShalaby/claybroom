# How useful are Claybroom's MCP results to an AI? (CLAY-42)

Measured 2026-12-01 on v0.1.10, `--privacy names`:
- **Sizes:** a full scan of a real Mac home (207 s). Nothing was sent to a model; tokens ≈ characters / 4.
- **Behaviour:** Claude Code (headless, only Claybroom's tools allowed) answered three everyday questions on a demo home of made-up files.

## Result (v0.1.12)

Built in CLAY-50 and CLAY-53 to 58, then measured the same way:

| | Before | After |
|---|---|---|
| `list_photos similar`, one page | 30,188 tokens (20 groups, whole) | **1,901** (10 groups, 5 photos each, `group_id` for the rest) |
| `list_duplicates`, one page | 6,035 | **1,336** |
| `list_items`, per category | 70–1,021 | 49–721 (sizes once, ISO dates, no nulls) |
| `scan_summary` | 649 | 1,704 (about, comes_back, top 3 items, folder sizes), replacing ~7 calls |
| tools/list, once per session | 1,618 | 2,232 (clearer descriptions, `space_by_folder`) |
| A question, Claude Code on the demo home | 14–17 calls, ~$0.38, 36–161 s | **8 calls, ~$0.31, ~30 s** |

The re-test also got the duplicate question right ("site-backup.zip in Downloads is a copy of the one in Documents"). The AI used `app_open` ("both apps are open, quit them first") instead of guessing, and answered "where does the space go" from `space_by_folder`. One new problem showed up and was fixed: in a read-only build, the AI read `can_clean: false` as "turn it on and I'll clean". `claybroom_status` now says why it can't.

## Summary

- **Two lists blow the token budget.** One default page (20 groups) of `list_photos similar` is **~30,000 tokens**, and `list_duplicates` is **~6,000**. Groups are sent whole (up to 111 photos in one group, 72 copies in another). Everything else is 50–1,000 tokens per call.
- **The AI makes 14–17 tool calls per question** (~$0.35–0.42 each). Most of those are one `list_items` per category, just to name the top few items, plus 3–4 rounds of `scan_status` polling.
- **The answers were good**, but the AI filled gaps from general knowledge:
  - it explained what each cache is;
  - it guessed which apps to quit;
  - it guessed what fills the rest of the disk.

  Claybroom knows or could know all three.
- **Fixed now (commit 4ca1f77):** `scan_status`'s progress step carried absolute paths (`Scanning /Users/<name>/Desktop/…`) in every privacy mode, including minimal.
- **Two answers were wrong because of how the tools behave:**
  - **Duplicates said "none":** `folders: ["~/Downloads"]` finds duplicates only *among* the files in Downloads, not copies elsewhere. The AI read "no duplicates in Downloads" as "none of your downloads is a duplicate". Starting a second duplicate scan then silently replaced the first.
  - **The kept copy was the wrong one:** for two identical copies (same date), Claybroom suggested keeping the one in Downloads. The AI rightly preferred the one in Documents.

## Measurements (real home, names)

| Call | Tokens | Notes |
|---|---|---|
| tools/list (all tool schemas) | 1,618 | Sent once per session |
| claybroom_status, disk_usage | 36, 58 | Fine |
| scan_summary | 649 | 13 categories, 6 of them empty |
| list_items (per category, 20 items) | 70–1,021 | Fine; every item repeats `bytes` + `size` and sends a null `browser` |
| list_duplicates (20 groups) | **6,035** | Groups sent whole (one with 72 copies) |
| list_photos weak (20) | 1,102 | Fine |
| list_photos similar (20 groups) | **30,188** | Groups of 53, 85 and 111 photos sent whole |
| list_startup_items (20) | 808 | Fine |

Claude Code question runs (demo home):

| Question | Tool calls | Tool-result tokens | Cost |
|---|---|---|---|
| What's taking space, and what's safe to clean? | 17 | ~4,400 | $0.42 |
| What is com.spotify.client, and will it come back? | 15 | ~3,200 | $0.35 |
| Which downloads can go, and are any duplicates? | 14 | ~2,300 | $0.34 |

The demo home had no big photo groups. On a real home the same questions would pull the 30k-token page if the AI asked about photos.

## What the AI was missing

| It needed | It did instead | Claybroom has or could give |
|---|---|---|
| What a category is and whether it comes back | Explained from general knowledge | `Category.tip` already says it (unused by MCP), plus a `comes_back` flag per category |
| Which apps must be quit first | "Quit Spotify, Chrome and Xcode first" (a guess) | `running_processes` / `cache_owner`: mark items that would be skipped because their app is open |
| Where the rest of the disk goes | "Most of the 468 GB is your own files" | A `space_by_folder` tool: the biggest folders in the home folder, read-only, with the same privacy rules |
| The top items of every category | One `list_items` call per category (7 calls) | The 3 biggest items per category inside `scan_summary` |
| Dates | Converted Unix seconds itself | ISO dates (`"2026-03-14"`) and `days_old` |
| Whether a result is final | Claimed "0 duplicates" from a scan it never read | `scan_summary` states which scopes are done, and `scan_start` says when it replaced a scan |
| How `folders` works for duplicates | Misread it | A description fix: duplicates only *among* those folders; to check one folder against the rest, scan the home folder and filter by location |

## What's redundant

- **Sizes twice:** every size appears as `bytes` and as `size` text. Keep `size` (what the AI shows people) in lists, and `bytes` only in `scan_summary` totals. That saves ~20% per list.
- **Null fields:** e.g. `"browser": null` on every item. Omit them.
- **Name inside location:** `name` repeats the last part of `location`. Keep `location` (or `name` alone in minimal mode).
- **Empty categories:** they're listed in full in `scan_summary`. List them once as `"already_clean": [ids]`.

## Proposed shapes

`scan_summary` (one call answers "what's taking space and what's safe"):

```json
{"done": ["junk", "duplicates", "photos", "apps", "startup"],
 "junk": {"recommended": "410.7 MB", "recommended_bytes": 410700000, "already_clean": ["trash", "junk_on_external_drives"],
  "categories": [
   {"category": "app_caches", "about": "Files apps keep to start faster. Rebuilt when needed.", "comes_back": true,
    "disposal": "delete", "items": 43, "size": "183.9 MB", "recommended": "183.9 MB",
    "top": [{"id": "j0.0", "location": "~/Library/Caches/com.spotify.client", "size": "50.3 MB", "app_open": false}]}]},
 "duplicates": {"groups": 2, "extra_copies": 2, "extra": "39.8 MB"},
 "warning": "…"}
```

`list_duplicates` and `list_photos similar`: summarise each group and show at most 5 members. Ask for more with `group` + `offset`:

```json
{"groups": [{"group": "d1", "kind": "others", "copies": 72, "size_each": "1.2 MB", "extra": "85.2 MB",
  "keep": {"id": "d1.0", "location": "~/Documents/Projects/site-backup.zip", "modified": "2026-07-01"},
  "shown": [ … up to 5 … ], "more": 67}], "total": 4047, "next_offset": 20}
```

Estimated effect: `list_photos similar` drops from ~30,000 to ~2,500 tokens per page, `list_duplicates` from ~6,000 to ~2,000, and a "what's safe" question from ~15 calls to ~5.

New tool `space_by_folder` (read-only):
- **Input:** `folder` (inside home, default `~`), `depth` 1–2, `limit`.
- **Output:** the biggest folders with size and item count.
- **Privacy:** names per mode, counts only in minimal.
- **Why:** this is the question the AI couldn't answer.

## Privacy

Everything above keeps the three modes:
- **minimal:** `about`, `comes_back`, sizes, counts and dates, with no `location` or `name`;
- **names:** `~/…`;
- **full:** absolute paths.

`app_open` names no app in minimal mode. The scan progress text now follows the mode (commit 4ca1f77).

## Also found

**The demo home isn't a full sandbox.** With `CLAYBROOM_TEST_HOME`, these still read the real system:
- the photo scan (`photos::folders` uses `dirs::*`);
- system caches and logs (`/Library/Caches`, `getconf DARWIN_USER_CACHE_DIR`, `/Library/Logs`);
- `disk_usage`.

So a demo answer mixes made-up and real data. That's debug builds only, but tests and demos should be fully sandboxed.

## Proposed tickets

1. **Compact groups:** summarised duplicate and similar-photo groups, at most 5 members shown, paging inside a group. (High; the biggest token win.)
2. **A richer `scan_summary`:** `about`, `comes_back`, top 3 items per category, `already_clean`, `done` scopes.
3. **Leaner items:** sizes once, ISO dates and `days_old`, nulls omitted, no `name` beside `location`, `app_open`.
4. **The `space_by_folder` tool.**
5. **Duplicate semantics:**
   - a clearer `folders` description;
   - `scan_start` says when it replaced a scan;
   - when copies tie, keep the one outside Downloads, Desktop and the Trash.
6. **A full test-home sandbox:** photos, system caches and logs, and `disk_usage`.
