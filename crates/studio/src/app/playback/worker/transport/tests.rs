use super::*;

mod clock;
mod edits;
mod notifications;
mod play;
mod replacement;

#[test]
fn underrun_monitor_reports_budget_ratio_and_recovery() {
    let start = Instant::now();
    let period = Duration::from_millis(5);
    let mut monitor = UnderrunMonitor::new(start, period);

    // Before the sampling interval elapses, no report is emitted.
    monitor.record_render(Duration::from_millis(35));
    assert_eq!(
        monitor.poll(start + Duration::from_millis(100), FrameCount::new(4_800)),
        None
    );

    // At 250 ms with 2 blocks taking 70 ms total (7.0x budget) and 12_000 missing frames.
    monitor.record_render(Duration::from_millis(35));
    let report = monitor.poll(start + Duration::from_millis(250), FrameCount::new(12_000));
    assert_eq!(
        report,
        Some(UnderrunReport {
            missing: FrameCount::new(12_000),
            active: Some(ActiveUnderrun {
                missing_per_second: FrameCount::new(48_000),
                render_budget: Some(RenderBudgetTenths::new(70)),
            }),
        })
    );

    // Next window with a fast render (< 5% of budget) and new missing frames keeps 0.0x + rate.
    monitor.record_render(Duration::from_micros(100));
    let stall = monitor.poll(start + Duration::from_millis(500), FrameCount::new(13_200));
    assert_eq!(
        stall,
        Some(UnderrunReport {
            missing: FrameCount::new(13_200),
            active: Some(ActiveUnderrun {
                missing_per_second: FrameCount::new(4_800),
                render_budget: Some(RenderBudgetTenths::new(0)),
            }),
        })
    );

    // Next window with zero new missing frames emits a single recovery summary.
    let recovery = monitor.poll(start + Duration::from_millis(750), FrameCount::new(13_200));
    assert_eq!(
        recovery,
        Some(UnderrunReport {
            missing: FrameCount::new(13_200),
            active: None,
        })
    );

    // Subsequent clean windows emit nothing.
    assert_eq!(
        monitor.poll(start + Duration::from_millis(1000), FrameCount::new(13_200)),
        None
    );
}
