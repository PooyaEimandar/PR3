#!/usr/bin/env bash
# Proves PR3's rules with Verus (docs Sec. 12): that they hold for every input, not only
# for the ones a test tries. Downloads the pinned Verus into target/verus once and
# installs the Rust version it needs; PR3 itself builds without either.
#
# A proof that checks nothing also passes, so each rule is then broken on purpose in a
# copy, and Verus has to refuse every copy.
#
# Usage: script/verus.sh
# A newer Verus: take the version and the three digests from its release page,
#   https://github.com/verus-lang/verus/releases (weekly ones, not "rolling").
set -euo pipefail

cd "$(dirname "$0")/.."
version="0.2026.12.20.7c69201"
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)
    platform=arm64-macos
    digest=2b4d17369c8e8e19d20455cda8ac057685c0f0735483ea964f99f4c7ba56627c ;;
  Linux-x86_64)
    platform=x86-linux
    digest=eadaef1792343e7bb8c220d63411d228d898085f5a66bca79e15754cf443b365 ;;
  Linux-aarch64)
    platform=arm64-linux
    digest=56a7e8e065e86b8fb0532f5543c7290061f8c86b0788d15df8b6a8b1f22bb8aa ;;
  *)
    echo "script/verus.sh has no Verus for $(uname -s) $(uname -m)" >&2
    exit 1 ;;
esac

folder="target/verus/$version"
home="$folder/verus-$platform"
if [ ! -x "$home/verus" ]; then
  mkdir -p "$folder"
  curl --proto '=https' --tlsv1.2 --retry 3 -fsSL -o "$folder/verus.zip" \
    "https://github.com/verus-lang/verus/releases/download/release/$version/verus-$version-$platform.zip"
  echo "$digest  $folder/verus.zip" | shasum -a 256 -c -
  unzip -q -o "$folder/verus.zip" -d "$folder"
  rm "$folder/verus.zip"
fi
toolchain="$(sed -n 's/.*"toolchain": "\([0-9.]*\)-.*/\1/p' "$home/version.json")"
if ! rustup run "$toolchain" rustc --version > /dev/null 2>&1; then
  rustup toolchain install "$toolchain" --profile minimal --no-self-update
fi

# `--no-cheating` refuses `assume`, `admit` and rules taken on trust.
prove() { "$home/verus" --crate-type lib --no-cheating "$1" < /dev/null; }

# Proves the file, then breaks it with each line of the input, one at a time.
check() {
  local file="$1" copy change said
  # What Verus says of a broken rule, and not of a copy that is no longer Rust.
  local refusal="postcondition not satisfied|possible arithmetic underflow/overflow"
  echo "=== $file"
  prove "$file"
  copy="$folder/broken/$(basename "$file")"
  mkdir -p "$(dirname "$copy")"
  while read -r change; do
    sed "$change" "$file" > "$copy"
    if cmp -s "$file" "$copy"; then
      echo "nothing to break: $change no longer matches $file" >&2
      exit 1
    fi
    if said="$(prove "$copy" 2>&1)" || ! grep -qE "$refusal" <<< "$said"; then
      echo "$said" >&2
      echo "Verus should have refused the rule broken by $change" >&2
      exit 1
    fi
    echo "refused as it should be: $change"
  done
}

# Approvals: what may be asked, what an approval is good for, and for how long.
check crate/pr3-core/src/trusted/rule.rs <<'CHANGES'
s/received_at > now.saturating_add(MAX_SKEW_MS)/received_at > now.saturating_add(MAX_AGE_MS)/
s/if now.saturating_sub(received_at) > MAX_AGE_MS/if now.saturating_sub(received_at) >= MAX_AGE_MS/
s/^    now.saturating_sub(received_at) > MAX_AGE_MS$/    now.saturating_sub(received_at) > MAX_SKEW_MS/
s/if !facts.enabled {/if false {/
s/} else if facts.awaiting_approval {/} else if false {/
s/facts.actions_last_day >= facts.max_per_day/facts.actions_last_day > facts.max_per_day/
s/facts.recipients > facts.max_recipients/facts.recipients > facts.max_per_day/
s/high_risk: facts.recipients > 1/high_risk: facts.recipients > 2/
s/if !approved {/if false {/
s/} else if !exact {/} else if false {/
s/} else if !signed {/} else if false {/
s/now.saturating_add(allowed_ms)/now.wrapping_add(allowed_ms)/
s/^    now > end$/    now >= end/
s/now.saturating_sub(at) < DAY_MS/now.saturating_sub(at) <= DAY_MS/
CHANGES

# Abilities: which tools one may use (RFC-004).
check crate/pr3-core/src/permission.rs <<'CHANGES'
s/^    (given.workspace_read || !needed.workspace_read)$/    true/
s/(given.workspace_write || !needed.workspace_write)/true/
s/(given.program_run || !needed.program_run)/true/
s/^    listed \&\& covers/    covers/
s/covers(agreed, needed) \&\& //
s/ \&\& covers(allowed, needed)$//
CHANGES

# Sync: when the paired device's copy of a shared item replaces the one here.
check crate/pr3-memory-sqlite/src/merge.rs <<'CHANGES'
s/^    if here.deleted {/    if false {/
s/^    if sent.deleted {/    if false {/
s/return if same {/return if true {/
s/sent.epoch < here.epoch || (/false || (/
s/sent.revision < here.revision/false/
s/^        matches!(sent.owner, Owner::Peer)$/        true/
s/sent.epoch - here.epoch == 1/true/
s/^            && sent.revision == 1$/            \&\& true/
s/matches!(sent.owner, Owner::ThisDevice)/true/
s/if matches!(here.owner, Owner::Peer) && next/if next/
CHANGES
