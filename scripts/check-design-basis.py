#!/usr/bin/env python3
"""Check links, rules and evidence in the repository's design basis."""

from collections import Counter, defaultdict
from graphlib import CycleError, TopologicalSorter
from html.parser import HTMLParser
import json
from pathlib import Path
import re
import string
import subprocess
import sys
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
BASIS = ROOT / "docs/design-basis"
SLUG = r"[a-z][a-z0-9]*(?:-[a-z0-9]+)*"
CRATE = r"[A-Za-z0-9_-]+"
NODE_ID = rf"(?:{CRATE}/)?{SLUG}"
ANCHOR = re.compile(r'<a (?:id|name)="([^"]+)"></a>')
HEADING = re.compile(r"^(#{1,6})\s+(.+?)\s*#*\s*$", re.MULTILINE)
FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})([^\n]*)$", re.MULTILINE)
INLINE = re.compile(r"(`+).*?\1")
ESCAPED = re.compile(rf"\\([{re.escape(string.punctuation)}])")
LINK_START = re.compile(r"(?<!\\)\[")
REFERENCE_START = re.compile(r"^ {0,3}\[", re.MULTILINE)
RUSTDOC_PREFIX = re.compile(r"^[ \t]*//(?:!|/(?!/))[ \t]?|^[ \t]*\*[ \t]?", re.MULTILINE)
CITATION = re.compile(rf"\bdesign-basis:({NODE_ID})(?:#({SLUG}))?(?![a-z0-9-])")
LEGACY_CITATION = re.compile(r"\bADR-?(\d{4})\b")
# The migration excludes Cargo metadata.
# Remove this entry when the Cargo description drops the reference.
RETAINED_CITATIONS = {
    "crates/ganzir-witness-registry-tests/Cargo.toml": (("description =", (20,)),),
}
CHILDREN = {
    "architecture": ("architecture", {"Scope", "Test", "Cases", "Rejected", "Evidence"}),
    # Include Cost only when the shape asks something of the people in its parent stories.
    "product": ("product", {
        "Scope", "Decision", "Not promised", "Stability", "Rejected", "Test", "Cases", "Evidence",
    }),
    "stories": ("story", {"Scope", "Unsupported shapes", "Product"}),
    "mitigations": ("mitigation", {"Scope", "Coverage", "Evidence"}),
}
CRATE_CHILDREN = {"architecture", "product", "stories"}
CRATE_PARENT_KINDS = {"story", "product", "principle"}
GROUPS = {
    "goals.md": {"Scope", "Test", "Cases"},
    "principles.md": {"Scope", "Test", "Cases"},
    "risk-budget.md": {"Scope"},
}


def visible_markdown(text):
    """Keep link text outside fenced examples."""
    output = []
    fence = None
    for line in text.splitlines():
        match = FENCE.fullmatch(line)
        if match and fence is None:
            fence = match[1]
        elif match and fence and match[1].startswith(fence) and not match[2].strip():
            fence = None
        elif fence is None:
            output.append(line)
    return "\n".join(output)


def heading_fragment(title):
    title = re.sub(r"!?\[([^]]+)\]\([^)]+\)", r"\1", title)
    return re.sub(r"[^\w\s-]", "", title.lower()).replace(" ", "-")


def markdown_targets(text):
    anchors = set(ANCHOR.findall(text))
    used = {}
    for _, title in HEADING.findall(text):
        slug = heading_fragment(title)
        count = used.get(slug, 0)
        used[slug] = count + 1
        anchors.add(f"{slug}-{count}" if count else slug)
    return anchors


def closing_delimiter(source, start, opening, closing):
    """Find an unescaped close, including balanced nested delimiters."""
    depth = 1
    index = start + 1
    while index < len(source):
        escape = ESCAPED.match(source, index)
        if escape:
            index = escape.end()
            continue
        char = source[index]
        if char == closing:
            depth -= 1
            if depth == 0:
                return index
        elif char == opening:
            depth += 1
        index += 1
    return None


def destination_at(source, start):
    while start < len(source) and source[start].isspace():
        start += 1
    if start < len(source) and source[start] == "<":
        end = closing_delimiter(source, start, "<", ">")
        if end is None or "\n" in source[start:end]:
            return None
        return source[start+1:end], end + 1

    end = start
    while end < len(source) and not source[end].isspace() and source[end] != ")":
        escape = ESCAPED.match(source, end)
        if escape:
            end = escape.end()
        elif source[end] == "(":
            close = closing_delimiter(source, end, "(", ")")
            if close is None or any(char.isspace() for char in source[end:close]):
                return None
            end = close + 1
        else:
            end += 1
    return source[start:end], end


def markdown_links(source):
    """Yield inline destinations and reference definitions."""
    source = INLINE.sub("code", source)
    for start in LINK_START.finditer(source):
        label_end = closing_delimiter(source, start.start(), "[", "]")
        if label_end is None or source[label_end+1:label_end+2] != "(":
            continue
        dest = destination_at(source, label_end + 2)
        if dest is None:
            continue
        value, end = dest
        tail = source[end:].lstrip()
        if tail.startswith(")"):
            yield value
        elif tail and tail[0] in "\"'(" and end < len(source) and source[end].isspace():
            close = closing_delimiter(tail, 0, tail[0], ")" if tail[0] == "(" else tail[0])
            if close is not None and tail[close+1:].lstrip().startswith(")"):
                yield value
    for start in REFERENCE_START.finditer(source):
        label_end = closing_delimiter(source, start.end()-1, "[", "]")
        if label_end is None or source[label_end+1:label_end+2] != ":":
            continue
        dest = destination_at(source, label_end + 2)
        if dest and dest[0]:
            yield dest[0]


class HtmlLinks(HTMLParser):
    def __init__(self):
        super().__init__()
        self.destinations = []

    def handle_starttag(self, tag, attrs):
        if tag in {"a", "area"}:
            self.destinations.extend(value for name, value in attrs if name == "href" and value)


def group_entries(name, source):
    """Return group items and validate the headings that introduce them."""
    headings = list(HEADING.finditer(source))
    excluded = {"Non-goals", "Non-principles", "Unsupported assumptions"}
    if name == "principles.md":
        levels = {"###"}
    elif name == "risk-budget.md":
        excluded.add("Assumptions")
        levels = {"##", "###"}
    else:
        levels = {"##"}
    for index, heading in enumerate(headings):
        if heading[1] not in levels or heading[2] in excluded:
            continue
        end = headings[index+1].start() if index+1 < len(headings) else len(source)
        yield heading[2], source[heading.end():end]


def tracked_paths():
    names = subprocess.check_output(["git", "-C", ROOT, "ls-files", "-z"]).decode()
    return [ROOT / name for name in names.split("\0") if name]


def crate_subtree_users(paths, subtrees, report):
    """Map each subtree directory to the workspace crates that list it in uses."""
    try:
        result = subprocess.run(
            ["cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"],
            cwd=ROOT, capture_output=True, text=True, check=True,
        )
    except subprocess.CalledProcessError as error:
        report(ROOT / "Cargo.toml", f"could not read Cargo workspace metadata\n{error.stderr.strip()}")
        return {}
    except OSError as error:
        report(ROOT / "Cargo.toml", f"could not run Cargo metadata: {error}")
        return {}

    metadata = json.loads(result.stdout)
    members = set(metadata["workspace_members"])
    tracked = set(paths)
    packages = {}
    for package in metadata["packages"]:
        path = Path(package["manifest_path"])
        if package["id"] in members and path in tracked and path.parent != ROOT:
            packages[package["name"]] = path, package["metadata"]

    users = defaultdict(set)
    for name, (path, package_metadata) in packages.items():
        if not isinstance(package_metadata, dict) or "design-basis" not in package_metadata:
            continue
        design_basis = package_metadata["design-basis"]
        if not isinstance(design_basis, dict):
            report(path, "package.metadata.design-basis must be a table")
            continue
        uses = design_basis.get("uses", [])
        if not isinstance(uses, list) or not all(isinstance(owner, str) for owner in uses):
            report(path, "package.metadata.design-basis.uses must be a list of workspace crate names")
            continue
        for owner in uses:
            if owner == name:
                report(path, f"package.metadata.design-basis.uses cannot name its own crate {name!r}")
            elif owner not in packages:
                report(path, f"package.metadata.design-basis.uses names unknown workspace crate {owner!r}")
            elif packages[owner][0].parent not in subtrees:
                report(path, f"package.metadata.design-basis.uses names crate {owner!r} without a subtree")
            else:
                users[packages[owner][0].parent].add(path.parent)
    return users


def sections(text):
    return {heading for level, heading in HEADING.findall(text) if level == "##"}


def frontmatter(text):
    """Read the restricted YAML forms defined in the map."""
    if not text.startswith("---\n"):
        raise ValueError("missing frontmatter")
    front, separator, body = text[4:].partition("\n---\n")
    if not separator:
        raise ValueError("unclosed frontmatter")
    metadata = {}
    evidence = []
    for line in front.splitlines():
        if line.startswith("  - claim: "):
            evidence.append({"claim": line.removeprefix("  - claim: ")})
            continue
        if line.startswith("    ") and evidence:
            key, separator, value = line.strip().partition(": ")
            destination = evidence[-1]
        else:
            key, separator, value = line.partition(":")
            destination = metadata
        if not separator or key in destination:
            raise ValueError(f"invalid or duplicate field {line!r}")
        destination[key] = value.strip()
    if set(metadata) != {"kind", "parents", "related", "evidence"}:
        raise ValueError("frontmatter requires kind, parents, related and evidence")
    for key in ("parents", "related"):
        value = metadata[key]
        if not re.fullmatch(rf"\[(?:{NODE_ID}(?:, {NODE_ID})*)?\]", value):
            raise ValueError(f"invalid {key} list {value!r}")
        metadata[key] = value[1:-1].split(", ") if value != "[]" else []
    if (evidence and metadata["evidence"]) or (not evidence and metadata["evidence"] != "[]"):
        raise ValueError("evidence must be claim records or []")
    return metadata, evidence, visible_markdown(body)


def has_item(path, item):
    if path.suffix == ".rs":
        pattern = rf"\b(?:fn|trait|struct|enum|type|mod|static|const|union|macro_rules!)\s+{re.escape(item)}\b"
    else:
        pattern = rf"\b{re.escape(item)}\b"
    return bool(re.search(pattern, path.read_text()))


def evidence_problem(row):
    tier = row.get("tier")
    fields = {"claim", "tier", "asserts"}
    if tier in {"compiler", "ci", "test", "measurement", "config"}:
        fields.add("at")
    elif tier != "none":
        return f"unknown evidence tier {tier!r}"
    if set(row) != fields or not re.fullmatch(SLUG, row.get("claim", "")):
        return f"invalid evidence fields {row}"
    try:
        assertion = json.loads(row["asserts"])
    except ValueError:
        return "evidence asserts must be a quoted string"
    if not isinstance(assertion, str) or not assertion.strip():
        return "evidence asserts must name an assertion or a gap"
    if "at" in row:
        name, _, item = row["at"].partition("::")
        path = (ROOT / name).resolve()
        if not path.is_relative_to(ROOT) or not path.is_file():
            return f"evidence path does not exist: {name}"
        if item and not has_item(path, item):
            return f"evidence item does not exist: {row['at']}"
    return None


def main():
    errors = []
    forbidden = set()
    nodes = {}
    identities = {}
    claims = {}
    kinds = {}
    targets = {}
    paths = tracked_paths()
    markdown = {
        path: visible_markdown(path.read_text())
        for path in paths
        if path.suffix == ".md" and path.is_file()
    }

    def report(path, message):
        errors.append(f"{path.relative_to(ROOT)}: {message}")

    def identity(slug, path):
        if not re.fullmatch(SLUG, slug.rsplit("/", 1)[-1]):
            report(path, f"invalid slug {slug!r}")
        elif slug in identities:
            report(path, f"duplicate slug {slug!r}, also in {identities[slug].relative_to(ROOT)}")
        else:
            identities[slug] = path

    def register(slug, path, parents, related, kind):
        identity(slug, path)
        nodes[slug] = path, parents, related
        kinds[slug] = kind

    def rule(path, body, required, slug):
        present = sections(body)
        for section in required - present:
            report(path, f"{slug} is missing section {section}")
        if "Cases" in required:
            cases = re.search(r"^## Cases\s*$(.*?)(?=^## |\Z)", body, re.MULTILINE | re.DOTALL)
            if not cases or not all(
                re.search(rf"^- {outcome}\b", cases[1], re.MULTILINE)
                for outcome in ("Pass", "Fail")
            ):
                report(path, f"{slug} must have a passing and a failing case")

    for name, required in GROUPS.items():
        path = BASIS / name
        if path not in markdown:
            report(path, "missing group")
            continue
        source = markdown[path]
        if name in {"goals.md", "principles.md"}:
            negative = "Non-goals" if name == "goals.md" else "Non-principles"
            if negative not in sections(source):
                report(path, f"missing required {negative} section")
        entries = list(group_entries(name, source))
        if not entries:
            report(path, "group has no items")
        fragments = Counter(heading_fragment(title) for _, title in HEADING.findall(source))
        fragments.update(ANCHOR.findall(source))
        for slug, body in entries:
            if not re.fullmatch(SLUG, slug):
                report(path, f"heading {slug!r} must be a kebab-case node slug")
                continue
            if fragments[slug] > 1:
                report(path, f"node heading {slug!r} must have an unambiguous fragment")
            first_line = body.lstrip().partition("\n")[0]
            if not first_line or first_line.startswith("- "):
                report(path, f"{slug} needs a display name below its heading")
            kind = {"goals.md": "goal", "principles.md": "principle", "risk-budget.md": "risk"}[name]
            if slug == "plugins-are-trusted":
                register(slug, path, [], [], "assumption")
                continue
            parents, related = (
                [target for line in body.splitlines() if line.startswith(f"- {field} ")
                 for target in markdown_links(line)]
                for field in ("parents", "related")
            )
            register(slug, path, parents, related, kind)
            # Group rules use bold field labels rather than subordinate headings.
            fields = required - set(re.findall(r"^\*\*([^*]+)\*\*", body, re.MULTILINE))
            for field in fields:
                report(path, f"{slug} is missing field {field}")
            if "Cases" in required and not all(
                re.search(rf"^- {outcome}\b", body, re.MULTILINE)
                for outcome in ("Pass", "Fail")
            ):
                report(path, f"{slug} must have a passing and a failing case")

    leaves = [
        (path, directory, path.stem)
        for directory in CHILDREN
        for path in sorted((BASIS / directory).glob("*.md"))
    ]
    for path in markdown:
        parts = path.relative_to(ROOT).parts
        if len(parts) < 5 or parts[0] != "crates" or parts[2:4] != ("docs", "design-basis"):
            continue
        crate, directory = parts[1], parts[4]
        if len(parts) != 6 or directory not in CRATE_CHILDREN:
            report(path, "crate design basis requires a node directly under architecture/, product/ or stories/")
        elif not re.fullmatch(CRATE, crate):
            report(path, f"invalid crate identifier {crate!r}")
        else:
            leaves.append((path, directory, f"{crate}/{path.stem}"))

    for path, directory, slug in leaves:
        kind, required = CHILDREN[directory]
        try:
            meta, evidence, body = frontmatter(path.read_text())
        except ValueError as error:
            report(path, str(error))
            continue
        if meta["kind"] != kind:
            report(path, f"expected kind {kind}, got {meta['kind']!r}")
        register(slug, path, meta["parents"], meta["related"], kind)
        headings = HEADING.findall(body)
        local_claims = {title for level, title in headings
                        if level == "##" and re.fullmatch(SLUG, title)}
        claims[slug] = local_claims
        fragments = Counter(heading_fragment(title) for _, title in headings)
        fragments.update(ANCHOR.findall(body))
        for claim in sorted(local_claims):
            if fragments[claim] > 1:
                report(path, f"duplicate claim fragment {claim!r} in {slug}")
        if kind != "story" and not evidence:
            report(path, f"{slug} needs evidence or an explicit gap")
        for row in evidence:
            problem = evidence_problem(row)
            if problem:
                report(path, problem)
        rule(path, body, required, slug)

    # Grouped items cite node locations with Markdown links. A fragment in
    # a different file can name a claim even when it matches a node slug.
    locations = {
        (path.resolve(), slug if path.parent == BASIS else ""): slug
        for slug, (path, _, _) in nodes.items()
    }

    crate_locations = {
        path: slug for (path, _), slug in locations.items() if "/" in slug
    }
    subtree_users = crate_subtree_users(
        paths,
        {ROOT / "crates" / slug.split("/", 1)[0] for slug in crate_locations.values()},
        report,
    )

    def can_reference(path, dest):
        crate, separator, _ = dest.partition("/")
        if not separator or dest not in nodes:
            return True
        owner = ROOT / "crates" / crate
        if path.is_relative_to(owner) or any(
            path.is_relative_to(user) for user in subtree_users.get(owner, ())
        ):
            return True
        if (path, dest) not in forbidden:
            target = nodes[dest][0].relative_to(ROOT)
            report(path, f"cannot reference crate node {dest} in {target} from outside crates/{crate}/"
                         f" without listing that crate in package.metadata.design-basis.uses")
            forbidden.add((path, dest))
        return False

    def resolve_node_links(path, slug, field, links):
        destinations = []
        for link in links:
            parsed = urlsplit(ESCAPED.sub(r"\1", link))
            target = (path.parent / unquote(parsed.path)).resolve() if parsed.path else path.resolve()
            location = (target, unquote(parsed.fragment))
            if parsed.scheme or parsed.netloc or location not in locations:
                report(path, f"invalid {field} link {slug} -> {link!r}: expected a node")
                continue
            destinations.append(locations[location])
        return destinations

    for slug, (path, parents, related) in nodes.items():
        if path.parent == BASIS:
            nodes[slug] = (
                path,
                resolve_node_links(path, slug, "parent", parents),
                resolve_node_links(path, slug, "related", related),
            )

    parent_kinds = {
        "goal": set(), "principle": {"goal"}, "architecture": {"goal", "principle"},
        "story": {"goal", "principle"}, "product": {"story"}, "risk": {"goal"},
        "mitigation": {"risk"}, "assumption": set(),
    }
    crate_parents = TopologicalSorter()
    for slug, (path, parents, related) in nodes.items():
        kind = kinds[slug]
        allowed = parent_kinds[kind]
        crate, separator, _ = slug.partition("/")
        if separator and kind != "story":
            allowed = allowed | CRATE_PARENT_KINDS
            if not any(
                kinds.get(dest) == "story"
                or ("/" not in dest and kinds.get(dest) in CRATE_PARENT_KINDS)
                for dest in parents
            ):
                report(path, f"{slug} requires a story or a top-level product or principle parent")
        elif allowed and not parents:
            report(path, f"{slug} requires a parent")
        for dest in parents:
            if not can_reference(path, dest):
                continue
            crate_parent = "/" in dest
            if (
                dest == slug or dest not in nodes
                or (crate_parent and kind == "story")
                or (not crate_parent and kinds[dest] not in allowed)
            ):
                report(path, f"invalid parent {slug} -> {dest}")
            elif crate_parent:
                crate_parents.add(slug, dest)
        for dest in related:
            if not can_reference(path, dest):
                continue
            if dest == slug or dest not in nodes:
                report(path, f"invalid related link {slug} -> {dest}")
            elif (not separator or dest.startswith(f"{crate}/")) and slug not in nodes[dest][2]:
                report(path, f"related link {slug} -> {dest} has no reverse")

    try:
        crate_parents.prepare()
    except CycleError as error:
        cycle = error.args[1]
        report(nodes[cycle[0]][0], "cycle in crate parents: " + ", ".join(cycle))

    def check_crate_links(path, source, *, include_markdown):
        html = HtmlLinks()
        html.feed(INLINE.sub("code", source))
        links = html.destinations
        if include_markdown:
            links.extend(ESCAPED.sub(r"\1", raw) for raw in markdown_links(source))
        for link in dict.fromkeys(links):
            try:
                parsed = urlsplit(link)
                if parsed.scheme or parsed.netloc or not parsed.path:
                    continue
                target = (path.parent / unquote(parsed.path)).resolve()
            except (OSError, ValueError, RuntimeError):
                continue
            if target in crate_locations:
                can_reference(path, crate_locations[target])

    for path, source in markdown.items():
        # Changie copies the header and version files into the root changelog.
        link_path = ROOT / "CHANGELOG.md" if path.parent == ROOT / ".changes" else path
        if crate_locations:
            check_crate_links(link_path, source, include_markdown=False)
        for raw in dict.fromkeys(markdown_links(source)):
            link = ESCAPED.sub(r"\1", raw)
            parsed = urlsplit(link)
            if parsed.scheme or parsed.netloc:
                continue
            relative = unquote(parsed.path)
            target = (link_path.parent / relative).resolve() if relative else link_path
            if target in crate_locations and not can_reference(path, crate_locations[target]):
                continue
            if not target.exists():
                report(path, f"broken link {link!r}")
                continue
            fragment = unquote(parsed.fragment)
            if fragment and target.suffix == ".md":
                if target not in targets:
                    targets[target] = markdown_targets(markdown.get(target, visible_markdown(target.read_text())))
                if fragment not in targets[target]:
                    report(path, f"broken anchor {link!r}")
            elif fragment:
                lines = re.fullmatch(r"L([1-9]\d*)(?:-L([1-9]\d*))?", fragment)
                if not lines or not target.is_file() or not (
                    int(lines[1]) <= int(lines[2] or lines[1]) <= len(target.read_text().splitlines())
                ):
                    report(path, f"broken source anchor {link!r}")

    for path in paths:
        if path == ROOT / "scripts/check-design-basis.py" or not path.is_file():
            continue
        check_top_level = path.name != "check-design-basis.py" and (
            path.suffix in {".md", ".rs", ".sh", ".py", ".yml", ".yaml", ".toml"}
            or path.name == "CODEOWNERS"
        )
        if not check_top_level and not crate_locations:
            continue
        try:
            source = path.read_text()
        except UnicodeDecodeError:
            if check_top_level:
                raise
            continue
        for slug, claim in CITATION.findall(source):
            if not check_top_level and "/" not in slug:
                continue
            if not can_reference(path, slug):
                continue
            if slug not in nodes or (claim and claim not in claims.get(slug, set())):
                report(path, f"unknown citation design-basis:{slug}" + (f"#{claim}" if claim else ""))
        if crate_locations and path not in markdown:
            link_source = RUSTDOC_PREFIX.sub("", source) if path.suffix == ".rs" else source
            check_crate_links(path, visible_markdown(link_source), include_markdown=True)
        if not check_top_level:
            continue
        retained = list(RETAINED_CITATIONS.get(path.relative_to(ROOT).as_posix(), ()))
        for number, line in enumerate(source.splitlines(), 1):
            ids = tuple(int(found) for found in LEGACY_CITATION.findall(line))
            if not ids:
                continue
            match = next(
                (entry for entry in retained if entry[1] == ids and line.lstrip().startswith(entry[0])),
                None,
            )
            if match is None:
                report(path, f"line {number} has a legacy decision citation")
            else:
                retained.remove(match)

    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print(f"design basis: {len(nodes)} nodes and {len(markdown)} Markdown files checked")
    return 0


if __name__ == "__main__":
    sys.exit(main())
