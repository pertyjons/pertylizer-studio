use super::*;
use pert_ui::{
    Viewport,
    parameter::{ParameterId, ParameterSpec},
    testing::Driver,
};

#[test]
fn extended_dial_adds_a_reset_tick_and_only_a_resolvable_arc() -> Result<(), Error> {
    fn commands(min: f32, guided: bool) -> Result<usize, Error> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(60., 60., 1.)?)?;
        let spec = ParameterSpec::new("Cutoff", min, 20000., 1000.)?;
        let (parameter, _host) = ui.parameter(ParameterId::new(1, 1, "cutoff")?, spec)?;
        let travel = field::Travel {
            minimum: 20.,
            maximum: 20000.,
            curve: perty_project::authoring::parameter_domains::DialCurve::Linear,
            scale: None,
        };
        let knob = dial_face(&parameter, guided.then_some(&travel))?;
        ui.mount_tree(knob.key("knob"))?;
        Driver::new(&mut ui).settle()?;
        Ok(ui.paint()?.commands().len())
    }
    // Compare with the same dial and mapping without guides. Each adds
    // one stroke. A very broad linear scale maps both limits to 1.
    for (min, strokes) in [(20., 0), (10., 2), (-f32::MAX, 1)] {
        assert_eq!(commands(min, true)?, commands(min, false)? + strokes);
    }
    Ok(())
}
