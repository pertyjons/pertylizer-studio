use super::*;
#[test]
fn viewport_respects_pattern_and_voice_edges() -> Result<(), crate::document::Error> {
    let snapshot = crate::app::arrangement::lab()?.core.snapshot();
    let bar = Bar::grid(&snapshot, snapshot.document().data().patterns[0].id)?;
    let mut t = Tracker::default();
    t.rows.set(t.count(&bar));
    t.follow(t.tick(t.count(&bar) - 1));
    assert_eq!(t.top(&bar), 0);
    t.rows.set(4);
    t.follow(t.tick(t.count(&bar) - 1));
    assert_eq!(t.top(&bar), t.count(&bar) - 4);
    t.columns.set(4);
    t.folded.extend([0, 1]);
    assert_eq!(t.visible().count(), 5);
    t.voice = 4;
    t.reveal();
    assert_eq!(t.leftmost(), 0);
    assert_eq!(t.visible().nth(2), Some((2, GUTTER + 124., VOICE)));
    t.folded.clear();
    t.voice = t.max_voice();
    t.reveal();
    assert_eq!(t.leftmost() + 4, 256);
    t.width.set(100.);
    assert!(t.field_x(0, 3) < 100.);
    assert_eq!(t.field_x(0, 4), 100.);
    Ok(())
}
