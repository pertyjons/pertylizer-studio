use super::*;
use crate::host::input::{InputCapacity, InputLimits, SimulatedNoteInput};
use crate::host::live::{
    AuditionId, AuditionOutcome, PreparedLivePlan, SwapOutcome, SwappingLiveStream,
};
use crate::host::{ConnectionGeneration, EndpointId};
use crate::quantities::PreparedBytes;
use crate::recording::notes::Midi1Input;
use crate::tests::render_allocation::count_allocs;
use std::sync::Arc;

fn source() -> ConnectionGeneration {
    SimulatedNoteInput::new(
        EndpointId::new("sampler-retirement".into()).unwrap(),
        InputLimits {
            cells: InputCapacity::new(4).unwrap(),
            bytes: PreparedBytes::measured(65_536),
        },
    )
    .unwrap()
    .begin()
    .unwrap()
}
fn live_fixture() -> (GraphIr, HostProfile) {
    fixture_input(
        PlayMode::Sustain,
        NoteProducerDeclaration {
            compiled: false,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::measured(1),
        },
    )
}
fn render(live: &mut SwappingLiveStream, pcm: &mut [f32; QUANTUM_FRAMES as usize]) {
    live.render(AudioBlockMut::new(pcm, QUANTUM_FRAMES as usize, ChannelLayout::Mono).unwrap())
        .unwrap();
}

#[test]
fn sounding_nonzero_zone_pcm_survives_swap_and_retired_move_until_cold_disposal() {
    let source = source();
    let (ir, host) = live_fixture();
    let old_pcm: Vec<_> = ir
        .samples()
        .iter()
        .map(|sample| Arc::downgrade(&sample.frames))
        .collect();
    let mut live = SwappingLiveStream::prepare(
        &ir,
        host,
        ENVELOPE,
        &[source],
        &[],
        EventCount::measured(16),
        PreparedBytes::measured(8_000_000),
    )
    .unwrap();
    drop(ir);
    let (replacement, replacement_host) = live_fixture();
    assert_eq!(host, replacement_host);
    // Equal PCM values must not keep an outgoing allocation alive by aliasing it.
    for (old, new) in old_pcm.iter().zip(replacement.samples()) {
        assert!(!old.ptr_eq(&Arc::downgrade(&new.frames)));
    }
    let mut cell = Some(
        PreparedLivePlan::prepare(
            &replacement,
            host,
            ENVELOPE,
            &[source],
            &[],
            EventCount::measured(16),
            PreparedBytes::measured(4_000_000),
        )
        .unwrap(),
    );
    let candidate = cell.as_ref().unwrap().plan_id();
    drop(replacement);
    let onset = AuditionId::new(source, 1).unwrap();
    let mut pcm = [0.0; QUANTUM_FRAMES as usize];
    let mut sounded = pcm;
    let mut faded = pcm;
    let mut retired = None;
    let mut outcome = None;
    let events = count_allocs(|| {
        render(&mut live, &mut pcm);
        live.queue(
            onset,
            live.clock(),
            Midi1Input::from_bytes([0x90, 62, 127]).unwrap(),
        )
        .unwrap();
        render(&mut live, &mut sounded);
        assert!(old_pcm.iter().all(|pcm| pcm.strong_count() > 0));
        assert!(live.accept_prepared(&mut cell).unwrap());
        render(&mut live, &mut faded);
        assert!(old_pcm.iter().all(|pcm| pcm.strong_count() > 0));
        render(&mut live, &mut pcm);
        outcome = live.take_outcome(onset);
        retired = live.take_retired();
    });
    assert_eq!(
        events, 0,
        "render, handoff or retirement allocated or freed"
    );
    assert_eq!(sounded, [-0.5; QUANTUM_FRAMES as usize]);
    assert!(faded[0] < 0.0);
    assert_eq!(faded.last(), Some(&0.0));
    assert_eq!(pcm, [0.0; QUANTUM_FRAMES as usize]);
    assert!(matches!(outcome, Some(AuditionOutcome::Executed { .. })));
    assert!(
        matches!(live.swap_outcome(), Some(SwapOutcome::Installed { plan, .. }) if plan == candidate)
    );
    assert!(cell.is_none());
    assert!(retired.is_some());
    assert!(old_pcm.iter().all(|pcm| pcm.upgrade().is_some()));
    // Even destroying the replacement cannot dispose of the moved outgoing owner.
    drop(live);
    assert!(old_pcm.iter().all(|pcm| pcm.upgrade().is_some()));
    drop(retired);
    assert!(old_pcm.iter().all(|pcm| pcm.upgrade().is_none()));
}
