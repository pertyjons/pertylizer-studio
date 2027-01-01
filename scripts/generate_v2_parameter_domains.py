"""Generate the field register, and what every source can move, from the parameter table."""
import argparse
import csv
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "crates/project/src/authoring/parameter_domains/v2-parameter-domains.csv"
DEST = ROOT / "crates/project/src/authoring/parameter_domains/register.rs"
# The settings with a `moved_range`, which is what the kernel can take.
DRIVEN = ROOT / "crates/engine/src/node/driven/table.rs"
MODULES = ROOT / "crates/render/src/owned_patch/driven/modules.rs"

# What a value is for the engine, by its unit in the project.
QUANTITIES = {
    "Hz": "Hertz", "dB": "Decibels", "Q": "Resonance", "ms": "Milliseconds",
    "s": "Seconds", "linear gain": "Gain", "cents": "PitchCents", "semitones": "Semitones",
    "turns": "NormalizedValue", "bits": "BitDepth", "octaves": "Octaves",
}
# The same by the type in the project, where the unit says too little.
TYPES = {
    "bool": "bool", "CompressionRatio": "Ratio",
    "SidFrequencyRegister": "SidFrequencyRegister",
    "SidPulseWidthRegister": "SidPulseWidthRegister",
    "SidSequenceLength": "SidSequenceLength", "SidSequenceRate": "SidSequenceRate",
    "KeyboardCenter": "MidiNote",
    "ShiftFrequency": "FrequencyOffset", "TimeMultiplier": "EnvelopeTimeScale",
    "EuclideanSteps": "StepCount", "EuclideanPulses": "StepCount",
    "EuclideanRotation": "StepCount",
}
# The kinds of the engine that play a module, where there is more than the one named as it is.
KINDS = {
    "amplifier": ["VoiceAmplifier"],
    "envelope": ["Envelope", "AuxEnvelope"],
    "filter": ["MultimodeFilter"],
    "mixer": ["Mixer", "ControlMixer"],
    "sampler": ["Sampler", "NoteSampler"],
    "stereo_output": ["VoiceOutput"],
    "wavetable_oscillator": ["Wavetable"],
}


STAGE_VARIANTS = {
    f"Stage {n}": f"CatalogueStage::Stage{n}" for n in range(2, 12)
}


def playback_class_expr(key, row):
    kind = row["playback_class"]
    stage = row["inert_until_stage"]
    probe = row["probe_refusals"]
    route = row["playback_route"]
    behavior = row["effective_behavior"]
    if kind == "declared_inert":
        if stage not in STAGE_VARIANTS:
            raise ValueError(f"{key}: invalid inert_until_stage {stage!r}")
        if not probe:
            raise ValueError(f"{key}: declared_inert field must be executable")
        if route != f"Declared inert until {stage}" or stage not in behavior:
            raise ValueError(f"{key}: declared_inert playback columns must name {stage}")
        return f"PlaybackClass::DeclaredInert {{ stage: {STAGE_VARIANTS[stage]} }}"
    if stage:
        raise ValueError(f"{key}: inert_until_stage only valid for declared_inert")
    if kind == "played":
        if not probe:
            raise ValueError(f"{key}: played field must be executable")
        if route.startswith(("Unavailable", "Declared inert", "Presentation")):
            raise ValueError(f"{key}: played field has non-played playback_route {route!r}")
        if "changed rendered audio" not in behavior:
            raise ValueError(f"{key}: played field effective_behavior must confirm audio change")
        return "PlaybackClass::Played"
    if kind == "reference":
        if not probe:
            raise ValueError(f"{key}: reference field must be executable")
        if route.startswith(("Unavailable", "Declared inert", "Presentation")):
            raise ValueError(f"{key}: reference field has non-played playback_route {route!r}")
        if "changed rendered audio" not in behavior:
            raise ValueError(f"{key}: reference field effective_behavior must confirm audio change")
        return "PlaybackClass::Reference"
    if kind == "refused":
        if probe:
            if not json.loads(probe):
                raise ValueError(f"{key}: executable refused field must record probe_refusals")
            if route != "Owned-patch default only (alternatives refused)":
                raise ValueError(f"{key}: executable refused field playback_route must state default-only refusal")
            if "accepts only the register default" not in behavior:
                raise ValueError(f"{key}: executable refused field effective_behavior must note single-value refusal")
        else:
            if not route.startswith("Unavailable"):
                raise ValueError(f"{key}: unavailable refused field must start with Unavailable")
        return "PlaybackClass::Refused"
    if kind == "presentation":
        if not probe:
            raise ValueError(f"{key}: presentation field must be executable")
        if not route.startswith("Presentation only") or "unchanged" not in behavior:
            raise ValueError(f"{key}: presentation field playback columns must declare non-audio invariance")
        return "PlaybackClass::Presentation"
    if kind == "observation":
        if probe:
            raise ValueError(f"{key}: observation field is not probed yet")
        if not route.startswith("Unavailable") or "observation" not in route.lower():
            raise ValueError(f"{key}: observation field playback_route must declare unavailable observation setting")
        if "Observation" not in behavior:
            raise ValueError(f"{key}: observation field effective_behavior must classify observation setting")
        return "PlaybackClass::Observation"
    raise ValueError(f"{key}: unknown playback_class {kind!r}")


def quantity(row):
    if row["authored_type"] in TYPES:
        return TYPES[row["authored_type"]]
    if row["native_unit"] == "ratio":
        return "BipolarValue" if float(row["native_min"]) < 0 else "NormalizedValue"
    return QUANTITIES[row["native_unit"]]


def generate_driven(rows):
    modules = {}
    for row in rows:
        if row["moved_range"]:
            modules.setdefault(row["node_variant"], []).append(row)
    note = "// Generated by scripts/generate_v2_parameter_domains.py."
    table, names = [note, "driven! {"], [note, "modules! {"]
    for variant, fields in modules.items():
        kind = "".join(part.capitalize() for part in variant.split("_"))
        kinds = KINDS.get(variant, [kind])
        names.append(f'    {kind} "{variant}" {kinds[0]}')
        settings = []
        for index, row in enumerate(fields):
            key = (variant, row["field_path"])
            low, high = (float(end) for end in row["moved_range"].split(" to "))
            if row["playback_class"] != "played" or not low < high:
                raise ValueError(f"{key}: invalid moved_range")
            # A switch has no native range.
            if low < float(row["native_min"] or 0) or high > float(row["native_max"] or 1):
                raise ValueError(f"{key}: moved_range outside the native range")
            name = row["field_path"].removeprefix("/")
            settings.append(f"        {index} {name}: {quantity(row)}, {low} to {high};")
        for played in kinds:
            table.extend([f"    {played} {{", *settings, "    }"])
    return ["\n".join(lines + ["}"]) + "\n" for lines in (table, names)]


def generate(rows):
    lines = ["// Generated by scripts/generate_v2_parameter_domains.py.", "&["]
    keys = set()
    for row in rows:
        key = (row["node_variant"], row["field_path"])
        if key in keys or not key[1].startswith("/"):
            raise ValueError(key)
        keys.add(key)
        geometry = [row["proposed_min"], row["proposed_max"]]
        if any(geometry) and (not all(geometry) or int(geometry[0]) >= int(geometry[1])):
            raise ValueError(key)
        bounds = [f"Some({int(value)})" if value else "None" for value in geometry]
        text = [row[name] for name in (
            "node_variant", "field_path", "authored_type", "authored_domain", "display_unit",
            "scale", "minimum_reason", "maximum_reason", "core_check", "adapter_check", "playback_route", "effective_behavior", "step_or_precision",
        )]
        args = [json.dumps(value, ensure_ascii=False) for value in text] + bounds
        if row["native_min"]:
            limits = [repr(float(row[key])) for key in ("native_min", "native_max")]
            limits.extend(row[key] for key in ("native_min_inclusive", "native_max_inclusive"))
            if limits[2] not in ("true", "false") or limits[3] not in ("true", "false"):
                raise ValueError(key)
            args.append("Some(NativeRange::new(" + ", ".join(limits) + "))")
        else:
            if any(geometry):
                raise ValueError(key)
            args.append("None")
        probe = row["probe_refusals"]
        if probe:
            tokens = ", ".join(json.dumps(token) for token in json.loads(probe))
            args.append("Some(&[" + tokens + "])")
        else:
            args.append("None")
        args.append(json.dumps(row["native_unit"], ensure_ascii=False))
        factor = int(row["display_units_per_native_unit"])
        if factor not in (1, 10, 64, 100, 360, 1000):
            raise ValueError(f"{key}: unsupported display conversion")
        upper_exclusive = (row["native_max_inclusive"] == "false"
                           and row["proposed_max"]
                           and float(row["proposed_max"]) == factor * float(row["native_max"]))
        args.extend([f"{factor}.0", str(bool(upper_exclusive)).lower()])
        default = row["default_value"]
        if default:
            json.loads(default)
        args.append("Some(" + json.dumps(default) + ")" if default else "None")
        args.append(playback_class_expr(key, row))
        lines.append("    domain!(" + ", ".join(args) + "),")
    lines.append("]")
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    with SOURCE.open() as stream:
        rows = list(csv.DictReader(stream))
    outputs = zip((DEST, DRIVEN, MODULES), [generate(rows), *generate_driven(rows)])
    for path, output in outputs:
        if not args.check:
            path.write_text(output)
        elif not path.exists() or path.read_text() != output:
            parser.exit(1, f"Run scripts/generate_v2_parameter_domains.py: {path} is stale.\n")
