---
name: release
description: Cut a Claybroom release end to end. Bump the version, test, tag, push, wait for release.yml, verify the 8 files, the Homebrew tap and the winget pull request, write and publish the release notes, and update Plane. Use when asked to "cut", "release" or "ship" a version (e.g. "cut v0.1.11", "cut a release").
---

# Cutting a Claybroom release

The mechanical steps are in `packaging/cut-release.sh` (run from the repo root, `app/`). The notes, the
judgement calls and the report are yours. Keep the task list current, one step per stage below.

## 0. Version and go-ahead

- Use the version the person named. Otherwise use the next patch after the last tag (`git describe --tags --abbrev=0`).
- A request to cut a version is the go-ahead to push that version's commit and tag. It is not the go-ahead to push
  other unpushed work. If `git log origin/master..master` shows commits besides the bump, list them and
  ask first (shalaby-awareness, then AskUserQuestion if it escalates).

## 1. Prepare (local only)

```sh
sh packaging/cut-release.sh prepare <version>
```

This checks that you're on master, the tree is clean, you're in sync with origin, and the tag is new. It then
bumps Cargo.toml, runs `cargo test` and `cargo test --features mcp-clean`, commits "Bump version to X" and tags vX.
If tests fail, it undoes the bump and stops. Fix the cause, don't skip.

## 2. Publish (leaves the computer)

```sh
sh packaging/cut-release.sh publish <version>     # run in the background; takes 15–25 min
```

This pushes master and the tag and waits for release.yml through network hiccups. It then checks:
- every job succeeded, including `publish`;
- all 8 files are on the release (dmg, both exes, tar.gz, AppImage, deb, claybroom.rb, winget zip);
- the Homebrew tap's cask has the new version;
- a microsoft/winget-pkgs pull request exists for it.

Any "STOP:" line is a real failure: read the job log (`gh run view <id> --log-failed`) and report it. Never re-tag.

## 3. Release notes

```sh
sh packaging/cut-release.sh notes <version>       # commits and files since the previous tag
```

Write `../RELEASE-NOTES-v<version>.md` (the workspace root, next to the earlier ones; read the last one first
and match its voice). Rules:

- First line: one sentence saying what this release is about, in plain words.
- `## What's new`: one bullet per change a person would notice, written as what they can now do. Put the bold
  lead-in first, then the detail. Name the screen (Settings › AI tools, the Done screen) and any CLI flag.
- `## Behind the scenes` only for CI/packaging changes worth knowing; skip it otherwise.
- Never describe what isn't in this build. The `mcp-clean` cleaning tools stay unmentioned until they ship.
  Check every claim against the code or MECHANICS.md. If the app itself didn't change, say so.
- `## Downloads`: the table below, with the version filled in, then the Upgrading paragraph, then
  `**Full list of changes:** https://github.com/SherifMoShalaby/claybroom/compare/v<prev>...v<version>`.
  Add winget to the table only once microsoft/winget-pkgs has merged Claybroom (`gh pr list -R microsoft/winget-pkgs --author SherifMoShalaby --state merged`).

```markdown
| Platform | File | First run |
|---|---|---|
| **macOS** (Apple silicon and Intel) | `Claybroom-vX.dmg`, or `brew install --cask sherifmoshalaby/claybroom/claybroom` | Drag Claybroom to Applications. The first time, right-click it › **Open** (it isn't notarised yet). |
| **Windows** (64-bit) | `Claybroom-vX-windows-x64.exe`, or the same program as [`claybroom.exe`](https://github.com/SherifMoShalaby/claybroom/releases/latest/download/claybroom.exe) | If SmartScreen asks: **More info › Run anyway** (it isn't code-signed yet). |
| **Debian / Ubuntu** (x64) | `Claybroom-vX-linux-x64.deb` | Double-click it, or `sudo apt install ./Claybroom-vX-linux-x64.deb`. |
| **Other Linux** (x64) | `Claybroom-vX-linux-x64.AppImage`, or `Claybroom-vX-linux-x64.tar.gz` | AppImage: `chmod +x` it, then run it. Tarball: extract and run `claybroom`. Needs Ubuntu 24.04 or similar. |

Upgrading: `brew upgrade` on macOS (or replace Claybroom in Applications); on Windows, replace the `.exe`; on Debian/Ubuntu, install the new `.deb`. Your settings are kept. On macOS you may need to allow Full Disk Access again, because the app isn't signed yet.
```

Publish and check:

```sh
gh release edit v<version> --notes-file ../RELEASE-NOTES-v<version>.md
gh release view v<version> --json body,assets --jq '(.body | split("\n")[0]), (.assets | length)'   # first line, 8
```

Publishing the notes needs no separate ask: it's part of the cut.

## 4. Plane

For each `CLAY-N` named in the commits since the previous tag, comment "Released in v<version>". Do it
through the Plane MCP, project CLAY. Close the item if it's done and still open. If Plane is unreachable, say
so and keep going.

## 5. Report

Lead with the release link. Then give a table: builds, files (8), Homebrew tap version, winget pull request link,
notes published. Then give what's still open: winget review, anything unverified. End with wrap_up.
