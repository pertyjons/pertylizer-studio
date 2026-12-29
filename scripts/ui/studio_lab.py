"""Operate a Studio lab window over MCP, by default on an invisible desktop.

From a shell, list what a view shows and optionally save a picture of it:

    python3 -B scripts/ui/studio_lab.py note-grid-lab --view "Note Grid" --shot grid.png

From a script in this directory:

    from studio_lab import Lab
    with Lab("note-grid-lab") as lab:
        lab.view("Note Grid")
        lab.click(key="play")
        print(lab.wait("Playing arrangement"))

Build Studio first with `cargo build --locked -p pertylizer-studio`. The
invisible desktop needs `mutter` and `dbus-run-session`. Audio output is off
unless `audio=True`. The lab has a temporary home, which is removed on exit.
"""

import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
STUDIO = ROOT / "target/debug/pertylizer-studio"


class LabError(Exception):
    """A tool refused a request, or a control was not as expected. `reason` is the code of the
    refusal, such as `no_audio`, if a tool gave one."""

    def __init__(self, message, reason=None):
        super().__init__(message)
        self.reason = reason


def middle(control):
    """The middle of an inspected control, in window coordinates."""
    x, y, width, height = control["bounds"]
    return x + width / 2, y + height / 2


def _stop(process):
    """Ends a process and its children, and waits until all are gone."""
    # Each process leads its own session, so this reaches only what we started.
    kill_at = time.monotonic() + 5
    number = signal.SIGTERM
    while True:
        process.poll()
        try:
            os.killpg(process.pid, number)
        except ProcessLookupError:
            return
        if time.monotonic() > kill_at:
            number = signal.SIGKILL
        time.sleep(0.05)


class Lab:
    """One lab window. Pass the name of a lab, or `project` to open a copy of a file.

    The lab starts from a copy of the project. The copy, and what `save` writes, ends with
    the lab. The File menu itself reaches all your files, like in an ordinary window.
    """

    def __init__(self, lab=None, *, project=None, visible=False, audio=False, size="1400x1000", studio=STUDIO):
        if not Path(studio).is_file():
            raise LabError(f"Build Studio first: {studio} is missing")
        if (lab is None) == (project is None):
            raise LabError("Give the name of a lab, or a project")
        self._id = 0
        self._desktop = self._studio = self._socket = None
        self._home = tempfile.TemporaryDirectory(prefix="studio-lab-")
        self.home = Path(self._home.name)
        try:
            source = [f"--{lab.removeprefix('--')}"] if lab else [
                "--project", str(Path(project).resolve())]
            self._open(source, visible, size, studio)
            if not audio and self.find(key="audio-status").get("value"):
                self.click(key="audio-status")
        except BaseException:
            self.close()
            raise

    def _open(self, source, visible, size, studio):
        env = dict(os.environ, HOME=str(self.home), TMPDIR=str(self.home),
                   XDG_CACHE_HOME=str(self.home), XDG_CONFIG_HOME=str(self.home),
                   MESA_SHADER_CACHE_DISABLE="true")
        if not visible:
            env["WAYLAND_DISPLAY"] = self._hidden_desktop(size)
            env.pop("DISPLAY", None)
        with open(self.home / "studio.log", "w", encoding="utf-8") as log:
            self._studio = subprocess.Popen(
                [str(Path(studio).resolve()), "--mcp-ui", *source],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
                env=env, cwd=self.home, text=True, start_new_session=True)
        self._request("initialize", {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "studio-lab", "version": "1"}})
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def _hidden_desktop(self, size):
        name = f"studio-lab-{os.getpid()}-{self.home.name[-8:]}"
        with open(self.home / "desktop.log", "w", encoding="utf-8") as log:
            self._desktop = subprocess.Popen(
                ["dbus-run-session", "--", "mutter", "--headless", "--wayland", "--no-x11",
                 f"--wayland-display={name}", "--virtual-monitor", size],
                stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        self._socket = socket = Path(os.environ["XDG_RUNTIME_DIR"]) / name
        deadline = time.monotonic() + 10
        while not socket.exists():
            if self._desktop.poll() is not None or time.monotonic() > deadline:
                raise LabError("No invisible desktop: " + self._log("desktop.log"))
            time.sleep(0.05)
        return name

    def _log(self, name):
        return (self.home / name).read_text(encoding="utf-8", errors="replace")[-2000:]

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def close(self):
        for process in (self._studio, self._desktop):
            if process:
                _stop(process)
        if self._studio:
            for pipe in (self._studio.stdin, self._studio.stdout):
                try:
                    pipe.close()
                except BrokenPipeError:
                    pass  # An unsent request died with Studio.
        if self._socket:
            # A stopped desktop can leave its socket and lock behind.
            self._socket.unlink(missing_ok=True)
            self._socket.with_name(self._socket.name + ".lock").unlink(missing_ok=True)
        self._home.cleanup()

    def _send(self, message):
        self._studio.stdin.write(json.dumps(message) + "\n")
        self._studio.stdin.flush()

    def _request(self, method, params):
        self._id += 1
        self._send({"jsonrpc": "2.0", "id": self._id, "method": method, "params": params})
        line = self._studio.stdout.readline()
        if not line:
            raise LabError("Studio closed: " + self._log("studio.log"))
        reply = json.loads(line)
        if "error" in reply:
            raise LabError(f"{method}: {reply['error']}")
        return reply["result"]

    def call(self, tool, **arguments):
        """Calls one of the tools and returns its reply."""
        result = self._request("tools/call", {"name": tool, "arguments": arguments})
        body = json.loads(result["content"][0]["text"])
        if result.get("isError"):
            error = body["error"]
            raise LabError(f"{tool} {arguments}: {error}", error.get("reason", error["code"]))
        return body

    def all(self, **query):
        """Every control in view that matches, over all pages. See `ui_inspect`."""
        found, wanted = [], {"geometry": True, **query}
        while wanted:
            page = self.call("ui_inspect", limit=200, **wanted)
            # A key also finds what is out of sight in another view.
            found += [c for c in page["components"] if c["placement"] != "hidden"]
            # The cursor stands for the whole question.
            wanted = {"cursor": page["next_cursor"]} if "next_cursor" in page else None
        return found

    def find(self, *, named=None, **query):
        """The only match. `named` selects by the start of the control's name."""
        found = self.all(**query)
        if named is not None:
            found = [c for c in found if c.get("name", "").startswith(named)]
        if len(found) != 1:
            names = [c.get("name") or c["key"] for c in found]
            raise LabError(f"{query} {named or ''}: {len(found)} matches {names[:20]}")
        return found[0]

    def send(self, *steps):
        """Runs input steps, at most 20 at a time. See `ui_input`."""
        for at in range(0, len(steps), 20):
            reply = self.call("ui_input", steps=list(steps[at:at + 20]))
        return reply

    def press(self, control):
        """Clicks an inspected control."""
        return self.send({"do": "click", "id": control["id"]})

    def click(self, **query):
        return self.press(self.find(**query))

    def key(self, chord, count=1):
        """Taps a key where the focus is, for example `lab.key("Primary+A")`."""
        return self.send({"do": "key", "key": chord, "count": count})

    def type(self, control, text, *, enter=True):
        """Replaces the text of a field."""
        steps = [{"do": "click", "id": control["id"]},
                 {"do": "key", "key": "Primary+A"},
                 {"do": "text", "id": control["id"], "text": text}]
        if enter:
            steps.append({"do": "key", "key": "Enter"})
        return self.send(*steps)

    def set(self, control, value):
        """Gives a slider, a dial or a number field an exact number, as one edit."""
        return self.send({"do": "set_value", "id": control["id"], "value": value})

    def drag(self, surface, start, end):
        """Drags between two window positions on a surface, such as a canvas."""
        def inside(point):
            x, y, width, height = surface["bounds"]
            return [(point[0] - x) / width, (point[1] - y) / height]
        return self.send({"do": "drag", "id": surface["id"], "at": inside(start), "to": inside(end)})

    def view(self, name):
        """Opens a view by its tab."""
        tabs = self.find(key="views", items=True)
        names = [row["name"] for row in tabs["items"]]
        if name not in names:
            raise LabError(f"No tab {name}: {names}")
        wanted, shown = names.index(name), tabs["value"]["selected"]
        if "bounds" in tabs["items"][wanted]:
            return self.send({"do": "click", "id": tabs["id"], "item_name": name})
        # Tabs outside a narrow window are reached with the keyboard.
        self.send({"do": "click", "id": tabs["id"], "item": shown})
        return self.key("ArrowRight" if wanted > shown else "ArrowLeft", abs(wanted - shown))

    def stripe(self, name):
        """Opens or closes a tool window by its button at the window's edge."""
        for stripe in self.all(role="Toolbar", name_contains=name):
            if any(row["name"] == name for row in stripe.get("matching_items", [])):
                return self.send({"do": "click", "id": stripe["id"], "item_name": name})
        raise LabError(f"No tool window {name}")

    def choose(self, row_name, /, **trigger):
        """Opens a menu or list by its button and picks the row named `row_name`, or
        else the last one starting with it."""
        opened = self.click(**trigger)["focused"]
        menu = self.find(id=opened["id"], items=True)
        names = [row["name"] for row in menu["items"]]
        rows = [at for at, row in enumerate(names) if row == row_name]
        rows = rows or [at for at, row in enumerate(names) if row.startswith(row_name)]
        if not rows:
            self.key("Escape")
            raise LabError(f"No row {row_name}: {names}")
        value = menu.get("value")
        move = rows[-1] - ((value.get("selected") if isinstance(value, dict) else 0) or 0)
        if move:
            self.key("ArrowDown" if move > 0 else "ArrowUp", abs(move))
        self.key("Enter")

    def status(self):
        """The text in the status bar. Cards have labels with the same key."""
        bar = self.find(key="status-bar")["id"]
        return self.find(within=bar, key="status").get("name", "")

    def wait(self, text, seconds=5):
        """Waits until the status bar contains `text` and returns the status."""
        deadline = time.monotonic() + seconds
        while text not in (status := self.status()):
            if time.monotonic() > deadline:
                raise LabError(f"Waited for {text!r}, got {status!r}")
            time.sleep(0.05)
        return status

    def render(self, first=1, bars=4, source="Master", *, seconds=30):
        """Renders bars of the arrangement in Analyze and returns their measurements.

        `source` is the start of a name in the Source menu: the whole mix, one channel
        or return, or one Mod Grid signal. The same project gives the same samples, so
        two renders can be compared.
        """
        self.view("Analyze")
        if not self.all(key="render-first-bar", role="TextInput"):
            self.stripe("Render")
        self.choose(source, key="render-source")
        for key, value in (("render-first-bar", first), ("render-bars", bars)):
            self.type(self.find(key=key, role="TextInput"), str(value), enter=False)
        self.click(key="render-arrangement", role="Button")
        deadline = time.monotonic() + seconds
        while True:
            notice = self.find(key="notice")["name"]
            if notice.startswith("Rendered · "):
                reading = self.measure()
                if reading["source"] == notice.removeprefix("Rendered · "):
                    return reading
            elif not notice.startswith("Rendering"):
                raise LabError(f"Render failed: {notice}")
            if time.monotonic() > deadline:
                raise LabError(f"No render within {seconds} s: {notice}")
            time.sleep(0.05)

    def save(self, name="Project.ptz.zip"):
        """Saves the project in the lab's own folder, which ends with the lab."""
        self.choose("Save", key="title/file")
        self._stay_home()
        self.type(self.find(key="name", role="TextInput"), name, enter=False)
        self.click(key="accept", role="Button")
        for again in self.all(name="Replace", role="Button"):
            self.press(again)
        return self.wait(f"/{name}.")

    def _stay_home(self):
        """Closes the file dialog and fails if it shows a folder outside the lab."""
        browser = self.find(key="browser", name="File browser")
        if not Path(browser["value"]).resolve().is_relative_to(self.home.resolve()):
            self.key("Escape")
            raise LabError(f"The project is in {browser['value']}, outside the lab")

    def open(self, name="Project.ptz.zip"):
        """Opens a project that `save` wrote, and discards edits made since."""
        self.choose("Open", key="title/file")
        self._stay_home()
        deadline = time.monotonic() + 5
        while not (rows := [row for row in self.all(within=self.find(key="entries")["id"],
                            key="name", role="Label") if row["name"] == name]):
            if time.monotonic() > deadline:
                raise LabError(f"No project {name} in the lab's folder")
            time.sleep(0.05)
        self.press(rows[0])
        self.click(key="accept", role="Button")
        deadline = time.monotonic() + 10
        while self.all(key="accept", role="Button"):
            if time.monotonic() > deadline:
                raise LabError(f"{name} did not open")
            time.sleep(0.05)
        status = self.status()
        if "failed" in status:
            raise LabError(status)

    def check(self, *, advisories=False):
        """What is wrong with the shown layout, such as overlaps and cut off controls."""
        report = self.call("ui_check", advisories=advisories)
        if report["status"] == "disabled":
            raise LabError("This build has no layout checks. Use a debug build")
        issues = report["errors"] + report.get("advisories", [])
        own = self.call("studio_layout_check")
        issues += [dict(cut, code="CutOff") for cut in own["cut_off"]]
        if advisories:
            issues += [dict(text, code="ShortenedText") for text in own["shortened"]]
        return issues

    def layout(self, *, advisories=False):
        """Opens every view and returns its issues by the name of the view."""
        names = [row["name"] for row in self.find(key="views", items=True)["items"]]
        found = {}
        for name in names:
            self.view(name)
            found[name] = self.check(advisories=advisories)
        return found

    def playback(self):
        """How long blocks take to render, and what the audio device lacked."""
        return self.call("studio_playback")

    def pin(self):
        """Keeps the shown audio as capture A for `measure(compare=True)`."""
        self.click(key="pin-a", role="Button")
        # Analyze keeps it a moment after the click.
        deadline = time.monotonic() + 5
        while True:
            try:
                return self.measure(steps=1, compare=True)["reference"]
            except LabError as error:
                if error.reason != "no_capture_a" or time.monotonic() > deadline:
                    raise
            time.sleep(0.05)

    def measure(self, path=None, *, steps=100, compare=False):
        """Measures the audio that Analyze shows, and saves it as WAV if given a path."""
        reading = self.call("studio_measure", steps=steps, compare=compare, save=path is not None)
        if path is not None:
            shutil.copyfile(reading["path"], path)
        return reading

    def shot(self, path):
        """Saves a picture of the window. A session allows 16 pictures and sounds."""
        return shutil.copyfile(self.call("ui_capture")["path"], path)


def main():
    parser = argparse.ArgumentParser(description="List the controls of a Studio lab window.")
    parser.add_argument("lab", help="for example note-grid-lab, or a .ptz.zip file to copy")
    parser.add_argument("--view", help="tab to open first")
    parser.add_argument("--check", action="store_true",
                        help="check the layout of every view instead of listing controls")
    parser.add_argument("--shot", type=Path, help="PNG file to write")
    parser.add_argument("--visible", action="store_true", help="use the current desktop")
    options = parser.parse_args()
    source = {"project": options.lab} if options.lab.lower().endswith(".ptz.zip") else {"lab": options.lab}
    with Lab(**source, visible=options.visible) as lab:
        if options.check:
            for view, issues in lab.layout(advisories=True).items():
                print(f"{view}: {len(issues)} issues")
                for issue in issues:
                    print(" ", json.dumps(issue, ensure_ascii=False))
            return
        if options.view:
            lab.view(options.view)
        for control in lab.all():
            print(*(f"{name}={control[name]!r}" for name in ("id", "key", "role", "name", "value")
                    if name in control))
        print("status:", lab.status())
        if options.shot:
            print("saved:", lab.shot(options.shot))


if __name__ == "__main__":
    main()
