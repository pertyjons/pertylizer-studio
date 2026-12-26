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
    """A tool refused a request, or a control was not as expected."""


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
    def __init__(self, lab, *, visible=False, audio=False, size="1400x1000", studio=STUDIO):
        if not Path(studio).is_file():
            raise LabError(f"Build Studio first: {studio} is missing")
        self._id = 0
        self._desktop = self._studio = self._socket = None
        self._home = tempfile.TemporaryDirectory(prefix="studio-lab-")
        self.home = Path(self._home.name)
        try:
            self._open(lab, visible, size, studio)
            if not audio and self.find(key="audio-status")["value"]:
                self.click(key="audio-status")
        except BaseException:
            self.close()
            raise

    def _open(self, lab, visible, size, studio):
        env = dict(os.environ, HOME=str(self.home), TMPDIR=str(self.home),
                   XDG_CACHE_HOME=str(self.home), XDG_CONFIG_HOME=str(self.home),
                   MESA_SHADER_CACHE_DISABLE="true")
        if not visible:
            env["WAYLAND_DISPLAY"] = self._hidden_desktop(size)
            env.pop("DISPLAY", None)
        with open(self.home / "studio.log", "w", encoding="utf-8") as log:
            self._studio = subprocess.Popen(
                [str(studio), "--mcp-ui", f"--{lab.removeprefix('--')}"],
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
        """Calls one of the ui_ tools and returns its reply."""
        result = self._request("tools/call", {"name": tool, "arguments": arguments})
        body = json.loads(result["content"][0]["text"])
        if result.get("isError"):
            raise LabError(f"{tool} {arguments}: {body}")
        return body

    def all(self, **query):
        """Every control that matches, over all pages."""
        page = self.call("ui_inspect", **query)
        found = page["controls"]
        while page.get("next_offset") is not None:
            page = self.call("ui_inspect", offset=page["next_offset"],
                             revision=page["revision"], **query)
            found += page["controls"]
        return found

    def find(self, *, named=None, **query):
        """The only match. `named` selects by the start of the control's name."""
        found = self.all(**query)
        if named is not None:
            found = [c for c in found if c.get("name", "").startswith(named)]
        if len(found) != 1:
            names = [c.get("name") or c.get("key") for c in found]
            raise LabError(f"{query} {named or ''}: {len(found)} matches {names[:20]}")
        return found[0]

    def send(self, control, *steps):
        """Runs input steps on a control. See `Step` in mcp/ui/request.rs."""
        revision = self.call("ui_inspect", key="none")["revision"]
        return self.call("ui_input", target=control["target"], revision=revision,
                         steps=list(steps))

    def click(self, **query):
        return self.send(self.find(**query), {"do": "click"})

    def key(self, control, code, /, **held):
        """Taps a key, for example `lab.key(field, "KeyA", control=True)`."""
        return self.send(control, {"do": "key", "code": code, "with": held})

    def type(self, control, text, *, enter=True):
        """Replaces the text of a field."""
        steps = [{"do": "click"}, {"do": "click"},
                 {"do": "key", "code": "KeyA", "with": {"control": True}},
                 {"do": "text", "text": text}]
        if enter:
            steps.append({"do": "key", "code": "Enter"})
        return self.send(control, *steps)

    def drag(self, surface, start, end):
        """Drags between two window positions on a surface, such as a canvas."""
        x, y, _, _ = surface["bounds"]
        return self.send(surface, {"do": "drag",
                                   "from": {"x": start[0] - x, "y": start[1] - y},
                                   "to": {"x": end[0] - x, "y": end[1] - y}})

    def view(self, name):
        """Opens a view by its tab."""
        tabs = self.find(key="views", detail="full")
        for row in tabs["items"]:
            if row["name"] == name and "at" in row:
                return self.send(tabs, {"do": "click", "at": row["at"]})
        raise LabError(f"No visible tab {name}: {[row['name'] for row in tabs['items']]}")

    def stripe(self, name):
        """Opens or closes a tool window by its button at the window's edge."""
        for stripe in self.all(role="toolbar", detail="full"):
            for row in stripe.get("items", []):
                if row["name"] == name and "at" in row:
                    return self.send(stripe, {"do": "click", "at": row["at"]})
        raise LabError(f"No tool window {name}")

    def choose(self, row_name, /, **trigger):
        """Opens a menu by its button and picks the last row starting with `row_name`."""
        self.click(**trigger)
        menu = self.find(key="items", role="menu", detail="full")
        names = [row["name"] for row in menu["items"]]
        rows = [at for at, row in enumerate(names) if row.startswith(row_name)]
        if not rows:
            self.key(menu, "Escape")
            raise LabError(f"No row {row_name}: {names}")
        move = rows[-1] - (menu["value"].get("selected") or 0)
        arrow = {"do": "key", "code": "ArrowDown" if move > 0 else "ArrowUp"}
        steps = [arrow] * abs(move) + [{"do": "key", "code": "Enter"}]
        # One request holds at most 64 steps.
        for at in range(0, len(steps), 64):
            self.send(menu, *steps[at:at + 64])

    def status(self):
        """The text in the status bar. Cards have labels with the same key above it."""
        labels = self.all(key="status", role="label")
        return max(labels, key=lambda label: label["bounds"][1]).get("name", "")

    def wait(self, text, seconds=5):
        """Waits until the status bar contains `text` and returns the status."""
        deadline = time.monotonic() + seconds
        while text not in (status := self.status()):
            if time.monotonic() > deadline:
                raise LabError(f"Waited for {text!r}, got {status!r}")
            time.sleep(0.05)
        return status

    def render(self, first=1, bars=4, seconds=30):
        """Renders bars of the arrangement in Analyze and returns their measurements.

        The same project gives the same samples, so two renders can be compared.
        """
        self.view("Analyze")
        if not self.all(key="render-first-bar", role="text_input"):
            self.stripe("Render")
        for key, value in (("render-first-bar", first), ("render-bars", bars)):
            self.type(self.find(key=key, role="text_input"), str(value), enter=False)
        self.click(key="render-arrangement", role="button")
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

    def pin(self):
        """Keeps the shown audio as capture A for `measure(compare=True)`."""
        self.click(key="pin-a", role="button")

    def measure(self, path=None, *, steps=100, compare=False):
        """Measures the audio that Analyze shows, and saves it as WAV if given a path."""
        reading = self.call("ui_measure", steps=steps, compare=compare, save=path is not None)
        if path is not None:
            shutil.copyfile(reading["path"], path)
        return reading

    def shot(self, path):
        """Saves a picture of the window. A session allows 16 pictures and sounds."""
        return shutil.copyfile(self.call("ui_capture")["path"], path)


def main():
    parser = argparse.ArgumentParser(description="List the controls of a Studio lab window.")
    parser.add_argument("lab", help="for example note-grid-lab or tracker-lab")
    parser.add_argument("--view", help="tab to open first")
    parser.add_argument("--shot", type=Path, help="PNG file to write")
    parser.add_argument("--visible", action="store_true", help="use the current desktop")
    options = parser.parse_args()
    with Lab(options.lab, visible=options.visible) as lab:
        if options.view:
            lab.view(options.view)
        for control in lab.all():
            print(*(f"{name}={control[name]!r}" for name in ("key", "role", "name", "value")
                    if name in control))
        print("status:", lab.status())
        if options.shot:
            print("saved:", lab.shot(options.shot))


if __name__ == "__main__":
    main()
