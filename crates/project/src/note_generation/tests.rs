use super::*;
#[test]
fn windows_validate_order_and_find_signed_half_open_boundaries() {
    let window =
        |start, end| GeneratorWindow::new(LocalNoteTick::new(start), LocalNoteTick::new(end));
    assert_eq!(window(5, 4), Err(GeneratorWindowError));
    assert_eq!(window(5, 5).unwrap().first_boundary(TickSpan::new(1)), None);
    assert_eq!(
        window(-19, 0).unwrap().first_boundary(TickSpan::new(10)),
        Some(LocalNoteTick::new(-10))
    );
    assert_eq!(
        window(-9, 0).unwrap().first_boundary(TickSpan::new(10)),
        None
    );
    assert_eq!(
        window(1, 10).unwrap().first_boundary(TickSpan::new(0)),
        None
    );
}
#[test]
fn a_next_boundary_beyond_the_signed_domain_is_absent_not_wrapped() {
    let window = GeneratorWindow::new(
        LocalNoteTick::new(i128::MAX - 1),
        LocalNoteTick::new(i128::MAX),
    )
    .unwrap();
    assert_eq!(window.first_boundary(TickSpan::new(4)), None);
    let window = GeneratorWindow::new(
        LocalNoteTick::new(i128::MIN),
        LocalNoteTick::new(i128::MIN + 1),
    )
    .unwrap();
    assert_eq!(
        window.first_boundary(TickSpan::new(4)),
        Some(LocalNoteTick::new(i128::MIN))
    );
}
