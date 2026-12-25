//! Cancellation, failed publication and disconnect.
use super::*;

#[test]
fn deterministic_queued_cancellation_and_responsive_inspection() {
    let (service, pattern_id, instrument_id) = open_reference_service();
    let mut host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            job_limits: Some(
                ServiceJobLimits::new(JobCount::new(4), JobCount::new(4), JobCount::new(1))
                    .unwrap(),
            ),
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let session = host.attach(full_job_grants()).unwrap();
    let rev = host.owner().read().snapshot().revision();

    // Deterministically admit a job without dispatching yet (`JOB-INV-007`), then cancel
    // through the service facade before any worker is ever spawned.
    let queued_id = {
        let (owner, jobs) = host.owner_and_jobs_mut();
        admit_pattern_analysis(
            jobs.expect("jobs enabled"),
            owner,
            rev.expected(),
            PatternAudioJobRequest {
                pattern: pattern_id,
                instrument: instrument_id,
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                max_frames: PatternJobFrameLimit::new(480_000).unwrap(),
            },
        )
        .unwrap()
    };

    // CancelJob polls, authorizes, and cancels BEFORE dispatching — guaranteed Queued -> Cancelled!
    let ServiceResponse::JobCancelled(cancel_queued) = send_request(
        &mut host,
        session,
        ServiceRequest::CancelJob { job_id: queued_id },
        1,
    )
    .unwrap() else {
        panic!("expected JobCancelled");
    };
    assert_eq!(cancel_queued.outcome, JobCancelOutcome::Requested);
    assert_eq!(cancel_queued.summary.kind, JobKindSummary::PatternAnalysis);
    assert_eq!(cancel_queued.summary.state, JobState::Cancelled);
    assert!(cancel_queued.summary.joined);
    assert!(cancel_queued.warning.is_none());

    // Repeating cancellation on a terminal job returns AlreadyTerminal (`JOB-INV-007`).
    let ServiceResponse::JobCancelled(cancel_repeat) = send_request(
        &mut host,
        session,
        ServiceRequest::CancelJob { job_id: queued_id },
        2,
    )
    .unwrap() else {
        panic!("expected JobCancelled repeat");
    };
    assert_eq!(cancel_repeat.outcome, JobCancelOutcome::AlreadyTerminal);

    // Submit a long background job and verify inspection stays responsive concurrently (`MCP-05`).
    let ServiceResponse::JobSubmitted(running_job) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitPatternAnalysisJob {
            expected: rev.expected(),
            pattern: pattern_id,
            instrument: instrument_id,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            frames: RenderFrameLimit::new(480_000).unwrap(),
        },
        3,
    )
    .unwrap() else {
        panic!("expected JobSubmitted");
    };
    let ServiceResponse::ProjectOverview(overview) =
        send_request(&mut host, session, ServiceRequest::ProjectOverview, 4).unwrap()
    else {
        panic!("expected ProjectOverview");
    };
    assert_eq!(overview.revision, rev);
    let ServiceResponse::PatternAnalysis(sym) = send_request(
        &mut host,
        session,
        ServiceRequest::AnalyzePattern {
            expected: rev.expected(),
            pattern: pattern_id,
        },
        5,
    )
    .unwrap() else {
        panic!("expected PatternAnalysis");
    };
    assert_eq!(sym.revision, rev);

    let done = wait_for_job_joined(&mut host, session, running_job.job_id);
    assert_eq!(done.state, JobState::Succeeded);

    let t_q = cancel_queued.summary.token.unwrap();
    assert_eq!(
        send_request(
            &mut host,
            session,
            ServiceRequest::ForgetJob { token: t_q },
            100
        )
        .unwrap(),
        ServiceResponse::JobForgotten { job_id: t_q.job() }
    );
    let t_r = done.token.unwrap();
    assert_eq!(
        send_request(
            &mut host,
            session,
            ServiceRequest::ForgetJob { token: t_r },
            101
        )
        .unwrap(),
        ServiceResponse::JobForgotten { job_id: t_r.job() }
    );
}

#[test]
fn failed_wav_publication_preserves_existing_file_and_reports_truthful_custody_facts() {
    // `JOB-INV-009/010/012` (B2) & `JOB-INV-019` (B3): exporting to an already existing file
    // must fail cleanly without overwriting it, report `published_count == 0`,
    // `failed_or_unknown_publication_count == 1`, and include exact `JobPublicationSummary`
    // with `PublicationOutcome::Failed(_)` in `JobResultReport`.
    let dir = TestTempDir::new("existing-wav");
    // Use a long filename so any error message mentioning the path exercises truncation too.
    let long_name = format!("{}.wav", "a".repeat(200));
    let wav_path = dir.path().join(long_name);
    std::fs::write(&wav_path, b"EXISTING_USER_FILE").unwrap();

    let (service, _, _) = open_reference_service();
    let mut host = LocalServiceHost::try_new(
        service,
        jobs_enabled_limits(HeadlessCustodyMode::QualifiedMutable),
    )
    .unwrap();
    let session = host.attach(full_job_grants()).unwrap();
    let rev = host.owner().read().snapshot().revision();

    let ServiceResponse::JobSubmitted(sub) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitArrangementWavJob {
            expected: rev.expected(),
            destination: wav_path.clone(),
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            end: SongTick::new(480),
        },
        1,
    )
    .unwrap() else {
        panic!("expected JobSubmitted");
    };
    let done = wait_for_job_joined(&mut host, session, sub.job_id);
    assert_eq!(done.state, JobState::Failed);
    assert_eq!(
        done.published_count.get(),
        0,
        "failed publication must never be counted as published"
    );
    assert_eq!(done.failed_or_unknown_publication_count.get(), 1);
    assert_eq!(done.remaining_temporary_count.get(), 0);
    assert_eq!(std::fs::read(&wav_path).unwrap(), b"EXISTING_USER_FILE");

    let ServiceResponse::JobResult(report) = send_request(
        &mut host,
        session,
        ServiceRequest::GetJobResult { job_id: sub.job_id },
        200,
    )
    .unwrap() else {
        panic!("expected JobResult");
    };
    assert!(report.payload.is_none());
    assert_eq!(report.publications.len(), 1);
    assert!(matches!(
        report.publications[0].outcome,
        PublicationOutcome::Failed(_)
    ));
    assert!(report.publications[0].prepared_digest.is_some());
    assert!(report.publications[0].prepared_bytes.is_some());
    assert!(!report.diagnostics.is_empty());
    for diag in &report.diagnostics {
        assert!(diag.message.len() <= MAX_ERROR_MESSAGE_BYTES);
    }
    if let Some(first) = &done.first_diagnostic {
        assert!(first.len() <= MAX_ERROR_MESSAGE_BYTES);
    }

    // Also explicitly verify truncation marker via a very long failing path (>256 bytes).
    let long_sub = dir
        .path()
        .join("x".repeat(180))
        .join("y".repeat(180))
        .join("z.wav");
    let err = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitArrangementWavJob {
            expected: rev.expected(),
            destination: long_sub,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            end: SongTick::new(480),
        },
        210,
    )
    .unwrap_err();
    let ServiceError::Execution(msg) = err else {
        panic!("expected Execution error for missing parent dir, got {err:?}");
    };
    assert!(msg.len() <= MAX_ERROR_MESSAGE_BYTES);
    if msg.len() == MAX_ERROR_MESSAGE_BYTES || msg.contains("truncated") {
        assert!(
            msg.ends_with(TRUNCATED_TEXT_SUFFIX),
            "truncated diagnostic must carry explicit truncation suffix: {msg}"
        );
    }

    let token = done.token.unwrap();
    assert_eq!(
        send_request(&mut host, session, ServiceRequest::ForgetJob { token }, 220).unwrap(),
        ServiceResponse::JobForgotten { job_id: sub.job_id }
    );
}

#[test]
fn disconnect_preserves_jobs_accounts_uncertain_submission_and_nonblocking_close() {
    let (service, pattern_id, instrument_id) = open_reference_service();
    let mut host =
        LocalServiceHost::try_new(service, jobs_enabled_limits(HeadlessCustodyMode::ReadOnly))
            .unwrap();
    let session = host.attach(full_job_grants()).unwrap();
    let rev = host.owner().read().snapshot().revision();

    // Submit and dispatch, then disconnect BEFORE acknowledging the reply (`MCP-INV-004`, N5).
    let SubmitOutcome::Admitted { request_id } = host
        .submit(
            session,
            ServiceRequest::SubmitArrangementAnalysisJob {
                expected: rev.expected(),
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                end: SongTick::new(960),
            },
        )
        .unwrap()
    else {
        panic!("expected direct admission");
    };
    assert_eq!(host.dispatch_next().unwrap(), Some(request_id));
    let job_id = {
        let peeked = host.peek_next_reply(session).unwrap().unwrap();
        let Ok(ServiceResponse::JobSubmitted(sub)) = &peeked.outcome else {
            panic!("expected JobSubmitted reply");
        };
        assert!(peeked.committed);
        sub.job_id
    };

    // Simulate sudden client transport loss BEFORE ack (`JOB-INV-015`, `MCP-INV-004`).
    host.observe_peer_hangup();
    assert!(!host.is_attached());
    let recon = host.reconcile_live_state();
    assert_eq!(recon.retained_jobs, 1);
    assert_eq!(recon.uncertain_commits, 1);

    // Operator polls until finished without any client session.
    let deadline = Instant::now() + Duration::from_secs(30);
    let obs = loop {
        host.poll_jobs().unwrap();
        let obs = host.jobs().unwrap().status(job_id).unwrap();
        if obs.joined {
            break obs;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(obs.state, JobState::Succeeded);

    // Nonblocking close via direct jobs_mut().close() keeps registry closing state in sync (N2)
    // and returns NotReady while retained custody exists (`JOB-INV-018`).
    let CloseResult::NotReady(retained) = host.jobs_mut().unwrap().close().unwrap() else {
        panic!("expected NotReady while completed job is still retained");
    };
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].id, job_id);
    // poll_jobs() must remain non-failing after direct close (N2).
    host.poll_jobs().unwrap();

    // Admission after close refuses cleanly (`JOB-INV-018`).
    let (owner, jobs) = host.owner_and_jobs_mut();
    let admit_after_close = admit_pattern_analysis(
        jobs.unwrap(),
        owner,
        rev.expected(),
        PatternAudioJobRequest {
            pattern: pattern_id,
            instrument: instrument_id,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            max_frames: PatternJobFrameLimit::new(256).unwrap(),
        },
    );
    assert!(admit_after_close.is_err());

    // Operator inspects retained payload directly, forgets it, then closes cleanly.
    let result = host.jobs().unwrap().result(job_id).unwrap();
    let payload = result
        .payload
        .as_ref()
        .expect("arrangement analysis payload");
    let NativeJobResult::Audio(audio) = payload.as_ref() else {
        panic!("expected Audio result");
    };
    let NativeJobOutput::Analysis { peak, rms } = audio.output else {
        panic!("expected Analysis output");
    };
    assert!(peak.as_f64() > 0.0);
    assert!(rms.as_f64() > 0.0);
    drop(result);

    host.jobs_mut().unwrap().forget(obs.token.unwrap()).unwrap();
    assert!(matches!(host.close_jobs().unwrap(), CloseResult::Ready));
    assert_eq!(host.reconcile_live_state().retained_jobs, 0);
}
