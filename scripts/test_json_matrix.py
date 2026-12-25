"""Check the Quality workflow selector without running the Cargo matrix."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from scripts import json_matrix as matrix


class MatrixSelection(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.git("init", "-q")
        self.pin("a" * 40)
        self.commit()

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.root, check=True)

    def commit(self):
        self.git("add", ".")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.org",
                 "commit", "-qm", "Fixture")

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def pin(self, rev, extra="", version="0.3.183"):
        url = matrix.URL.decode()
        self.write(matrix.MANIFEST, "".join(
            f'{key} = {{ git = "{url}", rev = "{rev}" }}\n'
            for key in ["pert-ui", "pert-ui-extras", "pert-ui-noto"]
        ) + extra)
        self.write("Cargo.lock", f'[[package]]\nname = "pert-ui"\nversion = "{version}"\n'
                   f'source = "git+{url}?rev={rev}#{rev}"\n')

    def check(self, expected, base="HEAD^1"):
        result = subprocess.run(
            [sys.executable, "-B", str(Path(matrix.__file__).resolve()), base],
            cwd=self.root, capture_output=True, text=True, check=True,
        )
        self.assertEqual(result.stdout.strip(), f"json_matrix={expected}")

    def test_ui_and_matching_revision(self):
        self.pin("b" * 40)
        self.write(matrix.STUDIO + "src/app.rs", "// UI")
        self.commit()
        self.check("false")
        self.check("true", "missing-base")

    def test_crate_instructions_only(self):
        for agent in ("CLAUDE", "AGENTS", "GEMINI"):
            self.write(f"crates/project/{agent}.md", "Instructions")
        self.commit()
        self.check("false")
        self.write("crates/project/tests/fixtures/AGENTS.md", "Fixture")
        self.commit()
        self.check("true", "HEAD~2")

    def test_empty_diff(self):
        self.check("false", "HEAD")

    def test_mismatched_pins(self):
        for other in ("a", "c"):
            with self.subTest(other=other):
                self.pin("b" * 40)
                path = self.root / matrix.MANIFEST
                self.write(matrix.MANIFEST, path.read_text().replace("b" * 40, other * 40, 1))
                self.commit()
                self.check("true", "HEAD~2" if other == "c" else "HEAD^1")

    def test_noto_pin_must_move_with_the_facade(self):
        self.pin("b" * 40)
        lines = (self.root / matrix.MANIFEST).read_text().splitlines(keepends=True)
        lines[-1] = lines[-1].replace("b" * 40, "a" * 40)
        self.write(matrix.MANIFEST, "".join(lines))
        self.commit()
        self.check("true")

    def test_adding_the_noto_pack_keeps_the_matrix(self):
        lines = (self.root / matrix.MANIFEST).read_text().splitlines(keepends=True)
        self.write(matrix.MANIFEST, "".join(lines[:-1]))
        self.commit()
        self.pin("b" * 40)
        self.commit()
        self.check("true")

    def test_version_change(self):
        self.pin("b" * 40, version="0.3.184")
        self.commit()
        self.check("true")

    def test_lockfile_only(self):
        self.write("Cargo.lock", 'name = "serde_json"')
        self.commit()
        self.check("true")

    def test_deleted_manifest(self):
        self.pin("b" * 40)
        (self.root / matrix.MANIFEST).unlink()
        self.commit()
        self.check("true")

    def test_feature_change_with_pin(self):
        self.pin("b" * 40, 'serde_json = { features = ["preserve_order"] }\n')
        self.commit()
        self.check("true")

    def test_mixed_push_includes_earlier_change(self):
        self.write("crates/project/src/tuning.rs", "// decoder")
        self.commit()
        self.write("docs/workflow/gates.md", "Instructions")
        self.commit()
        self.check("false")
        self.check("true", "HEAD~2")

    def test_unrelated_lockfile_change_with_pin(self):
        self.pin("b" * 40)
        self.write("Cargo.lock", 'name = "serde_json"\n')
        self.commit()
        self.check("true")
