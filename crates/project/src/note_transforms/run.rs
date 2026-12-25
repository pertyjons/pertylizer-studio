//! Run the ordered transforms over admitted material.
use super::*;

impl ProjectDocument {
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
            let mut out = MaterialBuffer::prepare(ledger.limits.material)?;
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
                        let mut tones = [(0_usize, MidiNote::MIN); 8];
                        let active = selection.active_intervals(intervals);
                        for (ordinal, interval) in active.iter().enumerate() {
                            let midi =
                                i16::from(source.pitch().as_u8()) + i16::from(interval.get());
                            let pitch = checked_pitch(midi).ok_or(NoteTransformError::Pitch {
                                node,
                                origin: source.occurrence().origin(),
                            })?;
                            let slot = tones
                                .get_mut(ordinal)
                                .ok_or(NoteTransformError::StorageCapacity("chord tones"))?;
                            *slot = (ordinal, pitch);
                        }
                        let tones = tones
                            .get_mut(..active.len())
                            .ok_or(NoteTransformError::StorageCapacity("chord tones"))?;
                        if strum.as_u64() > 0 {
                            tones.sort_unstable_by(|a, b| {
                                (match direction {
                                    StrumDirection::Up => a.1.cmp(&b.1),
                                    StrumDirection::Down => b.1.cmp(&a.1),
                                })
                                .then(a.0.cmp(&b.0))
                            });
                        }
                        for (rank, &(ordinal, pitch)) in tones.iter().enumerate() {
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
                        ledger.emit(
                            &mut out,
                            source
                                .try_copy()
                                .map_err(|cause| NoteTransformError::Occurrence { node, cause })?,
                            Some(node),
                        )?;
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
            notes = out.finish()?;
        }
        ledger.filter_stream(&mut notes, NoteStreamBoundary::Output)?;
        Ok(notes)
    }

    pub(super) fn branch(
        &self,
        source: &NoteSourceRecord,
        host: NoteHost,
        node: NodeId,
        role: EmissionRole,
        offset: u64,
    ) -> Result<NoteSourceRecord, NoteTransformError> {
        let occurrence = self
            .append_note_emission(source.occurrence(), EmissionStep::Node { host, node, role })
            .map_err(|cause| NoteTransformError::Occurrence { node, cause })?;
        let mut note = source.copy_with_occurrence(occurrence);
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

pub(super) fn checked_pitch(midi: i16) -> Option<MidiNote> {
    let midi = u8::try_from(midi).ok()?;
    MidiNote::new(midi).ok()
}

pub(super) fn quantize(pitch: MidiNote, root: PitchClass, mask: ScaleMask) -> Option<MidiNote> {
    let contains = |pitch: MidiNote| {
        let interval = (u16::from(pitch.as_u8()) + 12 - u16::from(root.get())) % 12;
        mask.get() & (1_u16 << interval) != 0
    };
    if mask.get() == 0 || contains(pitch) {
        return Some(pitch);
    }
    for distance in 1..=11_i16 {
        for midi in [
            i16::from(pitch.as_u8()) + distance,
            i16::from(pitch.as_u8()) - distance,
        ] {
            if let Some(candidate) = checked_pitch(midi)
                && contains(candidate)
            {
                return Some(candidate);
            }
        }
    }
    None
}

pub(super) fn scaled_velocity(source: NoteVelocity, factor: f32) -> Option<NoteVelocity> {
    UnitValue::try_from(source.as_unit().as_normalized().as_f32() * factor)
        .ok()
        .map(NoteVelocity::new)
}

/// Exact nearest integer product of u64 duration and a binary32 factor in
/// [0,2], ties upward. Positive gates retain the declared one-tick minimum;
/// explicit zero remains zero. Products fit u128, and u64 overflow refuses.
pub(super) fn humanized_duration(duration: TickSpan, factor: f32) -> Option<TickSpan> {
    if !factor.is_finite() || !(0.0..=2.0).contains(&factor) {
        return None;
    }
    if duration.as_u64() == 0 {
        return Some(duration);
    }
    let bits = factor.to_bits();
    let exponent = (bits >> 23) & 255;
    let fraction = bits & 0x7f_ffff;
    let (mantissa, shift) = if exponent == 0 {
        (fraction, 149)
    } else {
        (fraction | 0x80_0000, 150 - exponent)
    };
    let product = u128::from(duration.as_u64()) * u128::from(mantissa);
    let rounded = if shift >= 128 {
        0
    } else {
        let denominator = 1_u128 << shift;
        (product + denominator / 2) / denominator
    };
    u64::try_from(rounded.max(1)).ok().map(TickSpan::new)
}
