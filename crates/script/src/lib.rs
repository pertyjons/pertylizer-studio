#![forbid(unsafe_code)]

//! YAMS (*Yet Another Modulation Script*) compiler and real-time bytecode VM
//! for Core V2 (`ADR-0104`).
//!
//! This crate owns both halves of the V2 Control Script layer with zero V1
//! dependencies:
//! - the off-thread front-end toolchain (`lexer`, `parser`, `ast`, `symbols`,
//!   `compile`, `diag`, `fmt`, `span`, and bounded portable storage quotes), and
//! - the allocation-free real-time bytecode VM (`bytecode`, `eval`, `hash`),
//!   alongside cold backing inspection (`storage`) and off-thread parameter/input
//!   metadata (`unit`).
//!
//! YAMS source syntax and runtime semantics are unchanged from `docs/yams.md`.

pub mod ast;
pub mod bytecode;
pub mod compile;
pub mod completion;
pub mod diag;
pub mod eval;
pub mod fmt;
pub(crate) mod hash;
pub mod lexer;
pub mod parser;
pub mod parser_storage;
pub mod portable_storage;
pub mod span;
mod storage;
pub mod symbols;
pub mod unit;
pub mod verify;

pub use bytecode::{
    Builtin, CompiledScript, DelayLineSpec, MAX_ARRAY_STORAGE, MAX_ARRAYS, MAX_DELAY_STORAGE,
    MAX_DELAYS, MAX_INSTRUCTIONS, MAX_LOCALS, MAX_NESTING_DEPTH, MAX_REGISTERS, MAX_SOURCE_LEN,
    MAX_SOURCES, MAX_STACK, MAX_STATE, Op, RegLayout, RegOp, SCRIPT_MAX_PARAMS,
    ScriptAdmissionMeta, finite_or_zero, safe_clamp, safe_div,
};
pub use compile::{
    CompileOptions, CompiledProgram, CompilerStorageEntries, PortableCompileStorageQuote,
    PortableNoteEvaluationError, PortableNoteProgram, SourceInput, compile, compile_note_portable,
    validate_portable_note_environment,
};
pub use diag::{Diagnostic, Severity};
pub use eval::{
    AudioBindings, AudioBlockInputs, AudioBlockOutputs, AudioBlockState, EvalContext,
    EvalWorkspace, NoteFrequencyRange, NoteOutputs, RegisterFile, ScriptRegister,
};
pub use fmt::format;
pub use parser::{parse, parse_note_portable};
pub use parser_storage::PortableParserStorageQuote;
pub use portable_storage::{PortableLexStorageQuote, PortableScriptStorageError};
pub use span::{LineCol, Span};
pub use storage::AudioBlockError;
pub use unit::{AudioInputChannel, NoteField, ParameterUnit, ScriptParamDecl};
pub use verify::{RegVerifyError, StackUsage, StackVerifyError, verify_reg_code, verify_stack};

/// The YAMS language reference (Markdown), embedded into the binary at compile
/// time from `assets/yams.md`.
pub const REFERENCE: &str = include_str!("../assets/yams.md");
