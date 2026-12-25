//! Exact schedules compiled from project occurrences.
use super::*;

#[derive(Debug)]
struct ProjectExactIntent {
    source: perty_project::note_intervals::NoteIntervalDisposition,
    target: Option<perty_engine::schedule::exact::notes::ExactNoteTarget>,
}
impl perty_engine::schedule::exact::notes::ProjectedNoteIntent for ProjectExactIntent {
    type LogicalKey = perty_project::occurrence::LogicalNoteOccurrence;
    fn logical_key(&self) -> &Self::LogicalKey {
        self.source.shaped_intent().occurrence()
    }
    fn target(&self) -> Option<perty_engine::schedule::exact::notes::ExactNoteTarget> {
        self.target
    }
}
impl ProjectExactIntent {
    fn prepare(
        source: perty_project::note_intervals::NoteIntervalDisposition,
        slot: perty_engine::plan::NoteSlot,
    ) -> Result<Self, FrameConformanceError> {
        use perty_engine::{
            quantities::{MidiNote as EngineMidiNote, Velocity as EngineVelocity},
            schedule::exact::notes::ExactNoteTarget,
        };
        use perty_project::note_intervals::NoteIntervalDisposition;
        let note = source.shaped_intent();
        if note.legato() || note.glide().is_some() || note.vibrato().is_some() {
            return Err(FrameConformanceError::VoiceIntent(Box::new(
                note.occurrence().clone(),
            )));
        }
        let target = match &source {
            NoteIntervalDisposition::Interval(note) => Some(ExactNoteTarget::new(
                slot,
                EngineMidiNote::new(note.pitch().as_u8())?,
                EngineVelocity::new(
                    note.velocity()
                        .as_velocity()
                        .as_unit()
                        .as_normalized()
                        .as_f32(),
                )?,
            )),
            NoteIntervalDisposition::Suppressed(_) => None,
        };
        Ok(Self { source, target })
    }
}

// Explicit test voice: this does not lower the document's authored patch.
fn exact_conformance_plan() -> perty_engine::plan::CompiledPlan {
    use perty_engine::{
        compile::{RenderConfig, compile},
        ir::{
            ExecutionScope, GraphIr, IrNodeKind, NodeId as EngineNode, NoteProducerDeclaration,
            PlanDeclarations, PortId, SignalDomain, StealingPolicy,
        },
        profile::HostProfile,
        quantities::{
            Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz as EngineHertz,
            NormalizedValue as EngineNormalized, SampleRate as EngineRate,
            Seconds as EngineSeconds,
        },
        time::FrameCount,
        tuning::PreparedTuning,
    };
    let oscillator = EngineNode::new(1);
    let envelope = EngineNode::new(2);
    let amplifier = EngineNode::new(3);
    let output = EngineNode::new(4);
    let graph = GraphIr::builder()
        .node(
            oscillator,
            IrNodeKind::Sine {
                frequency: EngineHertz::new(220.0).unwrap(),
                amplitude: Amplitude::new(0.25).unwrap(),
            },
            ExecutionScope::Voice,
        )
        .node(
            envelope,
            IrNodeKind::Envelope {
                attack: EngineSeconds::ZERO,
                decay: EngineSeconds::ZERO,
                sustain: EngineNormalized::FULL,
                release: EngineSeconds::ZERO,
                velocity_sensitivity: EngineNormalized::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amplifier, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(output, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (oscillator, PortId::FIRST),
            (amplifier, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (envelope, PortId::FIRST),
            (amplifier, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (amplifier, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(2),
            stealing: StealingPolicy::None,
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let profile = HostProfile::harness(
        EngineRate::new(48000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap();
    compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .unwrap()
}

#[test]
fn projected_project_occurrences_compile_to_exact_pairs_and_render_on_the_ordinary_path() {
    use perty_engine::{
        ir::NodeId as EngineNode,
        quantities::SampleRate as EngineRate,
        schedule::{
            CompiledEventScheduler,
            exact::{ExactCompiledPayload, notes::*},
        },
        stream::StreamControl,
        time::{PlanPosition, SampleTime, StreamAnchor},
    };
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    candidate.transport.default_tempo = TempoBpm::try_from(3000.0).unwrap();
    candidate.transport.tempo_changes.clear();
    for (index, note) in candidate.patterns[0].notes.iter_mut().enumerate() {
        note.start = ClipTick::new(if index == 0 { 0 } else { 32 });
        note.duration = Some(TickSpan::new(if index == 0 { 128 } else { 160 }));
        note.velocity = NoteVelocity::new(unit(if index == 0 { 0.25 } else { 0.75 }));
        note.legato = false;
        note.glide = None;
        note.expression = None;
    }
    let document = candidate.validate(&assets).unwrap();
    let plan = exact_conformance_plan();
    let slot = plan.resolve_note(EngineNode::new(2)).unwrap();
    let request = interval_request(placement, 0, 300, 300);
    let (contexts, batch) = project_frame_batch_with_payload(
        &document,
        &[request],
        EngineRate::new(48000.0).unwrap(),
        |source| ProjectExactIntent::prepare(source, slot),
    )
    .unwrap();
    let admitted = admit_projected_notes(
        &plan,
        batch,
        ExactNoteBuildLimits {
            events: ExactNoteEventCount::new(16),
            work: perty_engine::tempo::projection::ProjectionWork::new(100000),
        },
    )
    .unwrap();
    assert_eq!(contexts[0].request(), request);
    assert_eq!(admitted.references().len(), 2);
    let first = admitted.references()[0].unwrap();
    let second = admitted.references()[1].unwrap();
    assert_ne!(first, second);
    assert!(
        matches!(admitted.stream().events()[2].payload(),ExactCompiledPayload::NoteOff {note,..} if note == first)
    );
    assert!(
        matches!(admitted.stream().events()[3].payload(),ExactCompiledPayload::NoteOff {note,..} if note == second)
    );
    for input in admitted.projection().dispositions() {
        let perty_engine::tempo::projection::IntervalProjectionDisposition::Interval(note) = input
        else {
            panic!("positive")
        };
        assert_eq!(
            note.payload().logical_key().namespace(),
            document.data().allocation.namespace()
        );
        assert_eq!(
            note.payload().logical_key(),
            note.payload().source.shaped_intent().occurrence()
        );
    }
    let (mut control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut scheduler =
        CompiledEventScheduler::prepare_exact(&mut control, admitted.stream()).unwrap();
    let profile = perty_engine::profile::HostProfile::harness(
        EngineRate::new(48000.0).unwrap(),
        perty_engine::time::FrameCount::new(256),
        perty_engine::quantities::ChannelLayout::Mono,
    )
    .unwrap();
    let mut arbiter = perty_engine::publish::PublicationArbiter::prepare(&profile).unwrap();
    let mut samples = vec![0.0; 512];
    for chunk in samples.chunks_mut(256) {
        scheduler
            .render(
                &mut renderer,
                &mut arbiter,
                perty_engine::render::AudioBlockMut::new(
                    chunk,
                    256,
                    perty_engine::quantities::ChannelLayout::Mono,
                )
                .unwrap(),
            )
            .unwrap();
    }
    assert!(samples[192..256].iter().any(|sample| *sample != 0.0));
    assert!(samples[256..].iter().all(|sample| *sample == 0.0));
    assert!(scheduler.is_complete());
}

#[test]
fn project_note_target_conformance_refuses_unexecuted_legato_glide_and_vibrato_intent() {
    use perty_engine::{ir::NodeId as EngineNode, quantities::SampleRate as EngineRate};
    let plan = exact_conformance_plan();
    let slot = plan.resolve_note(EngineNode::new(2)).unwrap();
    for kind in 0..3 {
        let (document, assets, placement) = transform_fixture(vec![]);
        let mut candidate = document.candidate();
        for note in &mut candidate.patterns[0].notes {
            note.legato = false;
            note.glide = None;
            note.expression = None;
        }
        let note = &mut candidate.patterns[0].notes[0];
        match kind {
            0 => note.legato = true,
            1 => {
                note.glide = Some(NoteGlide {
                    from: GlideFrom::Pitch(MidiNote::A4),
                    time: NoteTime::try_from(perty_core::Milliseconds::new(10.0).unwrap()).unwrap(),
                    interpolation: GlideInterpolation::Continuous,
                })
            }
            _ => {
                note.expression = Some(NoteExpression {
                    vibrato: Some(Vibrato {
                        depth: PitchOffset::try_from(Semitones::new(1.0).unwrap()).unwrap(),
                        rate: ModulationRate::try_from(Hertz::new(5.0).unwrap()).unwrap(),
                        delay: NoteTime::try_from(perty_core::Milliseconds::new(0.0).unwrap())
                            .unwrap(),
                        shape: VibratoShape::Sine,
                    }),
                    accent: None,
                    gate: None,
                    ghost: false,
                    probability: None,
                })
            }
        }
        let document = candidate.validate(&assets).unwrap();
        let before = serde_json::to_value(document.candidate()).unwrap();
        assert!(matches!(
            project_frame_batch_with_payload(
                &document,
                &[interval_request(placement, 0, 30, 40)],
                EngineRate::new(48000.0).unwrap(),
                |source| ProjectExactIntent::prepare(source, slot)
            ),
            Err(FrameConformanceError::VoiceIntent(_))
        ));
        assert_eq!(serde_json::to_value(document.candidate()).unwrap(), before);
    }
}

#[test]
fn full_project_node_identity_crosses_the_script_probe_boundary_without_compaction() {
    use perty_engine::{
        ir::NodeId as IrNode,
        logical::{LogicalNodeIdentity as SoundNode, ProjectNamespace as SoundNamespace},
        script::{
            CanonicalScriptIdentity, ProjectSeed as SoundSeed, ScriptIdentity, ScriptStateId,
        },
    };
    // This maps identity inputs only. It is not a saved Script/patch compiler:
    // this standalone probe supplies its own state selector. Saved Script state
    // and history restoration are exercised by the later root fixtures.
    fn probe(
        source: LogicalNodeIdentity,
        seed: Option<ProjectSeed>,
        compact: IrNode,
    ) -> Result<ScriptIdentity, &'static str> {
        let seed = seed.ok_or("MissingProjectSeed")?;
        let node = SoundNode::new(
            SoundNamespace::from_bytes(*source.namespace().as_bytes()),
            source.node().as_u64(),
        )
        .map_err(|_| "InvalidNodeIdentity")?;
        let canonical = CanonicalScriptIdentity::new(node, ScriptStateId::new(u64::MAX))
            .map_err(|_| "InvalidStateSelector")?;
        Ok(ScriptIdentity::new_canonical(
            compact,
            canonical,
            SoundSeed::new(seed.as_u64()),
        ))
    }
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    let original = document.clone();
    let node = document.data().instruments[0].patch.graph.nodes[0].id;
    let source = LogicalNodeIdentity::new(document.data().allocation.namespace(), node);
    let id = probe(source, document.data().seed, IrNode::FIRST).unwrap();
    let full = id.canonical_identity().unwrap();
    assert_eq!(
        full.node().namespace().as_bytes(),
        *source.namespace().as_bytes()
    );
    assert_eq!(full.node().ordinal(), node.as_u64());
    let mut reordered = document.candidate();
    reordered.instruments[0].patch.graph.nodes.reverse();
    let restored: ProjectCandidate =
        serde_json::from_slice(&serde_json::to_vec(&reordered).unwrap()).unwrap();
    let restored = restored.validate(&assets).unwrap();
    let restored_source = LogicalNodeIdentity::new(restored.data().allocation.namespace(), node);
    assert_eq!(
        probe(restored_source, restored.data().seed, IrNode::new(u32::MAX))
            .unwrap()
            .canonical_identity(),
        Some(full)
    );
    assert_eq!(
        probe(source, None, IrNode::FIRST),
        Err("MissingProjectSeed")
    );
    // Typed boundary values exercise every byte and all 64 ordinal bits, without
    // claiming that this stand-alone value is an admitted document reference.
    let high = LogicalNodeIdentity::new(
        ProjectNamespace::from_bytes(std::array::from_fn(|i| u8::try_from(i).unwrap())),
        NodeId::try_from(u64::MAX).unwrap(),
    );
    let mut bound = probe(high, document.data().seed, IrNode::new(7)).unwrap();
    let program = bound
        .compile_audio(
            "out = rand(0, 1)",
            perty_engine::quantities::SampleRate::new(48_000.0).unwrap(),
            perty_engine::quantities::ChannelLayout::Mono,
            &[],
        )
        .unwrap();
    let compiled = program.canonical_identity().unwrap();
    assert_eq!(compiled.node().ordinal(), u64::MAX);
    assert_eq!(
        compiled.node().namespace().as_bytes(),
        *high.namespace().as_bytes()
    );
    assert_eq!(compiled.state().as_u64(), u64::MAX);
    assert_eq!(document, original);
}
