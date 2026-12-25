use super::super::field;
#[test]
fn display_preserves_shortest_decimal_through_unit_changes() {
    for (kind, path, input, expected) in [
        ("lfo", "/depth", 0.29, "29"),
        ("lfo", "/phase", 1.0_f32.next_down(), "359.9999784"),
        ("lfo", "/sync_division", 0.015625, "1"),
        ("oscillator", "/level", f32::MAX, "3.4028235e40"),
    ] {
        assert_eq!(field(kind, path).unwrap().display_text(input), expected);
    }
}
