//! Jobs stay pinned to their revision.
use super::*;

#[test]
fn mcp_05_revision_a_jobs_stay_pinned_while_editing_b_and_undo_reproduces_exact_digest() {
    let dir = TestTempDir::new("rev-a-pin");
    let wav_path = dir.path().join("rev_a_export.wav");
    let (service, pattern_id, instrument_id) = open_reference_service();
    let mut host = LocalServiceHost::try_new(
        service,
        jobs_enabled_limits(HeadlessCustodyMode::QualifiedMutable),
    )
    .unwrap();
    let session = host.attach(full_job_grants()).unwrap();

    let rev_a = host.owner().read().snapshot().revision();
    let frames = RenderFrameLimit::new(24_000).unwrap();

    // Submit revision-A WAV export AND revision-A pattern audio analysis asynchronously.
    let ServiceResponse::JobSubmitted(wav_sub) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitArrangementWavJob {
            expected: rev_a.expected(),
            destination: wav_path.clone(),
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            end: SongTick::new(960),
        },
        1,
    )
    .unwrap() else {
        panic!("expected JobSubmitted for WAV");
    };
    assert_eq!(wav_sub.pinned_revision, rev_a);
    assert!(wav_sub.dispatch_warning.is_none());

    let ServiceResponse::JobSubmitted(pat_sub) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitPatternAnalysisJob {
            expected: rev_a.expected(),
            pattern: pattern_id,
            instrument: instrument_id,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            frames,
        },
        2,
    )
    .unwrap() else {
        panic!("expected JobSubmitted for pattern analysis");
    };
    assert_eq!(pat_sub.pinned_revision, rev_a);

    // Immediately edit document to revision B while revision-A jobs run in the background.
    let ServiceResponse::Edited(edit_b) = send_request(
        &mut host,
        session,
        ServiceRequest::ExecuteEdit {
            expected: rev_a.expected(),
            operation: note_op(pattern_id, 0, 72),
        },
        3,
    )
    .unwrap() else {
        panic!("expected Edited receipt for revision B");
    };
    let rev_b = edit_b.after;
    assert_ne!(rev_a, rev_b);

    // Inspection stays responsive on revision B while background renders execute.
    let ServiceResponse::ProjectOverview(overview) =
        send_request(&mut host, session, ServiceRequest::ProjectOverview, 4).unwrap()
    else {
        panic!("expected ProjectOverview");
    };
    assert_eq!(overview.revision, rev_b);

    // Collect revision-A WAV export job: must identify revision A, label stale == true vs B,
    // and expose mix, requested_end, qualifications, and exact publication facts (`JOB-INV-012`).
    let wav_done = wait_for_job_joined(&mut host, session, wav_sub.job_id);
    assert_eq!(wav_done.state, JobState::Succeeded, "{wav_done:?}");
    assert_eq!(wav_done.kind, JobKindSummary::ArrangementWavExport);
    assert_eq!(wav_done.pinned_revision, rev_a);
    assert_eq!(wav_done.current_revision, rev_b);
    assert!(wav_done.stale);
    assert_eq!(wav_done.published_count.get(), 1);
    assert_eq!(wav_done.failed_or_unknown_publication_count.get(), 0);
    assert_eq!(wav_done.remaining_temporary_count.get(), 0);
    let wav_token = wav_done.token.expect("terminal result token");

    let ServiceResponse::JobResult(wav_report) = send_request(
        &mut host,
        session,
        ServiceRequest::GetJobResult {
            job_id: wav_sub.job_id,
        },
        200,
    )
    .unwrap() else {
        panic!("expected JobResult for WAV");
    };
    let JobResultReport {
        summary: wav_summary,
        publications: wav_pubs,
        payload:
            Some(JobResultPayload::ArrangementWavExport {
                renderer,
                mix,
                sample_rate,
                requested_end,
                rendered_frames,
                wav_digest,
                wav_bytes,
                path,
                qualifications,
                ..
            }),
        ..
    } = *wav_report
    else {
        panic!("expected ArrangementWavExport payload");
    };
    assert_eq!(wav_summary.pinned_revision, rev_a);
    assert!(wav_summary.stale);
    assert_eq!(renderer, OfflineRenderer::NativeExact);
    assert_eq!(mix, MixPolicy::FloatHeadroom);
    assert_eq!(requested_end, SongTick::new(960));
    assert_eq!(sample_rate, DeviceSampleRate::DVD_QUALITY);
    assert!(rendered_frames.as_u64() > 0);
    assert!(!qualifications.is_empty());
    assert_eq!(wav_pubs.len(), 1);
    assert_eq!(wav_pubs[0].outcome, PublicationOutcome::Published);
    let disk_bytes = std::fs::read(&path).unwrap();
    assert_eq!(disk_bytes.len(), wav_bytes.get());
    assert_eq!(&disk_bytes[..4], b"RIFF");
    assert_eq!(&disk_bytes[8..12], b"WAVE");
    let actual_hash: [u8; 32] = Sha256::digest(&disk_bytes).into();
    assert_eq!(&actual_hash, wav_digest.as_bytes());

    // Collect revision-A pattern analysis job.
    let pat_done = wait_for_job_joined(&mut host, session, pat_sub.job_id);
    assert_eq!(pat_done.state, JobState::Succeeded, "{pat_done:?}");
    assert_eq!(pat_done.kind, JobKindSummary::PatternAnalysis);
    assert_eq!(pat_done.pinned_revision, rev_a);
    assert_eq!(pat_done.current_revision, rev_b);
    assert!(pat_done.stale);
    let pat_token = pat_done.token.expect("terminal result token");

    let ServiceResponse::JobResult(pat_report) = send_request(
        &mut host,
        session,
        ServiceRequest::GetJobResult {
            job_id: pat_sub.job_id,
        },
        210,
    )
    .unwrap() else {
        panic!("expected JobResult for pattern analysis");
    };
    let Some(JobResultPayload::PatternAnalysis(rev_a_measure)) = pat_report.payload else {
        panic!("expected PatternAnalysis payload");
    };
    assert_eq!(rev_a_measure.revision, rev_a);
    assert_eq!(rev_a_measure.requested_frames.as_u64(), frames.get() as u64);
    assert!(rev_a_measure.rendered_frames.as_u64() > 0);
    assert!(
        rev_a_measure.level.peak_db[0].is_finite() && rev_a_measure.level.peak_db[1].is_finite()
    );

    // Render revision B and prove revision B audibly differs from revision A (`N8`).
    let ServiceResponse::JobSubmitted(pat_b_sub) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitPatternAnalysisJob {
            expected: rev_b.expected(),
            pattern: pattern_id,
            instrument: instrument_id,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            frames,
        },
        215,
    )
    .unwrap() else {
        panic!("expected JobSubmitted for revision B");
    };
    let pat_b_done = wait_for_job_joined(&mut host, session, pat_b_sub.job_id);
    assert_eq!(pat_b_done.state, JobState::Succeeded);
    assert!(!pat_b_done.stale);
    let pat_b_token = pat_b_done.token.unwrap();
    let ServiceResponse::JobResult(pat_b_report) = send_request(
        &mut host,
        session,
        ServiceRequest::GetJobResult {
            job_id: pat_b_sub.job_id,
        },
        218,
    )
    .unwrap() else {
        panic!("expected JobResult for B");
    };
    let Some(JobResultPayload::PatternAnalysis(rev_b_measure)) = pat_b_report.payload else {
        panic!("expected PatternAnalysis payload for B");
    };
    assert_ne!(
        rev_b_measure.pcm_digest, rev_a_measure.pcm_digest,
        "revision B must render audibly different PCM than revision A"
    );

    // Undo revision B -> revision C (same musical content as A) and verify exact sample digest.
    let ServiceResponse::Edited(undo_c) = send_request(
        &mut host,
        session,
        ServiceRequest::Undo {
            expected: rev_b.expected(),
        },
        220,
    )
    .unwrap() else {
        panic!("expected Undo receipt");
    };
    let rev_c = undo_c.after;
    assert_ne!(rev_c, rev_a);
    assert_ne!(rev_c, rev_b);

    let ServiceResponse::JobSubmitted(pat_c_sub) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitPatternAnalysisJob {
            expected: rev_c.expected(),
            pattern: pattern_id,
            instrument: instrument_id,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            frames,
        },
        230,
    )
    .unwrap() else {
        panic!("expected JobSubmitted for revision C");
    };
    let pat_c_done = wait_for_job_joined(&mut host, session, pat_c_sub.job_id);
    assert_eq!(pat_c_done.state, JobState::Succeeded);
    assert_eq!(pat_c_done.pinned_revision, rev_c);
    assert!(!pat_c_done.stale);
    let pat_c_token = pat_c_done.token.expect("terminal token");

    let ServiceResponse::JobResult(pat_c_report) = send_request(
        &mut host,
        session,
        ServiceRequest::GetJobResult {
            job_id: pat_c_sub.job_id,
        },
        240,
    )
    .unwrap() else {
        panic!("expected JobResult for C");
    };
    let Some(JobResultPayload::PatternAnalysis(rev_c_measure)) = pat_c_report.payload else {
        panic!("expected PatternAnalysis payload for C");
    };
    assert_eq!(
        rev_c_measure.pcm_digest, rev_a_measure.pcm_digest,
        "undo must reproduce exact PCM samples at fresh revision"
    );

    // Explicit ForgetJob releases records and rejects double-forget (`JOB-INV-016`, `JOB-INV-017`).
    for token in [wav_token, pat_token, pat_b_token, pat_c_token] {
        let ServiceResponse::JobForgotten { job_id } =
            send_request(&mut host, session, ServiceRequest::ForgetJob { token }, 300).unwrap()
        else {
            panic!("expected JobForgotten");
        };
        assert_eq!(job_id, token.job());
    }
    assert!(matches!(
        send_request(
            &mut host,
            session,
            ServiceRequest::ForgetJob { token: wav_token },
            310,
        ),
        Err(ServiceError::Execution(_))
    ));
    let ServiceResponse::Jobs(list) =
        send_request(&mut host, session, ServiceRequest::ListJobs, 320).unwrap()
    else {
        panic!("expected ListJobs");
    };
    assert!(list.jobs.is_empty());
}
