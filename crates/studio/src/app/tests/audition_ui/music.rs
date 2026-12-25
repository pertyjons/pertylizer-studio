//! Local MCP-05 exercise through the Studio operation adapter and native V2 jobs.
//! No audio device, external MCP connection or V1 project is involved.
use super::wav_pcm;
use crate::{
    app::phrase::{BAR, Bar, Tone},
    document::Error,
    song::Song,
};
use perty_core::{DeviceSampleRate, Hertz, MidiNote};
use perty_project::{
    authoring::{
        jobs::{InputIdentity, JobId, JobState},
        operations::{AtomicEdit, HistoryDirection, PatternTarget, ProjectOperation},
        revision::ProjectRevision,
        symbolic::{AuthoredNoteCount, ChordQuality, SymbolicLimits, analyze_pattern},
    },
    automation::SongTick,
    identity::NodeId,
    note_grid::PitchClass,
    notes::{ClipTick, TickSpan},
    patterns::ClipLength,
};
use std::{
    cell::RefCell,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

const RATE: DeviceSampleRate = DeviceSampleRate::DVD_QUALITY;
const WINDOW: usize = 12_000;

fn compose() -> Result<Song, Error> {
    let mut lab = Song::connection_lab()?;
    let cable = lab.case.take().ok_or("Missing oscillator cable")?.cable;
    lab.connect(cable)?;
    let mut project = lab.core.snapshot().document().candidate();
    // Use Studio's chromatic tuning with the lab's sine patch and neutral track.
    project.tunings = serde_json::from_value(crate::song::saw_project()?["tunings"].take())?;
    let [pattern] = project.patterns.as_mut_slice() else {
        return Err("Expected one pattern".into());
    };
    let id = pattern.id;
    pattern.length = ClipLength::try_from(BAR.as_u64())?;
    pattern.notes.clear();
    pattern.note_order.clear();
    pattern.note_graph = None;
    let mut song = Song::of(project)?;
    let mut edits = Vec::new();
    for (tick, key) in [(0, 69), (960, 72), (1920, 64)] {
        let tone = Tone {
            velocity: perty_project::notes::NoteVelocity::new(
                perty_project::sampling::UnitValue::MAX,
            ),
            start: ClipTick::new(tick),
            length: TickSpan::new(720),
            pitch: MidiNote::new(key)?,
        };
        edits.push(ProjectOperation::AddNote {
            pattern: PatternTarget::Existing(id),
            draft: tone.draft(),
        });
    }
    song.apply_all(AtomicEdit::new(edits))?;
    let snapshot = song.core.snapshot();
    let bar = Bar::read(&snapshot, id)?;
    assert_eq!(bar.notes.len(), 3);
    let analysis = analyze_pattern(
        &snapshot,
        id,
        SymbolicLimits {
            notes: AuthoredNoteCount::new(16),
        },
    )?;
    assert_eq!(analysis.revision(), snapshot.revision());
    assert_eq!(analysis.pattern(), id);
    assert_eq!(analysis.note_count().get(), 3);
    let root = PitchClass::try_from(9)?;
    assert!(
        analysis
            .chord_candidates()
            .iter()
            .any(|c| c.root == root && c.quality == ChordQuality::Minor)
    );
    Ok(song)
}

fn start(song: &Song, path: &Path) -> Result<(JobId, ProjectRevision), Error> {
    let revision = song.core.snapshot().revision();
    let job = song
        .core
        .render_wav(path, revision.expected(), RATE, SongTick::new(BAR.as_u64()))?;
    Ok((job, revision))
}

fn finish(song: &Song, path: &Path, job: (JobId, ProjectRevision)) -> Result<Vec<u8>, Error> {
    let workspace = &song.core.workspace;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = workspace.render_status()?;
        assert_eq!(status.id, job.0);
        assert_eq!(status.input, InputIdentity::Canonical(job.1));
        if status.joined {
            assert_eq!(
                status.state,
                JobState::Succeeded,
                "{:?}",
                status.diagnostics
            );
            break;
        }
        assert!(Instant::now() < deadline, "WAV job timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
    workspace.forget_render()?;
    wav_pcm(&std::fs::read(path)?)
}

// Magnitude of a single Hann-windowed Fourier component in the held tone.
fn magnitude(samples: &[f64; WINDOW], frequency: Hertz) -> f64 {
    let span = f64::from(u32::try_from(WINDOW - 1).expect("Fixed analysis window"));
    let step = std::f64::consts::TAU * f64::from(frequency.as_f32()) / RATE.as_f64();
    let (mut re, mut im) = (0., 0.);
    for (frame, sample) in (0..).zip(samples) {
        let t = f64::from(frame);
        let window = 0.5 - 0.5 * (std::f64::consts::TAU * t / span).cos();
        let (sin, cos) = (step * t).sin_cos();
        re += sample * window * cos;
        im += sample * window * sin;
    }
    re.hypot(im) * 4. / span
}

fn analyze(pcm: &[u8], reference: Hertz) -> Result<(), Error> {
    // At 120 BPM the notes begin half a second apart. Skip the first
    // 62.5 ms of each 375 ms gate, including the initial silent quantum.
    let (frames, tail) = pcm.as_chunks::<8>();
    assert!(tail.is_empty());
    assert_eq!(frames.len(), 96_000);
    // The mono oscillator feeds both channels at center pan.
    let mut mono = Vec::with_capacity(frames.len());
    for frame in frames {
        assert_eq!(&frame[..4], &frame[4..]);
        let sample = f32::from_le_bytes(frame[..4].try_into()?);
        assert!(sample.is_finite() && sample.abs() < 1.);
        mono.push(f64::from(sample));
    }
    assert!(mono[72_000..].iter().all(|v| v.abs() < 1e-6));
    for (beat, semitones) in [0_i8, 3, -5].into_iter().enumerate() {
        let expected = Hertz::new(reference.as_f32() * 2_f32.powf(f32::from(semitones) / 12.))?;
        let onset = beat * 24_000;
        let start = onset + 3_000;
        let samples: &[f64; WINDOW] = mono[start..start + WINDOW].try_into()?;
        assert!(
            mono[onset + 21_000..onset + 23_000]
                .iter()
                .all(|v| v.abs() < 1e-6)
        );
        let peak = samples.iter().copied().map(f64::abs).fold(0., f64::max);
        let rms =
            (samples.iter().map(|x| x * x).sum::<f64>() / f64::from(u32::try_from(WINDOW)?)).sqrt();
        assert!(rms > 0.001 && peak < 1.0);
        let mut crossings = Vec::new();
        for (index, pair) in (0..).zip(samples.windows(2)) {
            if pair[0] <= 0. && pair[1] > 0. {
                crossings.push(f64::from(index) - pair[0] / (pair[1] - pair[0]));
            }
        }
        assert!(crossings.len() >= 2);
        let first = crossings.first().ok_or("No rising zero crossing")?;
        let last = crossings.last().ok_or("No final crossing")?;
        let measured =
            f64::from(u32::try_from(crossings.len() - 1)?) * RATE.as_f64() / (last - first);
        let fundamental = magnitude(samples, expected);
        let second = magnitude(samples, Hertz::new(2. * expected.as_f32())?);
        let third = magnitude(samples, Hertz::new(3. * expected.as_f32())?);
        eprintln!(
            "beat {beat} expected {expected:?} measured {measured:.4} Hz peak {peak:.5} rms {rms:.5} fundamental {fundamental:.5} second {second:.5} third {third:.5}"
        );
        assert!((measured - f64::from(expected.as_f32())).abs() < 0.1);
        assert!(fundamental > rms && second.max(third) < 0.05 * fundamental);
    }
    Ok(())
}

#[test]
fn captured_phrase_follows_mcp_frequency_and_undo() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(compose()?));
    let dir = tempfile::tempdir()?;
    let original = dir.path().join("original.wav");
    let edited = dir.path().join("edited.wav");
    let restored = dir.path().join("restored.wav");
    let first = start(&owner.borrow(), &original)?;
    let node = NodeId::try_from(42_u64)?;
    let receipt = crate::mcp::write_for_test(owner.clone(), node, "/frequency", "512.5")?;
    let second = owner.borrow().core.snapshot().revision();
    assert_ne!(first.1, second);
    assert_eq!(receipt["revision"], second.to_string());
    let a = finish(&owner.borrow(), &original, first)?;
    analyze(&a, Hertz::A4)?;
    let changed = start(&owner.borrow(), &edited)?;
    assert_eq!(changed.1, second);
    let b = finish(&owner.borrow(), &edited, changed)?;
    analyze(&b, Hertz::new(512.5)?)?;
    assert_ne!(a, b);
    owner
        .borrow_mut()
        .core
        .change_history(second.expected(), HistoryDirection::Undo)?;
    let undo = start(&owner.borrow(), &restored)?;
    assert_ne!(undo.1, first.1);
    assert_ne!(undo.1, second);
    let c = finish(&owner.borrow(), &restored, undo)?;
    assert!(a == c, "Undo changed the rendered PCM");
    analyze(&c, Hertz::A4)?;
    Ok(())
}

#[test]
fn studio_inspects_and_edits_while_preview_waits_for_cancellation() -> super::TestResult {
    use super::{Lab, app_error, ui_pilot, within};
    use perty_render::owned_patch::jobs::ArrangementPreview;
    use std::sync::mpsc::sync_channel;

    let mut lab = Lab::mount(compose().map_err(app_error)?)?;
    let snapshot = lab.snapshot();
    let before = snapshot.revision();
    // Synchronize at the first cooperative checkpoint outside DSP. Dropping
    // the only sender cancels preparation, including on UI failure or unwind.
    let (ready, waiting) = sync_channel(1);
    let (cancel, requested) = sync_channel::<()>(0);
    std::thread::scope(move |scope| -> super::TestResult {
        let worker = scope.spawn(move || {
            ArrangementPreview::prepare(&snapshot, RATE, || {
                ready.send(()).is_err() || requested.recv().is_err()
            })
        });
        let edit = (|| -> Result<ProjectRevision, Box<dyn std::error::Error>> {
            waiting.recv()?;
            let check = |lab: &Lab, expected: &str| -> super::TestResult {
                let card = lab
                    .ui
                    .find_descendant(&lab.root, "node-42")?
                    .ok_or("Missing oscillator")?;
                let value =
                    within(&lab.ui, &card, "frequency", "value")?.ok_or("Missing frequency")?;
                let record = ui_pilot::inspect(&lab.ui, &value)?;
                assert!(record.visible);
                let semantic = record
                    .details
                    .semantics
                    .ok_or("Missing frequency semantics")?;
                assert_eq!(
                    semantic.value,
                    Some(pert_ui::SemanticValue::Text(expected.into()))
                );
                Ok(())
            };
            check(&lab, "440")?;
            crate::mcp::write_for_test(
                lab.session.owner.clone(),
                NodeId::try_from(42_u64)?,
                "/frequency",
                "512.5",
            )
            .map_err(app_error)?;
            super::Driver::new(&mut lab.ui).settle()?;
            check(&lab, "512.5")?;
            let edited = lab.snapshot().revision();
            assert_ne!(before, edited);
            Ok(edited)
        })();
        drop(cancel);
        let result = worker.join().map_err(|_| "Preview worker panicked")??;
        let edited = edit?;
        assert!(result.is_none());
        assert_eq!(lab.snapshot().revision(), edited);
        Ok(())
    })
}
