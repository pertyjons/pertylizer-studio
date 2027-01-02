//! Tracks that play one instrument, each with its own mix and sends.
use super::*;
use perty_core::units::{Decibels, Hertz, Milliseconds, Ratio};
use perty_project::{
    document::{InstrumentInstance, InstrumentTrack},
    identity::AutomationLaneId,
};

type Edit<'a> = &'a dyn Fn(&mut [InstrumentTrack; 2], &mut InstrumentInstance);

/// Renders two tracks that play the fixture's instrument at the same time, the second
/// `alone` or both.
fn render(second_alone: bool, edit: Edit<'_>) -> Vec<[f32; 2]> {
    let source =
        include_bytes!("../../../../fixtures/native-projects/sends-returns-master.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native project")
    };
    let mut project = document.into_candidate();
    let authority = AllocationAuthority::open(project.allocation.clone());
    let mut batch = authority.begin();
    let Track::Instrument(first) = project.tracks.remove(0) else {
        panic!("expected instrument track")
    };
    assert!(!first.sends.is_empty());
    let mut second = first.clone();
    second.id = batch.allocate().unwrap();
    let mut tracks = [first, second];
    let instrument = &mut project.instruments[0];
    instrument
        .channel
        .inserts
        .effects
        .push(perty_project::graph::Effect {
            node: GraphNode {
                id: batch.allocate().unwrap(),
                description: String::new(),
                definition: NodeDefinition::Compressor(CompressorDefinition {
                    threshold: AuthoredDecibels::try_from(Decibels::new(-40.0).unwrap()).unwrap(),
                    ratio: CompressionRatio::try_from(Ratio::new(10.0).unwrap()).unwrap(),
                    knee: AuthoredDecibels::try_from(Decibels::ZERO).unwrap(),
                    detector: perty_core::effects::CompressorDetector::Peak,
                    attack: AuthoredMilliseconds::try_from(Milliseconds::new(0.5).unwrap())
                        .unwrap(),
                    release: AuthoredMilliseconds::try_from(Milliseconds::new(50.0).unwrap())
                        .unwrap(),
                    makeup: AuthoredDecibels::try_from(Decibels::new(0.0).unwrap()).unwrap(),
                    mix: UnitValue::try_from(1.0).unwrap(),
                    detector_source: perty_project::document::DetectorSource::Internal,
                    sidechain_filter: Frequency::try_from(Hertz::new(20.0).unwrap()).unwrap(),
                }),
            },
            bypassed: false,
        });
    edit(&mut tracks, instrument);
    for lane in tracks.iter_mut().flat_map(|track| &mut track.automation) {
        lane.id = batch.allocate().unwrap();
    }
    let perty_project::timeline::Placement::Pattern(placed) = project.placements.remove(0) else {
        panic!("expected pattern placement")
    };
    project.placements.clear();
    for track in tracks.into_iter().skip(usize::from(second_alone)) {
        let mut placed = placed.clone();
        placed.id = batch.allocate().unwrap();
        placed.track = track.id;
        project
            .placements
            .push(perty_project::timeline::Placement::Pattern(placed));
        project.tracks.push(Track::Instrument(track));
    }
    project.allocation = batch.candidate_snapshot(&authority).unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let snapshot = registry.open(project, assets).unwrap().snapshot();
    let audio = ArrangementPreview::prepare(&snapshot, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    audio.stereo().to_vec()
}

fn assert_same(left: &[[f32; 2]], right: &[[f32; 2]]) {
    assert!(rms(left) > 1e-4, "silent");
    assert_eq!(left.len(), right.len());
    let gap = left
        .iter()
        .flatten()
        .zip(right.iter().flatten())
        .map(|(left, right)| (left - right).abs())
        .fold(0.0, f32::max);
    assert!(gap < 1e-6, "differs by {gap}");
}

#[test]
fn a_track_has_its_own_volume_pan_and_mute() {
    let edit = |tracks: &mut [InstrumentTrack; 2], _: &mut InstrumentInstance| {
        tracks[0].mix.mute = true;
        tracks[1].mix.volume = UnitValue::try_from(0.5).unwrap();
        tracks[1].mix.pan = Pan::try_from(-0.4_f32).unwrap();
    };
    assert_same(&render(false, &edit), &render(true, &edit));
}

#[test]
fn a_track_sends_only_itself_through_the_effects() {
    let edit = |tracks: &mut [InstrumentTrack; 2], instrument: &mut InstrumentInstance| {
        // The return is all that is heard.
        instrument.channel.mix.mute = true;
        tracks[0].sends.clear();
        for send in &mut tracks[1].sends {
            send.pre_fader = true;
        }
    };
    assert_same(&render(false, &edit), &render(true, &edit));
}

#[test]
fn automation_of_the_instrument_reaches_the_sends() {
    let edit = |tracks: &mut [InstrumentTrack; 2], instrument: &mut InstrumentInstance| {
        instrument.channel.mix.mute = true;
        for send in &mut tracks[1].sends {
            send.pre_fader = true;
        }
        tracks[1].automation = vec![TrackAutomationLane {
            id: AutomationLaneId::try_from(1).unwrap(),
            target: TrackLaneTarget::Absolute(AbsoluteTarget {
                owner: TargetOwner::Instance(instrument.id),
                parameter: ParameterSelector::Native(
                    ParameterKey::try_from("trim".to_owned()).unwrap(),
                ),
            }),
            points: vec![AutomationPoint {
                at: SongTick::new(0),
                value: UnitValue::try_from(0.0).unwrap(),
                curve: AutomationCurve::Step,
            }],
        }];
        tracks[0].sends.clear();
    };
    assert!(rms(&render(false, &edit)) < 1e-6);
}
