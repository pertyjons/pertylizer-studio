//! Whole compiler backing from borrowed IR, before allocating validation or latency analysis.
mod native;
pub use native::{
    NativeCompilationStorageQuote, NativeCompilationStorageShape, NativeSamplerStorageShape,
};
#[cfg(test)]
mod ir_original;

use super::*;
use storage::*;

const STORAGE: StorageContext = StorageContext::new(PreparationStage::Compilation);
fn layout() -> PreparationStorageError {
    PreparationStorageError::Layout {
        stage: PreparationStage::Compilation,
    }
}
fn add(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_add(b).ok_or_else(layout)
}
fn mul(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_mul(b).ok_or_else(layout)
}

/// Quote errors preserve the original component cause; no compilation or identity is issued.
#[derive(Debug, thiserror::Error)]
pub enum CompilationStorageError {
    #[error("native static compiler shape refuses {0}")]
    UnsupportedNative(&'static str),
    #[error("native selector storage quote: {0}")]
    NativeSelector(#[source] crate::sample::selection::SelectionError),
    #[error(transparent)]
    Preparation(#[from] PreparationStorageError),
    #[error(transparent)]
    Validation(#[from] crate::validate::ValidationStorageError),
    #[error(transparent)]
    Sample(#[from] crate::sample::SampleStorageError),
    #[error("sampler {node} storage quote: {cause}")]
    Selector {
        node: NodeId,
        #[source]
        cause: crate::sample::selection::SelectionError,
    },
}

struct Ceilings {
    lookup: LoweringLookupStorageQuote,
    schedule: LoweringScheduleStorageQuote,
    tables: LoweringTableStorageQuote,
    note: NoteBindingStorageQuote,
    input: InputWorkStorageQuote,
    modulation: ModulationWorkStorageQuote,
    arena: ArenaStorageQuote,
    steps: PreparationEntries,
}
impl Ceilings {
    fn for_graph(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
        use crate::{
            ir::ExecutionScope,
            validate::{FanIn, PortDirection},
        };
        let instances = |scope: ExecutionScope| -> Result<usize, PreparationStorageError> {
            usize::try_from(ir.scope_voice_instances(scope).get()).map_err(|_| layout())
        };
        let (mut authored, mut voice_nodes, mut voice_buffers, mut base, mut feedback, mut outputs) =
            (0, 0, 0, 0, 0, 0);
        let (mut parameters, mut addresses, mut taps, mut tap_addresses, mut notes, mut magnitudes) =
            (0, 0, 0, 0, 0, 0);
        let mut widest = 0;
        for node in ir.nodes() {
            feedback = add(
                feedback,
                usize::from(matches!(node.kind(), IrNodeKind::FeedbackDelay)),
            )?;
            let Some(d) = ir.descriptor(node.kind()) else {
                outputs = add(outputs, 1)?;
                continue;
            };
            let count = instances(node.scope())?;
            widest = widest.max(count);
            authored = add(authored, 1)?;
            if node.scope().is_voice() {
                voice_nodes = add(voice_nodes, 1)?;
                voice_buffers = add(voice_buffers, count)?;
            }
            base = add(base, count)?;
            let controls = d
                .controls
                .iter()
                .filter(|spec| spec.law.admits_writes())
                .count();
            parameters = add(parameters, mul(controls, count)?)?;
            addresses = add(addresses, controls)?;
            magnitudes = add(
                magnitudes,
                d.controls
                    .iter()
                    .filter(|spec| spec.magnitude.is_some())
                    .count(),
            )?;
            let node_taps = node::declaration(node.kind()).map_or(0, |d| d.taps.len());
            taps = add(taps, mul(node_taps, count)?)?;
            tap_addresses = add(tap_addresses, node_taps)?;
            notes = add(notes, usize::from(d.note_control.is_some()))?;
        }
        let (
            mut widening,
            mut compensated,
            mut compensated_instances,
            mut compensation,
            mut summed,
            mut additional,
        ) = (0, 0, 0, 0, 0, 0);
        for edge in ir.edges() {
            let Some(target) = ir.node(edge.to().0) else {
                continue;
            };
            let count = instances(target.scope())?;
            let descriptor = ir.descriptor(target.kind());
            let (mut ports, mut sum_ports) = (0, 0);
            if let Some(ref d) = descriptor {
                for port in &d.ports {
                    if port.direction() == PortDirection::Input && port.id() == edge.to().1 {
                        ports = add(ports, 1)?;
                        sum_ports = add(sum_ports, usize::from(port.fan_in() == FanIn::Summed))?;
                    }
                }
            }
            let expanded = mul(ports, count)?;
            additional = add(additional, expanded)?;
            summed = add(summed, mul(sum_ports, count)?)?;
            // Count both possible widening walks, even where an aligned cable avoids the second.
            let ordinary = if descriptor.is_some() { expanded } else { 1 };
            widening = add(
                widening,
                add(
                    mul(ordinary, 2)?,
                    usize::from(matches!(target.kind(), IrNodeKind::FeedbackDelay)),
                )?,
            )?;
            if edge.domain() != crate::ir::SignalDomain::Event
                && !matches!(target.kind(), IrNodeKind::FeedbackDelay)
            {
                compensated = add(compensated, 1)?;
                compensated_instances = add(compensated_instances, count)?;
                compensation = add(compensation, expanded)?;
            }
        }
        let mut modulation_ops = 0;
        for modulation in ir.modulations() {
            let Some(target) = ir.node(modulation.target().0) else {
                continue;
            };
            let controls = ir.descriptor(target.kind()).map_or(0, |d| {
                d.controls
                    .iter()
                    .filter(|spec| {
                        spec.parameter == modulation.target().1 && spec.law.admits_writes()
                    })
                    .count()
            });
            modulation_ops = add(modulation_ops, mul(controls, instances(target.scope())?)?)?;
            if let crate::ir::IrModulationSource::Signal {
                node: source_node,
                timing: crate::ir::ModulationTiming::PreviousQuantum,
                ..
            } = modulation.source_kind()
                && let Some(source) = ir.node(source_node)
            {
                modulation_ops = add(modulation_ops, instances(source.scope())?)?;
            }
        }
        let sums = ir.voice_sum_port_count();
        let steals = ir.declarations().stealing.steals();
        let mut boundary = 0_usize;
        let mut sum_steps = 0_usize;
        for id in ir.voice_sum_sources() {
            let Some(node) = ir.node(*id) else {
                continue;
            };
            let count = instances(node.scope())?;
            if count > 1 || steals {
                let ports = ir.output_count(*id);
                boundary = add(boundary, ports)?;
                sum_steps = add(sum_steps, mul(ports, count)?)?;
            }
        }
        let extra = add(add(widening, compensation)?, add(summed, sum_steps)?)?;
        let steps = add(base, extra)?;
        let widths = add(add(base, widening)?, add(compensation, boundary)?)?;
        let operations = add(add(steps, modulation_ops)?, add(feedback, outputs)?)?;
        let e = PreparationEntries::new;
        let instance_groups = e(add(add(voice_nodes, compensated)?, sums)?);
        let sum_groups = e(sums);
        let mut table_shape = LoweringTableShape::new(
            BindingTableShape::new(
                e(parameters),
                e(addresses),
                e(taps),
                e(tap_addresses),
                e(notes),
            ),
            instance_groups,
            sum_groups,
            e(authored),
            e(authored - voice_nodes),
            e(ir.nodes().len()),
        );
        if ir.has_local_voice_groups() {
            let identities = usize::try_from(ir.identity_indices()).map_err(|_| layout())?;
            table_shape =
                table_shape.with_local_voice_groups(instance_groups, sum_groups, e(identities));
        }
        Ok(Self {
            lookup: LoweringLookupStorageQuote::for_shape(LoweringLookupShape::new(
                e(ir.nodes().len()),
                e(ir.edges().len()),
                e(ir.edges().len()),
                e(compensated),
            ))?,
            schedule: LoweringScheduleStorageQuote::for_shape(LoweringScheduleShape::new(
                e(add(authored, extra)?),
                e(steps),
                e(widths),
                e(authored),
                e(operations),
            ))?,
            tables: LoweringTableStorageQuote::for_shape(table_shape)?,
            note: NoteBindingStorageQuote::for_shape(NoteBindingShape::new(
                e(parameters),
                e(notes),
                e(magnitudes),
                e(ir.tunings().len()),
            ))?,
            input: InputWorkStorageQuote::for_shape(InputWorkShape::new(
                e(voice_nodes),
                e(voice_buffers),
                e(compensated),
                e(compensated_instances),
                e(if compensated > 0 { widest } else { 0 }),
                e(widest),
                e(additional),
            ))?,
            modulation: ModulationWorkStorageQuote::for_shape(ModulationWorkShape::new(
                e(ir.modulations().len()),
                e(modulation_ops),
            ))?,
            arena: ArenaStorageQuote::for_buffers(e(widths))?,
            steps: e(steps),
        })
    }
}

/// Compiler-created heap backing plus a separately reported conservative PCM lease charge.
/// Borrowed IR, inline headers, allocator overhead/RSS, rendering and later copies are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct CompilationStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
    source_leases: PreparedBytes,
}
impl CompilationStorageQuote {
    /// Inspect borrowed metadata only, before allocating validation or latency analysis.
    pub fn for_graph(ir: &GraphIr) -> Result<Self, CompilationStorageError> {
        let c = Ceilings::for_graph(ir)?;
        let validation = crate::validate::ValidationStorageQuote::for_graph(ir)?;
        let latency = crate::latency::LatencyStorageQuote::for_graph(ir)?;
        let report = crate::report::ReportStorageQuote::for_graph(ir)?;
        let routing = RoutingStorageQuote::for_graph(ir)?;
        let samples = SampleSelectionStorageQuote::for_graph(ir)?;
        let warnings = CompilerWarningStorageQuote::for_graph(ir)?;
        let tail = PostLoweringStorageQuote::for_graph(ir, c.steps)?;
        let (mut construction, mut retained) = Components {
            c,
            validation,
            latency,
            report,
            routing,
            samples,
            warnings,
            tail,
        }
        .backing()?;
        let (sampler_construction, sampler_retained) = sampler_backing(ir)?;
        construction = STORAGE.add(construction, sampler_construction)?;
        retained = STORAGE.add(retained, sampler_retained)?;
        let mut source_leases = PreparedBytes::NONE;
        for sample in ir.samples() {
            source_leases = STORAGE.add(source_leases, sample.storage_backing_bytes()?)?;
        }
        Ok(Self {
            construction,
            retained,
            source_leases,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    /// Each IR reference pays its complete PCM allocation, with no sharing/reach credit.
    pub const fn source_lease_backing_bound(self) -> PreparedBytes {
        self.source_leases
    }
}

struct Components {
    c: Ceilings,
    validation: crate::validate::ValidationStorageQuote,
    latency: crate::latency::LatencyStorageQuote,
    report: crate::report::ReportStorageQuote,
    routing: RoutingStorageQuote,
    samples: SampleSelectionStorageQuote,
    warnings: CompilerWarningStorageQuote,
    tail: PostLoweringStorageQuote,
}
impl Components {
    fn backing(self) -> Result<(PreparedBytes, PreparedBytes), PreparationStorageError> {
        let Self {
            c,
            validation,
            latency,
            report,
            routing,
            samples,
            warnings,
            tail,
        } = self;
        let mut construction = PreparedBytes::NONE;
        for term in [
            validation.construction_backing_bound(),
            latency.construction_backing_bound(),
            report.backing_bound(),
            report.backing_bound(),
            c.lookup.construction_backing_bound(),
            c.schedule.construction_backing_bound(),
            c.schedule.step_input_backing_bound(),
            c.tables.construction_backing_bound(),
            c.note.construction_backing_bound(),
            c.input.construction_backing_bound(),
            c.modulation.construction_backing_bound(),
            c.arena.construction_backing_bound(),
            routing.construction_backing_bound(),
            samples.construction_backing_bound(),
            warnings.construction_backing_bound(),
            tail.construction_backing_bound(),
        ] {
            construction = STORAGE.add(construction, term)?;
        }
        let mut retained = PreparedBytes::NONE;
        for term in [
            latency.retained_backing_bound(),
            report.backing_bound(),
            c.schedule.retained_backing_bound(),
            c.schedule.step_input_backing_bound(),
            c.tables.retained_backing_bound(),
            c.note.retained_backing_bound(),
            // Arena's broader retained component also pays mapping/chains no longer in the plan.
            c.arena.retained_backing_bound(),
            routing.retained_backing_bound(),
            samples.retained_backing_bound(),
            warnings.retained_backing_bound(),
            tail.retained_backing_bound(),
        ] {
            retained = STORAGE.add(retained, term)?;
        }
        Ok((construction, retained))
    }
}

fn sampler_backing(
    ir: &GraphIr,
) -> Result<(PreparedBytes, PreparedBytes), CompilationStorageError> {
    let count = ir
        .nodes()
        .iter()
        .filter(|n| {
            matches!(
                n.kind(),
                IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. }
            )
        })
        .count();
    let bank = STORAGE.bytes::<crate::sample::prepared::PreparedSamplerMap>(count)?;
    let mut retained = bank;
    // Success appends one map per authored sampler to the exact prefix capacity.
    // A node fault drops the prefix, so conversion never shrinks a partial bank.
    let mut construction = bank;
    for node in ir.nodes() {
        if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } = node.kind()
            && let Some(map) = ir.map_of(map)
        {
            let zones =
                STORAGE.bytes::<crate::sample::prepared::PreparedSamplerZone>(map.zones().len())?;
            retained = STORAGE.add(retained, zones)?;
            construction = STORAGE.add(construction, zones)?;
            if map.selection_policy() == crate::sample::SampleSelectionPolicy::FirstMatch {
                let error = |cause| CompilationStorageError::Selector {
                    node: node.id(),
                    cause,
                };
                let requirements =
                    crate::sample::selection::SelectionRequirements::for_map(map).map_err(error)?;
                retained = STORAGE.add(
                    retained,
                    requirements.retained_backing_bound().map_err(error)?,
                )?;
                construction = STORAGE.add(
                    construction,
                    requirements.construction_backing_bound().map_err(error)?,
                )?;
            }
        }
    }
    Ok((construction, retained))
}

#[cfg(test)]
mod tests;
