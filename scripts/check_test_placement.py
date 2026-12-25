#!/usr/bin/env python3
"""Require unit tests in their own files, never inside production source.

A `#[test]` function in the packages listed in `PACKAGES` must live in a file
that is compiled for tests only: one declared as `#[cfg(test)] mod name;` (or
`#[cfg(all(test, ...))]`), or a module below such a file. Doctests and
`#[cfg(test)]` helpers without tests are not affected. Add a package once its
tests have moved. `#[path]` attributes are not followed.

Uses `ast-grep`, so comments, doctests and string literals never match. Runs
its self-test first. Exits 1 on a violation and 2 when the check cannot run.
"""

import json
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
PACKAGES = ("core", "engine", "files", "project", "render", "script", "studio")

RULES = r"""
id: test-function
language: rust
rule:
  kind: attribute_item
  regex: '^#\[\s*(\w+\s*::\s*)*test\b'
---
id: module
language: rust
rule:
  kind: mod_item
---
id: test-only-module
language: rust
rule:
  kind: mod_item
  follows:
    kind: attribute_item
    regex: '^#\[\s*cfg\(\s*(test\s*\)|all\(\s*test\b)'
    stopBy:
      not:
        any:
          - kind: attribute_item
          - kind: line_comment
          - kind: block_comment
"""


def scan(paths):
    """Every rule match under `paths`, grouped by file and rule."""
    run = subprocess.run(
        ["ast-grep", "scan", "--inline-rules", RULES, "--json=compact", *map(str, paths)],
        capture_output=True,
        text=True,
    )
    if run.returncode > 1 or run.stderr.strip():
        sys.exit(f"test-placement ERROR: ast-grep failed: {run.stderr.strip()}")
    files = {}
    for item in json.loads(run.stdout or "[]"):
        offsets = item["range"]["byteOffset"]
        match = (offsets["start"], offsets["end"], item["range"]["start"]["line"] + 1, item["text"])
        rules = files.setdefault(pathlib.Path(item["file"]), {})
        rules.setdefault(item["ruleId"], []).append(match)
    return files


def module_name(text):
    return re.search(r"\bmod\s+(?:r#)?(\w+)", text)[1]


def declarations(path, rules):
    """Each file that `path` declares as `mod name;`, and whether only for tests."""
    is_root = path.name in ("lib.rs", "main.rs", "mod.rs") or path.parent.name == "bin"
    base = path.parent if is_root else path.with_suffix("")
    gated = {match[0] for match in rules.get("test-only-module", [])}
    for start, end, _, text in rules.get("module", []):
        if not text.rstrip().endswith(";"):
            continue
        # An enclosing inline module adds its name to the file's path and its gate.
        outer = sorted(m for m in rules["module"] if m[0] < start and end < m[1])
        folder = base.joinpath(*(module_name(m[3]) for m in outer))
        name = module_name(text)
        test_only = start in gated or any(m[0] in gated for m in outer)
        yield folder / f"{name}.rs", test_only
        yield folder / name / "mod.rs", test_only


def violations(paths):
    files = scan(paths)
    declared = {path: list(declarations(path, rules)) for path, rules in files.items()}
    test_only = set()
    pending = [target for targets in declared.values() for target, gated in targets if gated]
    while pending:
        path = pending.pop()
        if path not in test_only:
            test_only.add(path)
            pending.extend(target for target, _ in declared.get(path, []))
    # A file that production code also declares is not test-only.
    pending = [path for path in files if path not in test_only]
    while pending:
        for target, gated in declared.get(pending.pop(), []):
            if not gated and target in test_only:
                test_only.remove(target)
                pending.append(target)
    return [
        (path, line)
        for path, rules in sorted(files.items())
        if path not in test_only
        for _, _, line, _ in rules.get("test-function", [])
    ]


TEST = "#[test]\nfn works() {}\n"

# Each case is a source tree and the files expected to be reported.
CASES = {
    "inline module": ({"a.rs": f"#[cfg(test)]\nmod tests {{\n{TEST}}}\n"}, ["a.rs"]),
    "inline module with a combined cfg": (
        {"a.rs": f"#[cfg(all(test, unix))]\nmod tests {{\n{TEST}}}\n"},
        ["a.rs"],
    ),
    "nested inline module": (
        {"a.rs": f"mod png {{\n#[cfg(test)]\nmod tests {{\n{TEST}}}\n}}\n"},
        ["a.rs"],
    ),
    "function outside a module": ({"a.rs": TEST}, ["a.rs"]),
    "qualified test attribute": ({"a.rs": "#[tokio::test]\nasync fn works() {}\n"}, ["a.rs"]),
    "file also compiled outside tests": (
        {"a.rs": '#[cfg(any(test, feature = "x"))]\nmod tests;\n', "a/tests.rs": TEST},
        ["a/tests.rs"],
    ),
    "file compiled only outside tests": (
        {"a.rs": "#[cfg(not(test))]\nmod tests;\n", "a/tests.rs": TEST},
        ["a/tests.rs"],
    ),
    "file declared for both tests and production": (
        {
            "a.rs": "#[cfg(test)]\nmod tests;\n#[cfg(not(test))]\nmod tests;\n",
            "a/tests.rs": f"mod more;\n{TEST}",
            "a/tests/more.rs": TEST,
        },
        ["a/tests/more.rs", "a/tests.rs"],
    ),
    "comments between the attribute and the module": (
        {
            "a.rs": "#[cfg(test)]\n// Why.\n/* More. */\nmod tests;\n",
            "a/tests.rs": TEST,
        },
        [],
    ),
    "file inside an inline test module": (
        {"a.rs": "#[cfg(test)]\nmod tests {\nmod more;\n}\n", "a/tests/more.rs": TEST},
        [],
    ),
    "own files": (
        {
            "lib.rs": "#[cfg(test)]\nmod tests;\nmod a;\n",
            "tests.rs": f"mod more;\n{TEST}",
            "tests/more.rs": TEST,
            "a.rs": "#[cfg(all(test, unix))]\n#[allow(dead_code)]\nmod rich_tests;\n"
            "mod png {\n#[cfg(test)]\nmod tests;\n}\n",
            "a/rich_tests.rs": TEST,
            "a/png/tests.rs": TEST,
        },
        [],
    ),
    "helpers, doctests and strings": (
        {
            "a.rs": "#[cfg(test)]\nmod faults {\npub fn fail() {}\n}\n"
            '/// ```\n/// #[test]\n/// fn works() {}\n/// ```\npub const A: &str = "#[test]";\n'
        },
        [],
    ),
}


def self_test():
    with tempfile.TemporaryDirectory() as directory:
        for number, (name, (sources, expected)) in enumerate(CASES.items()):
            root = pathlib.Path(directory, str(number))
            for file, source in sources.items():
                path = root / file
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source, encoding="utf-8")
            found = [path.relative_to(root).as_posix() for path, _ in violations([root])]
            if found != expected:
                print(f"test-placement SELF-TEST FAIL [{name}]: {found}", file=sys.stderr)
                sys.exit(2)


def main():
    self_test()
    sources = [ROOT / "crates" / package / "src" for package in PACKAGES]
    if missing := [path for path in sources if not path.is_dir()]:
        sys.exit(f"test-placement ERROR: missing source directories: {missing}")
    found = violations(sources)
    for path, line in found:
        print(
            f"test-placement FAIL: {path.relative_to(ROOT)}:{line}: "
            "move this test to its own file (`#[cfg(test)] mod tests;`)",
            file=sys.stderr,
        )
    if found:
        sys.exit(1)
    print("test-placement: every unit test has its own file")


if __name__ == "__main__":
    main()
