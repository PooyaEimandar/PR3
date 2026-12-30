#!/bin/sh
# Prints the `guide = …` line that pins ability/NAME.md for config/pr3.toml: the last commit
# that changed it, its SHA-256 and its size. PR3 downloads the guide from that commit on
# GitHub, so the commit has to be pushed first.
# sh script/ability-guide.sh programming
set -eu
cd "$(dirname "$0")/.."
file="ability/${1:?usage: sh script/ability-guide.sh NAME}.md"
[ -f "$file" ] || { echo "There is no $file." >&2; exit 1; }
[ -z "$(git status --porcelain -- "$file")" ] || { echo "Commit $file first." >&2; exit 1; }
revision=$(git log -1 --format=%H -- "$file")
[ -n "$(git branch -r --contains "$revision")" ] || { echo "Push $revision first." >&2; exit 1; }
sha256=$(git show "$revision:$file" | if command -v sha256sum >/dev/null; then sha256sum; else shasum -a 256; fi | cut -d' ' -f1)
size=$(git cat-file -s "$revision:$file")
echo "guide = { revision = \"$revision\", file = \"${file#ability/}\", sha256 = \"$sha256\", size = $size }"
