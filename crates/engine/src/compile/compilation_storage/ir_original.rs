//! Complete e4d516ee borrowed-IR quote, only method name/visibility changed.
use super::*;
impl CompilationStorageQuote {
    pub(super) fn for_graph_original(ir: &GraphIr) -> Result<Self, CompilationStorageError> {
        let c = Ceilings::for_graph(ir)?;
        let validation = crate::validate::ValidationStorageQuote::for_graph(ir)?;
        let latency = crate::latency::LatencyStorageQuote::for_graph(ir)?;
        let report = crate::report::ReportStorageQuote::for_graph(ir)?;
        let routing = RoutingStorageQuote::for_graph(ir)?;
        let samples = SampleSelectionStorageQuote::for_graph(ir)?;
        let warnings = CompilerWarningStorageQuote::for_graph(ir)?;
        let tail = PostLoweringStorageQuote::for_graph(ir, c.steps)?;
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
}
