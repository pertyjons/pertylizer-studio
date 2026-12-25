use super::*;
use crate::{
    ir::parameters,
    node::kernels::{NodeState, Playback},
    quantities::ParameterValue,
};

#[test]
fn a_range_miss_cannot_replay_a_stale_trigger_from_the_previous_quantum() {
    let narrow =
        zone(SampleRef::new(0), None).selected_by_keys(KeyRange::new(key(60), key(64)).unwrap());
    let plan = admit(&voice_direct(
        vec![mono_sample()],
        SampleMap::new(vec![narrow]),
        PLAIN,
    ));
    let mut events = note(&plan, 65, 2 * Q, Q);
    let sampler_pitch = plan
        .resolve_parameter(SAMPLER, parameters::SAMPLER_PITCH)
        .unwrap();
    let sampler_gate = plan
        .resolve_parameter(SAMPLER, parameters::SAMPLER_TRIGGER)
        .unwrap();
    let envelope_gate = plan
        .resolve_parameter(ENVELOPE, parameters::ENVELOPE_GATE)
        .unwrap();
    let envelope_velocity = plan
        .resolve_parameter(ENVELOPE, parameters::ENVELOPE_VELOCITY)
        .unwrap();
    for (at, slot, value) in [
        (Q, envelope_gate, ParameterValue::ZERO),
        (Q, envelope_velocity, ParameterValue::ONE),
        (Q, sampler_pitch, ParameterValue::new(261.62555).unwrap()),
        (
            Q + 1,
            sampler_pitch,
            ParameterValue::new(261.62555).unwrap(),
        ),
        (Q + 5, sampler_gate, ParameterValue::ONE),
        (Q + 6, sampler_gate, ParameterValue::ZERO),
    ] {
        events.push(PlanEvent::new(
            PlanPosition::new(at),
            CompiledPayload::SetParameter { slot, value },
        ));
    }
    events.sort_by_key(|event| event.position());
    let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile()).unwrap();
    let mut output = vec![0.0; 4 * Q as usize];
    let frames = output.len();
    let block = AudioBlockMut::new(&mut output, frames, ChannelLayout::Mono).unwrap();
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        scheduler
            .render(&mut renderer, &mut arbiter, block)
            .unwrap();
    });
    assert_eq!(allocations, 0);
    assert!(
        output.iter().any(|sample| *sample != 0.0),
        "the old sample's tail really sounds"
    );
    assert_eq!(renderer.diagnostics().notes_outside_zone(), 1);
    let node = plan.parameter_targets()[sampler_gate.index()].node.index();
    let NodeState::Sampler { held, playback, .. } = renderer.node_states()[node] else {
        panic!("sampler");
    };
    assert!(
        !held,
        "a range miss cannot replay the previous quantum's positive trigger"
    );
    assert_eq!(
        playback,
        Playback::Fading,
        "the preexisting release tail keeps fading"
    );
}
