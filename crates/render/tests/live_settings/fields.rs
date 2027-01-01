//! Which fields of the modules change under a sounding note, and how hard the step is.
use super::*;
use perty_core::{midi::MidiNote, units::DeviceSampleRate};
use perty_project::authoring::{
    operations::{
        ApplicationCore, ApplicationLimits, AtomicEdit, DocumentByteCount, HistoryByteCount,
        HistoryUnitCount, OperationCount, PreparationByteCount, RetainedAssetByteCount,
    },
    parameter_fields::{ParameterOwner, nodes},
};
use perty_project::{assets::CanonicalAssets, document::ProjectCandidate};
use perty_render::owned_patch::jobs::audition::{Audition, LiveControls};
use serde_json::Value;
use std::collections::BTreeMap;

const RATE: DeviceSampleRate = DeviceSampleRate::DVD_QUALITY;

pub(super) fn service(path: &PathBuf) -> Result<ApplicationCore, Box<dyn std::error::Error>> {
    let bytes = fs::read(path)?;
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT)?
    else {
        return Err("not a native project".into());
    };
    editable(document.into_candidate(), assets)
}

/// The song as an editor holds it.
pub(super) fn editable(
    song: ProjectCandidate,
    assets: CanonicalAssets,
) -> Result<ApplicationCore, Box<dyn std::error::Error>> {
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1)).open(song, assets)?;
    let limits = ApplicationLimits {
        operations: OperationCount::new(64),
        document_bytes: DocumentByteCount::new(1 << 30),
        history_units: HistoryUnitCount::new(1 << 14),
        history_bytes: HistoryByteCount::new(1 << 40),
        restoration_bytes: HistoryByteCount::new(1 << 40),
        retained_asset_bytes: RetainedAssetByteCount::new(1 << 30),
        preparation_bytes: PreparationByteCount::new(1 << 30),
    };
    Ok(ApplicationCore::new(owner, limits)?)
}

/// Another value than the one the field has.
fn other(field: &Value) -> Option<Value> {
    let now = &field["native_value"];
    if let Some(on) = now.as_bool() {
        return Some(Value::Bool(!on));
    }
    if let Some(choices) = field["choices"].as_array().filter(|c| !c.is_empty()) {
        // A choice is its token and its label.
        let values = choices.iter().map(|c| c.get(0).unwrap_or(c));
        return values.into_iter().find(|value| *value != now).cloned();
    }
    let value = now.as_f64()?;
    let bounds = &field["native_bounds"];
    let bound = |name: &str| bounds[name].as_f64().or_else(|| field[name].as_f64());
    let (low, high) = (bound("minimum")?, bound("maximum")?);
    // A twentieth of the range is one quick movement of the mouse.
    let away = if high - low < 1e6 {
        (high - low) / 20.0
    } else {
        (value.abs() / 10.0).max(0.1)
    };
    let away = if value < low + (high - low) / 2.0 {
        away
    } else {
        -away
    };
    Some(if now.is_f64() {
        serde_json::json!(value + away)
    } else {
        serde_json::json!((value + away.signum() * away.abs().ceil()) as i64)
    })
}

/// The hardest step between two neighbouring frames.
pub(super) fn step(pcm: &[f32]) -> f32 {
    let pairs = pcm.iter().zip(pcm.iter().skip(2));
    pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
#[ignore = "a measurement; run in release with --ignored --nocapture"]
fn fields_that_change_under_a_note() -> Test {
    let mut found: BTreeMap<(String, String), (bool, String)> = BTreeMap::new();
    let mut paths = bundled("assets/examples/native-projects")?;
    paths.extend(bundled("fixtures/native-projects")?);
    for path in paths {
        let Ok(mut service) = service(&path) else {
            continue;
        };
        let before = service.snapshot();
        let data = before.document().data();
        for (graph, node, owner) in nodes(before.document()) {
            let ParameterOwner::Native(definition) = owner else {
                continue;
            };
            let Some(instrument) = data
                .instruments
                .iter()
                .find(|i| i.patch.graph.id == graph || i.channel.inserts.id == graph)
            else {
                continue;
            };
            let kind = serde_json::to_value(definition)?;
            let kind = kind.as_object().and_then(|o| o.keys().next().cloned());
            let kind = kind.unwrap_or_default();
            for field in owner.descriptors()? {
                let at = field["path"].as_str().unwrap_or_default().to_owned();
                let key = (kind.clone(), at.clone());
                if found.get(&key).is_some_and(|(taken, _)| *taken) {
                    continue;
                }
                let Some(value) = other(&field) else {
                    found.insert(key, (false, "not varied here".into()));
                    continue;
                };
                let mut set = |value: &Value| -> Result<bool, Box<dyn std::error::Error>> {
                    let revision = service.snapshot().revision();
                    let operation = owner.operation(node, &at, &value.to_string())?;
                    let _done =
                        service.execute(revision.expected(), AtomicEdit::single(operation))?;
                    Ok(service.snapshot().revision() != revision)
                };
                let old = field["native_value"].clone();
                let changed = set(&value);
                if !matches!(changed, Ok(true)) {
                    found.insert(key, (false, format!("the project refuses {value}")));
                    continue;
                }
                let after = service.snapshot();
                let result = sound(&before, &after, instrument.id);
                let mut set_back = || -> Test {
                    let revision = service.snapshot().revision();
                    let operation = owner.operation(node, &at, &old.to_string())?;
                    let _done =
                        service.execute(revision.expected(), AtomicEdit::single(operation))?;
                    Ok(())
                };
                set_back()?;
                match result {
                    Ok(step) => found.insert(key, (true, step)),
                    // A project that cannot play says nothing about the field.
                    Err(reason) if reason.to_string().contains("cannot be played") => {
                        found
                            .entry(key)
                            .or_insert((false, "in no playable song".into()));
                        None
                    }
                    Err(reason) => found.insert(key, (false, reason.to_string())),
                };
            }
        }
    }
    let taken = found.values().filter(|(taken, _)| *taken).count();
    for ((kind, path), (taken, text)) in &found {
        println!(
            "{}\t{kind}{path}\t{text}",
            if *taken { "taken" } else { "-" }
        );
    }
    println!("{taken} of {} fields change under a note", found.len());
    Ok(())
}

/// Plays a note over the change. Returns the step at the change against the hardest step
/// of the sound before and after it.
fn sound(
    before: &ProjectSnapshot,
    after: &ProjectSnapshot,
    instrument: perty_project::identity::InstrumentId,
) -> Result<String, Box<dyn std::error::Error>> {
    let mut playing = Audition::prepare(
        before,
        instrument,
        MidiNote::new(57)?,
        RATE,
        LiveControls::On,
    )?;
    playing.press()?;
    let render = |playing: &mut Audition, frames: usize| {
        let mut pcm = vec![0.0; frames * 2];
        for block in pcm.chunks_mut(512) {
            playing.render(block)?;
        }
        Ok::<_, JobError>(pcm)
    };
    let first = render(&mut playing, 9_728)?;
    playing.change_settings(after)?;
    let change = render(&mut playing, 256)?;
    let second = render(&mut playing, 9_728)?;
    let mut edge = first[first.len() - 2..].to_vec();
    edge.extend(change);
    let usual = step(&first[9_728..]).max(step(&second[9_728..]));
    Ok(format!("{:.4}\t{:.4}", step(&edge), usual))
}
