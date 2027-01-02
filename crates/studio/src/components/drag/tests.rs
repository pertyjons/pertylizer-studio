use super::*;

#[test]
fn reverse_immediately_at_either_limit_even_after_switching_precision() {
    let mut axis = DragAxis::new(0., 0.5);
    assert_eq!(axis.level(-500., 100., false), 1.);
    assert_eq!(axis.level(-500., 100., true), 1.);
    assert_eq!(axis.level(-490., 100., true), 0.99);
    assert_eq!(axis.level(-480., 100., false), 0.89);
    assert_eq!(axis.level(500., 100., false), 0.);
    assert_eq!(axis.level(499., 100., true), 0.001);
    assert_eq!(axis.level(498., 100., false), 0.011);
}

#[test]
fn resize_reverses_even_when_the_pointer_is_still_outside() {
    let mut edge = EdgeDrag::new(20., 24.);
    assert_eq!(edge.resize(-100., 100., false, (0., 100.)), 0.);
    assert_eq!(edge.resize(-90., 100., true, (0., 100.)), 1.);
}
