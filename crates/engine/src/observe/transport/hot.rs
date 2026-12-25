//! Audio-thread half of lock-free cross-thread telemetry transport (`HOST-INV-023`).
//!
//! Inside the render loop's scanned region: zero allocations, zero blocking locks, zero I/O,
//! zero panics. Every ring and per-slot decimation accumulator is preallocated off-thread in
//! `TelemetryTransport::prepare`.

use super::{
    DECIMATION_PEAK_MAGNITUDE, DECIMATION_RAW, DECIMATION_STRIDE, MAX_TELEMETRY_CHANNELS,
    POLICY_MODE_SHIFT, POLICY_SUB_GEN_SHIFT, ProducerSlotState, RATE_BASE, RATE_DOUBLE,
    RATE_QUADRUPLE, STATE_ACTIVE, STATE_ENDED, STATE_HANDING_OFF, TelemetryHandoff,
    TelemetryProducer, TelemetrySlot,
};
use crate::observe::ObservationHandoffError;
use crate::oversampling::InstrumentRate;
use crate::plan::{BufferRegion, PlanId, TapTarget};
use core::sync::atomic::Ordering;

const fn rate_tag(rate: InstrumentRate) -> u8 {
    match rate {
        InstrumentRate::Base => RATE_BASE,
        InstrumentRate::Double => RATE_DOUBLE,
        InstrumentRate::Quadruple => RATE_QUADRUPLE,
    }
}

impl TelemetryProducer {
    /// End every active telemetry subscription without deallocating its ring or discarding
    /// already-published samples (`ADR-0084` labelled tail).
    pub fn end(&mut self) {
        self.shared.ended.store(true, Ordering::SeqCst);
        let len = self.shared.slots.len();
        for idx in 0..len {
            let (Some(slot), Some(local)) =
                (self.shared.slots.get(idx), self.slot_states.get_mut(idx))
            else {
                break;
            };
            let _ = slot.state.compare_exchange(
                STATE_ACTIVE,
                STATE_ENDED,
                Ordering::SeqCst,
                Ordering::Acquire,
            );
            reset_producer_state(local);
        }
    }

    /// Push the rendered quantum into every dynamically subscribed active telemetry slot.
    pub(crate) fn push_quantum(
        &mut self,
        plan: PlanId,
        taps: &[TapTarget],
        regions: &[BufferRegion],
        buffers: &[f32],
    ) {
        if plan != self.active_plan {
            return;
        }
        let plan_raw = plan.as_u64();
        let len = self.shared.slots.len();
        for idx in 0..len {
            let (Some(slot), Some(local)) =
                (self.shared.slots.get(idx), self.slot_states.get_mut(idx))
            else {
                break;
            };
            if slot.state.load(Ordering::Acquire) != STATE_ACTIVE {
                continue;
            }
            if slot.plan_id.load(Ordering::Acquire) != plan_raw
                || slot.slot_generation.load(Ordering::Acquire) != self.generation.as_u64()
            {
                continue;
            }
            // Load `(sub_gen, decimation_mode, decimation_factor)` coherently from one
            // atomic 64-bit word so a concurrent `set_decimation` can never pair an old
            // accumulator with a new factor.
            let policy_packed = slot.policy_packed.load(Ordering::Acquire);
            let sub_gen = policy_packed >> POLICY_SUB_GEN_SHIFT;
            let mode =
                u8::try_from((policy_packed >> POLICY_MODE_SHIFT) & 0x3).unwrap_or(DECIMATION_RAW);
            let factor = u32::try_from(policy_packed & 0xFFFF_FFFF)
                .unwrap_or(1)
                .max(1);
            let handoff_epoch = slot.handoff_epoch.load(Ordering::Acquire);
            let tap_idx = slot.tap_index.load(Ordering::Acquire) as usize;
            let Some(tap) = taps.get(tap_idx) else {
                continue;
            };
            let Some(region) = regions.get(tap.region.index()).copied() else {
                continue;
            };
            let Some(source) = buffers.get(region.offset()..region.end()) else {
                continue;
            };
            let channels = usize::from(slot.layout_tag.load(Ordering::Relaxed));
            if channels == 0 || channels > MAX_TELEMETRY_CHANNELS {
                continue;
            }
            let quantum = tap.rate.quantum();
            write_slot_quantum(
                slot,
                local,
                source,
                quantum,
                channels,
                mode,
                factor,
                sub_gen,
                handoff_epoch,
            );
        }
    }

    /// Apply a prepared [`TelemetryHandoff`] at the exact quantum boundary of a plan switch.
    ///
    /// Wait-free and allocation-free. Acquires per-slot `STATE_HANDING_OFF` ownership via
    /// `compare_exchange` and publishes metadata under an odd/even seqlock on `handoff_epoch`
    /// so readers never observe torn `(plan, rate, samples)` tuples and reused slots on the
    /// successor plan cannot be overwritten.
    pub fn handoff(&mut self, prepared: &TelemetryHandoff) -> Result<(), ObservationHandoffError> {
        if prepared.store != self.shared.id
            || prepared.generation != self.generation
            || self.active_plan != prepared.old
        {
            return Err(ObservationHandoffError::Origin);
        }
        let Some(successor) = self.generation.next() else {
            return Err(ObservationHandoffError::Exhausted);
        };
        let old_raw = prepared.old.as_u64();
        let new_raw = prepared.new.as_u64();

        // Signal handoff_in_progress BEFORE publishing new active_plan so consumer subscribes
        // wait out slot remapping before running duplicate-tap checks, and publish new
        // active_plan with SeqCst before scanning slots.
        self.shared
            .handoff_in_progress
            .store(true, Ordering::SeqCst);
        self.shared.active_plan.store(new_raw, Ordering::SeqCst);

        let len = self.shared.slots.len();
        for idx in 0..len {
            let (Some(slot), Some(local)) =
                (self.shared.slots.get(idx), self.slot_states.get_mut(idx))
            else {
                break;
            };
            if slot
                .state
                .compare_exchange(
                    STATE_ACTIVE,
                    STATE_HANDING_OFF,
                    Ordering::SeqCst,
                    Ordering::Acquire,
                )
                .is_err()
            {
                continue;
            }
            if slot.plan_id.load(Ordering::Acquire) != old_raw
                || slot.slot_generation.load(Ordering::Acquire) != self.generation.as_u64()
            {
                // Slot already belongs to a fresh subscription on the successor generation; release untouched.
                slot.state.store(STATE_ACTIVE, Ordering::Release);
                continue;
            }

            let old_tap_idx = slot.tap_index.load(Ordering::Acquire) as usize;
            let mapped = prepared.remap.get(old_tap_idx).copied().flatten();
            let end = slot.end_write.load(Ordering::Relaxed);
            let prev_epoch = slot.handoff_epoch.load(Ordering::Relaxed);
            let odd_epoch = prev_epoch.saturating_add(1);
            let even_epoch = odd_epoch.saturating_add(1);

            // Enter transitioning odd epoch before mutating any descriptor field.
            slot.handoff_epoch.store(odd_epoch, Ordering::Release);
            core::sync::atomic::fence(Ordering::SeqCst);

            slot.gen_start_frame.store(end, Ordering::Release);
            slot.slot_generation
                .store(successor.as_u64(), Ordering::Relaxed);
            let next_state = match mapped {
                Some(remapped) => {
                    let dst_idx = u32::try_from(remapped.slot.index()).unwrap_or(u32::MAX);
                    slot.tap_index.store(dst_idx, Ordering::Relaxed);
                    slot.rate_tag
                        .store(rate_tag(remapped.metadata.rate), Ordering::Relaxed);
                    slot.plan_id.store(new_raw, Ordering::Release);
                    STATE_ACTIVE
                }
                None => {
                    slot.plan_id.store(new_raw, Ordering::Release);
                    STATE_ENDED
                }
            };

            // Publish complete successor metadata atomically via even epoch, then release state.
            slot.handoff_epoch.store(even_epoch, Ordering::Release);
            slot.state.store(next_state, Ordering::Release);
            local.seen_handoff_epoch = even_epoch;
            reset_producer_state(local);
        }

        // Publish global handoff generation and clear handoff_in_progress only after every
        // slot descriptor has been migrated.
        self.shared
            .handoff_generation
            .store(successor.as_u64(), Ordering::Release);
        self.shared
            .handoff_in_progress
            .store(false, Ordering::Release);

        self.active_plan = prepared.new;
        self.generation = successor;
        Ok(())
    }

    /// Execute the staged handoff inside `ObservationSubscriptions::handoff` without
    /// dropping any owned heap allocation on the audio thread.
    pub(crate) fn apply_staged_handoff(&mut self, expected_old: PlanId, expected_new: PlanId) {
        let matches = self.staged_handoff.as_ref().is_some_and(|h| {
            h.store == self.shared.id
                && h.generation == self.generation
                && h.old == expected_old
                && h.new == expected_new
        });
        if !matches {
            self.end();
            return;
        }
        // Only apply when retired slot is free so we never drop an old handoff on audio.
        if self.retired_handoff.is_some() {
            self.end();
            return;
        }
        let Some(handoff) = self.staged_handoff.take() else {
            self.end();
            return;
        };
        let applied = self.handoff(&handoff).is_ok();
        self.retired_handoff = Some(handoff);
        if !applied {
            self.end();
        }
    }
}

fn reset_producer_state(local: &mut ProducerSlotState) {
    local.decim_counter = 0;
    local.peak_acc = [0.0; MAX_TELEMETRY_CHANNELS];
}

#[allow(clippy::too_many_arguments)]
fn write_slot_quantum(
    slot: &TelemetrySlot,
    local: &mut ProducerSlotState,
    source: &[f32],
    quantum: usize,
    channels: usize,
    mode: u8,
    factor: u32,
    sub_gen: u64,
    handoff_epoch: u64,
) {
    let capacity = slot.capacity_frames.max(1);
    let old_w = slot.end_write.load(Ordering::Relaxed);
    if local.seen_sub_gen != sub_gen {
        slot.sub_start_frame.store(old_w, Ordering::Release);
        slot.sub_start_sub_gen.store(sub_gen, Ordering::Release);
        slot.gen_start_frame.store(old_w, Ordering::Release);
        local.seen_sub_gen = sub_gen;
        local.seen_handoff_epoch = handoff_epoch;
        reset_producer_state(local);
    } else if local.seen_handoff_epoch != handoff_epoch {
        slot.gen_start_frame.store(old_w, Ordering::Release);
        local.seen_handoff_epoch = handoff_epoch;
        reset_producer_state(local);
    }

    let emit_count = count_emitted_frames(quantum, mode, factor, local.decim_counter);
    if emit_count == 0 {
        accumulate_without_emit(source, quantum, channels, mode, factor, local);
        return;
    }

    let new_w = old_w.saturating_add(emit_count as u64);
    slot.begin_write.store(new_w, Ordering::Release);
    core::sync::atomic::fence(Ordering::SeqCst);

    let mut written_cursor = old_w;
    if mode == DECIMATION_RAW || (mode == DECIMATION_STRIDE && factor <= 1) {
        for frame in 0..quantum {
            let ring_frame = usize::try_from(written_cursor % capacity as u64).unwrap_or(0);
            let src_base = frame * channels;
            let dst_base = ring_frame * channels;
            for ch in 0..channels {
                if let (Some(&sample), Some(atom)) =
                    (source.get(src_base + ch), slot.ring.get(dst_base + ch))
                {
                    atom.store(sample.to_bits(), Ordering::Relaxed);
                }
            }
            written_cursor = written_cursor.saturating_add(1);
        }
    } else if mode == DECIMATION_STRIDE {
        for frame in 0..quantum {
            if local.decim_counter == 0 {
                let ring_frame = usize::try_from(written_cursor % capacity as u64).unwrap_or(0);
                let src_base = frame * channels;
                let dst_base = ring_frame * channels;
                for ch in 0..channels {
                    if let (Some(&sample), Some(atom)) =
                        (source.get(src_base + ch), slot.ring.get(dst_base + ch))
                    {
                        atom.store(sample.to_bits(), Ordering::Relaxed);
                    }
                }
                written_cursor = written_cursor.saturating_add(1);
            }
            local.decim_counter += 1;
            if local.decim_counter >= factor {
                local.decim_counter = 0;
            }
        }
    } else if mode == DECIMATION_PEAK_MAGNITUDE {
        for frame in 0..quantum {
            let src_base = frame * channels;
            for ch in 0..channels {
                if let (Some(&sample), Some(peak)) =
                    (source.get(src_base + ch), local.peak_acc.get_mut(ch))
                {
                    let mag = sample.abs();
                    if mag > *peak {
                        *peak = mag;
                    }
                }
            }
            local.decim_counter += 1;
            if local.decim_counter >= factor {
                let ring_frame = usize::try_from(written_cursor % capacity as u64).unwrap_or(0);
                let dst_base = ring_frame * channels;
                for ch in 0..channels {
                    if let (Some(&peak), Some(atom)) =
                        (local.peak_acc.get(ch), slot.ring.get(dst_base + ch))
                    {
                        atom.store(peak.to_bits(), Ordering::Relaxed);
                    }
                    if let Some(peak) = local.peak_acc.get_mut(ch) {
                        *peak = 0.0;
                    }
                }
                written_cursor = written_cursor.saturating_add(1);
                local.decim_counter = 0;
            }
        }
    }

    slot.last_written_sub_gen.store(sub_gen, Ordering::Release);
    slot.last_written_handoff_epoch
        .store(handoff_epoch, Ordering::Release);
    slot.end_write.store(written_cursor, Ordering::Release);
}

fn count_emitted_frames(quantum: usize, mode: u8, factor: u32, decim_counter: u32) -> usize {
    if mode == DECIMATION_RAW || (mode == DECIMATION_STRIDE && factor <= 1) {
        return quantum;
    }
    let f = factor as usize;
    let c = decim_counter as usize;
    if mode == DECIMATION_STRIDE {
        if quantum == 0 {
            return 0;
        }
        if c == 0 {
            1 + (quantum - 1) / f
        } else {
            let remaining = f.saturating_sub(c);
            if quantum <= remaining {
                0
            } else {
                1 + (quantum - remaining - 1) / f
            }
        }
    } else if mode == DECIMATION_PEAK_MAGNITUDE {
        c.saturating_add(quantum) / f
    } else {
        0
    }
}

fn accumulate_without_emit(
    source: &[f32],
    quantum: usize,
    channels: usize,
    mode: u8,
    factor: u32,
    local: &mut ProducerSlotState,
) {
    if mode == DECIMATION_STRIDE {
        for _ in 0..quantum {
            local.decim_counter += 1;
            if local.decim_counter >= factor {
                local.decim_counter = 0;
            }
        }
    } else if mode == DECIMATION_PEAK_MAGNITUDE {
        for frame in 0..quantum {
            let src_base = frame * channels;
            for ch in 0..channels {
                if let (Some(&sample), Some(peak)) =
                    (source.get(src_base + ch), local.peak_acc.get_mut(ch))
                {
                    let mag = sample.abs();
                    if mag > *peak {
                        *peak = mag;
                    }
                }
            }
            local.decim_counter += 1;
            if local.decim_counter >= factor {
                local.decim_counter = 0;
            }
        }
    }
}
