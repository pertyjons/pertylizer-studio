//! Real compiler/exact-renderer witness for application revision telemetry.
//!
//! The default witness owns an exact StreamControl/PreparedRenderer pair. With
//! mixed-source-rehearsal, the same tests use the real SessionControl/SessionAudio
//! owning packet, acknowledgement and retirement path with original exact input.
//! The running-replacement test also exercises actual fade completion and cold
//! collection before acknowledging the application token. These are software
//! renderer acknowledgements, not OS device/presentation or hardware guarantees.

use super::*;
use owned_patch::NativeProgram;
#[cfg(not(feature = "mixed-source-rehearsal"))]
use perty_engine::render::PreparedRenderer;
use perty_project::authoring::{
    application::ApplicationService,
    compilation::{
        ActivationToken, CompilationCompletion, RuntimeDiagnostic, RuntimeDiagnosticCode,
        RuntimeDiagnostics,
    },
    operations::{
        ApplicationCore, ApplicationLimits, AtomicEdit, DocumentByteCount, HistoryUnitCount,
        OperationCount, OperationEffect, ParameterBaseValue, PreparationByteCount,
        ProjectOperation, RetainedAssetByteCount,
    },
};

#[cfg(not(feature = "mixed-source-rehearsal"))]
struct ExactDevelopmentHost {
    program: NativeProgram,
    // Retain the original cold owner alongside its prepared exact scheduler.
    control: StreamControl,
    renderer: PreparedRenderer,
    scheduler: CompiledEventScheduler,
    arbiter: PublicationArbiter,
}
#[cfg(not(feature = "mixed-source-rehearsal"))]
impl ExactDevelopmentHost {
    fn prepare(program: NativeProgram) -> Self {
        let (mut control, renderer) = StreamControl::open(
            program.plan().clone(),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let scheduler =
            CompiledEventScheduler::prepare_exact(&mut control, program.notes().stream()).unwrap();
        Self {
            program,
            control,
            renderer,
            scheduler,
            arbiter: PublicationArbiter::prepare(&profile()).unwrap(),
        }
    }
    fn render(&mut self) -> Vec<f32> {
        let mut samples = vec![0.0; 512];
        let block = AudioBlockMut::new(&mut samples, 256, ChannelLayout::Stereo).unwrap();
        let measured = allocation_counter::measure(|| {
            self.scheduler
                .render(&mut self.renderer, &mut self.arbiter, block)
                .unwrap()
        });
        assert_eq!(measured.count_total, 0, "actual exact callback allocated");
        // With zero allocations, a zero net count also excludes deallocations
        // of heap objects allocated before the measured callback.
        assert_eq!(
            measured.count_current, 0,
            "actual exact callback reclaimed heap storage"
        );
        assert_eq!(measured.bytes_current, 0);
        assert!(
            samples.iter().any(|s| s.abs() > 0.1),
            "fixture must remain audible"
        );
        samples
    }
}

#[cfg(feature = "mixed-source-rehearsal")]
use perty_engine::host::session::{
    PlaybackState, SessionCommandCapacity, SessionLimits, SessionOutcome,
    transfer::{SessionAudio, SessionControl, SessionTransferLimits},
};
#[cfg(feature = "mixed-source-rehearsal")]
fn transfer_limits() -> SessionTransferLimits {
    SessionTransferLimits {
        session: SessionLimits {
            commands: SessionCommandCapacity::new(4).unwrap(),
            command_bytes: perty_engine::quantities::PreparedBytes::limit(64_000).unwrap(),
        },
        control_bytes: perty_engine::quantities::PreparedBytes::limit(1_000_000).unwrap(),
    }
}
#[cfg(feature = "mixed-source-rehearsal")]
struct ExactDevelopmentHost {
    program: NativeProgram,
    control: SessionControl,
    audio: SessionAudio,
}
#[cfg(feature = "mixed-source-rehearsal")]
impl ExactDevelopmentHost {
    fn prepare(program: NativeProgram) -> Self {
        let (mut control, mut audio) = SessionControl::prepare_exact(
            std::sync::Arc::clone(program.shared_plan()),
            program.notes().stream().clone(),
            profile(),
            transfer_limits(),
        )
        .unwrap();
        audio
            .enqueue(control.prepare_play(SampleTime::ZERO).unwrap())
            .unwrap();
        Self {
            program,
            control,
            audio,
        }
    }
    fn render(&mut self) -> Vec<f32> {
        let mut samples = vec![0.0; 512];
        let measured = allocation_counter::measure(|| {
            self.audio
                .render(AudioBlockMut::new(&mut samples, 256, ChannelLayout::Stereo).unwrap())
                .unwrap();
        });
        assert_eq!(measured.count_total, 0);
        assert_eq!(
            measured.count_current, 0,
            "actual callback reclaimed storage"
        );
        assert_eq!(measured.bytes_current, 0);
        while let Some(command) = self.audio.take_completed() {
            let receipt = self.control.collect(command).unwrap();
            assert!(matches!(receipt.outcome, SessionOutcome::Applied { .. }));
        }
        assert!(matches!(
            self.control.snapshot().playback,
            PlaybackState::Playing(_)
        ));
        assert_eq!(self.control.epoch(), self.audio.epoch());
        assert!(samples.iter().any(|sample| sample.abs() > 0.1));
        samples
    }
}

fn service() -> ApplicationService<NativeProgram> {
    let (mut data, assets) = fixture();
    // Keep the actual 4096-frame sample voice alive throughout all witness
    // blocks, including compilation/refusal observations between callbacks.
    data.patterns[0].notes[0].duration = Some(TickSpan::new(960));
    service_from_candidate(data, assets)
}
pub(crate) fn service_from_candidate(
    data: perty_project::document::ProjectCandidate,
    assets: perty_project::assets::CanonicalAssets,
) -> ApplicationService<NativeProgram> {
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(data, assets)
        .unwrap();
    ApplicationService::new(
        ApplicationCore::new(
            owner,
            ApplicationLimits {
                operations: OperationCount::new(16),
                document_bytes: DocumentByteCount::new(1_000_000),
                history_units: HistoryUnitCount::new(32),
                history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
                restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(
                    1 << 30,
                ),
                retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
                preparation_bytes: PreparationByteCount::new(4_000_000),
                copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
                copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
            },
        )
        .unwrap(),
    )
}
fn compile_captured(snapshot: &ProjectSnapshot) -> Result<NativeProgram, RuntimeDiagnostics> {
    owned_patch::compile(
        snapshot,
        &requests(snapshot),
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .map_err(|error| {
        RuntimeDiagnostics::new(vec![RuntimeDiagnostic {
            code: RuntimeDiagnosticCode::CompilationFailed,
            message: error.to_string(),
        }])
        .unwrap()
    })
}
fn edit(service: &mut ApplicationService<NativeProgram>, value: ParameterBaseValue) {
    let before = service.read();
    let graph = &before.snapshot().document().data().instruments[0]
        .patch
        .graph;
    let node = graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Amplifier(_)))
        .unwrap()
        .id;
    let operation = ProjectOperation::SetParameterBase {
        graph: graph.id,
        node,
        value,
    };
    let result = service
        .execute(
            before.snapshot().revision().expected(),
            AtomicEdit::single(operation),
        )
        .unwrap();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    assert!(result.scheduling_failure().is_none());
}
fn pan(value: f32) -> ParameterBaseValue {
    ParameterBaseValue::AmplifierPan(perty_project::values::Pan::try_from(value).unwrap())
}
fn initial(
    service: &mut ApplicationService<NativeProgram>,
) -> (ExactDevelopmentHost, ExactDevelopmentHost) {
    let initial = service.read().snapshot().clone();
    assert_eq!(service.read().runtime().audible(), None);
    assert_eq!(service.read().runtime().audible_sequence(), None);
    let ticket = service.begin_compilation().unwrap().unwrap();
    let program = compile_captured(ticket.snapshot()).unwrap();
    assert_eq!(program.snapshot().revision(), initial.revision());
    assert!(matches!(
        service.finish_compilation(ticket, Ok(program)).unwrap(),
        CompilationCompletion::Prepared
    ));
    assert_eq!(service.read().runtime().audible(), None);
    assert_eq!(service.read().runtime().audible_sequence(), None);
    let (program, token) = service.take_activation().unwrap().unwrap().into_parts();
    let control = ExactDevelopmentHost::prepare(compile_captured(&initial).unwrap());
    let host = ExactDevelopmentHost::prepare(program);
    assert_eq!(
        service.read().runtime().installing(),
        Some(initial.revision())
    );
    assert_eq!(service.read().runtime().audible(), None);
    assert_eq!(service.read().runtime().audible_sequence(), None);
    acknowledge_after_render(service, host, control, token)
}
fn acknowledge_after_render(
    service: &mut ApplicationService<NativeProgram>,
    mut host: ExactDevelopmentHost,
    mut control: ExactDevelopmentHost,
    token: ActivationToken,
) -> (ExactDevelopmentHost, ExactDevelopmentHost) {
    assert_eq!(host.render(), control.render());
    // This cold acknowledgement follows successful rendering of the actual
    // exact program, not compilation, scheduler construction or queue admission.
    let sequence = token.sequence();
    service.confirm_activation(token).unwrap();
    assert_eq!(service.read().runtime().audible_sequence(), Some(sequence));
    assert_eq!(
        service.read().runtime().audible(),
        Some(host.program.snapshot().revision())
    );
    (host, control)
}

#[test]
fn real_compiler_refusal_keeps_exact_audible_program_while_editing_advances() {
    let mut service = service();
    let original = service.read().snapshot().clone();
    let (mut host, mut control) = initial(&mut service);
    let plan = host.program.plan().id();
    let sequence = service.read().runtime().audible_sequence();
    let epoch = host.control.epoch();
    let sampler_node = original.document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Sampler(_)))
        .unwrap()
        .id;
    let expected_rev = original.revision().expected();
    let committed_edit = service
        .execute(
            expected_rev,
            AtomicEdit::single(ProjectOperation::SetParameterField {
                node: sampler_node,
                change: perty_project::authoring::parameter_fields::FieldChange::new(
                    "/play_mode",
                    "\"Loop\"",
                )
                .unwrap(),
            }),
        )
        .unwrap();
    assert_eq!(
        committed_edit.operation().effect(),
        OperationEffect::Complete
    );
    let committed = service.read().snapshot().clone();
    assert_ne!(committed.revision(), original.revision());
    assert_eq!(service.read().runtime().editing(), committed.revision());
    assert_eq!(
        service.read().runtime().audible(),
        Some(original.revision())
    );
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.snapshot().revision(), committed.revision());
    let failure = compile_captured(ticket.snapshot()).unwrap_err();
    assert!(
        failure
            .as_slice()
            .iter()
            .any(|d| d.message.contains("loop"))
    );
    assert!(matches!(
        service.finish_compilation(ticket, Err(failure)).unwrap(),
        CompilationCompletion::Failed
    ));
    let read = service.read();
    assert_eq!(read.runtime().editing(), committed.revision());
    assert_eq!(read.runtime().audible(), Some(original.revision()));
    assert_eq!(read.runtime().audible_sequence(), sequence);
    assert_eq!(
        read.runtime().last_failure().unwrap().revision(),
        committed.revision()
    );
    assert!(
        read.runtime()
            .last_failure()
            .unwrap()
            .diagnostics()
            .iter()
            .all(|d| d.code == RuntimeDiagnosticCode::CompilationFailed)
    );
    assert!(service.take_activation().unwrap().is_none());
    assert_eq!(host.program.plan().id(), plan);
    assert_eq!(host.control.epoch(), epoch);
    assert_eq!(host.program.snapshot().revision(), original.revision());
    for context in host.program.contexts() {
        assert_eq!(context.revision(), original.revision());
        assert_eq!(context.capture().revision(), original.revision());
    }
    assert_eq!(host.render(), control.render());
    assert_eq!(
        service.read().snapshot().document().data(),
        committed.document().data()
    );
    assert_eq!(service.history().len(), 1);
}

#[test]
fn queued_and_superseded_real_compiles_cannot_replace_current_exact_sound() {
    let mut service = service();
    let original = service.read().snapshot().clone();
    let (mut host, mut control) = initial(&mut service);
    let plan = host.program.plan().id();
    edit(&mut service, pan(0.25));
    let stale = service.begin_compilation().unwrap().unwrap();
    let stale_revision = stale.snapshot().revision();
    let stale_program = compile_captured(stale.snapshot()).unwrap();
    edit(&mut service, pan(-0.25));
    let newest = service.read().snapshot().revision();
    assert_ne!(newest, stale_revision);
    assert_eq!(service.read().runtime().queued(), Some(newest));
    let returned = service
        .finish_compilation(stale, Ok(stale_program))
        .unwrap();
    let CompilationCompletion::Superseded(Ok(returned)) = returned else {
        panic!("real successful stale compile must return uninstalled")
    };
    assert_eq!(returned.snapshot().revision(), stale_revision);
    drop(returned); // never offered to the live exact renderer; cold disposal
    assert!(service.take_activation().unwrap().is_none());
    assert_eq!(host.render(), control.render());
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.snapshot().revision(), newest);
    let program = compile_captured(ticket.snapshot()).unwrap();
    assert!(matches!(
        service.finish_compilation(ticket, Ok(program)).unwrap(),
        CompilationCompletion::Prepared
    ));
    assert_eq!(service.read().runtime().prepared(), Some(newest));
    edit(&mut service, pan(0.5));
    let queued = service.read().snapshot().revision();
    assert_eq!(service.read().runtime().prepared(), None);
    assert_eq!(service.read().runtime().queued(), Some(queued));
    assert!(service.take_activation().unwrap().is_none());
    assert_eq!(
        service.read().runtime().audible(),
        Some(original.revision())
    );
    assert_eq!(host.program.plan().id(), plan);
    assert_eq!(host.program.snapshot().revision(), original.revision());
    assert_eq!(host.render(), control.render());
}

#[cfg(feature = "mixed-source-rehearsal")]
#[test]
fn real_exact_session_replacement_acknowledges_only_after_fade_and_cold_collection() {
    use perty_engine::{
        host::session::transfer::replacement::{
            PlanReplacementOutcome, RunningEditMode, RunningReplacementRequest,
        },
        quantities::EventCount,
    };
    use perty_project::authoring::operations::{NoteDraft, PatternTarget};
    let mut service = service();
    let read = service.read();
    let pattern = &read.snapshot().document().data().patterns[0];
    let note = &pattern.notes[0];
    let result = service
        .execute(
            read.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::AddNote {
                pattern: PatternTarget::Existing(pattern.id),
                draft: NoteDraft {
                    start: perty_project::notes::ClipTick::new(24),
                    duration: note.duration,
                    pitch: note.pitch,
                    velocity: note.velocity,
                    legato: note.legato,
                    glide: note.glide.clone(),
                    expression: note.expression.clone(),
                    ornament: note.ornament.clone(),
                    note_graph: note.note_graph,
                },
            }),
        )
        .unwrap();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    let (mut host, _reference) = initial(&mut service);
    let original = service.read().runtime().audible().unwrap();
    let previous_epoch = host.audio.epoch();
    edit(&mut service, pan(0.5));
    let ticket = service.begin_compilation().unwrap().unwrap();
    let program = compile_captured(ticket.snapshot()).unwrap();
    let new_revision = program.snapshot().revision();
    assert!(matches!(
        service.finish_compilation(ticket, Ok(program)).unwrap(),
        CompilationCompletion::Prepared
    ));
    let (program, token) = service.take_activation().unwrap().unwrap().into_parts();
    let at = host.audio.clock();
    let candidate = host
        .control
        .prepare_running_exact_replacement(
            std::sync::Arc::clone(program.shared_plan()),
            program.notes().stream().clone(),
            RunningReplacementRequest {
                profile: profile(),
                transfer: transfer_limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(100_000).unwrap(),
                mode: RunningEditMode::Reset,
            },
            |_| Some(at),
        )
        .unwrap();
    let publication = candidate.id();
    assert_eq!(service.read().runtime().audible(), Some(original));
    let mut begun = None;
    let measured = allocation_counter::measure(|| {
        begun = Some(host.audio.begin_running_replacement(candidate).unwrap());
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(measured.count_current, 0);
    let mut candidate = begun.unwrap();
    assert!(candidate.outcome().is_none());
    assert_eq!(service.read().runtime().audible(), Some(original));
    let mut fade = [0.0; 128];
    let measured = allocation_counter::measure(|| {
        host.audio
            .render_running_replacement(
                &mut candidate,
                AudioBlockMut::new(&mut fade, 64, ChannelLayout::Stereo).unwrap(),
            )
            .unwrap();
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(measured.count_current, 0);
    assert!(matches!(
        candidate.outcome(),
        Some(PlanReplacementOutcome::Installed(_))
    ));
    assert_eq!(service.read().runtime().audible(), Some(original));
    let receipt = host.control.collect_replacement(candidate).unwrap();
    assert_eq!(receipt.id, publication);
    assert_eq!(receipt.plan, program.plan().id());
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    assert_ne!(host.audio.epoch(), previous_epoch);
    assert_eq!(host.control.epoch(), host.audio.epoch());
    host.program = program; // The old canonical/program retention ends cold.
    let sequence = token.sequence();
    service.confirm_activation(token).unwrap();
    assert_eq!(service.read().runtime().audible_sequence(), Some(sequence));
    assert_eq!(service.read().runtime().audible(), Some(new_revision));
    assert!(!host.control.has_replacements());
    // Reset deliberately cuts crossing notes. A later authored onset must still
    // execute through the successor's original exact list and new DSP state.
    let mut future = [0.0; 1024];
    for block in future.chunks_mut(512) {
        let measured = allocation_counter::measure(|| {
            host.audio
                .render(AudioBlockMut::new(block, 256, ChannelLayout::Stereo).unwrap())
                .unwrap();
        });
        assert_eq!(measured.count_total, 0);
        assert_eq!(measured.count_current, 0);
    }
    assert!(future.iter().any(|sample| sample.abs() > 0.1));
    assert!(future[..512].iter().all(|sample| *sample == 0.0));
    assert!(future[512..].iter().any(|sample| sample.abs() > 0.1));
}

#[cfg(feature = "mixed-source-rehearsal")]
fn replacement_song(before: &ProjectSnapshot) -> Vec<ProjectOperation> {
    use perty_project::authoring::operations::*;
    let data = before.document().data();
    let pattern = &data.patterns[0];
    let note = &pattern.notes[0];
    let Track::Instrument(track) = &data.tracks[0] else {
        panic!()
    };
    vec![
        ProjectOperation::ResetSong(SongReset {
            name: "Replacement song".into(),
            tempo: data.transport.default_tempo,
            meter: data.transport.default_meter,
            master_volume: data.master.volume,
        }),
        ProjectOperation::CreatePattern(PatternDraft {
            name: pattern.name.clone(),
            description: pattern.description.clone(),
            length: pattern.length,
            note_graph: pattern.note_graph,
            notes: vec![NoteDraft {
                start: perty_project::notes::ClipTick::new(24),
                duration: note.duration,
                pitch: note.pitch,
                velocity: note.velocity,
                legato: note.legato,
                glide: note.glide.clone(),
                expression: note.expression.clone(),
                ornament: note.ornament.clone(),
                note_graph: note.note_graph,
            }],
        }),
        ProjectOperation::CreateTrack(CreateTrack::Instrument {
            metadata: track.metadata.clone(),
            instrument: track.instrument,
            mix: track.mix.clone(),
            sends: vec![],
        }),
        ProjectOperation::PlaceClip(PlaceClip {
            source: ClipSource::LocalPattern {
                pattern: OperationPosition::new(1),
                transpose: perty_project::values::Transpose::try_from(perty_core::Semitones::ZERO)
                    .unwrap(),
                gain: perty_project::values::LinearGain::try_from(perty_core::Gain::UNITY).unwrap(),
            },
            track: TrackTarget::CreatedBy(OperationPosition::new(2)),
            start: SongTick::new(0),
            length_override: None,
            loop_mode: perty_project::timeline::LoopMode::Clip,
            node_bindings: vec![],
        }),
    ]
}

#[cfg(feature = "mixed-source-rehearsal")]
fn replacement_patch(before: &ProjectSnapshot) -> Vec<ProjectOperation> {
    use perty_project::authoring::operations::*;
    let data = before.document().data();
    let instance = &data.instruments[0];
    let graph = &instance.patch.graph;
    let endpoint = |e: &perty_project::graph::GraphEndpoint| FactoryEndpoint {
        node: FactoryNodePosition::new(graph.nodes.iter().position(|n| n.id == e.node).unwrap()),
        port: e.port.clone(),
    };
    let nodes = graph
        .nodes
        .iter()
        .map(|node| NodeDraft {
            description: node.description.clone(),
            factory: match &node.definition {
                NodeDefinition::Sampler(s) => NativeNodeFactory::Sampler {
                    map: SampleMapTarget::Existing(s.map),
                    parameters: SamplerParameters {
                        pitch_tracking: s.pitch_tracking,
                        level: s.level,
                        play_mode: s.play_mode,
                        direction: s.direction,
                        velocity_sensitivity: s.velocity_sensitivity,
                        fine_tune: s.fine_tune,
                        start_offset: s.start_offset,
                    },
                },
                NodeDefinition::Envelope(e) => NativeNodeFactory::Envelope(e.clone()),
                NodeDefinition::Amplifier(a) => {
                    let mut a = a.clone();
                    a.pan = perty_project::values::Pan::try_from(0.5).unwrap();
                    NativeNodeFactory::Amplifier(a)
                }
                _ => panic!("unexpected witness node"),
            },
        })
        .collect();
    let mut operations = vec![];
    for layout in &data.editor.layouts {
        for node in &graph.nodes {
            operations.push(ProjectOperation::Editor(EditorEdit::RemoveNodeReferences {
                layout: layout.id,
                node: node.id,
            }));
        }
    }
    operations.push(ProjectOperation::ReplaceInstrumentPatch {
        instrument: instance.id,
        draft: Box::new(PatchDraft {
            metadata: instance.patch.metadata.clone(),
            output_trim: instance.patch.output_trim,
            graph: GraphDraft {
                nodes,
                connections: graph
                    .edges
                    .iter()
                    .map(|e| FactoryConnection {
                        from: endpoint(&e.from),
                        to: endpoint(&e.to),
                    })
                    .collect(),
                output: graph.output.as_ref().map(endpoint),
            },
        }),
    });
    operations
}

#[cfg(feature = "mixed-source-rehearsal")]
fn install_replacement(
    service: &mut ApplicationService<NativeProgram>,
    host: &mut ExactDevelopmentHost,
    before: &ProjectSnapshot,
    operations: Vec<ProjectOperation>,
) {
    use perty_engine::{
        host::session::transfer::replacement::{
            PlanReplacementOutcome, RunningEditMode, RunningReplacementRequest,
        },
        quantities::EventCount,
    };
    use perty_project::authoring::operations::AtomicEdit;
    let original = service.read().runtime().audible().unwrap();
    let previous_epoch = host.audio.epoch();
    let result = service
        .execute(before.revision().expected(), AtomicEdit::new(operations))
        .unwrap();
    assert_eq!(
        result.operation().effect(),
        OperationEffect::Complete,
        "{:?}",
        result.operation().diagnostics()
    );
    assert_eq!(service.read().runtime().audible(), Some(original));
    let ticket = service.begin_compilation().unwrap().unwrap();
    let program = compile_captured(ticket.snapshot()).unwrap();
    let revision = program.snapshot().revision();
    assert!(matches!(
        service.finish_compilation(ticket, Ok(program)).unwrap(),
        CompilationCompletion::Prepared
    ));
    let (program, token) = service.take_activation().unwrap().unwrap().into_parts();
    let at = host.audio.clock();
    let candidate = host
        .control
        .prepare_running_exact_replacement(
            std::sync::Arc::clone(program.shared_plan()),
            program.notes().stream().clone(),
            RunningReplacementRequest {
                profile: profile(),
                transfer: transfer_limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(100_000).unwrap(),
                mode: RunningEditMode::Reset,
            },
            |_| Some(at),
        )
        .unwrap();
    let mut candidate = host.audio.begin_running_replacement(candidate).unwrap();
    let mut fade = [0.0; 128];
    host.audio
        .render_running_replacement(
            &mut candidate,
            AudioBlockMut::new(&mut fade, 64, ChannelLayout::Stereo).unwrap(),
        )
        .unwrap();
    let receipt = host.control.collect_replacement(candidate).unwrap();
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    assert_ne!(host.audio.epoch(), previous_epoch);
    assert_eq!(service.read().runtime().audible(), Some(original));
    host.program = program;
    service.confirm_activation(token).unwrap();
    assert_eq!(service.read().runtime().audible(), Some(revision));
    assert!(!host.control.has_replacements());
}

#[cfg(feature = "mixed-source-rehearsal")]
#[test]
fn patch_and_song_replacement_use_real_running_session_retirement_and_successor_pcm() {
    for replace_song in [false, true] {
        let mut service = service();
        let before = service.read().snapshot().clone();
        let operations = if replace_song {
            replacement_song(&before)
        } else {
            replacement_patch(&before)
        };
        let (mut host, _) = initial(&mut service);
        install_replacement(&mut service, &mut host, &before, operations);
        // The replacement song has a future onset; patch replacement resets the
        // crossing voice. Both successors execute their new exact scheduler.
        if replace_song {
            let mut future = [0.0; 1024];
            for block in future.chunks_mut(512) {
                host.audio
                    .render(AudioBlockMut::new(block, 256, ChannelLayout::Stereo).unwrap())
                    .unwrap();
            }
            assert!(future[..512].iter().all(|sample| *sample == 0.0));
            assert!(future[512..].iter().any(|sample| sample.abs() > 0.1));
        } else {
            // V1's mono amplifier sums its panned outputs. Compare real PCM
            // against the previous graph through the explicit pan-law ratio.
            let samples = super::render(&host.program, 1024);
            let previous = super::render(&compile_captured(&before).unwrap(), 1024);
            let angle = 1.5 * std::f32::consts::FRAC_PI_4;
            let ratio = (angle.cos() + angle.sin()) / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
            assert!(samples.iter().any(|sample| *sample > 0.1));
            assert!(
                samples
                    .iter()
                    .zip(&previous)
                    .all(|(new, old)| (*new - old * ratio).abs() < 0.000_001)
            );
        }
    }
}

#[test]
fn actual_exact_runtime_pins_orphan_pcm_until_cold_retirement_after_history_trim() {
    use crate::tests::history_owner_conformance::{collect, large_pcm, remove_sample_references};
    use perty_project::authoring::operations::AssetCollectionStatus;
    let (mut data, mut assets) = fixture();
    let id = large_pcm(&mut data, &mut assets);
    data.patterns[0].notes[0].duration = Some(TickSpan::new(960));
    let mut service = service_from_candidate(data, assets);
    let ticket = service.begin_compilation().unwrap().unwrap();
    let mut native_limits = limits();
    native_limits.pcm = perty_engine::quantities::PreparedBytes::measured(1_000_000);
    let program = owned_patch::compile(
        ticket.snapshot(),
        &requests(ticket.snapshot()),
        profile(),
        native_limits,
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    assert!(matches!(
        service.finish_compilation(ticket, Ok(program)).unwrap(),
        CompilationCompletion::Prepared
    ));
    let (program, token) = service.take_activation().unwrap().unwrap().into_parts();
    let mut runtime = ExactDevelopmentHost::prepare(program);
    assert!(runtime.render().iter().any(|v| v.abs() > 0.1));
    service.confirm_activation(token).unwrap();
    let audible = service.read().runtime().audible();
    remove_sample_references(&mut service);
    assert!(
        service
            .read()
            .snapshot()
            .document()
            .data()
            .sampling
            .samples()
            .is_empty()
    );
    assert_eq!(service.read().runtime().audible(), audible);
    collect(&mut service, id, AssetCollectionStatus::PinnedOrphan);
    // Actual native DSP still reads the old prepared sampler after canonical
    // references and all retained history have gone.
    assert!(runtime.render().iter().any(|v| v.abs() > 0.1));
    drop(runtime); // Cold destruction of source program, renderer and controls.
    // Release is attributable to the real owner, before telemetry is updated.
    assert_eq!(service.read().runtime().audible(), audible);
    collect(&mut service, id, AssetCollectionStatus::Candidate);
    service.observe_session_ended().unwrap();
}
