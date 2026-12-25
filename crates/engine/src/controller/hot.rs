//! Prevalidated allocation-free plan binding operations.
use super::{ControllerChange, ControllerSlot};

impl ControllerSlot {
    /// The replacement-layer write of a unipolar `value`: what `change(Some(level))`
    /// writes for the same level, with nothing left to refuse, for the mixed owner's
    /// live controller service on the audio half.
    pub(crate) fn unipolar(self, value: crate::quantities::NormalizedValue) -> ControllerChange {
        ControllerChange {
            slot: self,
            value: Some(crate::quantities::ParameterValue::saturating(
                value.as_f32(),
            )),
        }
    }
}

#[cfg(feature = "mixed-transfer-rehearsal")]
impl ControllerChange {
    pub(crate) fn apply_plan_bindings<B: crate::plan::binding::ProspectiveBindings>(
        &mut self,
        bindings: B,
    ) {
        self.slot.slot = bindings.parameter(self.slot.slot);
    }
}

#[cfg(feature = "mixed-transfer-rehearsal")]
impl super::ControllerRestore {
    pub(crate) fn apply_plan_bindings<B: crate::plan::binding::ProspectiveBindings>(
        &mut self,
        bindings: B,
    ) {
        self.slot.slot = bindings.parameter(self.slot.slot);
    }
}
