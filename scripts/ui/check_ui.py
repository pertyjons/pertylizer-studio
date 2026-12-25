"""Run the Studio UI pilot and publish a self-contained local review directory."""

from html import escape
import json
import re
from urllib.parse import quote

import check_visual as visual


def link(run, path, title, *, thumbnail=False):
    if not path.is_file():
        return f"<span>Missing {escape(title)}</span>"
    url = quote(path.relative_to(run).as_posix())
    label = escape(title)
    if thumbnail:
        label = f'<img src="{url}" alt="{label}">'
    return f'<a href="{url}">{label}</a>'


def artifact(run, pattern, errors):
    files = list(run.glob(pattern))
    if len(files) != 1:
        errors.append(f"Expected one {pattern}, found {len(files)}")
        return None, None
    try:
        return files[0], json.loads(files[0].read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        errors.append(f"{pattern}: {error}")
        return files[0], None


def items(messages):
    return "<ul>" + "".join(f"<li>{escape(text)}</li>" for text in messages) + "</ul>"


def scene(run, gallery, row):
    key = row["scene"]
    _, width, zoom, theme = key.split("-")
    height = {"900": 600, "1280": 820, "1920": 1080}[width]
    title = f"{width} × {height} · {zoom}% · {theme}"
    image = link(run, gallery / f"{key}.png", title, thumbnail=True) if gallery else ""
    return (f'<article>{image}<h3>{title}</h3>'
            f'<small>{escape(str(row["components"]))} components · canvas height {row["canvas"][3]:.1f}</small>'
            f'<div class="bad">{items(row["failures"])}</div>{items(row["notes"])}</article>')


def field_checks(key, result, fixed):
    """Match actual controls, including fixed Script and the outline-only grid size."""
    checks = result["checks"]
    expected = {"tree"} if key == ("mod_matrix", "/grid_size") else {"tree", "card"}
    if len(checks) != len(expected) or {check["side"] for check in checks} != expected:
        raise ValueError("Missing or repeated control")
    values = {}
    for check in checks:
        if fixed:
            if check.get("refused") is not True or "native" in check:
                raise ValueError("Missing fixed value rejection")
            text = "Refused"
        else:
            if "refused" in check or "native" not in check or check["native"] == result["initial"]:
                raise ValueError("Missing value change")
            text = json.dumps(check["native"], ensure_ascii=False)
        values[check["side"]] = text
    return values


def coverage(parameters, results, errors):
    native = [entry["descriptor"] for entry in parameters["native"]]
    scripts = parameters["script_fixture"]
    expected = {(d["variant"], d["path"]): d for d in native + scripts}
    if not scripts or len(expected) != len(native) + len(scripts):
        errors.append("Incomplete or duplicate field inventory")
    found = {}
    setup = {}
    for row in results:
        if "path" not in row:
            reason = row.get("error", "Missing field path")
            setup[row["variant"]] = reason
            errors.append(f'{row["variant"]}: {reason}')
            continue
        key = row["variant"], row["path"]
        if key in found or key not in expected:
            errors.append(f"Duplicate or unexpected result for {key}")
            found[key] = {"error": "Duplicate result"}
        else:
            found[key] = row
    passed = cards = dynamic = 0
    body = []
    for key, descriptor in sorted(expected.items()):
        variant, path = key
        script = variant == "script"
        fixed = script and descriptor["native_minimum"] == descriptor["native_maximum"]
        row = found.get(key, {"error": "Not tested"})
        label = escape(row.get("label", path))
        try:
            if variant in setup:
                raise ValueError(setup[variant])
            if "error" in row:
                raise ValueError(row["error"])
            result = row["result"]
            values = field_checks(key, result, fixed)
            initial = escape(json.dumps(result["initial"], ensure_ascii=False))
            tree = escape(values["tree"])
            card = escape(values.get("card", "No card control"))
            note = "Fixed" if fixed else "Undo + redo"
            review = fixed or "card" not in values
            if script:
                dynamic += 1
            else:
                passed += 1
                cards += "card" in values
            cells = f"<td>{initial}</td><td>{tree}</td><td>{card}</td><td>{note}</td>"
        except (KeyError, ValueError, TypeError) as error:
            review = True
            if variant not in setup:
                errors.append(f"{variant}{path}: {error}")
            cells = f'<td colspan="4" class="bad">{escape(str(error))}</td>'
        body.append(f'<tr class="{"review" if review else "complete"}"><td>{escape(variant)}</td><td>{label}<br><small>{escape(path)}</small></td>'
                    f'{cells}</tr>')
    modules = len({d["variant"] for d in native})
    summary = f"""<h2 id="fields">Parameter coverage</h2>
<p>{passed}/{len(native)} native fields passed across {modules} registered modules.
{cards} also passed from the card. The matrix grid size has only an outline row.
Script checks passed {dynamic}/{len(scripts)}. A fixed parameter must reject the proposed change.</p>
<p>Isolated cards and outline rows use synthetic projects. Values below are native tokens after
one edit from each side. Each edit starts from the same project state.
The full workspace pilot covers the oscillator separately. Hosted scripts and exhaustive
option combinations are outside this run.</p>
<label>Filter by module, label or path
<input id="filter" type="search" placeholder="Try mod_matrix or /frequency"></label>
<label><input id="exceptions" type="checkbox"> Only failures, fixed fields and missing controls</label>
<output id="count">{len(body)} fields</output>
<div class="fields"><table><thead><tr><th>Module</th><th>Field</th><th>Initial</th>
<th>Tree edit</th><th>Card edit</th><th>Check</th></tr></thead><tbody>{''.join(body)}</tbody></table></div>
<script>
const search = document.querySelector('#filter');
const exceptions = document.querySelector('#exceptions');
function filterRows() {{
    const term = search.value.trim().toLowerCase();
    let count = 0;
    for (const row of document.querySelectorAll('tbody tr')) {{
        const [module, field] = row.cells;
        row.hidden = (exceptions.checked && !row.classList.contains('review'))
            || !(module.textContent + ' ' + field.textContent).toLowerCase().includes(term);
        if (!row.hidden) count++;
    }}
    document.querySelector('#count').textContent = count + (count === 1 ? ' field' : ' fields');
    document.querySelector('.fields').scrollTop = 0;
}}
search.addEventListener('input', filterRows);
exceptions.addEventListener('change', filterRows);
filterRows();
</script>"""
    return passed, summary


def replay_review(run, errors):
    """Show the executed prefix and keep failures visible even when evidence is partial."""
    cases = {"gestures": "Pointer and keyboard", "palette": "Blocked edit", "leave": "Interrupted drag"}
    cards = []
    for case, title in cases.items():
        attempts = []
        values = []
        for attempt in (1, 2):
            path, data = artifact(run, f"replay-*/{case}-{attempt}.json", errors)
            if not isinstance(data, dict):
                if path:
                    errors.append(f"Invalid replay data in {path.name}")
                continue
            trace = link(run, path, f"Run {attempt}")
            image = path.parent / "stop.png"
            if image.is_file():
                trace += " · " + link(run, image, "Snapshot")
            try:
                steps = data["steps"]
                actions = [step["action"] for step in steps]
                trace += "<br>" + escape(" → ".join(actions))
                reason = data["stop"]
                outcome = f'{data["hz"]} Hz' if "hz" in data else "No final value"
                if data.get("error"):
                    errors.append(f'{path.name}: {data["error"]}')
                if data.get("capture_error"):
                    errors.append(f'{path.name}: {data["capture_error"]}')
                if (data["case"] != case or data["attempt"] != attempt or not actions
                        or actions != data["planned"][:len(actions)] or reason != data["expected_stop"]
                        or any("stop" in step for step in steps[:-1])):
                    raise ValueError("Unexpected replay sequence")
                if case == "gestures":
                    if reason is not None or "stop" in steps[-1] or actions != data["planned"] or data["hz"] <= 440:
                        raise ValueError("Incomplete gesture sequence")
                else:
                    if (not reason or not steps[-1].get("stop")
                            or reason != f'Step {len(actions)} {actions[-1]}: {steps[-1]["stop"]}'
                            or len(actions) >= len(data["planned"])
                            or not image.is_file() or data["hz"] != 512.5
                            or [s["action"] for s in data["recovery"]] != ["SetFrequency"]
                            or "stop" in data["recovery"][0]):
                        raise ValueError("Missing interruption or recovery evidence")
                    outcome = f"{reason} · Recovered at {outcome}"
                values.append(data["hz"])
                trace += f"<br><small>{escape(outcome)}</small>"
            except (KeyError, TypeError, ValueError, AttributeError) as error:
                errors.append(f"{path.name}: {error}")
            attempts.append(f"<p>{trace}</p>")
        if len(values) == 2 and values[0] != values[1]:
            errors.append(f"{case}: different values on fresh runs")
        cards.append(f"<article><h3>{title}</h3>{''.join(attempts)}</article>")
    return '<div class="replays">' + "".join(cards) + "</div>"


def report(run, status):
    errors = [] if not status else [f"Studio tests failed (exit {status}). See the test log."]
    log = (run / "capture.log").read_text(encoding="utf-8", errors="replace")
    tests = re.findall(r"^test (\S+) \.\.\. (ok|FAILED)$", log, re.M)
    for group in ("ui_pilot::input::", "ui_pilot::replay::", "ui_pilot::layout::", "ui_pilot::parameters::",
                  "ui_pilot::evidence::", "tests::coverage::", "tests::gallery::", "tests::sweep::", *visual.EDITOR_TESTS):
        if not any(group in name for name, _ in tests):
            errors.append(f"No test results for {group}")
    errors.extend(name for name, result in tests if result == "FAILED")
    layout, rows = artifact(run, "layout-*.json", errors)
    inventory, parameters = artifact(run, "parameters-*.json", errors)
    interactions, results = artifact(run, "interactions-*.json", errors)
    bundle, blocked = artifact(run, "*/report.json", errors)
    metadata, contents = artifact(run, "studio-gallery-*/gallery.json", errors)
    gallery = metadata.parent if metadata else None
    links = [link(run, run / path, title) for path, title in
             (("capture.log", "Test log"), ("revision.txt", "Revision"), ("Cargo.lock", "Lockfile"))]
    for path, title in ((layout, "Geometry"), (inventory, "Parameters"), (bundle, "Blocker")):
        if path:
            links.append(link(run, path, title))
    if interactions:
        links.append(link(run, interactions, "Interaction data"))
    changes = []
    matches = 0
    if gallery:
        if not contents:
            errors.append("Missing gallery data")
        links.append(link(run, gallery / "index.html", "Component gallery"))
        if not (gallery / "index.html").is_file():
            errors.append("Gallery page missing")
        failures = visual.check(gallery, run)
        matches = len(visual.NAMES) - len(failures)
        errors.extend(failures)
        for failure in failures:
            name = failure.split(":", 1)[0]
            paths = ((run / f"expected-{name}", "Reference"), (gallery / name, "Actual"),
                     (run / f"diff-{name}", "Difference"))
            changes.append(f'<article><h3>{escape(name)}</h3>' + " · ".join(
                link(run, path, title) for path, title in paths if path.is_file()) + "</article>")

    expected = {key + "-" + theme for key in visual.WINDOWS for theme in ("dark", "light")}
    rows = rows or []
    if len(rows) != len(expected) or {row["scene"] for row in rows} != expected:
        errors.append("Incomplete layout matrix")
        rows = []
    rows.sort(key=lambda row: (len(row["failures"]), len(row["notes"])), reverse=True)
    for row in rows:
        errors.extend(f'{row["scene"]}: {message}' for message in row["failures"])
    native = parameters["native"] if parameters else []
    if not native:
        errors.append("Missing native field inventory")
    if not blocked:
        errors.append("Missing blocker diagnostics")
    scope, fields = 0, ""
    if parameters and results:
        scope, fields = coverage(parameters, results, errors)
        links.insert(0, '<a href="#fields">Field results</a>')
    else:
        errors.append("Missing interaction evidence")
    blocked_view = ""
    if blocked:
        images = []
        for name in ("card", "window"):
            path = bundle.parent / f"{name}.png"
            if not path.is_file():
                errors.append(f"Missing blocker {name} capture")
            images.append(link(run, path, name.title()))
        for key in ("error", "capture_error"):
            if key in blocked:
                errors.append(f"Blocker {key}: {blocked[key]}")
        reason = blocked.get("blocked", "Missing blocker reason")
        actual = blocked.get("actual_hz")
        observed = "unavailable" if actual is None else f"{actual} Hz"
        if reason != "Blocked by command palette":
            errors.append(f"Unexpected blocker: {reason}")
        if actual != 440:
            errors.append(f"Blocked edit expected 440 Hz, observed {observed}")
        blocked_view = (f'<h2>Interruption check</h2><p>{escape(str(reason))}. '
                        f'Expected 440 Hz · observed {escape(observed)}. '
                        + " · ".join(images) + "</p>")
    replays = replay_review(run, errors)
    passed = sum(result == "ok" for _, result in tests)
    metrics = [(f"{passed}/{len(tests)}", "Tests passed"), (f"{matches}/{len(visual.NAMES)}", "Images match"),
               (str(len(rows)), "Layouts inspected"), (f"{scope}/{len(native)}", "Native fields passed")]
    style = (visual.UI_SCRIPTS / "ui_report.css").read_text(encoding="utf-8")
    heading = "Checks failed" if errors else "Checks passed"
    page = f"""<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Studio · UI review</title><style>{style}</style>
<header>PERTYLIZER / STUDIO <span>CONNECTION LAB</span></header>
<h1>UI review</h1><strong class="{'bad' if errors else 'ok'}">{heading}</strong>
<section>{''.join(f'<div><b>{value}</b>{label}</div>' for value, label in metrics)}</section>
<nav>{' '.join(links)}</nav><div class="bad">{items(errors)}</div>{''.join(changes)}
<h2>Workspace inspection</h2>
<p>Most findings first. Select a capture for full size. Notes include intentional text shortening. Geometry alone cannot confirm input delivery.</p>
<main>{''.join(scene(run, gallery, row) for row in rows)}</main>
{blocked_view}
<h2>Replay and editor tests</h2>
<p>Each run starts with a fresh project. Open a run for target geometry and planned steps.
Snapshots show the state at interruption, before recovery.</p>
{replays}
<details><summary>Test results</summary>{items(sorted(f"{result} · {name}" for name, result in tests))}</details>
{fields}
</html>"""
    (run / "index.html").write_text(page, encoding="utf-8")
    return errors


def main():
    run = visual.new_run()
    try:
        status = visual.capture(run, full=True)
    except OSError as error:
        (run / "capture.log").write_text(str(error), encoding="utf-8")
        status = 1
    try:
        errors = report(run, status)
    except (OSError, KeyError, TypeError, ValueError, AttributeError) as error:
        errors = [f"Incomplete evidence: {error}"]
        (run / "index.html").write_text(
            '<!doctype html><meta charset="utf-8"><h1>Checks failed</h1>'
            + items(errors) + link(run, run / "capture.log", "Test log"), encoding="utf-8"
        )
    print(f"UI report: {run / 'index.html'}")
    for error in errors:
        print(error)
    return int(bool(errors))


if __name__ == "__main__":
    raise SystemExit(main())
