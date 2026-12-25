//! Grouped activation/loop sources, including still-unavailable mixed source populations.
use super::*;
use crate::{
    ir::NodeId,
    looping::{CompiledLoopStream, LoopSettings},
    profile::HostProfile,
    publish::PublicationArbiter,
    quantities::{ChannelLayout, MidiNote, PreparedBytes, SampleRate, Velocity},
    render::AudioBlockMut,
    schedule::{CompiledEventScheduler, CompiledPayload, PlanEvent, ScheduleEventCount},
    time::FrameCount,
};
fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
}
fn edge(plan: &CompiledPlan, node: u32, at: u64, on: bool) -> PlanEvent {
    let slot = plan.resolve_note(NodeId::new(node)).unwrap();
    let key = MidiNote::new(if node == 12 { 67 } else { 60 }).unwrap();
    PlanEvent::new(
        PlanPosition::new(at),
        if on {
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
            }
        } else {
            CompiledPayload::NoteOff { slot, key }
        },
    )
}
fn history(plan: &CompiledPlan) -> Vec<PlanEvent> {
    vec![
        edge(plan, 2, 0, true),
        edge(plan, 12, 32, true),
        edge(plan, 2, 100, false),
        edge(plan, 12, 100, false),
        edge(plan, 22, 128, true),
        edge(plan, 22, 190, false),
    ]
}
#[test]
fn grouped_activation_history_candidates_keep_original_identity_owner_through_withdrawal() {
    let plan = crate::identity::grouped_plan_for_tests();
    let stream = AdmittedCompiledStream::admit(&plan, &history(&plan)).unwrap();
    let (mut control, _) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let _scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let before = format!("{:?}", control.minter);
    for position in [0, 16, 50, 100, 128, 200] {
        for looped in [false, true] {
            let request = ActivationRequest {
                at: SampleTime::new(64),
                position: PlanPosition::new(position),
                loop_interval: looped.then(|| {
                    LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(256)).unwrap()
                }),
            };
            let quote = TransportActivationStorageQuote::for_plan(
                control.plan(),
                ScheduleEventCount::new(stream.events().len()),
            )
            .unwrap();
            let mut candidate = None;
            let measured = crate::tests::render_allocation::measure_allocations(|| {
                candidate = Some(control.plan_activation(&stream, request).unwrap());
            });
            assert!(measured.bytes_max <= quote.construction_backing_bound().get());
            let candidate = candidate.unwrap();
            assert!(candidate.minter.matches_group_policy(control.plan()));
            assert_eq!(format!("{:?}", control.minter), before);
            assert_eq!(control.outstanding_candidates(), 1);
            control.withdraw(candidate).unwrap();
            assert_eq!(control.outstanding_candidates(), 0);
            assert_eq!(format!("{:?}", control.minter), before);
        }
    }
}
#[test]
fn grouped_activation_adoption_retains_original_plan_policy_and_reusable_source() {
    let plan = crate::identity::grouped_plan_for_tests();
    let stream = AdmittedCompiledStream::admit(&plan, &history(&plan)).unwrap();
    let (mut control, mut renderer) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile()).unwrap();
    let candidate = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(64),
                position: PlanPosition::new(50),
                loop_interval: None,
            },
        )
        .unwrap();
    let next = candidate.sequence();
    assert_eq!(control.in_force, ActivationSequence::INITIAL);
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            scheduler.offer(&mut renderer, candidate).unwrap();
        }),
        0
    );
    let mut output = [0.0; 512];
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            scheduler
                .render(
                    &mut renderer,
                    &mut arbiter,
                    AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap(),
                )
                .unwrap();
        }),
        0
    );
    assert!(output.iter().any(|value| value.abs() > 0.01));
    let mut retired = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            retired = scheduler.take_retired();
        }),
        0
    );
    assert_eq!(control.in_force, ActivationSequence::INITIAL);
    control.adopted(retired.unwrap()).unwrap();
    assert_eq!(control.in_force, next);
    assert!(control.minter.matches_group_policy(control.plan()));
    assert_eq!(control.outstanding_candidates(), 0);
    let retry = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(256),
                position: PlanPosition::ZERO,
                loop_interval: None,
            },
        )
        .unwrap();
    control.withdraw(retry).unwrap();
}
fn render_loop(plan: &CompiledPlan, events: &[PlanEvent], partition: usize) -> Vec<f32> {
    let stream = AdmittedCompiledStream::admit(plan, events).unwrap();
    let mut owner = CompiledLoopStream::prepare(
        plan.clone(),
        stream,
        profile(),
        LoopSettings::new(
            LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(128)).unwrap(),
            PlanPosition::ZERO,
            PreparedBytes::limit(1_000_000).unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    let mut output = vec![0.0; 2048];
    let mut wraps = 0;
    for chunk in output.chunks_mut(partition * 2) {
        let frames = chunk.len() / 2;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                owner
                    .render(AudioBlockMut::new(chunk, frames, ChannelLayout::Stereo).unwrap())
                    .unwrap();
            }),
            0
        );
        wraps += owner.boundaries().count();
    }
    assert!(owner.fault().is_none());
    assert!(wraps >= 7);
    output
}
#[test]
fn grouped_loop_releases_and_wraps_both_instruments_without_lending_or_muting_a_group() {
    let plan = crate::identity::grouped_plan_for_tests();
    let a = [
        edge(&plan, 2, 0, true),
        edge(&plan, 2, 40, false),
        edge(&plan, 22, 64, true),
        edge(&plan, 22, 120, false),
    ];
    let b = [edge(&plan, 12, 32, true), edge(&plan, 12, 100, false)];
    let mut both = a.iter().chain(&b).copied().collect::<Vec<_>>();
    both.sort_by_key(|event| event.position());
    let a = render_loop(&plan, &a, 256);
    let b = render_loop(&plan, &b, 256);
    assert!(a[128..].iter().any(|value| value.abs() > 0.01));
    assert!(b[128..].iter().any(|value| value.abs() > 0.01));
    for partition in [1, 7, 64, 137, 256] {
        let actual = render_loop(&plan, &both, partition);
        for ((actual, a), b) in actual.iter().zip(&a).zip(&b) {
            assert!((*actual - (*a + *b)).abs() < 0.000_01);
        }
    }
}
