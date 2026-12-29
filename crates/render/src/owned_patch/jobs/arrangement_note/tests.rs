use super::*;
use crate::owned_patch::jobs::audition::{Audition, CutoffControls};
use perty_project::archive::{self, ArchiveLimits, DecodedArchive};

fn song(edit: impl FnOnce(&mut ProjectCandidate)) -> ProjectSnapshot {
    let source =
        include_bytes!("../../../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("native project")
    };
    let mut candidate = document.into_candidate();
    edit(&mut candidate);
    crate::tests::owned_patch_cases::capture(candidate, assets)
}

fn request(snapshot: &ProjectSnapshot) -> ArrangementNoteRequest {
    ArrangementNoteRequest {
        instrument: snapshot.document().data().instruments[0].id,
        key: MidiNote::new(60).unwrap(),
        velocity: NoteVelocity::new(1.0.try_into().unwrap()),
        hold: FrameCount::new(12_000),
        tail: FrameCount::new(6_000),
        rate: DeviceSampleRate::DVD_QUALITY,
    }
}

fn render(snapshot: &ProjectSnapshot) -> ArrangementNote {
    ArrangementNote::render(snapshot, request(snapshot), || false)
        .unwrap()
        .unwrap()
}

/// The first frame that is not silent.
fn onset(samples: &[[f32; 2]]) -> usize {
    samples.iter().position(|frame| *frame != [0.0; 2]).unwrap()
}

#[test]
fn a_note_starts_where_an_audition_of_it_starts() {
    let snapshot = song(|_| {});
    let request = request(&snapshot);
    let note = render(&snapshot);
    let mut audition = Audition::prepare(
        &snapshot,
        request.instrument,
        request.key,
        request.rate,
        CutoffControls::Disabled,
    )
    .unwrap();
    assert_eq!(note.expected_pitch(), audition.expected_pitch());
    let mut prime = [0.0; 128];
    audition.render(&mut prime).unwrap();
    audition
        .sequence_edge(request.key, Some(request.velocity))
        .unwrap();
    let mut block = [[0.0; 2]; 256];
    audition.render(block.as_flattened_mut()).unwrap();
    assert_eq!(onset(note.stereo()), onset(&block));
    audition.interrupt().unwrap();
}

#[test]
fn the_length_and_release_follow_the_request() {
    let snapshot = song(|_| {});
    let note = render(&snapshot);
    assert_eq!(note.stereo().len(), 18_000);
    let release = note.release().as_u64();
    assert!((12_000..12_100).contains(&release), "{release}");
    assert_eq!(note.stereo(), render(&snapshot).stereo());
    assert!(
        ArrangementNote::render(&snapshot, request(&snapshot), || true)
            .unwrap()
            .is_none()
    );
}

#[test]
fn notes_automation_and_loops_of_the_song_are_left_out() {
    let plain = song(|_| {});
    let reference = render(&plain);
    let changed = song(|data| {
        data.placements.clear();
        data.automation.clear();
    });
    assert_eq!(render(&changed).stereo(), reference.stereo());
    let looped = song(|data| {
        data.transport.loop_region = Some(perty_project::transport::TransportLoop {
            enabled: true,
            start: SongTick::new(0),
            end: SongTick::new(960),
        });
    });
    assert_eq!(render(&looped).stereo(), reference.stereo());
}

#[test]
fn an_instrument_without_a_track_and_a_key_outside_its_range_are_refused() {
    let loose = song(|data| {
        data.placements.clear();
        data.automation.clear();
        data.tracks.clear();
    });
    let refused = |snapshot: &ProjectSnapshot, request| {
        ArrangementNote::render(snapshot, request, || false)
            .err()
            .unwrap()
            .to_string()
    };
    assert!(refused(&loose, request(&loose)).contains("needs a track"));
    let snapshot = song(|_| {});
    let unknown = ArrangementNoteRequest {
        instrument: InstrumentId::try_from(999_999).unwrap(),
        ..request(&snapshot)
    };
    assert!(refused(&snapshot, unknown).contains("Unknown instrument"));
    let narrow = song(|data| {
        data.instruments[0].performance.key_range = perty_project::sampling::KeyRange::new(
            MidiNote::new(0).unwrap(),
            MidiNote::new(59).unwrap(),
        )
        .unwrap();
    });
    assert!(refused(&narrow, request(&narrow)).contains("outside instrument range"));
}

#[test]
fn a_shared_instrument_plays_on_a_track_that_is_heard() {
    let snapshot = song(|data| {
        let authority = AllocationAuthority::open(data.allocation.clone());
        let mut batch = authority.begin();
        let Track::Instrument(first) = &mut data.tracks[0] else {
            panic!("instrument track")
        };
        let mut second = first.clone();
        second.id = batch.allocate().unwrap();
        second.automation.clear();
        first.mix.mute = true;
        data.tracks.push(Track::Instrument(second));
        data.allocation = batch.candidate_snapshot(&authority).unwrap();
    });
    assert!(render(&snapshot).stereo().iter().any(|f| *f != [0.0; 2]));
}
