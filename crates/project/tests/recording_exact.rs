//! Exact native capture/projection feeds the same canonical application service.
#![cfg(feature = "mixed-source-rehearsal")]
#[path = "support/exact_recording_backend.rs"]
mod exact;
#[path = "support/recording_context.rs"]
mod fixture;
use perty_engine::time::SampleTime;
use perty_project::{
    authoring::{
        operations::{NoteCommitMode, OperationEffect},
        recording::*,
    },
    notes::{ClipTick, TickSpan},
};

#[test]
fn exact_recorder_pairs_overlaps_maps_original_ticks_and_keeps_signed_native_errors() {
    let mut owner = RecordingOwner::new(
        fixture::service::<()>(8),
        exact::Backend::new(),
        fixture::limits(),
    )
    .unwrap();
    let arm = fixture::context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let attempt = owner.arm(arm, ()).unwrap();
    owner.input(attempt.capture(), exact::Input::Start).unwrap();
    // 120 BPM at 48 kHz maps one tick to 25 frames. The offset of one
    // frame is retained as native residual, independently of audition.
    for (frame, bytes) in [
        (3001, [0x90, 64, 100]),
        (4001, [0x90, 64, 90]),
        (6001, [0x80, 64, 0]),
        (8001, [0x80, 64, 0]),
    ] {
        owner
            .input(
                attempt.capture(),
                exact::Input::Midi {
                    at: SampleTime::new(frame),
                    bytes,
                },
            )
            .unwrap();
    }
    owner
        .input(attempt.capture(), exact::Input::Finish)
        .unwrap();
    let reply = owner.commit(&attempt, draft.clone()).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    assert_eq!(reply.projection.unwrap().notes.len(), 2);
    assert!(
        reply
            .projection
            .unwrap()
            .notes
            .iter()
            .all(|n| n.onset_error.as_i64() == -1 && n.release_error.as_i64() == -1)
    );
    let binding = reply.binding.clone();
    let read = owner.read();
    let notes = &read.snapshot().document().data().patterns[0].notes;
    assert_eq!(notes.len(), 3);
    assert_eq!(notes[1].start, ClipTick::new(120));
    assert_eq!(notes[1].duration, Some(TickSpan::new(120)));
    assert_eq!(notes[2].start, ClipTick::new(160));
    assert_eq!(notes[2].duration, Some(TickSpan::new(160)));
    assert_eq!(owner.commit(&attempt, draft).unwrap().binding, binding);
    assert_eq!(owner.history().len(), 1);
}

mod loop_capture {
    use super::fixture;
    use perty_core::MidiNote;
    use perty_engine::{
        compile::{RenderConfig, compile},
        host::ConnectionGeneration,
        ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
        looping::{CompiledLoopStream, LoopSettings, journal::LoopJournalEndReason},
        profile::{
            CaptureLimits, CaptureLimitsInput, HostProfile, RecordingLimits as EngineLimits,
        },
        quantities::{
            CapturePassCount, CaptureResultCount, CaptureSourceCount, ChannelLayout, EventCount,
            HeldNoteCount, PreparedBytes, ProjectionTickCount, SampleRate, TrackedInputNoteCount,
        },
        recording::{
            CaptureOutcome, CaptureQuality, TakeReservation,
            notes::{
                AuditionTrace, CaptureDisposition, CaptureMode, CaptureQuantization, CaptureStamp,
                ControllerSnapshot, FixtureRevision, FixtureTargetId, Midi1Input, MusicalInterval,
                loop_capture::{LoopCaptureSession, LoopNoteArmInput},
                projection::ProjectedEnding,
            },
        },
        render::AudioBlockMut,
        schedule::AdmittedCompiledStream,
        tempo::{Bpm, MusicalTick, TempoChange, TempoMap},
        time::{FrameCount, PlanPosition, SampleTime},
        transport::LoopInterval,
    };
    use perty_project::{
        authoring::{
            operations::{NoteCommitMode, OperationEffect},
            recording::*,
        },
        automation::SongTick,
        notes::{ClipTick, NoteVelocity, TickSpan},
        sampling::UnitValue,
        transport::{TempoBpm, TempoShape},
    };

    struct ExactLoopBackend {
        session: LoopCaptureSession,
        source: ConnectionGeneration,
        rate: SampleRate,
        loop_frames: u64,
        active: bool,
        finalized: bool,
        quiescent: bool,
        retained: usize,
        total_rendered: u64,
    }

    enum LoopInput {
        Start,
        Midi { at: SampleTime, bytes: [u8; 3] },
        Render { frames: usize },
        Finish { stop_at: SampleTime },
    }

    fn checked<T, E: std::fmt::Display>(result: Result<T, E>) -> Result<T, BackendError> {
        result.map_err(|e| BackendError::Message(e.to_string()))
    }

    impl ExactLoopBackend {
        fn new(rate_hz: f32, loop_frames: u64, max_passes: u32) -> Self {
            let rate = SampleRate::new(rate_hz).unwrap();
            let profile =
                HostProfile::harness(rate, FrameCount::new(512), ChannelLayout::Mono).unwrap();
            let graph = GraphIr::builder()
                .node(
                    NodeId::new(1),
                    IrNodeKind::Impulse {
                        position: PlanPosition::ZERO,
                    },
                    ExecutionScope::Global,
                )
                .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (NodeId::new(1), PortId::FIRST),
                    (NodeId::new(2), PortId::FIRST),
                    SignalDomain::Audio,
                )
                .build()
                .unwrap();
            let plan = compile(&graph, &RenderConfig::new(profile))
                .into_plan()
                .unwrap();
            let events = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
            let stream = CompiledLoopStream::prepare(
                plan,
                events,
                profile,
                LoopSettings::new(
                    LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(loop_frames)).unwrap(),
                    PlanPosition::ZERO,
                    PreparedBytes::measured(2 << 20),
                )
                .unwrap(),
            )
            .unwrap();
            let limits = EngineLimits::new(
                HeldNoteCount::limit(16).unwrap(),
                EventCount::limit(256).unwrap(),
            )
            .unwrap()
            .with_capture(
                CaptureLimits::new(CaptureLimitsInput {
                    max_tracked_input_notes: TrackedInputNoteCount::limit(32).unwrap(),
                    max_capture_sources: CaptureSourceCount::limit(2).unwrap(),
                    max_capture_passes: CapturePassCount::limit(max_passes).unwrap(),
                    max_pending_capture_results: CaptureResultCount::limit(2).unwrap(),
                    max_capture_bytes: PreparedBytes::limit(4 << 20).unwrap(),
                    max_audio_capture_frames: FrameCount::new(1),
                    max_projection_ticks: ProjectionTickCount::limit(8192).unwrap(),
                    capture_lateness_allowance: FrameCount::ZERO,
                })
                .unwrap(),
            )
            .unwrap();
            let mut session =
                LoopCaptureSession::prepare(stream, limits, PreparedBytes::measured(64 << 10))
                    .unwrap();
            let source = session.bind_source(ControllerSnapshot::neutral()).unwrap();
            Self {
                session,
                source,
                rate,
                loop_frames,
                active: false,
                finalized: false,
                quiescent: false,
                retained: 0,
                total_rendered: 0,
            }
        }
    }

    impl CaptureBackend for ExactLoopBackend {
        type Context = LoopNoteArmContext;
        type Take = TakeReservation;
        type Quality = CaptureQuality;
        type ArmInput = ();
        type PreparedArm = LoopNoteArmInput;
        type Input = LoopInput;
        type InputReceipt = ();
        type Reservation<'a> = &'a mut Self;

        fn base_bytes(&self) -> RecordingBytes {
            RecordingBytes::new(
                self.session.recording_bytes().get() + u64::try_from(size_of::<Self>()).unwrap(),
            )
        }

        fn has_active_capture(&self) -> bool {
            self.active
        }

        fn retained_count(&self) -> CaptureRowCount {
            CaptureRowCount::new(self.retained)
        }

        fn prepare_arm(
            &self,
            context: &LoopNoteArmContext,
            _current: &perty_project::authoring::application::ApplicationRead,
            (): (),
        ) -> Result<LoopNoteArmInput, BackendError> {
            let transport = &context.base.document().data().transport;
            let changes = transport
                .tempo_changes
                .iter()
                .map(|change| {
                    let tick = MusicalTick::new(change.at.as_u64());
                    let bpm = checked(Bpm::new(change.bpm.as_f64()))?;
                    Ok(match change.shape {
                        TempoShape::Step => TempoChange::step(tick, bpm),
                        TempoShape::LinearPeriod => TempoChange::ramp(tick, bpm),
                    })
                })
                .collect::<Result<Vec<_>, BackendError>>()?;
            let tempo = checked(TempoMap::new(
                checked(Bpm::new(transport.default_tempo.as_f64()))?,
                &changes,
                self.rate,
            ))?;
            let end_frame =
                checked(tempo.position_of(MusicalTick::new(context.source.end().as_u64())))?;
            let start_frame =
                checked(tempo.position_of(MusicalTick::new(context.source.start().as_u64())))?;
            if end_frame.as_u64() - start_frame.as_u64() != self.loop_frames {
                return Err(BackendError::Message(
                    "tempo loop frame length does not match stream".into(),
                ));
            }
            Ok(LoopNoteArmInput {
                target: checked(FixtureTargetId::new(1))?,
                expected_revision: FixtureRevision::new(0),
                interval: checked(MusicalInterval::new(
                    MusicalTick::new(context.source.start().as_u64()),
                    MusicalTick::new(context.source.end().as_u64()),
                ))?,
                mode: match context.mode {
                    NoteCommitMode::Overdub => CaptureMode::Overdub,
                    NoteCommitMode::Replace => CaptureMode::Replace,
                },
                quantization: CaptureQuantization::Off,
                tempo,
            })
        }

        fn arm_bytes(&self, _arm: &LoopNoteArmInput) -> RecordingBytes {
            RecordingBytes::new(4 << 20)
        }

        fn arm(&mut self, arm: LoopNoteArmInput) -> Result<TakeReservation, BackendError> {
            let ticket = checked(self.session.arm(arm, &[self.source]))?;
            let seq = checked(self.session.source_sequence(self.source))?;
            checked(self.session.fence(self.source, SampleTime::ZERO, seq))?;
            self.active = true;
            self.retained += 1;
            Ok(ticket)
        }

        fn consume(
            &mut self,
            _take: TakeReservation,
            input: LoopInput,
        ) -> Result<(), BackendError> {
            match input {
                LoopInput::Start => checked(self.session.start())?,
                LoopInput::Midi { at, bytes } => {
                    let epoch = self.session.initial().epoch;
                    let stamp = checked(CaptureStamp::exact_fixture(epoch, at, at))?;
                    let receipt = checked(self.session.publish(
                        self.source,
                        stamp,
                        checked(Midi1Input::from_bytes(bytes))?,
                        AuditionTrace::NotOffered,
                    ))?;
                    if matches!(
                        receipt.capture,
                        CaptureDisposition::Late | CaptureDisposition::Stopped(_)
                    ) {
                        return Err(BackendError::Message(
                            "exact loop source publication refused".into(),
                        ));
                    }
                }
                LoopInput::Render { frames } => {
                    let mut rem = frames;
                    let mut buf = [0.0f32; 512];
                    while rem > 0 {
                        let step = rem.min(512);
                        let block = checked(AudioBlockMut::new(
                            &mut buf[..step],
                            step,
                            ChannelLayout::Mono,
                        ))?;
                        checked(self.session.render(block))?;
                        rem -= step;
                        self.total_rendered += step as u64;
                    }
                }
                LoopInput::Finish { stop_at } => {
                    // CompiledLoopStream acknowledges whole quanta, so render at least one
                    // quantum past `stop_at` so the journal reaches `stop_at` before closing.
                    let render_until = stop_at
                        .as_u64()
                        .saturating_add(u64::from(perty_engine::time::QUANTUM_FRAMES));
                    if self.total_rendered < render_until {
                        let need = usize::try_from(render_until - self.total_rendered).unwrap();
                        let mut buf = [0.0f32; 512];
                        let mut rem = need;
                        while rem > 0 {
                            let step = rem.min(512);
                            let block = checked(AudioBlockMut::new(
                                &mut buf[..step],
                                step,
                                ChannelLayout::Mono,
                            ))?;
                            checked(self.session.render(block))?;
                            rem -= step;
                            self.total_rendered += step as u64;
                        }
                    }
                    let end = self.session.finish_observation();
                    if end.at < stop_at
                        || !matches!(
                            end.reason,
                            LoopJournalEndReason::Finished | LoopJournalEndReason::PassLimit
                        )
                    {
                        return Err(BackendError::Message(format!(
                            "unexpected loop observation end: {end:?} (requested {stop_at:?})"
                        )));
                    }
                    let seq = checked(self.session.source_sequence(self.source))?;
                    checked(self.session.fence(self.source, end.at, seq))?;
                    checked(self.session.finalize())?;
                    checked(self.session.quiesce(self.source, end.at))?;
                    self.active = false;
                    self.finalized = true;
                    self.quiescent = true;
                }
            }
            Ok(())
        }

        fn observe(
            &self,
            _take: TakeReservation,
        ) -> Result<BackendObservation<CaptureQuality>, BackendError> {
            if !self.finalized {
                return Ok(BackendObservation {
                    state: CaptureState::ArmedOrActive,
                    quality: None,
                    sources_quiescent: false,
                    saturated: false,
                });
            }
            let raw = checked(self.session.result())?;
            Ok(BackendObservation {
                state: match raw.effective_outcome() {
                    CaptureOutcome::Complete => CaptureState::Complete,
                    CaptureOutcome::Partial => CaptureState::Partial,
                    CaptureOutcome::Interrupted => CaptureState::Interrupted,
                },
                quality: Some(raw.quality()),
                sources_quiescent: self.quiescent,
                saturated: raw.quality().late_count().saturated(),
            })
        }

        fn project(
            &mut self,
            _take: TakeReservation,
            limits: RecordingLimits,
        ) -> Result<OwnedLoopNoteProjection, BackendError> {
            let native = checked(self.session.project_notes())?;
            let passes = native
                .raw()
                .loop_passes()
                .map(|p| checked(RecordedPassId::try_new(p.id().as_u64())))
                .collect::<Result<Vec<_>, _>>()?;
            let count = native.notes().len();
            if count > limits.projection_notes.get() {
                return Err(BackendError::Message("loop projection note limit".into()));
            }
            let segments = native
                .notes()
                .iter()
                .map(|seg| {
                    let n = seg.note();
                    let ending = match n.ending() {
                        ProjectedEnding::KeyRelease => LoopSegmentEnding::KeyRelease,
                        ProjectedEnding::LoopContinuation => LoopSegmentEnding::LoopContinuation,
                        ProjectedEnding::Synthetic {
                            key_held,
                            pedal_held,
                            ..
                        } => LoopSegmentEnding::SyntheticClosure {
                            key_held,
                            pedal_held,
                        },
                    };
                    Ok(ProjectedLoopSegment {
                        pass: checked(RecordedPassId::try_new(seg.pass().as_u64()))?,
                        occurrence: RecordedOccurrence::new(
                            checked(RecordedSourceGeneration::try_new(
                                n.occurrence().source().as_u64(),
                            ))?,
                            checked(RecordedOccurrenceOrdinal::try_new(n.occurrence().serial()))?,
                        ),
                        start: SongTick::new(n.onset().tick().as_u64()),
                        end: SongTick::new(n.release().tick().as_u64()),
                        pitch: checked(MidiNote::new(n.key().as_u8()))?,
                        velocity: NoteVelocity::new(checked(UnitValue::try_from(
                            n.velocity().as_f32(),
                        ))?),
                        onset_error: NativeFrameError::new(n.onset().error().as_i64()),
                        release_error: NativeFrameError::new(n.release().error().as_i64()),
                        attack: seg.attack(),
                        continues: seg.continues(),
                        ending,
                    })
                })
                .collect::<Result<Vec<_>, BackendError>>()?;
            Ok(OwnedLoopNoteProjection {
                passes,
                segments,
                controllers: false,
            })
        }

        fn reserve(
            &mut self,
            take: TakeReservation,
            expected: BackendObservation<CaptureQuality>,
        ) -> Result<&mut Self, BackendError> {
            if self.active || !self.quiescent || self.observe(take)? != expected {
                return Err(BackendError::State("loop capture reservation mismatch"));
            }
            Ok(self)
        }

        fn discard(
            &mut self,
            take: TakeReservation,
            expected: BackendObservation<CaptureQuality>,
        ) -> Result<(), BackendError> {
            if self.active || !self.quiescent || self.observe(take)? != expected {
                return Err(BackendError::State("loop capture discard mismatch"));
            }
            self.retained = self.retained.saturating_sub(1);
            Ok(())
        }
    }

    fn wide_limits() -> RecordingLimits {
        let mut lim = fixture::limits();
        lim.total_bytes = RecordingBytes::new(64 << 20);
        lim.projection_notes = RecordedNoteCount::new(512);
        lim.projection_bytes = RecordingBytes::new(4 << 20);
        lim
    }

    #[test]
    fn ten_pass_loop_capture_and_commit_at_44100_and_48000_zero_drift_chords_wrap_and_carry() {
        for (rate_hz, bpm) in [(44_100.0_f32, 120.0_f64), (48_000.0_f32, 135.0_f64)] {
            let service = fixture::service::<()>(16);
            // Set project tempo to match test case.
            let base_snap = service.read().snapshot().clone();
            let mut cand = base_snap.document().candidate();
            cand.transport.default_tempo = TempoBpm::try_from(bpm).unwrap();
            cand.transport.tempo_changes.clear();
            let assets = base_snap.assets().clone();
            let reopened = perty_project::authoring::revision::OpenInstanceRegistry::new(
                perty_project::authoring::revision::OpenInstanceCount::new(1),
            )
            .open(cand, assets)
            .unwrap();
            let service = perty_project::authoring::application::ApplicationService::<()>::new(
                perty_project::authoring::operations::ApplicationCore::new(
                    reopened,
                    perty_project::authoring::operations::ApplicationLimits {
                        operations: perty_project::authoring::operations::OperationCount::new(16),
                        document_bytes:
                            perty_project::authoring::operations::DocumentByteCount::new(4_000_000),
                        history_units: perty_project::authoring::operations::HistoryUnitCount::new(
                            16,
                        ),
                        history_bytes: perty_project::authoring::operations::HistoryByteCount::new(
                            1 << 28,
                        ),
                        restoration_bytes:
                            perty_project::authoring::operations::HistoryByteCount::new(1 << 28),
                        retained_asset_bytes:
                            perty_project::authoring::operations::RetainedAssetByteCount::new(
                                1_000_000,
                            ),
                        preparation_bytes:
                            perty_project::authoring::operations::PreparationByteCount::new(
                                4_000_000,
                            ),
                        copy_entities: perty_project::authoring::copy::CopyEntityCount::new(1024),
                        copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(1024),
                    },
                )
                .unwrap(),
            );

            let ref_tempo = TempoMap::new(
                Bpm::new(bpm).unwrap(),
                &[],
                SampleRate::new(rate_hz).unwrap(),
            )
            .unwrap();
            let loop_ticks = 480u64; // half-note loop
            let loop_frames = ref_tempo
                .position_of(MusicalTick::new(loop_ticks))
                .unwrap()
                .as_u64();
            let tick_frame = |pass: u64, tick: u64| -> SampleTime {
                let local = ref_tempo
                    .position_of(MusicalTick::new(tick))
                    .unwrap()
                    .as_u64();
                SampleTime::new(pass * loop_frames + local)
            };

            let backend = ExactLoopBackend::new(rate_hz, loop_frames, 10);
            let mut owner = RecordingOwner::new(service, backend, wide_limits()).unwrap();
            let snap = owner.read().snapshot().clone();
            let pattern = snap.document().data().patterns[0].id;
            let arm = LoopNoteArmContext {
                base: snap,
                pattern,
                source: SourceInterval::new(SongTick::new(0), SongTick::new(loop_ticks)).unwrap(),
                destination: NoteDestination {
                    origin: ClipTick::new(0),
                    evidence: MappingEvidence::ExplicitPatternOrigin,
                },
                mode: NoteCommitMode::Overdub,
                quantization: RecordingQuantization::Off,
                max_passes: RecordedPassCount::try_new(10).unwrap(),
            };
            let attempt = owner.arm(arm.clone(), ()).unwrap();
            owner.input(attempt.capture(), LoopInput::Start).unwrap();

            // Publish events across 10 passes (passes 0..10):
            // - Pass 0: 2-note chord [60, 64] at ticks [60, 180) + repeated pitch 60 at [240, 360)
            // - Pass 1: note 67 released EXACTLY at wrap boundary (tick 360 -> pass 2 tick 0)
            // - Pass 4 -> Pass 5: held note 72 crossing wrap (pass 4 tick 360 -> pass 5 tick 120)
            // - Pass 9 (10th pass!): note 62 at [120, 240) to prove ZERO cumulative drift after 9 wraps!
            let events = [
                // Pass 0 chord + repeated pitch
                (tick_frame(0, 60), [0x90, 60, 100]),
                (tick_frame(0, 60), [0x90, 64, 95]),
                (tick_frame(0, 180), [0x80, 60, 0]),
                (tick_frame(0, 180), [0x80, 64, 0]),
                (tick_frame(0, 240), [0x90, 60, 110]),
                (tick_frame(0, 360), [0x80, 60, 0]),
                // Pass 1 release exactly at wrap boundary (pass 2 start)
                (tick_frame(1, 360), [0x90, 67, 105]),
                (SampleTime::new(2 * loop_frames), [0x80, 67, 0]),
                // Pass 4 -> Pass 5 held note across wrap
                (tick_frame(4, 360), [0x90, 72, 100]),
                (tick_frame(5, 120), [0x80, 72, 0]),
                // Pass 9 (10th pass) exact tick verification
                (tick_frame(9, 120), [0x90, 62, 100]),
                (tick_frame(9, 240), [0x80, 62, 0]),
            ];
            for (at, bytes) in events {
                owner
                    .input(attempt.capture(), LoopInput::Midi { at, bytes })
                    .unwrap();
            }
            // Render all 10 passes using varied block sizes (37, 64, 128, 256).
            let stop_at = SampleTime::new(10 * loop_frames);
            let mut rendered = 0u64;
            let blocks = [37usize, 64, 128, 256];
            let mut i = 0;
            while rendered < stop_at.as_u64() {
                let step = blocks[i % blocks.len()]
                    .min(usize::try_from(stop_at.as_u64() - rendered).unwrap());
                i += 1;
                owner
                    .input(attempt.capture(), LoopInput::Render { frames: step })
                    .unwrap();
                rendered += step as u64;
            }
            owner
                .input(attempt.capture(), LoopInput::Finish { stop_at })
                .unwrap();

            let projection = owner.project_for_preview(attempt.capture()).unwrap();
            assert_eq!(projection.passes.len(), 10);

            // 1. Selecting ONLY pass 5 (index 5) refuses because of isolated carry-in of note 72!
            let isolated_draft = arm.draft(
                LoopPassSelection::try_new(vec![projection.passes[5]]).unwrap(),
                CarryOutPolicy::TrimToSelection,
            );
            assert!(matches!(
                preview_loop_commit(&isolated_draft, &projection, wide_limits()),
                Err(RecordingError::Projection { .. })
            ));

            // 2. Selecting ONLY pass 4 (index 4) refuses with CarryOutPolicy::Refuse, trims with TrimToSelection!
            let carry_out_refuse = arm.draft(
                LoopPassSelection::try_new(vec![projection.passes[4]]).unwrap(),
                CarryOutPolicy::Refuse,
            );
            assert!(matches!(
                preview_loop_commit(&carry_out_refuse, &projection, wide_limits()),
                Err(RecordingError::Projection { .. })
            ));
            let carry_out_trim = arm.draft(
                LoopPassSelection::try_new(vec![projection.passes[4]]).unwrap(),
                CarryOutPolicy::TrimToSelection,
            );
            let trim_preview =
                preview_loop_commit(&carry_out_trim, &projection, wide_limits()).unwrap();
            assert_eq!(trim_preview.carry_out_trims.len(), 1);
            assert_eq!(
                trim_preview.inserted_notes[0].draft.duration,
                TickSpan::new(120)
            );

            // 3. Selecting all 10 passes joins pass 4->5 note 72 into ONE note of duration 240
            //    and proves pass 9 (10th pass) projected to exact ticks [120, 240) with ZERO drift!
            let all_draft = arm.draft(
                LoopPassSelection::try_new(projection.passes.clone()).unwrap(),
                CarryOutPolicy::Refuse,
            );
            let all_preview = preview_loop_commit(&all_draft, &projection, wide_limits()).unwrap();
            // 6 performed notes total: 60, 64, repeated 60, 67 (wrap-released), 72 (joined 4->5), 62 (pass 9).
            assert_eq!(all_preview.inserted_notes.len(), 6);

            let wrap_released = all_preview
                .inserted_notes
                .iter()
                .find(|n| n.draft.pitch == MidiNote::new(67).unwrap())
                .unwrap();
            assert_eq!(wrap_released.start_pass, projection.passes[1]);
            assert_eq!(wrap_released.end_pass, projection.passes[1]);
            assert_eq!(wrap_released.draft.start, ClipTick::new(360));
            assert_eq!(wrap_released.draft.duration, TickSpan::new(120));

            let joined_cross_wrap = all_preview
                .inserted_notes
                .iter()
                .find(|n| n.draft.pitch == MidiNote::new(72).unwrap())
                .unwrap();
            assert_eq!(joined_cross_wrap.start_pass, projection.passes[4]);
            assert_eq!(joined_cross_wrap.end_pass, projection.passes[5]);
            assert_eq!(joined_cross_wrap.draft.start, ClipTick::new(360));
            assert_eq!(joined_cross_wrap.draft.duration, TickSpan::new(240));
            assert!(joined_cross_wrap.overhangs_window);

            let tenth_pass_note = all_preview
                .inserted_notes
                .iter()
                .find(|n| n.draft.pitch == MidiNote::new(62).unwrap())
                .unwrap();
            assert_eq!(tenth_pass_note.start_pass, projection.passes[9]);
            assert_eq!(tenth_pass_note.draft.start, ClipTick::new(120));
            assert_eq!(tenth_pass_note.draft.duration, TickSpan::new(120));
            assert_eq!(tenth_pass_note.onset_error, NativeFrameError::new(0));
            assert_eq!(tenth_pass_note.release_error, NativeFrameError::new(0));

            // 4. Commit all 10 passes atomically through RecordingOwner!
            let reply = owner.commit(&attempt, all_draft).unwrap();
            assert_eq!(reply.historical.effect(), OperationEffect::Complete);
            // 1 original fixture note + 6 recorded notes = 7 notes in canonical pattern.
            assert_eq!(
                owner.read().snapshot().document().data().patterns[0]
                    .notes
                    .len(),
                7
            );
        }
    }

    #[test]
    fn unsupported_sustain_pedal_refuses_loop_projection_and_retains_take() {
        let ref_tempo = TempoMap::new(
            Bpm::new(120.0).unwrap(),
            &[],
            SampleRate::new(48_000.0).unwrap(),
        )
        .unwrap();
        let loop_frames = ref_tempo
            .position_of(MusicalTick::new(480))
            .unwrap()
            .as_u64();
        let backend = ExactLoopBackend::new(48_000.0, loop_frames, 2);
        let mut owner =
            RecordingOwner::new(fixture::service::<()>(8), backend, wide_limits()).unwrap();
        let snap = owner.read().snapshot().clone();
        let pattern = snap.document().data().patterns[0].id;
        let arm = LoopNoteArmContext {
            base: snap,
            pattern,
            source: SourceInterval::new(SongTick::new(0), SongTick::new(480)).unwrap(),
            destination: NoteDestination {
                origin: ClipTick::new(0),
                evidence: MappingEvidence::ExplicitPatternOrigin,
            },
            mode: NoteCommitMode::Overdub,
            quantization: RecordingQuantization::Off,
            max_passes: RecordedPassCount::try_new(2).unwrap(),
        };
        let attempt = owner.arm(arm, ()).unwrap();
        owner.input(attempt.capture(), LoopInput::Start).unwrap();
        owner
            .input(
                attempt.capture(),
                LoopInput::Midi {
                    at: SampleTime::new(100),
                    bytes: [0xb0, 64, 127], // CC64 sustain pedal!
                },
            )
            .unwrap();
        owner
            .input(
                attempt.capture(),
                LoopInput::Midi {
                    at: SampleTime::new(200),
                    bytes: [0x90, 60, 100],
                },
            )
            .unwrap();
        owner
            .input(
                attempt.capture(),
                LoopInput::Midi {
                    at: SampleTime::new(600),
                    bytes: [0x80, 60, 0],
                },
            )
            .unwrap();
        owner
            .input(
                attempt.capture(),
                LoopInput::Finish {
                    stop_at: SampleTime::new(loop_frames),
                },
            )
            .unwrap();

        // Projection refuses unsupported sustain pedal while retaining the complete take!
        assert!(matches!(
            owner.project_for_preview(attempt.capture()),
            Err(RecordingError::Backend(_))
        ));
        assert_eq!(owner.enumerate().unwrap().len(), 1);
    }
}
