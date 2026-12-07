#!/usr/bin/env bash
# The canaries: with `--cfg verus_canary`, Verus checks the functions in
# verification/spec/canaries.rs. Each calls assumptions (the C entries in
# spec/obligations.toml) with inputs a real run has, such as a gated
# delivery, and ensures `false`. Every one named below must FAIL to verify,
# on its postcondition. One that verifies means the assumptions contradict
# each other for its inputs, and the proofs hold vacuously there.
#
# The names are pinned here, so deleting or renaming a canary fails this
# check rather than lowering what it expects.
#
#   verification/check-canary.sh   (needs verus and cargo-verus on PATH)
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

file=verification/spec/canaries.rs
canaries=(canary_assumptions canary_gated_delivery canary_ungated_delivery)

# Each pinned canary exists, and there is no other.
found="$(grep -oE '^fn canary_[a-z_]+' "$file" | sed 's/^fn //' | sort)"
pinned="$(printf '%s\n' "${canaries[@]}" | sort)"
if [ "$found" != "$pinned" ]; then
  echo "check-canary: $file defines" >&2
  echo "${found:-  (no canaries)}" | sed 's/^/  /' >&2
  echo "but this script pins" >&2
  echo "$pinned" | sed 's/^/  /' >&2
  echo "A canary is removed or renamed only with the core team's approval." >&2
  exit 1
fi

# CI sets CARGO_TERM_COLOR=always; color codes would break the matching below.
out="$(CARGO_TERM_COLOR=never cargo verus focus -p ganzir --features verus \
  --target-dir target/verus-canary \
  --config 'build.rustflags=["--cap-lints","warn","--cfg","verus_canary"]' 2>&1 | sed 's/\x1b\[[0-9;]*m//g')"

# The line each canary's `false` postcondition is on.
want=${#canaries[@]}
missing=()
for name in "${canaries[@]}"; do
  line="$(awk -v n="fn $name" '
    index($0, n) == 1 { inside = 1 }
    inside && /^ *false,$/ { print NR; exit }' "$file")"
  if ! grep -A1 "^error: postcondition not satisfied" <<<"$out" |
    grep -q "verification/spec/canaries.rs:$line:"; then
    missing+=("$name")
  fi
done
if grep -q "verification results:: [0-9]* verified, $want errors" <<<"$out" &&
  [ "${#missing[@]}" -eq 0 ]; then
  echo "check-canary: ok (${canaries[*]} fail, as they must)"
  exit 0
fi
echo "$out" | grep -v "^ *Compiling\|^ *Checking" | tail -40 >&2
if [ "${#missing[@]}" -gt 0 ] && grep -q "verification results::" <<<"$out"; then
  echo "check-canary: ${missing[*]} VERIFIED (or did not fail on its postcondition):" >&2
  echo "the trusted assumptions prove false for its inputs. Find the assumption" >&2
  echo "in verification/spec/assumptions.rs that broke it." >&2
else
  echo "check-canary: expected exactly $want errors, each a canary's postcondition;" >&2
  echo "got the output above. Fix verification first (cargo verus verify)." >&2
fi
exit 1
