//! The YAMS compiler: AST → [`CompiledScript`] (+ the source-input list the
//! engine must fill each block).
//!
//! Responsibilities: name resolution in one namespace, reserved-built-in
//! shadowing checks (decision #5), arity checks, source-slot allocation,
//! duration folding, constant folding (shared with the VM via `Builtin::eval`),
//! `lag` coefficient caching (decision: precompute alpha for a constant time),
//! and the hard caps (decision #8). All errors are collected; any error → no
//! program.

use crate::ast::{
    ArrayDecl, Assign, BinaryOp, Binding, BodyStmt, DelayDecl, DelayWrite, Expr, Local, OutChannel,
    Output, ParamDecl, Program, StateDecl, UnaryOp,
};
use crate::diag::{Diagnostic, Severity};
use compiler_storage::{Bounded, Host, Storage, Table};
pub use compiler_storage::{CompilerStorageEntries, PortableCompileStorageQuote};
mod compiler_storage;
use crate::bytecode::{
    Builtin, CompiledScript, DelayLineSpec, MAX_ARRAY_STORAGE, MAX_ARRAYS, MAX_DELAY_STORAGE,
    MAX_DELAYS, MAX_INSTRUCTIONS, MAX_LOCALS, MAX_NESTING_DEPTH, MAX_SOURCE_LEN, MAX_SOURCES,
    MAX_STACK, MAX_STATE, Op, RegOp, SCRIPT_MAX_PARAMS, safe_div,
};
use crate::lexer::DurationUnit;
use crate::parser::{parse, parse_note_portable};
use crate::portable_storage::PortableScriptStorageError;
use crate::span::Span;
use crate::symbols::{
    self, Context, FnKind, Macro, Stateful, audio_in_channel, constant_value, context_from_name,
    macro_from_name, note_field, note_input, resolve_fn,
};
use crate::unit::{AudioInputChannel, NoteField, ScriptParamDecl};
use crate::verify::{StackVerifyError, lower_to_reg_into, verify_reg_code, verify_stack};

mod calls;
mod constants;
use constants::*;
mod declarations;
mod entry;
pub use entry::*;
mod expressions;
mod outputs;
use outputs::*;
mod program;
pub use program::*;
mod stateful;
mod usage;
use usage::*;

#[derive(Clone, Copy)]
struct CompilerMode {
    note_params: bool,
    portable: bool,
    fixed_audio_rate: bool,
    optimize: bool,
}

struct BindingEntry {
    alias: String,
    module: String,
    instance: u32,
    member: String,
}

/// A registered `arr` table: its name and where its elements live in the shared
/// constant pool (`constants[base..base+len]`).
struct ArrayEntry {
    name: String,
    base: u16,
    len: u16,
}

/// A declared `state` cell: its name and the state-register index it owns.
struct StateEntry {
    name: String,
    cell: u16,
}

struct Compiler<S: Storage> {
    control_rate: f32,
    audio_rate: bool,
    note_event: bool,
    note_params: bool,
    portable: bool,
    fixed_audio_rate: bool,
    optimize: bool,
    control_ports: bool,
    code: Vec<Op>,
    constants: Vec<f32>,
    inputs: Vec<SourceInput>,
    bindings: Vec<BindingEntry>,
    arrays: Vec<ArrayEntry>,
    states: Vec<StateEntry>,
    /// Declared `param` knobs, in source order — the runtime decls carried onto
    /// the compiled program, and the resolution table for in-script param reads.
    params: Vec<ScriptParamDecl>,
    array_storage: usize,
    locals: Vec<String>,
    /// Host-only parallel tables (empty when `!optimize`, zero portable storage):
    /// `local_consts[i]` caches a pure compile-time constant `let` binding, and
    /// `local_phys[i]` maps a runtime `let` binding to its compacted scratch slot.
    local_consts: Vec<Option<f32>>,
    local_phys: Vec<u16>,
    live_slots: [Option<usize>; MAX_LOCALS],
    /// Accounting for ops, implicit `Context::Sr`, and peak stack depth omitted
    /// by `fixed_audio_rate` specialization, so rate-bound audio compilation
    /// enforces the exact same `MAX_INSTRUCTIONS` / `MAX_SOURCES` / `MAX_STACK`
    /// admission limits as generic audio compilation (`Studio::check`,
    /// `perty_project`).
    rate_bound_saved_ops: usize,
    rate_bound_omitted_sr: bool,
    rate_bound_alpha_sites: Vec<usize>,
    state_inits: [f32; MAX_STATE],
    delay_names: Vec<String>,
    delay_specs: [DelayLineSpec; MAX_DELAYS],
    delay_writes_seen: [u8; MAX_DELAYS],
    delay_storage: usize,
    next_state: u16,
    depth_error: bool,
    diags: Vec<Diagnostic>,
    storage: S,
}

impl<S: Storage> Compiler<S> {
    fn new(
        opts: &CompileOptions,
        mode: CompilerMode,
        diags: Vec<Diagnostic>,
        mut storage: S,
    ) -> Self {
        Self {
            control_rate: opts.control_rate,
            audio_rate: opts.audio_rate,
            note_event: opts.note_event,
            note_params: mode.note_params,
            portable: mode.portable,
            fixed_audio_rate: mode.fixed_audio_rate,
            optimize: mode.optimize,
            control_ports: opts.control_ports,
            code: storage.root(Table::Code),
            constants: storage.root(Table::Constants),
            inputs: storage.root(Table::Inputs),
            bindings: storage.root(Table::Bindings),
            arrays: storage.root(Table::Arrays),
            states: storage.root(Table::States),
            params: storage.root(Table::Params),
            array_storage: 0,
            locals: storage.root(Table::Locals),
            local_consts: Vec::new(),
            local_phys: Vec::new(),
            live_slots: [None; MAX_LOCALS],
            rate_bound_saved_ops: 0,
            rate_bound_omitted_sr: false,
            rate_bound_alpha_sites: Vec::new(),
            state_inits: [0.0; MAX_STATE],
            delay_names: Vec::new(),
            delay_specs: [DelayLineSpec { offset: 0, len: 0 }; MAX_DELAYS],
            delay_writes_seen: [0; MAX_DELAYS],
            delay_storage: 0,
            next_state: 0,
            depth_error: false,
            diags: storage.migrate(diags),
            storage,
        }
    }

    fn error(&mut self, span: Span, message: impl std::fmt::Display) {
        self.storage
            .diagnostic(&mut self.diags, span, Severity::Error, message);
    }

    fn warn(&mut self, span: Span, message: impl std::fmt::Display) {
        self.storage
            .diagnostic(&mut self.diags, span, Severity::Warning, message);
    }

    fn run(&mut self, program: &Program) -> Option<CompiledProgram> {
        for b in &program.bindings {
            self.register_binding(b);
        }
        // Arrays are baked into the constant pool *first* so each table occupies
        // a contiguous, never-deduplicated `constants[base..base+len]` slice that
        // `IndexConst` reads directly. Any later `emit_const` appends after them.
        for a in &program.arrays {
            self.register_array(a);
        }
        // Declared `state` cells are allocated before the body compiles, so a
        // forward read/write of `s` resolves to a stable cell index (and any
        // body `lag`/`phasor` cells are allocated after them).
        for s in &program.states {
            self.register_state(s);
        }
        // Declared `param` knobs are registered before the body so an in-script
        // read of a param name resolves to its source register.
        for p in &program.params {
            self.register_param(p);
        }
        for d in &program.delays {
            self.register_delay(d);
        }
        for (stmt_idx, stmt) in program.body.iter().enumerate() {
            match stmt {
                BodyStmt::Local(l) => self.compile_local(l, stmt_idx, program),
                BodyStmt::Assign(a) => self.compile_assign(a),
                BodyStmt::DelayWrite(w) => self.compile_delay_write(w),
            }
            if self.optimize {
                for slot in &mut self.live_slots {
                    if slot.is_some_and(|last_use| last_use <= stmt_idx) {
                        *slot = None;
                    }
                }
            }
        }
        for (idx, d) in program.delays.iter().enumerate() {
            if idx < self.delay_names.len() && self.delay_writes_seen[idx] == 0 {
                self.error(
                    d.name.span,
                    format_args!(
                        "delay line `{}` is declared but never written with `delay_write`",
                        d.name.name
                    ),
                );
            }
        }
        self.compile_outputs(&program.outputs);

        // Final caps (per-allocation caps were checked as they were hit).
        let fallback = program.outputs.first().map_or(Span::new(0, 0), |o| o.span);
        let admitted_instructions = self.code.len().saturating_add(self.rate_bound_saved_ops);
        if admitted_instructions > MAX_INSTRUCTIONS {
            self.error(
                fallback,
                format_args!(
                    "script is too complex ({admitted_instructions} > {MAX_INSTRUCTIONS} instructions)",
                ),
            );
        }
        if self.rate_bound_omitted_sr
            && !self.inputs.contains(&SourceInput::Context(Context::Sr))
            && self.inputs.len() == MAX_SOURCES
        {
            self.error(
                Span::new(0, 0),
                format_args!("too many sources (max {MAX_SOURCES})"),
            );
        }
        if !self.storage.failed() {
            let has_prior_error = self.diags.iter().any(Diagnostic::is_error);
            let has_mono = program
                .outputs
                .iter()
                .any(|o| o.channel == OutChannel::Mono);
            let expected_final = (!has_prior_error).then_some(usize::from(has_mono));
            match verify_stack(&self.code, expected_final) {
                Ok(_) => {
                    if !self.rate_bound_alpha_sites.is_empty()
                        && let Some(depth) = generic_rate_bound_stack_overflow(
                            &self.code,
                            &self.rate_bound_alpha_sites,
                        )
                    {
                        self.error(
                            fallback,
                            format_args!(
                                "script exceeds evaluation stack depth ({depth} > {MAX_STACK})"
                            ),
                        );
                    }
                }
                Err(StackVerifyError::Overflow { depth, limit }) => {
                    self.error(
                        fallback,
                        format_args!("script exceeds evaluation stack depth ({depth} > {limit})"),
                    );
                }
                Err(err) if !has_prior_error => {
                    self.error(fallback, err);
                }
                Err(_) => {}
            }
        }

        if self.storage.failed() || self.diags.iter().any(Diagnostic::is_error) {
            return None;
        }
        let mut reg_code = self.storage.root(Table::RegCode);
        let lowered = lower_to_reg_into(
            &self.code,
            &self.constants,
            crate::bytecode::RegLayout {
                source_count: self.inputs.len() as u16,
                state_count: self.next_state,
                delay_count: self.delay_names.len() as u8,
                scalar_const_base: self.array_storage as u16,
                ..crate::bytecode::RegLayout::default()
            },
            |op| self.storage.push(&mut reg_code, op),
        );
        if self.storage.failed() {
            return None;
        }
        let (layout, mut admission) = match lowered {
            Ok(pair) => pair,
            Err(err) => {
                self.error(fallback, err);
                return None;
            }
        };
        if let Err(err) = verify_reg_code(&reg_code, layout, self.constants.len()) {
            self.error(fallback, err);
            return None;
        }
        admission.logical_instructions = u16::try_from(admitted_instructions).unwrap_or(u16::MAX);
        Some(CompiledProgram {
            script: CompiledScript::from_reg_parts(
                self.storage.compact(reg_code),
                self.storage.compact(std::mem::take(&mut self.constants)),
                layout,
            )
            .with_admission(admission)
            .with_state_inits(self.state_inits)
            .with_delays(self.delay_specs, self.delay_names.len() as u8),
            inputs: self.storage.compact(std::mem::take(&mut self.inputs)),
            params: std::mem::take(&mut self.params),
        })
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod storage_tests;

#[cfg(test)]
mod original;

#[cfg(test)]
mod compiler_storage_tests;
