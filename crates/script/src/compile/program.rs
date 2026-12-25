//! Compiled programs, source inputs and portable note evaluation.
use super::*;

/// One value the engine fills into a source register before evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SourceInput {
    Macro(Macro),
    Context(Context),
    /// A per-sample audio input (`in` / `in_l` / `in_r`) — audio-rate scripts
    /// only; the engine overwrites this register each sample.
    AudioIn(AudioInputChannel),
    /// An incoming-note field (`note_pitch` / `note_vel` / `note_dur` / `tick`) —
    /// `note_event` scripts only; the consumer fills it from the note event.
    NoteField(NoteField),
    /// A note-event `Value` modulation input `in1..in4` — `note_event` scripts
    /// only, indexed `0..3`.
    NoteInput(u8),
    /// A control-ports CV input `in1..in4` — the control-ports `Script` module
    /// only, indexed `0..3`. The voice fills it from the wired incoming graph
    /// connection to the matching `in{N}` port.
    ControlIn(u8),
    /// A user-declared `param` knob, read in-script by its declared name. The
    /// voice fills it from the host module's stored knob value each block.
    LocalParam(String),
    /// A module member address, e.g. `lfo-1.out`. `instance` defaults to 1.
    Module {
        module: String,
        instance: u32,
        member: String,
    },
}

/// A compiled YAMS program: the RT script plus the ordered list of inputs the
/// engine resolves and fills (index = source register).
#[derive(Debug, Clone)]
pub struct CompiledProgram {
    pub script: CompiledScript,
    pub inputs: Vec<SourceInput>,
    /// User-declared `param` knobs (empty for a program with none). Read off-thread
    /// to build descriptors and bind parameter slots.
    pub params: Vec<ScriptParamDecl>,
}

/// A native note program whose bytecode cannot be passed accidentally to the
/// Host evaluator. Construction is private to the portable compiler.
#[derive(Debug, Clone)]
#[must_use]
pub struct PortableNoteProgram(pub(super) CompiledProgram);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PortableNoteEvaluationError {
    #[error("native note math requires nearest-even arithmetic with gradual underflow")]
    FloatingPointEnvironment,
}

/// Check the arithmetic precondition shared by native note preparation.
/// Refuses altered rounding or denormal modes without writing CPU registers.
/// This also permits callers without an active Script to use the same profile.
pub fn validate_portable_note_environment() -> Result<(), PortableNoteEvaluationError> {
    if portable_environment() {
        Ok(())
    } else {
        Err(PortableNoteEvaluationError::FloatingPointEnvironment)
    }
}

impl PortableNoteProgram {
    pub fn inputs(&self) -> &[SourceInput] {
        &self.0.inputs
    }
    pub fn code(&self) -> &[RegOp] {
        self.0.script.code()
    }
    pub fn constants(&self) -> &[f32] {
        self.0.script.constants()
    }

    /// Pre-lowering VM work units per evaluation (calibrated to logical stack IR
    /// + `3 * len` per `scale_snap` table).
    #[must_use]
    pub const fn vm_work_units(&self) -> u64 {
        self.0.script.admission().vm_work_units
    }

    /// Actual backing bytes of this compact native program, excluding its inline header.
    /// The private compiler checks exact code/constant grants before publication.
    pub fn retained_backing_bytes(
        &self,
    ) -> Result<crate::portable_storage::ScriptStorageBytes, PortableScriptStorageError> {
        use crate::portable_storage::bytes;
        if !self.0.params.is_empty()
            || self.0.inputs.iter().any(|input| {
                matches!(
                    input,
                    SourceInput::Module { .. } | SourceInput::LocalParam(_)
                )
            })
        {
            return Err(PortableScriptStorageError::Capacity(
                "native program owners",
            ));
        }
        bytes::<RegOp>(self.code().len())?
            .add(bytes::<f32>(self.constants().len())?)?
            .add(bytes::<SourceInput>(self.0.inputs.capacity())?)
    }

    /// Create a [`RegisterFile`](crate::eval::RegisterFile) seeded with this
    /// program's declared `state` initializers.
    #[must_use]
    pub fn new_registers(&self, voice_index: u32, global_seed: u64) -> crate::eval::RegisterFile {
        crate::eval::RegisterFile::new_for(&self.0.script, voice_index, global_seed)
    }

    /// Evaluate with the same software profile used for folding. Refuse altered
    /// rounding/denormal environments before touching the supplied registers.
    pub fn eval_note(
        &self,
        sources: &[f32],
        registers: &mut crate::eval::RegisterFile,
    ) -> Result<crate::eval::NoteOutputs, PortableNoteEvaluationError> {
        validate_portable_note_environment()?;
        Ok(self.0.script.eval_note_portable(sources, registers))
    }
}

// Runtime probes use opaque operands, so optimization cannot precompute them.
// No control-register access or unsafe code: a caller with a changed FP mode
// gets a refusal, rather than a silent cross-platform change to saved meaning.
pub(super) fn portable_environment() -> bool {
    use std::hint::black_box;
    let normal = black_box(f32::MIN_POSITIVE);
    let subnormal = black_box(f32::from_bits(1));
    let half = black_box(0.5_f32);
    let one = black_box(1.0_f32);
    let half_ulp = black_box(f32::from_bits(0x3380_0000));
    (normal * half).to_bits() == 0x0040_0000
        && (subnormal * black_box(8_388_608.0_f32)).to_bits() == f32::MIN_POSITIVE.to_bits()
        && (one + half_ulp).to_bits() == 1.0_f32.to_bits()
        && (black_box(f32::from_bits(0x3f80_0001)) + half_ulp).to_bits() == 0x3f80_0002
        && (-one - half_ulp).to_bits() == (-1.0_f32).to_bits()
}
