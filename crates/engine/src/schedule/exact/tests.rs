//! `P10A-S008`: exact compiled references, end to end on the ordinary compiled path.
//!
//! Inside the crate to read the stamped list a prepared schedule holds. The falsifiers are
//! the frame's: a release of A ends an overlapping equal-key B; a stolen source's later
//! release or update reaches its successor; a tail update resolves to another note on the
//! key; admission and preparation judge one stream by two rules; a refused preparation
//! leaves the minter moved; a callback partition changes what renders; a reference's value
//! reaches the output; an issuer wraps.

use super::*;
use crate::compile::{RenderConfig, compile};
use crate::identity::{IdentityError, NoteIdentity};
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    SignalDomain, StealingPolicy,
};
use crate::plan::CompiledPlan;
use crate::profile::HostProfile;
use crate::publish::PublicationArbiter;
use crate::quantities::{
    Amplitude, Cents, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
    SampleRate, Seconds, Velocity,
};
use crate::render::{AudioBlockMut, EventPayload, NoteEdge, PreparedRenderer};
use crate::schedule::{
    AdmittedCompiledStream, CompiledEvent, CompiledEventScheduler, CompiledPayload, PlanEvent,
    SchedulePrepareError,
};
use crate::stream::StreamControl;
use crate::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor};

const OSCILLATOR: NodeId = NodeId::new(1);
const ENVELOPE: NodeId = NodeId::new(2);
const AMPLIFIER: NodeId = NodeId::new(3);
const OUTPUT: NodeId = NodeId::new(4);
const Q: u64 = QUANTUM_FRAMES as u64;
const BLOCK: usize = 256;
/// V1's fade, in frames.
const FADE: u64 = 128;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);

// --- fixtures -----------------------------------------------------------------------------

fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).expect("valid rate"),
        FrameCount::new(BLOCK as u64),
        ChannelLayout::Mono,
    )
    .expect("valid harness profile")
}

fn admit(ir: &GraphIr) -> CompiledPlan {
    compile(ir, &RenderConfig::new(profile()))
        .into_plan()
        .expect("the plan fits this profile")
}

/// The smallest real voice, with a compiled producer of `notes` simultaneous notes. The
/// envelope is fully velocity-sensitive, so a softer note is audibly a different note.
fn voice(notes: u32, stealing: StealingPolicy) -> GraphIr {
    GraphIr::builder()
        .node(
            OSCILLATOR,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).expect("finite"),
                amplitude: Amplitude::new(0.25).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (OSCILLATOR, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().expect("12-TET prepares"),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(notes),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(notes),
            stealing,
            ..PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan")
}

fn oldest() -> StealingPolicy {
    StealingPolicy::Oldest {
        fade: FrameCount::new(FADE),
    }
}

fn key(midi: u8) -> MidiNote {
    MidiNote::new(midi).expect("a keyboard position")
}

fn half() -> Velocity {
    Velocity::saturating(0.5)
}

/// The gain the fade applies `i` frames in, as the sum kernel computes it.
fn fade_gain(i: u64) -> f32 {
    (FADE - i) as f32 / FADE as f32
}

/// A note an exact builder opened: its reference and the key it names it by.
#[derive(Debug, Clone, Copy)]
struct Note {
    reference: ExactNoteReference,
    key: MidiNote,
}

/// One exact stream in program order, from one issuer. Sorting is stable, so events at one
/// position keep the order they were written in.
struct Exact<'a> {
    plan: &'a CompiledPlan,
    issuer: ExactNoteIssuer,
    events: Vec<ExactPlanEvent>,
}

impl<'a> Exact<'a> {
    fn new(plan: &'a CompiledPlan) -> Self {
        Self::with_issuer(plan, ExactNoteIssuer::new().expect("an issuer"))
    }

    fn with_issuer(plan: &'a CompiledPlan, issuer: ExactNoteIssuer) -> Self {
        Self {
            plan,
            issuer,
            events: Vec::new(),
        }
    }

    fn slot(&self) -> crate::plan::NoteSlot {
        self.plan
            .resolve_note(ENVELOPE)
            .expect("the envelope is playable")
    }

    fn push(&mut self, at: u64, payload: ExactCompiledPayload) {
        self.events
            .push(ExactPlanEvent::new(PlanPosition::new(at), payload));
    }

    fn on(&mut self, midi: u8, velocity: Velocity, at: u64) -> Note {
        let reference = self.issuer.issue().expect("a reference");
        let note = Note {
            reference,
            key: key(midi),
        };
        let slot = self.slot();
        self.push(
            at,
            ExactCompiledPayload::NoteOn {
                slot,
                key: note.key,
                velocity,
                note: reference,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        );
        note
    }

    fn off(&mut self, note: Note, at: u64) {
        let slot = self.slot();
        self.push(
            at,
            ExactCompiledPayload::NoteOff {
                slot,
                key: note.key,
                note: note.reference,
            },
        );
    }

    fn bend(&mut self, note: Note, at: u64, cents: f32) {
        let slot = self.slot();
        self.push(
            at,
            ExactCompiledPayload::Bend {
                slot,
                key: note.key,
                note: note.reference,
                cents: Cents::new(cents).expect("a bend"),
            },
        );
    }

    fn pressure(&mut self, note: Note, at: u64, level: f32) {
        let slot = self.slot();
        self.push(
            at,
            ExactCompiledPayload::Expression {
                slot,
                key: note.key,
                note: note.reference,
                expression: crate::controller::NoteExpression::Pressure(
                    NormalizedValue::new(level).expect("a level"),
                ),
            },
        );
    }

    fn sorted(&self) -> Vec<ExactPlanEvent> {
        let mut events = self.events.clone();
        events.sort_by_key(|event| event.position());
        events
    }

    fn admit(&self) -> Result<AdmittedExactCompiledStream, ExactCompiledStreamError> {
        AdmittedExactCompiledStream::admit(self.plan, &self.issuer, &self.sorted())
    }
}

/// What one exact render produced.
struct Rendered {
    samples: Vec<f32>,
    released_after_steal: usize,
    expressions_after_steal: usize,
    complete: bool,
}

fn drive(
    scheduler: &mut CompiledEventScheduler,
    renderer: &mut PreparedRenderer,
    arbiter: &mut PublicationArbiter,
    frames: usize,
    blocks: &[usize],
) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames);
    let mut sizes = blocks.iter().copied().cycle();
    while out.len() < frames {
        let this = sizes.next().unwrap_or(BLOCK).min(frames - out.len());
        let mut samples = vec![0.0_f32; this];
        let output =
            AudioBlockMut::new(&mut samples, this, ChannelLayout::Mono).expect("a shaped block");
        scheduler
            .render(renderer, arbiter, output)
            .expect("the stream renders");
        out.extend_from_slice(&samples);
    }
    out
}

/// Prepare an admitted exact stream on a fresh stream and render it in `blocks`.
fn render_exact(
    plan: &CompiledPlan,
    stream: &AdmittedExactCompiledStream,
    frames: u64,
    blocks: &[usize],
) -> Rendered {
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut scheduler = CompiledEventScheduler::prepare_exact(&mut control, stream)
        .expect("the exact stream prepares");
    let mut arbiter = PublicationArbiter::prepare(&profile()).expect("the store is preparable");
    let samples = drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        frames as usize,
        blocks,
    );
    Rendered {
        samples,
        released_after_steal: scheduler.released_after_steal(),
        expressions_after_steal: scheduler.expressions_after_steal(),
        complete: scheduler.is_complete(),
    }
}

/// Build, admit and render an exact stream in whole host blocks.
fn exact_render(plan: &CompiledPlan, build: impl FnOnce(&mut Exact<'_>), frames: u64) -> Rendered {
    let mut exact = Exact::new(plan);
    build(&mut exact);
    let stream = exact.admit().expect("the exact stream admits");
    render_exact(plan, &stream, frames, &[BLOCK])
}

/// The same timeline through the keyed family, for contrast.
fn render_keyed(plan: &CompiledPlan, events: &[PlanEvent], frames: u64) -> Vec<f32> {
    let mut events = events.to_vec();
    events.sort_by_key(|event| event.position());
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let stream = AdmittedCompiledStream::admit(plan, &events).expect("the keyed stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the keyed stream prepares");
    let mut arbiter = PublicationArbiter::prepare(&profile()).expect("the store is preparable");
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        frames as usize,
        &[BLOCK],
    )
}

fn keyed(
    plan: &CompiledPlan,
    at: u64,
    payload: impl FnOnce(crate::plan::NoteSlot) -> CompiledPayload,
) -> PlanEvent {
    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    PlanEvent::new(PlanPosition::new(at), payload(slot))
}

fn keyed_on(plan: &CompiledPlan, midi: u8, velocity: Velocity, at: u64) -> PlanEvent {
    keyed(plan, at, |slot| CompiledPayload::NoteOn {
        slot,
        key: key(midi),
        velocity,
    })
}

fn keyed_off(plan: &CompiledPlan, midi: u8, at: u64) -> PlanEvent {
    keyed(plan, at, |slot| CompiledPayload::NoteOff {
        slot,
        key: key(midi),
    })
}

fn keyed_bend(plan: &CompiledPlan, midi: u8, at: u64, cents: f32) -> PlanEvent {
    keyed(plan, at, |slot| CompiledPayload::Bend {
        slot,
        key: key(midi),
        cents: Cents::new(cents).expect("a bend"),
    })
}

/// Prepare an admitted exact stream on a fresh stream, for its stamped list.
fn prepared(plan: &CompiledPlan, stream: &AdmittedExactCompiledStream) -> CompiledEventScheduler {
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    CompiledEventScheduler::prepare_exact(&mut control, stream).expect("the exact stream prepares")
}

/// The occurrence each stamped note-on starts, with the time it starts.
fn starts(scheduler: &CompiledEventScheduler) -> Vec<(u64, NoteIdentity)> {
    scheduler
        .events
        .iter()
        .filter_map(|event| match event.payload() {
            EventPayload::Note {
                identity,
                edge: NoteEdge::On { .. },
            } => Some((event.envelope().time().as_u64(), identity)),
            _ => None,
        })
        .collect()
}

/// The occurrence each stamped expression addresses, with the time it lands.
fn expressions(scheduler: &CompiledEventScheduler) -> Vec<(u64, NoteIdentity)> {
    scheduler
        .events
        .iter()
        .filter_map(|event| match event.payload() {
            EventPayload::Expression { identity, .. } => {
                Some((event.envelope().time().as_u64(), identity))
            }
            _ => None,
        })
        .collect()
}

fn started_at(scheduler: &CompiledEventScheduler, at: u64) -> NoteIdentity {
    starts(scheduler)
        .into_iter()
        .find_map(|(time, identity)| (time == at).then_some(identity))
        .expect("a note starts there")
}

// --- pairing ------------------------------------------------------------------------------

#[test]
fn an_exact_release_ends_its_own_note_where_equal_key_lifetimes_cross() {
    // A and B share key 60 on one node and B starts after A; A's release lands while B is
    // still held. Exactly addressed, A's release ends A, so the render is A alone plus B alone
    // sample for sample. The keyed family cannot say this: its release names the newest
    // open note of the key, which ends B and leaves A sounding.
    let plan = admit(&voice(4, StealingPolicy::None));
    let frames = 24 * Q;
    let crossed = exact_render(
        &plan,
        |x| {
            let a = x.on(60, Velocity::FULL, 0);
            let b = x.on(60, half(), 4 * Q);
            x.off(a, 12 * Q);
            x.off(b, 20 * Q);
        },
        frames,
    );
    let alone_a = exact_render(
        &plan,
        |x| {
            let a = x.on(60, Velocity::FULL, 0);
            x.off(a, 12 * Q);
        },
        frames,
    )
    .samples;
    let alone_b = exact_render(
        &plan,
        |x| {
            let b = x.on(60, half(), 4 * Q);
            x.off(b, 20 * Q);
        },
        frames,
    )
    .samples;
    for (k, actual) in crossed.samples.iter().copied().enumerate() {
        assert_eq!(
            actual,
            alone_a[k] + alone_b[k],
            "frame {k}: A's release did not end A alone"
        );
    }
    let keyed = render_keyed(
        &plan,
        &[
            keyed_on(&plan, 60, Velocity::FULL, 0),
            keyed_on(&plan, 60, half(), 4 * Q),
            keyed_off(&plan, 60, 12 * Q),
            keyed_off(&plan, 60, 20 * Q),
        ],
        frames,
    );
    assert_ne!(
        keyed, crossed.samples,
        "the keyed newest-first pairing ends the other note"
    );
    let silent_from = (21 * Q) as usize;
    assert!(crossed.samples[silent_from..].iter().all(|s| *s == 0.0));
    assert!(crossed.complete);
}

#[test]
fn an_exact_bend_and_expression_reach_only_the_occurrence_they_name() {
    // Two held notes share key 60. A bend of the **older** one moves it alone, which the keyed
    // family cannot address: its bend names the newest open note of the key.
    let plan = admit(&voice(2, StealingPolicy::None));
    let p = 4 * Q + 5;
    let frames = 16 * Q;
    let together = exact_render(
        &plan,
        |x| {
            let a = x.on(60, Velocity::FULL, 0);
            let b = x.on(60, half(), 2 * Q);
            x.bend(a, p, -350.0);
            x.off(a, 30 * Q);
            x.off(b, 30 * Q);
        },
        frames,
    )
    .samples;
    let alone_a_bent = exact_render(
        &plan,
        |x| {
            let a = x.on(60, Velocity::FULL, 0);
            x.bend(a, p, -350.0);
            x.off(a, 30 * Q);
        },
        frames,
    )
    .samples;
    let alone_a = exact_render(
        &plan,
        |x| {
            let a = x.on(60, Velocity::FULL, 0);
            x.off(a, 30 * Q);
        },
        frames,
    )
    .samples;
    let alone_b = exact_render(
        &plan,
        |x| {
            let b = x.on(60, half(), 2 * Q);
            x.off(b, 30 * Q);
        },
        frames,
    )
    .samples;
    for (k, actual) in together.iter().copied().enumerate() {
        assert_eq!(actual, alone_a_bent[k] + alone_b[k], "frame {k}");
    }
    let moved = (p + Q) as usize;
    assert_ne!(
        alone_a_bent[moved..],
        alone_a[moved..],
        "the bend moved nothing"
    );
    let keyed = render_keyed(
        &plan,
        &[
            keyed_on(&plan, 60, Velocity::FULL, 0),
            keyed_on(&plan, 60, half(), 2 * Q),
            keyed_bend(&plan, 60, p, -350.0),
            keyed_off(&plan, 60, 30 * Q),
            keyed_off(&plan, 60, 30 * Q),
        ],
        frames,
    );
    assert_ne!(keyed, together, "the keyed bend moves the newest note");

    // Expression resolves the same way, on the stamped list: each pressure names the
    // occurrence its reference opened, in the order written, whatever the key shares.
    let mut x = Exact::new(&plan);
    let a = x.on(60, Velocity::FULL, 0);
    let b = x.on(60, half(), 2 * Q);
    x.pressure(a, p, 0.25);
    x.pressure(b, p + 1, 0.75);
    x.pressure(a, p + 2, 0.5);
    x.off(a, 30 * Q);
    x.off(b, 30 * Q);
    let scheduler = prepared(&plan, &x.admit().expect("the exact stream admits"));
    let (first, second) = (started_at(&scheduler, 0), started_at(&scheduler, 2 * Q));
    assert_ne!(first, second);
    assert_eq!(
        expressions(&scheduler),
        vec![(p, first), (p + 1, second), (p + 2, first)]
    );
}

// --- steals and tails ---------------------------------------------------------------------

#[test]
fn a_stolen_sources_later_update_and_release_never_reach_its_successor() {
    // ADR-0058 under `Oldest` on two voices: C on A's key takes A's voice, fading A from `p`
    // and starting fresh at `p + 128`. A's later bend and release name A, which the steal
    // ended: both are dropped and counted, and C — on the same key — plays on unbent until
    // its own release. Keyed, the bend would move C and A's release would end it.
    let plan = admit(&voice(2, oldest()));
    let p = 4 * Q + 5;
    let frames = 24 * Q;
    let together = exact_render(
        &plan,
        |x| {
            let a = x.on(60, Velocity::FULL, 0);
            let b = x.on(67, Velocity::FULL, 2 * Q);
            let c = x.on(60, Velocity::FULL, p);
            x.bend(a, p + 3 * Q, 50.0);
            x.off(a, 20 * Q);
            x.off(b, 32 * Q);
            x.off(c, 34 * Q);
        },
        frames,
    );
    assert_eq!(
        (
            together.released_after_steal,
            together.expressions_after_steal
        ),
        (1, 1),
        "A's release and A's bend, each dropped under its own name"
    );
    let alone_a = exact_render(
        &plan,
        |x| {
            let a = x.on(60, Velocity::FULL, 0);
            x.off(a, 20 * Q);
        },
        frames,
    )
    .samples;
    let alone_b = exact_render(
        &plan,
        |x| {
            let b = x.on(67, Velocity::FULL, 2 * Q);
            x.off(b, 32 * Q);
        },
        frames,
    )
    .samples;
    // A fresh voice, as the reset makes C: rendered from time zero and shifted.
    let alone_c = exact_render(
        &plan,
        |x| {
            let c = x.on(60, Velocity::FULL, 0);
            x.off(c, 34 * Q);
        },
        frames,
    )
    .samples;
    let fade_from = (p + Q) as usize;
    let fade_to = fade_from + FADE as usize;
    let shift = (p + FADE) as usize;
    for (k, actual) in together.samples.iter().copied().enumerate() {
        let expected = if k < fade_from {
            alone_a[k] + alone_b[k]
        } else if k < fade_to {
            alone_a[k] * fade_gain((k - fade_from) as u64) + alone_b[k]
        } else {
            alone_c[k - shift] + alone_b[k]
        };
        assert_eq!(
            actual, expected,
            "frame {k}: a stolen source's events reached its successor"
        );
    }
    let keyed = render_keyed(
        &plan,
        &[
            keyed_on(&plan, 60, Velocity::FULL, 0),
            keyed_on(&plan, 67, Velocity::FULL, 2 * Q),
            keyed_on(&plan, 60, Velocity::FULL, p),
            keyed_bend(&plan, 60, p + 3 * Q, 50.0),
            keyed_off(&plan, 60, 20 * Q),
            keyed_off(&plan, 67, 32 * Q),
            keyed_off(&plan, 60, 34 * Q),
        ],
        frames,
    );
    assert_ne!(keyed, together.samples);
}

#[test]
fn a_same_note_retrigger_leaves_the_successor_to_its_own_release() {
    // `SameNote` on two voices: a second note on A's key takes A's voice at once, with no
    // fade and no reset, so A's signal continues at the new velocity. A's own release names
    // A, which the retrigger ended: dropped and counted, and the successor ends only at its
    // own release. Keyed, A's release would end the successor at `20 Q`.
    let plan = admit(&voice(
        2,
        StealingPolicy::SameNote {
            fade: FrameCount::new(FADE),
        },
    ));
    let p = 4 * Q + 5;
    let frames = 24 * Q;
    let again_ends = p + 18 * Q;
    let together = exact_render(
        &plan,
        |x| {
            let a = x.on(60, Velocity::FULL, 0);
            let b = x.on(67, Velocity::FULL, 2 * Q);
            let again = x.on(60, half(), p);
            x.off(a, 20 * Q);
            x.off(again, again_ends);
            x.off(b, 30 * Q);
        },
        frames,
    );
    assert_eq!(together.released_after_steal, 1, "A's own release");
    let held_a = exact_render(
        &plan,
        |x| {
            let a = x.on(60, Velocity::FULL, 0);
            x.off(a, 40 * Q);
        },
        frames,
    )
    .samples;
    let alone_b = exact_render(
        &plan,
        |x| {
            let b = x.on(67, Velocity::FULL, 2 * Q);
            x.off(b, 30 * Q);
        },
        frames,
    )
    .samples;
    let from = (p + Q) as usize;
    let ended = (again_ends + Q) as usize;
    for (k, actual) in together.samples.iter().copied().enumerate() {
        let expected = if k < from {
            held_a[k] + alone_b[k]
        } else if k < ended {
            held_a[k] * 0.5 + alone_b[k]
        } else {
            alone_b[k]
        };
        assert_eq!(
            actual, expected,
            "frame {k}: the taken note's release ended its successor"
        );
    }
}

#[test]
fn displaced_updates_precede_their_release_and_post_release_updates_are_refused() {
    // `Oldest` on two voices. C takes A's voice at `p` and waits `FADE` to start, so its
    // release at `p + 50` lands at `p + 178` and the voice stays committed until then. D, on
    // C's key, arrives at `p + 100`: C's voice may not be taken, so D takes B's. A pressure
    // naming C before its authored release is displaced with C, before its rendered
    // release. After the authored release it must be refused, even while C's voice
    // remains reserved for its displaced tail; otherwise it lands after C has ended.
    let plan = admit(&voice(2, oldest()));
    let p = 4 * Q + 5;
    let build = |x: &mut Exact<'_>, after_release: bool| {
        let a = x.on(60, Velocity::FULL, 0);
        let b = x.on(67, Velocity::FULL, 2 * Q);
        let c = x.on(72, Velocity::FULL, p);
        x.off(c, p + 50);
        let d = x.on(72, Velocity::FULL, p + 100);
        x.pressure(c, p + if after_release { 120 } else { 40 }, 0.25);
        x.pressure(d, p + 130, 0.75);
        x.off(a, 30 * Q);
        x.off(b, 32 * Q);
        x.off(d, 34 * Q);
    };

    let mut x = Exact::new(&plan);
    build(&mut x, false);
    let stream = x
        .admit()
        .expect("an update before the source release is admitted");
    let scheduler = prepared(&plan, &stream);
    let c = started_at(&scheduler, p + FADE);
    let d = started_at(&scheduler, p + 100 + FADE);
    assert_ne!(
        c.index(),
        d.index(),
        "D took B's voice, not C's committed one"
    );
    assert_eq!(
        expressions(&scheduler),
        vec![(p + 40 + FADE, c), (p + 130 + FADE, d)]
    );
    assert_eq!(
        scheduler.released_after_steal(),
        2,
        "A's and B's releases name notes a steal ended"
    );

    // C is still reserved at this input time, but the update would render after its
    // release. Reject it rather than admitting an event the renderer will orphan.
    let mut x = Exact::new(&plan);
    build(&mut x, true);
    let late = x
        .sorted()
        .iter()
        .position(|event| event.position() == PlanPosition::new(p + 120))
        .expect("the late pressure");
    assert_eq!(
        x.admit(),
        Err(ExactCompiledStreamError::Lifecycle(
            SchedulePrepareError::UnmatchedExpression { event_index: late }
        ))
    );
}

// --- admission ----------------------------------------------------------------------------

#[test]
fn malformed_references_are_refused_over_the_whole_artifact() {
    let plan = admit(&voice(2, StealingPolicy::None));
    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    let mut issuer = ExactNoteIssuer::new().expect("an issuer");
    let r = issuer.issue().expect("a reference");
    let s = issuer.issue().expect("a reference");
    let at = |position: u64, payload| ExactPlanEvent::new(PlanPosition::new(position), payload);
    let on = |note, midi| ExactCompiledPayload::NoteOn {
        slot,
        key: key(midi),
        velocity: Velocity::FULL,
        note,
        articulation: crate::articulation::PreparedVoiceArticulation::NONE,
    };
    let off = |note, midi| ExactCompiledPayload::NoteOff {
        slot,
        key: key(midi),
        note,
    };
    let bend = |note, midi| ExactCompiledPayload::Bend {
        slot,
        key: key(midi),
        note,
        cents: Cents::new(10.0).expect("a bend"),
    };
    let pressure = |note, midi| ExactCompiledPayload::Expression {
        slot,
        key: key(midi),
        note,
        expression: crate::controller::NoteExpression::Pressure(NormalizedValue::FULL),
    };
    let admit =
        |events: &[ExactPlanEvent]| AdmittedExactCompiledStream::admit(&plan, &issuer, events);

    assert_eq!(
        admit(&[at(0, on(r, 60)), at(Q, on(r, 60))]),
        Err(ExactCompiledStreamError::DuplicateNoteOn {
            event_index: 1,
            note_on_index: 0
        })
    );
    // The duplicate a partial walk cannot see: one occurrence before where an anchor or a
    // loop start could fall, and one after. The whole list decides it.
    assert_eq!(
        admit(&[
            at(0, on(r, 60)),
            at(Q, off(r, 60)),
            at(10 * Q, on(r, 60)),
            at(11 * Q, off(r, 60)),
        ]),
        Err(ExactCompiledStreamError::DuplicateNoteOn {
            event_index: 2,
            note_on_index: 0
        })
    );
    assert_eq!(
        admit(&[at(0, off(r, 60)), at(0, on(r, 60))]),
        Err(ExactCompiledStreamError::UnknownReference { event_index: 0 }),
        "a release before its note-on, at one position"
    );
    assert_eq!(
        admit(&[at(0, on(r, 60)), at(Q, bend(s, 60))]),
        Err(ExactCompiledStreamError::UnknownReference { event_index: 1 }),
        "an update to a note never opened, though another holds its key"
    );
    assert_eq!(
        admit(&[at(0, on(r, 60)), at(Q, off(r, 61))]),
        Err(ExactCompiledStreamError::AddressMismatch {
            event_index: 1,
            note_on_index: 0
        })
    );
    assert_eq!(
        admit(&[at(0, on(r, 60)), at(Q, off(r, 60)), at(2 * Q, off(r, 60))]),
        Err(ExactCompiledStreamError::DuplicateRelease {
            event_index: 2,
            first_release_index: 1
        })
    );
    assert_eq!(
        admit(&[
            at(0, on(r, 60)),
            at(Q, off(r, 60)),
            at(2 * Q, pressure(r, 60))
        ]),
        Err(ExactCompiledStreamError::Lifecycle(
            SchedulePrepareError::UnmatchedExpression { event_index: 2 }
        )),
        "an update after its note has ended"
    );
    assert_eq!(
        admit(&[at(Q, on(r, 60)), at(0, off(r, 60))]),
        Err(ExactCompiledStreamError::EventsOutOfOrder {
            event_index: 1,
            previous: PlanPosition::new(Q),
            position: PlanPosition::ZERO,
        })
    );
    // Two sources with their own issuers cannot alias inside one stream.
    let mut other = ExactNoteIssuer::new().expect("an issuer");
    let foreign = other.issue().expect("a reference");
    assert_eq!(
        admit(&[at(0, on(r, 60)), at(Q, on(foreign, 64))]),
        Err(ExactCompiledStreamError::ForeignReference {
            event_index: 1,
            expected: issuer.id(),
            actual: other.id(),
        })
    );
    let elsewhere = admit_plan_elsewhere();
    let foreign_slot = elsewhere
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    assert_eq!(
        admit(&[at(
            0,
            ExactCompiledPayload::NoteOn {
                slot: foreign_slot,
                key: key(60),
                velocity: Velocity::FULL,
                note: r,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE
            }
        )]),
        Err(ExactCompiledStreamError::ForeignPlan {
            event_index: 0,
            expected: plan.id(),
            actual: elsewhere.id(),
        })
    );
    // More notes at once than the producer holds is the minter's refusal, judged here.
    let t = issuer.issue().expect("a reference");
    assert!(matches!(
        AdmittedExactCompiledStream::admit(
            &plan,
            &issuer,
            &[at(0, on(r, 60)), at(Q, on(s, 62)), at(2 * Q, on(t, 64))]
        ),
        Err(ExactCompiledStreamError::Lifecycle(
            SchedulePrepareError::Identity {
                event_index: 2,
                source: IdentityError::ProducerOverEmitted { .. },
            }
        ))
    ));
}

fn admit_plan_elsewhere() -> CompiledPlan {
    admit(&voice(2, StealingPolicy::None))
}

// --- preparation --------------------------------------------------------------------------

#[test]
fn a_refused_exact_preparation_leaves_the_minter_as_it_found_it() {
    // A keyed note left sounding holds one of two indices, so a stream a fresh partition
    // admits over-emits here at its third note-on — after it has minted and released. The
    // refusal is the minter's, and the authoritative table is untouched: the next mint is the
    // first generation of the index the refused walk had used twice.
    let plan = admit(&voice(2, StealingPolicy::None));
    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    crate::schedule::stamp_compiled(
        &mut control,
        &[CompiledEvent::new(
            SampleTime::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key: key(50),
                velocity: Velocity::FULL,
            },
        )],
    )
    .expect("one keyed note stamps");
    assert_eq!(control.minter_mut().live(), 1);

    let mut x = Exact::new(&plan);
    let first = x.on(60, Velocity::FULL, 0);
    x.off(first, Q);
    let second = x.on(62, Velocity::FULL, 2 * Q);
    let third = x.on(64, Velocity::FULL, 3 * Q);
    x.off(second, 10 * Q);
    x.off(third, 10 * Q);
    let stream = x
        .admit()
        .expect("a fresh partition holds two notes at once");
    assert!(matches!(
        CompiledEventScheduler::prepare_exact(&mut control, &stream),
        Err(SchedulePrepareError::Identity {
            event_index: 3,
            source: IdentityError::ProducerOverEmitted { .. },
        })
    ));
    assert_eq!(control.minter_mut().live(), 1);
    let next = crate::schedule::stamp_compiled(
        &mut control,
        &[CompiledEvent::new(
            SampleTime::new(Q),
            CompiledPayload::NoteOn {
                slot,
                key: key(70),
                velocity: Velocity::FULL,
            },
        )],
    )
    .expect("the free index still mints");
    let minted: Vec<NoteIdentity> = next
        .iter()
        .filter_map(|event| match event.payload() {
            EventPayload::Note { identity, .. } => Some(identity),
            _ => None,
        })
        .collect();
    assert_eq!(minted.len(), 1);
    assert_eq!((minted[0].index(), minted[0].generation()), (1, 0));
}

#[test]
fn exact_preparation_keeps_the_keyed_stream_refusals() {
    let plan = admit(&voice(2, StealingPolicy::None));
    let mut x = Exact::new(&plan);
    let a = x.on(60, Velocity::FULL, 0);
    x.off(a, Q);
    let stream = x.admit().expect("the exact stream admits");

    // One schedule per stream, whichever family prepared the first.
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let _first =
        CompiledEventScheduler::prepare_exact(&mut control, &stream).expect("the first prepares");
    assert!(matches!(
        CompiledEventScheduler::prepare_exact(&mut control, &stream),
        Err(SchedulePrepareError::SchedulerExists)
    ));

    // A stream admitted against another plan.
    let elsewhere = admit_plan_elsewhere();
    let (mut other, _renderer) =
        StreamControl::open(elsewhere.clone(), ORIGIN).expect("the stream opens");
    assert_eq!(
        CompiledEventScheduler::prepare_exact(&mut other, &stream).map(|_| ()),
        Err(SchedulePrepareError::ForeignStream {
            expected: elsewhere.id(),
            actual: plan.id(),
        })
    );

    // No suffix is derived from an exact stream: a position before the anchor is refused.
    let late = StreamAnchor::new(SampleTime::ZERO, PlanPosition::new(4 * Q));
    let (mut seeked, _renderer) =
        StreamControl::open(plan.clone(), late).expect("the stream opens");
    assert_eq!(
        CompiledEventScheduler::prepare_exact(&mut seeked, &stream).map(|_| ()),
        Err(SchedulePrepareError::BeforeAnchor {
            event_index: 0,
            position: PlanPosition::ZERO,
            anchor: PlanPosition::new(4 * Q),
        })
    );
}

// --- rendering ----------------------------------------------------------------------------

#[test]
fn large_plan_coordinates_admit_and_render_like_the_same_relative_timeline() {
    let plan = admit(&voice(1, oldest()));
    let build = |base: u64| {
        let mut x = Exact::new(&plan);
        let a = x.on(60, Velocity::FULL, base);
        let b = x.on(67, half(), base + 100);
        x.off(a, base + 160);
        x.off(b, base + 180);
        x.admit()
            .expect("only relative event distances affect admission")
    };
    let low = build(0);
    let base = u64::MAX - 200;
    let high = build(base);
    let expected = render_exact(&plan, &low, 16 * Q, &[BLOCK]);
    let anchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::new(base));
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), anchor).expect("the high-position stream opens");
    let mut scheduler = CompiledEventScheduler::prepare_exact(&mut control, &high)
        .expect("the relative placement is representable");
    let mut arbiter = PublicationArbiter::prepare(&profile()).expect("a publication store");
    let actual = drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        (16 * Q) as usize,
        &[1, 37, BLOCK],
    );
    assert_eq!(actual, expected.samples);
    assert!(scheduler.is_complete());

    // Translating the same valid artifact beyond the engine clock still fails at
    // preparation, without advancing the authoritative identity table.
    let too_late = StreamAnchor::new(SampleTime::new(u64::MAX - 200), PlanPosition::ZERO);
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), too_late).expect("the near-end stream opens");
    assert!(matches!(
        CompiledEventScheduler::prepare_exact(&mut control, &low),
        Err(SchedulePrepareError::StealUnrepresentable { .. })
    ));
    assert_eq!(control.minter_mut().live(), 0);
}

#[test]
fn callback_partitions_render_one_exact_stream_identically_and_end_in_silence() {
    let plan = admit(&voice(4, StealingPolicy::None));
    let mut x = Exact::new(&plan);
    let a = x.on(60, Velocity::FULL, 0);
    let b = x.on(60, half(), 2 * Q + 7);
    x.bend(b, 3 * Q, 120.0);
    x.off(a, 5 * Q + 3);
    x.pressure(b, 6 * Q, 0.5);
    let last = 9 * Q + 11;
    x.off(b, last);
    let stream = x.admit().expect("the exact stream admits");
    let frames = 14 * Q;
    let whole = render_exact(&plan, &stream, frames, &[BLOCK]);
    assert!(whole.complete);
    let partitions: [&[usize]; 3] = [&[1, 37, 128, 256, 64, 3], &[Q as usize], &[255, 1]];
    for blocks in partitions {
        let split = render_exact(&plan, &stream, frames, blocks);
        assert_eq!(split.samples, whole.samples, "blocks {blocks:?}");
        assert!(split.complete, "blocks {blocks:?}");
    }
    // Output lags engine time by the primed quantum; from the last release on, silence.
    let silent_from = (last + Q) as usize;
    assert!(whole.samples[..silent_from].iter().any(|s| *s != 0.0));
    assert!(whole.samples[silent_from..].iter().all(|s| *s == 0.0));
}

#[test]
fn reference_values_are_labels_that_reach_no_output() {
    // One timeline from two issuers, one of them far into its ordinal space: the samples are
    // identical, so no reference value reaches rendering or anything seeded from it.
    let plan = admit(&voice(4, StealingPolicy::None));
    let build = |x: &mut Exact<'_>| {
        let a = x.on(60, Velocity::FULL, 0);
        let b = x.on(60, half(), 4 * Q);
        x.bend(a, 5 * Q, 30.0);
        x.off(a, 12 * Q);
        x.off(b, 20 * Q);
    };
    let frames = 24 * Q;
    let mut fresh = Exact::new(&plan);
    build(&mut fresh);
    let mut far = Exact::with_issuer(&plan, ExactNoteIssuer::with_next_for_test(1 << 40));
    build(&mut far);
    let one = fresh.admit().expect("admits");
    let two = far.admit().expect("admits");
    assert_ne!(one.issuer(), two.issuer());
    assert_eq!(
        render_exact(&plan, &one, frames, &[BLOCK]).samples,
        render_exact(&plan, &two, frames, &[BLOCK]).samples
    );
}

#[test]
fn issuer_identities_and_references_refuse_rather_than_wrap() {
    crate::issuer_controls::assert_u64_issuer_exhaustion(|counter| {
        issue_exact_issuer_id_from(counter).map(ExactIssuerId::as_u64)
    });
    let mut issuer = ExactNoteIssuer::with_next_for_test(u64::MAX - 2);
    let id = issuer.id();
    let first = issuer.issue().expect("room for one");
    let second = issuer.issue().expect("room for another");
    assert_ne!(first, second);
    for _ in 0..3 {
        assert_eq!(
            issuer.issue(),
            Err(ExactReferenceError::ReferencesExhausted { issuer: id })
        );
    }
}
