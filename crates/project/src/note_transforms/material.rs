//! Admit source material and compile the transform program.
use super::*;

impl ProjectDocument {
    pub(super) fn prepare_transform_material<'a>(
        &'a self,
        target: NotePipelineTarget,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        limits: NoteTransformLimits,
        input: Preparation<'a>,
    ) -> Result<(PreparedNoteTransforms, NoteMaterialCount, NoteMaterialCount), ExecutionError>
    {
        let pattern = self.resolve_target_pattern(target)?;
        // Bound source hosts before allocating one cached program per distinct
        // bound graph, so an undersized source budget cannot first allocate
        // programs for every note in an arbitrarily large document.
        let sources = match input.sources {
            Some(sources) => sources,
            None => match target {
                NotePipelineTarget::Placement(placement) => self.prepare_note_sources(
                    placement,
                    placement_pass,
                    transport_pass,
                    limits.sources,
                )?,
                NotePipelineTarget::Pattern { pattern, .. } => self
                    .prepare_selected_pattern_sources(
                        pattern,
                        placement_pass,
                        transport_pass,
                        limits.sources,
                        None,
                    )?,
            },
        };
        let quote = NotePreparationStorageQuote::for_pattern(self, pattern, limits)?;
        let raw_onsets = prepare_raw_onsets(&sources, input.controls.is_some())?;
        let requires_seeded = if input.generation.is_some() {
            match pattern.note_graph {
                Some(graph) => {
                    self.analyze_note_graph(graph, limits.graph)?.seeded_input()
                        == NoteGridSeedInput::Required
                }
                None => true,
            }
        } else {
            true
        };
        let programs = self.prepare_program_cache(
            pattern,
            requires_seeded,
            quote.cache_entries(),
            limits.graph,
            input.controls,
            ProgramCapabilities {
                seeded: input.random.is_some(),
                generation: input.generation.is_some(),
                arpeggiation: input.arpeggiation.is_some(),
                scripts: input.scripts,
            },
        )?;
        let _material_quote = NoteMaterialStorageQuote::for_limits(limits)?;
        let mut ledger = Ledger {
            stream_domain: input.stream_domain,
            stream_rejections: reserve_metadata(
                if input.stream_domain.is_some() {
                    limits.material.get()
                } else {
                    0
                },
                "stream rejections",
            )?,
            limits,
            work: input
                .scripts
                .map_or(NoteTransformWork::new(0), |scripts| scripts.work),
            random: input.random,
            probability_rejections: NoteMaterialCount::new(0),
            script_rejections: NoteMaterialCount::new(0),
            generation: input.generation,
            arpeggiation: input.arpeggiation,
        };
        ledger.material(sources.ornamented().len(), None)?;
        let mut by_note = SourcePartition::prepare(&sources, &mut ledger)?;
        let mut seeded = MaterialBuffer::prepare(limits.material)?;
        for source in sources.raw().iter().filter(|_| requires_seeded) {
            let NoteOrigin::Authored(id) = source.occurrence().origin() else {
                return Err(NoteTransformError::Placement.into());
            };
            let program = source
                .note_graph()
                .map(|graph| {
                    programs
                        .get(&graph)
                        .ok_or(NoteGridAnalysisError::NotNoteGraph(graph))
                })
                .transpose()?;
            let mut notes = match by_note.take(id)? {
                Some(notes) => notes,
                None if program.is_some_and(|p| !p.requires_seeded) => Vec::new(),
                None => return Err(NoteTransformError::SourcePartition { note: id }.into()),
            };
            ledger.filter_stream(&mut notes, NoteStreamBoundary::Input)?;
            if let Some(random) = ledger.random {
                ledger.charge(None)?;
                if let Some(probability) = source.expression().and_then(|e| e.probability)
                    && !random
                        .note_probability(source.occurrence())
                        .keeps(probability)
                {
                    ledger.reject(notes.len(), None)?;
                    continue;
                }
            }
            if let Some(program) = program {
                notes = self.run_transforms(
                    program,
                    NoteHost::Note(id),
                    notes,
                    &mut ledger,
                    &[source.onset()],
                )?;
            }
            for note in notes {
                ledger.emit(&mut seeded, note, None)?;
            }
        }
        let seeded = seeded.finish()?;
        let notes = if let Some(graph) = pattern.note_graph {
            let program = programs
                .get(&graph)
                .ok_or(NoteGridAnalysisError::NotNoteGraph(graph))?;
            self.run_transforms(
                program,
                NoteHost::Pattern(pattern.id),
                seeded,
                &mut ledger,
                &raw_onsets,
            )?
        } else {
            seeded
        };
        Ok((
            PreparedNoteTransforms {
                stream_rejections: ledger.stream_rejections,
                sources,
                notes,
                work: ledger.work,
            },
            ledger.probability_rejections,
            ledger.script_rejections,
        ))
    }

    pub(super) fn prepare_program_cache<'a>(
        &'a self,
        pattern: &crate::patterns::Pattern,
        requires_seeded: bool,
        entries: NotePreparationEntries,
        limits: NoteGridAnalysisLimits,
        controls: Option<&ControlCache<'a>>,
        capability: ProgramCapabilities<'a>,
    ) -> Result<FixedMap<GraphId, Program<'a>>, NoteTransformError> {
        let mut programs = FixedMap::prepare(entries, "program cache")?;
        for graph in pattern.note_graph.into_iter().chain(
            pattern
                .notes
                .iter()
                .filter(|_| requires_seeded)
                .filter_map(|note| note.note_graph),
        ) {
            if !programs.contains_key(&graph) {
                let _previous = programs.insert(
                    graph,
                    self.prepare_transform_program(
                        graph,
                        limits,
                        controls.and_then(|cache| cache.get(&graph)),
                        capability,
                    )?,
                )?;
            }
        }
        Ok(programs)
    }

    pub(super) fn prepare_transform_program<'a>(
        &'a self,
        graph: GraphId,
        limits: NoteGridAnalysisLimits,
        controls: Option<&ControlGraph<'a>>,
        capability: ProgramCapabilities<'a>,
    ) -> Result<Program<'a>, NoteTransformError> {
        let analysis = self.analyze_note_graph(graph, limits)?;
        let graph_data = self
            .data()
            .note_graphs
            .iter()
            .find(|g| g.id == graph)
            .ok_or(NoteGridAnalysisError::NotNoteGraph(graph))?;
        let mut stages = reserve_metadata(graph_data.nodes.len(), "program stages")?;
        let mut generator = None;
        for node in analysis.stream_spine() {
            let config = graph_config(graph_data, *node)?;
            if matches!(config, NoteGridConfig::Euclidean { .. }) && capability.generation {
                generator = Some((*node, config));
                continue;
            }
            let fan_out = match config {
                NoteGridConfig::Arpeggiator(arp) if capability.arpeggiation => Some((
                    if arp.mode == crate::note_grid::ArpMode::Custom {
                        arp.custom.len()
                    } else {
                        0
                    },
                    16,
                )),
                NoteGridConfig::Script { .. }
                    if capability
                        .scripts
                        .is_some_and(|cache| cache.programs.contains_key(node)) =>
                {
                    None
                }
                NoteGridConfig::ScaleQuantize { .. } | NoteGridConfig::Delay { .. } => None,
                NoteGridConfig::Humanize { .. } if capability.seeded => None,
                NoteGridConfig::ProbabilityGate { .. }
                    if capability.seeded
                        && (controls.is_some_and(|controls| controls.contains_key(node))
                            || !graph_data.edges.iter().any(|edge| {
                                edge.to == *node
                                    && matches!(
                                        &edge.input,
                                        crate::note_grid::NoteInput::Control(_)
                                    )
                            })) =>
                {
                    None
                }
                NoteGridConfig::Chord {
                    intervals,
                    selection,
                    ..
                } => Some((selection.active_intervals(intervals).len(), 8)),
                NoteGridConfig::Ratchet { count, .. } => Some((
                    usize::try_from(count.get())
                        .map_err(|_| NoteTransformError::Arithmetic { node: *node })?,
                    16,
                )),
                _ => return Err(NoteTransformError::Unsupported { graph, node: *node }),
            };
            if let Some((required, capacity)) = fan_out
                && required > capacity
            {
                return Err(NoteTransformError::FanOut {
                    node: *node,
                    required: NoteMaterialCount::new(required),
                    capacity: NoteMaterialCount::new(capacity),
                });
            }
            push_metadata(&mut stages, (*node, config), "program stages")?;
        }
        Ok(Program {
            stages,
            controls: controls
                .map(ControlGraph::try_copy)
                .transpose()?
                .unwrap_or_else(ControlGraph::empty),
            generator,
            requires_seeded: analysis.seeded_input() == NoteGridSeedInput::Required,
            scripts: capability.scripts,
        })
    }
}
