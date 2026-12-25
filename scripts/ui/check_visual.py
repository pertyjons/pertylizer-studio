"""Compare a fresh Studio gallery with reviewed CPU captures. Requires Pillow."""

import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from PIL import Image, ImageChops

UI_SCRIPTS = Path(__file__).resolve().parent
ROOT = UI_SCRIPTS.parents[1]
STUDIO = ROOT / "crates" / "studio"
BASELINES = STUDIO / "visual"
CARDS = ("oscillator", "sampler", "mod_matrix", "script")
WINDOWS = tuple(f"lab-{width}-{zoom}" for width in (1920, 1280, 900) for zoom in (100, 125))
NAMES = tuple(f"{key}-{theme}.png" for key in (*CARDS, *WINDOWS) for theme in ("dark", "light"))


def compare(expected, actual, output):
    """Report size first. Union all four channels so unchanged alpha cannot hide RGB."""
    with Image.open(expected) as before, Image.open(actual) as after:
        if before.size != after.size:
            return f"size {before.size} -> {after.size}"
        delta = ImageChops.difference(before.convert("RGBA"), after.convert("RGBA"))
    red, green, blue, alpha = delta.split()
    mask = ImageChops.lighter(ImageChops.lighter(red, green), ImageChops.lighter(blue, alpha))
    bounds = mask.getbbox()
    if bounds is None:
        return None
    mask = mask.point(lambda value: 255 if value else 0)
    mask.save(output)
    return f"Changed pixels: {mask.histogram()[255]}, bounds: {bounds}"


def check(gallery, run):
    failures = []
    for name in NAMES:
        expected = BASELINES / name
        actual = gallery / name
        try:
            reason = compare(expected, actual, run / f"diff-{name}")
        except OSError as error:
            reason = str(error)
        if reason:
            failures.append(f"{name}: {reason}")
            if expected.is_file():
                shutil.copyfile(expected, run / f"expected-{name}")
    return failures


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).removesuffix("\n")


def revisions():
    """Identify local build inputs without copying source text or project files."""
    yield git("rev-parse", "HEAD")
    paths = ("*.rs", "Cargo.toml", "*/Cargo.toml", "Cargo.lock", ".cargo/*",
             "crates/studio/assets/pertylizer-font/*.ttf",
             "crates/studio/tests/fonts/*.ttf",
             "crates/studio/visual/*.png", "scripts/ui/check_*.py",
             "scripts/ui/ui_report.css", "crates/studio/src/*")
    changed = git("diff", "--no-renames", "--name-only", "-z", "HEAD", "--", *paths)
    added = git("ls-files", "-z", "--others", "--exclude-standard", "--", *paths)
    for name in sorted(set((changed + added).split("\0")) - {""}):
        path = ROOT / name
        digest = hashlib.sha256(path.read_bytes()).hexdigest() if path.is_file() else "deleted"
        yield f"{digest}  {name!r}"


def new_run():
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    run = Path(tempfile.mkdtemp(prefix="studio-visual-", dir=target))
    print(f"Evidence in {run}", flush=True)
    (run / "revision.txt").write_text("\n".join(revisions()) + "\n", encoding="utf-8")
    shutil.copyfile(ROOT / "Cargo.lock", run / "Cargo.lock")
    return run


EDITOR_TESTS = (
    "advanced_groups_open_when_they_hold_a_change",
    "a_table_opens_and_edits_its_rows",
    "an_envelope_drag_is_one_edit_and_follows_the_pointer",
    "an_mseg_node_moves_its_boundary_in_one_edit",
    "a_fader_sets_its_level_and_the_tree_keeps_every_row",
    "a_waveform_button_selects_its_shape",
    "routes_appear_as_they_are_filled_and_remove_in_one_edit",
    "script_controls_follow_their_parameters_through_declaration_order",
)


def capture(run, *, full=False):
    filters = ["views::module::tests::gallery::"]
    env = {**os.environ, "STUDIO_GALLERY": str(run)}
    if full:
        filters.extend(["app::tests::ui_pilot::", "views::module::tests::coverage::"])
        filters.extend(("views::module::tests::sweep::", *EDITOR_TESTS))
        env["STUDIO_UI_EVIDENCE"] = str(run)
    with (run / "capture.log").open("w", encoding="utf-8") as log:
        result = subprocess.run(
            ["cargo", "test", "--locked", "-p", "pertylizer-studio", "--bin",
             "pertylizer-studio", "--", *filters, "--include-ignored", "--show-output"],
            cwd=ROOT, env=env,
            stdout=log, stderr=subprocess.STDOUT, check=False,
        )
    return result.returncode


def main():
    run = new_run()
    status = capture(run)
    galleries = list(run.glob("studio-gallery-*"))
    if status or len(galleries) != 1:
        raise SystemExit("Capture failed. See capture.log")
    failures = check(galleries[0], run)
    report = [f"{len(NAMES)} comparisons, {len(failures)} failures", *failures]
    (run / "report.txt").write_text("\n".join(report) + "\n", encoding="utf-8")
    print(*report, sep="\n")
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
