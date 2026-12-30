//! Ended stores, bounded reads and the change to another plan.
use crate::observe::ObservationSubscriptions;
use crate::{
    compile::{RenderConfig, compile},
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
    plan::CompiledPlan,
    profile::HostProfile,
    quantities::{ChannelLayout, SampleRate},
    tests::render_allocation::count_allocs,
    time::{FrameCount, QUANTUM_FRAMES},
};

const TAP: NodeId = NodeId::new(8);
const Q: usize = QUANTUM_FRAMES as usize;

fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).expect("rate"),
        FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .expect("profile")
}

fn plan() -> CompiledPlan {
    let graph = GraphIr::builder()
        .node(NodeId::new(1), IrNodeKind::Silence, ExecutionScope::Global)
        .node(TAP, IrNodeKind::Monitor, ExecutionScope::Global)
        .node(NodeId::new(9), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (TAP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (TAP, PortId::FIRST),
            (NodeId::new(9), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    compile(&graph, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap()
}

#[test]
fn ending_a_store_retains_its_labelled_tail_without_appending_or_freeing() {
    let plan = plan();
    let mut store = ObservationSubscriptions::prepare(&profile(), &plan).expect("store");
    let handle = store
        .subscribe(&plan, plan.resolve_tap(TAP, PortId::FIRST).expect("tap"))
        .expect("subscribe");
    let buffers = vec![0.5; plan.arena_samples()];
    store.push_quantum(plan.id(), plan.taps(), plan.regions(), &buffers);
    assert_eq!(count_allocs(|| store.end()), 0);
    store.push_quantum(plan.id(), plan.taps(), plan.regions(), &buffers);
    let mut tail = [0.0; Q * 2];
    let read = store.read(handle, &mut tail).expect("tail");
    assert_eq!(read.plan, plan.id());
    assert!(read.ended);
    assert_eq!(read.frames, FrameCount::QUANTUM);
    assert_eq!(read.dropped, FrameCount::ZERO);
    assert_eq!(&tail[..Q], &[0.5; Q]);
    assert_eq!(
        store.read(handle, &mut tail).expect("ended").frames,
        FrameCount::ZERO
    );
}

#[test]
fn bounded_read_preserves_the_unread_tail() {
    let plan = plan();
    let tap = plan.resolve_tap(TAP, PortId::FIRST).unwrap();
    let mut store = ObservationSubscriptions::prepare(&profile(), &plan).unwrap();
    let handle = store.subscribe(&plan, tap).unwrap();
    let buffers = vec![0.25; plan.arena_samples()];
    store.push_quantum(plan.id(), plan.taps(), plan.regions(), &buffers);
    let mut into = [7.0; Q];
    let mut read = None;
    assert_eq!(
        count_allocs(|| {
            read = store.read_bounded(handle, &mut into, FrameCount::new(3));
        }),
        0
    );
    let read = read.unwrap();
    assert_eq!(read.frames, FrameCount::new(3));
    assert_eq!(read.behind, FrameCount::new(u64::from(QUANTUM_FRAMES - 3)));
    assert_eq!(&into[..3], &[0.25; 3]);
    assert!(into[3..].iter().all(|sample| *sample == 7.0));
    let tail = store.read(handle, &mut into).unwrap();
    assert_eq!(tail.frames, FrameCount::new(u64::from(QUANTUM_FRAMES - 3)));
}

#[test]
fn a_new_plan_ends_every_handle_and_counts_its_unread_frames() {
    let (old, new) = (plan(), plan());
    let mut store = ObservationSubscriptions::prepare(&profile(), &old).unwrap();
    let tap = |plan: &CompiledPlan| plan.resolve_tap(TAP, PortId::FIRST).unwrap();
    let ended = store.subscribe(&old, tap(&old)).unwrap();
    let push = |store: &mut ObservationSubscriptions, plan: &CompiledPlan| {
        let buffers = vec![0.5; plan.arena_samples()];
        store.push_quantum(plan.id(), plan.taps(), plan.regions(), &buffers);
    };
    push(&mut store, &old);
    assert_eq!(count_allocs(|| store.follow_plan(new.id())), 0);
    push(&mut store, &old);
    push(&mut store, &new);
    let read = store.read(ended, &mut [0.0; Q]).unwrap();
    assert!(read.ended);
    assert_eq!(read.plan, new.id());
    assert_eq!(read.frames, FrameCount::ZERO);
    assert_eq!(read.dropped, FrameCount::QUANTUM);

    let fresh = store.subscribe(&new, tap(&new)).unwrap();
    push(&mut store, &new);
    let read = store.read(fresh, &mut [0.0; Q]).unwrap();
    assert!(!read.ended);
    assert_eq!(read.frames, FrameCount::QUANTUM);
}
