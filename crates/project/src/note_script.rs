//! Finite, off-thread native Note Grid Script preparation and evaluation.

use perty_script::{
    Diagnostic, PortableNoteEvaluationError, PortableNoteProgram, SourceInput, symbols::Context,
};
use perty_script::{MAX_SOURCES, NoteField};
use thiserror::Error;

use crate::{
    identity::{GraphId, NodeId},
    note_controls::{ControlSource, NoteControlError},
    note_random::ScriptVmSeed,
    note_script_math::{duration_view, gated_duration, rounded_duration, rounded_pitch, tick_view},
    note_sources::NoteSourceRecord,
    note_transforms::NoteTransformWork,
    notes::NoteVelocity,
    occurrence::LocalNoteTick,
    sampling::UnitValue,
};

#[derive(Debug, Clone, PartialEq, Error)]
pub enum NoteScriptError {
    #[error("native note Script storage failed: {0}")]
    Storage(#[from] perty_script::PortableScriptStorageError),
    #[error("native note Script compilation failed")]
    Compilation { diagnostics: Vec<Diagnostic> },
    #[error("native note Script has an unsupported or duplicate binding")]
    Binding,
    #[error("native note Script arithmetic is unrepresentable")]
    Arithmetic,
    #[error("native note Script control failed: {0}")]
    Control(#[from] NoteControlError),
    #[error("native note Script evaluation failed: {0}")]
    Evaluation(#[from] PortableNoteEvaluationError),
}

/// A retained compiler diagnostic, with exact authored graph/node provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct NoteScriptDiagnostic {
    pub graph: GraphId,
    pub node: NodeId,
    pub diagnostic: Diagnostic,
}

/// Authored Script outside the graph's selected stream spine; retained without
/// compilation. This reports scope, not successful source admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct InactiveNoteScript {
    pub graph: GraphId,
    pub node: NodeId,
}

pub(crate) struct PreparedScript<'a> {
    pub(crate) graph: GraphId,
    program: PortableNoteProgram,
    controls: [Option<ControlSource<'a>>; 4],
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) work: NoteTransformWork,
}
impl<'a> PreparedScript<'a> {
    pub(crate) fn compile(
        graph: GraphId,
        source: &str,
        controls: [Option<ControlSource<'a>>; 4],
    ) -> Result<Self, NoteScriptError> {
        Self::compile_with(graph, source, controls, perty_script::compile_note_portable)
    }
    fn compile_with(
        graph: GraphId,
        source: &str,
        controls: [Option<ControlSource<'a>>; 4],
        compile: impl FnOnce(
            &str,
        ) -> Result<
            (Option<PortableNoteProgram>, Vec<Diagnostic>),
            perty_script::PortableScriptStorageError,
        >,
    ) -> Result<Self, NoteScriptError> {
        let (program, diagnostics) = compile(source)?;
        let Some(program) = program else {
            return Err(NoteScriptError::Compilation { diagnostics });
        };
        if program.inputs().len() > MAX_SOURCES
            || program.inputs().iter().any(|input| {
                !matches!(
                    input,
                    SourceInput::NoteField(_)
                        | SourceInput::NoteInput(0..=3)
                        | SourceInput::Context(Context::Cr | Context::Beat)
                )
            })
        {
            return Err(NoteScriptError::Binding);
        }
        // Fixed per-invocation work includes environment probes and source fills.
        // ScaleSnap visits three adjacent octaves over its complete table.
        let vm_work =
            usize::try_from(program.vm_work_units()).map_err(|_| NoteScriptError::Arithmetic)?;
        let work = 16usize
            .checked_add(program.inputs().len())
            .and_then(|w| w.checked_add(vm_work))
            .ok_or(NoteScriptError::Arithmetic)?;
        Ok(Self {
            graph,
            program,
            controls,
            diagnostics,
            work: NoteTransformWork::new(work),
        })
    }

    #[cfg(test)]
    pub(crate) fn cached_program(&self) -> &PortableNoteProgram {
        &self.program
    }
    pub(crate) fn control_work(&self) -> NoteTransformWork {
        NoteTransformWork::new(self.program.inputs().iter().filter(|input| matches!(input, SourceInput::NoteInput(i) if self.controls.get(usize::from(*i)).is_some_and(Option::is_some))).count())
    }

    pub(crate) fn apply(
        &self,
        mut note: NoteSourceRecord,
        raw_onsets: &[LocalNoteTick],
        seed: ScriptVmSeed,
    ) -> Result<Option<NoteSourceRecord>, NoteScriptError> {
        let mut sources = [0.0; MAX_SOURCES];
        for (input, value) in self.program.inputs().iter().zip(&mut sources) {
            *value = match input {
                SourceInput::NoteField(NoteField::Pitch) => f32::from(note.pitch().as_u8()),
                SourceInput::NoteField(NoteField::Vel) => {
                    note.velocity().as_unit().as_normalized().as_f32()
                }
                SourceInput::NoteField(NoteField::Dur) => match note.duration() {
                    Some(duration) => duration_view(duration).ok_or(NoteScriptError::Arithmetic)?,
                    None => -1.0,
                },
                SourceInput::NoteField(NoteField::Tick) => {
                    tick_view(note.onset()).ok_or(NoteScriptError::Arithmetic)?
                }
                SourceInput::Context(Context::Cr) => 750.0,
                SourceInput::Context(Context::Beat) => {
                    tick_view(note.onset()).ok_or(NoteScriptError::Arithmetic)? / 960.0
                }
                SourceInput::NoteInput(i) => match self
                    .controls
                    .get(usize::from(*i))
                    .ok_or(NoteScriptError::Binding)?
                {
                    Some(control) => control
                        .sample(note.onset(), raw_onsets)?
                        .as_normalized()
                        .as_f32(),
                    None => 0.0,
                },
                _ => return Err(NoteScriptError::Binding),
            };
        }
        let mut registers = self.program.new_registers(0, seed.get());
        let output = self
            .program
            .eval_note(&sources[..self.program.inputs().len()], &mut registers)?;
        if output.vel.is_some_and(|velocity| velocity < 0.0) {
            return Ok(None);
        }
        if let Some(pitch) = output.pitch {
            note.pitch = rounded_pitch(pitch).ok_or(NoteScriptError::Arithmetic)?;
        }
        if let Some(velocity) = output.vel {
            note.velocity = NoteVelocity::new(
                UnitValue::try_from(velocity.clamp(0.0, 1.0))
                    .map_err(|_| NoteScriptError::Arithmetic)?,
            );
        }
        if let Some(duration) = output.dur {
            note.duration = if duration < 0.0 {
                None
            } else {
                Some(rounded_duration(duration).ok_or(NoteScriptError::Arithmetic)?)
            };
        }
        if let (Some(gate), Some(duration)) = (output.gate, note.duration) {
            let gate = UnitValue::try_from(gate.clamp(0.0, 1.0))
                .map_err(|_| NoteScriptError::Arithmetic)?;
            note.duration =
                Some(gated_duration(duration, gate).ok_or(NoteScriptError::Arithmetic)?);
        }
        Ok(Some(note))
    }
}

#[cfg(test)]
mod storage_tests;
