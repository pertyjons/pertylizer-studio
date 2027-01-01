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
//! The renderer's pre-pass gathers the modulation sum: each edge's `depth × source` through
//! [`SlotState::accumulate`], and [`SlotState::compose_pending`] once the row's last edge has
//! landed (`SOUND-INV-027`).

use crate::node::{ModulationLaw, ModulationSum, ParameterUnit};
use crate::quantities::ParameterValue;

/// One addressable parameter's layers and law.
///
/// `Copy`, because the renderer keeps one per parameter target in a table it indexes on
/// the audio thread, prepared once. The values keep their types — a validated parameter
/// value stays one, and the sum is a [`ModulationSum`] — because they persist; only the
/// law's arithmetic is over raw floats.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub(crate) struct SlotState {
    law: ModulationLaw,
    unit: ParameterUnit,
    /// The layers composed, which the kernel reads.
    value: ParameterValue,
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
    pub(crate) const fn base(&self) -> ParameterValue {
        self.base
    }
    pub(crate) fn automated(&self) -> ParameterValue {
        (self.held.or(self.setting).or(self.override_value)).unwrap_or(self.base)
    }

    /// A slot at rest: base in place, no override, the law's identity as its sum.
    pub(crate) fn prepared(law: ModulationLaw, unit: ParameterUnit, base: ParameterValue) -> Self {
        let mut slot = Self {
            law,
            unit,
            value: base,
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
        let _current = slot.resolve();
        slot
    }

    /// An override-layer write, and the value the kernel reads as a result.
    ///
    /// Replaces the base only — the modulation stays in force, which is the clause an
    /// automated pitch still bends under.
    pub(crate) fn write_override(&mut self, value: ParameterValue) -> ParameterValue {
        self.override_value = Some(value);
        self.setting = None;
        self.resolve()
    }

    /// A value that no timeline wrote, which the next override or [`Self::set_base`] ends.
    pub(crate) fn write_setting(&mut self, value: ParameterValue) -> ParameterValue {
        self.setting = Some(value);
        self.resolve()
    }

    /// A dial in the hand, or `None` when it is let go.
    pub(crate) fn hold(&mut self, value: Option<ParameterValue>) {
        self.held = value;
        let _current = self.resolve();
    }

    /// Replace the stored base. Automation still masks it.
    pub(crate) fn set_base(&mut self, base: ParameterValue) {
        self.base = base;
        self.setting = None;
        self.held = None;
        let _current = self.resolve();
    }

    /// Set or clear the declared controller replacement without changing the override.
    pub(crate) fn control(&mut self, value: Option<ParameterValue>) -> ParameterValue {
        self.controller = value;
        self.resolve()
    }

    /// Restore both source layers at once.
    pub(crate) fn restore(
        &mut self,
        override_value: ParameterValue,
        controller: Option<ParameterValue>,
    ) -> ParameterValue {
        self.override_value = Some(override_value);
        self.setting = None;
        self.controller = controller;
        self.resolve()
    }

    /// Compose the layers again.
    fn resolve(&mut self) -> ParameterValue {
        self.value = self.resolved();
        self.value
    }

    /// What a lane wrote belongs to the place that was left.
    pub(crate) fn forget_override(&mut self) {
        self.override_value = None;
    }

    /// The modulators' sum, and the value the kernel reads as a result.
    ///
    /// Called by the pre-pass once a row's last edge has landed, and by the render tests
    /// through `PreparedRenderer::modulate`. The per-note bend has its own layer,
    /// [`Self::express`], so a modulator in force survives a note-on.
    pub(crate) fn modulate(&mut self, sum: ModulationSum) -> ParameterValue {
        self.modulation = sum;
        self.resolve()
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
    pub(crate) fn compose_pending(&mut self) -> ParameterValue {
        let sum = self.pending;
        self.pending = self.law.identity();
        if sum == self.modulation {
            return self.value;
        }
        self.modulate(sum)
    }

    /// What the kernel reads. The pre-pass hands a sample-positioned row's value to the
    /// quantum's first frame through this (`SOUND-INV-027`).
    pub(crate) const fn current(&self) -> ParameterValue {
        self.value
    }

    /// The occurrence's own layer — a per-note bend — and the value the kernel reads as a
    /// result. A note-on sets it to the law's identity before it writes its key.
    pub(crate) fn express(&mut self, sum: ModulationSum) -> ParameterValue {
        self.expression = sum;
        self.resolve()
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
            // The range of each setting in the parameter table holds these.
            Self::Decibels
            | Self::Hertz
            | Self::LinearAmplitude
            | Self::LinearGain
            | Self::Cents
            | Self::Gate
            | Self::Count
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
