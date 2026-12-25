use super::*;

#[test]
fn unselected_endpoint_overflow_refuses_instead_of_wrapping_or_filtering() {
    let scope = NoteIntervalScope::new(
        NoteOnsetSelection::new(LocalNoteTick::new(0), LocalNoteTick::new(1)).unwrap(),
        LocalNoteTick::new(1),
    )
    .unwrap();
    assert!(
        resolve_interval(LocalNoteTick::new(i128::MAX), Some(TickSpan::new(1)), scope).is_none()
    );
}
