use super::*;

#[test]
fn old_releases_and_events_after_failure_go_back_to_audition() -> Result<(), crate::document::Error>
{
    let snapshot = crate::app::tracker_lab()?.core.snapshot();
    let data = snapshot.document().data();
    let id = data.patterns[0].id;
    let sequence = sequence::Sequence::new(
        crate::app::phrase::Bar::read(&snapshot, id)?,
        snapshot.revision(),
        None,
        Default::default(),
    );
    let p = Arc::new(Press {
        missing_at_press: FrameCount::ZERO,
        output: None,
        source: Source::Pattern(data.instruments[0].id, MidiNote::C4, sequence),
        keys: Default::default(),
        revision: snapshot.revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        load: Default::default(),
    });
    let target = Destination::default();
    let mut monitor = Monitor::default();
    let pedal = Message::Control(
        MidiChannel::new(1)?,
        CaptureSourceEvent::SustainPedal { pressed: true },
    );
    assert_eq!(monitor.deliver(&target, pedal)?, None);
    target.update(&p, &snapshot);
    let release = Message::Key(Midi1Input::from_bytes([0x80, 60, 0])?);
    assert_eq!(monitor.deliver(&target, release)?, None);
    let key = Message::Key(Midi1Input::from_bytes([0x90, 60, 80])?);
    assert!(monitor.deliver(&target, key)?.is_some());
    p.stop.store(true, Ordering::Release);
    assert_eq!(monitor.deliver(&target, key)?, None);
    Ok(())
}
