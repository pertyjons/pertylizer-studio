use super::*;

#[test]
fn a_long_curve_is_reported_with_its_ends() -> Result<(), &'static str> {
    let mut scene = VizScene::new("Level");
    scene.push(VizPrimitive::Polyline {
        points: (0..1000)
            .map(|at| VizPoint::new(at as f32 / 999., 0.25))
            .collect(),
        role: VizRole::PrimaryTrace,
        stroke_width: 1.,
    });
    let details = details(&[&scene]);
    let Some(InspectValue::List(scenes)) = details.properties.get("scenes") else {
        return Err("scenes");
    };
    let [InspectValue::Object(scene)] = &scenes[..] else {
        return Err("one scene");
    };
    assert_eq!(scene["title"], InspectValue::Text("Level".into()));
    let InspectValue::List(curves) = &scene["curves"] else {
        return Err("curves");
    };
    let [InspectValue::Object(curve)] = &curves[..] else {
        return Err("one curve");
    };
    let InspectValue::List(points) = &curve["points"] else {
        return Err("points");
    };
    assert!(points.len() <= POINTS + 1);
    let point = |x| InspectValue::List(vec![number(x), number(0.25)]);
    assert_eq!(points.first(), Some(&point(0.)));
    assert_eq!(points.last(), Some(&point(1.)));
    Ok(())
}
