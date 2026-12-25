//! Pattern images.
use super::*;

#[test]
fn async_pattern_svg_jobs_work_in_readonly_mode_and_match_sync_digest() {
    let (service, pattern_id, instrument_id) = open_reference_service();
    let mut host =
        LocalServiceHost::try_new(service, jobs_enabled_limits(HeadlessCustodyMode::ReadOnly))
            .unwrap();
    let grants = ServiceGrants {
        routes: RouteGrants {
            render_offline: true,
            visualize: true,
            jobs: true,
            ..RouteGrants::NONE
        },
        effects: EffectGrants {
            render_svg: true,
            read_job_results: true,
            manage_jobs: true,
            ..EffectGrants::NONE
        },
    };
    let session = host.attach(grants).unwrap();
    let rev = host.owner().read().snapshot().revision();
    let frames = RenderFrameLimit::new(8_192).unwrap();

    // Baseline sync SVG digest for bit-exact parity.
    let ServiceResponse::PatternSvg(sync_svg) = send_request(
        &mut host,
        session,
        ServiceRequest::RenderPatternSvg {
            expected: rev.expected(),
            pattern: pattern_id,
            instrument: instrument_id,
            sample_rate: DeviceSampleRate::DVD_QUALITY,
            frames,
            view: PatternVizView::WaveformOverview,
        },
        1,
    )
    .unwrap() else {
        panic!("expected sync PatternSvg");
    };

    let views = [
        PatternVizView::WaveformOverview,
        PatternVizView::Spectrum,
        PatternVizView::LevelMeter,
        PatternVizView::Vectorscope,
        PatternVizView::Tuner,
    ];
    let mut submitted = Vec::new();
    for (idx, view) in views.into_iter().enumerate() {
        let ServiceResponse::JobSubmitted(receipt) = send_request(
            &mut host,
            session,
            ServiceRequest::SubmitPatternSvgJob {
                expected: rev.expected(),
                pattern: pattern_id,
                instrument: instrument_id,
                sample_rate: DeviceSampleRate::DVD_QUALITY,
                frames,
                view,
            },
            10 + idx as u64,
        )
        .unwrap() else {
            panic!("expected JobSubmitted");
        };
        submitted.push((view, receipt.job_id));
    }

    for (idx, (view, job_id)) in submitted.into_iter().enumerate() {
        let done = wait_for_job_joined(&mut host, session, job_id);
        assert_eq!(done.state, JobState::Succeeded, "{view:?}: {done:?}");
        let token = done.token.expect("terminal token");
        let ServiceResponse::JobResult(svg_report) = send_request(
            &mut host,
            session,
            ServiceRequest::GetJobResult { job_id },
            100 + idx as u64,
        )
        .unwrap() else {
            panic!("expected JobResult for SVG");
        };
        let Some(JobResultPayload::PatternSvg(artifact)) = svg_report.payload else {
            panic!("expected PatternSvg payload");
        };
        assert_eq!(artifact.view, view);
        assert_eq!(artifact.sample_rate, DeviceSampleRate::DVD_QUALITY);
        assert_eq!(artifact.requested_frames.as_u64(), frames.get() as u64);
        assert_eq!(artifact.pcm_digest, sync_svg.pcm_digest);
        assert!(artifact.svg.starts_with("<svg"));
        assert!(artifact.svg.trim_end().ends_with("</svg>"));
        if view == PatternVizView::WaveformOverview {
            assert_eq!(artifact.svg, sync_svg.svg);
        }
        assert_eq!(
            send_request(
                &mut host,
                session,
                ServiceRequest::ForgetJob { token },
                200 + idx as u64,
            )
            .unwrap(),
            ServiceResponse::JobForgotten {
                job_id: token.job(),
            }
        );
    }
}
