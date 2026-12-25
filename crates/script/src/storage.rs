//! Cold constructors, error types, and backing inspection; no renderer or VM
//! execution calls this module.
use super::{
    AudioBindings, AudioBlockInputs, AudioBlockOutputs, AudioBlockState, CompiledScript,
    EvalContext, EvalWorkspace, Op, RegOp, RegVerifyError, RegisterFile,
};

/// Error returned when [`CompiledScript::eval_block`] or
/// [`CompiledScript::eval_block_with_history`] is given insufficient delay
/// history storage for a script's declared `delay` lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AudioBlockError {
    #[error(
        "delay-bearing audio script requires at least {required} history samples (got {provided})"
    )]
    InsufficientDelayHistory { required: usize, provided: usize },
}

impl CompiledScript {
    /// Lower and verify a stack-IR [`Op`] sequence into a compiled register-VM
    /// script, returning [`RegVerifyError`] on invalid stack shape, register
    /// overflow, or out-of-range state/constant/table references.
    pub fn try_new(
        ops: Vec<Op>,
        constants: Vec<f32>,
        source_count: u16,
        state_count: u16,
    ) -> Result<Self, RegVerifyError> {
        let (code, layout, admission) =
            crate::verify::lower_to_reg(&ops, &constants, source_count, state_count, 0)?;
        Ok(Self::from_reg_parts(code, constants, layout).with_admission(admission))
    }

    /// Evaluate the script once per sample across one audio block with explicit
    /// caller-owned delay-line history (`state.history.len() >= self.total_delay_samples()`).
    ///
    /// Uses the same causal pre-write read and end-of-sample commit semantics as
    /// [`Self::eval_audio_sample_with_history`]. Real-time safe.
    pub fn eval_block_with_history(
        &self,
        sources: &mut [f32],
        bindings: &AudioBindings,
        inputs: &AudioBlockInputs<'_>,
        outputs: &mut AudioBlockOutputs<'_>,
        state: &mut AudioBlockState<'_>,
        ctx: &EvalContext,
    ) -> Result<(), AudioBlockError> {
        let required = self.total_delay_samples();
        if state.history.len() < required {
            return Err(AudioBlockError::InsufficientDelayHistory {
                required,
                provided: state.history.len(),
            });
        }
        let dt = Self::dt_from_ctx(ctx);
        let n = outputs.left.len().min(outputs.right.len());
        let mut ws = EvalWorkspace::new();
        ws.prepare_for(self);
        let mono_output = self.has_mono_reg;

        for i in 0..n {
            if let Some(r) = bindings.in_left {
                set_source(
                    sources,
                    r.as_u16(),
                    inputs.in_left.get(i).copied().unwrap_or(0.0),
                );
            }
            if let Some(r) = bindings.in_right {
                set_source(
                    sources,
                    r.as_u16(),
                    inputs.in_right.get(i).copied().unwrap_or(0.0),
                );
            }
            if let Some(r) = bindings.note_hz {
                set_source(sources, r.as_u16(), inputs.note_hz.at(i, n));
            }
            if let Some(r) = bindings.first_sample {
                set_source(sources, r.as_u16(), f32::from(inputs.first_block && i == 0));
            }

            let (left, right) = self.eval_audio_sample_with_history(
                sources,
                state.regs,
                dt,
                mono_output,
                state.history,
                &mut ws,
            );
            outputs.left[i] = left;
            outputs.right[i] = right;
        }
        Ok(())
    }

    /// Evaluate the script once per sample across one audio block without delay
    /// history storage. Returns [`AudioBlockError::InsufficientDelayHistory`] if
    /// the script declares any `delay` lines (use [`Self::eval_block_with_history`]
    /// for delay-bearing scripts). Real-time safe.
    pub fn eval_block(
        &self,
        sources: &mut [f32],
        bindings: &AudioBindings,
        inputs: &AudioBlockInputs<'_>,
        outputs: &mut AudioBlockOutputs<'_>,
        regs: &mut RegisterFile,
        ctx: &EvalContext,
    ) -> Result<(), AudioBlockError> {
        let mut state = AudioBlockState {
            regs,
            history: &mut [],
        };
        self.eval_block_with_history(sources, bindings, inputs, outputs, &mut state, ctx)
    }

    /// Actual heap backing layouts, including unused code and constant capacity.
    /// Returns `None` if either layout cannot be represented.
    #[must_use]
    pub fn storage_layouts(&self) -> Option<[std::alloc::Layout; 2]> {
        Some([
            std::alloc::Layout::array::<RegOp>(self.code.capacity()).ok()?,
            std::alloc::Layout::array::<f32>(self.constants.capacity()).ok()?,
        ])
    }
}

/// Overwrite one source register if it is in range (per-sample audio injection).
#[inline]
fn set_source(sources: &mut [f32], reg: u16, value: f32) {
    if let Some(slot) = sources.get_mut(reg as usize) {
        *slot = value;
    }
}
