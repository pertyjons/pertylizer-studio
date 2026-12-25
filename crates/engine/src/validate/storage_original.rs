//! Frozen 2459ac82 validation; imports/caller visibility only, shared result record.
use super::*;
use std::collections::HashMap;
struct Index<'a> {
    ir: &'a GraphIr,
    /// Node identity to its position in [`Self::ports`] and the adjacency lists.
    position: HashMap<NodeId, usize>,
    /// The ports each node declares, by position.
    ports: Vec<crate::node::metadata::DescriptorValues<'a, PortSpec>>,
    /// Edge indices leaving each node, by position, in edge order.
    outgoing: Vec<Vec<usize>>,
    /// Modulation-edge indices leaving each node, by position, in identity order. A
    /// modulation source runs before its target, so these are dependencies the schedule
    /// must honour exactly as cables are (`SOUND-INV-027`).
    outgoing_modulations: Vec<Vec<usize>>,
}

impl<'a> Index<'a> {
    fn build(ir: &'a GraphIr, stream: ChannelLayout) -> Self {
        let mut position = HashMap::with_capacity(ir.nodes().len());
        let mut ports = Vec::with_capacity(ir.nodes().len());
        for (slot, node) in ir.nodes().iter().enumerate() {
            position.insert(node.id(), slot);
            ports.push(ir.port_specs(node.kind(), stream));
        }
        let mut outgoing = vec![Vec::new(); ir.nodes().len()];
        for (index, edge) in ir.edges().iter().enumerate() {
            if let Some(slot) = position.get(&edge.from().0)
                && let Some(list) = outgoing.get_mut(*slot)
            {
                list.push(index);
            }
        }
        // Successors in identity order, not in the order someone happened to write the
        // cables. Without this the schedule — and with it the buffer assignment and the
        // operation list — would change when two equivalent `connect` calls are
        // swapped, which is exactly the "position is not identity" rule this crate is
        // built on. Ties within one successor keep edge order, which is already
        // identity-ordered.
        for list in &mut outgoing {
            list.sort_by_key(|index| {
                ir.edges()
                    .get(*index)
                    .map_or((NodeId::FIRST, PortId::FIRST), |edge| edge.to())
            });
        }
        let mut outgoing_modulations = vec![Vec::new(); ir.nodes().len()];
        for (index, modulation) in ir.modulations().iter().enumerate() {
            if let Some(slot) = position.get(&modulation.source_node())
                && let Some(list) = outgoing_modulations.get_mut(*slot)
            {
                list.push(index);
            }
        }
        for list in &mut outgoing_modulations {
            list.sort_by_key(|index| {
                ir.modulations()
                    .get(*index)
                    .map_or(NodeId::FIRST, |modulation| modulation.target().0)
            });
        }
        Self {
            ir,
            position,
            ports,
            outgoing,
            outgoing_modulations,
        }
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
        self.position
            .get(&node)
            .and_then(|slot| self.ports.get(*slot))
            .copied()
    }
}

/// Check `ir` against every Phase 2 rule.
pub(super) fn validate_original(
    ir: &GraphIr,
    stream: ChannelLayout,
) -> Result<Validated, CompileError> {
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
    let mut holds_by_producer: std::collections::BTreeMap<u16, u64> =
        std::collections::BTreeMap::new();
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
            .entry(source.producer.as_u16())
            .or_insert(0_u64);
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
    let index = Index::build(ir, stream);
    let mut conversions = Vec::new();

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

        match (source.layout(), target.layout()) {
            (a, b) if a == b => {}
            (ChannelLayout::Mono, ChannelLayout::Stereo) => conversions.push(EdgeConversion {
                edge: edge.id(),
                conversion: Conversion::MonoToStereo,
            }),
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
            && node.scope() != crate::ir::ExecutionScope::Voice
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
        if node.scope() == crate::ir::ExecutionScope::Voice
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
    mixer_scopes(ir)?;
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
        // Exhaustiveness migration only; existing frozen fixture scopes are unchanged.
        ExecutionScope::Voice | ExecutionScope::InstrumentVoice(_) => 4,
    }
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
                    if ir.scope_of(source_node) == Some(ExecutionScope::Voice)
                        && ir.edges().iter().any(|edge| {
                            edge.from().0 == source_node
                                && ir.scope_of(edge.to().0) != Some(ExecutionScope::Voice)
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
        if scope_depth(source_scope) > scope_depth(target_scope) {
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
        let outside = node.scope() == ExecutionScope::Voice
            && ir.edges().iter().any(|edge| {
                edge.from().0 == node.id()
                    && ir.scope_of(edge.to().0) != Some(ExecutionScope::Voice)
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
    let mut arrivals: HashMap<(NodeId, PortId), (u32, EdgeId, Option<EdgeId>)> =
        HashMap::with_capacity(ir.edges().len());
    for edge in ir.edges() {
        arrivals
            .entry(edge.to())
            .and_modify(|(count, _, second)| {
                *count = count.saturating_add(1);
                if second.is_none() {
                    *second = Some(edge.id());
                }
            })
            .or_insert((1, edge.id(), None));
    }

    for edge in ir.edges() {
        let Some((count, first, second)) = arrivals.get(&edge.to()).copied() else {
            continue;
        };
        if count > 1 {
            let (node, port) = edge.to();
            if index
                .port(node, port, PortDirection::Input)
                .is_some_and(|spec| spec.fan_in() == FanIn::Summed)
            {
                continue;
            }
            return Err(CompileError::UnsupportedFanIn {
                node,
                port,
                edges: count,
                first,
                second: second.unwrap_or(first),
            });
        }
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
fn mixer_scopes(ir: &GraphIr) -> Result<(), CompileError> {
    use crate::ir::IrNodeKind;
    use std::collections::BTreeMap;

    let mut strips: BTreeMap<ExecutionScope, Vec<NodeId>> = BTreeMap::new();
    let mut entries: BTreeMap<ExecutionScope, Vec<NodeId>> = BTreeMap::new();
    let mut sends: Vec<(NodeId, ExecutionScope)> = Vec::new();
    for node in ir.nodes() {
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
                strips.entry(scope).or_default().push(node.id());
            }
            IrNodeKind::Mix => {
                if let ExecutionScope::Bus(_) = scope {
                    entries.entry(scope).or_default().push(node.id());
                }
            }
            IrNodeKind::Send { .. } => {
                if !tagged {
                    return Err(CompileError::SendOutsideMixerScope {
                        node: node.id(),
                        scope,
                    });
                }
                sends.push((node.id(), scope));
            }
            IrNodeKind::PostFaderSend { .. } => match scope {
                ExecutionScope::Channel(_) => sends.push((node.id(), scope)),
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
    for (scope, list) in &strips {
        if let [first, second, ..] = list.as_slice() {
            return Err(CompileError::ScopeWithTwoStrips {
                scope: *scope,
                first: *first,
                second: *second,
            });
        }
    }
    for (scope, list) in &entries {
        if let [first, second, ..] = list.as_slice() {
            return Err(CompileError::BusWithTwoEntries {
                scope: *scope,
                first: *first,
                second: *second,
            });
        }
        if let Some(entry) = list.first()
            && !strips.contains_key(scope)
        {
            return Err(CompileError::ScopeWithoutStrip {
                scope: *scope,
                node: *entry,
            });
        }
    }
    for (scope, list) in &strips {
        if let (ExecutionScope::Bus(_), Some(strip)) = (scope, list.first())
            && !entries.contains_key(scope)
        {
            return Err(CompileError::BusWithoutEntry {
                scope: *scope,
                strip: *strip,
            });
        }
    }

    // The one source behind each input port, and every cable leaving each node, indexed
    // once: the sends are few, the edges may not be.
    let mut source_of: HashMap<(NodeId, PortId), NodeId> = HashMap::new();
    let mut leaving: HashMap<NodeId, Vec<&crate::ir::IrEdge>> = HashMap::new();
    for edge in ir.edges() {
        source_of.entry(edge.to()).or_insert(edge.from().0);
        leaving.entry(edge.from().0).or_default().push(edge);
    }
    let kind_of: HashMap<NodeId, IrNodeKind> = ir
        .nodes()
        .iter()
        .map(|node| (node.id(), node.kind()))
        .collect();
    for (send, scope) in sends {
        let Some(strip) = strips.get(&scope).and_then(|list| list.first().copied()) else {
            return Err(CompileError::ScopeWithoutStrip { scope, node: send });
        };
        let tapped = source_of.get(&(send, PortId::FIRST)).copied();
        let legal = match scope {
            // V1's channel taps read the signal the channel stage reads.
            ExecutionScope::Channel(_) => {
                tapped.is_some() && tapped == source_of.get(&(strip, PortId::FIRST)).copied()
            }
            // V1's bus tap reads the return's clipped output: the strip where no clipper is
            // placed, else the clipper the strip feeds.
            ExecutionScope::Bus(_) => tapped.is_some_and(|tapped| {
                tapped == strip
                    || (matches!(kind_of.get(&tapped), Some(IrNodeKind::SoftClip))
                        && ir.scope_of(tapped) == Some(scope)
                        && source_of.get(&(tapped, PortId::FIRST)).copied() == Some(strip))
            }),
            _ => false,
        };
        if !legal {
            return Err(CompileError::SendTapMismatch { node: send, strip });
        }
        let cables = leaving.get(&send).map_or(&[][..], Vec::as_slice);
        let into_bus = match cables {
            [one] => {
                let target = one.to().0;
                matches!(kind_of.get(&target), Some(IrNodeKind::Mix))
                    && matches!(ir.scope_of(target), Some(ExecutionScope::Bus(_)))
            }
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
    /// Where a node is in the walk.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mark {
        Unvisited,
        OnStack,
        Done,
    }

    /// Which kind of edge a successor was reached through, for naming a cycle.
    #[derive(Clone, Copy)]
    enum Dependency {
        Cable(EdgeId),
        Modulation(crate::ir::ModulationId, bool),
    }

    let ir = index.ir;
    // Ascending identity, so the order is a function of what the nodes *are* rather
    // than of the order someone happened to declare them in.
    let mut roots: Vec<(NodeId, usize)> = index
        .position
        .iter()
        .map(|(id, slot)| (*id, *slot))
        .collect();
    roots.sort_unstable();

    let mut marks = vec![Mark::Unvisited; ir.nodes().len()];
    let mut order = Vec::with_capacity(ir.nodes().len());
    // An explicit stack rather than recursion: a deep chain must not decide how big a
    // plan the compiler accepts, and `max_nodes` is what bounds that.
    let mut stack: Vec<(usize, usize)> = Vec::new();

    for (_, root) in &roots {
        if marks.get(*root).copied().unwrap_or(Mark::Done) != Mark::Unvisited {
            continue;
        }
        if let Some(mark) = marks.get_mut(*root) {
            *mark = Mark::OnStack;
        }
        stack.push((*root, 0));

        while let Some((slot, cursor)) = stack.pop() {
            // A node's successors are the targets of its cables and then of its modulation
            // edges (`SOUND-INV-027`), one list after the other under one cursor, so a
            // modulation is a dependency the order honours exactly as a cable is.
            let cables = index.outgoing.get(slot).map_or(0, Vec::len);
            let next = if cursor < cables {
                index
                    .outgoing
                    .get(slot)
                    .and_then(|edges| edges.get(cursor))
                    .copied()
                    .and_then(|edge_index| ir.edges().get(edge_index))
                    .map(|edge| (edge.to().0, Dependency::Cable(edge.id())))
            } else {
                index
                    .outgoing_modulations
                    .get(slot)
                    .and_then(|edges| edges.get(cursor - cables))
                    .copied()
                    .and_then(|modulation_index| ir.modulations().get(modulation_index))
                    .map(|modulation| {
                        (
                            modulation.target().0,
                            Dependency::Modulation(modulation.id(), modulation.runs_in_prepass()),
                        )
                    })
            };
            match next {
                Some((successor, dependency)) => {
                    stack.push((slot, cursor + 1));
                    if matches!(dependency, Dependency::Modulation(_, false)) {
                        continue;
                    }
                    let Some(successor_slot) = index.position.get(&successor).copied() else {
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
                            if let Some(start) =
                                stack.iter().position(|(at, _)| *at == successor_slot)
                            {
                                let cycle: Vec<_> = stack[start..]
                                    .iter()
                                    .filter_map(|(at, _)| {
                                        ir.nodes().get(*at).map(crate::ir::IrNode::id)
                                    })
                                    .collect();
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
                            stack.push((successor_slot, 0));
                        }
                    }
                }
                None => {
                    if let Some(mark) = marks.get_mut(slot) {
                        *mark = Mark::Done;
                    }
                    if let Some(node) = ir.nodes().get(slot) {
                        order.push(node.id());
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
    let outputs: Vec<NodeId> = ir
        .nodes()
        .iter()
        .filter(|node| matches!(node.kind(), IrNodeKind::Output))
        .map(crate::ir::IrNode::id)
        .collect();
    let sources = ir
        .nodes()
        .iter()
        .filter(|node| node.kind().is_source())
        .count();

    if outputs.len() > 1 {
        // Rendering the first and ignoring the rest would be a silent choice about
        // which output a plan has. What a second output *means* belongs to the phase
        // that has buses.
        return Err(CompileError::MultipleOutputs {
            outputs: NodeCount::measured(u32::try_from(outputs.len()).unwrap_or(u32::MAX)),
        });
    }

    let Some(output) = outputs.first().copied() else {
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
        .any(|node| node.id() == output && node.scope() == crate::ir::ExecutionScope::Voice);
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
        return Ok(vec![CompileWarning::OutputNotReached { output }]);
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
        if node.scope() == ExecutionScope::Voice {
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
            .is_some_and(|source| source.scope() == ExecutionScope::Voice)
        {
            return Err(refusal(
                "requires a shared input source; sum voices before the boundary",
            ));
        }
    }
    Ok(())
}
