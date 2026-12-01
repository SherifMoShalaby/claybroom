#!/bin/sh
# Cut a Claybroom release in three steps. The release skill (.claude/skills/release) drives it;
# you can also run it by hand from the repo root.
#
#   sh packaging/cut-release.sh prepare 0.1.11   checks, version bump, tests, commit and tag (local only)
#   sh packaging/cut-release.sh publish 0.1.11   push master + tag, wait for release.yml, verify everything
#   sh packaging/cut-release.sh notes   0.1.11   what changed since the last tag (for writing the notes)
#
# "publish" is the only step that leaves this computer: run it only after the go-ahead to push.
# Notes are published separately: gh release edit vX --notes-file ../RELEASE-NOTES-vX.md
set -eu
cd "$(dirname "$0")/.."
REPO=SherifMoShalaby/claybroom
TAP=SherifMoShalaby/homebrew-claybroom
STEP=${1:-}
V=${2:-}
[ -n "$STEP" ] && [ -n "$V" ] || { sed -n '2,10p' "$0"; exit 2; }
echo "$V" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "version must look like 0.1.11"; exit 2; }
TAG="v$V"
CUR=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
PREV=$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null || echo "")
fail() { echo "STOP: $*"; exit 1; }

case "$STEP" in
prepare)
    [ "$(git branch --show-current)" = master ] || fail "not on master"
    [ -z "$(git status --porcelain --untracked-files=no)" ] || fail "uncommitted changes; commit or stash them first"
    git fetch -q origin master --tags
    [ "$(git rev-list --count master..origin/master)" = 0 ] || fail "origin/master has commits this checkout doesn't; pull first"
    git rev-parse -q --verify "refs/tags/$TAG" >/dev/null && fail "$TAG already exists"
    # The new version must be higher than the current one.
    [ "$(printf '%s\n%s\n' "$CUR" "$V" | sort -V | tail -1)" = "$V" ] && [ "$CUR" != "$V" ] || fail "$V isn't newer than $CUR"
    echo "== $CUR -> $V (last tag: ${PREV:-none})"
    sed -i.bak "s/^version = \"$CUR\"/version = \"$V\"/" Cargo.toml && rm -f Cargo.toml.bak
    cargo build -q
    LOG=$(mktemp)
    for f in "" "--no-default-features --features mcp"; do
        echo "== cargo test $f"
        # shellcheck disable=SC2086
        if ! cargo test -q $f >"$LOG" 2>&1; then
            grep -E "FAILED|panicked" "$LOG" | head -20
            git checkout -- Cargo.toml Cargo.lock
            rm -f "$LOG"
            fail "tests failed; version bump undone"
        fi
        grep -E "^test result" "$LOG" | sed 's/^/  /'
    done
    rm -f "$LOG"
    git add Cargo.toml Cargo.lock
    git commit -q -m "Bump version to $V

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
    git tag "$TAG"
    echo "== ready: commit $(git rev-parse --short HEAD) tagged $TAG, nothing pushed"
    echo "   commits since ${PREV:-the start}: $(git rev-list --count ${PREV:+$PREV..}HEAD)"
    ;;

publish)
    [ "$(git rev-parse "$TAG^{commit}" 2>/dev/null)" = "$(git rev-parse HEAD)" ] || fail "$TAG isn't on HEAD; run prepare first"
    git push -q origin master
    git push -q origin "$TAG"
    echo "== pushed master and $TAG; waiting for release.yml"
    RUN=""
    for _ in $(seq 1 30); do
        RUN=$(gh run list -R "$REPO" -w release.yml --branch "$TAG" -L 1 --json databaseId --jq '.[0].databaseId' 2>/dev/null || true)
        [ -n "$RUN" ] && break
        sleep 10
    done
    [ -n "$RUN" ] || fail "release.yml didn't start for $TAG"
    echo "   https://github.com/$REPO/actions/runs/$RUN"
    # Keep asking through network hiccups until the run is done.
    until [ "$(gh run view "$RUN" -R "$REPO" --json status --jq .status 2>/dev/null)" = completed ]; do sleep 30; done
    gh run view "$RUN" -R "$REPO" --json conclusion,jobs --jq '"run: \(.conclusion)", (.jobs[] | "  \(.name): \(.conclusion)")'
    [ "$(gh run view "$RUN" -R "$REPO" --json conclusion --jq .conclusion)" = success ] || fail "release.yml didn't succeed"

    echo "== release files"
    ASSETS=$(gh release view "$TAG" -R "$REPO" --json assets --jq '.assets[].name')
    echo "$ASSETS" | sed 's/^/  /'
    MISSING=""
    for f in "Claybroom-$TAG.dmg" "Claybroom-$TAG-windows-x64.exe" claybroom.exe "Claybroom-$TAG-linux-x64.tar.gz" \
             "Claybroom-$TAG-linux-x64.AppImage" "Claybroom-$TAG-linux-x64.deb" claybroom.rb "Claybroom-$TAG-winget.zip"; do
        echo "$ASSETS" | grep -qx "$f" || MISSING="$MISSING $f"
    done
    [ -z "$MISSING" ] || fail "missing from the release:$MISSING"

    echo "== Homebrew tap"
    TAPV=$(gh api "repos/$TAP/contents/Casks/claybroom.rb" --jq .content | base64 -d | sed -n 's/^ *version "\(.*\)"/\1/p')
    echo "  cask version: $TAPV"
    [ "$TAPV" = "$V" ] || fail "the tap still says $TAPV (did the publish job run? is PACKAGES_TOKEN set?)"

    echo "== winget"
    # The title ends with the version ("New package: … version 0.1.10", "Update: … to 0.1.10"), so 0.1.1 doesn't match 0.1.10.
    WPR=$(gh pr list -R microsoft/winget-pkgs --author SherifMoShalaby --state all --search "Claybroom.Claybroom in:title" --json title,url \
        --jq "[.[] | select(.title | endswith(\" $V\"))][0].url // empty" 2>/dev/null || true)
    if [ -z "$WPR" ]; then
        # The publish job skips winget while an earlier Claybroom PR is still open.
        OPEN=$(gh pr list -R microsoft/winget-pkgs --author SherifMoShalaby --state open --search "Claybroom.Claybroom in:title" --json url --jq '.[0].url // empty' 2>/dev/null || true)
        [ -n "$OPEN" ] || fail "no winget-pkgs pull request for $V"
        WPR="skipped: $OPEN is still open"
    fi
    echo "  $WPR"
    echo "== $TAG is out: https://github.com/$REPO/releases/tag/$TAG (no notes yet)"
    ;;

notes)
    BASE=$(git describe --tags --abbrev=0 --match 'v*' "$TAG^" 2>/dev/null || echo "$PREV")
    echo "== changes $BASE..$TAG"
    git log --no-merges --format='- %s%n%w(0,4,4)%b' "$BASE..$TAG" | grep -v -e '^ *Co-Authored-By' -e '^ *$'
    echo "== files"
    git diff --stat "$BASE..$TAG" | tail -25
    echo "== compare: https://github.com/$REPO/compare/$BASE...$TAG"
    ;;

*)
    sed -n '2,10p' "$0"; exit 2 ;;
esac
