#!/usr/bin/env bash
# Checks that an Android APK is fit to publish as a release: not debuggable, which would
# let anyone with adb read the app's data folder, and with plain HTTP not allowed. The
# release job in .github/workflows/app.yml runs it before signing.
#
# Usage: script/check-android-release.sh <apk>
set -euo pipefail

apk="${1:?usage: script/check-android-release.sh <apk>}"
: "${ANDROID_HOME:=$HOME/Library/Android/sdk}"
tools="$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -1)"

badging="$("$tools/aapt2" dump badging "$apk")"
manifest="$("$tools/aapt2" dump xmltree --file AndroidManifest.xml "$apk")"
status=0
if grep -qx 'application-debuggable' <<< "$badging"; then
  echo "::error::$apk is debuggable."
  status=1
fi
if grep -Eq 'android:usesCleartextTraffic\([^)]*\)=true' <<< "$manifest"; then
  echo "::error::$apk allows plain HTTP (usesCleartextTraffic)."
  status=1
fi
if [ "$status" -eq 0 ]; then
  echo "$apk: not debuggable, no plain HTTP."
fi
exit "$status"
