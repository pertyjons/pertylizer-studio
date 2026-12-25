use super::*;
use crate::{
    ir::parameters,
    node::{
        ModulationSum,
        kernels::{NodeState, SAMPLER_PITCH},
    },
    quantities::{Cents, ParameterValue},
};

fn run_without_allocation(
    scheduler: &mut CompiledEventScheduler,
    renderer: &mut PreparedRenderer,
    arbiter: &mut PublicationArbiter,
    frames: usize,
) -> Vec<f32> {
    let mut output = vec![0.0; frames];
    let block = AudioBlockMut::new(&mut output, frames, ChannelLayout::Mono).unwrap();
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        scheduler.render(renderer, arbiter, block).unwrap();
    });
    assert_eq!(allocations, 0);
    output
}

#[test]
fn stored_pitch_is_the_composed_value_through_bend_override_and_steal_reset() {
    let plan = admit(&voice_wired_with_polyphony(
        vec![mono_sample()],
        SampleMap::new(vec![zone(SampleRef::new(0), None)]),
        PLAIN,
        true,
        twelve_tet(),
        NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::NONE,
        },
        StealingPolicy::Oldest {
            fade: FrameCount::ZERO,
        },
    ));
    let pitch = plan
        .resolve_parameter(SAMPLER, parameters::SAMPLER_PITCH)
        .unwrap();
    let note_slot = plan.resolve_note(ENVELOPE).unwrap();
    let node = plan.parameter_targets()[pitch.index()].node.index();
    let mut events = note(&plan, 60, 0, 8 * Q);
    events.extend(note(&plan, 62, 2 * Q + 7, 6 * Q));
    events.extend([
        PlanEvent::new(
            PlanPosition::new(7),
            CompiledPayload::Bend {
                slot: note_slot,
                key: key(60),
                cents: Cents::new(1_200.0).unwrap(),
            },
        ),
        PlanEvent::new(
            PlanPosition::new(13),
            CompiledPayload::SetParameter {
                slot: pitch,
                value: ParameterValue::new(220.0).unwrap(),
            },
        ),
        PlanEvent::new(
            PlanPosition::new(Q + 11),
            CompiledPayload::Bend {
                slot: note_slot,
                key: key(60),
                cents: Cents::new(-1_200.0).unwrap(),
            },
        ),
    ]);
    events.sort_by_key(|event| event.position());
    let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    renderer.modulate(pitch, ModulationSum::new(12.0).unwrap());
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile()).unwrap();
    let new_hz = twelve_tet().frequency_of(key(62)).as_f32() * 2.0;
    let mut output = Vec::new();
    for (block, expected_hz) in [(2 * Q, 880.0), (Q, 220.0), (Q, new_hz)] {
        output.extend(run_without_allocation(
            &mut scheduler,
            &mut renderer,
            &mut arbiter,
            block as usize,
        ));
        assert_eq!(
            renderer.node_states()[node].control_value(SAMPLER_PITCH),
            Some(ParameterValue::new(expected_hz).unwrap())
        );
        let NodeState::Sampler {
            pitch: effective,
            rate,
            ..
        } = renderer.node_states()[node]
        else {
            panic!("sampler state");
        };
        assert_eq!(effective.as_f32(), expected_hz);
        assert_eq!(
            rate,
            f64::from(expected_hz) / f64::from(twelve_tet().frequency_of(key(60)).as_f32())
        );
    }
    assert_eq!(&output[..Q as usize], &[0.0; QUANTUM_FRAMES as usize]);
    let frames = mono_frames();
    let root = f64::from(twelve_tet().frequency_of(key(60)).as_f32());
    let mut position = 0.0_f64;
    for (frame, actual) in output[Q as usize..].iter().copied().enumerate() {
        if frame == 2 * Q as usize + 7 {
            position = 0.0;
        }
        let expected = v1_read(&frames, 1, FRAMES, None, position);
        assert_eq!(actual, expected, "composed pitch at frame {frame}");
        let hz = match frame {
            0..7 => root * 2.0,
            7..13 => root * 4.0,
            n if n < Q as usize + 11 => 880.0,
            n if n < 2 * Q as usize + 7 => 220.0,
            _ => f64::from(new_hz),
        };
        position += hz / root;
    }
}
