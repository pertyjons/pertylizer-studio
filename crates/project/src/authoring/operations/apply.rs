//! Apply one operation to a candidate document.
use super::*;

pub(super) struct OperationState {
    pub(super) created: Vec<EntityIdentity>,
    pub(super) touched: BTreeSet<EditedEntity>,
    tracks: Vec<Option<TrackId>>,
    pub(super) samples: samples::SampleState,
    pub(super) additional_preparation_bytes: u64,
    factories: factories::FactoryState,
}
impl OperationState {
    pub(super) fn new(assets: crate::assets::CanonicalAssets) -> Self {
        Self {
            created: vec![],
            touched: BTreeSet::new(),
            tracks: vec![],
            samples: samples::SampleState::new(assets),
            additional_preparation_bytes: 0,
            factories: factories::FactoryState::new(),
        }
    }
    pub(super) fn finish_step(&mut self, track: Option<TrackId>) {
        self.tracks.push(track);
        self.samples.finish_step();
        self.factories.finish_step();
    }
}

pub(super) fn apply_operation(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    operation: ProjectOperation,
    state: &mut OperationState,
) -> Result<Option<TrackId>, EditError> {
    let OperationState {
        created,
        touched,
        tracks,
        samples,
        factories,
        ..
    } = state;
    match operation {
        ProjectOperation::InsertRecordedSampler(request) => {
            audio_import::apply(candidate, base, batch, *request, state)?;
            Ok(None)
        }
        ProjectOperation::CommitNotes(commit) => {
            note_commit::apply(candidate, base, batch, commit, created, touched)?;
            Ok(None)
        }
        ProjectOperation::LocalGraph(edit) => {
            locals::edit(
                candidate,
                base,
                factories,
                batch,
                edit,
                &mut factories::FactoryEffects {
                    created,
                    touched,
                    samples,
                },
            )?;
            Ok(None)
        }
        ProjectOperation::BindInstrument { track, instrument } => {
            locals::bind_track(
                candidate, base, factories, tracks, track, instrument, touched,
            )?;
            Ok(None)
        }
        ProjectOperation::Editor(edit) => {
            editing::editor(candidate, base, factories, batch, edit, created, touched)?;
            Ok(None)
        }
        ProjectOperation::Musical(edit) => {
            editing::musical(candidate, base, factories, edit, touched)?;
            Ok(None)
        }
        ProjectOperation::SetNodeConfiguration {
            graph,
            node,
            configuration,
        } => {
            let graph = locals::graph(base, factories, graph)?;
            let node = locals::node(base, factories, graph, node)?;
            editing::configuration(
                candidate,
                base,
                batch,
                graph,
                node,
                configuration,
                &mut factories::FactoryEffects {
                    created,
                    touched,
                    samples,
                },
            )?;
            Ok(None)
        }
        ProjectOperation::Grid(edit) => {
            grids::apply(candidate, base, batch, edit, created, touched)?;
            Ok(None)
        }
        ProjectOperation::SetGridField { node, change } => {
            if super::super::parameter_fields::grid::GridSource::find(base.data(), node).is_none() {
                return Err(EditError::Missing(EntityIdentity::of(node)));
            }
            super::super::parameter_fields::grid::apply(candidate, node, &change)?;
            grids::references(candidate, node, base)?;
            touched.insert(EditedEntity::Node(node));
            Ok(None)
        }
        ProjectOperation::SetParameterField { node, change } => {
            if !super::super::parameter_fields::nodes(base).any(|(_, id, _)| id == node) {
                return Err(EditError::Missing(EntityIdentity::of(node)));
            }
            let target = candidate
                .parameter_module_mut(node)
                .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
            change.apply(target)?;
            touched.insert(EditedEntity::Node(node));
            Ok(None)
        }
        ProjectOperation::SetDeclaredScriptParameter {
            node,
            parameter,
            value,
        } => {
            let owner = super::super::parameter_fields::script_owner(base.data(), node)
                .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
            let module = candidate
                .parameter_module_mut(owner)
                .ok_or(EditError::Missing(EntityIdentity::of(owner)))?;
            module.for_each_script_mut(owner, &mut |id, script| {
                if id == node {
                    super::super::parameter_fields::change_script(script, parameter, value)?;
                }
                Ok::<(), EditError>(())
            })?;
            touched.insert(EditedEntity::Node(owner));
            Ok(None)
        }
        ProjectOperation::SetNodeDescription {
            graph,
            node,
            description,
        } => {
            let graph = locals::graph(base, factories, graph)?;
            let node = locals::node(base, factories, graph, node)?;
            let target = candidate
                .dsp_graphs_mut()
                .find(|g| g.id == graph)
                .and_then(|g| g.nodes.iter_mut().find(|n| n.id == node))
                .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
            target.description = description;
            touched.insert(EditedEntity::Node(node));
            Ok(None)
        }
        ProjectOperation::SetScriptValues {
            graph,
            node,
            values,
        } => {
            let graph = locals::graph(base, factories, graph)?;
            let node = locals::node(base, factories, graph, node)?;
            editing::script_values(candidate, graph, node, values, touched)?;
            Ok(None)
        }
        ProjectOperation::SetProjectSeed(seed) => {
            candidate.seed = Some(seed);
            touched.insert(EditedEntity::Seed);
            Ok(None)
        }
        ProjectOperation::ResetSong(reset) => {
            replacement::reset_song(candidate, reset, touched);
            Ok(None)
        }
        ProjectOperation::ReplaceInstrumentPatch { instrument, draft } => {
            factories::replace_patch(
                candidate,
                base,
                batch,
                instrument,
                *draft,
                &mut factories::FactoryEffects {
                    created,
                    touched,
                    samples,
                },
            )?;
            Ok(None)
        }
        ProjectOperation::CreateInstrument(draft) => {
            let track = factories::instrument(
                candidate,
                base,
                batch,
                *draft,
                &mut factories::FactoryEffects {
                    created,
                    touched,
                    samples,
                },
            )?;
            let instrument = candidate.instruments.last().ok_or(EditError::Invalid(
                "instrument factory produced no instrument",
            ))?;
            factories.pending_instrument = Some(factories::InstrumentOutput::capture(instrument));
            Ok(track)
        }
        ProjectOperation::AddNode { graph, draft } => {
            let graph = locals::graph(base, factories, graph)?;
            let node = factories::add_node(
                candidate,
                base,
                batch,
                graph,
                draft,
                &mut factories::FactoryEffects {
                    created,
                    touched,
                    samples,
                },
            )?;
            factories.pending_node = Some((graph, node));
            Ok(None)
        }
        ProjectOperation::CreatePattern(draft) => {
            factories.create_pattern(
                candidate,
                base,
                batch,
                draft,
                &mut factories::FactoryEffects {
                    created,
                    touched,
                    samples,
                },
            )?;
            Ok(None)
        }
        ProjectOperation::AddNote { pattern, draft } => {
            let pattern = factories.pattern(base, pattern)?;
            let _note = factories::add_note(
                candidate,
                base,
                batch,
                pattern,
                draft,
                &mut factories::FactoryEffects {
                    created,
                    touched,
                    samples,
                },
            )?;
            Ok(None)
        }
        ProjectOperation::AddNoteInLane {
            pattern,
            draft,
            lane,
        } => {
            let pattern = factories.pattern(base, pattern)?;
            let note = factories::add_note(
                candidate,
                base,
                batch,
                pattern,
                draft,
                &mut factories::FactoryEffects {
                    created,
                    touched,
                    samples,
                },
            )?;
            (candidate.editor.note_lanes).push(crate::editor::NoteLaneIntent { note, lane });
            touched.insert(EditedEntity::ProjectEditor);
            Ok(None)
        }
        ProjectOperation::SetScriptSource {
            graph,
            node,
            source,
            reserve_names,
        } => {
            let graph = locals::graph(base, factories, graph)?;
            let node = locals::node(base, factories, graph, node)?;
            factories::script_source(candidate, graph, node, source, reserve_names, touched)?;
            Ok(None)
        }
        ProjectOperation::SetScriptBindings {
            graph,
            node,
            bindings,
        } => {
            let graph = locals::graph(base, factories, graph)?;
            let node = locals::node(base, factories, graph, node)?;
            factories::script_bindings(candidate, graph, node, bindings, touched)?;
            Ok(None)
        }
        ProjectOperation::ForkInstrument(_) => Err(EditError::Invalid(
            "instrument fork must be the sole atomic operation",
        )),
        ProjectOperation::SetSampleDefaults { sample, defaults } => {
            samples::defaults(candidate, base, sample, defaults)?;
            touched.insert(EditedEntity::Sample(sample));
            Ok(None)
        }
        ProjectOperation::EditSampleMap { map, action } => {
            samples::edit_map(candidate, base, batch, map, action, created, touched)?;
            Ok(None)
        }
        ProjectOperation::ImportPcmSample(import) => {
            samples.import(candidate, batch, import, created, touched)?;
            Ok(None)
        }
        ProjectOperation::BindSamplerMap { graph, node, map } => {
            samples.bind(candidate, base, graph, node, map, touched)?;
            Ok(None)
        }
        ProjectOperation::SetNotePitch {
            pattern,
            note,
            pitch,
        } => {
            edits::note_pitch(candidate, base, pattern, note, pitch, touched)?;
            Ok(None)
        }
        ProjectOperation::Graph(edit) => {
            edits::graph(candidate, base, batch, edit, created, touched)?;
            Ok(None)
        }
        ProjectOperation::Track(edit) => {
            edits::track(candidate, base, edit, touched)?;
            Ok(None)
        }
        ProjectOperation::Routing(edit) => {
            edits::routing(candidate, base, edit, touched)?;
            Ok(None)
        }
        ProjectOperation::Instrument(edit) => {
            edits::instrument(candidate, base, edit, touched)?;
            Ok(None)
        }
        ProjectOperation::Automation(edit) => {
            edits::automation(candidate, base, batch, edit, tracks, created, touched)?;
            Ok(None)
        }
        ProjectOperation::Delete(edit) => {
            edits::delete(candidate, base, edit, touched)?;
            Ok(None)
        }
        ProjectOperation::CreateTrack(draft) => {
            edits::validate_track_draft(base, &draft)?;
            let id = batch.allocate()?;
            let track = match draft {
                CreateTrack::Instrument {
                    metadata,
                    instrument,
                    mix,
                    sends,
                } => Track::Instrument(InstrumentTrack {
                    id,
                    metadata,
                    instrument,
                    mix,
                    sends,
                    automation: vec![],
                }),
                CreateTrack::Automation {
                    metadata,
                    enabled,
                    target,
                } => Track::Automation(AutomationTrack {
                    id,
                    metadata,
                    enabled,
                    target,
                    automation: vec![],
                }),
            };
            candidate.tracks.push(track);
            created.push(EntityIdentity::of(id));
            touched.insert(EditedEntity::Track(id));
            Ok(Some(id))
        }
        ProjectOperation::CreateReturn(draft) => {
            factories::create_return(
                candidate,
                base,
                batch,
                draft,
                &mut factories::FactoryEffects {
                    created,
                    touched,
                    samples,
                },
            )?;
            Ok(None)
        }
        ProjectOperation::SetParameterBase { graph, node, value } => {
            let original = base
                .dsp_graph(graph)
                .ok_or(EditError::Missing(EntityIdentity::of(graph)))?;
            if !original.nodes.iter().any(|n| n.id == node) {
                return Err(EditError::Missing(EntityIdentity::of(node)));
            }
            let graph = candidate
                .dsp_graphs_mut()
                .find(|g| g.id == graph)
                .ok_or(EditError::Missing(EntityIdentity::of(graph)))?;
            let target = graph
                .nodes
                .iter_mut()
                .find(|n| n.id == node)
                .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
            match (&mut target.definition, value) {
                (NodeDefinition::Amplifier(config), ParameterBaseValue::AmplifierLevel(v)) => {
                    config.level = v
                }
                (NodeDefinition::Amplifier(config), ParameterBaseValue::AmplifierPan(v)) => {
                    config.pan = v
                }
                (
                    NodeDefinition::Oscillator(config),
                    ParameterBaseValue::OscillatorFrequency(v),
                ) => config.frequency = v,
                _ => return Err(EditError::ParameterKind),
            }
            touched.insert(EditedEntity::Node(node));
            Ok(None)
        }
        ProjectOperation::PlaceClip(mut draft) => {
            draft.source = match draft.source {
                ClipSource::LocalPattern {
                    pattern,
                    transpose,
                    gain,
                } => ClipSource::Pattern {
                    pattern: factories.pattern(base, PatternTarget::CreatedBy(pattern))?,
                    transpose,
                    gain,
                },
                ClipSource::Pattern {
                    pattern,
                    transpose,
                    gain,
                } => ClipSource::Pattern {
                    pattern: factories.pattern(base, PatternTarget::Existing(pattern))?,
                    transpose,
                    gain,
                },
                ClipSource::Automation(clip) => {
                    if !base.data().automation_clips.iter().any(|c| c.id == clip) {
                        return Err(EditError::Missing(EntityIdentity::of(clip)));
                    }
                    ClipSource::Automation(clip)
                }
            };
            let slots = if draft.node_bindings.is_empty() {
                BTreeSet::new()
            } else {
                edits::all_slots(base.data())
            };
            for binding in &draft.node_bindings {
                if !slots.contains(&binding.slot) {
                    return Err(EditError::Missing(EntityIdentity::of(binding.slot)));
                }
                if let Some(node) = binding.node
                    && !base.data().dsp_nodes().any(|n| n.id == node)
                {
                    return Err(EditError::Missing(EntityIdentity::of(node)));
                }
            }
            let track = match draft.track {
                TrackTarget::Existing(id) => {
                    if !base.data().tracks.iter().any(|track| track.id() == id) {
                        return Err(EditError::Missing(EntityIdentity::of(id)));
                    }
                    id
                }
                TrackTarget::CreatedBy(position) => tracks
                    .get(position.get())
                    .copied()
                    .flatten()
                    .ok_or(EditError::TrackDependency)?,
            };
            if matches!(&draft.source, ClipSource::Pattern { .. })
                && !candidate.tracks.iter().any(|target|
                    matches!(target, Track::Instrument(instrument) if instrument.id == track))
            {
                return Err(EditError::Missing(EntityIdentity::of(track)));
            }
            let id: PlacementId = batch.allocate()?;
            let placement = match draft.source {
                ClipSource::LocalPattern { .. } => {
                    return Err(EditError::Invalid("unresolved local pattern dependency"));
                }
                ClipSource::Pattern {
                    pattern,
                    transpose,
                    gain,
                } => Placement::Pattern(PatternPlacement {
                    id,
                    pattern,
                    track,
                    start: draft.start,
                    length_override: draft.length_override,
                    loop_mode: draft.loop_mode,
                    transpose,
                    gain,
                    node_bindings: draft.node_bindings,
                }),
                ClipSource::Automation(clip) => Placement::Automation(AutomationPlacement {
                    id,
                    clip,
                    track,
                    start: draft.start,
                    length_override: draft.length_override,
                    loop_mode: draft.loop_mode,
                    node_bindings: draft.node_bindings,
                }),
            };
            candidate.placements.push(placement);
            created.push(EntityIdentity::of(id));
            touched.insert(EditedEntity::Placement(id));
            Ok(None)
        }
    }
}
