use super::*;
use crate::{
    compile::{RenderConfig, compile},
    host::session::{
        SessionCommandCapacity, SessionLimits,
        transfer::{SessionAudio, SessionControl, SessionTransferLimits},
    },
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
    profile::{CaptureLimits, CaptureLimitsInput, HostProfile},
    quantities::{
        Amplitude, CapturePassCount, CaptureResultCount, CaptureSourceCount, ChannelLayout,
        EventCount, HeldNoteCount, ProjectionTickCount, SampleRate, TrackedInputNoteCount,
    },
    render::AudioBlockMut,
    schedule::AdmittedCompiledStream,
    time::PlanPosition,
};

pub(crate) fn setup() -> (SessionControl, SessionAudio) {
    let graph = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::new(0.25).unwrap(),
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
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Mono,
    )
    .unwrap();
    let plan = compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let stream = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    SessionControl::prepare(
        plan.into(),
        stream,
        profile,
        SessionTransferLimits {
            session: SessionLimits {
                commands: SessionCommandCapacity::new(4).unwrap(),
                command_bytes: PreparedBytes::limit(100_000).unwrap(),
            },
            control_bytes: PreparedBytes::limit(100_000).unwrap(),
        },
    )
    .unwrap()
}
pub(crate) fn limits(bytes: u64, frames: u64) -> RecordingLimits {
    RecordingLimits::new(
        HeldNoteCount::limit(1).unwrap(),
        EventCount::limit(16).unwrap(),
    )
    .unwrap()
    .with_capture(
        CaptureLimits::new(CaptureLimitsInput {
            max_tracked_input_notes: TrackedInputNoteCount::limit(1).unwrap(),
            max_capture_sources: CaptureSourceCount::limit(1).unwrap(),
            max_capture_passes: CapturePassCount::limit(1).unwrap(),
            max_pending_capture_results: CaptureResultCount::limit(2).unwrap(),
            max_capture_bytes: PreparedBytes::limit(bytes).unwrap(),
            max_audio_capture_frames: FrameCount::new(frames),
            max_projection_ticks: ProjectionTickCount::limit(1024).unwrap(),
            capture_lateness_allowance: FrameCount::ZERO,
        })
        .unwrap(),
    )
    .unwrap()
}
pub(crate) fn request() -> PcmCaptureRequest {
    PcmCaptureRequest {
        format: OutputFormat {
            rate: SampleRate::new(48_000.0).unwrap(),
            layout: ChannelLayout::Stereo,
        },
        source_first: InputFrame::new(17),
        source_at: SampleTime::new(13),
        start: SampleTime::new(29),
        end: SampleTime::new(199),
        anchor: StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        descriptors: RecordCount::limit(8).unwrap(),
    }
}
pub(crate) fn original() -> Vec<f32> {
    (0_u16..800)
        .map(|n| {
            if n.is_multiple_of(31) {
                -0.0
            } else {
                f32::from(n) / 1000.0
            }
        })
        .collect()
}
pub(crate) fn attach(audio: &mut SessionAudio, capture: PreparedPcmCapture) {
    audio
        .attach_pcm_capture(capture)
        .unwrap_or_else(|(_, error)| panic!("{error}"));
}
pub(crate) fn play(control: &mut SessionControl, audio: &mut SessionAudio, at: SampleTime) {
    audio.enqueue(control.prepare_play(at).unwrap()).unwrap();
}
pub(crate) fn render(audio: &mut SessionAudio, frames: usize) -> Vec<f32> {
    let mut output = vec![0.0; frames];
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| audio
            .render(AudioBlockMut::new(&mut output, frames, ChannelLayout::Mono).unwrap())
            .unwrap()),
        0
    );
    output
}

#[test]
fn source_identity_is_available_before_publication_and_follows_the_actual_raw_owner() {
    let (mut control, mut audio) = setup();
    let capture = control
        .prepare_pcm_capture(request(), &original(), limits(1_000_000, 1024))
        .unwrap();
    let identity = capture.source_generation();
    assert_eq!(capture.descriptors().count(), 0);
    let second = control
        .prepare_pcm_capture(request(), &original(), limits(1_000_000, 1024))
        .unwrap();
    assert_ne!(identity, second.source_generation());
    assert_eq!(capture.plan_id(), second.plan_id());
    attach(&mut audio, capture);
    play(&mut control, &mut audio, SampleTime::ZERO);
    render(&mut audio, 512);
    let capture = audio.pcm_capture().unwrap();
    assert_eq!(capture.status(), PcmCaptureStatus::Complete);
    assert!(capture.descriptors().count() > 0);
    assert!(
        capture
            .descriptors()
            .all(|descriptor| descriptor.generation() == identity)
    );
    let detached = audio.take_pcm_capture().unwrap();
    assert_eq!(detached.source_generation(), identity);
    drop(detached);
    assert_eq!(
        control.pcm_capture_usage().unwrap().unwrap().retained.get(),
        1
    );
    drop(second);
    assert_eq!(
        control.pcm_capture_usage().unwrap().unwrap().retained.get(),
        0
    );
}

#[test]
fn source_and_capture_have_separate_byte_charges_and_bad_final_input_preserves_old_owner() {
    let (mut control, mut audio) = setup();
    let data = original();
    let req = request();
    let capture = control
        .prepare_pcm_capture(req, &data, limits(1_000_000, 1024))
        .unwrap();
    let exact = capture.bytes_reserved().get();
    let expected = size_of::<PcmStorage>() as u64
        + array_bytes::<f32>(data.len()).unwrap()
        + array_bytes::<f32>(340).unwrap()
        + array_bytes::<Option<PcmDescriptor>>(8).unwrap();
    assert_eq!(exact, expected);
    let session_exact = control.pcm_capture_usage().unwrap().unwrap().bytes.get();
    drop(capture);
    assert!(
        control
            .prepare_pcm_capture(req, &data, limits(session_exact, 1024))
            .is_ok()
    );
    assert!(matches!(
        control.prepare_pcm_capture(req, &data, limits(session_exact - 1, 1024)),
        Err(PcmCaptureError::Storage(CaptureError::ByteBudget { .. }))
    ));
    let capture = control
        .prepare_pcm_capture(req, &data, limits(1_000_000, 1024))
        .unwrap();
    attach(&mut audio, capture);
    let mut invalid = data;
    *invalid.last_mut().unwrap() = f32::NAN;
    assert!(matches!(
        control.prepare_pcm_capture(req, &invalid, limits(1_000_000, 1024)),
        Err(PcmCaptureError::SourceShape)
    ));
    assert_eq!(
        audio.pcm_capture().unwrap().status(),
        PcmCaptureStatus::Armed
    );
    assert_eq!(audio.pcm_capture().unwrap().bytes_reserved().get(), exact);
    let (mut other_control, _) = setup();
    assert!(matches!(
        other_control.prepare_pcm_capture(req, &original(), limits(1_000_000, 399)),
        Err(PcmCaptureError::FrameBudget)
    ));
    let mut few = req;
    few.descriptors = RecordCount::limit(3).unwrap();
    assert!(matches!(
        control.prepare_pcm_capture(few, &original(), limits(1_000_000, 1024)),
        Err(PcmCaptureError::DescriptorBudget)
    ));
}

#[test]
fn missing_or_duplicate_private_source_emission_cannot_be_hidden_by_capture_count() {
    let (mut control, _) = setup();
    for duplicate in [false, true] {
        let mut req = request();
        req.source_at = SampleTime::ZERO;
        req.start = SampleTime::ZERO;
        req.end = SampleTime::new(128);
        let mut capture = control
            .prepare_pcm_capture(req, &original(), limits(1_000_000, 1024))
            .unwrap();
        // Discard a real, privately emitted selected span. It still advances source cursor.
        let _span = capture
            .storage
            .source
            .emit(SampleTime::ZERO)
            .unwrap()
            .unwrap();
        let at = if duplicate {
            SampleTime::ZERO
        } else {
            SampleTime::new(64)
        };
        capture.stage(
            capture.binding(),
            at,
            crate::host::session::PlaybackState::Playing(req.anchor),
            None,
        );
        assert!(matches!(
            capture.status(),
            PcmCaptureStatus::Interrupted(PcmFault {
                reason: PcmFaultReason::SourceGap,
                ..
            })
        ));
        assert!(capture.qualified_samples().is_empty());
        assert!(capture.validate_complete().is_err());
    }
}

#[test]
fn hot_invalid_samples_and_corrupt_descriptor_chain_refuse() {
    let (mut control, mut audio) = setup();
    let req = request();
    let mut capture = control
        .prepare_pcm_capture(req, &original(), limits(1_000_000, 1024))
        .unwrap();
    capture
        .storage
        .source
        .corrupt_sample_for_test(32, f32::INFINITY);
    attach(&mut audio, capture);
    play(&mut control, &mut audio, SampleTime::ZERO);
    let _output = render(&mut audio, 512);
    assert!(matches!(
        audio.pcm_capture().unwrap().status(),
        PcmCaptureStatus::Interrupted(PcmFault {
            reason: PcmFaultReason::SourceShape,
            ..
        })
    ));
    let _removed = audio.take_pcm_capture().unwrap();
    let (mut control, mut audio) = setup();
    attach(
        &mut audio,
        control
            .prepare_pcm_capture(req, &original(), limits(1_000_000, 1024))
            .unwrap(),
    );
    play(&mut control, &mut audio, SampleTime::ZERO);
    let _output = render(&mut audio, 512);
    let mut capture = audio.take_pcm_capture().unwrap();
    capture.validate_complete().unwrap();
    capture.storage.descriptors[1].as_mut().unwrap().first = InputFrame::new(999);
    assert_eq!(capture.validate_complete(), Err(PcmCaptureError::Chain));
}

#[test]
fn session_byte_and_result_entitlements_follow_prepared_and_removed_owners_until_drop() {
    let (mut control, mut audio) = setup();
    let req = request();
    let data = original();
    let probe = control
        .prepare_pcm_capture(req, &data, limits(1_000_000, 1024))
        .unwrap();
    let per_take = probe.bytes_reserved().get();
    let metadata = control.pcm_capture_usage().unwrap().unwrap().bytes.get() - per_take;
    drop(probe);
    let constrained = limits(metadata + 2 * per_take - 1, 1024);
    let a = control
        .prepare_pcm_capture(req, &data, constrained)
        .unwrap();
    let before = control.pcm_capture_usage().unwrap().unwrap();
    assert!(matches!(
        control.prepare_pcm_capture(req, &data, constrained),
        Err(PcmCaptureError::Storage(CaptureError::ByteBudget { .. }))
    ));
    assert_eq!(control.pcm_capture_usage().unwrap().unwrap(), before);
    assert!(matches!(
        control.prepare_pcm_capture(req, &data, limits(1_000_000, 1024)),
        Err(PcmCaptureError::ConfigurationChanged)
    ));
    drop(a);
    let enough = limits(metadata + 2 * per_take, 1024);
    let a = control.prepare_pcm_capture(req, &data, enough).unwrap();
    let b = control.prepare_pcm_capture(req, &data, enough).unwrap();
    assert!(matches!(
        control.prepare_pcm_capture(req, &data, enough),
        Err(PcmCaptureError::Storage(CaptureError::ResultsFull))
    ));
    attach(&mut audio, a);
    let removed = audio.take_pcm_capture().unwrap();
    let usage = control.pcm_capture_usage().unwrap().unwrap();
    assert_eq!(usage.retained.get(), 2);
    assert_eq!(usage.bytes.get(), metadata + 2 * per_take);
    drop(b);
    assert_eq!(
        control.pcm_capture_usage().unwrap().unwrap().retained.get(),
        1
    );
    assert_eq!(
        control.pcm_capture_usage().unwrap().unwrap().bytes.get(),
        metadata + per_take
    );
    drop(removed);
    let usage = control.pcm_capture_usage().unwrap().unwrap();
    assert_eq!(usage.retained.get(), 0);
    assert_eq!(usage.bytes.get(), metadata);
    assert_eq!(usage.limit, None);
}
