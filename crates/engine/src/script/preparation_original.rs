//! Frozen 2dbf3658 Script binding; only name and enclosing impl adapted.
use super::*;
impl ScriptProgram {
    pub(crate) fn prepare_original(
        &self,
        ir: &crate::ir::GraphIr,
        plan: &crate::plan::CompiledPlan,
    ) -> Result<PreparedScript, crate::diagnostics::CompileError> {
        use crate::{diagnostics::CompileError, quantities::ParameterValue};
        let mut signal = 0_u8;
        let mut inputs = Vec::with_capacity(self.inputs.len());
        for (input, span) in self.inputs.iter().zip(&self.spans) {
            let fault = |reason| CompileError::ScriptBinding {
                node: self.node(),
                span: *span,
                reason,
            };
            inputs.push(match *input {
                ProgramInput::Local(index) => PreparedInput::Local(index),
                ProgramInput::NoteField(field) => PreparedInput::NoteField(field),
                ProgramInput::FirstSample => PreparedInput::FirstSample,
                ProgramInput::SampleRate => PreparedInput::Constant(
                    ParameterValue::new(self.rate.as_f32())
                        .map_err(|_| fault(ScriptBindingFault::InvalidRate))?,
                ),
                ProgramInput::ControlRate => PreparedInput::Constant(
                    ParameterValue::new(
                        self.rate.as_f32() / f32::from(crate::time::QUANTUM_FRAMES as u16),
                    )
                    .map_err(|_| fault(ScriptBindingFault::InvalidRate))?,
                ),
                ProgramInput::External(ScriptSource::Constant(value)) => {
                    PreparedInput::Constant(value)
                }
                ProgramInput::External(ScriptSource::AudioSignal {
                    layout, channel, ..
                }) => {
                    let index = ScriptSignalIndex(signal);
                    signal = signal.saturating_add(1);
                    PreparedInput::AudioSignal {
                        index,
                        layout,
                        channel,
                    }
                }
                ProgramInput::External(ScriptSource::Signal { .. }) => {
                    let index = ScriptSignalIndex(signal);
                    signal = signal.saturating_add(1);
                    PreparedInput::Signal(index)
                }
                ProgramInput::External(ScriptSource::Parameter {
                    node,
                    parameter,
                    read,
                }) => {
                    let slot = plan.resolve_parameter(node, parameter).ok_or_else(|| {
                        fault(ScriptBindingFault::MissingParameter {
                            source_node: node,
                            parameter,
                        })
                    })?;
                    let per_voice = ir.scope_of(node) == Some(crate::ir::ExecutionScope::Voice);
                    if per_voice
                        && ir.scope_of(self.node()) != Some(crate::ir::ExecutionScope::Voice)
                    {
                        return Err(fault(ScriptBindingFault::Scope { source_node: node }));
                    }
                    PreparedInput::Parameter {
                        slot,
                        read,
                        per_voice,
                    }
                }
            });
        }
        let mut initial_sources = [0.0; perty_script::MAX_SOURCES];
        for (input, value) in inputs.iter().zip(&mut initial_sources) {
            *value = match *input {
                PreparedInput::Local(index) => self
                    .parameters
                    .get(usize::from(index.as_u8()))
                    .map_or(0.0, |parameter| {
                        self.parameter_initial(parameter).value().as_f32()
                    }),
                PreparedInput::Constant(constant) => constant.as_f32(),
                PreparedInput::Parameter { slot, .. } => plan
                    .parameter_targets()
                    .get(slot.index())
                    .map_or(0.0, |target| target.base.as_f32()),
                _ => 0.0,
            };
        }
        Ok(PreparedScript {
            canonical_identity: self.canonical_identity(),
            domain: self.domain,
            node: self.node(),
            seed: self.seed().for_voice(ScriptVoiceId::ZERO),
            initial_sources,
            mono_output: self.mono_output,
            code: self.code.clone(),
            inputs,
        })
    }
}
