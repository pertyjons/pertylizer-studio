//! Prepare scripted transforms and their script cache.
use super::*;

impl ProjectDocument {
    /// Finite Script, Arpeggiator and previously qualified Note Grid execution.
    /// Preserves exact unwritten fields and source intent. The finite generator
    /// window does not imply playback clipping or generated prehistory recovery.
    pub fn prepare_scripted_note_transforms(
        &self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        window: GeneratorWindow,
        limits: NoteTransformLimits,
        clock_capacity: NoteClockSegmentCount,
    ) -> Result<PreparedScriptedNoteTransforms, ScriptedNoteTransformError> {
        self.prepare_scripted_note_transforms_with_request(NoteTransformRequest {
            target: NotePipelineTarget::Placement(placement),
            placement_pass,
            transport_pass,
            window,
            limits,
            clock_capacity,
            stream_domain: None,
        })
    }
    pub(crate) fn prepare_scripted_note_transforms_with_request(
        &self,
        request: NoteTransformRequest,
    ) -> Result<PreparedScriptedNoteTransforms, ScriptedNoteTransformError> {
        let NoteTransformRequest {
            target,
            placement_pass,
            transport_pass,
            window,
            limits,
            clock_capacity,
            stream_domain,
        } = request;
        let (sources, controls, tempo_required) =
            self.prepare_generation_inputs(target, placement_pass, transport_pass, limits)?;
        let random = self.data().seed.map(NoteRandomContext::new);
        // Straight authored notes have no random operand. Preserve an absent
        // seed, while still refusing graph processing and probability gates
        // that would otherwise run without their explicit seed context.
        if random.is_none()
            && (controls.keys().next().is_some()
                || sources.raw().iter().any(|source| {
                    source
                        .expression()
                        .is_some_and(|expression| expression.probability.is_some())
                }))
        {
            return Err(ControlledNoteTransformError::MissingProjectSeed.into());
        }
        let scripts =
            self.prepare_script_cache(|| controls.keys().copied(), limits.graph, limits.work)?;
        let (binding, clock) = match target {
            NotePipelineTarget::Placement(placement) => {
                let binding = self.placement_clock_binding(placement, placement_pass)?;
                let clock = if tempo_required {
                    Some(
                        self.prepare_placement_note_clock(
                            placement,
                            placement_pass,
                            clock_capacity,
                        )?
                        .into_project_clock(),
                    )
                } else {
                    None
                };
                (NoteClockBinding::from(binding), clock)
            }
            NotePipelineTarget::Pattern {
                origin, local_end, ..
            } => {
                let binding = NoteClockBinding::for_pattern(origin);
                let _origin_point = binding.at_tick(LocalNoteTick::new(0))?;
                let _end_point = binding.at_tick(local_end)?;
                let clock = if tempo_required {
                    Some(
                        self.prepare_project_note_clock(clock_capacity)
                            .map_err(PlacementNoteClockError::from)?,
                    )
                } else {
                    None
                };
                (binding, clock)
            }
        };
        let (material, probability_rejections, script_rejections) = self
            .prepare_transform_material(
                target,
                placement_pass,
                transport_pass,
                limits,
                Preparation {
                    stream_domain,
                    random,
                    sources: Some(sources),
                    controls: Some(&controls),
                    scripts: Some(&scripts),
                    generation: Some(GenerationContext {
                        target,
                        placement_pass,
                        transport_pass,
                        window,
                    }),
                    arpeggiation: Some(ArpeggiationContext {
                        binding,
                        clock: clock.as_ref(),
                    }),
                },
            )?;
        let diagnostics = scripts.into_diagnostics()?;
        Ok(PreparedScriptedNoteTransforms {
            material: PreparedSeededNoteTransforms {
                material,
                probability_rejections,
            },
            script_rejections,
            diagnostics,
        })
    }

    pub fn check_imported_note_graph_sources<I: Iterator<Item = GraphId>>(
        &self,
        graphs: impl Fn() -> I,
        graph_limits: NoteGridAnalysisLimits,
        source_work: NoteTransformWork,
    ) -> Result<CheckedImportedNoteSources, ScriptedNoteTransformError> {
        let quote = NoteScriptCacheStorageQuote::for_iter(self, graphs(), graph_limits)?;
        let mut inactive_scripts =
            reserve_metadata(quote.program_entries().get(), "inactive scripts")?;
        for graph in graphs() {
            let analysis = self
                .analyze_note_graph(graph, graph_limits)
                .map_err(NoteTransformError::from)?;
            let data = self
                .data()
                .note_graphs
                .iter()
                .find(|g| g.id == graph)
                .ok_or(NoteTransformError::Analysis(
                    NoteGridAnalysisError::NotNoteGraph(graph),
                ))?;
            for node in &data.nodes {
                if analysis.active_nodes().contains(&node.id) && node.config.value_output() {
                    let _checked = ControlSource::prepare(graph, node.id, &node.config)?;
                }
                if matches!(node.config, NoteGridConfig::Script { .. })
                    && !analysis.stream_spine().contains(&node.id)
                {
                    push_metadata(
                        &mut inactive_scripts,
                        crate::note_script::InactiveNoteScript {
                            graph,
                            node: node.id,
                        },
                        "inactive scripts",
                    )?;
                }
            }
        }
        let cache = self.prepare_script_cache(graphs, graph_limits, source_work)?;
        let diagnostics = cache.into_diagnostics()?;
        Ok(CheckedImportedNoteSources {
            diagnostics,
            inactive_scripts,
        })
    }

    pub(super) fn prepare_script_cache<I: Iterator<Item = GraphId>>(
        &self,
        graphs: impl Fn() -> I,
        graph_limits: NoteGridAnalysisLimits,
        source_work: NoteTransformWork,
    ) -> Result<ScriptCache<'_>, ScriptedNoteTransformError> {
        let quote = NoteScriptCacheStorageQuote::for_iter(self, graphs(), graph_limits)?;
        let mut cache = ScriptCache {
            programs: FixedMap::prepare(quote.program_entries(), "script cache")?,
            work: NoteTransformWork::new(0),
        };
        for graph in graphs() {
            let analysis = self
                .analyze_note_graph(graph, graph_limits)
                .map_err(NoteTransformError::from)?;
            let data = self
                .data()
                .note_graphs
                .iter()
                .find(|g| g.id == graph)
                .ok_or(NoteTransformError::Analysis(
                    NoteGridAnalysisError::NotNoteGraph(graph),
                ))?;
            for node in analysis.stream_spine() {
                let Some(NoteGridConfig::Script { source }) =
                    data.nodes.iter().find(|n| n.id == *node).map(|n| &n.config)
                else {
                    continue;
                };
                let required = cache
                    .work
                    .get()
                    .checked_add(source.len())
                    .and_then(|n| n.checked_add(1))
                    .filter(|n| *n <= source_work.get())
                    .ok_or(NoteTransformError::Work {
                        node: Some(*node),
                        capacity: source_work,
                    })?;
                cache.work = NoteTransformWork::new(required);
                let mut controls = [None; 4];
                for edge in data.edges.iter().filter(|e| e.to == *node) {
                    let crate::note_grid::NoteInput::Control(port) = &edge.input else {
                        continue;
                    };
                    let index = match port.as_str() {
                        "in1" => 0,
                        "in2" => 1,
                        "in3" => 2,
                        "in4" => 3,
                        _ => {
                            return Err(ScriptedNoteTransformError::Script {
                                graph,
                                node: *node,
                                cause: NoteScriptError::Binding,
                            });
                        }
                    };
                    let config = data
                        .nodes
                        .iter()
                        .find(|n| n.id == edge.from)
                        .map(|n| &n.config)
                        .ok_or(NoteTransformError::Analysis(
                            NoteGridAnalysisError::MissingNode(edge.from),
                        ))?;
                    let control =
                        ControlSource::prepare(graph, edge.from, config).map_err(|cause| {
                            ScriptedNoteTransformError::Script {
                                graph,
                                node: *node,
                                cause: NoteScriptError::Control(cause),
                            }
                        })?;
                    let slot =
                        controls
                            .get_mut(index)
                            .ok_or(ScriptedNoteTransformError::Script {
                                graph,
                                node: *node,
                                cause: NoteScriptError::Binding,
                            })?;
                    if slot.replace(control).is_some() {
                        return Err(ScriptedNoteTransformError::Script {
                            graph,
                            node: *node,
                            cause: NoteScriptError::Binding,
                        });
                    }
                }
                let script = PreparedScript::compile(graph, source, controls).map_err(|cause| {
                    ScriptedNoteTransformError::Script {
                        graph,
                        node: *node,
                        cause,
                    }
                })?;
                let _replaced = cache.programs.insert(*node, script)?;
            }
        }
        Ok(cache)
    }
}
