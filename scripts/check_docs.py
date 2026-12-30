#!/usr/bin/env python3
"""Keep documentation references in step with the repository.

Checks every tracked Markdown file, and the identifiers cited by Rust sources:

- relative links and their heading anchors resolve;
- backticked repository paths exist;
- cited `ADR-NNNN` are named in the decisions, and `<PREFIX>-INV-NNN` in the rules;
- identifiers in backticks in the rules exist in the sources, outside comments.

A path in the repository this workspace was split from is written
`pertylizer@<commit>:<path>` and is not checked. A name that no longer exists is
written without backticks. Fenced blocks and struck-out
text are skipped, and so are paths in the font's README, which names files in
the repository the font is built from. Exits 1 on a violation.
"""

import collections
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SPECS = "docs/specs/"
DECISIONS = "docs/decisions/README.md"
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
DEFINITION = re.compile(r"^- \*\*([A-Z]+-INV-\d{3})\b", re.M)
ADR = re.compile(r"\bADR-(\d{4}(?:/\d{4})*)\b")
IDENTIFIER = re.compile(r"(?:\w+(?:::|/))*[a-z][a-z0-9]*(?:_[a-z0-9]+)+(?:\(\))?|(?:\w+::)*[A-Z][a-z0-9]+[A-Z]\w*(?:::\w+)*")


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


def check(root):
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
    if DECISIONS not in docs:
        return [f"{DECISIONS} is missing"]
    decided = {number for match in ADR.finditer(prose[DECISIONS]) for number in match[1].split("/")}

    for name, text in prose.items():
        folder = pathlib.PurePosixPath(name).parent
        for match in LINK.finditer(CODE.sub(lambda code: " " * len(code[0]), text)):
            target = (match[1] or match[2]).strip("<>")
            if SCHEME.match(target):
                continue
            path, _, anchor = target.partition("#")
            resolved = (root / folder / path if path else root / name).resolve()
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
            if path and not name.startswith(OTHER_REPOSITORY):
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
            if invariant not in defined:
                report(name, offset, f"{invariant} is not defined in any rule")
        for match in ADR.finditer(text):
            for number in match[1].split("/"):
                if number not in decided:
                    report(name, match.start(), f"ADR-{number} is not in the decisions")
    return list(dict.fromkeys(problems))


if __name__ == "__main__":
    found = check(ROOT)
    for problem in found:
        print(problem, file=sys.stderr)
    if found:
        sys.exit(f"documentation: {len(found)} problem(s)")
