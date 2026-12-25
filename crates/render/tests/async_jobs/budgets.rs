//! Job limits and reply budgets.
use super::*;

#[test]
fn default_host_disables_jobs_until_explicitly_qualified() {
    // `MCP-INV-003` (B7): default host allocates zero job registries/workers and refuses
    // every job request fail-closed even when the caller holds full grants.
    let (service, pattern_id, instrument_id) = open_reference_service();
    let mut host = LocalServiceHost::try_new(service, HostDeliveryLimits::default()).unwrap();
    assert!(host.jobs().is_none());
    assert_eq!(host.reconcile_live_state().retained_jobs, 0);
    assert!(matches!(host.close_jobs().unwrap(), CloseResult::Ready));

    let session = host.attach(full_job_grants()).unwrap();
    let rev = host.owner().read().snapshot().revision();
    assert!(matches!(
        send_request(&mut host, session, ServiceRequest::ListJobs, 1),
        Err(ServiceError::UnsupportedOperation(_))
    ));
    assert!(matches!(
        send_request(
            &mut host,
            session,
            ServiceRequest::SubmitPatternAnalysisJob {
                expected: rev.expected(),
                pattern: pattern_id,
                instrument: instrument_id,
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                frames: RenderFrameLimit::new(256).unwrap(),
            },
            2,
        ),
        Err(ServiceError::UnsupportedOperation(_))
    ));
}

#[test]
fn small_reply_budget_refuses_job_side_effects_before_execution() {
    // `MCP-INV-003` (B1): when max_reply_bytes is MIN_REPLY_BYTES (smaller than
    // worst_case_reply_bytes), Submit*Job and ForgetJob must refuse BEFORE executing any
    // side effect (no worker spawned, no WAV written, no record forgotten).
    let dir = TestTempDir::new("small-reply");
    let wav_path = dir.path().join("must_not_exist.wav");
    let (service, pattern_id, instrument_id) = open_reference_service();
    let mut host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            max_reply_bytes: ReplyByteBudget::new(MIN_REPLY_BYTES).unwrap(),
            job_limits: Some(ServiceJobLimits::DEFAULT),
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let session = host.attach(full_job_grants()).unwrap();
    let rev = host.owner().read().snapshot().revision();

    assert!(matches!(
        send_request(
            &mut host,
            session,
            ServiceRequest::SubmitArrangementWavJob {
                expected: rev.expected(),
                destination: wav_path.clone(),
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                end: SongTick::new(480),
            },
            1,
        ),
        Err(ServiceError::ReplyTooLarge { .. })
    ));
    assert_eq!(host.reconcile_live_state().retained_jobs, 0);
    assert!(!wav_path.exists());

    // Also admit a job directly as operator, complete it, and verify ForgetJob under
    // MIN_REPLY_BYTES refuses BEFORE forgetting when receipt wouldn't fit (or succeeds if
    // size_of::<ServiceResponse>() <= MIN_REPLY_BYTES — check exact boundary).
    let op_job_id = {
        let (owner, jobs) = host.owner_and_jobs_mut();
        let jobs = jobs.unwrap();
        let id = admit_pattern_analysis(
            jobs,
            owner,
            rev.expected(),
            PatternAudioJobRequest {
                pattern: pattern_id,
                instrument: instrument_id,
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                max_frames: PatternJobFrameLimit::new(256).unwrap(),
            },
        )
        .unwrap();
        jobs.dispatch().unwrap();
        id
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    let token = loop {
        host.poll_jobs().unwrap();
        let obs = host.jobs().unwrap().status(op_job_id).unwrap();
        if obs.joined {
            break obs.token.unwrap();
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    };
    let forget_req = ServiceRequest::ForgetJob { token };
    let expected_too_large = forget_req.worst_case_reply_bytes() > MIN_REPLY_BYTES;
    let res = send_request(&mut host, session, forget_req, 10);
    if expected_too_large {
        assert!(matches!(res, Err(ServiceError::ReplyTooLarge { .. })));
        assert_eq!(
            host.reconcile_live_state().retained_jobs,
            1,
            "ForgetJob must NOT release custody when its receipt cannot fit"
        );
        host.jobs_mut().unwrap().forget(token).unwrap();
    } else {
        assert_eq!(
            res.unwrap(),
            ServiceResponse::JobForgotten { job_id: op_job_id }
        );
    }
}

#[test]
fn many_placement_passes_and_distinct_placements_stay_retrievable_within_16kib() {
    // `JOB-INV-012` & `MCP-INV-003` (B1): arrangements with hundreds of placement passes
    // (or >64 distinct placements) must deduplicate/cap inline qualifications with exact
    // totals so `GetJobResult` NEVER fails with `ReplyTooLarge`.
    let (service, pattern_id, _) = open_reference_service();
    let track_id = service.read().snapshot().document().data().tracks[0].id();
    let mut host = LocalServiceHost::try_new(
        service,
        jobs_enabled_limits(HeadlessCustodyMode::QualifiedMutable),
    )
    .unwrap();
    let session = host.attach(full_job_grants()).unwrap();

    // Create a compact 12-tick empty pattern and place 75 non-overlapping 10-pass repeats
    // (total 750+ raw V1InertPlacementGain qualifications and 75+ distinct placements —
    // well over 16 KiB if un-deduplicated/uncapped — while keeping the reference song's
    // sounding placement intact at tick 0).
    let mut rev = host.owner().read().snapshot().revision();
    let short_pat_len = 12u64;
    let ServiceResponse::Edited(pat_ed) = send_request(
        &mut host,
        session,
        ServiceRequest::ExecuteEdit {
            expected: rev.expected(),
            operation: ProjectOperation::CreatePattern(PatternDraft {
                name: "PassStress".into(),
                description: String::new(),
                length: ClipLength::try_from(short_pat_len).unwrap(),
                note_graph: None,
                notes: Vec::new(),
            }),
        },
        1,
    )
    .unwrap() else {
        panic!("expected Created pattern");
    };
    rev = pat_ed.after;
    let stress_pattern_id = host
        .owner()
        .read()
        .snapshot()
        .document()
        .data()
        .patterns
        .iter()
        .find(|p| p.id != pattern_id)
        .expect("newly created stress pattern")
        .id;

    let (base_transpose, base_gain) = host
        .owner()
        .read()
        .snapshot()
        .document()
        .data()
        .placements
        .iter()
        .find_map(|p| match p {
            Placement::Pattern(pat) => Some((pat.transpose, pat.gain)),
            Placement::Automation(_) => None,
        })
        .expect("reference song has a pattern placement");
    let repeat_len = TickSpan::new(short_pat_len * 10);
    for (tick_ms, chunk_start) in (2u64..).zip((0..75usize).step_by(25)) {
        let mut ops = Vec::new();
        for idx in chunk_start..(chunk_start + 25).min(75) {
            ops.push(ProjectOperation::PlaceClip(PlaceClip {
                source: ClipSource::Pattern {
                    pattern: stress_pattern_id,
                    transpose: base_transpose,
                    gain: base_gain,
                },
                track: TrackTarget::Existing(track_id),
                start: SongTick::new(u64::try_from(idx).unwrap() * short_pat_len * 10),
                length_override: Some(repeat_len),
                loop_mode: LoopMode::Repeat,
                node_bindings: Vec::new(),
            }));
        }
        let ServiceResponse::Edited(ed) = send_request(
            &mut host,
            session,
            ServiceRequest::ExecuteBatch {
                expected: rev.expected(),
                operations: ops,
            },
            tick_ms,
        )
        .unwrap() else {
            panic!("expected Edited batch");
        };
        rev = ed.after;
    }

    let placement_count = host
        .owner()
        .read()
        .snapshot()
        .document()
        .data()
        .placements
        .iter()
        .filter(|p| matches!(p, Placement::Pattern(_)))
        .count();
    assert!(placement_count >= 75);

    let full_end =
        perty_render::owned_patch::jobs::arrangement_end(host.owner().read().snapshot()).unwrap();
    let ServiceResponse::JobSubmitted(sub) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitArrangementAnalysisJob {
            expected: rev.expected(),
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            end: full_end,
        },
        100,
    )
    .unwrap() else {
        panic!("expected JobSubmitted for large arrangement");
    };
    let done = wait_for_job_joined(&mut host, session, sub.job_id);
    assert_eq!(done.state, JobState::Succeeded, "{done:?}");
    assert_eq!(done.kind, JobKindSummary::ArrangementAnalysis);

    let ServiceResponse::JobResult(report) = send_request(
        &mut host,
        session,
        ServiceRequest::GetJobResult { job_id: sub.job_id },
        200,
    )
    .unwrap() else {
        panic!("expected retrievable JobResult within 16 KiB");
    };
    let Some(JobResultPayload::ArrangementAnalysis {
        qualifications,
        total_qualifications,
        qualifications_truncated,
        peak,
        rms,
        ..
    }) = report.payload
    else {
        panic!("expected ArrangementAnalysis payload");
    };
    assert!(total_qualifications.get() >= 700);
    assert_eq!(qualifications.len(), MAX_SERVICE_JOB_QUALIFICATIONS);
    assert!(qualifications_truncated);
    assert!(peak.as_f64() > 0.0);
    assert!(rms.as_f64() > 0.0);

    let token = done.token.unwrap();
    assert_eq!(
        send_request(&mut host, session, ServiceRequest::ForgetJob { token }, 210).unwrap(),
        ServiceResponse::JobForgotten { job_id: sub.job_id }
    );
}

#[test]
fn moderate_reply_budget_refuses_jobs_whose_terminal_result_would_exceed_budget() {
    // `MCP-INV-003` & `JOB-INV-012` (B1): with a 2 KiB reply budget, a submission receipt
    // (~700 bytes) WOULD fit, yet every job family whose worst-case `GetJobResult` reply
    // exceeds 2 KiB MUST be refused BEFORE admission (zero workers, zero retained jobs).
    let dir = TestTempDir::new("moderate-reply");
    let wav_path = dir.path().join("must_not_admit.wav");
    let (service, pattern_id, instrument_id) = open_reference_service();
    let mut host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            max_reply_bytes: ReplyByteBudget::new(2_048).unwrap(),
            job_limits: Some(ServiceJobLimits::DEFAULT),
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let session = host.attach(full_job_grants()).unwrap();
    let rev = host.owner().read().snapshot().revision();
    let frames = RenderFrameLimit::new(256).unwrap();

    let requests = [
        ServiceRequest::SubmitPatternAnalysisJob {
            expected: rev.expected(),
            pattern: pattern_id,
            instrument: instrument_id,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            frames,
        },
        ServiceRequest::SubmitPatternSvgJob {
            expected: rev.expected(),
            pattern: pattern_id,
            instrument: instrument_id,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            frames,
            view: PatternVizView::WaveformOverview,
        },
        ServiceRequest::SubmitArrangementAnalysisJob {
            expected: rev.expected(),
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            end: SongTick::new(480),
        },
        ServiceRequest::SubmitArrangementWavJob {
            expected: rev.expected(),
            destination: wav_path.clone(),
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            end: SongTick::new(480),
        },
    ];
    for (idx, req) in requests.into_iter().enumerate() {
        // Also prove every job family's worst-case terminal result fits inside the default 16 KiB!
        assert!(
            req.worst_case_result_reply_bytes() <= MAX_REPLY_BYTES,
            "default 16 KiB reply budget must accommodate worst-case job result: {} bytes",
            req.worst_case_result_reply_bytes()
        );
        assert!(matches!(
            send_request(&mut host, session, req, 1 + idx as u64),
            Err(ServiceError::ReplyTooLarge { .. })
        ));
    }
    assert_eq!(host.reconcile_live_state().retained_jobs, 0);
    assert!(!wav_path.exists());
}

#[test]
fn bound_diagnostic_text_unconditionally_marks_truncation_for_ascii_and_utf8() {
    // `JOB-INV-019` (B3, NB5): unconditional witness that truncated diagnostics ALWAYS end
    // with explicit truncation indication and never exceed MAX_ERROR_MESSAGE_BYTES.
    let short = "short diagnostic";
    assert_eq!(bound_diagnostic_text(short), short);

    let ascii_long = "x".repeat(400);
    let ascii_bounded = bound_diagnostic_text(&ascii_long);
    assert!(ascii_bounded.len() <= MAX_ERROR_MESSAGE_BYTES);
    assert!(ascii_bounded.ends_with(TRUNCATED_TEXT_SUFFIX));

    // Multi-byte UTF-8 boundary check: 200 × 2-byte 'é' = 400 bytes.
    let utf8_long = "é".repeat(200);
    let utf8_bounded = bound_diagnostic_text(&utf8_long);
    assert!(utf8_bounded.len() <= MAX_ERROR_MESSAGE_BYTES);
    assert!(utf8_bounded.ends_with(TRUNCATED_TEXT_SUFFIX));
}
