//! Live MIDI input through the real ingress, identity and voice path.
//! This exclusive immutable-plan owner has no activation or voice-stealing authority.
mod expression;
mod hot;
mod parameter;
mod parameter_hot;
use crate::quantities::MidiChannel;
use crate::{
    host::ConnectionGeneration,
    identity::NoteIdentity,
    ingress::{IngressRefused, PerformanceIngress, ReleaseCause},
    midi_input::Midi1Input,
    plan::{CompiledPlan, NoteSlot},
    profile::HostProfile,
    publish::PublicationArbiter,
    quantities::{EventCount, MidiNote, PreparedBytes},
    render::PreparedRenderer,
    schedule::ScheduledRenderError,
    stream::StreamControl,
    time::{SampleTime, StreamEpoch},
};
pub use parameter::{UpdateStatus, UpdateVersion};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct AuditionId {
    source: ConnectionGeneration,
    serial: u64,
}
impl AuditionId {
    pub fn new(source: ConnectionGeneration, serial: u64) -> Result<Self, LiveInputError> {
        if serial == 0 {
            return Err(LiveInputError::Identity);
        }
        Ok(Self { source, serial })
    }
    pub const fn source(self) -> ConnectionGeneration {
        self.source
    }
    pub const fn serial(self) -> u64 {
        self.serial
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditionOutcome {
    Executed { epoch: StreamEpoch, at: SampleTime },
    Refused(IngressRefused),
    Unsupported,
    UnmatchedRelease,
    NotSounded,
    Cancelled,
}
#[derive(Debug, Error)]
pub enum LiveInputError {
    #[error("live audition has closed")]
    Closed,
    #[error("invalid or repeated audition identity")]
    Identity,
    #[error("audition outstanding-cell capacity exceeded")]
    Capacity,
    #[error("live audition configuration is inconsistent with the prepared host profile")]
    Configuration,
    #[error("live audition output shape differs from preparation")]
    Shape,
    #[error("live audition preparation failed: {0}")]
    Preparation(String),
    #[error("live audition storage exceeds its preparation budget")]
    Bytes,
    #[error("live audition storage allocation failed")]
    Allocation,
    #[error(transparent)]
    Render(#[from] ScheduledRenderError),
    #[error(transparent)]
    Ingress(#[from] IngressRefused),
    #[error("invalid per-note articulation: {0}")]
    Articulation(#[from] crate::articulation::ArticulationError),
}
#[derive(Clone, Copy)]
struct Entry {
    id: AuditionId,
    nominal: SampleTime,
    input: Midi1Input,
    articulation: crate::articulation::PreparedVoiceArticulation,
    legato: bool,
    target_onset: Option<AuditionId>,
    staged: Option<AuditionOutcome>,
    outcome: Option<AuditionOutcome>,
}
#[derive(Clone, Copy)]
struct Held {
    id: AuditionId,
    onset_order: u64,
    onset_at: SampleTime,
    channel: MidiChannel,
    key: MidiNote,
    velocity: crate::quantities::Velocity,
    articulation: crate::articulation::PreparedVoiceArticulation,
    down: bool,
    identity: Option<NoteIdentity>,
    transferred_legato: bool,
    /// The onset was refused, so no voice may return to this key.
    refused: bool,
}
#[derive(Clone, Copy)]
struct PreviewHeld {
    id: AuditionId,
    onset_order: u64,
    channel: MidiChannel,
    key: MidiNote,
    down: bool,
    identity_possible: bool,
}
struct Source {
    generation: ConnectionGeneration,
    pedal: [bool; 16],
    serial: u64,
    bend: [crate::quantities::Cents; 16],
}

#[must_use]
pub struct LiveInputStream {
    controllers: Box<[expression::Route]>,
    control: StreamControl,
    renderer: PreparedRenderer,
    parameters: Box<[parameter::ParameterCell]>,
    parameter_indices: Box<[Option<usize>]>,
    failed: bool,
    arbiter: PublicationArbiter,
    ingress: PerformanceIngress,
    note: NoteSlot,
    pitch_tuning: Option<crate::plan::TuningSlot>,
    articulation: crate::schedule::exact::notes::Articulation,
    onset_seq: u64,
    entries: Box<[Option<Entry>]>,
    held: Box<[Option<Held>]>,
    preview: Box<[Option<PreviewHeld>]>,
    sources: Box<[Source]>,
    end: Option<(SampleTime, ReleaseCause)>,
    closed: bool,
    bytes: PreparedBytes,
}
fn preparation(error: impl std::fmt::Display) -> LiveInputError {
    LiveInputError::Preparation(error.to_string())
}
fn slots<T>(count: usize) -> Result<Box<[Option<T>]>, LiveInputError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| LiveInputError::Allocation)?;
    if values.capacity() != count {
        return Err(LiveInputError::Bytes);
    }
    values.resize_with(count, || None);
    Ok(values.into_boxed_slice())
}
impl LiveInputStream {
    /// Plays on from the next quantum with a dial in the hand at `value`. `None` lets it go, and
    /// so do new settings. Returns whether the plan has the setting.
    pub fn hold_setting(
        &mut self,
        node: crate::ir::NodeId,
        parameter: crate::ir::ParameterId,
        value: Option<crate::quantities::ParameterValue>,
    ) -> bool {
        self.renderer.hold_setting(node, parameter, value)
    }

    /// `quota` bounds outstanding observations and unmatched key occurrences.
    /// Taking a completed outcome returns its cell; source identity high-water marks persist.
    /// The caller also admits compiled DSP resources. Retained plan table capacities,
    /// publication and ingress storage are included here.
    pub fn prepare(
        plan: CompiledPlan,
        profile: HostProfile,
        note: NoteSlot,
        sources: &[ConnectionGeneration],
        quota: EventCount,
        ceiling: PreparedBytes,
    ) -> Result<Self, LiveInputError> {
        let caps = profile.capabilities();
        if plan.sample_rate() != caps.sample_rate()
            || plan.channel_layout() != caps.channel_layout()
            || plan.maximum_block_size() != caps.maximum_block_size()
            || plan.max_events_per_quantum() != profile.limits().events().max_events_per_quantum()
            || plan.forward_event_horizon() != profile.limits().events().forward_event_horizon()
        {
            return Err(LiveInputError::Configuration);
        }
        let ranges = plan.note_producer_ranges();
        let max_voices = profile
            .limits()
            .voices()
            .maximum_voices_per_instrument()
            .get();
        if ranges.len() != 1
            || ranges[0].get() == 0
            || ranges[0].get() > max_voices
            || plan.compiled_note_producer().is_some()
            || note.plan() != plan.id()
            || sources.is_empty()
            || quota == EventCount::NONE
            || sources
                .iter()
                .enumerate()
                .any(|(i, source)| sources[..i].contains(source))
        {
            return Err(LiveInputError::Configuration);
        }
        let Some(articulation) = plan
            .note_targets()
            .get(note.index())
            .map(|target| target.articulation)
        else {
            return Err(LiveInputError::Configuration);
        };
        let pitch_tuning = plan.note_magnitudes_of(note).iter().find_map(|mag| {
            if mag.magnitude == crate::node::NoteMagnitude::Pitch {
                mag.tuning
            } else {
                None
            }
        });
        let quota = usize::try_from(quota.get()).map_err(|_| LiveInputError::Bytes)?;
        let table_bytes = plan.host_table_bytes().ok_or(LiveInputError::Bytes)?;
        let addresses = plan.parameter_addresses().iter().filter_map(|a| {
            plan.resolve_controller(a.node)
                .filter(|slot| slot.parameter() == a.slot)
        });
        let count = addresses.clone().count();
        let controller_bytes = count
            .checked_mul(size_of::<expression::Route>())
            .ok_or(LiveInputError::Bytes)?;
        let metadata = quota
            .checked_mul(
                size_of::<Option<Entry>>()
                    + size_of::<Option<Held>>()
                    + size_of::<Option<PreviewHeld>>(),
            )
            .and_then(|bytes| {
                sources
                    .len()
                    .checked_mul(size_of::<Source>())
                    .and_then(|more| bytes.checked_add(more))
            })
            .and_then(|bytes| bytes.checked_add(controller_bytes))
            .and_then(|bytes| bytes.checked_add(size_of::<Self>()))
            .and_then(|bytes| u64::try_from(bytes).ok())
            .and_then(|bytes| bytes.checked_add(table_bytes))
            .ok_or(LiveInputError::Bytes)?;
        if metadata > ceiling.get() {
            return Err(LiveInputError::Bytes);
        }
        let mut controllers = Vec::new();
        controllers
            .try_reserve_exact(count)
            .map_err(|_| LiveInputError::Allocation)?;
        if controllers.capacity() != count {
            return Err(LiveInputError::Bytes);
        }
        controllers.extend(addresses.map(expression::Route::new));
        let (mut control, renderer) = StreamControl::open(
            plan,
            crate::time::StreamAnchor::new(SampleTime::ZERO, crate::time::PlanPosition::ZERO),
        )
        .map_err(preparation)?;
        let arbiter = PublicationArbiter::prepare_one_quantum(&profile).map_err(preparation)?;
        let mut ingress = PerformanceIngress::prepare_arrival(
            &profile,
            control.plan(),
            crate::identity::ProducerId::new(0),
            &renderer,
        )
        .map_err(preparation)?;
        control.latch_store(&mut ingress)?;
        let bytes = PreparedBytes::measured(
            metadata
                .checked_add(ingress.storage_bytes().get())
                .and_then(|n| n.checked_add(arbiter.storage_bytes().get()))
                .ok_or(LiveInputError::Bytes)?,
        );
        if bytes > ceiling {
            return Err(LiveInputError::Bytes);
        }
        Ok(Self {
            controllers: controllers.into_boxed_slice(),
            control,
            renderer,
            parameters: Box::default(),
            parameter_indices: Box::default(),
            failed: false,
            arbiter,
            ingress,
            note,
            pitch_tuning,
            articulation,
            onset_seq: 0,
            entries: slots(quota)?,
            held: slots(quota)?,
            preview: slots(quota)?,
            sources: sources
                .iter()
                .map(|generation| Source {
                    generation: *generation,
                    pedal: [false; 16],
                    serial: 0,
                    bend: [crate::quantities::Cents::ZERO; 16],
                })
                .collect(),
            end: None,
            closed: false,
            bytes,
        })
    }

    /// The plan that plays, to prepare new settings against.
    #[must_use]
    pub fn shared_plan(&self) -> &std::sync::Arc<CompiledPlan> {
        self.control.plan_arc()
    }

    /// Play on with new settings from the next quantum. Every voice and tail is kept.
    pub fn adopt_settings(
        &mut self,
        update: &mut crate::settings::SettingsUpdate,
    ) -> Result<(), crate::settings::SettingsNotTaken> {
        let mut cells = self.parameters.iter();
        if cells.any(|cell| cell.pending.is_some() || cell.staged.is_some()) {
            return Err(crate::settings::SettingsNotTaken::Busy);
        }
        self.control.adopt_settings(&mut self.renderer, update)?;
        Ok(())
    }

    /// Gives this stream, which has not played yet, the place of `old` in the music and its
    /// states that go on: those outside the voices that both plans have.
    pub fn take_over(&mut self, old: &Self) {
        let pairs = crate::settings::lasting_states(old.shared_plan(), self.shared_plan());
        self.renderer.inherit_states(&old.renderer, &pairs);
        self.renderer.inherit_position(&old.renderer);
    }

    /// Queue a MIDI 1 event, stamped as an arrival, with optional per-note articulation (`legato`,
    /// explicit `glide`, and `vibrato`). Resolves articulation coefficients off-thread
    /// against the target note slot's tuning and sample rate before admitting the cell.
    ///
    /// On a `Polyphonic` target, per-note `legato` continues the most recent live held
    /// voice on the same `(source, channel)` without retriggering envelopes or disturbing
    /// voices owned by other sources. On `Mono`, `Unison`, and `Legato` targets, it
    /// continues the active voice without retriggering envelopes. Non-`NoteOn` events
    /// ignore `articulation` and are queued normally.
    pub fn queue_articulated(
        &mut self,
        id: AuditionId,
        nominal: SampleTime,
        input: Midi1Input,
        articulation: crate::articulation::NoteArticulation,
    ) -> Result<(), LiveInputError> {
        let prepared = if let crate::midi_input::Midi1Event::NoteOn { key, .. } = input.event() {
            let plan = self.control.plan();
            let tuning = self
                .pitch_tuning
                .and_then(|slot| plan.prepared_tunings().get(slot.index()));
            crate::articulation::PreparedVoiceArticulation::prepare(
                articulation,
                key,
                tuning,
                plan.sample_rate(),
            )?
        } else {
            crate::articulation::PreparedVoiceArticulation::NONE
        };
        let legato = matches!(input.event(), crate::midi_input::Midi1Event::NoteOn { .. })
            && articulation.legato;
        self.queue_prepared(id, nominal, input, prepared, legato, None)
    }

    /// Queue a MIDI 1 `KeyRelease` targeting a specific prior onset `AuditionId`
    /// from the same source. Preserves exact occurrence identity when same-key legato notes
    /// overlap or abut out of FIFO release order.
    pub fn queue_release_for(
        &mut self,
        id: AuditionId,
        nominal: SampleTime,
        input: Midi1Input,
        target_onset: AuditionId,
    ) -> Result<(), LiveInputError> {
        if !matches!(
            input.event(),
            crate::midi_input::Midi1Event::KeyRelease { .. }
        ) || target_onset.source() != id.source()
        {
            return Err(LiveInputError::Identity);
        }
        self.queue_prepared(
            id,
            nominal,
            input,
            crate::articulation::PreparedVoiceArticulation::NONE,
            false,
            Some(target_onset),
        )
    }

    pub const fn bytes(&self) -> PreparedBytes {
        self.bytes
    }
    pub const fn epoch(&self) -> StreamEpoch {
        self.renderer.epoch()
    }
    pub const fn clock(&self) -> SampleTime {
        self.renderer.clock()
    }
    /// Takes back a note-on that has not been played, with the releases aimed at it, as if
    /// none had been queued. `withdrawn` gets the identity of each. A note-on that has been
    /// played stays, and so does an event with an outcome.
    pub fn withdraw_onset(&mut self, onset: AuditionId, mut withdrawn: impl FnMut(AuditionId)) {
        let waits = |entry: &Entry| entry.outcome.is_none() && entry.staged.is_none();
        if !self.entries.iter().flatten().any(|entry| {
            entry.id == onset
                && waits(entry)
                && matches!(
                    entry.input.event(),
                    crate::midi_input::Midi1Event::NoteOn { .. }
                )
        }) {
            return;
        }
        for cell in &mut self.entries {
            if let Some(entry) = cell
                && waits(entry)
                && (entry.id == onset || entry.target_onset == Some(onset))
            {
                withdrawn(entry.id);
                *cell = None;
            }
        }
    }
    /// Ends the queued notes of `source` now. Each note-on that has not been played is taken
    /// back, see [`Self::withdraw_onset`], and each release that waits for its time and is
    /// aimed at a played note is due at once. The oldest note ends first, so that a Mono or
    /// Legato voice does not return to a note that ends as well.
    pub fn cut_queued(
        &mut self,
        source: ConnectionGeneration,
        mut withdrawn: impl FnMut(AuditionId),
    ) {
        for index in 0..self.entries.len() {
            if let Some(entry) = self.entries.get(index).copied().flatten()
                && entry.id.source == source
            {
                self.withdraw_onset(entry.id, &mut withdrawn);
            }
        }
        let now = self.clock();
        let waits = |entry: &Entry| {
            entry.id.source == source && entry.outcome.is_none() && entry.staged.is_none()
        };
        for entry in self.entries.iter_mut().flatten() {
            if waits(entry) && entry.target_onset.is_some() {
                entry.nominal = entry.nominal.min(now);
            }
        }
        // Events that are due together are played in the order of their serials, so the release
        // of an older note must have a lower serial. Each exchange takes away one wrong pair.
        let mut ordered = false;
        while !ordered {
            ordered = true;
            for index in 1..self.entries.len() {
                let (left, right) = self.entries.split_at_mut(index);
                let Some(release) = right.first_mut().and_then(Option::as_mut) else {
                    continue;
                };
                for other in left.iter_mut().flatten() {
                    if let (Some(onset), Some(other_onset)) =
                        (release.target_onset, other.target_onset)
                        && waits(release)
                        && waits(other)
                        && (release.id.serial < other.id.serial)
                            != (onset.serial < other_onset.serial)
                        && onset != other_onset
                    {
                        std::mem::swap(&mut release.target_onset, &mut other.target_onset);
                        std::mem::swap(&mut release.input, &mut other.input);
                        ordered = false;
                    }
                }
            }
        }
    }
    /// What the renderer has counted since this stream was prepared.
    pub const fn diagnostics(&self) -> &crate::diagnostics::DiagnosticsReport {
        self.renderer.diagnostics()
    }
    pub fn outcomes(&self) -> impl Iterator<Item = (AuditionId, AuditionOutcome)> + '_ {
        self.entries
            .iter()
            .flatten()
            .filter_map(|entry| entry.outcome.map(|outcome| (entry.id, outcome)))
    }
}

impl LiveInputStream {
    /// Inspect an active sampler between renders, using a node slot from this
    /// stream's plan. Returns the selected zone and next prepared PCM frame.
    pub fn sampler_position(
        &self,
        node: crate::plan::NodeSlot,
    ) -> Option<(
        crate::sample::prepared::SamplerCursor,
        crate::sample::SampleFrame,
    )> {
        self.renderer.sampler_position(node)
    }
}
