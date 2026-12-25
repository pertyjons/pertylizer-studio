//! Off-thread normalization, exact junction admission and retained-storage bounds.

use super::*;
use crate::{
    admit::{admit_linear, admit_loop},
    plan::CompiledPlan,
    profile::HostProfile,
    render::NoteEdge,
    schedule::{
        AdmittedCompiledStream, CompiledEventScheduler, PlanEvent, StampPayload,
        exact::{AdmittedExactCompiledStream, ExactPlanEvent},
    },
    stream::{ActivationBuildError, ActivationRequest, crossing::ActivationInput},
    time::{QUANTUM_FRAMES, StreamAnchor},
    transport::TransportActivation,
};
use std::collections::HashMap;

fn preparation(error: impl std::fmt::Display) -> LoopPrepareError {
    LoopPrepareError::Preparation(error.to_string())
}

fn empty_slots<T>(count: usize) -> Result<Box<[Option<T>]>, LoopPrepareError> {
    let mut slots = Vec::new();
    slots
        .try_reserve_exact(count)
        .map_err(|_| LoopPrepareError::Allocation)?;
    slots.resize_with(count, || None);
    Ok(slots.into_boxed_slice())
}

fn checked_bytes<T>(count: usize) -> Result<u64, LoopPrepareError> {
    count
        .checked_mul(size_of::<T>())
        .filter(|bytes| *bytes <= isize::MAX as usize)
        .and_then(|bytes| u64::try_from(bytes).ok())
        .ok_or(LoopPrepareError::Layout)
}

/// Admitted source families share preparation without erasing note addresses.
trait LoopInput: Sized {
    type Event: ActivationInput;
    fn plan(&self) -> PlanId;
    fn events(&self) -> &[Self::Event];
    fn prefix(self, plan: &CompiledPlan, end: PlanPosition) -> Result<Self, LoopPrepareError>;
    fn candidate(
        &self,
        control: &mut StreamControl,
        request: ActivationRequest,
    ) -> Result<Box<TransportActivation>, ActivationBuildError>;
}
impl LoopInput for AdmittedCompiledStream {
    type Event = PlanEvent;
    fn plan(&self) -> PlanId {
        self.plan()
    }
    fn events(&self) -> &[Self::Event] {
        self.events()
    }
    fn prefix(self, plan: &CompiledPlan, end: PlanPosition) -> Result<Self, LoopPrepareError> {
        let count = self
            .events()
            .partition_point(|event| event.position() < end);
        Self::admit(plan, &self.events()[..count]).map_err(preparation)
    }
    fn candidate(
        &self,
        control: &mut StreamControl,
        request: ActivationRequest,
    ) -> Result<Box<TransportActivation>, ActivationBuildError> {
        control.plan_activation_for_loop(self, request)
    }
}
impl LoopInput for AdmittedExactCompiledStream {
    type Event = ExactPlanEvent;
    fn plan(&self) -> PlanId {
        self.plan()
    }
    fn events(&self) -> &[Self::Event] {
        self.events()
    }
    fn prefix(self, _plan: &CompiledPlan, end: PlanPosition) -> Result<Self, LoopPrepareError> {
        Ok(self.prefix_before(end))
    }
    fn candidate(
        &self,
        control: &mut StreamControl,
        request: ActivationRequest,
    ) -> Result<Box<TransportActivation>, ActivationBuildError> {
        control.plan_exact_activation_for_loop(self, request)
    }
}

impl CompiledLoopStream {
    /// Cold aggregate for an owner retaining the complete exclusive loop.
    /// The nonzero storage reservation is a pre-allocation estimate. The
    /// other terms use retained capacities, so the sum is a budget bound.
    /// Both shared plan views pay their full charge. The containing owner
    /// accounts for inline storage and the separate journal.
    pub fn retained_backing_bound(&self) -> Result<PreparedBytes, LoopPrepareError> {
        let mut bytes = self.storage_bytes.get();
        for part in [
            self.source.control.loop_backing_bytes()?,
            self.renderer
                .retained_backing_bytes()
                .map_err(preparation)?,
            self.arbiter.retained_backing_bytes().map_err(preparation)?,
        ] {
            bytes = bytes
                .checked_add(part.get())
                .ok_or(LoopPrepareError::Layout)?;
        }
        PreparedBytes::limit(bytes).map_err(preparation)
    }

    /// Prepare a standalone compiled loop. This constructor exposes neither raw
    /// ingress nor ordinary TransportActivation, and requires no stealing policy.
    pub fn prepare(
        plan: CompiledPlan,
        stream: AdmittedCompiledStream,
        profile: HostProfile,
        settings: LoopSettings,
    ) -> Result<Self, LoopPrepareError> {
        Self::prepare_input(plan, stream, profile, settings)
    }

    /// Prepare an exclusive loop while retaining exact same-key note pairing.
    ///
    /// Exact references are resolved during preparation into the existing loop
    /// tokens. Rendering, wrapping, retirement and resource admission use the
    /// same owner as keyed input. Stealing remains unsupported by this owner.
    pub fn prepare_exact(
        plan: CompiledPlan,
        stream: AdmittedExactCompiledStream,
        profile: HostProfile,
        settings: LoopSettings,
    ) -> Result<Self, LoopPrepareError> {
        Self::prepare_input(plan, stream, profile, settings)
    }

    fn prepare_input<I: LoopInput>(
        plan: CompiledPlan,
        stream: I,
        profile: HostProfile,
        settings: LoopSettings,
    ) -> Result<Self, LoopPrepareError> {
        let caps = profile.capabilities();
        let events = profile.limits().events();
        if plan.id() != stream.plan()
            || plan.sample_rate() != caps.sample_rate()
            || plan.channel_layout() != caps.channel_layout()
            || plan.maximum_block_size() != caps.maximum_block_size()
            || plan.max_events_per_quantum() != events.max_events_per_quantum()
            || plan.compiled_event_share() != events.shares().compiled_event_share()
            || plan.forward_event_horizon() != events.forward_event_horizon()
        {
            return Err(LoopPrepareError::Profile);
        }
        // Keep source history, but never normalize or count events at/after the
        // exclusive end: this owner cannot visit that suffix on any pass.
        let stream = stream.prefix(&plan, settings.interval.end())?;
        let interval = settings.interval;
        let length = interval.end().as_u64() - interval.start().as_u64();
        let maximum_frames = u64::from(caps.max_quanta_per_callback().map_err(preparation)?.get())
            .checked_mul(u64::from(QUANTUM_FRAMES))
            .ok_or(LoopPrepareError::Layout)?;
        let boundary_capacity = usize::try_from(maximum_frames.div_ceil(length))
            .map_err(|_| LoopPrepareError::Layout)?;
        let producer = plan.compiled_note_producer();
        let held_capacity = producer
            .and_then(|producer| {
                plan.note_producer_ranges()
                    .get(usize::from(producer.as_u16()))
            })
            .map_or(0, |range| range.get() as usize);
        let count_at = |start: PlanPosition| {
            stream
                .events()
                .iter()
                .filter(|event| event.position() >= start && event.position() < interval.end())
                .count()
        };
        let note_count_at = |start: PlanPosition| {
            stream
                .events()
                .iter()
                .filter(|event| {
                    event.position() >= start
                        && event.position() < interval.end()
                        && matches!(event.addressed(), StampPayload::NoteOn { .. })
                })
                .count()
        };
        let event_count = count_at(settings.entry)
            .checked_add(count_at(interval.start()))
            .ok_or(LoopPrepareError::Layout)?;
        let event_count = event_count
            .checked_mul(if plan.stealing().steals() { 3 } else { 1 })
            .ok_or(LoopPrepareError::Layout)?;
        let token_capacity = note_count_at(settings.entry).max(note_count_at(interval.start()));
        let catch_up_count = plan
            .parameter_addresses()
            .len()
            .checked_mul(2)
            .ok_or(LoopPrepareError::Layout)?;
        let components = [
            checked_bytes::<LoopEvent>(event_count)?,
            checked_bytes::<EventPayload>(catch_up_count)?,
            checked_bytes::<Option<NoteIdentity>>(token_capacity)?,
            checked_bytes::<Option<HeldToken>>(held_capacity)?,
            checked_bytes::<bool>(plan.voice_instances().get() as usize)?,
            checked_bytes::<Option<LoopBoundary>>(boundary_capacity)?,
        ];
        let mut total = 0_u64;
        for bytes in components {
            total = total.checked_add(bytes).ok_or(LoopPrepareError::Layout)?;
        }
        let storage_bytes = PreparedBytes::measured(total);
        if storage_bytes > settings.storage_bytes {
            return Err(LoopPrepareError::Storage {
                required: storage_bytes,
                available: settings.storage_bytes,
            });
        }

        let empty = AdmittedCompiledStream::admit(&plan, &[]).map_err(preparation)?;
        let (mut control, renderer) =
            StreamControl::open(plan, StreamAnchor::new(SampleTime::ZERO, settings.entry))
                .map_err(preparation)?;
        // This empty preparation-only scheduler publishes nothing and stamps no
        // note. It lets both templates reuse the existing history/pairing/catch-up
        // compiler. Every template is withdrawn; its working minter is never
        // promoted. The authoritative minter consequently remains fresh.
        let scheduler =
            CompiledEventScheduler::prepare(&mut control, &empty).map_err(preparation)?;
        let initial = normalize(&mut control, &stream, interval, settings.entry)?;
        let repeating = normalize(&mut control, &stream, interval, interval.start())?;
        drop(scheduler);
        admit_programs(&initial, &repeating, interval, &profile)?;
        let arbiter = PublicationArbiter::prepare_one_quantum(&profile).map_err(preparation)?;
        let tokens = empty_slots(initial.note_tokens.max(repeating.note_tokens))?;
        let held = empty_slots(held_capacity)?;
        let boundaries = empty_slots(boundary_capacity)?;
        let mut protected = Vec::new();
        protected
            .try_reserve_exact(control.plan().voice_instances().get() as usize)
            .map_err(|_| LoopPrepareError::Allocation)?;
        protected.resize(control.plan().voice_instances().get() as usize, false);
        Ok(Self {
            source: LoopSource {
                control,
                producer,
                initial,
                repeating,
                program: PassProgram::Entry,
                cursor: 0,
                interval,
                position: settings.entry,
                pass: LoopPassId::FIRST,
                started: false,
                tokens,
                held,
                held_len: 0,
                protected: protected.into_boxed_slice(),
                boundaries,
                boundary_len: 0,
            },
            renderer,
            arbiter,
            fault: None,
            storage_bytes,
        })
    }
}

fn normalize<I: LoopInput>(
    control: &mut StreamControl,
    stream: &I,
    interval: LoopInterval,
    entry: PlanPosition,
) -> Result<LoopProgram, LoopPrepareError> {
    let candidate = stream
        .candidate(
            control,
            ActivationRequest {
                at: SampleTime::ZERO,
                position: entry,
                loop_interval: Some(interval),
            },
        )
        .map_err(preparation)?;
    let result = normalize_candidate(&candidate, control.plan(), interval, entry);
    if let Err((candidate, error)) = control.withdraw(candidate) {
        // Internal, never published candidate; construction fails and drops both
        // owners off-thread, so this cannot strand a callback-visible credit.
        drop(candidate);
        return Err(preparation(error));
    }
    result
}

fn normalize_candidate(
    candidate: &TransportActivation,
    plan: &CompiledPlan,
    interval: LoopInterval,
    entry: PlanPosition,
) -> Result<LoopProgram, LoopPrepareError> {
    let duration = interval.end().as_u64() - entry.as_u64();
    let count = candidate
        .events
        .iter()
        .take_while(|event| event.envelope().time().as_u64() < duration)
        .count();
    let mut events = Vec::new();
    events
        .try_reserve_exact(count)
        .map_err(|_| LoopPrepareError::Allocation)?;
    let mut tokens = HashMap::new();
    let mut held = 0_usize;
    let mut active = HashMap::new();
    let mut fading = HashMap::new();
    for event in candidate.events.iter().take(count) {
        let payload = match event.payload() {
            EventPayload::ReleaseGroup(_) => return Err(LoopPrepareError::LiveReleaseGroup),
            EventPayload::ScopedRestore(restore) => {
                let note = restore
                    .crossing_note()
                    .ok_or(LoopPrepareError::ScopedRestore)?;
                let mut bound = 0_u32;
                for position in 0..=plan.note_magnitudes_of(note).len() {
                    let Some(group) = crate::stream::crossing::hot::gate_at(plan, note, position)
                    else {
                        continue;
                    };
                    let target = plan
                        .parameter_targets()
                        .get(group.index())
                        .ok_or(LoopPrepareError::Layout)?;
                    let n = target.instances.get();
                    let k = u32::try_from(
                        active
                            .values()
                            .filter(|slot| {
                                crate::stream::crossing::hot::reaches(plan, **slot, group)
                            })
                            .count(),
                    )
                    .map_err(|_| LoopPrepareError::Layout)?;
                    let spans = if n == 1 {
                        1
                    } else {
                        n.checked_sub(k)
                            .ok_or(LoopPrepareError::Layout)?
                            .min(k.checked_add(1).ok_or(LoopPrepareError::Layout)?)
                    };
                    bound = bound.checked_add(spans).ok_or(LoopPrepareError::Layout)?;
                }
                LoopPayload::CrossingGate {
                    note,
                    bound: crate::quantities::EventCount::measured(bound),
                }
            }
            EventPayload::Note {
                identity,
                edge:
                    NoteEdge::On {
                        slot,
                        key,
                        velocity,
                        articulation,
                    },
            } => {
                let token = NoteToken(tokens.len());
                if tokens.insert(identity, token).is_some() {
                    return Err(LoopPrepareError::Occurrence);
                }
                let _previous = active.insert(identity, slot);
                held = held.checked_add(1).ok_or(LoopPrepareError::Layout)?;
                LoopPayload::On {
                    lane: plan.stealing().steals().then_some(identity.index()),
                    token,
                    slot,
                    key,
                    velocity,
                    articulation,
                }
            }
            EventPayload::Note {
                identity,
                edge: NoteEdge::Off,
            } => {
                let token = *tokens.get(&identity).ok_or(LoopPrepareError::Occurrence)?;
                let _ended = active
                    .remove(&identity)
                    .ok_or(LoopPrepareError::Occurrence)?;
                held = held.checked_sub(1).ok_or(LoopPrepareError::Occurrence)?;
                LoopPayload::Off(token)
            }
            EventPayload::Expression {
                identity,
                expression,
            } => LoopPayload::Expression(
                *tokens.get(&identity).ok_or(LoopPrepareError::Occurrence)?,
                expression,
            ),
            EventPayload::Bend { identity, cents } => LoopPayload::Bend(
                *tokens.get(&identity).ok_or(LoopPrepareError::Occurrence)?,
                cents,
            ),
            payload @ (EventPayload::SetParameter { .. }
            | EventPayload::Controller(_)
            | EventPayload::RestoreController(_)) => LoopPayload::Direct(payload),
            EventPayload::Fade { identity, frames } => {
                let token = *tokens.get(&identity).ok_or(LoopPrepareError::Occurrence)?;
                if fading.insert(identity.index(), identity).is_some() {
                    return Err(LoopPrepareError::Occurrence);
                }
                LoopPayload::Fade(token, frames)
            }
            EventPayload::Reset { identity } => {
                let victim = fading
                    .remove(&identity.index())
                    .ok_or(LoopPrepareError::Occurrence)?;
                let _ended = active.remove(&victim).ok_or(LoopPrepareError::Occurrence)?;
                held = held.checked_sub(1).ok_or(LoopPrepareError::Occurrence)?;
                LoopPayload::Reset(*tokens.get(&victim).ok_or(LoopPrepareError::Occurrence)?)
            }
        };
        events.push(LoopEvent {
            offset: FrameCount::new(event.envelope().time().as_u64()),
            payload,
        });
    }
    let mut catch_up = Vec::new();
    catch_up
        .try_reserve_exact(candidate.catch_up.len())
        .map_err(|_| LoopPrepareError::Allocation)?;
    for event in &candidate.catch_up {
        match event.payload() {
            EventPayload::ScopedRestore(_) => return Err(LoopPrepareError::ScopedRestore),
            payload @ (EventPayload::SetParameter { .. }
            | EventPayload::Controller(_)
            | EventPayload::RestoreController(_)) => catch_up.push(payload),
            _ => return Err(LoopPrepareError::Occurrence),
        }
    }
    Ok(LoopProgram {
        start: entry,
        events: events.into_boxed_slice(),
        catch_up: catch_up.into_boxed_slice(),
        note_tokens: tokens.len(),
        omissions: LoopOmissions {
            releases: LoopOmissionCount(candidate.omitted_releases()),
            expressions: LoopOmissionCount(candidate.omitted_expressions()),
        },
        end_held: HeldNoteCount::measured(
            u32::try_from(held).map_err(|_| LoopPrepareError::Layout)?,
        ),
    })
}

fn add_repeated(
    positions: &mut Vec<PlanPosition>,
    at: u64,
    count: usize,
) -> Result<(), LoopPrepareError> {
    positions
        .try_reserve(count)
        .map_err(|_| LoopPrepareError::Allocation)?;
    positions.extend(std::iter::repeat_n(PlanPosition::new(at), count));
    Ok(())
}

pub(super) fn admit_programs(
    initial: &LoopProgram,
    repeating: &LoopProgram,
    interval: LoopInterval,
    profile: &HostProfile,
) -> Result<(), LoopPrepareError> {
    let offsets = |program: &LoopProgram| -> Result<Vec<u64>, LoopPrepareError> {
        let mut offsets = Vec::new();
        offsets
            .try_reserve_exact(program.events.len())
            .map_err(|_| LoopPrepareError::Allocation)?;
        for event in &program.events {
            let count = match event.payload {
                LoopPayload::CrossingGate { bound, .. } => bound.get() as usize,
                _ => 1,
            };
            offsets
                .try_reserve(count)
                .map_err(|_| LoopPrepareError::Allocation)?;
            offsets.extend(std::iter::repeat_n(event.offset.as_u64(), count));
        }
        Ok(offsets)
    };
    let wrap_cost = |end_held: HeldNoteCount| {
        repeating
            .catch_up
            .len()
            .checked_add(end_held.get() as usize)
            .and_then(|value| value.checked_add(1))
            .ok_or(LoopPrepareError::Layout)
    };
    admit_loop_shape(
        &LoopAdmissionShape {
            length: interval.end().as_u64() - interval.start().as_u64(),
            first_wrap: interval.end().as_u64() - initial.start.as_u64(),
            entry_session: initial
                .catch_up
                .len()
                .checked_add(1)
                .ok_or(LoopPrepareError::Layout)?,
            entry_compiled: &offsets(initial)?,
            first_wrap_session: wrap_cost(initial.end_held)?,
            wrap_session: wrap_cost(repeating.end_held)?,
            repeating_compiled: &offsets(repeating)?,
        },
        profile,
    )
}

/// One loop's Session and Compiled charges, as frame offsets from its entry boundary
/// and from each wrap. Shared by the exclusive owner and the mixed owner's loop offer.
pub(crate) struct LoopAdmissionShape<'a> {
    /// Frames in one pass; positive.
    pub(crate) length: u64,
    /// Frames from the entry boundary to the first wrap.
    pub(crate) first_wrap: u64,
    /// Session charges at the entry boundary.
    pub(crate) entry_session: usize,
    /// The entry pass's compiled events, from the entry boundary, each before `first_wrap`.
    pub(crate) entry_compiled: &'a [u64],
    /// Session charges at the first wrap, which ends the entry pass's open notes.
    pub(crate) first_wrap_session: usize,
    /// Session charges at every later wrap.
    pub(crate) wrap_session: usize,
    /// One repeating pass's compiled events, from its wrap, each before `length`.
    pub(crate) repeating_compiled: &'a [u64],
}

/// Admit a loop's periodic steady state and its entry junction against `profile`'s
/// Session and Compiled shares. The windows slide, so the result holds for every
/// quantum alignment the entry boundary or a wrap can take.
pub(crate) fn admit_loop_shape(
    shape: &LoopAdmissionShape<'_>,
    profile: &HostProfile,
) -> Result<(), LoopPrepareError> {
    let length = shape.length;
    let first_wrap = shape.first_wrap;
    let copies = u64::from(QUANTUM_FRAMES)
        .div_ceil(length)
        .checked_add(2)
        .ok_or(LoopPrepareError::Layout)?;
    let shares = profile.limits().events().shares();
    let mut periodic_session = Vec::new();
    add_repeated(&mut periodic_session, 0, shape.wrap_session)?;
    admit_loop(
        &periodic_session,
        PlanPosition::ZERO,
        PlanPosition::new(length),
        shares.session_event_share(),
    )
    .map_err(|source| LoopPrepareError::Admission {
        class: crate::publish::ProducerClass::Session,
        source,
    })?;

    let periodic_compiled: Vec<_> = shape
        .repeating_compiled
        .iter()
        .map(|offset| PlanPosition::new(*offset))
        .collect();
    admit_loop(
        &periodic_compiled,
        PlanPosition::ZERO,
        PlanPosition::new(length),
        shares.compiled_event_share(),
    )
    .map_err(|source| LoopPrepareError::Admission {
        class: crate::publish::ProducerClass::Compiled,
        source,
    })?;

    let mut session = Vec::new();
    add_repeated(&mut session, 0, shape.entry_session)?;
    let mut compiled: Vec<_> = shape
        .entry_compiled
        .iter()
        .map(|offset| PlanPosition::new(*offset))
        .collect();
    for pass in 0..copies {
        let at = length
            .checked_mul(pass)
            .and_then(|offset| first_wrap.checked_add(offset))
            .ok_or(LoopPrepareError::Layout)?;
        let cost = if pass == 0 {
            shape.first_wrap_session
        } else {
            shape.wrap_session
        };
        add_repeated(&mut session, at, cost)?;
        compiled
            .try_reserve(shape.repeating_compiled.len())
            .map_err(|_| LoopPrepareError::Allocation)?;
        for offset in shape.repeating_compiled {
            compiled.push(PlanPosition::new(
                at.checked_add(*offset).ok_or(LoopPrepareError::Layout)?,
            ));
        }
    }
    admit_linear(&session, shares.session_event_share()).map_err(|source| {
        LoopPrepareError::Admission {
            class: crate::publish::ProducerClass::Session,
            source,
        }
    })?;
    admit_linear(&compiled, shares.compiled_event_share()).map_err(|source| {
        LoopPrepareError::Admission {
            class: crate::publish::ProducerClass::Compiled,
            source,
        }
    })?;
    Ok(())
}
