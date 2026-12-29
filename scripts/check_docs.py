#!/usr/bin/env python3
"""Keep documentation references in step with the repository.

Checks every tracked Markdown file, and the identifiers cited by Rust sources:

- relative links and their heading anchors resolve;
- backticked repository paths exist, except in decision records, whose
  reasoning is historical and names files as they were;
- cited `ADR-NNNN` and `<PREFIX>-INV-NNN` identifiers are registered, and every
  decision record agrees with its row in the index;
- every invariant has a row under a conformance heading of its specification;
- identifiers in backticks in a specification exist in the sources, outside
  comments.

A path in the repository this workspace was split from is written
`pertylizer@<commit>:<path>` and is not checked. A name that no longer exists is
written without backticks. Fenced blocks and struck-out
text are skipped, and so are paths in the font's README, which names files in
the repository the font is built from. `--inventory` prints each
invariant with the source files that cite it. Exits 1 on a violation.
"""

import collections
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SPECS = "docs/specs/"
RECORDS = "docs/decisions/ADR-"
INDEX = "docs/decisions/INDEX.md"
FORMER_PREFIXES = {"LOWER"}  # Named in decision records. Its specification stayed in the former repository.
OTHER_REPOSITORY = ("crates/studio/assets/pertylizer-font/",)

SKIPPED = re.compile(r"^ *(`{3,}|~{3,}).*?^ *\1[`~]* *$|(?<!`)~~[^~\n]+?~~(?!`)", re.M | re.S)
COMMENT = re.compile(r"(?:^|(?<=\s))//[^\n]*", re.M)
LINK = re.compile(r"\]\(\s*(<[^>\n]*>|[^()\s]+(?:\([^()\s]*\)[^()\s]*)*)(?:\s+[\"'][^\n]*?[\"'])?\s*\)|^ *\[[^\]\n]+\]:\s+(\S+)", re.M)
SCHEME = re.compile(r"[a-z][a-z0-9+.-]*:", re.I)
CODE = re.compile(r"`([^`\n]+)`")
PATH = re.compile(r"(?:crates|scripts|docs|plans|assets|fixtures|\.github)/[\w./-]+")
HEADING = re.compile(r"^#{1,6} +(.+?) *#*$", re.M)
SPAN = r"\d{3,}(?:(?:–|\.\.=?)(?:[A-Z]+-INV-)?\d{3,})?"
INVARIANT = re.compile(rf"\b([A-Z]+)-INV-({SPAN}(?:(?:, ?|/){SPAN})*)")
DEFINITION = re.compile(r"^(?:\d+\. \*\*|#{2,4} )([A-Z]+-INV-\d{3})\b", re.M)
CONFORMANCE = re.compile(r"^(#{2,4}) [^\n]*conformance[^\n]*\n(.*?)(?=^#{1,2} |^\1 |\Z)", re.M | re.S | re.I)
ADR = re.compile(r"\bADR-(\d{4}(?:/\d{4})*)\b")
ROW = re.compile(r"^\| (ADR-\d{4}) *\|[^|]*\| *(\w+)[^|]*\|[^|]*\| *([^|]*?) *\|", re.M)
FIELD = r"^\| *{} *\| *([\w-]+)"
IDENTIFIER = re.compile(r"(?:\w+(?:::|/))*[a-z][a-z0-9]*(?:_[a-z0-9]+)+(?:\(\))?")


def tracked(root, pattern):
    """Tracked and new files matching `pattern`, without symlinks."""
    listed = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", pattern],
        cwd=root, capture_output=True, text=True, check=True,
    ).stdout.split("\0")
    return [name for name in sorted(set(listed)) if name and (root / name).is_file() and not (root / name).is_symlink()]


def slug(heading):
    """The anchor GitHub gives a heading."""
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", heading).replace("`", "")
    text = re.sub(r"[*]|(?<!\w)_|_(?!\w)", "", text).strip().lower()
    return re.sub(r"[^\w\- ]", "", text).replace(" ", "-")


def anchors(text):
    seen = collections.Counter()
    found = set(re.findall(r"<a (?:id|name)=\"([^\"]+)\"", text))
    for heading in HEADING.findall(blank(text)):
        base = slug(heading)
        found.add(f"{base}-{seen[base]}" if seen[base] else base)
        seen[base] += 1
    return found


def blank(text):
    """`text` without skipped parts, with every remaining offset unchanged."""
    return SKIPPED.sub(lambda part: re.sub(r"[^\n]", " ", part[0]), text)


def cited(text):
    """Every invariant named in `text` with its offset, ranges and lists expanded."""
    for match in INVARIANT.finditer(text):
        prefix = match[1]
        for span in re.split(r", ?|/", match[2]):
            first, last = (re.findall(r"\d+", span) * 2)[:2]
            if len(first) == len(last) == 3 and first <= last:
                numbers = [f"{number:03}" for number in range(int(first), int(last) + 1)]
            else:  # Name both ends of a malformed span, so that it is reported.
                numbers = dict.fromkeys((first, last))
            for number in numbers:
                yield f"{prefix}-INV-{number}", match.start()


def check(root, inventory=False):
    docs = {name: (root / name).read_text(encoding="utf-8") for name in tracked(root, "*.md")}
    rust = {name: (root / name).read_text(encoding="utf-8") for name in tracked(root, "*.rs")}
    prose = {name: blank(text) for name, text in docs.items()}
    words = {pathlib.PurePath(name).stem for name in rust}
    words.update(part for name in rust for part in pathlib.PurePath(name).parts)
    for text in rust.values():
        words.update(re.findall(r"\w+", COMMENT.sub("", text)))
    for pattern in ("*.toml", "*.csv", "*.py", "*.sh", "*.yml"):
        for name in tracked(root, pattern):
            if name.endswith("test_check_docs.py"):
                continue
            words.update(re.findall(r"\w+", (root / name).read_text(encoding="utf-8")))

    problems = []

    def report(name, offset, message):
        text = docs.get(name) or rust.get(name) or ""
        line = text.count("\n", 0, offset) + 1
        problems.append(f"{name}:{line}: {message}")

    known_anchors = {}
    defined = {}
    for name, text in prose.items():
        if name.startswith(SPECS):
            for match in DEFINITION.finditer(text):
                if match[1] in defined:
                    report(name, match.start(), f"{match[1]} is also defined in {defined[match[1]][0]}")
                defined[match[1]] = (name, match.start())
    if INDEX not in docs:
        return [f"{INDEX} is missing"]
    rows = {}
    for match in ROW.finditer(prose[INDEX]):
        if match[1] in rows:
            report(INDEX, match.start(), f"{match[1]} has two rows")
        rows[match[1]] = match

    for name, text in prose.items():
        folder = pathlib.PurePosixPath(name).parent
        for match in LINK.finditer(CODE.sub(lambda code: " " * len(code[0]), text)):
            target = (match[1] or match[2]).strip("<>")
            if SCHEME.match(target):
                continue
            path, _, anchor = target.partition("#")
            resolved = (root / folder / path).resolve() if path else root / name
            if not resolved.exists() or not resolved.is_relative_to(root.resolve()):
                report(name, match.start(), f"link to missing {target}")
            elif anchor and resolved.suffix == ".md" and resolved.is_file():
                if resolved not in known_anchors:
                    known_anchors[resolved] = anchors(resolved.read_text(encoding="utf-8"))
                if anchor not in known_anchors[resolved]:
                    report(name, match.start(), f"link to missing heading {target}")
        for match in CODE.finditer(text):
            code = match[1]
            path = PATH.fullmatch(re.sub(r":\d+(-\d+)?$", "", code))
            if path and not name.startswith((RECORDS, *OTHER_REPOSITORY)):
                file = root / path[0]
                lines = re.search(r":(\d+)(?:-(\d+))?$", code)
                if not file.exists():
                    report(name, match.start(), f"path does not exist: {code}")
                elif lines and not file.is_file():
                    report(name, match.start(), f"line does not exist: {code}")
                elif lines:
                    first, last = int(lines[1]), int(lines[2] or lines[1])
                    if not 1 <= first <= last <= len(file.read_bytes().splitlines()):
                        report(name, match.start(), f"line does not exist: {code}")
            if name.startswith(SPECS) and IDENTIFIER.fullmatch(code):
                if not words.issuperset(re.findall(r"\w+", code)):
                    report(name, match.start(), f"nothing in the sources is named {code}")

    for name, text in {**prose, **rust}.items():
        for invariant, offset in cited(text):
            former = name.startswith(RECORDS) and invariant.split("-")[0] in FORMER_PREFIXES
            if invariant not in defined and not former:
                report(name, offset, f"{invariant} is not defined in any specification")
        for match in ADR.finditer(text):
            line = text[text.rfind("\n", 0, match.start()) + 1 : match.start()]
            free = name == INDEX and "Next free identifier" in line
            for number in match[1].split("/"):
                if f"ADR-{number}" not in rows and not free:
                    report(name, match.start(), f"ADR-{number} is not in the decision index")

    for name, text in prose.items():
        if name.startswith(RECORDS):
            file = pathlib.PurePath(name).name
            number = file[:8]
            if number not in rows:
                report(name, 0, f"{number} has no row in the decision index")
                continue
            row = rows[number]
            for field, expected in (("Status", row[2]), ("ID", number)):
                value = re.search(FIELD.format(field), text, re.M)
                if (field == "Status" and not value) or (value and value[1] != expected):
                    offset = value.start() if value else 0
                    report(name, offset, f"{field} differs from the index row, which says {expected}")
            if f"]({file})" not in row[3]:
                report(INDEX, row.start(), f"row does not link {name}")

    conformance = set()
    for name, text in prose.items():
        if name.startswith(SPECS):
            for _, section in CONFORMANCE.findall(text):
                for row in re.findall(r"^\| *[*`]*([A-Z]+-INV-\d{3}[^|]*)\|", section, re.M):
                    conformance.update(found for found, _ in cited(row) if defined.get(found, ("",))[0] == name)
    for invariant in sorted(defined.keys() - conformance):
        report(*defined[invariant], f"{invariant} has no conformance row")

    if inventory:
        sources = collections.defaultdict(list)
        for name, text in rust.items():
            for invariant in sorted({found for found, _ in cited(text)}):
                sources[invariant].append(name)
        for invariant in sorted(defined):
            print(f"{invariant}: {', '.join(sources[invariant]) or '-'}")
    return list(dict.fromkeys(problems))


if __name__ == "__main__":
    found = check(ROOT, inventory="--inventory" in sys.argv[1:])
    for problem in found:
        print(problem, file=sys.stderr)
    if found:
        sys.exit(f"documentation: {len(found)} problem(s)")
