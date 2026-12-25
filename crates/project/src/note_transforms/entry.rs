//! Prepare arpeggiated, seeded, controlled and generated transforms.
use super::*;

impl ProjectDocument {
    /// Finite actual-stream Arpeggiator execution, plus previously qualified
    /// transforms, controls and Euclidean generation. Playback/cut admission
    /// and Script are separate; all failures discard the complete preparation.
    /// Every generator is instantiated only in this finite trigger window;
    /// generated prehistory outside it is not implicitly reconstructed. Full
    /// playback dependency-window selection remains a separate compiler task.
    pub fn prepare_arpeggiated_note_transforms(
        &self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        window: GeneratorWindow,
        limits: NoteTransformLimits,
        clock_capacity: NoteClockSegmentCount,
    ) -> Result<PreparedSeededNoteTransforms, ArpeggiatedNoteTransformError> {
        let seed = self
            .data()
            .seed
            .ok_or(ControlledNoteTransformError::MissingProjectSeed)?;
        let target = NotePipelineTarget::Placement(placement);
        let (sources, controls, tempo_required) =
            self.prepare_generation_inputs(target, placement_pass, transport_pass, limits)?;
        let binding = self.placement_clock_binding(placement, placement_pass)?;
        let clock = if tempo_required {
            Some(self.prepare_placement_note_clock(placement, placement_pass, clock_capacity)?)
        } else {
            None
        };
        let (material, probability_rejections, _) = self.prepare_transform_material(
            target,
            placement_pass,
            transport_pass,
            limits,
            Preparation {
                stream_domain: None,
                random: Some(NoteRandomContext::new(seed)),
                sources: Some(sources),
                controls: Some(&controls),
                scripts: None,
                generation: Some(GenerationContext {
                    target,
                    placement_pass,
                    transport_pass,
                    window,
                }),
                arpeggiation: Some(ArpeggiationContext {
                    binding: NoteClockBinding::from(binding),
                    clock: clock.as_ref().map(|c| c.project_clock()),
                }),
            },
        )?;
        Ok(PreparedSeededNoteTransforms {
            material,
            probability_rejections,
        })
    }
    /// Execute the currently qualified deterministic transforms in note scope,
    /// then pattern scope. Bound source preparation before caching programs;
    /// preflight every active program before executing any transform.
    /// no result escapes on unsupported behavior, capacity or arithmetic failure.
    /// This deliberately does not claim full saved Note Grid compilation.
    pub fn prepare_note_transforms(
        &self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        limits: NoteTransformLimits,
    ) -> Result<PreparedNoteTransforms, NoteTransformError> {
        self.prepare_transform_material(
            NotePipelineTarget::Placement(placement),
            placement_pass,
            transport_pass,
            limits,
            Preparation::default(),
        )
        .map_err(ExecutionError::into_transform)
        .map(|(material, _, _)| material)
    }

    /// Native note-random v1 with an explicit project seed. Per-note probability
    /// gates whole articulations before note-scope processing; graph probability
    /// and Humanize use their own stable, placement-qualified node domains.
    pub fn prepare_seeded_note_transforms(
        &self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        limits: NoteTransformLimits,
    ) -> Result<PreparedSeededNoteTransforms, SeededNoteTransformError> {
        let seed = self
            .data()
            .seed
            .ok_or(SeededNoteTransformError::MissingProjectSeed)?;
        let (material, probability_rejections, _) = self
            .prepare_transform_material(
                NotePipelineTarget::Placement(placement),
                placement_pass,
                transport_pass,
                limits,
                Preparation {
                    stream_domain: None,
                    random: Some(NoteRandomContext::new(seed)),
                    ..Preparation::default()
                },
            )
            .map_err(ExecutionError::into_transform)?;
        Ok(PreparedSeededNoteTransforms {
            material,
            probability_rejections,
        })
    }

    /// Seeded preparation with qualified scalar threshold inputs. The older
    /// seeded entry retains its explicit control refusal. No window/admission
    /// or Script/StreamOnset fallback is implied by this additional capability.
    pub fn prepare_controlled_note_transforms(
        &self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        limits: NoteTransformLimits,
    ) -> Result<PreparedSeededNoteTransforms, ControlledNoteTransformError> {
        let seed = self
            .data()
            .seed
            .ok_or(ControlledNoteTransformError::MissingProjectSeed)?;
        let sources = self
            .prepare_note_sources(placement, placement_pass, transport_pass, limits.sources)
            .map_err(NoteTransformError::from)?;
        let Some(Placement::Pattern(placed)) =
            self.data().placements.iter().find(|p| p.id() == placement)
        else {
            return Err(NoteTransformError::Placement.into());
        };
        let pattern = self
            .data()
            .patterns
            .iter()
            .find(|p| p.id == placed.pattern)
            .ok_or(NoteTransformError::Placement)?;
        let quote = self.note_preparation_storage_quote(placement, limits)?;
        let mut controls = ControlCache::prepare(quote.cache_entries(), "control cache")?;
        for graph in pattern
            .note_graph
            .into_iter()
            .chain(pattern.notes.iter().filter_map(|n| n.note_graph))
        {
            if !controls.contains_key(&graph) {
                let _previous =
                    controls.insert(graph, self.prepare_control_graph(graph, limits.graph)?)?;
            }
        }
        let (material, probability_rejections, _) = self
            .prepare_transform_material(
                NotePipelineTarget::Placement(placement),
                placement_pass,
                transport_pass,
                limits,
                Preparation {
                    stream_domain: None,
                    random: Some(NoteRandomContext::new(seed)),
                    sources: Some(sources),
                    controls: Some(&controls),
                    scripts: None,
                    generation: None,
                    arpeggiation: None,
                },
            )
            .map_err(ExecutionError::into_transform)?;
        Ok(PreparedSeededNoteTransforms {
            material,
            probability_rejections,
        })
    }

    /// Finite Euclidean trigger generation plus qualified transforms/controls.
    /// The window does not clip authored material or downstream transform tails.
    pub fn prepare_generated_note_transforms(
        &self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        window: GeneratorWindow,
        limits: NoteTransformLimits,
    ) -> Result<PreparedSeededNoteTransforms, ControlledNoteTransformError> {
        let seed = self
            .data()
            .seed
            .ok_or(ControlledNoteTransformError::MissingProjectSeed)?;
        let target = NotePipelineTarget::Placement(placement);
        let (sources, controls, _) =
            self.prepare_generation_inputs(target, placement_pass, transport_pass, limits)?;
        let (material, probability_rejections, _) = self
            .prepare_transform_material(
                target,
                placement_pass,
                transport_pass,
                limits,
                Preparation {
                    stream_domain: None,
                    random: Some(NoteRandomContext::new(seed)),
                    sources: Some(sources),
                    controls: Some(&controls),
                    scripts: None,
                    generation: Some(GenerationContext {
                        target,
                        placement_pass,
                        transport_pass,
                        window,
                    }),
                    arpeggiation: None,
                },
            )
            .map_err(ExecutionError::into_transform)?;
        Ok(PreparedSeededNoteTransforms {
            material,
            probability_rejections,
        })
    }
}
