"""Controls for the offline image comparison."""

from pathlib import Path
import tempfile
import unittest

from PIL import Image

import check_visual as visual


class Comparison(unittest.TestCase):
    def test_exact_pixels_and_geometry(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            before, after, diff = (root / name for name in ("a.png", "b.png", "diff.png"))
            original = Image.new("RGBA", (4, 3), "white")
            original.save(before)
            original.convert("RGB").save(after)
            self.assertIsNone(visual.compare(before, after, diff))
            original.crop((0, 0, 3, 3)).save(after)
            self.assertEqual(visual.compare(before, after, diff), "size (4, 3) -> (3, 3)")
            self.assertFalse(diff.exists())
            for channel in range(4):
                changed = original.copy()
                pixel = [255] * 4
                pixel[channel] -= 1
                changed.putpixel((2, 1), tuple(pixel))
                changed.save(after)
                self.assertEqual(
                    visual.compare(before, after, diff), "Changed pixels: 1, bounds: (2, 1, 3, 2)"
                )
                with Image.open(diff) as mask:
                    self.assertEqual(mask.getbbox(), (2, 1, 3, 2))

    def test_missing_and_corrupt_captures_fail_together(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            gallery = root / "gallery"
            gallery.mkdir()
            (gallery / visual.NAMES[0]).write_bytes(b"broken")
            failures = visual.check(gallery, root)
            self.assertEqual(len(failures), 20)
            self.assertEqual({line.split(":")[0] for line in failures}, set(visual.NAMES))
            self.assertEqual(len(list(root.glob("expected-*.png"))), 20)
