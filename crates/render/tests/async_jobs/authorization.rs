//! Grants, isolation, custody and leases.
use super::*;

#[test]
fn grants_revocation_operator_isolation_custody_stale_revision_and_lease_refusals() {
    let dir = TestTempDir::new("leases-and-auth");
    let wav1 = dir.path().join("lease1.wav");
    let wav2 = dir.path().join("lease2.wav");
    let op_wav = dir.path().join("operator_export.wav");

    // 1. Default READ_ONLY_INSPECTION denies every job request (`MCP-INV-002`, `JOB-INV-021`).
    let (service, pattern_id, instrument_id) = open_reference_service();
    let mut ro_host =
        LocalServiceHost::try_new(service, jobs_enabled_limits(HeadlessCustodyMode::ReadOnly))
            .unwrap();
    let ro_session = ro_host.attach(ServiceGrants::READ_ONLY_INSPECTION).unwrap();
    let rev = ro_host.owner().read().snapshot().revision();
    assert!(matches!(
        send_request(&mut ro_host, ro_session, ServiceRequest::ListJobs, 1),
        Err(ServiceError::Denied(_))
    ));
    assert!(matches!(
        send_request(
            &mut ro_host,
            ro_session,
            ServiceRequest::SubmitPatternAnalysisJob {
                expected: rev.expected(),
                pattern: pattern_id,
                instrument: instrument_id,
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                frames: RenderFrameLimit::new(256).unwrap(),
            },
            2,
        ),
        Err(ServiceError::Denied(_))
    ));

    // 2. Domain-specific result & status authorization (`MCP-INV-002`, `JOB-INV-021` — B4):
    // Operator submits a WAV job; client WITH `routes.jobs + read_job_results + measure_audio`
    // (but WITHOUT `export_wav`) must NOT see it in ListJobs or access its status/result/cancel!
    let (service, _, _) = open_reference_service();
    let mut auth_host =
        LocalServiceHost::try_new(service, jobs_enabled_limits(HeadlessCustodyMode::ReadOnly))
            .unwrap();
    let rev = auth_host.owner().read().snapshot().revision();
    let op_wav_id = {
        let save = SavePath::try_from(std::path::absolute(&op_wav).unwrap()).unwrap();
        let (owner, jobs) = auth_host.owner_and_jobs_mut();
        let jobs = jobs.unwrap();
        let id = admit_wav(
            jobs,
            owner,
            rev.expected(),
            &save,
            DeviceSampleRate::DVD_QUALITY,
            SongTick::new(480),
        )
        .unwrap();
        jobs.dispatch().unwrap();
        id
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    let op_wav_token = loop {
        auth_host.poll_jobs().unwrap();
        let obs = auth_host.jobs().unwrap().status(op_wav_id).unwrap();
        if obs.joined {
            break obs.token.unwrap();
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    };

    let measure_only_grants = ServiceGrants {
        routes: RouteGrants {
            render_offline: true,
            jobs: true,
            ..RouteGrants::NONE
        },
        effects: EffectGrants {
            measure_audio: true,
            read_job_results: true,
            manage_jobs: true,
            ..EffectGrants::NONE
        },
    };
    let s_meas = auth_host.attach(measure_only_grants).unwrap();
    // Operator's WAV job is hidden from ListJobs and denied on GetJobStatus/GetJobResult/ForgetJob!
    let ServiceResponse::Jobs(visible) =
        send_request(&mut auth_host, s_meas, ServiceRequest::ListJobs, 1).unwrap()
    else {
        panic!("expected ListJobs");
    };
    assert!(visible.jobs.is_empty());
    assert!(matches!(
        send_request(
            &mut auth_host,
            s_meas,
            ServiceRequest::GetJobStatus { job_id: op_wav_id },
            2
        ),
        Err(ServiceError::Denied(_))
    ));
    assert!(matches!(
        send_request(
            &mut auth_host,
            s_meas,
            ServiceRequest::GetJobResult { job_id: op_wav_id },
            3
        ),
        Err(ServiceError::Denied(_))
    ));
    assert!(matches!(
        send_request(
            &mut auth_host,
            s_meas,
            ServiceRequest::ForgetJob {
                token: op_wav_token
            },
            4
        ),
        Err(ServiceError::Denied(_))
    ));

    // Client CAN submit an arrangement analysis job in ReadOnly custody, then revoking
    // `measure_audio` OR `read_job_results` blocks GetJobResult even with `routes.jobs`!
    let ServiceResponse::JobSubmitted(analysis_sub) = send_request(
        &mut auth_host,
        s_meas,
        ServiceRequest::SubmitArrangementAnalysisJob {
            expected: rev.expected(),
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            end: SongTick::new(480),
        },
        5,
    )
    .unwrap() else {
        panic!("expected arrangement analysis job admitted in ReadOnly custody");
    };
    let done = wait_for_job_joined(&mut auth_host, s_meas, analysis_sub.job_id);
    assert_eq!(done.state, JobState::Succeeded);

    // Revoke `read_job_results` while keeping `routes.jobs + measure_audio`: GetJobResult denied!
    auth_host
        .revoke_grants(ServiceGrants {
            routes: RouteGrants {
                jobs: true,
                ..RouteGrants::NONE
            },
            effects: EffectGrants {
                measure_audio: true,
                ..EffectGrants::NONE
            },
        })
        .unwrap();
    assert!(matches!(
        send_request(
            &mut auth_host,
            s_meas,
            ServiceRequest::GetJobResult {
                job_id: analysis_sub.job_id,
            },
            50,
        ),
        Err(ServiceError::Denied(_))
    ));
    // Revoke `measure_audio` too: now even GetJobStatus is denied!
    auth_host
        .revoke_grants(ServiceGrants {
            routes: RouteGrants {
                jobs: true,
                ..RouteGrants::NONE
            },
            effects: EffectGrants::NONE,
        })
        .unwrap();
    assert!(matches!(
        send_request(
            &mut auth_host,
            s_meas,
            ServiceRequest::GetJobStatus {
                job_id: analysis_sub.job_id,
            },
            51,
        ),
        Err(ServiceError::Denied(_))
    ));
    // Operator cleans up both retained jobs directly.
    auth_host
        .jobs_mut()
        .unwrap()
        .forget(done.token.unwrap())
        .unwrap();
    auth_host.jobs_mut().unwrap().forget(op_wav_token).unwrap();

    // 3. Stale revision, record exhaustion, and destination output lease refusal (`JOB-INV-002/003/005`).
    let (service, pattern_id, instrument_id) = open_reference_service();
    let mut host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            job_limits: Some(
                ServiceJobLimits::new(JobCount::new(2), JobCount::new(2), JobCount::new(1))
                    .unwrap(),
            ),
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let session = host.attach(full_job_grants()).unwrap();
    let rev0 = host.owner().read().snapshot().revision();

    let ServiceResponse::Edited(ed) = send_request(
        &mut host,
        session,
        ServiceRequest::ExecuteEdit {
            expected: rev0.expected(),
            operation: note_op(pattern_id, 0, 64),
        },
        1,
    )
    .unwrap() else {
        panic!("expected Edited");
    };
    let rev1 = ed.after;

    assert_eq!(
        send_request(
            &mut host,
            session,
            ServiceRequest::SubmitPatternAnalysisJob {
                expected: rev0.expected(),
                pattern: pattern_id,
                instrument: instrument_id,
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                frames: RenderFrameLimit::new(256).unwrap(),
            },
            2,
        ),
        Err(ServiceError::StaleRevision {
            expected: rev0.expected(),
            actual: rev1,
        })
    );

    // Admit WAV export 1 -> while still retained (not forgotten), WAV export 2 is refused by
    // the global destination lease (`JOB-INV-005`, `JOB-INV-015`).
    let ServiceResponse::JobSubmitted(w1) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitArrangementWavJob {
            expected: rev1.expected(),
            destination: wav1,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            end: SongTick::new(480),
        },
        3,
    )
    .unwrap() else {
        panic!("expected w1 admitted");
    };
    let w1_done = wait_for_job_joined(&mut host, session, w1.job_id);
    assert_eq!(w1_done.state, JobState::Succeeded);

    assert!(matches!(
        send_request(
            &mut host,
            session,
            ServiceRequest::SubmitArrangementWavJob {
                expected: rev1.expected(),
                destination: wav2.clone(),
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                end: SongTick::new(480),
            },
            100,
        ),
        Err(ServiceError::Execution(_))
    ));

    // Fill second record slot; third job refuses on record limit.
    let ServiceResponse::JobSubmitted(a2) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitPatternAnalysisJob {
            expected: rev1.expected(),
            pattern: pattern_id,
            instrument: instrument_id,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            frames: RenderFrameLimit::new(256).unwrap(),
        },
        101,
    )
    .unwrap() else {
        panic!("expected second record slot admitted");
    };
    assert!(matches!(
        send_request(
            &mut host,
            session,
            ServiceRequest::SubmitPatternAnalysisJob {
                expected: rev1.expected(),
                pattern: pattern_id,
                instrument: instrument_id,
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                frames: RenderFrameLimit::new(256).unwrap(),
            },
            102,
        ),
        Err(ServiceError::Execution(_))
    ));

    // Forget w1 -> frees both destination lease and record slot -> w2 now succeeds!
    let w1_token = w1_done.token.unwrap();
    assert_eq!(
        send_request(
            &mut host,
            session,
            ServiceRequest::ForgetJob { token: w1_token },
            103
        )
        .unwrap(),
        ServiceResponse::JobForgotten {
            job_id: w1_token.job()
        }
    );
    let ServiceResponse::JobSubmitted(w2) = send_request(
        &mut host,
        session,
        ServiceRequest::SubmitArrangementWavJob {
            expected: rev1.expected(),
            destination: wav2,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            end: SongTick::new(480),
        },
        104,
    )
    .unwrap() else {
        panic!("expected w2 admitted after forgetting w1");
    };
    let w2_done = wait_for_job_joined(&mut host, session, w2.job_id);
    let a2_done = wait_for_job_joined(&mut host, session, a2.job_id);
    assert_eq!(w2_done.state, JobState::Succeeded);
    assert_eq!(a2_done.state, JobState::Succeeded);
    let w2_token = w2_done.token.unwrap();
    assert_eq!(
        send_request(
            &mut host,
            session,
            ServiceRequest::ForgetJob { token: w2_token },
            200
        )
        .unwrap(),
        ServiceResponse::JobForgotten {
            job_id: w2_token.job()
        }
    );
    let a2_token = a2_done.token.unwrap();
    assert_eq!(
        send_request(
            &mut host,
            session,
            ServiceRequest::ForgetJob { token: a2_token },
            201
        )
        .unwrap(),
        ServiceResponse::JobForgotten {
            job_id: a2_token.job()
        }
    );
}
