#!/usr/bin/env python3
"""Checks the kernel's trusted base against verification/spec/obligations.toml.

Run from anywhere, standard library only:

    python3 -I verification/check-obligations.py

It fails when:

- an assumption (external_body, external, assume_specification, axiom,
  external_trait_specification, exec_allows_no_decreases_clause, assume,
  admit) exists in crates/ganzir/src or verification/ without a
  [[trusted]] entry saying what it assumes, or an entry matches nothing.
  (`--no-cheating` makes Verus reject any of them outside trusted code.);
- the code marked `verus::trusted` or `verus::untrusted` differs from
  [trusted_scope]: membership of the trusted base is protected;
- `cfg(verus_only)` or `cfg(not(verus_only))` changes code in crates/
  outside an allowlisted site (gated `use`, the `#[path]` module, `proof!`
  and `proof_decl!` blocks, which hold only ghost code, and
  `cfg_attr(verus_only, ...)` attributes are fine);
- a trusted item that claims something (`ensures`, `requires`, an axiom)
  lives outside verification/spec/, or is not classed "C";
- the vstd pin in crates/ganzir/Cargo.toml differs from
  verification/verus-version.

Every error names the file and line, and the edit that fixes it.

Which contracts the kernel's pinned functions keep is not checked here:
verification/spec/entry_points.rs calls each one with only the approved
precondition and requires the approved results, so Verus fails if a
contract is narrowed or a precondition added.
"""

import pathlib
import re
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "verification" / "spec" / "obligations.toml"
KERNEL_SRC = ROOT / "crates" / "ganzir" / "src"
VERIFICATION = ROOT / "verification"

# Trusted markers, by kind. Order matters: the first match on a line wins.
MARKERS = [
    ("external_body", re.compile(r"\bexternal_body\b")),
    ("external", re.compile(r"verus_verify\(\s*external\s*\)|verifier::external\]")),
    ("assume_specification", re.compile(r"\bassume_specification\b")),
    ("external_fn_specification", re.compile(r"\bexternal_fn_specification\b")),
    ("axiom", re.compile(r"\baxiom\s+fn\b")),
    ("trait_spec", re.compile(r"\bexternal_trait_specification\b")),
    ("no_decreases", re.compile(r"\bexec_allows_no_decreases_clause\b")),
    ("assume", re.compile(r"(?<![\w:])(assume|admit)\s*\(")),
    ("cfg(not(verus_only))", re.compile(r"#\[cfg\(not\(verus_only\)\)\]")),
    ("cfg(verus_only)", re.compile(r"#\[cfg\(verus_only\)\]")),
]
CLAIM = re.compile(r"\b(ensures|requires)\b")

errors = []


def rel(path):
    return path.relative_to(ROOT).as_posix()


def err(path, line, msg):
    where = rel(path) + (f":{line + 1}" if line is not None else "")
    errors.append(f"{where}: {msg}")


def strip_comment(line):
    # Good enough for this code base: no `//` inside string literals near
    # the markers this script looks for.
    i = line.find("//")
    return line if i < 0 else line[:i]


def is_attr_or_comment(stripped):
    return stripped.startswith(("#[", "#![", "//")) or stripped == ""


def attr_block(lines, i):
    """The attribute and comment lines directly above line i, as indices."""
    j = i
    while j > 0:
        k = j - 1
        s = lines[k].strip()
        if s.startswith(("#[", "//")):
            j = k
            continue
        # Walk to the outer attribute. A proof_note on an ensures clause
        # opens and closes its own brackets inside verus_spec.
        if s.endswith(")]"):
            t = k
            depth = 0
            while t >= 0:
                line = strip_comment(lines[t])
                depth += line.count("]") - line.count("[")
                if depth <= 0:
                    break
                t -= 1
            if t < 0 or not lines[t].strip().startswith("#["):
                break
            j = t
            continue
        break
    return list(range(j, i))


def next_item(lines, i):
    """Index of the first line after i that is not an attribute or comment,
    skipping the rest of a multi-line attribute that starts on line i."""
    j = i
    depth = 0
    while j < len(lines):
        s = strip_comment(lines[j])
        depth += s.count("[") - s.count("]")
        j += 1
        if depth <= 0:
            break
    while j < len(lines):
        s = lines[j].strip()
        if is_attr_or_comment(s):
            if s.startswith("#[") and s.count("[") > s.count("]"):
                # Multi-line attribute: skip to its end.
                depth = 0
                while j < len(lines):
                    t = strip_comment(lines[j])
                    depth += t.count("[") - t.count("]")
                    j += 1
                    if depth <= 0:
                        break
                continue
            j += 1
            continue
        return j
    return None


ITEM_PATTERNS = [
    re.compile(r"\bassume_specification\s*(?:<[^\[]*>)?\s*\[\s*(.+?)\s*\]"),
    re.compile(r"\baxiom\s+fn\s+(\w+)"),
    re.compile(r"\bfn\s+(\w+)"),
    re.compile(r"\btype\s+(\w+)"),
    re.compile(r"\btrait\s+(\w+)"),
    re.compile(r"\bstruct\s+(\w+)"),
    re.compile(r"\benum\s+(\w+)"),
    re.compile(r"\bmod\s+(\w+)"),
    re.compile(r"^\s*(\w+!)"),
    re.compile(r"^\s*(use)\b"),
]


def item_name(text):
    for pat in ITEM_PATTERNS:
        m = pat.search(text)
        if m:
            return re.sub(r"\s+", "", m.group(1))
    return text.strip()[:40]


def enclosing_fn(lines, i):
    for j in range(i, -1, -1):
        m = re.search(r"\bfn\s+(\w+)", lines[j])
        if m:
            return m.group(1)
    return None


def impl_owner(lines, i):
    """The type of the nearest enclosing `impl` block before line i, or None
    for a free function (a `fn` at column 0)."""
    if lines[i].startswith(("fn ", "pub fn ", "pub(crate) fn ")):
        return None
    for j in range(i, -1, -1):
        line = lines[j]
        if line.startswith("impl"):
            rest = line[4:]
            if rest.startswith("<"):
                depth = 0
                for n, c in enumerate(rest):
                    depth += (c == "<") - (c == ">")
                    if depth == 0:
                        rest = rest[n + 1 :]
                        break
            if " for " in rest:
                rest = rest.split(" for ", 1)[1]
            m = re.match(r"\s*([A-Za-z_]\w*)", rest)
            return m.group(1) if m else None
    return None


def rust_files():
    files = sorted(KERNEL_SRC.rglob("*.rs"))
    files += sorted(p for p in VERIFICATION.rglob("*.rs"))
    return files


def check_vstd_pin():
    version_file = VERIFICATION / "verus-version"
    values = {}
    for line in version_file.read_text().splitlines():
        if "=" in line and not line.startswith("#"):
            k, v = line.split("=", 1)
            values[k.strip()] = v.strip()
    want = values.get("VSTD_VERSION")
    cargo = ROOT / "crates" / "ganzir" / "Cargo.toml"
    m = re.search(r'^vstd\s*=\s*\{[^}]*version\s*=\s*"=?([^"]+)"', cargo.read_text(), re.M)
    if not m:
        err(cargo, None, "no `vstd = { version = \"=...\" }` pin found; pin vstd to "
            f"\"={want}\" as verification/verus-version says")
    elif m.group(1) != want:
        err(cargo, None, f"vstd is pinned to {m.group(1)}, but verification/verus-version "
            f"says VSTD_VERSION={want}; change one to match the other (vstd must "
            "match the Verus release exactly)")


def cfg_site_allowed(lines, i):
    nxt = next_item(lines, i)
    if nxt is None:
        return False
    s = lines[nxt].strip()
    return s.startswith(("use ", "pub use ", "pub(crate) use ", "mod verification", "proof!", "proof_decl!"))


def check_trusted(manifest):
    entries = manifest.get("trusted", [])
    seen = [0] * len(entries)
    for n, e in enumerate(entries):
        for field in ("file", "kind", "item", "class", "assumes"):
            if field not in e:
                err(MANIFEST, None, f"[[trusted]] entry {n + 1} ({e.get('item', '?')}) has no "
                    f"`{field}`; every entry needs file, kind, item, class and assumes")
        if e.get("class") not in ("A", "B", "C", "cfg", "termination"):
            err(MANIFEST, None, f"[[trusted]] `{e.get('item')}` has class {e.get('class')!r}; "
                "use A (type proxy), B (declared, no contract), C (an assumption), "
                "cfg (code Verus sees differently) or termination")
    for path in rust_files():
        in_crates = KERNEL_SRC in path.parents
        lines = path.read_text().splitlines()
        for i, raw in enumerate(lines):
            line = strip_comment(raw)
            kind = None
            for k, pat in MARKERS:
                if pat.search(line):
                    kind = k
                    break
            if kind is None:
                continue
            if kind == "cfg(verus_only)":
                if not in_crates or cfg_site_allowed(lines, i):
                    continue
            if kind == "cfg(not(verus_only))" and not in_crates:
                continue
            # The item the marker applies to.
            if kind in ("assume_specification", "axiom"):
                text = " ".join(lines[i : i + 3])
                item = item_name(text)
            elif kind == "assume":
                item = enclosing_fn(lines, i) or "?"
            else:
                nxt = next_item(lines, i)
                item = item_name(lines[nxt]) if nxt is not None else "?"
                if item in ("debug_assert!",):
                    item = f"{enclosing_fn(lines, i)}:{item}"
            # What it claims: the attribute block plus, for declarations in
            # verification/, the declaration itself.
            body = "\n".join(lines[k] for k in attr_block(lines, i)) + "\n" + raw
            if not in_crates:
                end = i
                while end < len(lines) and not lines[end].startswith(("}", ";")) and not (
                    kind == "assume_specification" and lines[end].rstrip().endswith(";")
                ):
                    end += 1
                body += "\n".join(strip_comment(lines[k]) for k in range(i, min(end + 1, len(lines))))
            else:
                nxt = next_item(lines, i)
                if nxt is not None:
                    body += "\n".join(lines[k] for k in attr_block(lines, nxt))
            claims = kind == "axiom" or bool(CLAIM.search(body)) and kind not in (
                "cfg(verus_only)", "cfg(not(verus_only))", "no_decreases")
            match = [n for n, e in enumerate(entries)
                     if e.get("file") == rel(path) and e.get("kind") == kind and e.get("item") == item]
            suggest = ("cfg" if kind.startswith("cfg") else "termination"
                       if kind == "no_decreases" else "C" if claims else "B")
            if not match:
                err(path, i, f"`{kind}` on `{item}` is not allowlisted. If it is meant to "
                    "stay, add to verification/spec/obligations.toml:\n"
                    f"    [[trusted]]\n    file = \"{rel(path)}\"\n    kind = \"{kind}\"\n"
                    f"    item = \"{item}\"\n    class = \"{suggest}\"\n"
                    "    assumes = \"<one line: what Verus takes on trust here>\"\n"
                    "  and get the core team's approval; otherwise remove it")
                continue
            for n in match:
                seen[n] += 1
                e = entries[n]
                if claims and e.get("class") != "C":
                    err(path, i, f"`{item}` claims something (`ensures`, `requires` or an "
                        f"axiom) but obligations.toml classes it {e.get('class')!r}; class it \"C\"")
                if claims and not in_crates and "spec" not in path.relative_to(VERIFICATION).parts:
                    err(path, i, f"`{item}` claims something but lives outside verification/spec/; "
                        "move it to verification/spec/assumptions.rs")
    for n, e in enumerate(entries):
        if not seen[n]:
            err(MANIFEST, None, f"[[trusted]] `{e.get('kind')}` on `{e.get('item')}` in "
                f"{e.get('file')} matches nothing; remove the stale entry")


SCOPE_ATTR = re.compile(r"(#!?)\[(?:cfg_attr\(\s*verus_only\s*,[^\]]*?)?\bverus::(un)?trusted\b")


def scope_item(lines, i):
    """The item a `verus::(un)trusted` outer attribute on line i applies to."""
    nxt = next_item(lines, i)
    if nxt is None:
        return "?"
    line = lines[nxt].strip()
    if line.startswith("impl"):
        rest = line[4:]
        if rest.startswith("<"):
            depth = 0
            for n, c in enumerate(rest):
                depth += (c == "<") - (c == ">")
                if depth == 0:
                    rest = rest[n + 1 :]
                    break
        return "impl " + re.sub(r"\s+", " ", rest.split("{")[0]).strip()
    name = item_name(line)
    if re.search(r"\bfn\s", line):
        owner = impl_owner(lines, nxt)
        if owner:
            name = f"{owner}::{name}"
    return name


def check_scope(manifest):
    scope = manifest.get("trusted_scope", {})
    want = {
        "file": {f for f in scope.get("files", [])},
        "trusted": {(e["file"], e["item"]) for e in scope.get("items", [])},
        "untrusted": {(e["file"], e["item"]) for e in scope.get("untrusted", [])},
    }
    found = {"file": {}, "trusted": {}, "untrusted": {}}
    for path in rust_files():
        lines = path.read_text().splitlines()
        for i, raw in enumerate(lines):
            m = SCOPE_ATTR.search(strip_comment(raw))
            if not m:
                continue
            if m.group(1) == "#!":
                found["file"][rel(path)] = i
            else:
                kind = "untrusted" if m.group(2) else "trusted"
                found[kind][(rel(path), scope_item(lines, i))] = i
    for f, i in found["file"].items():
        if f not in want["file"]:
            err(ROOT / f, i, "this whole file is marked `verus::trusted` but is not in "
                "[trusted_scope].files of verification/spec/obligations.toml; remove the "
                f"attribute, or (with the core team's approval) add \"{f}\" to files")
    for f in want["file"] - set(found["file"]):
        err(MANIFEST, None, f"[trusted_scope].files lists {f}, but it has no "
            "`#![cfg_attr(verus_only, verus::trusted)]`; restore the attribute or remove the entry")
    for kind, key in (("trusted", "items"), ("untrusted", "untrusted")):
        for (f, item), i in found[kind].items():
            if (f, item) not in want[kind]:
                err(ROOT / f, i, f"`{item}` is marked `verus::{kind}` but is not in "
                    f"[trusted_scope].{key}; remove the attribute, or (with the core team's "
                    f"approval) add {{ file = \"{f}\", item = \"{item}\" }} to {key}")
        for f, item in want[kind] - set(found[kind]):
            err(MANIFEST, None, f"[trusted_scope].{key} lists `{item}` in {f}, but no "
                f"`verus::{kind}` marks it; restore the attribute or remove the entry")


def required_owner_block(manifest):
    owner = "@nathaniel-may"
    scope = manifest["trusted_scope"]
    files = set(scope["files"])
    for entries in (scope["items"], scope["untrusted"], manifest["trusted"]):
        files.update(e["file"] for e in entries)
    files.update((
        ".github/CODEOWNERS", ".github/workflows/ci.yml", "Cargo.toml", "Cargo.lock",
        "rust-toolchain.toml", "crates/ganzir/Cargo.toml", "crates/ganzir/src/lib.rs",
        "crates/ganzir-sim/Cargo.toml", "crates/ganzir-sim/tests/confirmation.rs",
        "crates/ganzir/build.rs", "crates/ganzir-sim/build.rs", "scripts/check-design-basis.py",
        "crates/ganzir/src/driver/tests.rs", "CHANGELOG.md",
        "docs/design-basis/product/fact-confirmation.md",
        "docs/design-basis/architecture/kernel-verification.md",
    ))
    if any(not re.fullmatch(r"[A-Za-z0-9_./-]+", path) or ".." in path.split("/")
           or path.startswith("/") for path in files):
        raise ValueError("inventory path must be a literal repository-relative path")
    return ["# Required proof review rules", f"/.cargo/ {owner}",
            f"/.github/workflows/ {owner}", f"/.github/actions/ {owner}", f"/verification/ {owner}",
            "/verification/proof/mod.rs",
            *(f"/{path} {owner}" for path in sorted(files))]


def check_owners(manifest):
    path = ROOT / ".github/CODEOWNERS"
    try:
        wanted = required_owner_block(manifest)
        actual = path.read_text().splitlines()
        if actual[-len(wanted):] != wanted:
            err(path, None, "restore the final owner rules required by the proof inventory")
    except (OSError, ValueError) as exc:
        err(path, None, str(exc))


def main():
    try:
        manifest = tomllib.loads(MANIFEST.read_text())
    except (OSError, tomllib.TOMLDecodeError) as e:
        print(f"{rel(MANIFEST)}: cannot read: {e}", file=sys.stderr)
        return 1
    check_vstd_pin()
    check_trusted(manifest)
    check_scope(manifest)
    check_owners(manifest)
    if errors:
        for e in errors:
            print(e, file=sys.stderr)
        print(f"\ncheck-obligations: {len(errors)} problem(s)", file=sys.stderr)
        return 1
    scope = manifest.get("trusted_scope", {})
    n_scope = sum(len(scope.get(k, [])) for k in ("files", "items", "untrusted"))
    print(f"check-obligations: ok ({len(manifest.get('trusted', []))} trusted items, "
          f"{n_scope} trusted-base entries)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
