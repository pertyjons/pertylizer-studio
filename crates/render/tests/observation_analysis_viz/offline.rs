//! One signal of an offline arrangement render.
use super::*;
use perty_render::owned_patch::jobs::ArrangementPreview;

#[test]
fn a_tapped_render_runs_in_step_with_the_output() {
    let (doc, assets) = decode_fixture();
    let snapshot = snapshot_from_candidate(doc.into_candidate(), assets);
    let data = snapshot.document().data();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let output = ArrangementPreview::prepare(&snapshot, rate, || false)
        .unwrap()
        .unwrap();
    let tapped = |target| ArrangementPreview::prepare_at(&snapshot, rate, &target, || false);
    let master = tapped(ObservationTarget::MasterBus {
        bus: data.master.id,
    })
    .unwrap()
    .unwrap();
    assert!(output.stereo().iter().any(|frame| frame[0] != 0.));
    assert_eq!(master.stereo(), output.stereo());

    let channel = tapped(ObservationTarget::InstrumentChannel {
        channel: data.instruments[0].channel.id,
    })
    .unwrap()
    .unwrap();
    assert_eq!(channel.stereo().len(), output.stereo().len());
    // The fixture has one instrument, so only the master gain separates the two.
    let gain = data.master.volume.as_gain().as_f32();
    for (heard, played) in channel.stereo().iter().zip(output.stereo()) {
        assert!((heard[0] * gain - played[0]).abs() < 1e-6);
    }

    let absent = ObservationTarget::ReturnBus {
        bus: data.master.id,
    };
    assert!(tapped(absent).is_err());
    let cancelled = ArrangementPreview::prepare_at(
        &snapshot,
        rate,
        &ObservationTarget::MasterBus {
            bus: data.master.id,
        },
        || true,
    );
    assert!(cancelled.unwrap().is_none());
}
