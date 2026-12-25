"""Recognize diffs outside the JSON matrix consumers in Quality CI."""

import re
import subprocess
import sys

STUDIO = "crates/studio/"
MANIFEST = "Cargo.toml"
URL = b"https://github.com/pertyjons/pert-ui.git"
PIN = re.compile(
    rb'^(pert-ui(?:-extras|-noto)? = \{ git = "' + re.escape(URL) + rb'", rev = ")([0-9a-f]{40})"',
    re.MULTILINE,
)


def revision_only(old, new):
    """Allow only the same pert-ui revision substitution in both files."""
    pins = PIN.findall(new[MANIFEST])
    if len(pins) != 3 or len({rev for _, rev in pins}) != 1:
        return False
    revision = pins[0][1]
    expected, count = PIN.subn(lambda m: m[1] + revision + b'"', old[MANIFEST])
    if count != len(pins) or expected != new[MANIFEST]:
        return False
    source = b"git+" + URL + b"?rev="
    expected = old["Cargo.lock"]
    previous = {value for _, value in PIN.findall(old[MANIFEST])}
    if len(previous) != 1 or revision in previous:
        return False
    prior = previous.pop()
    expected = expected.replace(
        source + prior + b"#" + prior, source + revision + b"#" + revision
    )
    return expected == new["Cargo.lock"]


def can_skip(base):
    def git(*args):
        return subprocess.check_output(["git", *args])

    paths = git("diff", "--no-renames", "--name-only", "-z", base, "HEAD", "--")
    if not paths:
        return True
    remaining = set()
    for raw in paths.rstrip(b"\0").split(b"\0"):
        path = raw.decode("utf-8", "surrogateescape")
        if path.startswith((
            STUDIO + "src/", STUDIO + "tests/", STUDIO + "visual/",
            "crates/render/src/",
        )):
            continue
        if re.fullmatch(r"crates/[^/]+/(AGENTS|CLAUDE|GEMINI)\.md", path):
            continue
        if path in {"CLAUDE.md", "AGENTS.md", "GEMINI.md", "README.md"}:
            continue
        if path.startswith((STUDIO, "docs/workflow/", "plans/")) and path.endswith(".md"):
            continue
        remaining.add(path)
    if not remaining:
        return True
    if remaining != {MANIFEST, "Cargo.lock"}:
        return False

    def files(rev):
        return {path: git("show", f"{rev}:{path}") for path in remaining}

    return revision_only(files(base), files("HEAD"))


if __name__ == "__main__":
    try:
        skip = can_skip(sys.argv[1])
    except subprocess.CalledProcessError:
        skip = False
    print("json_matrix=" + ("false" if skip else "true"))
