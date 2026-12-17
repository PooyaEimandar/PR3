#!/usr/bin/env bash
# Opens PR3's e2e build with live audio on a Mac, to try calls and the microphone button
# by voice without your data: the real call model from model/lfm3-omni/ (fetch it with
# script/fetch-model.sh call), this Mac's microphone, speaker, recognizer and voice, and
# a real chat model from model/ that writes a call's answer when the call model's own
# would not do, in a new folder under the system's temporary folder.
#
# Usage: script/live-call.sh             builds the e2e app, then opens it
#        script/live-call.sh --no-build  opens the last build
#        script/live-call.sh --chat FILE uses FILE as the chat model; by default
#                                        Qwen4 on 48 GiB+ Macs, then Qwen3.8 or
#                                        Qwen3.5-4B ("none" for the call model alone)
#
# The build is wrapped in an app bundle, "PR3 Live Call", and opened as its own app, so
# macOS asks it, not the terminal, for the microphone and speech recognition. Started
# from a terminal, it is the terminal's: the terminal declares no use for speech
# recognition, and macOS ends the app when the microphone button asks for it. Being
# signed anew, each build asks again. Its log is app.log in the folder it prints.
set -euo pipefail

if [[ "$(uname)" != Darwin ]]; then
  echo "script/live-call.sh runs on a Mac: calls play and hear through Apple's audio" >&2
  exit 1
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BUILD=1
CHAT=
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) BUILD= ;;
    --chat) CHAT="${2:?--chat needs a GGUF file, or none}"; shift ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift
done
if [[ -z "$CHAT" ]]; then
  models=(Qwen3.8-27B-Q4_K_M.gguf Qwen3.5-4B-Q4_K_M.gguf)
  qwen4="$ROOT/model/Qwen4-35B-A3B-Q4_K_M"
  if (( $(sysctl -n hw.memsize) >= 48 * 1024**3 )) &&
      [[ -f "$qwen4-00002-of-00003.gguf" && -f "$qwen4-00003-of-00003.gguf" ]]; then
    models=(Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf "${models[@]}")
  fi
  for file in "${models[@]}"; do
    if [[ -f "$ROOT/model/$file" ]]; then
      CHAT="$ROOT/model/$file"
      break
    fi
  done
  : "${CHAT:=none}"
fi
if [[ "$CHAT" != none && ! -f "$CHAT" ]]; then
  echo "no chat model at $CHAT" >&2
  exit 1
fi
if [[ -n "$BUILD" ]]; then
  (cd "$ROOT/app/pr3-app" && npm run test:e2e:build)
fi
for file in LFM3-Omni-2B-Q4_K_M.gguf mmproj-LFM3-Omni-2B-Q8_0.gguf; do
  if [[ ! -f "$ROOT/model/lfm3-omni/$file" ]]; then
    echo "model/lfm3-omni/$file is missing: run script/fetch-model.sh call" >&2
    exit 1
  fi
done

APP="$ROOT/target/live-call/PR3 Live Call.app"
mkdir -p "$APP/Contents/MacOS"
cp -p "$ROOT/target/debug/pr3-e2e" "$APP/Contents/MacOS/pr3-e2e"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>ai.pooya.pr3.live-call</string>
  <key>CFBundleName</key><string>PR3 Live Call</string>
  <key>CFBundleExecutable</key><string>pr3-e2e</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.0.0</string>
  <key>CFBundleVersion</key><string>0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>PR3 hears you in a call, and while the microphone button is on, on this Mac.</string>
  <key>NSSpeechRecognitionUsageDescription</key><string>PR3 turns what you say into text on this Mac.</string>
</dict>
</plist>
PLIST
codesign --force --sign - "$APP"

# The e2e build runs only in a marked folder under the temporary folder.
DIR="$(mktemp -d "${TMPDIR%/}/pr3-live-call-XXXXXX")"
printf 'isolated workflow fixture\n' > "$DIR/.pr3-e2e"
ENV=(--env PR3_E2E_DIR="$DIR" --env PR3_E2E_REAL_CALL=1)
if [[ "$CHAT" != none ]]; then
  ENV+=(--env PR3_E2E_CHAT_MODEL="$(cd "$(dirname "$CHAT")" && pwd)/$(basename "$CHAT")")
fi
open -n "${ENV[@]}" --stdout "$DIR/app.log" --stderr "$DIR/app.log" "$APP"
echo "PR3 Live Call is open with chat model $(basename "$CHAT"); its folder and log: $DIR"
