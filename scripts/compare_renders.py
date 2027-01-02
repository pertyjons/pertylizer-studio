#!/usr/bin/env python3
"""Render the bundled projects with two Studio binaries and compare the audio.

Usage: compare_renders.py BASE_BINARY NEW_BINARY [--base-root DIR] [--new-root DIR]

Reports per project: identical or the peak sample difference, and the process
time and peak memory of both binaries. Exits 1 if any audio or refusal differs.
"""

import argparse
import array
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import zipfile
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
FOLDERS = ("assets/examples/native-projects", "fixtures/native-projects")
RATE = "48000"
# For a project without placements.
DEFAULT_END = 61440
WORKERS = 12


def song_end(project):
    """Return the tick where the last placement ends."""
    with zipfile.ZipFile(project) as archive:
        document = json.loads(archive.read("project.json"))["document"]
    clips = {"pattern": document["patterns"], "clip": document["automation_clips"]}
    lengths = {(kind, c["id"]): c["length"] for kind in clips for c in clips[kind]}
    ends = []
    for placement in document["placements"]:
        (placed,) = placement.values()
        kind = "pattern" if "pattern" in placed else "clip"
        length = placed.get("length_override") or lengths.get((kind, placed.get(kind)))
        if length:
            ends.append(placed["start"] + length)
    return max(ends, default=DEFAULT_END)


def render(binary, project, output):
    """Return (audio path or None, message, CPU seconds, peak MiB)."""
    end = song_end(project)
    command = [binary, "--render-wav", str(project), str(output), RATE, str(end)]
    with open(output.with_suffix(".log"), "w+b") as log:
        process = subprocess.Popen(command, stdout=log, stderr=log)
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
        log.seek(0)
        message = log.read().decode(errors="replace").strip()
    message = message.replace(str(output), "OUTPUT").replace(str(project), "PROJECT")
    message = re.sub(r"OpenInstanceId\(\[[^\]]*\]\)", "INSTANCE", message)
    audio = output if process.returncode == 0 else None
    return audio, message, usage.ru_utime + usage.ru_stime, usage.ru_maxrss / 1024


def samples(wav):
    """Return the 32-bit float samples of a RIFF file, or None for another format."""
    position, float32 = 12, False
    while position + 8 <= len(wav):
        name = wav[position : position + 4]
        size = int.from_bytes(wav[position + 4 : position + 8], "little")
        body = wav[position + 8 : position + 8 + size]
        if name == b"fmt ":
            float32 = body[14:16] == (32).to_bytes(2, "little")
        elif name == b"data":
            return array.array("f", body) if float32 else None
        position += 8 + size + size % 2
    return None


def difference(old, new):
    if old == new:
        return "identical"
    if old is None or new is None:
        return "DIFFERENT: only one of the binaries rendered it"
    old, new = samples(old), samples(new)
    if old is None or new is None or len(old) != len(new):
        return "DIFFERENT: format or length"
    return f"DIFFERENT: peak {max(abs(a - b) for a, b in zip(old, new)):.3e}"


def load(rendered):
    path, *rest = rendered
    return path and path.read_bytes(), *rest


def compare(project, pair):
    old, fresh = map(load, pair)
    result = difference(old[0], fresh[0])
    if old[0] is None and fresh[0] is None:
        result = "refused" if old[1] == fresh[1] else "DIFFERENT: refusal text"
        result += f" ({fresh[1].splitlines()[-1].split('message: ')[-1][:160] if fresh[1] else 'no message'})"
    elif fresh[0] is not None:
        heard = samples(fresh[0])
        if heard is not None and not any(heard):
            result += " (silent)"
    cost = f"{old[2]:6.2f} -> {fresh[2]:6.2f} s {old[3]:6.0f} -> {fresh[3]:6.0f} MiB"
    return f"{cost}  {project.name}: {result}", "DIFFERENT" in result


def collect_projects(root):
    """Return sorted (relative_key, path) pairs under the bundled folders or directly inside root."""
    found = [
        (f"{folder}/{path.name}", path)
        for folder in FOLDERS
        for path in sorted((root / folder).glob("*.ptz.zip"))
    ]
    if found:
        return found
    return [
        (str(path.relative_to(root)), path)
        for path in sorted(root.rglob("*.ptz.zip"))
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", help="Baseline Studio binary")
    parser.add_argument("new", help="Candidate Studio binary")
    parser.add_argument("--base-root", type=pathlib.Path, default=ROOT)
    parser.add_argument("--new-root", type=pathlib.Path, default=ROOT)
    args = parser.parse_args()
    base = str(pathlib.Path(args.base).resolve())
    new = str(pathlib.Path(args.new).resolve())
    base_projects = dict(collect_projects(args.base_root.resolve()))
    new_projects = dict(collect_projects(args.new_root.resolve()))
    keys = sorted(set(base_projects) | set(new_projects))
    if not keys:
        sys.exit("No bundled projects found")
    missing = [k for k in keys if k not in base_projects or k not in new_projects]
    if missing:
        sys.exit(f"Project set mismatch between roots: {', '.join(missing)}")
    with tempfile.TemporaryDirectory() as scratch, ThreadPoolExecutor(WORKERS) as pool:
        jobs = []
        for index, key in enumerate(keys):
            folder = pathlib.Path(scratch, str(index))
            folder.mkdir()
            jobs.append(
                [
                    pool.submit(render, base, base_projects[key], folder / "base.wav"),
                    pool.submit(render, new, new_projects[key], folder / "new.wav"),
                ]
            )
        # A child inherits the peak memory of this process, so load no audio until
        # every render is done.
        pairs = [[job.result() for job in pair] for pair in jobs]
        results = [compare(new_projects[key], pair) for key, pair in zip(keys, pairs)]
    for line, _ in results:
        print(line)
    changed = sum(differs for _, differs in results)
    print(f"{len(results)} projects, {changed} different")
    sys.exit(1 if changed else 0)


if __name__ == "__main__":
    main()
