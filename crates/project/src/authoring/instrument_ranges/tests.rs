use super::*;
use crate::authoring::parameter_domains;

#[test]
fn glide_travel_matches_the_registered_oscillator_field() {
    let field = parameter_domains::field("oscillator", "/glide_time").expect("glide field");
    let travel = [field.minimum, field.maximum].map(|end| end.map(|v| v as f64));
    assert_eq!(travel, [Some(GLIDE.minimum), Some(GLIDE.maximum)]);
}
