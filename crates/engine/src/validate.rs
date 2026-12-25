//! Graph validation: what a plan must satisfy before anything is lowered.
//!
//! Phase 1 checked what its lowering happened to read — one output node, the first
//! output port, one edge into it — and everything else compiled. Phase 2 makes the
//! rules explicit and checks them against a **declared port table**, so that a plan
//! is refused where it is wrong rather than rendered silent where it is unreadable.
//!
//! The master plan's Phase 2 work list names the rules: node and port existence,
//! direction and signal-domain compatibility, channel-layout compatibility, a
//! one-source fan-in policy, cycle detection, and required-output validation.
//!
//! # What a diagnostic must carry
//!
//! Each failure class names what a reader can act on, and they are not the same
//! fields. A cable error names the edge, both endpoints, and both mismatched values;
//! a fan-in violation names the destination port and the competing edges; a cycle
//! names the edge that closes it and the node it re-enters; a missing output names
//! the plan and how many sources it stranded. `HOST-INV-007`'s shape — a field, two
//! amounts, an authored object — belongs to *resource* refusals and is not this.
//!
//! # Where it runs
//!
//! **Before every admission check and before lowering.** A preflight report is built
//! ahead of it, because a refusal has to carry one, but nothing is *decided* from that
//! report until this pass has run. P02-T004 moved validation there:
//! the arena's size is a function of the *assignment*, so a report built before
//! lowering could only state an upper bound, and an upper bound refuses plans that fit.
//! A plan refused here still carries a report — `HOST-INV-006` admits no exception —
//! and it is the one case whose arena row is that upper bound, because no assignment
//! exists to describe.

mod storage;
pub use storage::{
    ValidationEntries, ValidationStorageError, ValidationStorageQuote, ValidationStorageShape,
};

use crate::diagnostics::{CompileError, CompileWarning};
use crate::ir::{EdgeId, ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use crate::quantities::{ChannelLayout, EventCount, NodeCount};

/// Which way a signal crosses a port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortDirection {
    /// The node consumes the signal.
    Input,
    /// The node produces the signal.
    Output,
}

impl std::fmt::Display for PortDirection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input => f.write_str("input"),
            Self::Output => f.write_str("output"),
        }
    }
}

/// How many cables one input port takes.
///
/// `SOUND-INV-007` refuses fan-in, and `SOUND-INV-031` names the one exception: a port
/// that declares it. Every cable into such a port is summed by scheduled operations the
/// compiler inserts, so the kernel behind it still reads one region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanIn {
    /// One source, the rule; a second edge is refused by name.
    One,
    /// Any number of sources, summed linearly in float before the kernel reads them.
    Summed,
}

/// One port a node kind declares.
///
/// The layout is a property of the **port**, never of the buffer it is assigned:
/// ADR-0002 clause 2 makes an arena buffer always mono, so a stereo port occupies
/// two of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PortSpec {
    id: PortId,
    direction: PortDirection,
    domain: SignalDomain,
    layout: ChannelLayout,
    fan_in: FanIn,
}

impl PortSpec {
    /// Declare a port taking one cable.
    pub const fn new(
        id: PortId,
        direction: PortDirection,
        domain: SignalDomain,
        layout: ChannelLayout,
    ) -> Self {
        Self {
            id,
            direction,
            domain,
            layout,
            fan_in: FanIn::One,
        }
    }

    /// Declare an input port whose cables are summed (`SOUND-INV-031`).
    pub const fn summing(id: PortId, domain: SignalDomain, layout: ChannelLayout) -> Self {
        Self {
            id,
            direction: PortDirection::Input,
            domain,
            layout,
            fan_in: FanIn::Summed,
        }
    }

    /// How many cables the port takes.
    pub const fn fan_in(self) -> FanIn {
        self.fan_in
    }

    /// The port's identity within its node.
    pub const fn id(self) -> PortId {
        self.id
    }

    /// Which way the signal crosses it.
    pub const fn direction(self) -> PortDirection {
        self.direction
    }

    /// What kind of signal it carries.
    pub const fn domain(self) -> SignalDomain {
        self.domain
    }

    /// The channel layout it carries.
    pub const fn layout(self) -> ChannelLayout {
        self.layout
    }
}

/// What the compiler must insert on an edge for it to be legal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conversion {
    /// One mono signal written to every channel of a wider port.
    ///
    /// ADR-0002 clause 6: the only implicit conversion this phase inserts, and it is
    /// a *declared* operation in the schedule rather than something lowering does
    /// quietly. The reverse — stereo into mono — is refused, because picking a
    /// down-mix law would make a product decision by accident.
    MonoToStereo,
}

impl std::fmt::Display for Conversion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MonoToStereo => f.write_str("mono-to-stereo duplication"),
        }
    }
}

/// One edge that needs a conversion, resolved at validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct EdgeConversion {
    /// The edge.
    pub edge: EdgeId,
    /// What it needs.
    pub conversion: Conversion,
}

/// A graph that passed validation, with what the next stage needs from the pass.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct Validated {
    order: Vec<NodeId>,
    conversions: Vec<EdgeConversion>,
    warnings: Vec<CompileWarning>,
}

impl Validated {
    /// Actual owned backing; excludes this inline record and the input graph.
    pub fn storage_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, ValidationStorageError> {
        storage::add(
            storage::add(
                storage::bytes::<NodeId>(self.order.capacity())?,
                storage::bytes::<EdgeConversion>(self.conversions.capacity())?,
            )?,
            storage::bytes::<CompileWarning>(self.warnings.capacity())?,
        )
    }

    /// The nodes in an execution order: every node appears after all of its sources.
    ///
    /// The order is a **function of node identity**, not of declaration position:
    /// nodes are visited in ascending identity, so reordering the node list cannot
    /// change the schedule. That is what keeps a render digest comparable across two
    /// compilations of the same plan, which ADR-0005 clause 3 requires of the arena
    /// assignment computed from it.
    pub fn order(&self) -> &[NodeId] {
        &self.order
    }

    /// The edges whose legality depends on an inserted conversion.
    pub fn conversions(&self) -> &[EdgeConversion] {
        &self.conversions
    }

    /// Findings that do not refuse the plan.
    pub fn warnings(&self) -> &[CompileWarning] {
        &self.warnings
    }
}

/// Everything the passes need, indexed once.
///
/// Built because the naive form is **quadratic**: scanning every edge for every node
/// is fine for the five-node fixtures in the tests and is not fine for a plan near
/// `max_nodes` — 16 384 nodes against 65 536 edges is a billion comparisons for a
/// graph the profile explicitly admits. Compilation happens off the audio thread, so
/// hashing and allocating here are allowed; taking a billion steps is not, because a
/// compiler nobody can wait for is a compiler nobody uses.
#[derive(Debug, Clone, Copy)]
struct CableAdjacency {
    source: NodeId,
    target: (NodeId, PortId),
    position: usize,
}
#[derive(Debug, Clone, Copy)]
struct IncomingCable {
    target: (NodeId, PortId),
    position: usize,
}
#[derive(Debug, Clone, Copy)]
struct ModulationAdjacency {
    source: NodeId,
    target: NodeId,
    position: usize,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Unvisited,
    OnStack,
    Done,
}
struct Index<'a> {
    ir: &'a GraphIr,
    position: Vec<(NodeId, usize)>,
    ports: Vec<crate::node::metadata::DescriptorValues<'a, PortSpec>>,
    outgoing: Vec<CableAdjacency>,
    incoming: Vec<IncomingCable>,
    outgoing_modulations: Vec<ModulationAdjacency>,
}
impl<'a> Index<'a> {
    fn build(ir: &'a GraphIr, stream: ChannelLayout) -> Result<Self, ValidationStorageError> {
        let mut position = storage::reserve(ir.nodes().len(), "node identity index")?;
        let mut ports = storage::reserve(ir.nodes().len(), "node port views")?;
        for (slot, node) in ir.nodes().iter().enumerate() {
            storage::push(&mut position, (node.id(), slot), "node identity index")?;
            storage::push(
                &mut ports,
                ir.port_specs(node.kind(), stream),
                "node port views",
            )?;
        }
        position.sort_unstable_by_key(|(id, _)| *id);
        let mut out = Self {
            ir,
            position,
            ports,
            outgoing: storage::reserve(ir.edges().len(), "outgoing cables")?,
            incoming: storage::reserve(ir.edges().len(), "incoming cables")?,
            outgoing_modulations: storage::reserve(ir.modulations().len(), "outgoing modulations")?,
        };
        for (position, edge) in ir.edges().iter().enumerate() {
            storage::push(
                &mut out.incoming,
                IncomingCable {
                    target: edge.to(),
                    position,
                },
                "incoming cables",
            )?;
            if out.slot(edge.from().0).is_some() {
                storage::push(
                    &mut out.outgoing,
                    CableAdjacency {
                        source: edge.from().0,
                        target: edge.to(),
                        position,
                    },
                    "outgoing cables",
                )?;
            }
        }
        out.outgoing
            .sort_unstable_by_key(|entry| (entry.source, entry.target, entry.position));
        out.incoming
            .sort_unstable_by_key(|entry| (entry.target, entry.position));
        for (position, edge) in ir.modulations().iter().enumerate() {
            if out.slot(edge.source_node()).is_some() {
                storage::push(
                    &mut out.outgoing_modulations,
                    ModulationAdjacency {
                        source: edge.source_node(),
                        target: edge.target().0,
                        position,
                    },
                    "outgoing modulations",
                )?;
            }
        }
        out.outgoing_modulations
            .sort_unstable_by_key(|entry| (entry.source, entry.target, entry.position));
        Ok(out)
    }
    fn slot(&self, id: NodeId) -> Option<usize> {
        self.position
            .binary_search_by_key(&id, |(key, _)| *key)
            .ok()
            .and_then(|i| self.position.get(i))
            .map(|(_, slot)| *slot)
    }
    fn node(&self, id: NodeId) -> Option<&crate::ir::IrNode> {
        self.slot(id).and_then(|i| self.ir.nodes().get(i))
    }
    fn incoming(&self, target: (NodeId, PortId)) -> &[IncomingCable] {
        let start = self.incoming.partition_point(|entry| entry.target < target);
        let end = self
            .incoming
            .partition_point(|entry| entry.target <= target);
        self.incoming.get(start..end).unwrap_or(&[])
    }
    fn cables(&self, source: NodeId) -> &[CableAdjacency] {
        let start = self.outgoing.partition_point(|entry| entry.source < source);
        let end = self
            .outgoing
            .partition_point(|entry| entry.source <= source);
        self.outgoing.get(start..end).unwrap_or(&[])
    }
    fn modulations(&self, source: NodeId) -> &[ModulationAdjacency] {
        let start = self
            .outgoing_modulations
            .partition_point(|entry| entry.source < source);
        let end = self
            .outgoing_modulations
            .partition_point(|entry| entry.source <= source);
        self.outgoing_modulations.get(start..end).unwrap_or(&[])
    }
    fn source_of(&self, target: (NodeId, PortId)) -> Option<NodeId> {
        self.incoming(target)
            .first()
            .and_then(|entry| self.ir.edges().get(entry.position))
            .map(|edge| edge.from().0)
    }
    fn port(&self, node: NodeId, id: PortId, direction: PortDirection) -> Option<PortSpec> {
        self.specs(node)?
            .iter()
            .find(|spec| spec.id() == id && spec.direction() == direction)
    }
    fn declares_port(&self, node: NodeId, id: PortId) -> bool {
        self.specs(node)
            .is_some_and(|specs| specs.iter().any(|spec| spec.id() == id))
    }
    fn specs(&self, node: NodeId) -> Option<crate::node::metadata::DescriptorValues<'a, PortSpec>> {
        self.slot(node)
            .and_then(|slot| self.ports.get(slot))
            .copied()
    }
}

/// Check structural graph rules with bounded cold storage, without admitting a plan.
/// The surrounding compiler separately returns its resource report.
pub fn validate(ir: &GraphIr, stream: ChannelLayout) -> Result<Validated, CompileError> {
    crate::ir::voice_groups::validate(ir)?;
    // The two per-producer declaration rules, before anything is summed. An aggregate built
    // from a declaration that contradicts itself would be checked against the profile and
    // could pass, so the contradiction has to be caught first — and the caller told which
    // producer it was, which a sum cannot say.
    let mut first_compiled: Option<usize> = None;
    for (index, producer) in ir.declarations().note_producers.iter().enumerate() {
        if producer.compiled {
            if let Some(first) = first_compiled {
                return Err(CompileError::SecondCompiledProducer {
                    first,
                    second: index,
                });
            }
            first_compiled = Some(index);
        }
        if producer.compiled && producer.simultaneous_holds > EventCount::NONE {
            return Err(CompileError::CompiledProducerDeclaresHold {
                index,
                holds: producer.simultaneous_holds,
            });
        }
        if u64::from(producer.simultaneous_holds.get())
            > u64::from(producer.simultaneous_notes.get())
        {
            return Err(CompileError::ProducerHoldsExceedNotes {
                index,
                holds: producer.simultaneous_holds,
                notes: producer.simultaneous_notes,
            });
        }
    }

    // ADR-0046 clause 5's authored sources, linked to clause 6's hold partition. A source's
    // envelopes are summed against the shares further down; these three rules are what make
    // that sum meaningful, and they run here for the same reason the producer rules above do
    // — a declaration that contradicts itself must not reach an aggregate that could pass.
    //
    // **The link is the point.** An earlier attempt at this type carried the envelopes and
    // no producer reference, and an independent review found the hole: nothing tied a source
    // to the `note_producers` entry holding its entitlement, so a source could declare holds
    // that no partition had granted and the compiler could not tell.
    let _quote = ValidationStorageQuote::for_graph(ir)?;
    let mut holds_by_producer =
        storage::reserve(ir.declarations().note_producers.len(), "authored holds")?;
    for _ in &ir.declarations().note_producers {
        storage::push(&mut holds_by_producer, 0_u64, "authored holds")?;
    }
    for (index, source) in ir.declarations().authored_sources.iter().enumerate() {
        // A producer's position in the declaration *is* its `ProducerId`, which is the same
        // numbering the identity ranges and hold entitlements are carried in.
        let Some(producer) = ir
            .declarations()
            .note_producers
            .get(source.producer.as_u16() as usize)
        else {
            return Err(CompileError::AuthoredSourceProducerUnknown {
                index,
                producer: source.producer,
            });
        };
        if producer.compiled {
            return Err(CompileError::AuthoredSourceProducerCompiled {
                index,
                producer: source.producer,
            });
        }
        // **Accumulated, not compared one at a time.** Several authored sources may name the
        // same producer, and ADR-0046 clause 6 partitions entitlements per *producer*, not
        // per source: two sources that each fit could together spend more holds than the one
        // entitlement they share. This is the same rule the destination aggregate below
        // follows, and checking it per source instead was a hole in this function's first
        // draft — a plan with two three-hold sources against a four-hold producer passed.
        let spent = holds_by_producer
            .get_mut(usize::from(source.producer.as_u16()))
            .ok_or(ValidationStorageError::Capacity("authored holds"))?;
        *spent = spent.saturating_add(u64::from(source.simultaneous_holds.get()));
        if *spent > u64::from(producer.simultaneous_holds.get()) {
            return Err(CompileError::AuthoredSourceHoldsAboveEntitlement {
                index,
                producer: source.producer,
                holds: crate::quantities::EventCount::measured(
                    u32::try_from(*spent).unwrap_or(u32::MAX),
                ),
                entitlement: producer.simultaneous_holds,
            });
        }
    }

    for program in ir.scripts() {
        program.validate_bindings(ir, stream)?;
    }
    let index = Index::build(ir, stream)?;
    let mut conversions = storage::reserve(ir.edges().len(), "edge conversions")?;

    for edge in ir.edges() {
        let (source_node, source_port) = edge.from();
        let (target_node, target_port) = edge.to();

        // Existence and direction, in that order: a port that exists in the other
        // direction is a different mistake from one that does not exist, and saying
        // so is the difference between "check your cable" and "check your node".
        let Some(source) = index.port(source_node, source_port, PortDirection::Output) else {
            return Err(if index.declares_port(source_node, source_port) {
                CompileError::PortDirection {
                    edge: edge.id(),
                    node: source_node,
                    port: source_port,
                    needed: PortDirection::Output,
                    other_node: target_node,
                    other_port: target_port,
                }
            } else {
                CompileError::UnknownPort {
                    edge: edge.id(),
                    node: source_node,
                    port: source_port,
                    needed: PortDirection::Output,
                }
            });
        };
        let Some(target) = index.port(target_node, target_port, PortDirection::Input) else {
            return Err(if index.declares_port(target_node, target_port) {
                CompileError::PortDirection {
                    edge: edge.id(),
                    node: target_node,
                    port: target_port,
                    needed: PortDirection::Input,
                    other_node: source_node,
                    other_port: source_port,
                }
            } else {
                CompileError::UnknownPort {
                    edge: edge.id(),
                    node: target_node,
                    port: target_port,
                    needed: PortDirection::Input,
                }
            });
        };

        // The edge declares a domain too, and all three have to agree. An edge that
        // says `Control` between two audio ports is a plan that means something the
        // compiler cannot deliver.
        if source.domain() != target.domain() || edge.domain() != source.domain() {
            return Err(CompileError::DomainMismatch {
                edge: edge.id(),
                source_node,
                source_port,
                source_domain: source.domain(),
                target_node,
                target_port,
                target_domain: target.domain(),
                declared: edge.domain(),
            });
        }

        if let (Some(source_scope), Some(target_scope)) =
            (ir.scope_of(source_node), ir.scope_of(target_node))
            && distinct_voice_scopes(source_scope, target_scope)
        {
            return Err(CompileError::VoiceScopeCableCrossing {
                edge: edge.id(),
                source_node,
                source_scope,
                target_node,
                target_scope,
            });
        }

        match (source.layout(), target.layout()) {
            (a, b) if a == b => {}
            (ChannelLayout::Mono, ChannelLayout::Stereo) => storage::push(
                &mut conversions,
                EdgeConversion {
                    edge: edge.id(),
                    conversion: Conversion::MonoToStereo,
                },
                "edge conversions",
            )?,
            (source_layout, target_layout) => {
                return Err(CompileError::LayoutMismatch {
                    edge: edge.id(),
                    source_node,
                    source_port,
                    source_layout,
                    target_node,
                    target_port,
                    target_layout,
                });
            }
        }
    }

    for node in ir.nodes() {
        if matches!(node.kind(), crate::ir::IrNodeKind::NoteSource { .. })
            && !node.scope().is_voice()
        {
            return Err(CompileError::NoteSourceOutsideVoice {
                node: node.id(),
                scope: node.scope(),
            });
        }
        // `P08-S001`: a mix channel is per instrument and a sum runs once; the voice sum
        // seeds its region with a mono copy, so a stereo per-instance output would not be
        // summed as written. An independent read built a two-voice channel and found the
        // second voice's controls landing on inserted steps; both kinds are refused here.
        if node.scope().is_voice()
            && matches!(
                node.kind(),
                crate::ir::IrNodeKind::Channel { .. }
                    | crate::ir::IrNodeKind::Mix
                    | crate::ir::IrNodeKind::Send { .. }
                    | crate::ir::IrNodeKind::PostFaderSend { .. }
            )
        {
            return Err(CompileError::MixerNodeInVoiceScope { node: node.id() });
        }
    }
    mixer_scopes(ir, &index)?;
    modulations(ir, &index)?;
    fan_in(ir, &index)?;
    feedback_boundaries(ir)?;
    let order = topological_order(&index)?;
    let warnings = outputs(ir)?;

    Ok(Validated {
        order,
        conversions,
        warnings,
    })
}

/// How far from the plan's root a scope runs: the master plan's hierarchy, global outermost
/// and voice innermost. A modulation may broadcast outward-to-inward and not the reverse.
pub(crate) const fn scope_depth(scope: ExecutionScope) -> u8 {
    match scope {
        ExecutionScope::Global => 0,
        ExecutionScope::Bus(_) => 1,
        ExecutionScope::Channel(_) => 2,
        ExecutionScope::InstrumentInstance => 3,
        ExecutionScope::Voice | ExecutionScope::InstrumentVoice(_) => 4,
    }
}

fn distinct_voice_scopes(source: ExecutionScope, target: ExecutionScope) -> bool {
    source.is_voice() && target.is_voice() && source != target
}

/// Values may broadcast inward, but cannot cross from one instrument's voice
/// scope into another merely because both have the same hierarchy depth.
pub(crate) fn scope_read_allowed(source: ExecutionScope, target: ExecutionScope) -> bool {
    scope_depth(source) <= scope_depth(target) && !distinct_voice_scopes(source, target)
}

/// `SOUND-INV-027`'s rules over every modulation edge, in edge order.
///
/// Each refusal names what a reader can act on: the edge, the node, and the port,
/// parameter, unit or scope that was wrong. The source rules come first because a source
/// that cannot be read makes the target rules moot; the random-shape rule runs over every
/// LFO whether or not an edge reads it, since the seed is the node's problem, not the
/// edge's.
fn modulations(ir: &GraphIr, index: &Index<'_>) -> Result<(), CompileError> {
    for node in ir.nodes() {
        if let IrNodeKind::Lfo { waveform, seed, .. } = node.kind()
            && waveform.needs_seed()
            && seed.is_none()
        {
            return Err(CompileError::SeedlessRandomWaveform {
                node: node.id(),
                waveform,
            });
        }
    }
    for modulation in ir.modulations() {
        let (target_node, parameter) = modulation.target();
        let source_node = match modulation.source_kind() {
            crate::ir::IrModulationSource::Signal {
                node: source_node,
                port: source_port,
                timing,
            } => {
                let Some(source) = index.port(source_node, source_port, PortDirection::Output)
                else {
                    return Err(CompileError::ModulationUnknownPort {
                        modulation: modulation.id(),
                        node: source_node,
                        port: source_port,
                    });
                };
                if source.domain() != SignalDomain::Control {
                    return Err(CompileError::ModulationSourceNotControl {
                        modulation: modulation.id(),
                        node: source_node,
                        port: source_port,
                        domain: source.domain(),
                    });
                }
                if timing == crate::ir::ModulationTiming::CurrentQuantum {
                    // The source is evaluated ahead of the quantum's positioned writes, so it may
                    // neither consume a buffer the main walk writes nor a control those writes place.
                    let ahead = ir
                        .node(source_node)
                        .and_then(|node| ir.descriptor(node.kind()));
                    let runs_ahead = ahead.as_ref().is_some_and(|descriptor| {
                        descriptor.ports.iter().all(|port| {
                            port.direction() == PortDirection::Output
                                || port.domain() == SignalDomain::Control
                        }) && descriptor
                            .controls
                            .iter()
                            .all(|spec| spec.rate == crate::plan::ControlRate::Quantum)
                    });
                    if !runs_ahead {
                        return Err(CompileError::ModulationSourceNotAhead {
                            modulation: modulation.id(),
                            node: source_node,
                        });
                    }
                    // A voice-scope source read outside its scope by a cable would be summed there, and
                    // the sum's steps would land in the pre-pass beyond a steal's fade. Refused by name.
                    if ir
                        .scope_of(source_node)
                        .is_some_and(ExecutionScope::is_voice)
                        && ir.edges().iter().any(|edge| {
                            edge.from().0 == source_node
                                && !ir
                                    .scope_of(edge.to().0)
                                    .is_some_and(ExecutionScope::is_voice)
                        })
                    {
                        return Err(CompileError::ModulationSourceReadOutsideScope {
                            modulation: modulation.id(),
                            node: source_node,
                        });
                    }
                }
                source_node
            }
            crate::ir::IrModulationSource::Parameter {
                node: source_node,
                parameter: source_param,
                ..
            } => {
                let Some(source_spec) = ir
                    .node(source_node)
                    .and_then(|node| ir.descriptor(node.kind()))
                    .and_then(|descriptor| {
                        descriptor
                            .controls
                            .iter()
                            .find(|spec| spec.parameter == source_param)
                    })
                else {
                    return Err(CompileError::ModulationUnknownParameter {
                        modulation: modulation.id(),
                        node: source_node,
                        parameter: source_param,
                    });
                };
                if !source_spec.law.admits_writes() {
                    return Err(CompileError::ModulationSourceNotReadable {
                        modulation: modulation.id(),
                        node: source_node,
                        parameter: source_param,
                    });
                }
                source_node
            }
        };
        let Some(spec) = ir
            .node(target_node)
            .and_then(|node| ir.descriptor(node.kind()))
            .and_then(|descriptor| {
                descriptor
                    .controls
                    .iter()
                    .find(|spec| spec.parameter == parameter)
            })
        else {
            return Err(CompileError::ModulationUnknownParameter {
                modulation: modulation.id(),
                node: target_node,
                parameter,
            });
        };
        let Some(expected) = spec.law.depth_unit() else {
            return Err(CompileError::ModulationTargetNotModulatable {
                modulation: modulation.id(),
                node: target_node,
                parameter,
            });
        };
        if modulation.depth().unit() != expected {
            return Err(CompileError::ModulationUnitMismatch {
                modulation: modulation.id(),
                node: target_node,
                parameter,
                declared: modulation.depth().unit(),
                law: spec.law,
                expected,
            });
        }
        let (Some(source_scope), Some(target_scope)) =
            (ir.scope_of(source_node), ir.scope_of(target_node))
        else {
            continue;
        };
        if !scope_read_allowed(source_scope, target_scope) {
            return Err(CompileError::ModulationScopeCrossing {
                modulation: modulation.id(),
                source_node,
                source_scope,
                target_node,
                target_scope,
            });
        }
    }
    for node in ir
        .nodes()
        .iter()
        .filter(|node| ir.is_modulation_source(node.id()))
    {
        let ahead = ir.descriptor(node.kind()).is_some_and(|descriptor| {
            descriptor.ports.iter().all(|port| {
                port.direction() == PortDirection::Output || port.domain() == SignalDomain::Control
            }) && descriptor
                .controls
                .iter()
                .all(|spec| spec.rate == crate::plan::ControlRate::Quantum)
        });
        let outside = node.scope().is_voice()
            && ir.edges().iter().any(|edge| {
                edge.from().0 == node.id()
                    && !ir
                        .scope_of(edge.to().0)
                        .is_some_and(ExecutionScope::is_voice)
            });
        if let Some(modulation) = ir.prepass_modulation(node.id()) {
            if !ahead {
                return Err(CompileError::ModulationSourceNotAhead {
                    modulation,
                    node: node.id(),
                });
            }
            if outside {
                return Err(CompileError::ModulationSourceReadOutsideScope {
                    modulation,
                    node: node.id(),
                });
            }
        }
    }

    Ok(())
}

/// One source per input, and the competing edges named when there are more.
///
/// One pass to tally, then one pass in edge order to report — so a plan with three
/// edges into one input produces one diagnostic, and which one it is does not depend
/// on hash iteration order. A port declaring [`FanIn::Summed`] is exempt: its cables are
/// summed by the compiler (`SOUND-INV-031`).
fn fan_in(ir: &GraphIr, index: &Index<'_>) -> Result<(), CompileError> {
    for edge in ir.edges() {
        let arrivals = index.incoming(edge.to());
        if arrivals.len() < 2 {
            continue;
        }
        let (node, port) = edge.to();
        if index
            .port(node, port, PortDirection::Input)
            .is_some_and(|spec| spec.fan_in() == FanIn::Summed)
        {
            continue;
        }
        let Some(first) = arrivals
            .first()
            .and_then(|entry| ir.edges().get(entry.position))
        else {
            continue;
        };
        let second = arrivals
            .get(1)
            .and_then(|entry| ir.edges().get(entry.position))
            .map_or(first.id(), crate::ir::IrEdge::id);
        return Err(CompileError::UnsupportedFanIn {
            node,
            port,
            edges: u32::try_from(arrivals.len()).unwrap_or(u32::MAX),
            first: first.id(),
            second,
        });
    }
    Ok(())
}

/// `SOUND-INV-034`: the mixer's tagged scopes, held to the shape the plan's records read.
///
/// A `Channel` node is a mix channel's strip in a `Channel(tag)` scope or a bus's strip in a
/// `Bus(tag)` scope, and nowhere else; each tagged scope holds one strip. A `Bus(tag)` scope
/// holds exactly one `Mix`, its **entry**, where sends land. A send is in a tagged scope —
/// that is how it says whose send it is — and reads V1's tap point for that scope: a
/// channel's send reads the signal the strip reads, a bus's send reads the strip or the
/// clipper the strip feeds; a post-fader send, which forms the channel's gain itself, is a
/// channel's alone. Its one cable out enters a bus's entry. Everything a record needs is
/// therefore declared by the builder and checked here, rather than inferred from a walk
/// that could attribute a send two ways — an independent consultation showed a send between
/// two chained channels reading as either's.
fn scope_records(
    records: &[(ExecutionScope, usize, NodeId)],
    scope: ExecutionScope,
) -> &[(ExecutionScope, usize, NodeId)] {
    let start = records.partition_point(|entry| entry.0 < scope);
    let end = records.partition_point(|entry| entry.0 <= scope);
    records.get(start..end).unwrap_or(&[])
}
fn mixer_scopes(ir: &GraphIr, index: &Index<'_>) -> Result<(), CompileError> {
    let mut strips = storage::reserve(ir.nodes().len(), "mixer strips")?;
    let mut entries = storage::reserve(ir.nodes().len(), "bus entries")?;
    let mut sends = storage::reserve(ir.nodes().len(), "mixer sends")?;
    for (position, node) in ir.nodes().iter().enumerate() {
        let scope = node.scope();
        let tagged = matches!(scope, ExecutionScope::Channel(_) | ExecutionScope::Bus(_));
        match node.kind() {
            IrNodeKind::Channel { .. } => {
                if !tagged {
                    return Err(CompileError::ChannelOutsideChannelScope {
                        node: node.id(),
                        scope,
                    });
                }
                storage::push(&mut strips, (scope, position, node.id()), "mixer strips")?;
            }
            IrNodeKind::Mix => {
                if let ExecutionScope::Bus(_) = scope {
                    storage::push(&mut entries, (scope, position, node.id()), "bus entries")?;
                }
            }
            IrNodeKind::Send { .. } => {
                if !tagged {
                    return Err(CompileError::SendOutsideMixerScope {
                        node: node.id(),
                        scope,
                    });
                }
                storage::push(&mut sends, (node.id(), scope), "mixer sends")?;
            }
            IrNodeKind::PostFaderSend { .. } => match scope {
                ExecutionScope::Channel(_) => {
                    storage::push(&mut sends, (node.id(), scope), "mixer sends")?
                }
                ExecutionScope::Bus(_) => {
                    return Err(CompileError::PostFaderSendOnBus { node: node.id() });
                }
                _ => {
                    return Err(CompileError::SendOutsideMixerScope {
                        node: node.id(),
                        scope,
                    });
                }
            },
            _ => {}
        }
    }
    strips.sort_unstable_by_key(|(scope, position, _)| (*scope, *position));
    entries.sort_unstable_by_key(|(scope, position, _)| (*scope, *position));
    let mut cursor = 0;
    while let Some((scope, _, _)) = strips.get(cursor) {
        let list = scope_records(&strips, *scope);
        if let [(_, _, first), (_, _, second), ..] = list {
            return Err(CompileError::ScopeWithTwoStrips {
                scope: *scope,
                first: *first,
                second: *second,
            });
        }
        cursor += list.len();
    }
    let mut cursor = 0;
    while let Some((scope, _, _)) = entries.get(cursor) {
        let list = scope_records(&entries, *scope);
        if let [(_, _, first), (_, _, second), ..] = list {
            return Err(CompileError::BusWithTwoEntries {
                scope: *scope,
                first: *first,
                second: *second,
            });
        }
        if let Some((_, _, entry)) = list.first()
            && scope_records(&strips, *scope).is_empty()
        {
            return Err(CompileError::ScopeWithoutStrip {
                scope: *scope,
                node: *entry,
            });
        }
        cursor += list.len();
    }
    for (scope, _, strip) in &strips {
        if let ExecutionScope::Bus(_) = scope
            && scope_records(&entries, *scope).is_empty()
        {
            return Err(CompileError::BusWithoutEntry {
                scope: *scope,
                strip: *strip,
            });
        }
    }
    for (send, scope) in sends {
        let Some((_, _, strip)) = scope_records(&strips, scope).first().copied() else {
            return Err(CompileError::ScopeWithoutStrip { scope, node: send });
        };
        let tapped = index.source_of((send, PortId::FIRST));
        let legal = match scope {
            ExecutionScope::Channel(_) => {
                tapped.is_some() && tapped == index.source_of((strip, PortId::FIRST))
            }
            ExecutionScope::Bus(_) => tapped.is_some_and(|tapped| {
                tapped == strip
                    || (index.node(tapped).is_some_and(|node| {
                        matches!(node.kind(), IrNodeKind::SoftClip) && node.scope() == scope
                    }) && index.source_of((tapped, PortId::FIRST)) == Some(strip))
            }),
            _ => false,
        };
        if !legal {
            return Err(CompileError::SendTapMismatch { node: send, strip });
        }
        let cables = index.cables(send);
        let into_bus = match cables {
            [one] => index.node(one.target.0).is_some_and(|node| {
                matches!(node.kind(), IrNodeKind::Mix)
                    && matches!(node.scope(), ExecutionScope::Bus(_))
            }),
            _ => false,
        };
        if !into_bus {
            return Err(CompileError::SendNotIntoBus {
                node: send,
                cables: crate::quantities::EdgeCount::measured(
                    u32::try_from(cables.len()).unwrap_or(u32::MAX),
                ),
            });
        }
    }
    Ok(())
}

/// Depth-first order, refusing the first cycle it closes.
///
/// ADR-0033 cuts only explicit feedback writes; every remaining dependency cycle
/// is refused by the closing cable or modulation binding.
fn topological_order(index: &Index<'_>) -> Result<Vec<NodeId>, CompileError> {
    /// Which kind of edge a successor was reached through, for naming a cycle.
    #[derive(Clone, Copy)]
    enum Dependency {
        Cable(EdgeId),
        Modulation(crate::ir::ModulationId, bool),
    }

    let ir = index.ir;
    // Ascending identity, so the order is a function of what the nodes *are* rather
    // than of the order someone happened to declare them in.
    let mut marks = storage::reserve(ir.nodes().len(), "traversal marks")?;
    for _ in ir.nodes() {
        storage::push(&mut marks, Mark::Unvisited, "traversal marks")?;
    }
    let mut order = storage::reserve(ir.nodes().len(), "validated order")?;
    let mut stack = storage::reserve(ir.nodes().len(), "traversal stack")?;
    let mut cycle = storage::reserve(
        if ir.scripts().is_empty() {
            0
        } else {
            ir.nodes().len()
        },
        "cycle diagnostic",
    )?;

    for (_, root) in &index.position {
        if marks.get(*root).copied().unwrap_or(Mark::Done) != Mark::Unvisited {
            continue;
        }
        if let Some(mark) = marks.get_mut(*root) {
            *mark = Mark::OnStack;
        }
        storage::push(&mut stack, (*root, 0), "traversal stack")?;

        while let Some((slot, cursor)) = stack.pop() {
            // A node's successors are the targets of its cables and then of its modulation
            // edges (`SOUND-INV-027`), one list after the other under one cursor, so a
            // modulation is a dependency the order honours exactly as a cable is.
            let Some(node) = ir.nodes().get(slot) else {
                return Err(ValidationStorageError::Capacity("traversal node").into());
            };
            let cables = index.cables(node.id());
            let next = if cursor < cables.len() {
                cables
                    .get(cursor)
                    .and_then(|entry| ir.edges().get(entry.position))
                    .map(|edge| (edge.to().0, Dependency::Cable(edge.id())))
            } else {
                index
                    .modulations(node.id())
                    .get(cursor - cables.len())
                    .and_then(|entry| ir.modulations().get(entry.position))
                    .map(|edge| {
                        (
                            edge.target().0,
                            Dependency::Modulation(edge.id(), edge.runs_in_prepass()),
                        )
                    })
            };
            match next {
                Some((successor, dependency)) => {
                    storage::push(&mut stack, (slot, cursor + 1), "traversal stack")?;
                    if matches!(dependency, Dependency::Modulation(_, false)) {
                        continue;
                    }
                    let Some(successor_slot) = index.slot(successor) else {
                        continue;
                    };
                    // The cable writes next quantum's state, not this quantum's input.
                    if matches!(dependency, Dependency::Cable(_))
                        && ir.nodes().get(successor_slot).is_some_and(|node| {
                            matches!(node.kind(), crate::ir::IrNodeKind::FeedbackDelay)
                        })
                    {
                        continue;
                    }
                    match marks.get(successor_slot).copied().unwrap_or(Mark::Done) {
                        Mark::OnStack => {
                            if !ir.scripts().is_empty()
                                && let Some(start) =
                                    stack.iter().position(|(at, _)| *at == successor_slot)
                            {
                                cycle.clear();
                                for (at, _) in stack.iter().skip(start) {
                                    if let Some(node) = ir.nodes().get(*at) {
                                        storage::push(&mut cycle, node.id(), "cycle diagnostic")?;
                                    }
                                }
                                if let Some(error) = crate::script::cycle_diagnostic(ir, &cycle) {
                                    return Err(error);
                                }
                            }
                            let nodes =
                                NodeCount::measured(u32::try_from(stack.len()).unwrap_or(u32::MAX));
                            return Err(match dependency {
                                Dependency::Cable(edge) => CompileError::Cycle {
                                    edge,
                                    node: successor,
                                    nodes,
                                },
                                Dependency::Modulation(modulation, _) => {
                                    CompileError::ModulationCycle {
                                        modulation,
                                        node: successor,
                                        nodes,
                                    }
                                }
                            });
                        }
                        Mark::Done => {}
                        Mark::Unvisited => {
                            if let Some(mark) = marks.get_mut(successor_slot) {
                                *mark = Mark::OnStack;
                            }
                            storage::push(&mut stack, (successor_slot, 0), "traversal stack")?;
                        }
                    }
                }
                None => {
                    if let Some(mark) = marks.get_mut(slot) {
                        *mark = Mark::Done;
                    }
                    if let Some(node) = ir.nodes().get(slot) {
                        storage::push(&mut order, node.id(), "validated order")?;
                    }
                }
            }
        }
    }

    // Sources first, which is the order a schedule runs in: the walk finishes a node
    // after everything it feeds.
    order.reverse();
    Ok(order)
}

/// Required-output validation, and the one finding that warns rather than refuses.
fn outputs(ir: &GraphIr) -> Result<Vec<CompileWarning>, CompileError> {
    let outputs = ir
        .nodes()
        .iter()
        .filter(|node| matches!(node.kind(), IrNodeKind::Output));
    let count = outputs.clone().count();
    let output = outputs.clone().next().map(crate::ir::IrNode::id);
    let sources = ir
        .nodes()
        .iter()
        .filter(|node| node.kind().is_source())
        .count();

    if count > 1 {
        // Rendering the first and ignoring the rest would be a silent choice about
        // which output a plan has. What a second output *means* belongs to the phase
        // that has buses.
        return Err(CompileError::MultipleOutputs {
            outputs: NodeCount::measured(u32::try_from(count).unwrap_or(u32::MAX)),
        });
    }

    let Some(output) = output else {
        if sources == 0 {
            // The empty plan is legal and renders silence — the Phase 1 exit gate
            // requires exactly that.
            return Ok(Vec::new());
        }
        return Err(CompileError::MissingOutput {
            sources: NodeCount::measured(u32::try_from(sources).unwrap_or(u32::MAX)),
        });
    };

    // `SOUND-INV-025`: the output is scheduled once, so it cannot be a voice-scope node —
    // lowered inside the scope it would read one instance's buffer and drop the others
    // without a word. The builder accepts any scope for any node; this is where the
    // combination is refused.
    let in_voice_scope = ir
        .nodes()
        .iter()
        .any(|node| node.id() == output && node.scope().is_voice());
    if in_voice_scope {
        return Err(CompileError::OutputInVoiceScope { output });
    }

    if !ir.edges().iter().any(|edge| edge.to().0 == output) {
        // A **warning**, not a refusal, and the distinction is deliberate. A plan
        // whose output has nothing patched into it renders silence, which is a
        // legitimate intermediate state for a patch under construction — and once
        // plans can be swapped live, refusing it would mean the engine rejects a plan
        // the moment a cable is unplugged. What it must not do is stay quiet about it,
        // and that holds whether or not the plan also has sources: an output-only plan
        // renders exactly the silence this warning exists to explain.
        let mut warnings = storage::reserve(1, "validation warnings")?;
        storage::push(
            &mut warnings,
            CompileWarning::OutputNotReached { output },
            "validation warnings",
        )?;
        return Ok(warnings);
    }
    Ok(Vec::new())
}

/// Validate the explicit delayed boundary before removing its write dependencies.
fn feedback_boundaries(ir: &GraphIr) -> Result<(), CompileError> {
    for node in ir
        .nodes()
        .iter()
        .filter(|node| matches!(node.kind(), crate::ir::IrNodeKind::FeedbackDelay))
    {
        let refusal = |reason| CompileError::FeedbackBoundary {
            node: node.id(),
            reason,
        };
        if node.scope().is_voice() {
            return Err(refusal("voice scope is not supported"));
        }
        if ir.declarations().compensation != crate::latency::CompensationPolicy::Decline {
            return Err(refusal("requires explicit Decline compensation policy"));
        }
        if ir.is_modulation_source(node.id()) {
            return Err(refusal("modulation prepass cannot read feedback history"));
        }
        let Some(edge) = ir.edges().iter().find(|edge| edge.to().0 == node.id()) else {
            return Err(refusal("requires one audio input"));
        };
        if ir
            .node(edge.from().0)
            .is_some_and(|source| source.scope().is_voice())
        {
            return Err(refusal(
                "requires a shared input source; sum voices before the boundary",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod storage_original;
#[cfg(test)]
mod storage_tests;
