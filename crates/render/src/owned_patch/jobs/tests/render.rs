//! Rendering, cancellation and refusals.
use super::*;

#[test]
fn a_job_runs_on_an_offline_host_and_not_on_a_fixture() {
    let request = options(AudioJobKind::Render);
    let profile = request.host.prepare(request.shape).unwrap();
    assert_eq!(
        profile.capabilities().source(),
        perty_engine::profile::CapabilitySource::Offline
    );
}

#[test]
fn arrangement_preview_uses_the_captured_sampler_after_edits() {
    let mut service = service();
    let snapshot = service.read().snapshot().clone();
    silence(&mut service);
    let preview = ArrangementPreview::prepare(&snapshot, DeviceSampleRate::CD_QUALITY, || false)
        .unwrap()
        .unwrap();
    assert_eq!(
        preview.position(FrameCount::ZERO).unwrap(),
        SongTick::new(0)
    );
    assert!(
        preview
            .stereo()
            .iter()
            .flatten()
            .any(|sample| *sample != 0.)
    );
}

#[test]
fn actual_render_and_analysis_keep_captured_audio_after_later_edits() {
    let mut service = service();
    let snapshot = service.read().snapshot().clone();
    let mut jobs = registry();
    let render = admit(
        &mut jobs,
        &service,
        snapshot.revision().expected(),
        options(AudioJobKind::Render),
    )
    .unwrap();
    let analysis = admit(
        &mut jobs,
        &service,
        snapshot.revision().expected(),
        options(AudioJobKind::Analyze),
    )
    .unwrap();
    silence(&mut service);
    let edited = service.read().snapshot().clone();
    assert_ne!(snapshot.revision(), edited.revision());
    jobs.dispatch().unwrap();
    let first = finish(&mut jobs, render);
    assert_eq!(first.state, JobState::Succeeded, "{:?}", first.diagnostics);
    jobs.dispatch().unwrap();
    assert_eq!(finish(&mut jobs, analysis).state, JobState::Succeeded);
    let rendered = jobs.result(render).unwrap();
    let analyzed = jobs.result(analysis).unwrap();
    let result = audio(&rendered);
    let analysis_result = audio(&analyzed);
    assert_eq!(result.revision, snapshot.revision());
    assert_eq!(result.renderer, OfflineRenderer::NativeExact);
    assert_eq!(result.shape, options(AudioJobKind::Render).shape);
    assert_eq!(result.mix, MixPolicy::FloatHeadroom);
    assert!(
        result
            .qualifications
            .contains(&Disposition::UnqualifiedWholePerformance)
    );
    assert_eq!(result.qualifications, analysis_result.qualifications);
    let NativeJobOutput::Render(samples) = &result.output else {
        panic!()
    };
    assert_eq!(samples.len(), 8192 * 2);
    assert!(samples.iter().any(|sample| *sample != 0.0));
    let Placement::Pattern(first) = &snapshot.document().data().placements[0] else {
        panic!()
    };
    let direct_requests = [PlacementSourceRequest::new(
        first.id,
        PlacementPass::new(0),
        TransportPass::new(0),
        SongTick::new(1000),
    )];
    let original_program = compile(
        &snapshot,
        &direct_requests,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    assert_eq!(result.qualifications, original_program.dispositions());
    // The older independent scheduler helper explicitly removes its first
    // quantum. A job retains that actual startup silence in its full range.
    let startup = usize::try_from(perty_engine::time::QUANTUM_FRAMES).unwrap() * 2;
    assert!(samples[..startup].iter().all(|sample| *sample == 0.0));
    let reference = crate::tests::owned_patch_cases::render(&original_program, 8192);
    assert!(samples[startup..].iter().eq(reference.iter()));
    let expected_digest = Sha256::digest(
        samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    assert_eq!(
        result.digest,
        OutputDigest::from_sha256(expected_digest.into())
    );
    assert_eq!(result.digest, analysis_result.digest);
    assert_eq!(analysis_result.revision, snapshot.revision());
    let NativeJobOutput::Analysis { peak, rms } = analysis_result.output else {
        panic!()
    };
    assert!(peak.0 > 0.0 && rms.0 > 0.0 && rms.0 <= peak.0);
    let muted = compile(
        &edited,
        &selected_sources(&edited, &options(AudioJobKind::Render)).unwrap(),
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    assert!(
        crate::tests::owned_patch_cases::render(&muted, 8192)
            .iter()
            .all(|sample| *sample == 0.0)
    );
    assert_eq!(service.read().snapshot().revision(), edited.revision());
    assert_eq!(service.read().runtime().audible(), None);
    let render_token = rendered.observation.token.unwrap();
    let analysis_token = analyzed.observation.token.unwrap();
    drop(rendered);
    drop(analyzed);
    jobs.forget(render_token).unwrap();
    jobs.forget(analysis_token).unwrap();
    assert!(jobs.list().unwrap().is_empty());
}

#[test]
fn queued_native_render_cancels_without_output_and_stale_start_refuses() {
    let mut service = service();
    let expected = service.read().snapshot().revision().expected();
    let mut jobs = registry();
    let id = admit(&mut jobs, &service, expected, options(AudioJobKind::Render)).unwrap();
    silence(&mut service);
    assert!(matches!(
        admit(&mut jobs, &service, expected, options(AudioJobKind::Render)),
        Err(JobError::Revision)
    ));
    assert_eq!(jobs.cancel(id).unwrap(), CancelOutcome::Requested);
    let observation = finish(&mut jobs, id);
    assert_eq!(observation.state, JobState::Cancelled);
    assert!(jobs.result(id).unwrap().payload.is_none());
    jobs.forget(observation.token.unwrap()).unwrap();
}

#[test]
fn actual_running_render_keeps_its_capture_while_editing_and_cancels_without_pcm() {
    use crate::tests::history_owner_conformance::{collect, large_pcm, remove_sample_references};
    use perty_project::authoring::operations::AssetCollectionStatus;
    let (mut data, mut assets) = fixture();
    let pcm = large_pcm(&mut data, &mut assets);
    let mut service = service_from_candidate(data, assets);
    let original = service.read().snapshot().revision();
    let mut jobs = registry();
    let mut settings = options(AudioJobKind::Render);
    settings.probe = NativeJobProbe::PauseAfterFirstBlock;
    settings.limits.pcm = PreparedBytes::measured(1_000_000);
    let id = admit(&mut jobs, &service, original.expected(), settings).unwrap();
    // Declare release after the registry so unwinding releases the actual
    // worker before registry Drop joins it. This fence is outside DSP.
    let release = ReleaseRenderProbe;
    jobs.dispatch().unwrap();
    let (lock, changed) = &RENDER_PROBE;
    let state = lock.lock().unwrap();
    let (state, timeout) = changed
        .wait_timeout_while(state, Duration::from_secs(5), |state| !state.reached)
        .unwrap();
    assert!(!timeout.timed_out());
    drop(state);
    let running = jobs.status(id).unwrap();
    assert_eq!(running.state, JobState::Running);
    assert_eq!(running.progress.unwrap().completed, WorkCount::new(256));
    remove_sample_references(&mut service);
    collect(&mut service, pcm, AssetCollectionStatus::PinnedOrphan);
    let edited = service.read().snapshot().revision();
    assert_ne!(edited, original);
    let captured = jobs.captured(id).unwrap();
    let source = captured.input.as_ref();
    assert_eq!(source.revision(), original);
    assert!(
        source
            .document()
            .data()
            .patterns
            .iter()
            .any(|pattern| !pattern.notes.is_empty())
    );
    assert_eq!(jobs.cancel(id).unwrap(), CancelOutcome::Requested);
    drop(captured);
    drop(release);
    let observation = finish(&mut jobs, id);
    assert_eq!(observation.state, JobState::Cancelled);
    assert_eq!(observation.input, original);
    assert!(jobs.result(id).unwrap().payload.is_none());
    assert_eq!(service.read().snapshot().revision(), edited);
    collect(&mut service, pcm, AssetCollectionStatus::PinnedOrphan);
    jobs.forget(observation.token.unwrap()).unwrap();
    collect(&mut service, pcm, AssetCollectionStatus::Candidate);
}

#[test]
fn occupied_repeat_passes_match_explicit_requests_and_limit_refuses() {
    use perty_project::{authoring::AllocationAuthority, notes::TickSpan, timeline::LoopMode};
    let (mut data, assets) = fixture();
    let length = data.patterns[0].length.as_u64();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let Placement::Pattern(first) = &mut data.placements[0] else {
        panic!()
    };
    first.loop_mode = LoopMode::Repeat;
    first.length_override = Some(TickSpan::new(length * 2));
    let first_id = first.id;
    let mut second = first.clone();
    second.id = batch.allocate().unwrap();
    second.start = SongTick::new(length * 3);
    second.loop_mode = LoopMode::Clip;
    second.length_override = None;
    let second_id = second.id;
    data.placements.push(Placement::Pattern(second));
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = crate::tests::owned_patch_cases::capture(data, assets);
    let mut settings = options(AudioJobKind::Render);
    settings.source_stop = SongTick::new(length * 8);
    let expected = [
        PlacementSourceRequest::new(
            first_id,
            PlacementPass::new(0),
            TransportPass::new(0),
            settings.source_stop,
        ),
        PlacementSourceRequest::new(
            first_id,
            PlacementPass::new(1),
            TransportPass::new(0),
            settings.source_stop,
        ),
        PlacementSourceRequest::new(
            second_id,
            PlacementPass::new(0),
            TransportPass::new(0),
            settings.source_stop,
        ),
    ];
    assert_eq!(selected_sources(&snapshot, &settings).unwrap(), expected);
    settings.limits.passes = SourcePassCount::new(2);
    assert!(matches!(
        selected_sources(&snapshot, &settings),
        Err(JobError::Limit("offline placement passes"))
    ));
}

#[test]
fn invalid_start_options_create_no_job_and_real_compile_failure_keeps_stage() {
    let service = service();
    let expected = service.read().snapshot().revision().expected();
    let mut jobs = registry();
    let mut short = options(AudioJobKind::Render);
    short.source_stop = SongTick::new(1);
    assert!(
        matches!(admit(&mut jobs, &service, expected, short), Err(JobError::Preparation(reason)) if reason == "offline source stop does not cover requested render")
    );
    let mut no_passes = options(AudioJobKind::Render);
    no_passes.limits.passes = SourcePassCount::new(0);
    assert!(matches!(
        admit(&mut jobs, &service, expected, no_passes),
        Err(JobError::Limit("offline placement passes"))
    ));
    for requested in [4_000, 384_000] {
        let mut wrong_rate = options(AudioJobKind::Render);
        wrong_rate.shape = PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::new(requested).unwrap()).unwrap(),
            wrong_rate.shape.channels(),
            wrong_rate.shape.frames(),
        );
        // This profile would also refuse: the rate error must come first.
        wrong_rate.host.maximum_block_size = FrameCount::ZERO;
        let Err(JobError::Preparation(reason)) = admit(&mut jobs, &service, expected, wrong_rate)
        else {
            panic!()
        };
        assert!(reason.contains("LIMIT-0004"));
        assert!(reason.contains(&requested.to_string()) && reason.contains("8000..=192000"));
    }
    assert!(jobs.list().unwrap().is_empty());
    let mut mismatched_profile = options(AudioJobKind::Render);
    mismatched_profile.shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::new(48_000).unwrap()).unwrap(),
        mismatched_profile.shape.channels(),
        mismatched_profile.shape.frames(),
    );
    assert!(
        matches!(admit(&mut jobs, &service, expected, mismatched_profile), Err(JobError::Preparation(reason)) if reason.contains("compiler PCM profile mismatch"))
    );
    assert!(jobs.list().unwrap().is_empty());
    let mut too_small = options(AudioJobKind::Render);
    too_small.limits.graph_nodes = NodeCount::measured(1);
    let id = admit(&mut jobs, &service, expected, too_small).unwrap();
    jobs.dispatch().unwrap();
    let failure = finish(&mut jobs, id);
    assert_eq!(failure.state, JobState::Failed);
    assert_eq!(failure.diagnostics[0].stage, Some(JobStage::Preparation));
    assert!(jobs.result(id).unwrap().payload.is_none());
    jobs.forget(failure.token.unwrap()).unwrap();
    let mut no_qualifications = options(AudioJobKind::Render);
    no_qualifications.qualifications = ResultQualificationCount::new(0);
    let id = admit(&mut jobs, &service, expected, no_qualifications).unwrap();
    jobs.dispatch().unwrap();
    let failure = finish(&mut jobs, id);
    assert_eq!(failure.state, JobState::Failed);
    assert_eq!(
        failure.diagnostics[0].code,
        JobDiagnosticCode::ResourceLimit
    );
    assert!(jobs.result(id).unwrap().payload.is_none());
    jobs.forget(failure.token.unwrap()).unwrap();
}
