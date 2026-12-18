#!/usr/bin/env bash
# Remake the daily branch: upstream main + branches.txt, test, build and install.
# Stops (and installs nothing) on a merge conflict or a failing test.
set -euo pipefail
kit="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$kit/.." && pwd)"
upstream="${UPSTREAM:-https://github.com/UCSLabs/mailcraft.git}"
fork="${FORK:-https://github.com/claudius-kienle/mailcraft.git}"
cd "$repo"
[ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "uncommitted changes; commit them first." >&2; exit 1; }
list="$(mktemp)"; cp "$kit/branches.txt" "$list"
git fetch -q "$upstream" main
git switch -q -C daily FETCH_HEAD
while read -r line; do
  line="${line%%#*}"; line="$(echo "$line" | xargs)"; [ -z "$line" ] && continue
  if [[ "$line" == pr:* ]]; then git fetch -q "$upstream" "pull/${line#pr:}/head"
  else git fetch -q "$fork" "$line"; fi
  echo "merging $line"
  git merge -q --no-edit -m "Merge $line into daily" FETCH_HEAD || {
    git merge --abort; echo "CONFLICT merging $line: nothing installed." >&2; exit 1; }
done < "$list"
rm -f "$list"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo/target-daily}"
echo "testing the calendar and DAV parts"
pixi run --manifest-path "$kit/pixi.toml" bash -c "cd '$repo' && cargo test --locked -q -p mailcraft-dav -p mailcraft-net -p mailcraft-ical" \
  || { echo "TESTS FAILED: nothing installed." >&2; exit 1; }
"$kit/install.sh"
echo "now: git push -f <your fork remote> daily"
