//! The parameter slot: where a parameter's layers become the one value a kernel reads.
//!
//! `SOUND-INV-023` in code. A slot holds the layers — the stored base, an override that
//! replaces it, the modulation sum — and composes them under its declared law, then the
//! type's clamp, into a resolved value. It is the only place a law's arithmetic runs: a
//! kernel is handed the result and composes nothing, and `render_loop_purity` holds
//! `node/kernels.rs` to that by scan. The module is inside the render loop's scanned
//! region because it runs on the audio thread — an override write arrives as an event
//! and is composed where it is applied.
//!
//! `SOUND-INV-024`'s segment lives here too, since `P05-S007b`: a resolved value is the
//! segment's **target**, the slot advances toward it by one add per frame into a buffer the
//! kernel reads per frame, and the segment's last frame reads exactly the target.
//! `VoiceAmplifier`'s `level` declares `Smoothing::Quantum` (`P05-R001`, closed in
//! ADR-0104 Stage 5); other quantum-rate controls declare `Smoothing::None`. The
//! modulation sum has its producer since `P07-S001`: the
//! renderer's pre-pass accumulates each edge's `depth × source` into the row through
//! [`SlotState::accumulate`] and composes the sum through [`SlotState::modulate`] once the
//! row's last edge has landed (`SOUND-INV-027`).

use crate::node::{ModulationLaw, ModulationSum, ParameterUnit, Smoothing};
use crate::quantities::ParameterValue;
use crate::time::QUANTUM_FRAMES;

/// The bytes one quantum-rate slot's control buffer takes: one `f32` per frame of a quantum.
pub(crate) const RAMP_BUFFER_BYTES: u64 = (QUANTUM_FRAMES as u64) * (size_of::<f32>() as u64);

/// One addressable parameter's layers, law and segment.
///
/// `Copy`, because the renderer keeps one per parameter target in a table it indexes on
/// the audio thread, prepared once. The values keep their types — a validated parameter
/// value stays one, and the sum is a [`ModulationSum`] — because they persist; only the
/// law's arithmetic and the segment's add are over raw floats.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub(crate) struct SlotState {
    law: ModulationLaw,
    unit: ParameterUnit,
    /// The segment length a retarget takes, from the declaration's policy.
    frames: u32,
    /// The segment: what the last frame read, where it is going, how far it has to go, and
    /// the add per frame that takes it there. `remaining == 0` is a step already taken.
    value: ParameterValue,
    target: ParameterValue,
    increment: f32,
    remaining: u32,
    /// Set by an adoption and spent by the next write: `SOUND-INV-018`'s catch-up is that
    /// write for every slot, and an activation never ramps.
    seed_next: bool,
    /// Keeps an adoption seed alive into the same boundary's modulation pre-pass so a
    /// catch-up override write followed by first-quantum modulation composition steps
    /// cleanly instead of ramping over `frames` (`SOUND-INV-024`).
    seed_prepass: bool,
    /// The stored base: the value the node was prepared with.
    base: ParameterValue,
    /// The override layer, which replaces the base while present. A caller's
    /// `SetParameter`, a note's gate or magnitude, and `SOUND-INV-018`'s catch-up all
    /// write here, and only here: none of them is a modulator.
    override_value: Option<ParameterValue>,
    /// A value that no timeline wrote, such as a held dial. It masks the override and leaves
    /// it in place.
    setting: Option<ParameterValue>,
    /// A dial in the hand. It masks both until the dial is let go or the base is replaced.
    held: Option<ParameterValue>,
    /// The declared controller replacement, masking the override until explicitly cleared.
    controller: Option<ParameterValue>,
    /// The modulation sum `m`, in the law's units; the law's identity until a modulator
    /// writes it.
    modulation: ModulationSum,
    /// The occurrence's own contribution — `SOUND-INV-021`'s bend — kept apart from the
    /// modulators' sum: a note-on returns it to the law's identity for the new occurrence and
    /// leaves a modulator in force on the destination in force, which one sum could not do.
    expression: ModulationSum,
    /// This quantum's contributions so far, gathered edge by edge before they are composed
    /// as one sum (`SOUND-INV-027`). The law's identity between quanta.
    pending: ModulationSum,
}

impl SlotState {
    pub(crate) fn at_rate(mut self, rate: crate::oversampling::InstrumentRate) -> Self {
        self.frames = self.frames.saturating_mul(u32::from(rate.multiplier()));
        self
    }

    pub(crate) const fn base(&self) -> ParameterValue {
        self.base
    }
    pub(crate) fn automated(&self) -> ParameterValue {
        (self.held.or(self.setting).or(self.override_value)).unwrap_or(self.base)
    }

    /// A slot at rest: base in place, no override, the law's identity as its sum, and the
    /// segment standing on the base with nothing remaining.
    pub(crate) fn prepared(
        law: ModulationLaw,
        unit: ParameterUnit,
        smoothing: Smoothing,
        base: ParameterValue,
    ) -> Self {
        let mut slot = Self {
            law,
            unit,
            frames: smoothing.frames(),
            value: base,
            target: base,
            increment: 0.0,
            remaining: 0,
            seed_next: false,
            seed_prepass: false,
            base,
            override_value: None,
            setting: None,
            held: None,
            controller: None,
            modulation: law.identity(),
            expression: law.identity(),
            pending: law.identity(),
        };
        // Through the same composition every later value takes, so a base outside its
        // law's domain — which admission does not refuse — starts clamped as it will read.
        let resolved = slot.resolved();
        slot.value = resolved;
        slot.target = resolved;
        slot
    }

    /// An override-layer write, and the value the kernel reads as a result **now**: the
    /// segment's current value, which is the new target only under a `None` policy.
    ///
    /// Replaces the base only — the modulation stays in force, which is the clause an
    /// automated pitch still bends under.
    pub(crate) fn write_override(&mut self, value: ParameterValue) -> ParameterValue {
        self.override_value = Some(value);
        self.setting = None;
        self.retarget()
    }

    /// A value that no timeline wrote, which the next override or [`Self::set_base`] ends.
    pub(crate) fn write_setting(&mut self, value: ParameterValue) -> ParameterValue {
        self.setting = Some(value);
        self.retarget()
    }

    /// A dial in the hand, or `None` when it is let go.
    pub(crate) fn hold(&mut self, value: Option<ParameterValue>) {
        self.held = value;
        let _current = self.retarget();
    }

    /// Replace the stored base. Automation still masks it.
    pub(crate) fn set_base(&mut self, base: ParameterValue) {
        self.base = base;
        self.setting = None;
        self.held = None;
        let _current = self.retarget();
    }

    /// Set or clear the declared controller replacement without changing the override.
    pub(crate) fn control(&mut self, value: Option<ParameterValue>) -> ParameterValue {
        self.controller = value;
        self.retarget()
    }

    /// Restore both source layers with one retarget, so an adoption's seed is spent once.
    pub(crate) fn restore(
        &mut self,
        override_value: ParameterValue,
        controller: Option<ParameterValue>,
    ) -> ParameterValue {
        self.override_value = Some(override_value);
        self.setting = None;
        self.controller = controller;
        self.retarget()
    }

    /// Re-derive the resolved value and make it the segment's target.
    ///
    /// ADR-0006: a retarget continues from the **current** value, never from the
    /// previous target, so a write mid-segment cannot jump. A seeded slot — one an adoption
    /// marked — takes the value as a step and clears the mark, which is what makes an
    /// activation's catch-up land in force on its first frame. The add per frame is fixed
    /// here so the loop's advance is one add.
    fn retarget(&mut self) -> ParameterValue {
        let target = self.resolved();
        let seeded = core::mem::take(&mut self.seed_next);
        if self.frames == 0 || seeded {
            self.target = target;
            self.value = target;
            self.remaining = 0;
            self.increment = 0.0;
        } else if target != self.target {
            // An unseeded write that actually starts a smoothed ramp (such as ordinary automation
            // at an activation boundary after catch-up restoration) keeps its declared smoothing
            // policy and must not be snapped by a lingering adoption pre-pass mark. Redundant
            // writes leaving the resolved target unchanged preserve the pre-pass mark.
            self.seed_prepass = false;
            self.target = target;
            self.remaining = self.frames;
            // In `f64`: two legal finite endpoints of opposite sign can be further apart
            // than `f32` holds, and an overflowed delta would make the first advance
            // saturate to the target instead of ramping. The per-frame add is narrowed
            // once the division has brought it back into range; only a one-frame segment
            // between such endpoints cannot be, and its one frame is the target by rule.
            let delta = f64::from(target.as_f32()) - f64::from(self.value.as_f32());
            self.increment = (delta / f64::from(self.frames)) as f32;
        }
        self.value
    }

    /// Mark the slot so that its next write is a step: an adoption's catch-up seeds the
    /// segment with current equal to target and nothing remaining (`SOUND-INV-024`).
    /// What a lane wrote belongs to the place that was left.
    pub(crate) fn seed(&mut self) {
        self.override_value = None;
        self.seed_next = true;
        self.seed_prepass = true;
    }

    /// Clear the adoption pre-pass carry once an unmodulated row advances past the boundary.
    pub(crate) fn clear_seed_prepass(&mut self) {
        self.seed_prepass = false;
    }

    /// Advance the segment through one quantum, writing the value each frame reads.
    ///
    /// **Before the kernel reads**: frame `k` of a segment of `N` reads
    /// `start + (target − start) × (k + 1) / N`, as one add per frame, and the segment's
    /// last frame reads exactly the target rather than the sum's rounding of it — V1's
    /// own filter convention. Every later frame holds the target. A slot with nothing
    /// remaining fills its value.
    pub(crate) fn advance(&mut self, out: &mut [f32]) {
        if self.remaining == 0 {
            let value = self.value.as_f32();
            if let (Some(&first), Some(&last)) = (out.first(), out.last())
                && first.to_bits() == value.to_bits()
                && last.to_bits() == value.to_bits()
            {
                return;
            }
            out.fill(value);
            return;
        }
        for frame in out.iter_mut() {
            if self.remaining > 0 {
                self.remaining -= 1;
                self.value = if self.remaining == 0 {
                    self.target
                } else {
                    ParameterValue::saturating(self.value.as_f32() + self.increment)
                };
            }
            *frame = self.value.as_f32();
        }
    }

    /// Override the declared policy with a segment length in frames (test-only seam for
    /// exercising arbitrary smoothing lengths and direct same-node A/B comparisons).
    #[cfg(test)]
    pub(crate) fn smooth_over(&mut self, frames: u32) {
        self.frames = frames;
    }

    /// The modulators' sum, and the value the kernel reads as a result.
    ///
    /// Called by the pre-pass once a row's last edge has landed, and by the render tests
    /// through `PreparedRenderer::modulate`. The per-note bend has its own layer,
    /// [`Self::express`], so a modulator in force survives a note-on.
    pub(crate) fn modulate(&mut self, sum: ModulationSum) -> ParameterValue {
        self.modulation = sum;
        self.retarget()
    }

    /// Gather one edge's contribution — its depth times its source's value, in the law's
    /// units — into this quantum's pending sum (`SOUND-INV-027`).
    ///
    /// Under every additive law the contributions add; under the multiplicative one they
    /// multiply, from the law's identity, which is what "sum" means for a factor. The
    /// pending value is composed by [`Self::compose_pending`], never read by a kernel.
    pub(crate) fn accumulate(&mut self, contribution: f32) {
        let pending = self.pending.as_f32();
        let gathered = match self.law {
            ModulationLaw::MultiplicativeGain => pending * contribution,
            ModulationLaw::NormalizedAdditive
            | ModulationLaw::BipolarAdditive
            | ModulationLaw::SemitoneAdditive
            | ModulationLaw::DecibelAdditive
            | ModulationLaw::PhysicalLinearAdditive
            | ModulationLaw::ThresholdedBoolean
            | ModulationLaw::NotModulatable => pending + contribution,
        };
        self.pending = ModulationSum::saturating(gathered);
    }

    /// Compose what this quantum's edges gathered as the modulation sum, and start the next
    /// quantum's gathering from the law's identity.
    ///
    /// A sum equal to the one in force retargets nothing: the composition runs every
    /// quantum, and ADR-0006 restarts a segment from the current value on every
    /// retarget, so a constant modulator under a smoothing policy would otherwise approach
    /// its target by halves and never reach it. Under a step policy the two are the same
    /// value either way.
    pub(crate) fn compose_pending(&mut self) -> ParameterValue {
        let sum = self.pending;
        self.pending = self.law.identity();
        let prepass_seeded = core::mem::take(&mut self.seed_prepass);
        if sum == self.modulation {
            return self.value;
        }
        if prepass_seeded {
            self.seed_next = true;
        }
        self.modulate(sum)
    }

    /// What the kernel reads on the next frame, without advancing: the segment's current
    /// value. The pre-pass hands a sample-positioned row's value to the quantum's first
    /// frame through this (`SOUND-INV-027`).
    pub(crate) const fn current(&self) -> ParameterValue {
        self.value
    }

    /// The occurrence's own layer — a per-note bend — and the value the kernel reads as a
    /// result. A note-on sets it to the law's identity before it writes its key.
    pub(crate) fn express(&mut self, sum: ModulationSum) -> ParameterValue {
        self.expression = sum;
        self.retarget()
    }

    /// The layers composed: controller, else override, else base; the law; the clamp.
    pub(crate) fn resolved(&self) -> ParameterValue {
        let base = self.controller.unwrap_or(self.automated());
        let composed = self
            .law
            .resolve(base, self.law.combine(self.modulation, self.expression));
        ParameterValue::saturating(self.unit.hold_to_domain(composed))
    }
}

impl ParameterUnit {
    /// The type's clamp, which `SOUND-INV-023` applies after the law's arithmetic.
    ///
    /// Exactly the domain the quantity type states and nothing narrower: a level is held to
    /// `[0, 1]` because [`crate::quantities::NormalizedValue`] refuses anything else, and a
    /// frequency, an amplitude and a gate are any finite value because their types are. The
    /// finite bound itself is [`ParameterValue::saturating`]'s, applied by the slot after
    /// this. `f32::clamp` panics only on an inverted or `NaN` range, and both bounds here are
    /// literals — the purity scan holds every `clamp` in the region to literal bounds for
    /// exactly that reason.
    pub(crate) fn hold_to_domain(self, value: f32) -> f32 {
        match self {
            Self::ScriptScalar(range) => value.max(range.minimum()).min(range.maximum()),
            Self::NormalizedValue => value.clamp(0.0, 1.0),
            Self::BipolarValue => value.clamp(-1.0, 1.0),
            // A duration cannot be negative; a corner or a quality with no usable filter is
            // the kernel's to hold, since the bound is the stream's rate rather than the
            // type's.
            Self::Seconds | Self::Milliseconds => {
                if value < 0.0 {
                    0.0
                } else {
                    value
                }
            }
            // V1's own domains for a delay's loop and time (`SOUND-INV-033`), held on
            // every composed value so no write reaches a loop at unity or a zero delay.
            Self::DelayFeedback => value.clamp(0.0, 0.95),
            Self::DelayTime => value.clamp(0.001, 2.0),
            Self::Decibels => value.clamp(-48.0, 48.0),
            Self::Hertz
            | Self::LinearAmplitude
            | Self::LinearGain
            | Self::Cents
            | Self::Gate
            | Self::QualityFactor => value,
        }
    }

    /// Whether a slot can be set to `value` as it is.
    #[must_use]
    pub fn admits(self, value: ParameterValue) -> bool {
        let value = value.as_f32();
        match self {
            Self::Gate => value == 0.0 || value == 1.0,
            Self::QualityFactor => value > 0.0,
            _ => self.hold_to_domain(value) == value,
        }
    }
}

impl ModulationLaw {
    /// Two contributions in the law's units as one: their sum under every additive law and
    /// their product under the multiplicative one, each law's identity being neutral.
    pub(crate) fn combine(
        self,
        modulation: ModulationSum,
        expression: ModulationSum,
    ) -> ModulationSum {
        let (m, e) = (modulation.as_f32(), expression.as_f32());
        let combined = match self {
            Self::MultiplicativeGain => m * e,
            Self::NormalizedAdditive
            | Self::BipolarAdditive
            | Self::SemitoneAdditive
            | Self::DecibelAdditive
            | Self::PhysicalLinearAdditive
            | Self::ThresholdedBoolean
            | Self::NotModulatable => m + e,
        };
        ModulationSum::saturating(combined)
    }

    /// The record's arithmetic, over a base `b` and a modulation sum `m` in the law's units.
    /// Returns the raw intermediate: the type's clamp and the finite bound follow in
    /// [`SlotState::resolved`], which is the only caller.
    ///
    /// Exactly the eight expressions ADR-0007 states, in the order it states them,
    /// and nothing else: no per-target scale, no second threshold, no smoothing. `resolve`
    /// is defined here rather than beside the enum so that the one place a law is applied is
    /// inside the scanned region, and the scan can hold that the kernels' file never calls
    /// it.
    pub(crate) fn resolve(self, base: ParameterValue, modulation: ModulationSum) -> f32 {
        let (base, modulation) = (base.as_f32(), modulation.as_f32());
        match self {
            Self::NormalizedAdditive => (base + modulation).clamp(0.0, 1.0),
            Self::BipolarAdditive => (base + modulation).clamp(-1.0, 1.0),
            Self::SemitoneAdditive => base * (modulation / 12.0).exp2(),
            Self::DecibelAdditive => base * 10.0_f32.powf(modulation / 20.0),
            Self::PhysicalLinearAdditive => base + modulation,
            Self::MultiplicativeGain => base * modulation,
            Self::ThresholdedBoolean => {
                if base + modulation >= 0.5 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::NotModulatable => base,
        }
    }
}
