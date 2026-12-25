//! Lock-free, allocation-free cross-thread observation transport (`ADR-0027`, `HOST-INV-023`).
//!
//! Splits observation across a single audio-thread producer ([`TelemetryProducer`]) and a
//! single non-real-time consumer ([`TelemetryConsumer`]):
//! - The consumer can subscribe, unsubscribe, and adjust decimation while audio renders,
//!   without blocking or allocating on the audio thread.
//! - Each slot holds a fixed preallocated ring of `AtomicU32` sample bits protected by a
//!   `begin_write`/`end_write` overwrite protocol so a reader never observes torn frames and
//!   evicted oldest frames are counted explicitly (`HOST-INV-019`).
//! - Plan switches remap every dynamically active tap at the exact quantum boundary via
//!   [`TelemetryHandoff`] without mixing samples across plans.

pub(crate) mod hot;

use super::{NEXT_STORE_ID, ObservationGeneration, ObservationHandoffError, StoreId, TapMetadata};
use crate::node::TapData;
use crate::oversampling::InstrumentRate;
use crate::plan::{CompiledPlan, PlanId, TapSlot};
use crate::profile::HostProfile;
use crate::quantities::{ChannelLayout, PreparedBytes, QuantumBytes, TapCount};
use crate::time::{FrameCount, QUANTUM_FRAMES};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use thiserror::Error;

pub(crate) const MAX_TELEMETRY_CHANNELS: usize = 2;

pub(super) const STATE_INACTIVE: u8 = 0;
pub(super) const STATE_ACTIVE: u8 = 1;
pub(super) const STATE_ENDED: u8 = 2;
pub(super) const STATE_HANDING_OFF: u8 = 3;

pub(super) const DECIMATION_RAW: u8 = 0;
pub(super) const DECIMATION_STRIDE: u8 = 1;
pub(super) const DECIMATION_PEAK_MAGNITUDE: u8 = 2;

pub(super) const POLICY_SUB_GEN_SHIFT: u32 = 34;
pub(super) const POLICY_MODE_SHIFT: u32 = 32;
pub(super) const MAX_POLICY_SUB_GEN: u64 = (1_u64 << 30) - 1;

pub(super) const fn pack_policy(sub_gen: u64, mode: u8, factor: u32) -> u64 {
    ((sub_gen & MAX_POLICY_SUB_GEN) << POLICY_SUB_GEN_SHIFT)
        | ((mode as u64 & 0x3) << POLICY_MODE_SHIFT)
        | (factor as u64)
}

pub(super) const RATE_BASE: u8 = 1;
pub(super) const RATE_DOUBLE: u8 = 2;
pub(super) const RATE_QUADRUPLE: u8 = 4;

pub(super) const LAYOUT_MONO: u8 = 1;
pub(super) const LAYOUT_STEREO: u8 = 2;

pub(super) const DATA_AUDIO: u8 = 0;

const MAX_READ_RETRIES: usize = 4;

/// Positive integer decimation factor for a telemetry subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct DecimationFactor(NonZeroU32);

impl DecimationFactor {
    /// No decimation (`1:1` raw frames).
    pub const ONE: Self = Self(NonZeroU32::MIN);

    /// Construct a validated positive decimation factor (`>= 1`).
    pub fn new(factor: u32) -> Result<Self, TelemetryRefused> {
        NonZeroU32::new(factor)
            .map(Self)
            .ok_or(TelemetryRefused::InvalidDecimationFactor)
    }

    /// Raw factor as `u32`.
    pub const fn as_u32(self) -> u32 {
        self.0.get()
    }

    /// Raw factor as `usize`.
    pub const fn as_usize(self) -> usize {
        self.0.get() as usize
    }
}

/// Host-owned decimation policy applied per telemetry subscription (`ADR-0027` clause 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[must_use]
pub enum Decimation {
    /// Emit every rendered frame (`1:1`).
    #[default]
    Raw,
    /// Emit the first frame of every `factor`-frame window.
    Stride(DecimationFactor),
    /// Emit the per-channel maximum absolute magnitude over every `factor`-frame window.
    PeakMagnitude(DecimationFactor),
}

impl Decimation {
    /// Effective positive decimation factor.
    pub const fn factor(self) -> DecimationFactor {
        match self {
            Self::Raw => DecimationFactor::ONE,
            Self::Stride(factor) | Self::PeakMagnitude(factor) => factor,
        }
    }

    const fn mode_tag(self) -> u8 {
        match self {
            Self::Raw => DECIMATION_RAW,
            Self::Stride(_) => DECIMATION_STRIDE,
            Self::PeakMagnitude(_) => DECIMATION_PEAK_MAGNITUDE,
        }
    }
}

/// Handle identifying one active cross-thread telemetry subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct TelemetryHandle {
    transport: StoreId,
    slot: usize,
    subscription_id: u64,
}

impl TelemetryHandle {
    /// Identity of the transport that issued this handle.
    pub const fn transport(self) -> StoreId {
        self.transport
    }

    /// Fixed slot index inside the transport pool.
    #[must_use]
    pub const fn slot(self) -> usize {
        self.slot
    }
}

/// Outcome of one non-blocking consumer read from a [`TelemetryConsumer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct TelemetryRead {
    /// Plan that produced every frame returned by this read.
    pub plan: PlanId,
    /// Transport handoff generation for these frames.
    pub generation: ObservationGeneration,
    /// Signal layout, data domain, and oversampling rate of this tap.
    pub metadata: TapMetadata,
    /// Active decimation policy for the returned frames.
    pub decimation: Decimation,
    /// Whether the underlying tap ended (e.g. removed by a plan switch or ended session).
    pub ended: bool,
    /// Decimated frames copied into the caller's slice.
    pub frames: FrameCount,
    /// Unread decimated frames lost to ring eviction, concurrent wrap, or plan handoff.
    pub dropped: FrameCount,
    /// Unread decimated frames still available in the ring after this read.
    pub behind: FrameCount,
}

/// Why a telemetry transport preparation or subscription operation was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TelemetryRefused {
    /// Transport identity space is exhausted.
    #[error("telemetry transport identity space is exhausted")]
    IdentityExhausted,
    /// Pool capacity must allow at least one slot.
    #[error("telemetry transport requires at least one subscription slot")]
    ZeroSlotCapacity,
    /// Requested subscription pool exceeds the host profile's observation tap budget.
    #[error("telemetry slot capacity {requested} exceeds host max_observation_taps {limit}")]
    ExceedsHostTapLimit {
        requested: TapCount,
        limit: TapCount,
    },
    /// Decimation factor must be at least 1.
    #[error("telemetry decimation factor must be at least 1")]
    InvalidDecimationFactor,
    /// All preallocated subscription slots are occupied.
    #[error("telemetry pool is full ({capacity} slots occupied)")]
    PoolFull { capacity: TapCount },
    /// Tap channel layout exceeds the transport's preallocated per-slot width.
    #[error("tap channel layout {layout:?} exceeds transport width {max_channels}")]
    UnsupportedChannelLayout {
        layout: ChannelLayout,
        max_channels: usize,
    },
    /// The slot or plan does not belong to the active plan.
    #[error("tap slot of plan {slot} and plan {plan} offered while active plan is {active}")]
    ForeignPlan {
        slot: PlanId,
        plan: PlanId,
        active: PlanId,
    },
    /// The producer switched to a newer plan concurrently during subscription.
    #[error("plan {offered} became stale concurrently; active plan is {active}")]
    StalePlan { offered: PlanId, active: PlanId },
    /// The plan holds no tap at that index.
    #[error("the plan holds {taps} taps and has none at index {index}")]
    UnknownTap { index: usize, taps: TapCount },
    /// The tap already has an active subscription in this transport.
    #[error("tap {index} already has an active telemetry subscription")]
    AlreadySubscribed { index: usize },
    /// The tap's compiled metadata or geometry is invalid.
    #[error("tap {index} has inconsistent region or channel geometry")]
    InvalidTapGeometry { index: usize },
    /// The profile's ring length does not fit the address space or allocation failed.
    #[error("a telemetry ring of {frames} frames is not representable here")]
    RingUnrepresentable { frames: FrameCount },
    /// The paired producer has ended or been dropped; no further quanta can be produced.
    #[error("telemetry transport has ended")]
    TransportEnded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RemappedTap {
    pub(super) slot: TapSlot,
    pub(super) metadata: TapMetadata,
}

/// Complete off-thread tap remap table bound to one issuing [`TelemetryProducer`] identity
/// and source [`ObservationGeneration`] (`ADR-0084`).
///
/// Maps every tap index in `old` (`0..old.taps().len()`) to its surviving `(slot, metadata)`
/// in `new`, so subscriptions added after preparation while a replacement compiles still
/// hand off cleanly at the exact quantum boundary.
#[derive(Debug)]
#[must_use]
pub struct TelemetryHandoff {
    pub(super) store: StoreId,
    pub(super) generation: ObservationGeneration,
    pub(super) old: PlanId,
    pub(super) new: PlanId,
    pub(super) remap: Vec<Option<RemappedTap>>,
}

impl TelemetryHandoff {
    pub(super) fn prepare_for(
        store: StoreId,
        generation: ObservationGeneration,
        active_plan: PlanId,
        old: &CompiledPlan,
        new: &CompiledPlan,
        allowance: PreparedBytes,
        mut resolve: impl FnMut(TapSlot) -> Option<TapSlot>,
    ) -> Result<Self, ObservationHandoffError> {
        if active_plan != old.id() {
            return Err(ObservationHandoffError::Origin);
        }
        if generation.next().is_none() {
            return Err(ObservationHandoffError::Exhausted);
        }
        if old.sample_rate() != new.sample_rate() {
            return Err(ObservationHandoffError::Geometry);
        }
        let len = old.taps().len();
        let bytes = |capacity: usize| {
            capacity
                .checked_mul(size_of::<Option<RemappedTap>>())
                .and_then(|b| b.checked_add(size_of::<Self>()))
                .and_then(|b| u64::try_from(b).ok())
                .filter(|b| *b <= allowance.get())
                .ok_or(ObservationHandoffError::Bytes)
        };
        bytes(len)?;
        let mut remap: Vec<Option<RemappedTap>> = Vec::new();
        remap
            .try_reserve_exact(len)
            .map_err(|_| ObservationHandoffError::Allocation)?;
        bytes(remap.capacity())?;

        for (index, _) in old.taps().iter().enumerate() {
            let slot = TapSlot::new(old.id(), index);
            let old_meta = old
                .tap_metadata(slot)
                .ok_or(ObservationHandoffError::Geometry)?;
            let mapped = match resolve(slot) {
                Some(dst) => {
                    if dst.plan() != new.id() {
                        return Err(ObservationHandoffError::Geometry);
                    }
                    let dst_meta = new
                        .tap_metadata(dst)
                        .ok_or(ObservationHandoffError::Geometry)?;
                    if dst_meta.layout != old_meta.layout || dst_meta.data != old_meta.data {
                        None
                    } else {
                        if remap
                            .iter()
                            .flatten()
                            .any(|existing| existing.slot.index() == dst.index())
                        {
                            return Err(ObservationHandoffError::Geometry);
                        }
                        Some(RemappedTap {
                            slot: dst,
                            metadata: dst_meta,
                        })
                    }
                }
                None => None,
            };
            remap.push(mapped);
        }
        Ok(Self {
            store,
            generation,
            old: old.id(),
            new: new.id(),
            remap,
        })
    }

    /// Issuing telemetry transport identity.
    pub const fn store(&self) -> StoreId {
        self.store
    }

    /// Source generation this handoff was issued for.
    pub const fn generation(&self) -> ObservationGeneration {
        self.generation
    }

    /// Source plan this handoff migrates from.
    pub const fn old_plan(&self) -> PlanId {
        self.old
    }

    /// Destination plan this handoff migrates to.
    pub const fn new_plan(&self) -> PlanId {
        self.new
    }
}

pub(super) struct TelemetrySlot {
    pub(super) state: AtomicU8,
    pub(super) tap_index: AtomicU32,
    pub(super) plan_id: AtomicU64,
    pub(super) slot_generation: AtomicU64,
    /// Coherent atomic snapshot packing `(sub_gen: 30 bits, mode: 2 bits, factor: 32 bits)`.
    pub(super) policy_packed: AtomicU64,
    pub(super) handoff_epoch: AtomicU64,
    pub(super) rate_tag: AtomicU8,
    pub(super) layout_tag: AtomicU8,
    pub(super) data_tag: AtomicU8,
    pub(super) begin_write: AtomicU64,
    pub(super) end_write: AtomicU64,
    pub(super) sub_start_frame: AtomicU64,
    pub(super) sub_start_sub_gen: AtomicU64,
    pub(super) gen_start_frame: AtomicU64,
    pub(super) last_written_sub_gen: AtomicU64,
    pub(super) last_written_handoff_epoch: AtomicU64,
    pub(super) capacity_frames: usize,
    pub(super) ring: Box<[AtomicU32]>,
}

impl std::fmt::Debug for TelemetrySlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelemetrySlot")
            .field("state", &self.state.load(Ordering::Relaxed))
            .field("tap_index", &self.tap_index.load(Ordering::Relaxed))
            .field("capacity_frames", &self.capacity_frames)
            .finish()
    }
}

pub(super) struct TelemetryShared {
    pub(super) id: StoreId,
    pub(super) active_plan: AtomicU64,
    pub(super) handoff_generation: AtomicU64,
    pub(super) handoff_in_progress: AtomicBool,
    pub(super) ended: AtomicBool,
    pub(super) ring_frames: FrameCount,
    pub(super) slots: Box<[TelemetrySlot]>,
}

impl std::fmt::Debug for TelemetryShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelemetryShared")
            .field("id", &self.id)
            .field("slots", &self.slots.len())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ProducerSlotState {
    pub(super) seen_sub_gen: u64,
    pub(super) seen_handoff_epoch: u64,
    pub(super) decim_counter: u32,
    pub(super) peak_acc: [f32; MAX_TELEMETRY_CHANNELS],
}

/// Audio-thread half of a cross-thread telemetry transport.
///
/// Wait-free, lock-free, and zero-allocation in `Self::push_quantum`, [`Self::handoff`],
/// and [`Self::end`]. Never drops a [`TelemetryHandoff`] on the audio thread: installed
/// handoffs move into a retired slot for off-thread reclamation via
/// [`Self::take_retired_handoff`].
#[derive(Debug)]
#[must_use]
pub struct TelemetryProducer {
    pub(super) shared: Arc<TelemetryShared>,
    pub(super) active_plan: PlanId,
    pub(super) generation: ObservationGeneration,
    pub(super) slot_states: Box<[ProducerSlotState]>,
    pub(super) staged_handoff: Option<TelemetryHandoff>,
    pub(super) retired_handoff: Option<TelemetryHandoff>,
}

impl TelemetryProducer {
    /// Transport identity matching its paired [`TelemetryConsumer`].
    pub fn id(&self) -> StoreId {
        self.shared.id
    }

    /// Plan currently accepted by this producer.
    pub const fn plan(&self) -> PlanId {
        self.active_plan
    }

    /// Current plan-handoff generation of this producer.
    pub const fn generation(&self) -> ObservationGeneration {
        self.generation
    }

    /// Prepare a complete tap remap bound to this transport and current generation by matching
    /// compiled `(node, port, instance)` tap addresses.
    pub fn prepare_handoff(
        &self,
        old: &CompiledPlan,
        new: &CompiledPlan,
        allowance: PreparedBytes,
    ) -> Result<TelemetryHandoff, ObservationHandoffError> {
        self.prepare_handoff_mapped(old, new, allowance, |slot| {
            let (node, port, instance) = old.tap_address_of(slot)?;
            new.resolve_tap_instance(node, port, instance)
        })
    }

    /// Prepare a complete tap remap bound to this transport and current generation using a
    /// host-supplied stable identity mapper (for compilers whose sequential `CoreNode`
    /// ordinals can shift across structural edits).
    pub fn prepare_handoff_mapped(
        &self,
        old: &CompiledPlan,
        new: &CompiledPlan,
        allowance: PreparedBytes,
        resolve: impl FnMut(TapSlot) -> Option<TapSlot>,
    ) -> Result<TelemetryHandoff, ObservationHandoffError> {
        TelemetryHandoff::prepare_for(
            self.shared.id,
            self.generation,
            self.active_plan,
            old,
            new,
            allowance,
            resolve,
        )
    }

    /// Stage an off-thread prepared [`TelemetryHandoff`] to execute atomically on the next
    /// matching [`super::ObservationSubscriptions::handoff`].
    ///
    /// Returns any previously staged handoff for off-thread disposal.
    pub fn stage_handoff(&mut self, handoff: TelemetryHandoff) -> Option<TelemetryHandoff> {
        self.staged_handoff.replace(handoff)
    }

    /// Clear any staged handoff off-thread (e.g. when a replacement carries a refused
    /// observation admission so subscriptions should end instead of remapping).
    pub fn clear_staged_handoff(&mut self) -> Option<TelemetryHandoff> {
        self.staged_handoff.take()
    }

    /// Reclaim a retired [`TelemetryHandoff`] off the audio thread after a plan switch.
    pub fn take_retired_handoff(&mut self) -> Option<TelemetryHandoff> {
        self.retired_handoff.take()
    }

    /// Whether this producer has never published samples, accumulated decimation state,
    /// handed off, staged a handoff, or ended.
    #[must_use]
    pub fn is_pristine(&self) -> bool {
        self.generation.as_u64() == 0
            && !self.shared.ended.load(Ordering::Acquire)
            && self.staged_handoff.is_none()
            && self.retired_handoff.is_none()
            && self.slot_states.iter().all(|state| {
                state.seen_sub_gen == 0 && state.seen_handoff_epoch == 0 && state.decim_counter == 0
            })
            && self.shared.slots.iter().all(|slot| {
                slot.end_write.load(Ordering::Acquire) == 0
                    && slot.handoff_epoch.load(Ordering::Acquire) == 0
            })
    }

    /// Total heap bytes backing this producer's shared slots, sample rings, local slot states,
    /// and any staged or retired handoff remap tables.
    #[must_use]
    pub fn prepared_bytes(&self) -> Option<PreparedBytes> {
        let mut bytes = size_of::<TelemetryShared>().checked_add(
            self.slot_states
                .len()
                .checked_mul(size_of::<ProducerSlotState>())?,
        )?;
        bytes = bytes.checked_add(
            self.shared
                .slots
                .len()
                .checked_mul(size_of::<TelemetrySlot>())?,
        )?;
        for slot in &self.shared.slots {
            bytes = bytes.checked_add(slot.ring.len().checked_mul(size_of::<AtomicU32>())?)?;
        }
        for handoff in [&self.staged_handoff, &self.retired_handoff]
            .into_iter()
            .flatten()
        {
            bytes = bytes.checked_add(
                size_of::<TelemetryHandoff>().checked_add(
                    handoff
                        .remap
                        .capacity()
                        .checked_mul(size_of::<Option<RemappedTap>>())?,
                )?,
            )?;
        }
        Some(PreparedBytes::measured(u64::try_from(bytes).ok()?))
    }
}

impl Drop for TelemetryProducer {
    fn drop(&mut self) {
        self.end();
    }
}

#[derive(Debug, Clone, Copy)]
struct ConsumerSlot {
    active: bool,
    subscription_id: u64,
    sub_generation: u64,
    seen_handoff_epoch: u64,
    consumed: u64,
    synced: bool,
    policy_change_pending: bool,
    decimation: Decimation,
    last_plan: PlanId,
    last_generation: ObservationGeneration,
    last_metadata: TapMetadata,
    last_ended: bool,
}

impl Default for ConsumerSlot {
    fn default() -> Self {
        Self {
            active: false,
            subscription_id: 0,
            sub_generation: 0,
            seen_handoff_epoch: 0,
            consumed: 0,
            synced: false,
            policy_change_pending: false,
            decimation: Decimation::Raw,
            last_plan: PlanId::FILL,
            last_generation: ObservationGeneration(0),
            last_metadata: build_tap_metadata(
                ChannelLayout::Mono,
                TapData::Audio,
                InstrumentRate::Base,
            ),
            last_ended: false,
        }
    }
}

/// Non-real-time control/analysis half of a cross-thread telemetry transport.
///
/// Can subscribe, unsubscribe, update decimation, and drain frames concurrently while the
/// audio thread renders with its paired [`TelemetryProducer`].
#[derive(Debug)]
#[must_use]
pub struct TelemetryConsumer {
    shared: Arc<TelemetryShared>,
    next_subscription_id: u64,
    slots: Vec<ConsumerSlot>,
}

/// Constructor namespace for lock-free cross-thread telemetry transports.
pub struct TelemetryTransport;

impl TelemetryTransport {
    /// Prepare a paired `(TelemetryProducer, TelemetryConsumer)` with `slot_capacity`
    /// preallocated ring buffers sized by `profile`'s `telemetry_ring_frames`.
    pub fn prepare(
        profile: &HostProfile,
        plan: &CompiledPlan,
        slot_capacity: TapCount,
    ) -> Result<(TelemetryProducer, TelemetryConsumer), TelemetryRefused> {
        let count = usize::try_from(slot_capacity.get()).unwrap_or(0);
        if count == 0 {
            return Err(TelemetryRefused::ZeroSlotCapacity);
        }
        let max_taps = profile.limits().observation().max_observation_taps();
        if slot_capacity.get() > max_taps.get() {
            return Err(TelemetryRefused::ExceedsHostTapLimit {
                requested: slot_capacity,
                limit: max_taps,
            });
        }
        let ring_frames = profile.limits().observation().telemetry_ring_frames();
        let Some(capacity_frames) = ring_frames.as_usize().filter(|&n| n > 0) else {
            return Err(TelemetryRefused::RingUnrepresentable {
                frames: ring_frames,
            });
        };
        let samples_per_slot = capacity_frames
            .checked_mul(MAX_TELEMETRY_CHANNELS)
            .filter(|samples| *samples <= isize::MAX as usize / size_of::<AtomicU32>())
            .ok_or(TelemetryRefused::RingUnrepresentable {
                frames: ring_frames,
            })?;
        // Check aggregate ring allocation does not overflow address space.
        let _total_samples = samples_per_slot
            .checked_mul(count)
            .filter(|total| *total <= isize::MAX as usize / size_of::<AtomicU32>())
            .ok_or(TelemetryRefused::RingUnrepresentable {
                frames: ring_frames,
            })?;

        let id = StoreId::issue(&NEXT_STORE_ID).map_err(|_| TelemetryRefused::IdentityExhausted)?;
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(count)
            .map_err(|_| TelemetryRefused::RingUnrepresentable {
                frames: ring_frames,
            })?;
        for _ in 0..count {
            let mut ring = Vec::new();
            ring.try_reserve_exact(samples_per_slot).map_err(|_| {
                TelemetryRefused::RingUnrepresentable {
                    frames: ring_frames,
                }
            })?;
            ring.resize_with(samples_per_slot, || AtomicU32::new(0));
            slots.push(TelemetrySlot {
                state: AtomicU8::new(STATE_INACTIVE),
                tap_index: AtomicU32::new(u32::MAX),
                plan_id: AtomicU64::new(PlanId::FILL.as_u64()),
                slot_generation: AtomicU64::new(0),
                policy_packed: AtomicU64::new(pack_policy(0, DECIMATION_RAW, 1)),
                handoff_epoch: AtomicU64::new(0),
                rate_tag: AtomicU8::new(RATE_BASE),
                layout_tag: AtomicU8::new(LAYOUT_MONO),
                data_tag: AtomicU8::new(DATA_AUDIO),
                begin_write: AtomicU64::new(0),
                end_write: AtomicU64::new(0),
                sub_start_frame: AtomicU64::new(0),
                sub_start_sub_gen: AtomicU64::new(0),
                gen_start_frame: AtomicU64::new(0),
                last_written_sub_gen: AtomicU64::new(0),
                last_written_handoff_epoch: AtomicU64::new(0),
                capacity_frames,
                ring: ring.into_boxed_slice(),
            });
        }

        let mut producer_states = Vec::new();
        producer_states.try_reserve_exact(count).map_err(|_| {
            TelemetryRefused::RingUnrepresentable {
                frames: ring_frames,
            }
        })?;
        producer_states.resize(count, ProducerSlotState::default());

        let mut consumer_slots = Vec::new();
        consumer_slots.try_reserve_exact(count).map_err(|_| {
            TelemetryRefused::RingUnrepresentable {
                frames: ring_frames,
            }
        })?;
        consumer_slots.resize(count, ConsumerSlot::default());

        let shared = Arc::new(TelemetryShared {
            id,
            active_plan: AtomicU64::new(plan.id().as_u64()),
            handoff_generation: AtomicU64::new(0),
            handoff_in_progress: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            ring_frames,
            slots: slots.into_boxed_slice(),
        });

        let producer = TelemetryProducer {
            shared: Arc::clone(&shared),
            active_plan: plan.id(),
            generation: ObservationGeneration(0),
            slot_states: producer_states.into_boxed_slice(),
            staged_handoff: None,
            retired_handoff: None,
        };
        let consumer = TelemetryConsumer {
            shared,
            next_subscription_id: 1,
            slots: consumer_slots,
        };
        Ok((producer, consumer))
    }
}

pub(super) const fn encode_rate(rate: InstrumentRate) -> u8 {
    match rate {
        InstrumentRate::Base => RATE_BASE,
        InstrumentRate::Double => RATE_DOUBLE,
        InstrumentRate::Quadruple => RATE_QUADRUPLE,
    }
}

const fn decode_rate(tag: u8) -> InstrumentRate {
    match tag {
        RATE_DOUBLE => InstrumentRate::Double,
        RATE_QUADRUPLE => InstrumentRate::Quadruple,
        _ => InstrumentRate::Base,
    }
}

const fn encode_layout(layout: ChannelLayout) -> Option<u8> {
    match layout {
        ChannelLayout::Mono => Some(LAYOUT_MONO),
        ChannelLayout::Stereo => Some(LAYOUT_STEREO),
    }
}

const fn decode_layout(tag: u8) -> ChannelLayout {
    match tag {
        LAYOUT_STEREO => ChannelLayout::Stereo,
        _ => ChannelLayout::Mono,
    }
}

const fn encode_data(data: TapData) -> u8 {
    match data {
        TapData::Audio => DATA_AUDIO,
    }
}

const fn decode_data(_tag: u8) -> TapData {
    TapData::Audio
}

const fn build_tap_metadata(
    layout: ChannelLayout,
    data: TapData,
    rate: InstrumentRate,
) -> TapMetadata {
    let factor: u64 = match rate {
        InstrumentRate::Base => 1,
        InstrumentRate::Double => 2,
        InstrumentRate::Quadruple => 4,
    };
    let frames = (QUANTUM_FRAMES as u64) * factor;
    let channels = layout.channels() as u64;
    let bytes = frames * channels * (size_of::<f32>() as u64);
    TapMetadata {
        data,
        rate,
        layout,
        frames_per_quantum: FrameCount::new(frames),
        bytes_per_quantum: QuantumBytes::measured(bytes),
    }
}

impl TelemetryConsumer {
    /// Transport identity matching its paired [`TelemetryProducer`].
    pub fn id(&self) -> StoreId {
        self.shared.id
    }

    /// Currently active plan observed by the producer.
    pub fn active_plan(&self) -> PlanId {
        PlanId::from_raw(self.shared.active_plan.load(Ordering::Acquire))
    }

    /// Current plan-handoff generation of the transport.
    pub fn generation(&self) -> ObservationGeneration {
        ObservationGeneration(self.shared.handoff_generation.load(Ordering::Acquire))
    }

    /// Maximum concurrent subscriptions this transport can hold.
    #[must_use]
    pub fn slot_capacity(&self) -> usize {
        self.slots.len()
    }

    /// Number of currently occupied consumer subscriptions.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.slots.iter().filter(|s| s.active).count()
    }

    /// Ring capacity in decimated frames per slot.
    pub fn ring_frames(&self) -> FrameCount {
        self.shared.ring_frames
    }

    /// Dynamically subscribe to a declared tap on the active plan while audio renders.
    pub fn subscribe(
        &mut self,
        plan: &CompiledPlan,
        slot: TapSlot,
        decimation: Decimation,
    ) -> Result<TelemetryHandle, TelemetryRefused> {
        if self.shared.ended.load(Ordering::Acquire) {
            return Err(TelemetryRefused::TransportEnded);
        }
        // Wait until any in-flight plan handoff has finished remapping all existing slots
        // so both the active-plan check and duplicate detection observe a quiescent plan table.
        let (active, active_gen) = loop {
            while self.shared.handoff_in_progress.load(Ordering::Acquire) {
                std::hint::spin_loop();
            }
            let active = self.active_plan();
            let handoff_gen = self.shared.handoff_generation.load(Ordering::Acquire);
            std::sync::atomic::fence(Ordering::SeqCst);
            if !self.shared.handoff_in_progress.load(Ordering::Acquire) {
                break (active, handoff_gen);
            }
        };
        if slot.plan() != plan.id() || plan.id() != active {
            return Err(TelemetryRefused::ForeignPlan {
                slot: slot.plan(),
                plan: plan.id(),
                active,
            });
        }
        let taps = plan.taps();
        if taps.get(slot.index()).is_none() {
            return Err(TelemetryRefused::UnknownTap {
                index: slot.index(),
                taps: TapCount::measured(u32::try_from(taps.len()).unwrap_or(u32::MAX)),
            });
        }
        let tap_index = u32::try_from(slot.index()).map_err(|_| TelemetryRefused::UnknownTap {
            index: slot.index(),
            taps: TapCount::measured(u32::try_from(taps.len()).unwrap_or(u32::MAX)),
        })?;
        let Some(metadata) = plan.tap_metadata(slot) else {
            return Err(TelemetryRefused::InvalidTapGeometry {
                index: slot.index(),
            });
        };
        let Some(layout_tag) = encode_layout(metadata.layout) else {
            return Err(TelemetryRefused::UnsupportedChannelLayout {
                layout: metadata.layout,
                max_channels: MAX_TELEMETRY_CHANNELS,
            });
        };

        // Check duplicate active subscription on the same tap for the active plan/generation.
        // Wait out any transient STATE_HANDING_OFF and abort with StalePlan if a concurrent
        // handoff began so two subscriptions can never race into the same successor tap.
        for (idx, local) in self.slots.iter().enumerate() {
            if local.active {
                let shared_slot = &self.shared.slots[idx];
                while shared_slot.state.load(Ordering::Acquire) == STATE_HANDING_OFF {
                    std::hint::spin_loop();
                }
                if shared_slot.state.load(Ordering::Acquire) == STATE_ACTIVE {
                    let s_plan = PlanId::from_raw(shared_slot.plan_id.load(Ordering::Acquire));
                    let s_gen = shared_slot.slot_generation.load(Ordering::Acquire);
                    if s_plan != plan.id() || s_gen != active_gen {
                        return Err(TelemetryRefused::StalePlan {
                            offered: plan.id(),
                            active: self.active_plan(),
                        });
                    }
                    if shared_slot.tap_index.load(Ordering::Acquire) == tap_index {
                        return Err(TelemetryRefused::AlreadySubscribed {
                            index: slot.index(),
                        });
                    }
                }
            }
        }
        if self.shared.handoff_in_progress.load(Ordering::Acquire)
            || self.shared.handoff_generation.load(Ordering::Acquire) != active_gen
            || self.active_plan() != plan.id()
        {
            return Err(TelemetryRefused::StalePlan {
                offered: plan.id(),
                active: self.active_plan(),
            });
        }

        let Some(free_idx) = self.slots.iter().position(|s| !s.active) else {
            return Err(TelemetryRefused::PoolFull {
                capacity: TapCount::measured(u32::try_from(self.slots.len()).unwrap_or(u32::MAX)),
            });
        };

        let subscription_id = self.next_subscription_id;
        self.next_subscription_id = self
            .next_subscription_id
            .checked_add(1)
            .ok_or(TelemetryRefused::IdentityExhausted)?;

        let shared_slot = &self.shared.slots[free_idx];
        // Wait out any in-flight producer handoff on this slot before mutating descriptors.
        while shared_slot.state.load(Ordering::Acquire) == STATE_HANDING_OFF {
            std::hint::spin_loop();
        }
        // Deactivate first so producer will not read half-updated descriptor fields.
        shared_slot.state.store(STATE_INACTIVE, Ordering::Release);
        let prev_sub_gen =
            shared_slot.policy_packed.load(Ordering::Relaxed) >> POLICY_SUB_GEN_SHIFT;
        let new_sub_gen = prev_sub_gen
            .checked_add(1)
            .filter(|&g| g <= MAX_POLICY_SUB_GEN)
            .ok_or(TelemetryRefused::IdentityExhausted)?;
        let seen_handoff_epoch = loop {
            let epoch = shared_slot.handoff_epoch.load(Ordering::Acquire);
            if epoch & 1 == 0 {
                break epoch;
            }
            std::hint::spin_loop();
        };
        let baseline_end = shared_slot.end_write.load(Ordering::Acquire);

        shared_slot.tap_index.store(tap_index, Ordering::Relaxed);
        shared_slot
            .plan_id
            .store(plan.id().as_u64(), Ordering::Relaxed);
        shared_slot
            .slot_generation
            .store(active_gen, Ordering::Relaxed);
        shared_slot
            .rate_tag
            .store(encode_rate(metadata.rate), Ordering::Relaxed);
        shared_slot.layout_tag.store(layout_tag, Ordering::Relaxed);
        shared_slot
            .data_tag
            .store(encode_data(metadata.data), Ordering::Relaxed);
        // Anchor subscription and generation start frames to baseline_end while inactive so
        // no reader can ever observe a prior subscription's cursor after slot reuse.
        shared_slot
            .sub_start_frame
            .store(baseline_end, Ordering::Relaxed);
        shared_slot
            .sub_start_sub_gen
            .store(new_sub_gen, Ordering::Relaxed);
        shared_slot
            .gen_start_frame
            .store(baseline_end, Ordering::Relaxed);
        shared_slot.policy_packed.store(
            pack_policy(
                new_sub_gen,
                decimation.mode_tag(),
                decimation.factor().as_u32(),
            ),
            Ordering::Release,
        );

        // SeqCst activation + ended/active_plan recheck linearizes against end() and handoff().
        shared_slot.state.store(STATE_ACTIVE, Ordering::SeqCst);
        if self.shared.ended.load(Ordering::SeqCst) {
            while shared_slot.state.load(Ordering::Acquire) == STATE_HANDING_OFF {
                std::hint::spin_loop();
            }
            shared_slot.state.store(STATE_INACTIVE, Ordering::Release);
            return Err(TelemetryRefused::TransportEnded);
        }
        let mut last_plan = plan.id();
        let mut last_generation = ObservationGeneration(active_gen);
        let mut last_metadata = metadata;
        let mut last_ended = false;

        let current_active = PlanId::from_raw(self.shared.active_plan.load(Ordering::SeqCst));
        let current_gen = self.shared.handoff_generation.load(Ordering::SeqCst);
        let in_progress = self.shared.handoff_in_progress.load(Ordering::SeqCst);
        if current_active != plan.id() || current_gen != active_gen || in_progress {
            // Wait until the handoff (including any same-plan reset) finishes remapping slots,
            // then inspect whether our slot was migrated WITHOUT ever hiding a live
            // successor subscription behind STATE_INACTIVE.
            loop {
                while self.shared.handoff_in_progress.load(Ordering::Acquire) {
                    std::hint::spin_loop();
                }
                let cur_state = shared_slot.state.load(Ordering::Acquire);
                if cur_state == STATE_HANDING_OFF {
                    std::hint::spin_loop();
                    continue;
                }
                let cur_epoch = shared_slot.handoff_epoch.load(Ordering::Acquire);
                if cur_epoch & 1 != 0 {
                    std::hint::spin_loop();
                    continue;
                }
                let slot_plan = PlanId::from_raw(shared_slot.plan_id.load(Ordering::Acquire));
                let slot_gen = shared_slot.slot_generation.load(Ordering::Acquire);
                if slot_plan == plan.id() && slot_gen == active_gen {
                    // The handoff moved past `free_idx` before we activated; back out cleanly.
                    if cur_state == STATE_ACTIVE {
                        match shared_slot.state.compare_exchange(
                            STATE_ACTIVE,
                            STATE_INACTIVE,
                            Ordering::SeqCst,
                            Ordering::Acquire,
                        ) {
                            Ok(_) | Err(STATE_INACTIVE | STATE_ENDED) => {
                                return Err(TelemetryRefused::StalePlan {
                                    offered: plan.id(),
                                    active: self.active_plan(),
                                });
                            }
                            Err(_) => {
                                std::hint::spin_loop();
                                continue;
                            }
                        }
                    }
                    return Err(TelemetryRefused::StalePlan {
                        offered: plan.id(),
                        active: self.active_plan(),
                    });
                }
                // Producer already remapped (or ended) this slot onto a successor generation/plan
                // while keeping it visible to any subsequent handoffs. Snapshot its coherent
                // descriptor under the even `handoff_epoch` seqlock.
                let m = build_tap_metadata(
                    decode_layout(shared_slot.layout_tag.load(Ordering::Acquire)),
                    decode_data(shared_slot.data_tag.load(Ordering::Acquire)),
                    decode_rate(shared_slot.rate_tag.load(Ordering::Acquire)),
                );
                let ended = cur_state != STATE_ACTIVE;
                std::sync::atomic::fence(Ordering::SeqCst);
                if shared_slot.handoff_epoch.load(Ordering::Acquire) == cur_epoch {
                    last_plan = slot_plan;
                    last_generation = ObservationGeneration(slot_gen);
                    last_metadata = m;
                    last_ended = ended;
                    break;
                }
            }
        }

        self.slots[free_idx] = ConsumerSlot {
            active: true,
            subscription_id,
            sub_generation: new_sub_gen,
            seen_handoff_epoch,
            consumed: baseline_end,
            synced: false,
            policy_change_pending: false,
            decimation,
            last_plan,
            last_generation,
            last_metadata,
            last_ended,
        };

        Ok(TelemetryHandle {
            transport: self.shared.id,
            slot: free_idx,
            subscription_id,
        })
    }

    /// Update the decimation policy of an active subscription without reallocating or
    /// re-issuing the handle. Returns `false` if the handle is foreign or already unsubscribed.
    pub fn set_decimation(&mut self, handle: TelemetryHandle, decimation: Decimation) -> bool {
        if handle.transport != self.shared.id {
            return false;
        }
        let Some(local) = self.slots.get_mut(handle.slot) else {
            return false;
        };
        if !local.active || local.subscription_id != handle.subscription_id {
            return false;
        }
        let shared_slot = &self.shared.slots[handle.slot];
        if self.shared.ended.load(Ordering::Acquire)
            || shared_slot.state.load(Ordering::Acquire) != STATE_ACTIVE
        {
            return false;
        }
        let prev_sub_gen =
            shared_slot.policy_packed.load(Ordering::Relaxed) >> POLICY_SUB_GEN_SHIFT;
        let Some(new_sub_gen) = prev_sub_gen
            .checked_add(1)
            .filter(|&g| g <= MAX_POLICY_SUB_GEN)
        else {
            return false;
        };
        shared_slot.policy_packed.store(
            pack_policy(
                new_sub_gen,
                decimation.mode_tag(),
                decimation.factor().as_u32(),
            ),
            Ordering::Release,
        );
        local.sub_generation = new_sub_gen;
        local.decimation = decimation;
        local.synced = false;
        local.policy_change_pending = true;
        true
    }

    /// Dynamically unsubscribe an active handle while audio renders, freeing its pool slot.
    /// Returns `false` if the handle is foreign or already unsubscribed.
    pub fn unsubscribe(&mut self, handle: TelemetryHandle) -> bool {
        if handle.transport != self.shared.id {
            return false;
        }
        let Some(local) = self.slots.get_mut(handle.slot) else {
            return false;
        };
        if !local.active || local.subscription_id != handle.subscription_id {
            return false;
        }
        let shared_slot = &self.shared.slots[handle.slot];
        // Transition to STATE_INACTIVE only when no producer handoff owns this slot,
        // preventing a concurrent handoff from overwriting a subsequently reused slot.
        loop {
            let current = shared_slot.state.load(Ordering::Acquire);
            if current == STATE_HANDING_OFF {
                std::hint::spin_loop();
                continue;
            }
            if current == STATE_INACTIVE {
                break;
            }
            if shared_slot
                .state
                .compare_exchange(current, STATE_INACTIVE, Ordering::SeqCst, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        }
        let prev_sub_gen =
            shared_slot.policy_packed.load(Ordering::Relaxed) >> POLICY_SUB_GEN_SHIFT;
        let next_gen = prev_sub_gen.saturating_add(1).min(MAX_POLICY_SUB_GEN);
        shared_slot
            .policy_packed
            .store(pack_policy(next_gen, DECIMATION_RAW, 1), Ordering::Release);
        *local = ConsumerSlot::default();
        true
    }

    /// Non-blocking bounded read of decimated frames into caller-owned storage.
    ///
    /// Returns `None` for foreign or unsubscribed handles. Never mixes samples from different
    /// plans or subscription generations and counts every evicted or overwritten frame in
    /// [`TelemetryRead::dropped`].
    pub fn read_bounded(
        &mut self,
        handle: TelemetryHandle,
        into: &mut [f32],
        maximum: FrameCount,
    ) -> Option<TelemetryRead> {
        if handle.transport != self.shared.id {
            return None;
        }
        let local = self.slots.get_mut(handle.slot)?;
        if !local.active || local.subscription_id != handle.subscription_id {
            return None;
        }
        let shared_slot = &self.shared.slots[handle.slot];
        let capacity = shared_slot.capacity_frames as u64;
        let mut total_dropped: u64 = 0;

        for _attempt in 0..MAX_READ_RETRIES {
            let cur_epoch = shared_slot.handoff_epoch.load(Ordering::Acquire);
            if cur_epoch & 1 != 0 {
                // Producer is mid-handoff on this slot; retry until even stable epoch.
                std::hint::spin_loop();
                continue;
            }
            let cur_state = shared_slot.state.load(Ordering::Acquire);
            if cur_state == STATE_HANDING_OFF {
                std::hint::spin_loop();
                continue;
            }
            // Acquire transport termination BEFORE snapshotting `end_write` and generation tags
            // so `ended: true` can never pair with pre-final-quantum tags and hide the final tail.
            let transport_ended = self.shared.ended.load(Ordering::Acquire);

            // Load end_write with Acquire so it synchronizes-with the producer's final Release
            // store of end_write, guaranteeing sub_start_frame, sub_start_sub_gen,
            // gen_start_frame, last_written_sub_gen, and ring samples are at least as new.
            let avail_end = shared_slot.end_write.load(Ordering::Acquire);
            let cur_plan = PlanId::from_raw(shared_slot.plan_id.load(Ordering::Acquire));
            let cur_gen =
                ObservationGeneration(shared_slot.slot_generation.load(Ordering::Acquire));
            let cur_metadata = build_tap_metadata(
                decode_layout(shared_slot.layout_tag.load(Ordering::Acquire)),
                decode_data(shared_slot.data_tag.load(Ordering::Acquire)),
                decode_rate(shared_slot.rate_tag.load(Ordering::Acquire)),
            );
            let gen_start = shared_slot.gen_start_frame.load(Ordering::Acquire);
            let sub_start_frame = shared_slot.sub_start_frame.load(Ordering::Acquire);
            let sub_start_sub_gen = shared_slot.sub_start_sub_gen.load(Ordering::Acquire);
            let written_sub_gen = shared_slot.last_written_sub_gen.load(Ordering::Acquire);
            let written_epoch = shared_slot
                .last_written_handoff_epoch
                .load(Ordering::Acquire);

            // Validate descriptor snapshot before trusting any metadata or cursor.
            std::sync::atomic::fence(Ordering::SeqCst);
            if shared_slot.handoff_epoch.load(Ordering::Acquire) != cur_epoch {
                continue;
            }

            let channels = cur_metadata.layout.channels();
            let ended = cur_state != STATE_ACTIVE || transport_ended;

            // Record the validated coherent metadata snapshot for safe retry-exhaustion fallback.
            local.last_plan = cur_plan;
            local.last_generation = cur_gen;
            local.last_metadata = cur_metadata;
            local.last_ended = ended;

            // If one or more plan handoffs occurred since our last observed epoch, account
            // for unread frames belonging to THIS subscription (excluding any in-flight write
            // from a prior subscription before our first publication on a reused slot) and
            // advance to `gen_start`.
            if cur_epoch != local.seen_handoff_epoch {
                if local.synced || local.policy_change_pending {
                    total_dropped =
                        total_dropped.saturating_add(gen_start.saturating_sub(local.consumed));
                } else if written_sub_gen == local.sub_generation
                    && sub_start_sub_gen == local.sub_generation
                {
                    let base = sub_start_frame.max(local.consumed);
                    total_dropped = total_dropped.saturating_add(gen_start.saturating_sub(base));
                }
                local.consumed = gen_start;
                local.seen_handoff_epoch = cur_epoch;
            }

            // Wait until the producer has published at least one frame tagged with both the
            // current subscription generation and current handoff epoch. If the subscription
            // ended after a `set_decimation` policy change before any frame was emitted under
            // the new policy, account for the inaccessible unread tail once in `dropped`.
            if written_sub_gen != local.sub_generation || written_epoch != local.seen_handoff_epoch
            {
                if ended && local.policy_change_pending {
                    total_dropped =
                        total_dropped.saturating_add(avail_end.saturating_sub(local.consumed));
                    local.consumed = avail_end;
                    local.synced = true;
                    local.policy_change_pending = false;
                }
                return Some(TelemetryRead {
                    plan: cur_plan,
                    generation: cur_gen,
                    metadata: cur_metadata,
                    decimation: local.decimation,
                    ended,
                    frames: FrameCount::ZERO,
                    dropped: FrameCount::new(total_dropped),
                    behind: FrameCount::ZERO,
                });
            }

            if !local.synced {
                if sub_start_sub_gen != local.sub_generation || avail_end < sub_start_frame {
                    // Concurrent first-quantum publish straddled our avail_end load; retry.
                    std::hint::spin_loop();
                    continue;
                }
                // Advance monotonically to `sub_start_frame` (never rewinding behind a handoff's
                // `gen_start`). Only count `sub_start_frame - local.consumed` as dropped when
                // transitioning across an explicit `set_decimation` policy change; on initial
                // sync after slot reuse, any frames before `sub_start_frame` belonged to an
                // in-flight write of the previous subscription.
                if sub_start_frame > local.consumed {
                    if local.policy_change_pending {
                        total_dropped =
                            total_dropped.saturating_add(sub_start_frame - local.consumed);
                    }
                    local.consumed = sub_start_frame;
                }
                local.synced = true;
                local.policy_change_pending = false;
            }

            let oldest_valid = avail_end.saturating_sub(capacity);
            if local.consumed < oldest_valid {
                total_dropped = total_dropped.saturating_add(oldest_valid - local.consumed);
                local.consumed = oldest_valid;
            }

            let available = avail_end.saturating_sub(local.consumed);
            let wanted = u64::try_from(into.len() / channels).unwrap_or(u64::MAX);
            let to_read = available.min(wanted).min(maximum.as_u64());

            for frame in 0..to_read {
                let ring_frame = usize::try_from((local.consumed + frame) % capacity).unwrap_or(0);
                let src_base = ring_frame * channels;
                let dst_base = usize::try_from(frame).unwrap_or(0) * channels;
                for ch in 0..channels {
                    if let (Some(atom), Some(dst)) = (
                        shared_slot.ring.get(src_base + ch),
                        into.get_mut(dst_base + ch),
                    ) {
                        *dst = f32::from_bits(atom.load(Ordering::Relaxed));
                    }
                }
            }

            // Linearize copy against producer's next overwrite or handoff.
            std::sync::atomic::fence(Ordering::SeqCst);
            let current_begin = shared_slot.begin_write.load(Ordering::Acquire);
            let post_epoch = shared_slot.handoff_epoch.load(Ordering::Acquire);
            let overwritten = current_begin.saturating_sub(capacity) > local.consumed;

            if !overwritten && post_epoch == cur_epoch {
                local.consumed = local.consumed.saturating_add(to_read);
                // Derive backlog strictly from the epoch-validated `avail_end` snapshot so
                // `behind` never counts frames produced under a subsequent plan generation.
                let behind = avail_end.saturating_sub(local.consumed);
                return Some(TelemetryRead {
                    plan: cur_plan,
                    generation: cur_gen,
                    metadata: cur_metadata,
                    decimation: local.decimation,
                    ended,
                    frames: FrameCount::new(to_read),
                    dropped: FrameCount::new(total_dropped),
                    behind: FrameCount::new(behind),
                });
            }

            // Producer lapped our read window or handed off concurrently; discard copied
            // samples, count evicted frames, and retry boundedly.
            if post_epoch == cur_epoch {
                let new_oldest = current_begin.saturating_sub(capacity);
                if new_oldest > local.consumed {
                    total_dropped = total_dropped.saturating_add(new_oldest - local.consumed);
                    local.consumed = new_oldest;
                }
            }
        }

        // Bounded wait-free fallback under extreme contention: return the last validated
        // coherent descriptor snapshot without advertising an unvalidated terminal state,
        // so consumers retry and drain any remaining unread tail cleanly.
        Some(TelemetryRead {
            plan: local.last_plan,
            generation: local.last_generation,
            metadata: local.last_metadata,
            decimation: local.decimation,
            ended: local.last_ended,
            frames: FrameCount::ZERO,
            dropped: FrameCount::new(total_dropped),
            behind: FrameCount::ZERO,
        })
    }

    /// Convenience non-blocking read draining up to the capacity of `into`.
    pub fn read(&mut self, handle: TelemetryHandle, into: &mut [f32]) -> Option<TelemetryRead> {
        self.read_bounded(handle, into, FrameCount::new(u64::MAX))
    }
}
