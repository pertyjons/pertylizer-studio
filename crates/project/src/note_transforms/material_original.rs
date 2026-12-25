//! Frozen execution from 986c83a8. Original ledger and Arpeggiator remain independent.
use super::*;
mod arp;
use arp::ArpProcessor;
pub(super) struct Ledger<'a> {
    stream_domain: Option<GeneratorWindow>,
    stream_rejections: Vec<NoteStreamRejection>,
    limits: NoteTransformLimits,
    work: NoteTransformWork,
    random: Option<NoteRandomContext>,
    probability_rejections: NoteMaterialCount,
    script_rejections: NoteMaterialCount,
    generation: Option<GenerationContext>,
    arpeggiation: Option<ArpeggiationContext<'a>>,
}
impl Ledger<'_> {
    fn filter_stream(
        &mut self,
        notes: &mut Vec<NoteSourceRecord>,
        boundary: NoteStreamBoundary,
    ) -> Result<(), NoteTransformError> {
        let node = match boundary {
            NoteStreamBoundary::BeforeStage(node) => Some(node),
            NoteStreamBoundary::Input | NoteStreamBoundary::Output => None,
        };
        let Some(domain) = self.stream_domain else {
            return Ok(());
        };
        self.charge_work(NoteTransformWork::new(notes.len()), node)?;
        for note in notes.extract_if(.., |note| {
            note.onset() < domain.start() || note.onset() >= domain.end()
        }) {
            self.charge(node)?;
            let count =
                self.stream_rejections
                    .len()
                    .checked_add(1)
                    .ok_or(NoteTransformError::Work {
                        node,
                        capacity: self.limits.work,
                    })?;
            self.material(count, node)?;
            self.stream_rejections
                .push(NoteStreamRejection::new(note, boundary));
        }
        Ok(())
    }
    fn reject(&mut self, count: usize, node: Option<NodeId>) -> Result<(), NoteTransformError> {
        let total = self.probability_rejections.get().checked_add(count).ok_or(
            NoteTransformError::Work {
                node,
                capacity: self.limits.work,
            },
        )?;
        self.probability_rejections = NoteMaterialCount::new(total);
        Ok(())
    }
    pub(crate) fn charge(&mut self, node: Option<NodeId>) -> Result<(), NoteTransformError> {
        self.charge_work(NoteTransformWork::new(1), node)
    }
    fn charge_work(
        &mut self,
        amount: NoteTransformWork,
        node: Option<NodeId>,
    ) -> Result<(), NoteTransformError> {
        let next = self
            .work
            .get()
            .checked_add(amount.get())
            .filter(|n| *n <= self.limits.work.get())
            .ok_or(NoteTransformError::Work {
                node,
                capacity: self.limits.work,
            })?;
        self.work = NoteTransformWork::new(next);
        Ok(())
    }
    fn material(&self, count: usize, node: Option<NodeId>) -> Result<(), NoteTransformError> {
        if count > self.limits.material.get() {
            return Err(NoteTransformError::Material {
                node,
                required: NoteMaterialCount::new(count),
                capacity: self.limits.material,
            });
        }
        Ok(())
    }
    pub(crate) fn emit(
        &mut self,
        out: &mut Vec<NoteSourceRecord>,
        note: NoteSourceRecord,
        node: Option<NodeId>,
    ) -> Result<(), NoteTransformError> {
        if let Some(node) = node
            && note.duration().is_some_and(|duration| {
                note.onset()
                    .get()
                    .checked_add(i128::from(duration.as_u64()))
                    .is_none()
            })
        {
            return Err(NoteTransformError::Arithmetic { node });
        }
        // Merge-only emissions have already passed a node emission check or
        // come directly from validated authored u64 onset/end coordinates.
        let count = out
            .len()
            .checked_add(1)
            .ok_or(NoteTransformError::Material {
                node,
                required: NoteMaterialCount::new(usize::MAX),
                capacity: self.limits.material,
            })?;
        self.material(count, node)?;
        self.charge(node)?;
        out.push(note);
        Ok(())
    }
}

pub(super) struct OriginalExecution<'a>(pub(super) &'a ProjectDocument);
impl std::ops::Deref for OriginalExecution<'_> {
    type Target = ProjectDocument;
    fn deref(&self) -> &Self::Target {
        self.0
    }
}
impl OriginalExecution<'_> {
    pub(super) fn prepare_transform_material<'a>(
        &'a self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        limits: NoteTransformLimits,
        input: Preparation<'a>,
    ) -> Result<(PreparedNoteTransforms, NoteMaterialCount, NoteMaterialCount), ExecutionError>
    {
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
        // Bound source hosts before allocating one cached program per distinct
        // bound graph, so an undersized source budget cannot first allocate
        // programs for every note in an arbitrarily large document.
        let sources = match input.sources {
            Some(sources) => sources,
            None => self.prepare_note_sources(
                placement,
                placement_pass,
                transport_pass,
                limits.sources,
            )?,
        };
        let quote = self.note_preparation_storage_quote(placement, limits)?;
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
        let mut ledger = Ledger {
            stream_domain: input.stream_domain,
            stream_rejections: Vec::new(),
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
        let mut by_note = partition_for_original(&sources, &mut ledger)?;
        let mut seeded = Vec::new();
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
        seeded.sort_by_key(NoteSourceRecord::onset);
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

    pub(super) fn run_transforms(
        &self,
        program: &Program<'_>,
        host: NoteHost,
        mut notes: Vec<NoteSourceRecord>,
        ledger: &mut Ledger<'_>,
        raw_onsets: &[LocalNoteTick],
    ) -> Result<Vec<NoteSourceRecord>, ExecutionError> {
        ledger.filter_stream(&mut notes, NoteStreamBoundary::Input)?;
        if let Some((node, config)) = program.generator {
            if !notes.is_empty() {
                return Err(NoteTransformError::Arithmetic { node }.into());
            }
            notes = self.generate_euclidean(node, config, host, ledger)?;
        }
        for (node, config) in &program.stages {
            let node = *node;
            ledger.filter_stream(&mut notes, NoteStreamBoundary::BeforeStage(node))?;
            if let NoteGridConfig::Arpeggiator(arp) = config {
                let arpeggiation = ledger
                    .arpeggiation
                    .ok_or(NoteTransformError::Arithmetic { node })?;
                let context = ledger
                    .generation
                    .ok_or(NoteTransformError::Arithmetic { node })?;
                let random = ledger
                    .random
                    .ok_or(NoteTransformError::Arithmetic { node })?;
                notes = ArpProcessor {
                    document: self,
                    host,
                    node,
                    binding: arpeggiation.binding,
                    clock: arpeggiation.clock,
                    random,
                }
                .render(arp, &notes, context.window, ledger)?;
                continue;
            }
            let mut out = Vec::new();
            for source in notes {
                ledger.charge(Some(node))?;
                match config {
                    NoteGridConfig::Script { .. } => {
                        let script = program
                            .scripts
                            .and_then(|cache| cache.programs.get(&node))
                            .ok_or(NoteTransformError::Arithmetic { node })?;
                        ledger.charge_work(script.work, Some(node))?;
                        ledger.charge_work(script.control_work(), Some(node))?;
                        let random = ledger
                            .random
                            .ok_or(NoteTransformError::Arithmetic { node })?;
                        let seed = random
                            .node_draw(
                                NodeRandomDomain::ScriptEvent,
                                source.occurrence(),
                                host,
                                node,
                                crate::note_grid::NoteRandomSeed::new(0),
                            )
                            .vm_seed();
                        match script.apply(source, raw_onsets, seed).map_err(|cause| {
                            ExecutionError::Script {
                                graph: script.graph,
                                node,
                                cause,
                            }
                        })? {
                            Some(note) => ledger.emit(&mut out, note, Some(node))?,
                            None => {
                                let count = ledger
                                    .script_rejections
                                    .get()
                                    .checked_add(1)
                                    .ok_or(NoteTransformError::Arithmetic { node })?;
                                ledger.script_rejections = NoteMaterialCount::new(count);
                            }
                        }
                    }
                    NoteGridConfig::ScaleQuantize { root, mask } => {
                        let mut note = source;
                        note.pitch = quantize(note.pitch, *root, *mask).ok_or(
                            NoteTransformError::Pitch {
                                node,
                                origin: note.occurrence().origin(),
                            },
                        )?;
                        ledger.emit(&mut out, note, Some(node))?;
                    }
                    NoteGridConfig::ProbabilityGate { probability, seed } => {
                        let probability = if let Some(control) = program.controls.get(&node) {
                            ledger.charge(Some(control.node))?;
                            control.sample(source.onset(), raw_onsets).map_err(|_| {
                                NoteTransformError::Arithmetic { node: control.node }
                            })?
                        } else {
                            *probability
                        };
                        let random = ledger
                            .random
                            .ok_or(NoteTransformError::Arithmetic { node })?;
                        let draw = random.node_draw(
                            NodeRandomDomain::GraphProbability,
                            source.occurrence(),
                            host,
                            node,
                            *seed,
                        );
                        if draw.keeps(probability) {
                            ledger.emit(&mut out, source, Some(node))?;
                        } else {
                            ledger.reject(1, Some(node))?;
                        }
                    }
                    NoteGridConfig::Humanize {
                        velocity,
                        gate,
                        seed,
                    } => {
                        let random = ledger
                            .random
                            .ok_or(NoteTransformError::Arithmetic { node })?;
                        let mut note = source;
                        if *velocity != UnitValue::MIN {
                            let factor = 1.0
                                + random
                                    .node_draw(
                                        NodeRandomDomain::HumanizeVelocity,
                                        note.occurrence(),
                                        host,
                                        node,
                                        *seed,
                                    )
                                    .bipolar()
                                    * velocity.as_normalized().as_f32();
                            let value = (note.velocity().as_unit().as_normalized().as_f32()
                                * factor)
                                .clamp(0.0, 1.0);
                            note.velocity = NoteVelocity::new(
                                UnitValue::try_from(value)
                                    .map_err(|_| NoteTransformError::Arithmetic { node })?,
                            );
                        }
                        if *gate != UnitValue::MIN
                            && let Some(duration) = note.duration()
                        {
                            let factor = 1.0
                                + random
                                    .node_draw(
                                        NodeRandomDomain::HumanizeDuration,
                                        note.occurrence(),
                                        host,
                                        node,
                                        *seed,
                                    )
                                    .bipolar()
                                    * gate.as_normalized().as_f32();
                            note.duration = Some(
                                humanized_duration(duration, factor)
                                    .ok_or(NoteTransformError::Arithmetic { node })?,
                            );
                        }
                        ledger.emit(&mut out, note, Some(node))?;
                    }
                    NoteGridConfig::Chord {
                        intervals,
                        selection,
                        strum,
                        direction,
                    } => {
                        let mut tones = Vec::new();
                        for (ordinal, interval) in
                            selection.active_intervals(intervals).iter().enumerate()
                        {
                            let midi =
                                i16::from(source.pitch().as_u8()) + i16::from(interval.get());
                            let pitch = checked_pitch(midi).ok_or(NoteTransformError::Pitch {
                                node,
                                origin: source.occurrence().origin(),
                            })?;
                            tones.push((ordinal, pitch));
                        }
                        if strum.as_u64() > 0 {
                            tones.sort_by(|a, b| match direction {
                                StrumDirection::Up => a.1.cmp(&b.1),
                                StrumDirection::Down => b.1.cmp(&a.1),
                            });
                        }
                        for (rank, (ordinal, pitch)) in tones.into_iter().enumerate() {
                            let ordinal = u32::try_from(ordinal)
                                .map_err(|_| NoteTransformError::Arithmetic { node })?;
                            let offset = u64::try_from(rank)
                                .ok()
                                .and_then(|rank| rank.checked_mul(strum.as_u64()))
                                .ok_or(NoteTransformError::Arithmetic { node })?;
                            let mut note = self.branch(
                                &source,
                                host,
                                node,
                                EmissionRole::ChordTone(EmissionOrdinal::new(ordinal)),
                                offset,
                            )?;
                            note.pitch = pitch;
                            ledger.emit(&mut out, note, Some(node))?;
                        }
                    }
                    NoteGridConfig::Delay {
                        delay,
                        repeats,
                        feedback,
                        ..
                    } => {
                        ledger.emit(&mut out, source.clone(), Some(node))?;
                        let Some(delay) = delay.effective_spacing() else {
                            continue;
                        };
                        let mut factor = 1.0;
                        for ordinal in 1..=repeats.effective().get() {
                            factor *= feedback.as_normalized().as_f32();
                            let offset = delay
                                .get()
                                .checked_mul(u64::from(ordinal))
                                .ok_or(NoteTransformError::Arithmetic { node })?;
                            let mut note = self.branch(
                                &source,
                                host,
                                node,
                                EmissionRole::DelayEcho(EmissionOrdinal::new(ordinal)),
                                offset,
                            )?;
                            note.velocity = scaled_velocity(source.velocity(), factor)
                                .ok_or(NoteTransformError::Arithmetic { node })?;
                            ledger.emit(&mut out, note, Some(node))?;
                        }
                    }
                    NoteGridConfig::Ratchet {
                        step_length,
                        count,
                        decay,
                    } => {
                        let step = step_length.as_u64();
                        if step == 0 || count.get() <= 1 {
                            ledger.emit(&mut out, source, Some(node))?;
                            continue;
                        }
                        let mut factor = 1.0;
                        for ordinal in 0..count.get() {
                            let offset = step
                                .checked_mul(u64::from(ordinal))
                                .ok_or(NoteTransformError::Arithmetic { node })?;
                            let duration = if ordinal == 0 {
                                source.duration().map_or(step, |d| d.as_u64().min(step))
                            } else if let Some(duration) = source.duration() {
                                if offset >= duration.as_u64() {
                                    break;
                                }
                                (duration.as_u64() - offset).min(step)
                            } else {
                                step
                            };
                            let mut note = self.branch(
                                &source,
                                host,
                                node,
                                EmissionRole::RatchetHit(EmissionOrdinal::new(ordinal)),
                                offset,
                            )?;
                            note.duration = Some(TickSpan::new(duration));
                            note.velocity = scaled_velocity(source.velocity(), factor)
                                .ok_or(NoteTransformError::Arithmetic { node })?;
                            ledger.emit(&mut out, note, Some(node))?;
                            factor *= decay.as_normalized().as_f32();
                        }
                    }
                    _ => return Err(NoteTransformError::Arithmetic { node }.into()),
                }
            }
            out.sort_by_key(NoteSourceRecord::onset);
            notes = out;
        }
        ledger.filter_stream(&mut notes, NoteStreamBoundary::Output)?;
        Ok(notes)
    }

    fn generate_euclidean(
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
        let mut notes = Vec::new();
        if steps == 0 || pulses == 0 || step_length.as_u64() == 0 {
            return Ok(notes);
        }
        let Some(mut tick) = context.window.first_boundary(*step_length) else {
            return Ok(notes);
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
                let NotePipelineTarget::Placement(placement) = context.target else {
                    return Err(NoteTransformError::Placement);
                };
                let occurrence = self
                    .generated_occurrence(
                        placement,
                        host,
                        node,
                        tick,
                        context.placement_pass,
                        context.transport_pass,
                    )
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
        Ok(notes)
    }

    fn branch(
        &self,
        source: &NoteSourceRecord,
        host: NoteHost,
        node: NodeId,
        role: EmissionRole,
        offset: u64,
    ) -> Result<NoteSourceRecord, NoteTransformError> {
        let mut note = source.clone();
        note.occurrence = self
            .append_note_emission(source.occurrence(), EmissionStep::Node { host, node, role })
            .map_err(|cause| NoteTransformError::Occurrence { node, cause })?;
        note.onset = LocalNoteTick::new(
            source
                .onset()
                .get()
                .checked_add(i128::from(offset))
                .ok_or(NoteTransformError::Arithmetic { node })?,
        );
        Ok(note)
    }
}

fn partition_for_original(
    sources: &PreparedNoteSources,
    state: &mut Ledger<'_>,
) -> Result<SourcePartition, NoteTransformError> {
    // The already-qualified partition and its unchanged work-charge method are
    // a caller seam; none of the changed execution/filter/emission code is shared.
    let mut proxy = super::Ledger {
        stream_domain: None,
        stream_rejections: Vec::new(),
        limits: state.limits,
        work: state.work,
        random: None,
        probability_rejections: NoteMaterialCount::new(0),
        script_rejections: NoteMaterialCount::new(0),
        generation: None,
        arpeggiation: None,
    };
    let result = SourcePartition::prepare(sources, &mut proxy);
    state.work = proxy.work;
    result
}
