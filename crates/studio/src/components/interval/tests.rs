use super::*;

#[test]
fn zoom_preserves_anchor_and_resizing_keeps_hit_testing_aligned() -> Result<(), GeometryError> {
    let grid = IntervalGrid::default();
    let body = Rect::new(44., 22., 640., 260.)?;
    grid.arrange(Some(body), 16, 13, 8.)?;
    let initial = grid.get().unwrap();
    let at = Point::new(initial.x(6.5), initial.y(7u32))?;
    grid.show(initial.zoom(at, 3.)?)?;
    let zoomed = grid.get().unwrap();
    assert!((zoomed.x(6.5) - at.x()).abs() < 0.001);
    assert_eq!(zoomed.cell(at), Some((6, 7)));
    grid.arrange(Some(Rect::new(44., 22., 384., 156.)?), 16, 13, 8.)?;
    let resized = grid.get().unwrap();
    assert_eq!(
        resized.cell(Point::new(resized.x(7.), resized.y(8u32))?),
        Some((7, 8))
    );
    assert_eq!(resized.cell(Point::new(43., 80.)?), None);
    assert_eq!(resized.cell(Point::new(200., 21.)?), None);
    assert_eq!(resized.cell(Point::new(428., 80.)?), None);
    Ok(())
}

#[test]
fn hit_testing_stays_inside_the_fractional_window() -> Result<(), GeometryError> {
    let grid = IntervalGrid::default();
    let body = Rect::new(68., HEADER, 600.25, 180.)?;
    grid.sheet(Some(body), 65_536, 13, 5., 16)?;
    for first in [0., 123.75, 65400.125] {
        grid.show(View {
            first,
            scale: 2.,
            down: 0.,
        })?;
        let g = grid.get().unwrap();
        let right = body.x() + body.width();
        for x in [body.x(), right - 0.1, right.next_down(), right] {
            let point = Point::new(x, HEADER + 1.)?;
            let expected = g
                .visible_columns()
                .find(|c| body.contains(point) && x < g.x(f64::from(*c + 1)));
            assert_eq!(g.cell(point).map(|(c, _)| c), expected);
        }
    }
    Ok(())
}

#[test]
fn compact_tracks_scroll_only_as_far_as_the_last_row() -> Result<(), GeometryError> {
    let grid = IntervalGrid::default();
    grid.arrange(Some(Rect::new(145., 24., 400., 72.)?), 4, 4, 36.)?;
    let at = Point::new(146., 24.)?;
    let first = grid.get().unwrap();
    assert_eq!(first.cell(at), Some((0, 0)));
    grid.show(first.pan(-500., -500.)?)?;
    let last = grid.get().unwrap();
    assert_eq!(last.cell(at), Some((0, 2)));
    assert_eq!(last.cell(Point::new(544., 95.)?), Some((3, 3)));
    assert_eq!(last.cell(Point::new(544., 96.)?), None);
    Ok(())
}

#[test]
fn follow_scrolls_between_columns_and_returns_on_loop() -> Result<(), GeometryError> {
    let grid = IntervalGrid::default();
    let body = Rect::new(44., HEADER, 400., 100.)?;
    grid.sheet(Some(body), 64, 20, 10., 8)?;
    grid.show(View {
        first: 0.,
        scale: 2.,
        down: 30.,
    })?;
    for (anchor, offset) in [(FollowAnchor::Song, 2.8), (FollowAnchor::Pattern, 2.)] {
        for (column, expected) in [
            (0., 0.),
            (offset, 0.),
            (offset + 0.125, 0.125),
            (offset + 0.25, 0.25),
            (43.5, 43.5 - offset),
            (63.9, 60.),
            (0.25, 0.),
        ] {
            grid.follow(column, anchor)?;
            let g = grid.get().unwrap();
            assert!((g.window().0 - expected).abs() < 1e-10);
            assert_eq!(g.window().1, 4.);
            assert_eq!(g.view.down, 30.);
            assert_eq!(
                g.cell(Point::new(g.x(column), body.y() + 1.)?),
                Some((column.floor() as u32, 3))
            );
        }
    }
    Ok(())
}

#[test]
fn follow_respects_fit_and_manual_reveal_still_pages() -> Result<(), GeometryError> {
    let grid = IntervalGrid::default();
    let body = Rect::new(44., HEADER, 480., 130.)?;
    grid.arrange(Some(body), 16, 13, 8.)?;
    let fitted = grid.get();
    grid.follow(15., FollowAnchor::Pattern)?;
    assert_eq!(grid.get(), fitted);
    grid.sheet(Some(body), 64, 13, 8., 16)?;
    grid.follow(15., FollowAnchor::Pattern)?;
    grid.reveal(20.)?;
    assert_eq!(grid.get().unwrap().window(), (7., 16.));
    grid.reveal(34.)?;
    assert_eq!(grid.get().unwrap().window(), (32., 16.));
    Ok(())
}
