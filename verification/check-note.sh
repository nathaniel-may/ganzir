#!/usr/bin/env bash
# The repair guidance is tested too. This applies one known-bad edit to the
# kernel (Starting may end with a Command still waiting for its adapter),
# runs Verus, puts the file back, and requires Verus to reject the function
# the edit is in (`advance`, the rest of `step` after intake) with the proof
# note on `starting_gate` in its `failed_proof_notes`: the message an agent
# sees is the one that names the property and its design-basis citation.
#
#   verification/check-note.sh   (needs verus and cargo-verus on PATH)
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

file=crates/ganzir/src/driver.rs
good='let settled = self.holds.is_empty() && !self.plugins.has_pending();'
bad='let settled = self.holds.is_empty();'
note='design-basis:holds-gate-phases: Starting ends only once no Hold, queued Message or pending Command remains, or by exiting'

if ! grep -qF "$good" "$file"; then
  echo "check-note: the line this check edits is gone from $file:" >&2
  echo "  $good" >&2
  echo "Point verification/check-note.sh at the line that checks Starting has settled." >&2
  exit 1
fi
backup="$(mktemp)"
cp "$file" "$backup"
trap 'cp "$backup" "$file"; rm -f "$backup"' EXIT
python3 -I -c 'import sys; p, a, b = sys.argv[1:]; s = open(p).read(); open(p, "w").write(s.replace(a, b, 1))' \
  "$file" "$good" "$bad"

out="$(CARGO_TERM_COLOR=never cargo verus focus -p ganzir --features verus \
  --target-dir target/verus-note \
  --config 'build.rustflags=["--cap-lints","warn"]' -- --output-json 2>/dev/null)"

if python3 -I -c '
import json, sys
note = sys.argv[1]
text = sys.stdin.read()
dec, i = json.JSONDecoder(), 0
while True:
    i = text.find("{", i)
    if i < 0:
        sys.exit(1)
    try:
        d, n = dec.raw_decode(text[i:])
    except ValueError:
        i += 1
        continue
    i += n
    fn = d.get("func-details", {}).get("ganzir::driver::Driver::advance") if isinstance(d, dict) else None
    if fn is not None:
        sys.exit(0 if note in fn.get("failed_proof_notes", []) else 1)
' "$note" <<<"$out"; then
  echo "check-note: ok (the bad edit fails with its note)"
  exit 0
fi
echo "check-note: Verus did not reject the bad edit with the note" >&2
echo "  $note" >&2
echo "Keep that #[verifier::proof_note(...)] on starting_gate in advance's contract." >&2
exit 1
