//! Native static count pricing before an IR exists; no canonical/PCM/header ownership claim.
use super::*;
use crate::{
    ir::IrStorageShape,
    quantities::{SamplerZoneCount, VoiceCount},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NativeSamplerStorageShape {
    nodes: PreparationEntries,
    zones: SamplerZoneCount,
}
impl NativeSamplerStorageShape {
    /// Sampler instances are distinct prepared maps, even for a shared source catalog entry.
    pub const fn new(nodes: PreparationEntries, maximum_zones: SamplerZoneCount) -> Self {
        Self {
            nodes,
            zones: maximum_zones,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NativeCompilationStorageShape {
    ir: IrStorageShape,
    voices: VoiceCount,
    producers: PreparationEntries,
    authored_sources: PreparationEntries,
    voice_grants: PreparationEntries,
    samplers: NativeSamplerStorageShape,
}
impl NativeCompilationStorageShape {
    /// These are capacity ceilings, not an admission certificate. Runtime instancing needs
    /// at least one voice even for a graph with no note identities; zero is refused by pricing.
    pub const fn new(
        ir: IrStorageShape,
        voices: VoiceCount,
        producers: PreparationEntries,
        authored_sources: PreparationEntries,
        samplers: NativeSamplerStorageShape,
    ) -> Self {
        Self {
            ir,
            voices,
            producers,
            authored_sources,
            voice_grants: PreparationEntries::new(0),
            samplers,
        }
    }
    pub const fn ir(self) -> IrStorageShape {
        self.ir
    }
    /// Include retained source policy shares in the pre-IR construction bound.
    #[must_use = "pass the updated shape to native storage pricing"]
    pub const fn with_voice_group_grants(mut self, grants: PreparationEntries) -> Self {
        self.voice_grants = grants;
        self
    }
}
/// Compiler-created backing from native static count ceilings, before constructing an IR.
/// Source PCM leases, canonical/IR owners, headers, rendering and later copies are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NativeCompilationStorageQuote {
    shape: NativeCompilationStorageShape,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl NativeCompilationStorageQuote {
    pub fn for_shape(
        shape: NativeCompilationStorageShape,
    ) -> Result<Self, CompilationStorageError> {
        if shape.ir.scripts.get() != 0 || shape.ir.declared_programs.get() != 0 {
            return Err(CompilationStorageError::UnsupportedNative(
                "generated program shape",
            ));
        }
        Self::for_shape_inner(shape, false)
    }
    /// Price a native compilation shape that may include compiled YAMS [`crate::script::ScriptProgram`]
    /// nodes (`shape.ir.scripts > 0`), while still refusing declared runtime/internal programs.
    ///
    /// When `shape.ir.scripts == 0`, this is identical to [`Self::for_shape`].
    pub fn for_script_shape(
        shape: NativeCompilationStorageShape,
    ) -> Result<Self, CompilationStorageError> {
        if shape.ir.declared_programs.get() > shape.ir.scripts.get() {
            return Err(CompilationStorageError::UnsupportedNative(
                "generated program shape",
            ));
        }
        Self::for_shape_inner(shape, shape.ir.scripts.get() > 0)
    }
    fn for_shape_inner(
        shape: NativeCompilationStorageShape,
        allow_scripts: bool,
    ) -> Result<Self, CompilationStorageError> {
        if shape.voices.get() == 0 {
            return Err(STORAGE.capacity("native runtime voice bound").into());
        }
        let scripts = if allow_scripts {
            shape.ir.scripts.get()
        } else {
            0
        };
        let (static_controls, static_ports, static_taps, static_magnitudes) = registry_maxima();
        let controls = if scripts > 0 {
            static_controls.max(perty_script::SCRIPT_MAX_PARAMS)
        } else {
            static_controls
        };
        let ports = if scripts > 0 {
            static_ports.max(perty_script::MAX_SOURCES)
        } else {
            static_ports
        };
        let c = ceilings_with_maxima(shape, controls, ports, static_taps, static_magnitudes)?;
        let e = PreparationEntries::new;
        let latency_shape = crate::latency::LatencyStorageShape {
            nodes: e(shape.ir.nodes.get()),
            edges: e(shape.ir.edges.get()),
            feedback: e(shape.ir.nodes.get()),
        };
        let validation = crate::validate::ValidationStorageQuote::for_shape(
            crate::validate::ValidationStorageShape {
                nodes: crate::validate::ValidationEntries::new(shape.ir.nodes.get()),
                edges: crate::validate::ValidationEntries::new(shape.ir.edges.get()),
                modulations: crate::validate::ValidationEntries::new(shape.ir.modulations.get()),
                producers: crate::validate::ValidationEntries::new(shape.producers.get()),
                scripts: crate::validate::ValidationEntries::new(scripts),
            },
        )?;
        let instances = usize::try_from(shape.voices.get()).map_err(|_| layout())?;
        let advisory = ResourceField::ALL
            .iter()
            .filter(|f| f.is_advisory())
            .count();
        let warnings = add(
            add(
                shape.ir.nodes.get(),
                mul(mul(mul(shape.ir.edges.get(), ports.max(1))?, instances)?, 2)?,
            )?,
            add(shape.ir.edges.get(), advisory)?,
        )?;
        let components = Components {
            c,
            validation,
            latency: crate::latency::LatencyStorageQuote::for_shape(latency_shape)?,
            report: crate::report::ReportStorageQuote::for_shape(latency_shape)?,
            routing: RoutingStorageQuote::for_shape(RoutingShape::new(
                e(shape.ir.nodes.get()),
                e(shape.ir.nodes.get()),
                e(shape.ir.nodes.get()),
                e(shape.ir.nodes.get()),
            ))?,
            samples: SampleSelectionStorageQuote::for_references(e(shape.ir.samples.get()))?,
            warnings: CompilerWarningStorageQuote::for_entries(e(warnings))?,
            tail: PostLoweringStorageQuote::for_native_counts(
                shape.producers,
                shape.authored_sources,
                shape.voice_grants,
            )?,
        };
        let (mut construction, mut retained) = components.backing()?;
        if scripts > 0 {
            let script_bytes = script_bounds(scripts)?;
            construction = STORAGE.add(construction, script_bytes)?;
            retained = STORAGE.add(retained, script_bytes)?;
        }
        let (build, held) = sampler_bounds(shape.samplers)?;
        construction = STORAGE.add(construction, build)?;
        retained = STORAGE.add(retained, held)?;
        Ok(Self {
            shape,
            construction,
            retained,
        })
    }
    /// Check the actual built graph before Core compilation. This only checks quoted
    /// storage scope/capacities; ordinary graph semantics remain the compiler's validation.
    pub fn check_graph(self, ir: &GraphIr) -> Result<(), CompilationStorageError> {
        let d = ir.declarations();
        if !ir.scripts().is_empty()
            || !d.programs.is_empty()
            || !d.runtime_parameters.is_empty()
            || !d.internal_producers.is_empty()
            || ir.nodes().iter().any(|n| {
                matches!(
                    n.kind(),
                    IrNodeKind::Script { .. }
                        | IrNodeKind::AudioScript { .. }
                        | IrNodeKind::NoteScript { .. }
                )
            })
        {
            return Err(CompilationStorageError::UnsupportedNative(
                "generated or runtime/internal programs",
            ));
        }
        self.check_capacities(ir)
    }
    /// Check an actual built graph that may contain compiled YAMS Scripts priced by
    /// [`Self::for_script_shape`], enforcing both capacity limits and the actual
    /// [`CompilationStorageQuote`] backing bounds.
    pub fn check_graph_allowing_scripts(self, ir: &GraphIr) -> Result<(), CompilationStorageError> {
        let d = ir.declarations();
        if !d.runtime_parameters.is_empty() || !d.internal_producers.is_empty() {
            return Err(CompilationStorageError::UnsupportedNative(
                "generated or runtime/internal programs",
            ));
        }
        if ir.scripts().len() > self.shape.ir.scripts.get()
            || d.programs.len() > self.shape.ir.scripts.get()
        {
            return Err(STORAGE.capacity("native Core scripts").into());
        }
        self.check_capacities(ir)?;
        let actual = CompilationStorageQuote::for_graph(ir)?;
        if actual.construction_backing_bound().get() > self.construction.get() {
            return Err(STORAGE
                .capacity("native Core script construction backing")
                .into());
        }
        if actual.retained_backing_bound().get() > self.retained.get() {
            return Err(STORAGE
                .capacity("native Core script retained backing")
                .into());
        }
        Ok(())
    }
    fn check_capacities(self, ir: &GraphIr) -> Result<(), CompilationStorageError> {
        let d = ir.declarations();
        let s = self.shape;
        for (actual, quoted, role) in [
            (
                d.voice_group_grants.len(),
                s.voice_grants.get(),
                "native Core instrument grants",
            ),
            (ir.nodes().len(), s.ir.nodes.get(), "native Core nodes"),
            (ir.edges().len(), s.ir.edges.get(), "native Core cables"),
            (
                ir.modulations().len(),
                s.ir.modulations.get(),
                "native Core modulations",
            ),
            (
                ir.tunings().len(),
                s.ir.tunings.get(),
                "native Core tunings",
            ),
            (
                ir.samples().len(),
                s.ir.samples.get(),
                "native Core sample references",
            ),
            (ir.maps().len(), s.ir.maps.get(), "native Core map catalog"),
            (
                d.note_producers.len(),
                s.producers.get(),
                "native Core note producers",
            ),
            (
                d.authored_sources.len(),
                s.authored_sources.get(),
                "native Core authored sources",
            ),
            (
                ir.nodes()
                    .iter()
                    .filter(|n| {
                        matches!(
                            n.kind(),
                            IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. }
                        )
                    })
                    .count(),
                s.samplers.nodes.get(),
                "native Core sampler instances",
            ),
        ] {
            if actual > quoted {
                return Err(STORAGE.capacity(role).into());
            }
        }
        if ir.voice_instances().get() > s.voices.get() {
            return Err(STORAGE.capacity("native Core runtime voices").into());
        }
        for map in ir.maps() {
            if map.zones().len() > usize::try_from(s.samplers.zones.get()).map_err(|_| layout())? {
                return Err(STORAGE.capacity("native Core sampler zones").into());
            }
        }
        Ok(())
    }
    pub const fn shape(self) -> NativeCompilationStorageShape {
        self.shape
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
// Temporary arithmetic from the same closed declarations used for native descriptors.
// Generated Script descriptors are explicitly outside this form and checked above.
fn registry_maxima() -> (usize, usize, usize, usize) {
    let (mut controls, mut ports, mut taps, mut magnitudes) = (0, 0, 0, 0);
    for d in node::declarations() {
        controls = controls.max(d.controls.iter().filter(|s| s.law.admits_writes()).count());
        ports = ports.max(
            d.ports
                .iter()
                .filter(|p| p.direction() == crate::validate::PortDirection::Input)
                .count(),
        );
        taps = taps.max(d.taps.len());
        magnitudes = magnitudes.max(d.controls.iter().filter(|s| s.magnitude.is_some()).count());
    }
    (controls, ports, taps, magnitudes)
}
fn ceilings_with_maxima(
    s: NativeCompilationStorageShape,
    controls: usize,
    ports: usize,
    taps: usize,
    magnitudes: usize,
) -> Result<Ceilings, PreparationStorageError> {
    let n = s.ir.nodes.get();
    let edges = s.ir.edges.get();
    let mods = s.ir.modulations.get();
    let voices = usize::try_from(s.voices.get()).map_err(|_| layout())?;
    let ports = ports.max(1);
    let base = mul(n, voices)?;
    let cables = mul(mul(edges, ports)?, voices)?;
    let widening = add(mul(cables, 2)?, edges)?;
    let extra = add(add(widening, cables)?, add(cables, base)?)?;
    let steps = add(base, extra)?;
    let widths = add(add(base, widening)?, add(cables, n)?)?;
    let modulation = mul(mul(mods, controls)?, voices)?;
    let parameters = mul(base, controls)?;
    let e = PreparationEntries::new;
    Ok(Ceilings {
        lookup: LoweringLookupStorageQuote::for_shape(LoweringLookupShape::new(
            e(n),
            e(edges),
            e(edges),
            e(edges),
        ))?,
        schedule: LoweringScheduleStorageQuote::for_shape(LoweringScheduleShape::new(
            e(add(n, extra)?),
            e(steps),
            e(widths),
            e(n),
            e(add(add(steps, modulation)?, mul(n, 2)?)?),
        ))?,
        tables: {
            let instance_groups = e(add(mul(n, 2)?, edges)?);
            let sum_groups = e(n);
            let mut shape = LoweringTableShape::new(
                BindingTableShape::new(
                    e(parameters),
                    e(mul(n, controls)?),
                    e(mul(base, taps)?),
                    e(mul(n, taps)?),
                    e(n),
                ),
                instance_groups,
                sum_groups,
                e(n),
                e(n),
                e(n),
            );
            if s.voice_grants.get() > 0 {
                shape = shape.with_local_voice_groups(instance_groups, sum_groups, e(voices));
            }
            LoweringTableStorageQuote::for_shape(shape)?
        },
        note: NoteBindingStorageQuote::for_shape(NoteBindingShape::new(
            e(parameters),
            e(n),
            e(mul(n, magnitudes)?),
            e(s.ir.tunings.get()),
        ))?,
        input: InputWorkStorageQuote::for_shape(InputWorkShape::new(
            e(n),
            e(base),
            e(edges),
            e(mul(edges, voices)?),
            e(if edges > 0 { voices } else { 0 }),
            e(voices),
            e(cables),
        ))?,
        modulation: ModulationWorkStorageQuote::for_shape(ModulationWorkShape::new(
            e(mods),
            e(modulation),
        ))?,
        arena: ArenaStorageQuote::for_buffers(e(widths))?,
        steps: e(steps),
    })
}
fn script_bounds(scripts: usize) -> Result<PreparedBytes, PreparationStorageError> {
    let per_script_inputs = perty_script::MAX_SOURCES + perty_script::SCRIPT_MAX_PARAMS;
    let per_script_constants = perty_script::MAX_INSTRUCTIONS + perty_script::SCRIPT_MAX_PARAMS;
    let per_script = STORAGE.add(
        STORAGE.add(
            STORAGE.bytes::<crate::script::PreparedInput>(per_script_inputs)?,
            STORAGE.bytes::<perty_script::RegOp>(perty_script::MAX_INSTRUCTIONS)?,
        )?,
        STORAGE.bytes::<f32>(per_script_constants)?,
    )?;
    STORAGE.add(
        STORAGE.bytes::<crate::script::PreparedScript>(scripts)?,
        repeat(per_script, scripts)?,
    )
}
fn repeat(bytes: PreparedBytes, count: usize) -> Result<PreparedBytes, PreparationStorageError> {
    bytes
        .get()
        .checked_mul(u64::try_from(count).map_err(|_| layout())?)
        .map(PreparedBytes::measured)
        .ok_or_else(layout)
}
fn sampler_bounds(
    s: NativeSamplerStorageShape,
) -> Result<(PreparedBytes, PreparedBytes), CompilationStorageError> {
    let n = s.nodes.get();
    let zones = usize::try_from(s.zones.get()).map_err(|_| layout())?;
    let mut held = STORAGE.add(
        STORAGE.bytes::<crate::sample::prepared::PreparedSamplerMap>(n)?,
        STORAGE.bytes::<crate::sample::prepared::PreparedSamplerZone>(mul(n, zones)?)?,
    )?;
    let mut build = held;
    if n > 0 {
        let required = crate::sample::selection::SelectionRequirements::for_zone_count(s.zones)
            .map_err(CompilationStorageError::NativeSelector)?;
        held = STORAGE.add(
            held,
            repeat(
                required
                    .retained_backing_bound()
                    .map_err(CompilationStorageError::NativeSelector)?,
                n,
            )?,
        )?;
        build = STORAGE.add(
            build,
            repeat(
                required
                    .construction_backing_bound()
                    .map_err(CompilationStorageError::NativeSelector)?,
                n,
            )?,
        )?;
    }
    Ok((build, held))
}
#[cfg(test)]
mod tests;
