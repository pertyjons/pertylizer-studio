"""Generate the field register, and what every source can move, from the parameter table."""
import argparse
import csv
import json
import math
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
    "bool": "bool", "CarrierRatio": "Ratio", "CompressionRatio": "Ratio",
    "SidFrequencyRegister": "SidFrequencyRegister",
    "SidPulseWidthRegister": "SidPulseWidthRegister",
    "SidSequenceLength": "SidSequenceLength", "SidSequenceRate": "SidSequenceRate",
    "SidWaveformMask": "SidWaveformMask",
    "KeyboardCenter": "MidiNote",
    "ShiftFrequency": "FrequencyOffset", "TimeMultiplier": "EnvelopeTimeScale",
    "EuclideanSteps": "StepCount", "EuclideanPulses": "StepCount",
    "EuclideanRotation": "StepCount", "VocoderOrder": "StepCount",
    "ClockDivideFactor": "StepCount", "ClockDividePhase": "StepCount",
    "AttenuverterScale": "Gain", "GranularScanRate": "Gain",
    "FmIndex": "Gain", "FmOperatorRatio": "Ratio",
    "FmOperatorDetune": "PitchCents", "CombFeedback": "NormalizedValue",
}
# The kinds of the engine that play a module, where there is more than the one named as it is.
KINDS = {
    "amplifier": ["VoiceAmplifier"],
    "envelope": ["Envelope", "AuxEnvelope"],
    "filter": ["MultimodeFilter"],
    "mixer": ["Mixer", "ControlMixer"],
    "mod_matrix": ["ModulationAmount"],
    "sampler": ["Sampler", "NoteSampler"],
    "stereo_output": ["VoiceOutput"],
    "wavetable_oscillator": ["Wavetable"],
}
# How many entries the engine keeps of each list. A row of a Mod Matrix is a node of its own.
LISTS = {
    "bands": 6,
    "frequency_steps": 16,
    "input_levels": 8,
    "ops": 4,
    "segments": 16,
    "waveform_steps": 16,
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
        if route.startswith(("Unavailable", "Declared inert")):
            raise ValueError(f"{key}: played field has non-played playback_route {route!r}")
        if "changed rendered audio" not in behavior:
            raise ValueError(f"{key}: played field effective_behavior must confirm audio change")
        return "PlaybackClass::Played"
    if kind == "reference":
        if not probe:
            raise ValueError(f"{key}: reference field must be executable")
        if route.startswith(("Unavailable", "Declared inert")):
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


def key_of(row):
    """The name of a setting in a lane or a route, where `*` is the number of an entry."""
    path = row["field_path"]
    if ("*" in path) != bool(row["key"]) or row["key"].count("*") > 1 or path.count("*") > 1:
        raise ValueError(f"{path}: a setting in a list needs a key with the same number")
    return row["key"] or path.removeprefix("/")


def places(row):
    """Each name that the engine has for a setting, and where its record keeps it."""
    head, star, tail = row["field_path"].removeprefix("/").partition("/*")
    if not star:
        return [(head, head)]
    if head not in LISTS:
        return [(tail.removeprefix("/"),) * 2]
    member = tail.replace("/", ".")
    return [(key_of(row).replace("*", str(entry + 1)), f"{head}[{entry}]{member}")
            for entry in range(LISTS[head])]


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
        for row in fields:
            key = (variant, row["field_path"])
            low, high = (float(end) for end in row["moved_range"].split(" to "))
            if row["playback_class"] != "played" or not low < high:
                raise ValueError(f"{key}: invalid moved_range")
            # A switch has no native range.
            if low < float(row["native_min"] or 0) or high > float(row["native_max"] or 1):
                raise ValueError(f"{key}: moved_range outside the native range")
            settings.extend(f"        {{}} {name} ({place}): {quantity(row)}, {low} to {high};"
                            for name, place in places(row))
        # ControlIndex::driven(u8) maps 0..=125 to 128..=253; 254 is fade-out and 255 is reset.
        if len(settings) > 126:
            raise ValueError(f"{variant}: {len(settings)} driven controls exceed ControlIndex::driven limit of 126")
        settings = [line.format(index) for index, line in enumerate(settings)]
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
        if any(geometry):
            if not all(geometry):
                raise ValueError(key)
            low, high = float(geometry[0]), float(geometry[1])
            if not (math.isfinite(low) and math.isfinite(high)) or low >= high:
                raise ValueError(key)
        bounds = [f"Some({repr(float(value))})" if value else "None" for value in geometry]
        text = [row["node_variant"], row["field_path"], key_of(row)]
        text += [row[name] for name in (
            "authored_type", "authored_domain", "display_unit",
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
        if factor not in (1, 64, 100, 360, 1000):
            raise ValueError(f"{key}: unsupported display conversion")
        upper_exclusive = (row["native_max_inclusive"] == "false"
                           and row["proposed_max"]
                           and float(row["proposed_max"]) == factor * float(row["native_max"]))
        args.extend([f"{factor}.0", str(bool(upper_exclusive)).lower()])
        # A list has one for each entry, and the last for the rest.
        defaults = row["default_value"].split("|") if row["default_value"] else []
        if len(defaults) > 1 and "*" not in key[1]:
            raise ValueError(f"{key}: more than one default")
        for default in defaults:
            json.loads(default)
        entries = LISTS.get(key[1].removeprefix("/").partition("/*")[0], len(defaults))
        defaults += defaults[-1:] * (entries - len(defaults))
        args.append("&[" + ", ".join(json.dumps(default) for default in defaults) + "]")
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
