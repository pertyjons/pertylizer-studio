//! Generator inputs, control graphs and Euclidean triggers.
use super::*;

impl ProjectDocument {
    pub(super) fn prepare_generation_inputs(
        &self,
        target: NotePipelineTarget,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        limits: NoteTransformLimits,
    ) -> Result<(PreparedNoteSources, ControlCache<'_>, bool), ControlledNoteTransformError> {
        let pattern = self.resolve_target_pattern(target)?;
        // Bound hosts before allocating graph-analysis/cache entries.
        if pattern.notes.len() > limits.sources.get() {
            return Err(NoteTransformError::Sources(NoteSourceError::Capacity {
                required: NoteSourceCount::new(pattern.notes.len()),
                capacity: limits.sources,
            })
            .into());
        }
        let quote = NotePreparationStorageQuote::for_pattern(self, pattern, limits)?;
        let pattern_requires = match pattern.note_graph {
            Some(graph) => {
                self.analyze_note_graph(graph, limits.graph)
                    .map_err(NoteTransformError::from)?
                    .seeded_input()
                    == NoteGridSeedInput::Required
            }
            None => true,
        };
        let mut selected =
            SelectedNoteIds::prepare(quote.raw_hosts()).map_err(NoteTransformError::from)?;
        if pattern_requires {
            let mut inputs = FixedMap::prepare(
                NotePreparationEntries::new(quote.raw_hosts().get()),
                "seed decisions",
            )?;
            for note in &pattern.notes {
                let required = if let Some(graph) = note.note_graph {
                    if !inputs.contains_key(&graph) {
                        let _previous = inputs.insert(
                            graph,
                            self.analyze_note_graph(graph, limits.graph)
                                .map_err(NoteTransformError::from)?
                                .seeded_input()
                                == NoteGridSeedInput::Required,
                        )?;
                    }
                    *inputs.get(&graph).ok_or(NoteTransformError::Analysis(
                        NoteGridAnalysisError::NotNoteGraph(graph),
                    ))?
                } else {
                    true
                };
                if required {
                    selected.insert(note.id).map_err(NoteTransformError::from)?;
                }
            }
        }
        let sources = match target {
            NotePipelineTarget::Placement(placement) => self.prepare_selected_sources(
                placement,
                placement_pass,
                transport_pass,
                limits.sources,
                Some(&selected),
            ),
            NotePipelineTarget::Pattern { pattern, .. } => self.prepare_selected_pattern_sources(
                pattern,
                placement_pass,
                transport_pass,
                limits.sources,
                Some(&selected),
            ),
        }
        .map_err(NoteTransformError::from)?;
        let mut controls = ControlCache::prepare(quote.cache_entries(), "control cache")?;
        let mut tempo_required = false;
        for graph in pattern.note_graph.into_iter().chain(
            pattern
                .notes
                .iter()
                .filter(|_| pattern_requires)
                .filter_map(|n| n.note_graph),
        ) {
            if !controls.contains_key(&graph) {
                let analysis = self
                    .analyze_note_graph(graph, limits.graph)
                    .map_err(NoteTransformError::from)?;
                tempo_required |= analysis
                    .native_external_reads()
                    .iter()
                    .any(|read| read.source == crate::note_grid::NoteGridReadSource::Tempo);
                let _previous =
                    controls.insert(graph, self.prepare_control_graph(graph, limits.graph)?)?;
            }
        }
        Ok((sources, controls, tempo_required))
    }

    pub(super) fn prepare_control_graph(
        &self,
        graph: GraphId,
        limits: NoteGridAnalysisLimits,
    ) -> Result<ControlGraph<'_>, ControlledNoteTransformError> {
        let analysis = self
            .analyze_note_graph(graph, limits)
            .map_err(NoteTransformError::from)?;
        let graph_data = self
            .data()
            .note_graphs
            .iter()
            .find(|g| g.id == graph)
            .ok_or(NoteTransformError::Analysis(
                NoteGridAnalysisError::NotNoteGraph(graph),
            ))?;
        let mut sources = ControlGraph::prepare(
            NotePreparationEntries::new(graph_data.nodes.len()),
            "control graph",
        )?;
        for node in analysis.stream_spine() {
            if !matches!(
                graph_config(graph_data, *node)?,
                NoteGridConfig::ProbabilityGate { .. }
            ) {
                continue;
            }
            for edge in graph_data.edges.iter().filter(|edge| {
                edge.to == *node && matches!(&edge.input, crate::note_grid::NoteInput::Control(_))
            }) {
                let config = graph_config(graph_data, edge.from)?;
                let source = ControlSource::prepare(graph, edge.from, config)?;
                if sources.insert(*node, source)?.is_some() {
                    return Err(
                        NoteTransformError::Analysis(NoteGridAnalysisError::InputWriter(*node))
                            .into(),
                    );
                }
            }
        }
        Ok(sources)
    }

    pub(super) fn generate_euclidean(
        &self,
        node: NodeId,
        config: &NoteGridConfig,
        host: NoteHost,
        ledger: &mut Ledger<'_>,
    ) -> Result<Vec<NoteSourceRecord>, NoteTransformError> {
        let NoteGridConfig::Euclidean {
            steps,
            pulses,
            rotation,
            step_length,
            pitch,
            velocity,
        } = config
        else {
            return Err(NoteTransformError::Arithmetic { node });
        };
        let context = ledger
            .generation
            .ok_or(NoteTransformError::Arithmetic { node })?;
        let steps = u64::from(steps.get());
        let pulses = u64::from(pulses.get()).min(steps);
        let mut notes = MaterialBuffer::prepare(ledger.limits.material)?;
        if steps == 0 || pulses == 0 || step_length.as_u64() == 0 {
            return notes.finish();
        }
        let Some(mut tick) = context.window.first_boundary(*step_length) else {
            return notes.finish();
        };
        while tick < context.window.end() {
            ledger.charge(Some(node))?;
            let step = tick
                .get()
                .div_euclid(i128::from(step_length.as_u64()))
                .rem_euclid(i128::from(steps));
            let step = u64::try_from(step).map_err(|_| NoteTransformError::Arithmetic { node })?;
            let rotated = (step + u64::from(rotation.get()) % steps) % steps;
            // Both operands are at most u32::MAX; their product fits u64.
            if (rotated * pulses) % steps < pulses {
                let occurrence = match context.target {
                    NotePipelineTarget::Placement(placement) => self.generated_occurrence(
                        placement,
                        host,
                        node,
                        tick,
                        context.placement_pass,
                        context.transport_pass,
                    ),
                    NotePipelineTarget::Pattern { pattern, .. } => self
                        .pattern_generated_occurrence(
                            pattern,
                            host,
                            node,
                            tick,
                            context.placement_pass,
                            context.transport_pass,
                        ),
                }
                .map_err(|cause| NoteTransformError::Occurrence { node, cause })?;
                let note =
                    NoteSourceRecord::generated(occurrence, tick, *step_length, *pitch, *velocity);
                ledger.emit(&mut notes, note, Some(node))?;
            }
            let Some(next) = tick.get().checked_add(i128::from(step_length.as_u64())) else {
                break;
            };
            tick = LocalNoteTick::new(next);
        }
        notes.finish()
    }
}
