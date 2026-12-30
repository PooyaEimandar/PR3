#!/usr/bin/env bash
# Downloads pinned models from config/pr3.toml into model/ and verifies each SHA-256.
#
# Usage: script/fetch-model.sh            the models [model] selects for every device class
#        script/fetch-model.sh ID...      specific models, e.g. qwen3.8-27b-q8
#        script/fetch-model.sh speech LANGUAGE...
#                                         the speech pack's files for these languages, e.g.
#                                         fa ar, into model/tinyasr/, where debug builds
#                                         and its tests find them
#        script/fetch-model.sh call       the call model, LFM3-Omni, into model/lfm3-omni/
#                                         (LFM Open License v1.0)
#        script/fetch-model.sh tokenizer  Qwen3.5-4B's Hugging Face tokenizer and chat
#                                         template, into model/qwen3.5-4b-tokenizer/, for
#                                         pr3-node's tokenizer parity test
#        script/fetch-model.sh tokenizer4 Qwen4-35B-A3B tokenizer for the same test
#        script/fetch-model.sh --list     every model the config knows
# PR3_MODELS_DIR overrides the destination folder.
set -euo pipefail

if ! python3 -c 'import sys; sys.exit(sys.version_info < (3, 11))' 2>/dev/null; then
  echo "script/fetch-model.sh needs Python 3.11 or newer (for tomllib)" >&2
  exit 1
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CONFIG="$ROOT/config/pr3.toml"
DEST_DIR="${PR3_MODELS_DIR:-$ROOT/model}"

# Python's tomllib (3.11+) reads the config; prints one model per line.
models() {
  python3 -I - "$CONFIG" "$@" <<'EOF'
import sys, tomllib
config = tomllib.load(open(sys.argv[1], "rb"))
known, args = config["models"], sys.argv[2:]
# The call model's two files, a model and its audio projector, and their folder.
packs = {"call": (config["call"], "lfm3-omni")}
# Not a model PR3 runs, so not in the config: Qwen3.5-4B's own tokenizer and template,
# which pr3-node reads on a model server, for its parity test against the GGUF.
qwen = {"repo": "Qwen/Qwen3.5-4B", "revision": "851bf6e806efd8d0a36b00ddf55e13ccb7b8cd0a"}
packs["tokenizer"] = ({
    "tokenizer": {**qwen, "file": "tokenizer.json", "size": 12807982,
        "sha256": "5f9e4d4901a92b997e463c1f46055088b6cca5ca61a6522d1b9f64c4bb81cb42"},
    "template": {**qwen, "file": "chat_template.jinja", "size": 7756,
        "sha256": "a4aee8afcf2e0711942cf848899be66016f8d14a889ff9ede07bca099c28f715"},
}, "qwen3.5-4b-tokenizer")
qwen4 = {"repo": "Qwen/Qwen4-35B-A3B", "revision": "c93e56b88723044caa5fb44d752795e41f7a0cc8",
         "subdir": "tokenizer-compat/"}
packs["tokenizer4"] = ({
    "tokenizer": {**qwen4, "file": "tokenizer.json", "size": 13305274,
        "sha256": "acfb8b5f1aefe5b6705cb33f4bd82e0525efcd6c26658f26a15397696983262e"},
    "template": {**qwen4, "file": "chat_template.jinja", "size": 11897,
        "sha256": "33d8fe1cbc49b3320af4afe54b00b9cb14dbf26745e2284fa601bbf46eb958e0"},
}, "qwen4-35b-a3b-tokenizer")
# The speech pack: what tells speech from silence, and each language's recognizer.
pack = config["speech_pack"]
heard = {tag: r for r in pack["recognizer"] for tag in r["languages"]}
if args == ["--list"]:
    for id, m in known.items():
        size = m["size"] + sum(s["size"] for s in m.get("shards", []))
        print(f"{id:16} {m['file']:36} {size / 1e9:6.2f} GB  {m['repo']}", file=sys.stderr)
    for name, (files, _) in packs.items():
        size = sum(m["size"] for m in files.values())
        parts = " and ".join(files)
        repo = next(iter(files.values()))["repo"]
        print(f"{name:16} {f'({parts})':28} {size / 1e9:6.2f} GB  {repo}", file=sys.stderr)
    print(f"{'speech LANGUAGE':16} {' '.join(sorted(heard))}  {pack['repo']}", file=sys.stderr)
    sys.exit(0)
if args[:1] == ["speech"]:
    if not args[1:] or not set(args[1:]) <= set(heard):
        sys.exit("name the languages to hear, of: " + " ".join(sorted(heard)))
    files = {f["file"]: f for f in [pack["detector"], *(heard[tag] for tag in args[1:])]}
    for f in files.values():
        print("speech", pack["repo"], pack["revision"], f["file"], f["sha256"], f["size"],
              "tinyasr", pack["folder"] + "/")
    sys.exit(0)
if args:
    ids = args
else:
    selected = config["model"]
    ids = list(dict.fromkeys(selected[k] for k in ("desktop", "desktop_medium", "desktop_small", "mobile", "mobile_small") if k in selected))
for id in ids:
    if id in packs:
        pack, folder = packs[id]
        for m in pack.values():
            print(id, m["repo"], m["revision"], m["file"], m["sha256"], m["size"], folder, m.get("subdir", ""))
        continue
    if id not in known:
        sys.exit(f"unknown model '{id}'; see script/fetch-model.sh --list")
    m = known[id]
    # Publish the entry point last so an interrupted fetch cannot leave
    # a new split model looking ready to a file-based client.
    for part in [*m.get("shards", []), m]:
        print(id, m["repo"], m["revision"], part["file"], part["sha256"], part["size"], ".")
EOF
}

listing="$(models "$@")"
[ -z "$listing" ] && exit 0
mkdir -p "$DEST_DIR"

while read -r id repo revision file sha256 size folder subdir; do
  mkdir -p "$DEST_DIR/$folder"
  dest="$DEST_DIR/$folder/$file"
  if [ -f "$dest" ] && echo "$sha256  $dest" | shasum -a 256 -c --status -; then
    echo "$id: $file already present and verified"
    continue
  fi
  # Named by checksum, so a resumed download never appends to a different file.
  partial="$dest.$sha256.partial"
  echo "$id: downloading $file ($((size / 1000000)) MB) from $repo@${revision:0:7}"
  curl -fL --retry 3 -C - -o "$partial" \
    "https://huggingface.co/$repo/resolve/$revision/$subdir$file"
  if ! echo "$sha256  $partial" | shasum -a 256 -c -; then
    rm -f "$partial"
    echo "$id: checksum mismatch; the partial download was removed, run again" >&2
    exit 1
  fi
  mv "$partial" "$dest"
  echo "$id: saved $dest"
done <<< "$listing"
