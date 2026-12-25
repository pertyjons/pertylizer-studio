"""Exercise the local review page with independent and combined failures."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import check_ui as ui


class Review(unittest.TestCase):
    def test_failed_build_with_no_artifacts(self):
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            (run / "capture.log").write_text("compile error", encoding="utf-8")
            self.assertTrue(ui.report(run, 101))
            html = (run / "index.html").read_text(encoding="utf-8")
            self.assertIn("Checks failed", html)
            self.assertIn('href="capture.log"', html)
            self.assertIn("Incomplete layout matrix", html)

    def test_reports_failed_tests_and_differences_together(self):
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            (run / "capture.log").write_text("test sample ... FAILED\n", encoding="utf-8")
            gallery = run / "studio-gallery-test"
            gallery.mkdir()
            (gallery / "gallery.json").write_text('{"cards":[]}', encoding="utf-8")
            (run / "diff-card.png").touch()
            (run / "layout-broken.json").write_text("{", encoding="utf-8")
            with patch.object(ui.visual, "check", return_value=["card.png: <changed>"]):
                errors = ui.report(run, 1)
            self.assertIn("sample", errors)
            html = (run / "index.html").read_text(encoding="utf-8")
            self.assertIn("&lt;changed&gt;", html)
            self.assertIn('href="diff-card.png"', html)

    def test_duplicate_layout_cannot_replace_missing_scene(self):
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            (run / "capture.log").touch()
            rows = [{"scene": "lab-900-100-dark"}] * 12
            (run / "layout-test.json").write_text(json.dumps(rows), encoding="utf-8")
            self.assertIn("Incomplete layout matrix", ui.report(run, 0))

    def test_partial_or_changed_frequency_preserves_the_review(self):
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            (run / "capture.log").write_text("test modal ... FAILED\n", encoding="utf-8")
            evidence = run / "evidence"
            evidence.mkdir()
            for fields, message in [
                ({"error": "could not read frequency"}, "observed unavailable"),
                ({"actual_hz": 512.5}, "observed 512.5 Hz"),
            ]:
                report = {"blocked": "Blocked by command palette", **fields}
                (evidence / "report.json").write_text(json.dumps(report), encoding="utf-8")
                errors = ui.report(run, 101)
                self.assertIn(f"Blocked edit expected 440 Hz, {message}", errors)
                html = (run / "index.html").read_text(encoding="utf-8")
                self.assertIn("FAILED · modal", html)
                self.assertIn('href="evidence/report.json"', html)
                self.assertIn(f"Expected 440 Hz · {message}", html)
                if "error" in fields:
                    self.assertIn(fields["error"], html)


class ReplayReview(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.directory = Path(folder.name)
        for case in ("gestures", "palette", "leave"):
            for attempt in (1, 2):
                directory = self.directory / f"replay-{case}-{attempt}"
                directory.mkdir()
                data = {"case": case, "attempt": attempt, "steps": [{"action": "Drag"}],
                        "planned": ["Drag"], "stop": None, "expected_stop": None, "hz": 500}
                if case != "gestures":
                    reason = "Step 1 Drag: <blocked>"
                    data.update(stop=reason, expected_stop=reason, hz=512.5,
                                recovery=[{"action": "SetFrequency"}])
                    data["planned"].append("SetFrequency")
                    data["steps"][0]["stop"] = "<blocked>"
                    (directory / "stop.png").touch()
                (directory / f"{case}-{attempt}.json").write_text(json.dumps(data), encoding="utf-8")

    def test_links_and_escaped_stop(self):
        errors = []
        page = ui.replay_review(self.directory, errors)
        self.assertEqual(errors, [])
        self.assertIn("Drag: &lt;blocked&gt; · Recovered at 512.5 Hz", page)
        self.assertIn('href="replay-leave-2/stop.png"', page)

    def test_missing_image_divergent_values_and_continued_input_fail(self):
        (self.directory / "replay-palette-1/stop.png").unlink()
        for case in ("gestures", "leave"):
            path = self.directory / f"replay-{case}-2/{case}-2.json"
            data = json.loads(path.read_text(encoding="utf-8"))
            if case == "gestures":
                data["hz"] = 480
            else:
                data["steps"].extend(data["recovery"])
            path.write_text(json.dumps(data), encoding="utf-8")
        errors = []
        ui.replay_review(self.directory, errors)
        self.assertEqual(len(errors), 3)
        self.assertIn("gestures: different values on fresh runs", errors)
        self.assertIn("palette-1.json: Missing interruption or recovery evidence", errors)
        self.assertIn("leave-2.json: Unexpected replay sequence", errors)


class ParameterCoverage(unittest.TestCase):
    def setUp(self):
        self.native = {"variant": "oscillator", "path": "/frequency"}
        self.script = {"variant": "script", "path": "/parameters/2",
                       "native_minimum": 1, "native_maximum": 1}
        self.inventory = {"native": [{"descriptor": self.native}], "script_fixture": [self.script]}
        self.fields = [
            {**self.native, "label": "<Frequency>", "result": {"initial": 440, "checks": [
                {"side": "card", "native": 500}, {"side": "tree", "native": 400}]}},
            {**self.script, "result": {"initial": 1, "checks": [
                {"side": "tree", "refused": True}, {"side": "card", "refused": True}]}},
        ]

    def test_isolated_and_fixed_results_are_separate(self):
        errors = []
        count, html = ui.coverage(self.inventory, self.fields, errors)
        self.assertEqual(errors, [])
        self.assertEqual(count, 1)
        self.assertIn("&lt;Frequency&gt;", html)
        self.assertIn("Script checks passed 1/1", html)
        self.assertEqual(html.count('class="review"'), 1)

    def test_duplicate_missing_or_failed_rows_never_count(self):
        for rows in (self.fields[1:], self.fields + self.fields[:1],
                     [{**self.native, "error": "Not run"}, self.fields[1]]):
            errors = []
            count, _ = ui.coverage(self.inventory, rows, errors)
            self.assertTrue(errors)
            self.assertEqual(count, 0)

    def test_outline_only_and_null_are_explicit(self):
        result = {"initial": 1, "checks": [{"side": "tree", "native": None}]}
        values = ui.field_checks(("mod_matrix", "/grid_size"), result, False)
        self.assertEqual(values, {"tree": "null"})
        with self.assertRaises(ValueError):
            ui.field_checks(("sampler", "/map"), result, False)
        for invalid in ({"side": "tree"}, {"side": "tree", "native": 1}):
            result["checks"] = [invalid]
            with self.assertRaises(ValueError):
                ui.field_checks(("mod_matrix", "/grid_size"), result, False)

    def test_fixed_requires_two_refusals(self):
        self.fields[1]["result"]["checks"][0] = {"side": "tree", "native": 2}
        errors = []
        _, html = ui.coverage(self.inventory, self.fields, errors)
        self.assertTrue(errors)
        self.assertIn("Script checks passed 0/1", html)

    def test_setup_failure_preserves_other_results(self):
        failed = {"variant": "oscillator", "error": "Failed <mount>"}
        errors = []
        count, html = ui.coverage(self.inventory, [failed, self.fields[1]], errors)
        self.assertEqual(errors, ["oscillator: Failed <mount>"])
        self.assertEqual(count, 0)
        self.assertIn("Failed &lt;mount&gt;", html)
        self.assertIn("Script checks passed 1/1", html)
