use super::*;

#[test]
fn corner_stays_inside_body() -> Result<(), GeometryError> {
    for (width, height, visible) in [(103., 90., false), (200., 47., false), (104., 48., true)] {
        let body = Rect::new(50., 30., width, height)?;
        let g = Geometry::layout(body, 16, 128, 12., 16, View::FIT)?;
        assert_eq!(
            g.corner_contains(Point::new(50. + width - 12., 30. + height - 12.)?),
            visible
        );
    }
    Ok(())
}
