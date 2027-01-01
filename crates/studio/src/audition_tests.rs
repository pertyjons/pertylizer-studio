use crate::{
    document::{Error, open_core},
    song::Song,
};
use perty_core::{
    midi::{MidiChannel, MidiNote},
    units::DeviceSampleRate,
};
use perty_engine::host::live::UpdateVersion;
use perty_project::{
    authoring::revision::ProjectSnapshot,
    identity::{InstrumentId, NodeId},
};
use perty_render::owned_patch::jobs::{
    LiveParameterTarget, ParameterValue,
    audition::{Audition, CutoffControls},
};
use serde_json::{Value, json};

pub(crate) fn prepare(snapshot: &ProjectSnapshot) -> Result<Audition, Error> {
    Ok(Audition::prepare(
        snapshot,
        InstrumentId::try_from(23)?,
        MidiNote::new(69)?,
        DeviceSampleRate::DVD_QUALITY,
        CutoffControls::Required(NodeId::try_from(43)?),
    )?)
}

use crate::song::saw_project;

fn set_cutoff(plan: &mut Audition, node: NodeId, hertz: f32) -> Result<UpdateVersion, Error> {
    let target = LiveParameterTarget::filter_cutoff(node);
    Ok(plan.set_parameter(&target, ParameterValue::new(hertz)?)?)
}

fn snapshot(project: Value) -> Result<ProjectSnapshot, Error> {
    Ok(open_core(serde_json::from_value(project)?, Default::default())?.snapshot())
}
#[test]
fn connection_lab_plays_and_releases() -> Result<(), Error> {
    let mut lab = Song::connection_lab()?;
    let reason = prepare(&lab.core.snapshot())
        .err()
        .ok_or("disconnected source")?;
    assert!(
        reason.to_string().contains("Connect the oscillator"),
        "{reason}"
    );
    let cable = lab.case.take().ok_or("case")?.cable;
    lab.connect(cable)?;
    let snapshot = lab.core.snapshot();
    let mut preview = prepare(&snapshot)?;
    assert_eq!(preview.voices().get(), 16);
    assert_eq!(
        snapshot.document().data().instruments[0]
            .performance
            .max_voices
            .as_u32(),
        16
    );
    let mut pcm = [0.; 512];
    preview.press()?;
    preview.render(&mut pcm)?;
    assert!(pcm.iter().any(|v| v.abs() > 0.001));
    preview.release()?;
    preview.render(&mut pcm)?;
    assert!(preview.released());
    Ok(())
}

#[test]
fn unplaced_patch_changes_cutoff_and_rings_out() -> Result<(), Error> {
    let snapshot = snapshot(saw_project()?)?;
    let render = |edit: bool, block: usize| -> Result<Vec<f32>, Error> {
        let mut preview = prepare(&snapshot)?;
        let mut pcm = vec![0.; 48_000 * 2 * 3];
        preview.press()?;
        let mut version = None;
        for (second, chunk) in pcm.chunks_mut(96_000).enumerate() {
            if second == 1 && edit {
                version = Some(set_cutoff(&mut preview, NodeId::try_from(43)?, 800.)?);
            }
            if second == 2 {
                preview.release()?;
            }
            for part in chunk.chunks_mut(block * 2) {
                preview.render(part)?;
            }
        }
        assert!(preview.released());
        assert_eq!(
            preview.applied_parameter(&LiveParameterTarget::filter_cutoff(NodeId::try_from(43)?)),
            version
        );
        Ok(pcm)
    };
    let edited = render(true, 256)?;
    let original = render(false, 256)?;
    assert_eq!(edited, render(true, 113)?);
    assert_eq!(edited[..96000], original[..96000]);
    let energy = |pcm: &[f32]| pcm.iter().map(|s| s * s).sum::<f32>();
    assert!(energy(&edited[192000..196800]) > 0.01);
    assert!(edited[240000..].iter().all(|v| v.abs() < 1e-6));
    // Compare the fifth harmonic over 110 complete A4 periods on the left channel.
    let harmonic = |pcm: &[f32]| {
        let mut re = 0.;
        let mut im = 0.;
        for (frame, sample) in (0..12_000).zip(pcm[144_000..168_000].iter().step_by(2)) {
            let phase = std::f64::consts::TAU * 2200. * f64::from(frame) / 48_000.;
            re += f64::from(*sample) * phase.cos();
            im += f64::from(*sample) * phase.sin();
        }
        re.hypot(im)
    };
    assert!(harmonic(&edited) < harmonic(&original) * 0.5);
    Ok(())
}

#[test]
fn rapid_tap_and_retrigger_do_not_leak_a_hold() -> Result<(), Error> {
    let mut preview = prepare(&snapshot(saw_project()?)?)?;
    let mut pcm = [0.; 512];
    preview.press()?;
    assert!(
        preview
            .press_key(
                MidiChannel::CH1,
                MidiNote::new(72)?,
                perty_render::owned_patch::jobs::MidiVelocityByte::MAX
            )
            .is_err()
    );
    preview.release()?;
    assert!(preview.press().is_err());
    preview.render(&mut pcm)?;
    assert!(preview.released());
    for key in [69, 72, 69] {
        preview.press_key(
            MidiChannel::CH1,
            MidiNote::new(key)?,
            perty_render::owned_patch::jobs::MidiVelocityByte::MAX,
        )?;
        preview.render(&mut pcm)?;
        assert!(pcm.iter().any(|v| v.abs() > 0.001));
        preview.release()?;
        preview.render(&mut pcm)?;
        assert!(preview.released());
    }
    Ok(())
}

#[test]
fn native_preview_matches_an_equivalent_neutral_track() -> Result<(), Error> {
    use perty_project::automation::SongTick;
    let mut p: Value = serde_json::from_str(include_str!(
        "../../project/tests/fixtures/studio_connection.json"
    ))?;
    let mut project = saw_project()?;
    project["tracks"] = p["project"]["tracks"].take();
    project["placements"] = p["project"]["placements"].take();
    let pattern = &mut project["patterns"][0];
    pattern["note_graph"] = Value::Null;
    pattern["notes"][0]["note_graph"] = Value::Null;
    pattern["notes"][0]["duration"] = json!(512);
    let s = snapshot(project)?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("song.ptz.zip");
    let wav = dir.path().join("track.wav");
    save_fixture(&s, &file)?;
    crate::cli::render_file(
        &file,
        &wav,
        DeviceSampleRate::DVD_QUALITY,
        SongTick::new(960),
    )?;
    let data = std::fs::read(wav)?;
    let offset = data
        .windows(4)
        .position(|w| w == b"data")
        .ok_or("missing audio")?
        + 8;
    let reference = &data[offset..];
    let mut pcm = vec![0.; reference.len() / 4];
    let mut preview = prepare(&s)?;
    // ADR-0001 primes both outputs with one silent quantum before musical time zero.
    let (prime, song) = pcm.split_at_mut(2 * usize::try_from(perty_engine::time::QUANTUM_FRAMES)?);
    preview.render(prime)?;
    assert!(prime.iter().all(|s| *s == 0.));
    preview.press()?;
    // 512 ticks at 120 bpm and 960 PPQ = 12,800 frames at 48 kHz.
    let (held, released) = song.split_at_mut(12_800 * 2);
    for block in held.chunks_mut(512) {
        preview.render(block)?;
    }
    preview.release()?;
    for block in released.chunks_mut(512) {
        preview.render(block)?;
    }
    assert!(preview.released());
    assert!(pcm.iter().any(|v| v.abs() > 0.001));

    for (i, (a, b)) in pcm.iter().zip(reference.as_chunks::<4>().0).enumerate() {
        assert_eq!(a.to_le_bytes(), *b, "sample {i} of {}", pcm.len());
    }
    Ok(())
}

#[test]
fn rejects_unsupported_instrument_settings() -> Result<(), Error> {
    let project = saw_project()?;
    for (field, value, reason) in [
        ("transpose", json!(70.0), "Transposed"),
        ("key_range", json!({"low":0,"high":68}), "range"),
    ] {
        let mut p = project.clone();
        p["instruments"][0]["performance"][field] = value;
        let err = prepare(&snapshot(p)?).err().ok_or("unexpected success")?;
        assert!(err.to_string().contains(reason), "{err}");
    }
    // Single-voice, mono, legato, and voice-stealing instruments are now supported in preview.
    for (field, value) in [
        ("max_voices", json!(1)),
        ("allocation_mode", json!("mono")),
        ("allocation_mode", json!("legato")),
        ("stealing_strategy", json!("oldest")),
        ("stealing_strategy", json!("quietest")),
        ("stealing_strategy", json!("lowest_priority")),
        ("stealing_strategy", json!("same_note")),
    ] {
        let mut p = project.clone();
        p["instruments"][0]["performance"][field] = value;
        let mut preview = prepare(&snapshot(p)?)?;
        let mut pcm = [0.; 512];
        preview.press()?;
        preview.render(&mut pcm)?;
        assert!(pcm.iter().any(|v| v.abs() > 0.001));
        preview.release()?;
        preview.render(&mut pcm)?;
        assert!(preview.released());
    }
    Ok(())
}

#[test]
fn release_waits_for_the_next_unrendered_quantum() -> Result<(), Error> {
    let mut preview = prepare(&snapshot(saw_project()?)?)?;
    preview.press()?;
    preview.render(&mut [0.; 2])?;
    preview.release()?;
    preview.render(&mut [0.; 126])?;
    assert!(!preview.released());
    preview.render(&mut [0.; 2])?;
    assert!(preview.released());
    Ok(())
}

pub(crate) fn save_fixture(s: &ProjectSnapshot, file: &std::path::Path) -> Result<(), Error> {
    use perty_project::{
        archive::{self, ArchiveLimits},
        format::PublicationId,
    };
    archive::encode(
        &mut std::fs::File::create_new(file)?,
        s.document(),
        s.assets(),
        PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT,
    )?;

    Ok(())
}

#[test]
fn headless_clip_uses_the_named_instrument_and_preserves_existing_files() -> Result<(), Error> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("unplaced.ptz.zip");
    let wav = dir.path().join("note.wav");
    save_fixture(&snapshot(saw_project()?)?, &file)?;
    let key = MidiNote::new(69)?;
    let id = InstrumentId::try_from(23)?;
    let unknown =
        crate::cli::audition_file(&file, InstrumentId::try_from(24)?, key, &wav).unwrap_err();
    assert!(
        unknown.to_string().contains("Unknown instrument 24"),
        "{unknown}"
    );
    assert!(!wav.exists());
    crate::cli::audition_file(&file, id, key, &wav)?;
    let data = std::fs::read(&wav)?;
    assert_eq!(&data[..4], b"RIFF");
    assert_eq!(&data[8..12], b"WAVE");
    assert!(data.len() > 96_000 * 2 * 4);
    let collision = crate::cli::audition_file(&file, id, MidiNote::new(64)?, &wav).unwrap_err();
    assert!(matches!(
        collision.downcast_ref(),
        Some(perty_render::owned_patch::jobs::JobError::Io(error))
            if error.kind() == std::io::ErrorKind::AlreadyExists
    ));
    assert_eq!(std::fs::read(&wav)?, data);
    Ok(())
}

#[test]
fn refuses_a_wrong_cutoff_target_and_out_of_band_pitch() -> Result<(), Error> {
    let lab = Song::connection_lab()?;
    let mut p = saw_project()?;
    p["tunings"] = serde_json::to_value(&lab.core.snapshot().document().data().tunings)?;
    let s = snapshot(p)?;
    let prepare_key = |key, filter| -> Result<Audition, Error> {
        Ok(Audition::prepare(
            &s,
            InstrumentId::try_from(23)?,
            MidiNote::new(key)?,
            DeviceSampleRate::DVD_QUALITY,
            CutoffControls::Required(NodeId::try_from(filter)?),
        )?)
    };
    assert!(
        prepare_key(69, 42)
            .err()
            .ok_or("accepted oscillator")?
            .to_string()
            .contains("Cutoff target must be an instrument filter")
    );
    assert!(
        prepare_key(75, 43)
            .err()
            .ok_or("accepted pitch")?
            .to_string()
            .contains("Tuned key reaches or exceeds Nyquist")
    );
    let mut cancelled = prepare_key(69, 43)?;
    cancelled.press()?;
    cancelled.release()?;
    cancelled.interrupt()?;
    let mut pending_off = prepare_key(69, 43)?;
    pending_off.press()?;
    pending_off.render(&mut [0.; 512])?;
    pending_off.release()?;
    pending_off.interrupt()?;
    let mut preview = prepare_key(69, 43)?;
    assert!(set_cutoff(&mut preview, NodeId::try_from(43)?, 24_000.).is_err());
    Ok(())
}

#[test]
fn oversized_render_leaves_pending_edges_for_retirement() -> Result<(), Error> {
    let project = snapshot(saw_project()?)?;
    for explicit in [true, false] {
        let mut preview = prepare(&project)?;
        preview.press()?;
        preview.release()?;
        assert!(preview.render(&mut [0.; 514]).is_err());
        assert!(!preview.released());
        if explicit {
            preview.interrupt()?;
        } else {
            drop(preview);
        }
    }
    Ok(())
}

pub(crate) fn two_filters() -> Result<Value, Error> {
    extend_filter_chain(1)
}

fn extend_filter_chain(additional: usize) -> Result<Value, Error> {
    let mut project = saw_project()?;
    let graph = &mut project["instruments"][0]["patch"]["graph"];
    let nodes = graph["nodes"].as_array_mut().ok_or("nodes")?;
    let mut second = nodes
        .iter()
        .find(|node| node["id"] == "43")
        .ok_or("filter")?
        .clone();
    let mut previous = "43".to_owned();
    let mut high = 54;
    for _ in 0..additional {
        let id = (high + 1).to_string();
        high += 2;
        second["id"] = json!(id);
        graph["nodes"]
            .as_array_mut()
            .ok_or("nodes")?
            .push(second.clone());
        graph["edges"].as_array_mut().ok_or("edges")?.push(
            json!({"id": high.to_string(), "from":{"node":previous,"port":"out"},"to":{"node":id,"port":"in"}}));
        previous = id;
    }
    let output = graph["edges"]
        .as_array_mut()
        .ok_or("edges")?
        .iter_mut()
        .find(|edge| edge["id"] == "49")
        .ok_or("filter output")?;
    output["from"]["node"] = json!(previous);
    project["allocation"]["high_water"] = json!(high.to_string());
    Ok(project)
}

#[test]
fn separate_filters_confirm_their_own_latest_versions() -> Result<(), Error> {
    let project = two_filters()?;
    let mut plan = Audition::prepare(
        &snapshot(project)?,
        InstrumentId::try_from(23)?,
        MidiNote::new(69)?,
        DeviceSampleRate::DVD_QUALITY,
        CutoffControls::Available,
    )?;
    assert_eq!(plan.cutoff_warning(), None);
    let a = NodeId::try_from(43)?;
    let b = NodeId::try_from(55)?;
    plan.press()?;
    let first = set_cutoff(&mut plan, a, 700.)?;
    let other = set_cutoff(&mut plan, b, 900.)?;
    let latest = set_cutoff(&mut plan, a, 1200.)?;
    assert!(first < other && other < latest);
    assert_eq!(
        plan.applied_parameter(&LiveParameterTarget::filter_cutoff(a)),
        None
    );
    plan.render(&mut [0.; 480])?;
    assert_eq!(
        plan.applied_parameter(&LiveParameterTarget::filter_cutoff(a)),
        Some(latest)
    );
    assert_eq!(
        plan.applied_parameter(&LiveParameterTarget::filter_cutoff(b)),
        Some(other)
    );
    plan.release()?;
    plan.render(&mut [0.; 480])?;
    assert!(plan.released());
    Ok(())
}

pub(crate) fn spare_filters() -> Result<Value, Error> {
    let mut project = saw_project()?;
    let nodes = project["instruments"][0]["patch"]["graph"]["nodes"]
        .as_array_mut()
        .ok_or("nodes")?;
    let mut spare = nodes
        .iter()
        .find(|node| node["id"] == "43")
        .ok_or("filter")?
        .clone();
    for id in ["56", "55"] {
        spare["id"] = json!(id);
        nodes.push(spare.clone());
    }
    project["allocation"]["high_water"] = json!("56");
    Ok(project)
}

#[test]
fn unavailable_filters_are_reported_without_disabling_notes() -> Result<(), Error> {
    let project = snapshot(spare_filters()?)?;
    let refused = Audition::prepare(
        &project,
        InstrumentId::try_from(23)?,
        MidiNote::A4,
        DeviceSampleRate::DVD_QUALITY,
        CutoffControls::Required(NodeId::try_from(55)?),
    )
    .err()
    .ok_or("accepted disconnected cutoff")?;
    assert!(
        refused
            .to_string()
            .contains("Filter cutoff unavailable in this patch")
    );
    let mut plan = Audition::prepare(
        &project,
        InstrumentId::try_from(23)?,
        MidiNote::new(69)?,
        DeviceSampleRate::DVD_QUALITY,
        CutoffControls::Available,
    )?;
    let warning = plan.cutoff_warning().ok_or("no warning")?;
    assert!(warning.ends_with("55, 56"), "{warning}");
    plan.press()?;
    let mut buffer = [0.; 480];
    plan.render(&mut buffer)?;
    assert!(buffer.iter().any(|sample| *sample != 0.));
    plan.release()?;
    plan.render(&mut buffer)?;
    assert!(plan.released());
    Ok(())
}

#[test]
fn an_instrument_with_very_many_controls_plays() -> Result<(), Error> {
    let mut project = extend_filter_chain(39)?;
    project["instruments"][0]["performance"]["max_voices"] = json!(2);
    let s = snapshot(project)?;
    let _plan = Audition::prepare(
        &s,
        InstrumentId::try_from(23)?,
        MidiNote::A4,
        DeviceSampleRate::DVD_QUALITY,
        CutoffControls::Available,
    )?;
    Ok(())
}
