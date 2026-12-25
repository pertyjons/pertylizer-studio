//! Off-thread script identity and stable local parameter keys (ADR-0008).

use crate::{
    ir::{NodeId, ParameterId},
    logical::LogicalNodeIdentity,
};
pub mod history;
pub use history::{ScriptHistoryError, ScriptParameterHistory, ScriptParameterName};

use std::collections::BTreeMap;
use thiserror::Error;

/// Authored project seed; no implicit seed is selected by a compiler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ProjectSeed(u64);
impl ProjectSeed {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Identity of one script's state, independent of its source or compiled layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ScriptStateId(u64);
impl ScriptStateId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Full canonical node identity and its single program's state-stream selector.
///
/// The caller owns the selector's allocation and retention. This Core input is
/// not a persisted Project schema and does not qualify a saved Script consumer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct CanonicalScriptIdentity {
    node: LogicalNodeIdentity,
    state: ScriptStateId,
}
impl CanonicalScriptIdentity {
    pub const fn new(
        node: LogicalNodeIdentity,
        state: ScriptStateId,
    ) -> Result<Self, ScriptIdentityError> {
        if state.as_u64() == 0 {
            return Err(ScriptIdentityError::ZeroCanonicalState);
        }
        Ok(Self { node, state })
    }
    pub const fn node(self) -> LogicalNodeIdentity {
        self.node
    }
    pub const fn state(self) -> ScriptStateId {
        self.state
    }
    fn seed(self, project: ProjectSeed) -> ScriptSeed {
        use crate::hash::splitmix64;
        let mut seed = splitmix64(project.as_u64() ^ 0x5049_4453_4352_0001);
        let [high, low] = self.node.namespace().words();
        for word in [high, low, self.node.ordinal(), self.state.as_u64()] {
            seed = splitmix64(seed ^ word);
        }
        ScriptSeed(seed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeedIdentity {
    Experimental(ScriptStateId),
    Canonical(CanonicalScriptIdentity),
}

/// One authored script node's parameter namespace. Removed keys retain their identity;
/// a different spelling receives a different ID, even after all old keys are removed.
/// Keep this object with the authored node across source edits. It is not persisted by V2.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct ScriptIdentity {
    node: NodeId,
    seed_identity: SeedIdentity,
    project_seed: ProjectSeed,
    parameters: BTreeMap<ScriptParameterName, ParameterId>,
    next_parameter: Option<ParameterId>,
}
impl ScriptIdentity {
    pub fn new(node: NodeId, state: ScriptStateId, project_seed: ProjectSeed) -> Self {
        Self {
            node,
            seed_identity: SeedIdentity::Experimental(state),
            project_seed,
            parameters: BTreeMap::new(),
            next_parameter: Some(ParameterId::FIRST),
        }
    }
    /// Bind a canonical program to an IR node without compacting its identity.
    pub fn new_canonical(
        node: NodeId,
        identity: CanonicalScriptIdentity,
        project_seed: ProjectSeed,
    ) -> Self {
        Self {
            seed_identity: SeedIdentity::Canonical(identity),
            ..Self::new(node, identity.state(), project_seed)
        }
    }
    /// Restore an already validated complete history on a fresh canonical owner.
    pub fn new_canonical_with_history(
        node: NodeId,
        identity: CanonicalScriptIdentity,
        project_seed: ProjectSeed,
        history: ScriptParameterHistory,
    ) -> Self {
        Self {
            parameters: history.names,
            next_parameter: history.next,
            ..Self::new_canonical(node, identity, project_seed)
        }
    }
    /// Off-thread owned export; removed keys remain reserved.
    pub fn parameter_history(&self) -> ScriptParameterHistory {
        ScriptParameterHistory {
            next: self.next_parameter,
            names: self.parameters.clone(),
        }
    }
    /// Rebind for recompilation, retaining state and every parameter reservation.
    /// Canonical seeds are unchanged; experimental seeds still depend on NodeId.
    #[must_use = "rebinding returns a new identity that must be recompiled"]
    pub fn with_ir_node(mut self, node: NodeId) -> Self {
        self.node = node;
        self
    }
    pub const fn canonical_identity(&self) -> Option<CanonicalScriptIdentity> {
        match self.seed_identity {
            SeedIdentity::Experimental(_) => None,
            SeedIdentity::Canonical(identity) => Some(identity),
        }
    }
    pub const fn node(&self) -> NodeId {
        self.node
    }
    pub const fn state(&self) -> ScriptStateId {
        match self.seed_identity {
            SeedIdentity::Experimental(state) => state,
            SeedIdentity::Canonical(identity) => identity.state(),
        }
    }
    pub const fn project_seed(&self) -> ProjectSeed {
        self.project_seed
    }
    /// Called only on a staged clone while compiling a program. Failed compilation must
    /// not change the active identity or consume a new key.
    fn parameter(&mut self, name: &str) -> Result<ParameterId, ScriptIdentityError> {
        if let Some(id) = self.parameters.get(name) {
            return Ok(*id);
        }
        let name = ScriptParameterName::try_from(name.to_owned())
            .map_err(|_| ScriptIdentityError::InvalidParameterName { node: self.node })?;
        if self.canonical_identity().is_some() {
            return Err(ScriptIdentityError::UnreservedCanonicalParameter {
                node: self.node,
                name,
            });
        }
        let id = self
            .next_parameter
            .ok_or(ScriptIdentityError::ParametersExhausted { node: self.node })?;
        self.next_parameter = id.as_raw().checked_add(1).map(ParameterId::new);
        self.parameters.insert(name, id);
        Ok(id)
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum ScriptIdentityError {
    #[error("{node}'s canonical Script parameter {name:?} has no retained reservation")]
    UnreservedCanonicalParameter {
        node: NodeId,
        name: ScriptParameterName,
    },
    #[error("{node}'s Script parameter name must be an ASCII identifier")]
    InvalidParameterName { node: NodeId },
    #[error("a canonical Script state selector must be positive")]
    ZeroCanonicalState,
    #[error("{node}'s script parameter identities are exhausted; removed keys are never reused")]
    ParametersExhausted { node: NodeId },
}

/// Invalid authored scalar metadata; rejected before installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ScriptValueError {
    #[error("script parameter bounds must be finite and ordered")]
    Range,
    #[error("script parameter default is outside its declared range")]
    DefaultOutsideRange,
    #[error("script default must be finite")]
    NonFiniteDefault,
}

/// A script knob's finite authored domain. Bits retain exact bounds without float keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ScriptRange {
    minimum: u32,
    maximum: u32,
}
impl ScriptRange {
    pub fn new(minimum: f32, maximum: f32) -> Result<Self, ScriptValueError> {
        if !minimum.is_finite() || !maximum.is_finite() || minimum > maximum {
            return Err(ScriptValueError::Range);
        }
        Ok(Self {
            minimum: minimum.to_bits(),
            maximum: maximum.to_bits(),
        })
    }
    pub const fn minimum(self) -> f32 {
        f32::from_bits(self.minimum)
    }
    pub const fn maximum(self) -> f32 {
        f32::from_bits(self.maximum)
    }
}

/// A scalar knob default paired with the domain that validated it.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ScriptDefault {
    value: crate::quantities::ParameterValue,
    range: ScriptRange,
}
impl ScriptDefault {
    pub fn new(
        value: crate::quantities::ParameterValue,
        range: ScriptRange,
    ) -> Result<Self, ScriptValueError> {
        if value.as_f32() < range.minimum() || value.as_f32() > range.maximum() {
            return Err(ScriptValueError::DefaultOutsideRange);
        }
        Ok(Self { value, range })
    }
    pub const fn value(self) -> crate::quantities::ParameterValue {
        self.value
    }
    pub const fn range(self) -> ScriptRange {
        self.range
    }
}

/// The scalar layer explicitly selected by an external parameter read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParameterRead {
    Base,
    Automated,
    PreviousResolved,
}

/// Authored binding resolved to numeric buffers or parameter slots at graph compilation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScriptSource {
    Signal {
        node: NodeId,
        port: crate::ir::PortId,
    },
    /// Per-sample input; the declared layout must match the source port exactly.
    AudioSignal {
        node: NodeId,
        port: crate::ir::PortId,
        layout: crate::quantities::ChannelLayout,
        channel: ScriptChannel,
    },
    Parameter {
        node: NodeId,
        parameter: ParameterId,
        read: ParameterRead,
    },
    Constant(crate::quantities::ParameterValue),
}

/// One compiler source name and its explicit meaning. No dangling name reads zero.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptBinding {
    pub input: perty_script::compile::SourceInput,
    pub source: ScriptSource,
}

/// A local knob's stable address and authored discovery metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptParameter {
    pub id: ParameterId,
    pub declaration: perty_script::ScriptParamDecl,
    pub default: ScriptDefault,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ProgramInput {
    Local(crate::node::kernels::ControlIndex),
    External(ScriptSource),
    SampleRate,
    ControlRate,
    FirstSample,
    NoteField(perty_script::NoteField),
}

/// Execution cadence and output shape, fixed by compilation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptDomain {
    Control,
    Note,
    Audio(crate::quantities::ChannelLayout),
}
impl ScriptDomain {
    pub(crate) fn evaluation_rate(self, rate: crate::quantities::SampleRate) -> f32 {
        match self {
            Self::Control | Self::Note => {
                rate.as_f32() / f32::from(crate::time::QUANTUM_FRAMES as u16)
            }
            Self::Audio(_) => rate.as_f32(),
        }
    }
}

/// A channel within an explicitly shaped audio source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptChannel {
    Left,
    Right,
}
impl ScriptChannel {
    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }
}

/// An immutable program compiled off-thread, including its bound interface.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct ScriptProgram {
    domain: ScriptDomain,
    mono_output: bool,
    pub(crate) identity: ScriptIdentity,
    pub(crate) code: perty_script::CompiledScript,
    pub(crate) inputs: Vec<ProgramInput>,
    pub(crate) spans: Vec<perty_script::span::Span>,
    /// Off-thread provenance aligned with compiled inputs; absent on numeric-only programs.
    logical_inputs: Vec<Option<crate::logical::LogicalSourceClaim>>,
    parameters: Vec<ScriptParameter>,
    /// Checked initial bases; absent active keys use source defaults. Off-thread only.
    initial_values: BTreeMap<ParameterId, ScriptDefault>,
    source: String,
    rate: crate::quantities::SampleRate,
    work: crate::ir::IrProgram,
    warnings: Vec<perty_script::diag::Diagnostic>,
    /// Named state cells followed by opcode state-address uses: exact layout, not a hash.
    layout: Vec<String>,
}

impl ScriptIdentity {
    /// Compile a source edit transactionally. Failure leaves this namespace untouched.
    pub fn compile_control(
        &mut self,
        source: &str,
        rate: crate::quantities::SampleRate,
        bindings: &[ScriptBinding],
    ) -> Result<ScriptProgram, Vec<perty_script::diag::Diagnostic>> {
        self.compile_domain(source, rate, bindings, ScriptDomain::Control)
    }

    /// Compile an audio-rate program with an explicit mono or stereo output.
    pub fn compile_audio(
        &mut self,
        source: &str,
        rate: crate::quantities::SampleRate,
        layout: crate::quantities::ChannelLayout,
        bindings: &[ScriptBinding],
    ) -> Result<ScriptProgram, Vec<perty_script::diag::Diagnostic>> {
        self.compile_domain(source, rate, bindings, ScriptDomain::Audio(layout))
    }

    /// Compile a stateless, one-input/one-output Note event transformation.
    pub fn compile_note(
        &mut self,
        source: &str,
        rate: crate::quantities::SampleRate,
        bindings: &[ScriptBinding],
    ) -> Result<ScriptProgram, Vec<perty_script::diag::Diagnostic>> {
        if self.canonical_identity().is_some() {
            return Err(vec![perty_script::diag::Diagnostic::error(
                perty_script::span::Span::new(0, 0),
                "canonical Note programs require the authored occurrence seed owner",
            )]);
        }
        self.compile_domain(source, rate, bindings, ScriptDomain::Note)
    }

    fn compile_domain(
        &mut self,
        source: &str,
        rate: crate::quantities::SampleRate,
        bindings: &[ScriptBinding],
        domain: ScriptDomain,
    ) -> Result<ScriptProgram, Vec<perty_script::diag::Diagnostic>> {
        PreparedScriptSource::prepare(source, rate, domain)?.bind(self, bindings)
    }
}

/// Immutable off-thread compilation awaiting identity and binding admission.
///
/// Resolvers inspect these exact inputs; bind consumes the same bytecode, AST,
/// source and rate. Output-layout diagnostics are retained until binding so the
/// existing compile wrappers still report all errors together. This object is
/// not admitted executable state and is never serialized.
#[derive(Debug, Clone)]
#[must_use]
pub struct PreparedScriptSource {
    source: String,
    rate: crate::quantities::SampleRate,
    domain: ScriptDomain,
    compiled: perty_script::compile::CompiledProgram,
    ast: perty_script::ast::Program,
    diagnostics: Vec<perty_script::diag::Diagnostic>,
}
impl PreparedScriptSource {
    pub fn control(
        source: &str,
        rate: crate::quantities::SampleRate,
    ) -> Result<Self, Vec<perty_script::diag::Diagnostic>> {
        Self::prepare(source, rate, ScriptDomain::Control)
    }
    pub fn audio(
        source: &str,
        rate: crate::quantities::SampleRate,
        layout: crate::quantities::ChannelLayout,
    ) -> Result<Self, Vec<perty_script::diag::Diagnostic>> {
        Self::prepare(source, rate, ScriptDomain::Audio(layout))
    }
    pub fn inputs(&self) -> &[perty_script::compile::SourceInput] {
        &self.compiled.inputs
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub const fn domain(&self) -> ScriptDomain {
        self.domain
    }
    pub const fn sample_rate(&self) -> crate::quantities::SampleRate {
        self.rate
    }
    pub fn diagnostics(&self) -> &[perty_script::diag::Diagnostic] {
        &self.diagnostics
    }
    /// Only members of this compilation have provenance in this source.
    pub fn input_span(
        &self,
        input: &perty_script::compile::SourceInput,
    ) -> Option<perty_script::span::Span> {
        self.compiled
            .inputs
            .contains(input)
            .then(|| source_span(&self.ast, input))
    }
    fn prepare(
        source: &str,
        rate: crate::quantities::SampleRate,
        domain: ScriptDomain,
    ) -> Result<Self, Vec<perty_script::diag::Diagnostic>> {
        use perty_script::{compile::CompileOptions, diag::Diagnostic, span::Span};
        if source.len() > perty_script::MAX_SOURCE_LEN {
            return Err(vec![Diagnostic::error(
                Span::new(0, 0),
                "script source exceeds the compiler byte limit",
            )]);
        }
        let options = CompileOptions {
            control_rate: domain.evaluation_rate(rate),
            control_ports: domain == ScriptDomain::Control,
            note_event: domain == ScriptDomain::Note,
            audio_rate: matches!(domain, ScriptDomain::Audio(_)),
        };
        let (compiled, ast, mut diagnostics) = match domain {
            ScriptDomain::Note => perty_script::compile::compile_note_with_params_and_ast(
                source,
                options.control_rate,
            ),
            ScriptDomain::Audio(_) => perty_script::compile::compile_rate_bound_audio_with_ast(
                source,
                options.control_rate,
            ),
            ScriptDomain::Control => perty_script::compile::compile_with_ast(source, &options),
        };
        let Some(compiled) = compiled else {
            return Err(diagnostics);
        };
        let output_slots = match domain {
            ScriptDomain::Audio(crate::quantities::ChannelLayout::Stereo) => 2,
            ScriptDomain::Note => 4,
            _ => 1,
        };
        if compiled.script.code().iter().any(
            |op| matches!(op, perty_script::RegOp::StoreOut { slot, .. } if *slot >= output_slots),
        ) {
            diagnostics.push(Diagnostic::error(
                Span::new(0, 0),
                "script output exceeds its explicitly declared channel layout",
            ));
        }
        Ok(Self {
            source: source.to_owned(),
            rate,
            domain,
            compiled,
            ast,
            diagnostics,
        })
    }
    /// Bind numeric constants and checked logical sources together.
    ///
    /// Logical claims remain in the program and must match the final installed
    /// graph before admission; copying a compact address cannot rebind a claim.
    pub fn bind_with_logical(
        self,
        identity: &mut ScriptIdentity,
        bindings: &[ScriptBinding],
        logical_bindings: &[crate::logical::LogicalScriptBinding],
    ) -> Result<ScriptProgram, Vec<perty_script::diag::Diagnostic>> {
        let unchecked: Vec<_> = bindings
            .iter()
            .filter(|binding| !matches!(binding.source, ScriptSource::Constant(_)))
            .map(|binding| {
                perty_script::diag::Diagnostic::error(
                    self.input_span(&binding.input)
                        .unwrap_or(perty_script::span::Span::new(0, 0)),
                    "nonconstant sources require a checked logical binding",
                )
            })
            .collect();
        let logical_inputs = self
            .inputs()
            .iter()
            .map(|input| {
                logical_bindings
                    .iter()
                    .find(|binding| &binding.input == input)
                    .map(|binding| binding.source.claim)
            })
            .collect();
        let mut combined = bindings.to_vec();
        combined.extend(logical_bindings.iter().map(|binding| ScriptBinding {
            input: binding.input.clone(),
            source: binding.source.source,
        }));
        let mut staged = identity.clone();
        match self.bind(&mut staged, &combined) {
            Err(mut diagnostics) => {
                diagnostics.extend(unchecked);
                Err(diagnostics)
            }
            Ok(mut program) => {
                if !unchecked.is_empty() {
                    let mut diagnostics = program.warnings;
                    diagnostics.extend(unchecked);
                    return Err(diagnostics);
                }
                // Keep the ordinary wrappers' representation unchanged without claims.
                if !logical_bindings.is_empty() {
                    program.logical_inputs = logical_inputs;
                }
                *identity = staged;
                Ok(program)
            }
        }
    }

    /// Transactional identity allocation. Failure leaves the supplied identity
    /// untouched; success returns the only executable form of this compilation.
    pub fn bind(
        self,
        identity: &mut ScriptIdentity,
        bindings: &[ScriptBinding],
    ) -> Result<ScriptProgram, Vec<perty_script::diag::Diagnostic>> {
        use perty_script::{compile::SourceInput, diag::Diagnostic, span::Span};
        let Self {
            source,
            rate,
            domain,
            compiled,
            ast,
            mut diagnostics,
        } = self;
        if domain == ScriptDomain::Note && identity.canonical_identity().is_some() {
            return Err(vec![Diagnostic::error(
                Span::new(0, 0),
                "canonical Note programs require the authored occurrence seed owner",
            )]);
        }
        let mut staged = identity.clone();
        let mut parameters = Vec::new();
        for declaration in &compiled.params {
            let span = ast
                .params
                .iter()
                .find(|p| p.name.name == declaration.name())
                .map_or(Span::new(0, 0), |p| p.span);
            let id = match staged.parameter(declaration.name()) {
                Ok(id) => id,
                Err(error) => {
                    diagnostics.push(Diagnostic::error(span, error.to_string()));
                    continue;
                }
            };
            let range = ScriptRange::new(declaration.min, declaration.max);
            let value = crate::quantities::ParameterValue::new(declaration.default)
                .map_err(|_| ScriptValueError::NonFiniteDefault);
            match range.and_then(|range| value.and_then(|value| ScriptDefault::new(value, range))) {
                Ok(default) => parameters.push(ScriptParameter {
                    id,
                    declaration: declaration.clone(),
                    default,
                }),
                Err(error) => diagnostics.push(Diagnostic::error(span, error.to_string())),
            }
        }
        for (index, binding) in bindings.iter().enumerate() {
            if bindings[..index]
                .iter()
                .any(|earlier| earlier.input == binding.input)
            {
                diagnostics.push(Diagnostic::error(
                    Span::new(0, 0),
                    format!("duplicate source binding {:?}", binding.input),
                ));
            }
            if !compiled.inputs.contains(&binding.input)
                || matches!(
                    binding.input,
                    SourceInput::NoteField(_)
                        | SourceInput::LocalParam(_)
                        | SourceInput::Context(
                            perty_script::symbols::Context::Sr
                                | perty_script::symbols::Context::Cr
                                | perty_script::symbols::Context::FirstSample
                        )
                )
            {
                diagnostics.push(Diagnostic::error(
                    Span::new(0, 0),
                    format!(
                        "binding does not name an external source: {:?}",
                        binding.input
                    ),
                ));
            }
        }
        if matches!(domain, ScriptDomain::Control | ScriptDomain::Note)
            && bindings
                .iter()
                .any(|binding| matches!(binding.source, ScriptSource::AudioSignal { .. }))
        {
            diagnostics.push(Diagnostic::error(
                Span::new(0, 0),
                "a Control or Note script cannot read per-sample audio",
            ));
        }
        let mut inputs = Vec::new();
        let mut spans = Vec::new();
        for input in &compiled.inputs {
            let span = source_span(&ast, input);
            let bound = match input {
                SourceInput::NoteField(field) => Some(ProgramInput::NoteField(*field)),
                SourceInput::LocalParam(name) => parameters
                    .iter()
                    .position(|p| p.declaration.name == *name)
                    .and_then(|index| u8::try_from(index).ok())
                    .map(|index| {
                        ProgramInput::Local(crate::node::kernels::ControlIndex::new(index))
                    }),
                SourceInput::Context(perty_script::symbols::Context::Sr) => {
                    Some(ProgramInput::SampleRate)
                }
                SourceInput::Context(perty_script::symbols::Context::Cr) => {
                    Some(ProgramInput::ControlRate)
                }
                SourceInput::Context(perty_script::symbols::Context::FirstSample) => {
                    Some(ProgramInput::FirstSample)
                }
                _ => bindings
                    .iter()
                    .find(|b| &b.input == input)
                    .map(|b| ProgramInput::External(b.source)),
            };
            if let Some(bound) = bound {
                inputs.push(bound);
                spans.push(span);
            } else {
                diagnostics.push(Diagnostic::error(
                    span,
                    format!("unbound script source {input:?}"),
                ));
            }
        }
        if diagnostics.iter().any(Diagnostic::is_error) {
            return Err(diagnostics);
        }
        let work = program_work(identity.node, &compiled.script, &ast);
        let mut layout: Vec<String> = ast
            .states
            .iter()
            .enumerate()
            .map(|(idx, state)| {
                let init = compiled
                    .script
                    .state_inits()
                    .get(idx)
                    .copied()
                    .unwrap_or(0.0);
                format!("{}:{:#010x}", state.name.name, init.to_bits())
            })
            .chain(
                ast.delays
                    .iter()
                    .zip(compiled.script.delays())
                    .map(|(decl, spec)| format!("delay:{}:{}", decl.name.name, spec.len)),
            )
            .chain(compiled.script.code().iter().filter_map(state_layout_entry))
            .collect();
        let _ = &mut layout;
        let program = ScriptProgram {
            domain,
            mono_output: ast
                .outputs
                .iter()
                .any(|output| output.channel == perty_script::ast::OutChannel::Mono),
            identity: staged.clone(),
            code: compiled.script,
            inputs,
            spans,
            logical_inputs: Vec::new(),
            parameters,
            initial_values: BTreeMap::new(),
            source,
            rate,
            work,
            warnings: diagnostics,
            layout,
        };
        *identity = staged;
        Ok(program)
    }
}

impl ScriptProgram {
    /// Replace the sparse table of initial knob values before graph admission.
    ///
    /// Missing active parameters use their source defaults; an empty table
    /// restores all defaults. Retired reservation IDs have no active slot and
    /// are refused. Source declarations, identity and random seeds stay intact.
    #[must_use = "initial values return a staged program that must be admitted"]
    pub fn with_initial_values(
        mut self,
        values: &[(ParameterId, crate::quantities::ParameterValue)],
    ) -> Result<Self, ScriptInitialValueError> {
        let mut initial = BTreeMap::new();
        for &(id, value) in values {
            if initial.contains_key(&id) {
                return Err(ScriptInitialValueError::Duplicate {
                    node: self.node(),
                    parameter: id,
                });
            }
            let parameter = self
                .parameters
                .iter()
                .find(|parameter| parameter.id == id)
                .ok_or(ScriptInitialValueError::Inactive {
                    node: self.node(),
                    parameter: id,
                })?;
            let checked = ScriptDefault::new(value, parameter.default.range()).map_err(|_| {
                ScriptInitialValueError::OutsideRange {
                    node: self.node(),
                    parameter: id,
                }
            })?;
            initial.insert(id, checked);
        }
        self.initial_values = initial;
        Ok(self)
    }

    /// The checked initial value and declared range of an active local knob.
    pub fn initial_value(&self, id: ParameterId) -> Option<ScriptDefault> {
        self.parameters
            .iter()
            .find(|parameter| parameter.id == id)
            .map(|parameter| self.parameter_initial(parameter))
    }

    fn parameter_initial(&self, parameter: &ScriptParameter) -> ScriptDefault {
        self.initial_values
            .get(&parameter.id)
            .copied()
            .unwrap_or(parameter.default)
    }

    pub(crate) fn delay_history_frames(&self) -> usize {
        let samples = self.code.total_delay_samples();
        if samples == 0 {
            return 0;
        }
        let channels = match self.domain {
            ScriptDomain::Audio(layout) => layout.channels().max(1),
            _ => 1,
        };
        samples.div_ceil(channels)
    }

    pub(crate) fn delay_history_bytes(&self) -> u64 {
        let channels = match self.domain {
            ScriptDomain::Audio(layout) => layout.channels().max(1),
            _ => 1,
        };
        (self.delay_history_frames() as u64)
            .saturating_mul(channels as u64)
            .saturating_mul(size_of::<f32>() as u64)
    }

    pub(crate) fn prepared_bytes(&self) -> u64 {
        (size_of::<PreparedScript>() as u64)
            .saturating_add(
                (self.code.code().len() as u64)
                    .saturating_mul(size_of::<perty_script::RegOp>() as u64),
            )
            .saturating_add(
                (self.code.constants().len() as u64).saturating_mul(size_of::<f32>() as u64),
            )
            .saturating_add(
                (self.inputs.len() as u64).saturating_mul(size_of::<PreparedInput>() as u64),
            )
    }

    pub const fn domain(&self) -> ScriptDomain {
        self.domain
    }
    pub const fn node(&self) -> NodeId {
        self.identity.node()
    }
    pub const fn canonical_identity(&self) -> Option<CanonicalScriptIdentity> {
        self.identity.canonical_identity()
    }
    pub fn parameters(&self) -> &[ScriptParameter] {
        &self.parameters
    }
    pub fn warnings(&self) -> &[perty_script::diag::Diagnostic] {
        &self.warnings
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub const fn rate(&self) -> crate::quantities::SampleRate {
        self.rate
    }
    pub fn state_layout(&self) -> &[String] {
        &self.layout
    }
    pub const fn work(&self) -> crate::ir::IrProgram {
        self.work
    }
    pub(crate) fn external_sources(&self) -> impl Iterator<Item = ScriptSource> + '_ {
        self.inputs.iter().filter_map(|input| match *input {
            ProgramInput::External(source) => Some(source),
            _ => None,
        })
    }
    /// Relocate this program's IR node address and all external source node addresses.
    ///
    /// Canonical identity, parameter reservations, seed, and compiled bytecode stay intact.
    #[must_use]
    pub fn remap_nodes(&self, mut map: impl FnMut(NodeId) -> Option<NodeId>) -> Option<Self> {
        let mut copy = self.clone();
        let new_self = map(copy.identity.node())?;
        copy.identity = copy.identity.with_ir_node(new_self);
        copy.work = copy
            .work
            .with_id(crate::ir::ProgramId::new(new_self.as_raw()));
        for input in &mut copy.inputs {
            if let ProgramInput::External(source) = input {
                match source {
                    ScriptSource::Signal { node, .. }
                    | ScriptSource::AudioSignal { node, .. }
                    | ScriptSource::Parameter { node, .. } => {
                        *node = map(*node)?;
                    }
                    ScriptSource::Constant(_) => {}
                }
            }
        }
        Some(copy)
    }
}

/// A stored knob value cannot silently select another parameter or be clamped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ScriptInitialValueError {
    #[error("{node}'s initial parameter table repeats {parameter:?}")]
    Duplicate {
        node: NodeId,
        parameter: ParameterId,
    },
    #[error("{node}'s initial parameter {parameter:?} is not active in this program")]
    Inactive {
        node: NodeId,
        parameter: ParameterId,
    },
    #[error("{node}'s initial parameter {parameter:?} is outside its declared range")]
    OutsideRange {
        node: NodeId,
        parameter: ParameterId,
    },
}

fn source_span(
    ast: &perty_script::ast::Program,
    input: &perty_script::compile::SourceInput,
) -> perty_script::span::Span {
    use perty_script::compile::SourceInput;
    if let SourceInput::Module {
        module,
        instance,
        member,
    } = input
    {
        return ast
            .bindings
            .iter()
            .find(|binding| {
                binding.address.module == *module
                    && binding.address.instance.unwrap_or(1) == *instance
                    && binding.address.member == *member
            })
            .map_or(perty_script::span::Span::new(0, 0), |binding| {
                binding.address.span
            });
    }
    perty_script::span::Span::new(0, 0)
}

fn state_layout_entry(op: &perty_script::RegOp) -> Option<String> {
    use perty_script::RegOp;
    match *op {
        RegOp::Lag { cell, .. } => Some(format!("Lag({cell})")),
        RegOp::Slew { cell, .. } => Some(format!("Slew({cell})")),
        RegOp::Sah { cell, .. } => Some(format!("Sah({cell})")),
        RegOp::Accum { cell, .. } => Some(format!("Accum({cell})")),
        RegOp::AccumReset { cell, .. } => Some(format!("AccumReset({cell})")),
        RegOp::Delta { cell, .. } => Some(format!("Delta({cell})")),
        RegOp::Phasor { cell, .. } => Some(format!("Phasor({cell})")),
        RegOp::PhasorSync { cell, .. } => Some(format!("PhasorSync({cell})")),
        RegOp::Edge { cell, .. } => Some(format!("Edge({cell})")),
        RegOp::Counter { cell, .. } => Some(format!("Counter({cell})")),
        RegOp::RandSmooth { cell, .. } => Some(format!("RandSmooth({cell})")),
        RegOp::Z1 { cell, .. } => Some(format!("Z1({cell})")),
        RegOp::DcBlock { cell, .. } | RegOp::DcBlockFixed { cell, .. } => {
            Some(format!("DcBlock({cell})"))
        }
        RegOp::Pulse { cell, .. } => Some(format!("Pulse({cell})")),
        RegOp::DelayRead { delay, .. } => Some(format!("DelayRead({delay})")),
        RegOp::DelayWrite { delay, .. } => Some(format!("DelayWrite({delay})")),
        RegOp::LoadState { cell, .. } => Some(format!("LoadState({cell})")),
        RegOp::StoreState { cell, .. } => Some(format!("StoreState({cell})")),
        _ => None,
    }
}

fn program_work(
    node: NodeId,
    code: &perty_script::CompiledScript,
    ast: &perty_script::ast::Program,
) -> crate::ir::IrProgram {
    use crate::quantities::{InstructionCount, SlotCount};
    let meta = code.admission();
    let count = |value: usize| SlotCount::measured(u32::try_from(value).unwrap_or(u32::MAX));
    crate::ir::IrProgram::new(
        crate::ir::ProgramId::new(node.as_raw()),
        InstructionCount::measured(u32::from(meta.logical_instructions)),
        SlotCount::measured(u32::from(code.source_count())),
        SlotCount::measured(u32::from(code.state_count())),
        count(usize::from(meta.logical_locals)),
        count(usize::from(meta.max_stack_depth)),
        count(ast.arrays.len()),
        count(ast.arrays.iter().map(|a| a.elements.len()).sum()),
        SlotCount::NONE,
        1,
    )
}

/// A resource position inside one IR, distinct from a program's stable node identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ScriptRef(usize);
impl ScriptRef {
    pub(crate) const fn new(index: usize) -> Self {
        Self(index)
    }
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

/// A prepared program's position inside its owning plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ScriptSlot(usize);
impl ScriptSlot {
    pub(crate) const fn new(index: usize) -> Self {
        Self(index)
    }
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

/// A stable runtime voice within its node's declared instance group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ScriptVoiceId(u32);
impl ScriptVoiceId {
    pub(crate) const ZERO: Self = Self(0);
    pub(crate) const fn new(index: u32) -> Self {
        Self(index)
    }
}

/// Seed after mixing the authored identities; the VM never sees plan positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ScriptSeed(u64);
impl ScriptSeed {
    pub(crate) const fn as_u64(self) -> u64 {
        self.0
    }
    pub(crate) fn for_voice(self, voice: ScriptVoiceId) -> Self {
        Self(crate::hash::splitmix64(
            self.0 ^ u64::from(voice.0) ^ 0x564F_4943_4500_0001,
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum ScriptFault {
    #[error("a Note program requires its qualified authored source owner")]
    NoteSourceRequired,
    #[error("script resource is missing")]
    Missing,
    #[error("script identity belongs to {actual}")]
    WrongNode { actual: NodeId },
    #[error("script was compiled for {compiled}, but the stream uses {stream}")]
    RateMismatch {
        compiled: crate::quantities::SampleRate,
        stream: crate::quantities::SampleRate,
    },
}

impl ScriptProgram {
    pub(crate) fn seed(&self) -> ScriptSeed {
        use crate::hash::splitmix64;
        if let Some(identity) = self.canonical_identity() {
            return identity.seed(self.identity.project_seed());
        }
        let project = splitmix64(self.identity.project_seed.as_u64() ^ 0x5052_4F4A_4543_5401);
        let node = splitmix64(project ^ u64::from(self.node().as_raw()) ^ 0x4E4F_4445_0000_0001);
        ScriptSeed(splitmix64(
            node ^ self.identity.state().as_u64() ^ 0x5354_4154_4500_0001,
        ))
    }
    pub(crate) fn signals(
        &self,
    ) -> impl Iterator<
        Item = (
            NodeId,
            crate::ir::PortId,
            crate::ir::SignalDomain,
            crate::quantities::ChannelLayout,
        ),
    > + '_ {
        self.inputs.iter().filter_map(|input| match input {
            ProgramInput::External(ScriptSource::Signal { node, port }) => Some((
                *node,
                *port,
                crate::ir::SignalDomain::Control,
                crate::quantities::ChannelLayout::Mono,
            )),
            ProgramInput::External(ScriptSource::AudioSignal {
                node, port, layout, ..
            }) => Some((*node, *port, crate::ir::SignalDomain::Audio, *layout)),
            _ => None,
        })
    }
    pub(crate) fn work_for(
        &self,
        evaluations: u32,
        rate: crate::oversampling::InstrumentRate,
    ) -> crate::ir::IrProgram {
        let w = self.work;
        let evaluations = match self.domain {
            ScriptDomain::Control => evaluations,
            ScriptDomain::Note => evaluations,
            ScriptDomain::Audio(_) => evaluations
                .saturating_mul(crate::time::QUANTUM_FRAMES)
                .saturating_mul(u32::from(rate.multiplier())),
        };
        crate::ir::IrProgram::new(
            w.id(),
            w.instructions(),
            w.sources(),
            w.state_slots(),
            w.locals(),
            w.eval_stack_depth(),
            w.arrays(),
            w.array_elements(),
            w.emits(),
            evaluations,
        )
    }
    pub(crate) fn descriptor(&self) -> crate::node::NodeDescriptor<'_> {
        use crate::node::metadata::DescriptorValues;
        let kernel = match self.domain {
            ScriptDomain::Note => crate::node::kernels::NOTE_SCRIPT,
            ScriptDomain::Control => crate::node::kernels::SCRIPT,
            ScriptDomain::Audio(_) => crate::node::kernels::AUDIO_SCRIPT,
        };
        crate::node::NodeDescriptor {
            kernel,
            // ProgramInput is nonzero-sized; its Vec length leaves room for one output.
            ports: DescriptorValues::script(self, self.signals().count() + 1),
            controls: DescriptorValues::script(self, self.parameters.len()),
            in_place_safe: false,
            note_control: None,
        }
    }

    pub(crate) fn next_descriptor_port(
        &self,
        position: &mut usize,
        emitted: &mut usize,
    ) -> Option<crate::validate::PortSpec> {
        use crate::{
            ir::{PortId, SignalDomain},
            quantities::ChannelLayout,
            validate::{PortDirection, PortSpec},
        };
        if *emitted == 0 {
            *emitted = 1;
            let (domain, layout) = match self.domain {
                ScriptDomain::Note => (SignalDomain::Event, ChannelLayout::Mono),
                ScriptDomain::Control => (SignalDomain::Control, ChannelLayout::Mono),
                ScriptDomain::Audio(layout) => (SignalDomain::Audio, layout),
            };
            return Some(PortSpec::new(
                PortId::FIRST,
                PortDirection::Output,
                domain,
                layout,
            ));
        }
        while let Some(input) = self.inputs.get(*position) {
            *position += 1;
            let (domain, layout) = match input {
                ProgramInput::External(ScriptSource::Signal { .. }) => {
                    (SignalDomain::Control, ChannelLayout::Mono)
                }
                ProgramInput::External(ScriptSource::AudioSignal { layout, .. }) => {
                    (SignalDomain::Audio, *layout)
                }
                _ => continue,
            };
            let index = *emitted - 1;
            *emitted += 1;
            return Some(PortSpec::new(
                PortId::new(u16::try_from(index).unwrap_or(u16::MAX)),
                PortDirection::Input,
                domain,
                layout,
            ));
        }
        None
    }

    pub(crate) fn next_descriptor_control<'a>(
        &'a self,
        position: &mut usize,
        _emitted: &mut usize,
    ) -> Option<crate::node::ControlSpec<'a>> {
        use crate::node::{ControlSpec, ModulationLaw, ParameterDefault, Smoothing};
        let index = *position;
        let parameter = self.parameters.get(index)?;
        *position += 1;
        Some(ControlSpec {
            controller: false,
            parameter: parameter.id,
            name: parameter.declaration.name(),
            default: ParameterDefault::ScriptScalar(self.parameter_initial(parameter)),
            law: ModulationLaw::PhysicalLinearAdditive,
            smoothing: Smoothing::None,
            control: crate::node::kernels::ControlIndex::new(
                u8::try_from(index).unwrap_or(u8::MAX),
            ),
            rate: crate::plan::ControlRate::Quantum,
            magnitude: None,
        })
    }
}

mod cost;
pub(crate) mod hot;
pub use cost::{AudioScriptCost, VmWorkUnits};

/// Numeric source binding; names and graph lookup remain off the audio thread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PreparedInput {
    NoteField(perty_script::NoteField),
    Local(crate::node::kernels::ControlIndex),
    Signal(ScriptSignalIndex),
    AudioSignal {
        index: ScriptSignalIndex,
        layout: crate::quantities::ChannelLayout,
        channel: ScriptChannel,
    },
    FirstSample,
    Parameter {
        slot: crate::plan::ParameterSlot,
        read: ParameterRead,
        per_voice: bool,
    },
    Constant(crate::quantities::ParameterValue),
}

/// Immutable executable resource. Only the compiler can construct it.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedScript {
    canonical_identity: Option<CanonicalScriptIdentity>,
    pub(crate) domain: ScriptDomain,
    pub(crate) node: NodeId,
    pub(crate) seed: ScriptSeed,
    pub(crate) initial_sources: [f32; perty_script::MAX_SOURCES],
    mono_output: bool,
    pub(crate) code: perty_script::CompiledScript,
    pub(crate) inputs: Vec<PreparedInput>,
}

impl PreparedScript {
    pub(crate) fn storage_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, crate::compile::storage::PreparationStorageError>
    {
        use crate::compile::storage::{PreparationStage, PreparationStorageError, StorageContext};
        let s = StorageContext::new(PreparationStage::Finalization);
        let mut bytes = s.bytes::<PreparedInput>(self.inputs.capacity())?;
        let layouts = self
            .code
            .storage_layouts()
            .ok_or(PreparationStorageError::Layout {
                stage: PreparationStage::Finalization,
            })?;
        for layout in layouts {
            let n = u64::try_from(layout.size())
                .map(crate::quantities::PreparedBytes::measured)
                .map_err(|_| PreparationStorageError::Layout {
                    stage: PreparationStage::Finalization,
                })?;
            bytes = s.add(bytes, n)?;
        }
        Ok(bytes)
    }

    pub const fn canonical_identity(&self) -> Option<CanonicalScriptIdentity> {
        self.canonical_identity
    }
    #[cfg(test)]
    pub(crate) fn dynamic_bytes_held(&self) -> usize {
        self.inputs.capacity() * size_of::<PreparedInput>()
            + std::mem::size_of_val(self.code.code())
            + std::mem::size_of_val(self.code.constants())
    }
}

/// Explicit parameter layers sampled on the fixed quantum clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterLayers {
    pub(crate) base: crate::quantities::ParameterValue,
    pub(crate) automated: crate::quantities::ParameterValue,
    pub(crate) previous: crate::quantities::ParameterValue,
}

/// Resources borrowed from the admitted plan and its renderer.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScriptResources<'a> {
    pub programs: &'a [PreparedScript],
    pub parameters: &'a [ParameterLayers],
}

#[cfg(test)]
mod preparation_original;
#[cfg(test)]
mod preparation_tests;

impl ScriptProgram {
    pub(crate) fn preparation_backing_bound(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, crate::compile::storage::PreparationStorageError>
    {
        let s = crate::compile::storage::StorageContext::new(
            crate::compile::storage::PreparationStage::Finalization,
        );
        s.add(
            s.add(
                s.bytes::<PreparedInput>(self.inputs.len())?,
                s.bytes::<perty_script::RegOp>(self.code.code().len())?,
            )?,
            s.bytes::<f32>(self.code.constants().len())?,
        )
    }
    pub(crate) fn prepare(
        &self,
        ir: &crate::ir::GraphIr,
        plan: &crate::plan::CompiledPlan,
    ) -> Result<PreparedScript, crate::diagnostics::CompileError> {
        use crate::{diagnostics::CompileError, quantities::ParameterValue};
        let mut signal = 0_u8;
        let storage = crate::compile::storage::StorageContext::new(
            crate::compile::storage::PreparationStage::Finalization,
        );
        let mut inputs = storage.reserve(self.inputs.len(), "Script inputs")?;
        for (input, span) in self.inputs.iter().zip(&self.spans) {
            let fault = |reason| CompileError::ScriptBinding {
                node: self.node(),
                span: *span,
                reason,
            };
            let prepared = match *input {
                ProgramInput::Local(index) => PreparedInput::Local(index),
                ProgramInput::NoteField(field) => PreparedInput::NoteField(field),
                ProgramInput::FirstSample => PreparedInput::FirstSample,
                ProgramInput::SampleRate => PreparedInput::Constant(
                    ParameterValue::new(self.rate.as_f32())
                        .map_err(|_| fault(ScriptBindingFault::InvalidRate))?,
                ),
                ProgramInput::ControlRate => PreparedInput::Constant(
                    ParameterValue::new(
                        plan.sample_rate().as_f32() / f32::from(crate::time::QUANTUM_FRAMES as u16),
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
                    let per_voice = ir
                        .scope_of(node)
                        .is_some_and(crate::ir::ExecutionScope::is_voice);
                    if per_voice
                        && !ir
                            .scope_of(self.node())
                            .is_some_and(crate::ir::ExecutionScope::is_voice)
                    {
                        return Err(fault(ScriptBindingFault::Scope { source_node: node }));
                    }
                    PreparedInput::Parameter {
                        slot,
                        read,
                        per_voice,
                    }
                }
            };
            storage.push(&mut inputs, prepared, "Script inputs")?;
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
            code: self.code.clone_with_backings(
                storage.copy(self.code.code(), "Script bytecode")?,
                storage.copy(self.code.constants(), "Script constants")?,
            ),
            inputs,
        })
    }
}

/// Source-level binding refusal, retaining the authored span without runtime names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ScriptBindingFault {
    #[error("source {source_node} is not declared")]
    MissingNode { source_node: NodeId },
    #[error("source {source_node}.{port} is not a mono control output")]
    Signal {
        source_node: NodeId,
        port: crate::ir::PortId,
    },
    #[error("source {source_node}.{port} does not match the declared audio layout/channel")]
    AudioSignal {
        source_node: NodeId,
        port: crate::ir::PortId,
    },
    #[error("source {source_node} closes an algebraic dependency cycle")]
    Cycle { source_node: NodeId },
    #[error("source {source_node}.{parameter} is not a declared parameter")]
    MissingParameter {
        source_node: NodeId,
        parameter: ParameterId,
    },
    #[error("source {source_node} does not match required logical identity {expected:?}")]
    LogicalIdentity {
        source_node: NodeId,
        expected: LogicalNodeIdentity,
    },
    #[error("source {source_node} does not match required semantic node kind {expected:?}")]
    LogicalKind {
        source_node: NodeId,
        expected: crate::node::NodeKindId,
    },
    #[error("source {source_node} cannot be read from this scope")]
    Scope { source_node: NodeId },
    #[error("the evaluation rate is invalid")]
    InvalidRate,
}

impl ScriptProgram {
    pub(crate) fn validate_bindings(
        &self,
        ir: &crate::ir::GraphIr,
        stream: crate::quantities::ChannelLayout,
    ) -> Result<(), crate::diagnostics::CompileError> {
        use crate::{ir::SignalDomain, validate::PortDirection};
        if self.domain == ScriptDomain::Note
            && !matches!(
                ir.scope_of(self.node()),
                Some(
                    crate::ir::ExecutionScope::Global
                        | crate::ir::ExecutionScope::InstrumentInstance
                )
            )
        {
            return Err(crate::diagnostics::CompileError::ScriptBinding {
                node: self.node(),
                span: perty_script::span::Span::new(0, 0),
                reason: ScriptBindingFault::Scope {
                    source_node: self.node(),
                },
            });
        }

        for (index, (input, span)) in self.inputs.iter().zip(&self.spans).enumerate() {
            let ProgramInput::External(binding) = *input else {
                continue;
            };
            let fault = |reason| crate::diagnostics::CompileError::ScriptBinding {
                node: self.node(),
                span: *span,
                reason,
            };
            let source_node = match binding {
                ScriptSource::Signal { node, port } => {
                    let Some(source) = ir.node(node) else {
                        return Err(fault(ScriptBindingFault::MissingNode { source_node: node }));
                    };
                    let ports = ir.port_specs(source.kind(), stream);
                    if !ports.iter().any(|p| {
                        p.id() == port
                            && p.direction() == PortDirection::Output
                            && p.domain() == SignalDomain::Control
                            && p.layout() == crate::quantities::ChannelLayout::Mono
                    }) {
                        return Err(fault(ScriptBindingFault::Signal {
                            source_node: node,
                            port,
                        }));
                    }
                    node
                }
                ScriptSource::AudioSignal {
                    node,
                    port,
                    layout,
                    channel,
                } => {
                    let Some(source) = ir.node(node) else {
                        return Err(fault(ScriptBindingFault::MissingNode { source_node: node }));
                    };
                    if channel.index() >= layout.channels()
                        || !ir.port_specs(source.kind(), stream).iter().any(|p| {
                            p.id() == port
                                && p.direction() == PortDirection::Output
                                && p.domain() == SignalDomain::Audio
                                && p.layout() == layout
                        })
                    {
                        return Err(fault(ScriptBindingFault::AudioSignal {
                            source_node: node,
                            port,
                        }));
                    }
                    node
                }
                ScriptSource::Parameter {
                    node, parameter, ..
                } => {
                    if !ir
                        .node(node)
                        .and_then(|node| ir.descriptor(node.kind()))
                        .is_some_and(|descriptor| {
                            descriptor.controls.iter().any(|control| {
                                control.parameter == parameter && control.law.admits_writes()
                            })
                        })
                    {
                        return Err(fault(ScriptBindingFault::MissingParameter {
                            source_node: node,
                            parameter,
                        }));
                    }
                    node
                }
                ScriptSource::Constant(_) => continue,
            };
            if let Some(expected) = self.logical_inputs.get(index).copied().flatten() {
                let source = ir.node(source_node);
                let actual = source.and_then(crate::ir::IrNode::logical_identity);
                if actual != Some(expected.identity) {
                    return Err(fault(ScriptBindingFault::LogicalIdentity {
                        source_node,
                        expected: expected.identity,
                    }));
                }
                if source.and_then(|node| crate::node::kind_id(node.kind())) != Some(expected.kind)
                {
                    return Err(fault(ScriptBindingFault::LogicalKind {
                        source_node,
                        expected: expected.kind,
                    }));
                }
            }
            if let (Some(source), Some(target)) =
                (ir.scope_of(source_node), ir.scope_of(self.node()))
                && !crate::validate::scope_read_allowed(source, target)
            {
                return Err(fault(ScriptBindingFault::Scope { source_node }));
            }
        }
        Ok(())
    }
}

pub(crate) fn cycle_diagnostic(
    ir: &crate::ir::GraphIr,
    cycle: &[NodeId],
) -> Option<crate::diagnostics::CompileError> {
    for (index, node) in cycle.iter().enumerate() {
        let Some(program) = ir.scripts().iter().find(|program| program.node() == *node) else {
            continue;
        };
        let source_node = *cycle.get(
            index
                .checked_sub(1)
                .unwrap_or(cycle.len().saturating_sub(1)),
        )?;
        let Some(span) = program.inputs.iter().zip(&program.spans).find_map(|(input, span)| {
            matches!(input, ProgramInput::External(ScriptSource::Signal { node, .. } | ScriptSource::AudioSignal { node, .. }) if *node == source_node).then_some(*span)
        }) else { continue; };
        return Some(crate::diagnostics::CompileError::ScriptBinding {
            node: *node,
            span,
            reason: ScriptBindingFault::Cycle { source_node },
        });
    }
    None
}

/// Position in the program's declared signal-input interface, distinct from a knob index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(crate) struct ScriptSignalIndex(u8);
impl ScriptSignalIndex {
    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }
}

#[cfg(test)]
mod seed_tests;

#[cfg(test)]
mod initial_value_tests;

#[cfg(test)]
mod metadata_original;
#[cfg(test)]
mod metadata_tests;
