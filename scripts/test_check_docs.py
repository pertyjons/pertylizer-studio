"""Check that the documentation checker reports each kind of drift."""

import subprocess
import tempfile
import unittest
from pathlib import Path

from scripts.check_docs import check, cited, slug

SPEC = """# SPEC
1. **DEMO-INV-001** — Holds.

## Conformance tests

| DEMO-INV-001 | `a_real_test_name` |
"""
INDEX = """Next free identifier: `ADR-0002`.

| ADR-0001 | Topic | Accepted | 1 | [ADR](ADR-0001-topic.md) | Note |
"""
RECORD = "| Status | Accepted |\n\nHistorical `crates/gone`.\n"


class Drift(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
        self.write("docs/specs/spec-demo.md", SPEC)
        self.write("docs/decisions/INDEX.md", INDEX)
        self.write("docs/decisions/ADR-0001-topic.md", RECORD)
        self.write("crates/demo/src/lib.rs", "// DEMO-INV-001, ADR-0001\nfn a_real_test_name() {}\n")

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def expect(self, *fragments):
        found = check(self.root)
        self.assertEqual(len(found), len(fragments), found)
        for problem, fragment in zip(found, fragments):
            self.assertIn(fragment, problem)

    def test_a_line_past_the_end_of_a_file(self):
        self.write("docs/note.md", "`crates/demo/src/lib.rs:2` and `crates/demo/src/lib.rs:1-3` `crates/demo/src/lib.rs:0` `crates/demo/src/lib.rs:9-2` `crates/demo/src:9`\n")
        self.write("docs/decisions/ADR-0001-topic.md", RECORD + "`crates/demo/src/lib.rs:99`\n")
        self.expect("line does not exist: crates/demo/src/lib.rs:1-3", "lib.rs:0", "lib.rs:9-2", "crates/demo/src:9")

    def test_agreeing_documents_pass(self):
        self.expect()

    def test_missing_link_heading_and_path(self):
        self.write("docs/a.md", "# A b\n\n[x](gone.md) [y](#a-b) [z](#a-c) `crates/gone/src`\n")
        self.expect("missing gone.md", "missing heading #a-c", "does not exist: crates/gone/src")

    def test_paths_in_the_former_repository_and_fences_are_skipped(self):
        self.write("docs/a.md", "`pertylizer@3363410e:crates/gone`\n\n```\n[x](gone.md) `crates/gone`\n```\n")
        self.expect()

    def test_unknown_identifiers(self):
        self.write("crates/demo/src/lib.rs", "// DEMO-INV-009 ADR-0009\nfn a_real_test_name() {}\n")
        self.expect("DEMO-INV-009", "ADR-0009")

    def test_missing_test_name(self):
        self.write("crates/demo/src/lib.rs", "")
        self.expect("named a_real_test_name")
        self.write("crates/demo/src/lib.rs", "// a_real_test_name\n")
        self.expect("named a_real_test_name")

    def test_missing_module_in_a_qualified_name(self):
        self.write("docs/specs/spec-demo.md", SPEC.replace("`a_real", "`gone_module::a_real"))
        self.expect("named gone_module::a_real_test_name")

    def test_reference_style_link(self):
        self.write("docs/a.md", "[text][label]\n\n[label]: ../crates/gone.rs\n")
        self.expect("docs/a.md:3: link to missing ../crates/gone.rs")

    def test_struck_out_names_are_skipped(self):
        self.write("docs/specs/spec-demo.md", SPEC + "\n~~`a_removed_field`~~ is withdrawn.\n")
        self.expect()

    def test_misspelled_prefix_in_a_record(self):
        self.write("docs/decisions/ADR-0001-topic.md", RECORD + "DEMOO-INV-001, LOWER-INV-001\n")
        self.expect("DEMOO-INV-001")

    def test_missing_conformance_row(self):
        self.write("docs/specs/spec-demo.md", SPEC.replace("\n## C", "2. **DEMO-INV-002** — Also holds.\n\n## C"))
        self.expect("DEMO-INV-002 has no conformance row")

    def test_index_disagreement(self):
        self.write("docs/decisions/ADR-0001-topic.md", RECORD.replace("Accepted", "Deferred"))
        self.expect("index row, which says Accepted")

    def test_identity_and_link_disagreement(self):
        self.write("docs/decisions/ADR-0001-topic.md", "| ID | ADR-0002 |\n" + RECORD)
        self.write("docs/decisions/INDEX.md", INDEX.replace("[ADR](ADR-0001-topic.md)", "ADR-0001-topic.md"))
        self.expect("ADR-0002 is not in", "ID differs", "row does not link")

    def test_conformance_row_outside_its_section_or_in_a_fence(self):
        row = "| DEMO-INV-001 | `a_real_test_name` |"
        self.write("docs/specs/spec-demo.md", SPEC.replace("Conformance tests", "Terms"))
        self.expect("no conformance row")
        self.write("docs/specs/spec-demo.md", SPEC.replace(row, f"```\n{row}\n```"))
        self.expect("no conformance row")

    def test_record_without_a_row(self):
        self.write("docs/decisions/ADR-0003-new.md", RECORD)
        self.expect("ADR-0003 has no row")

    def test_link_forms(self):
        self.write("docs/a.md", "`[a](gone.md)` [b](<a.md>) [c](HTTPS://x.y) [d](gone.md \"T\") [e](/etc/passwd)\n")
        self.expect("missing gone.md", "missing /etc/passwd")

    def test_nested_and_indented_fences(self):
        self.write("docs/a.md", "````md\n```\n[x](gone.md)\n```\n````\n1. A\n   ```\n   [y](gone.md)\n   ```\n`~~` [z](gone.md) `~~`\n")
        self.expect("docs/a.md:10: link to missing gone.md")

    def test_subsections_and_formatted_conformance_rows(self):
        self.write("docs/specs/spec-demo.md", SPEC.replace("| DEMO-INV-001 |", "### Part\n\n| `DEMO-INV-001` |"))
        self.expect()

    def test_duplicate_rows_lists_and_missing_index(self):
        self.write("crates/demo/src/lib.rs", "// ADR-0001/0007\nfn a_real_test_name() {}\n")
        self.write("docs/decisions/INDEX.md", INDEX + INDEX.splitlines()[-1] + "\n")
        self.expect("two rows", "ADR-0007")
        (self.root / "docs/decisions/INDEX.md").unlink()
        self.expect("INDEX.md is missing")

    def test_ranges_and_lists(self):
        def numbers(text):
            return [found for found, _ in cited(text)]

        self.assertEqual(numbers("A-INV-002–004,019"), [f"A-INV-{n:03}" for n in (2, 3, 4, 19)])
        self.assertEqual(numbers("A-INV-001..003"), [f"A-INV-{n:03}" for n in (1, 2, 3)])
        self.assertEqual(numbers("A-INV-009/010/012 and B-INV-001, 003"),
                         ["A-INV-009", "A-INV-010", "A-INV-012", "B-INV-001", "B-INV-003"])
        self.assertEqual(numbers("A-INV-001, B-INV-002"), ["A-INV-001", "B-INV-002"])
        self.assertEqual(numbers("A-INV-009..001, A-INV-0019"), ["A-INV-009", "A-INV-001", "A-INV-0019"])
        self.assertEqual(numbers("A-INV-1234"), ["A-INV-1234"])
        self.assertEqual(numbers("A-INV-001 to A-INV-002"), ["A-INV-001", "A-INV-002"])

    def test_heading_anchors(self):
        self.assertEqual(slug("`a_b` — *The* [link](x.md), v1.0"), "a_b--the-link-v10")


if __name__ == "__main__":
    unittest.main()
