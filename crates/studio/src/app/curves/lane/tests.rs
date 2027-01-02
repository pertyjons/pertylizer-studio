use super::*;

fn knots(times: &[u64]) -> Vec<Knot> {
    times
        .iter()
        .map(|at| Knot {
            at: TickSpan::new(*at),
            value: UnitValue::MIN,
            curve: AutomationCurve::Linear,
        })
        .collect()
}

/// As in a pattern.
fn between(
    points: &[Knot],
    group: &Group,
    index: usize,
    at: TickSpan,
    step: TickSpan,
    end: TickSpan,
) -> TickSpan {
    super::between(points, group, index, at, &Snap { step, bars: None }, end)
}

#[test]
fn a_time_snaps_to_the_nearest_step() {
    let near = |step, at| {
        let step = TickSpan::new(step);
        Snap { step, bars: None }.nearest(at).as_u64()
    };
    assert_eq!([119., 121., -50.].map(|at| near(240, at)), [0, 240, 0]);
    assert_eq!(near(1, 121.4), 121);
    // Rows of a pattern do not start over at 3840.
    assert_eq!(near(300, 3900.), 3900);
}

#[test]
fn steps_start_over_in_each_bar() -> Result<(), Error> {
    let bars = SongBars::new(crate::app::arrangement::meter::parse("7/8")?, &[]);
    let bars = Some(&bars);
    let step = TickSpan::new(960);
    let snap = Snap { step, bars };
    // The last quarter of a bar is half as long.
    assert_eq!(
        [2880, 3359, 3360].map(|at| snap.back(at)),
        [2880, 2880, 3360]
    );
    assert_eq!([2880, 3360].map(|at| snap.on(at)), [3360, 4320]);
    assert_eq!(snap.nearest(3200.).as_u64(), 3360);
    Ok(())
}

#[test]
fn a_moved_point_stays_between_its_neighbours() {
    let points = knots(&[0, 480, 960]);
    let step = TickSpan::new(240);
    let end = TickSpan::new(3840);
    let to = |index, at| {
        between(
            &points,
            &[index].into(),
            index,
            TickSpan::new(at),
            step,
            end,
        )
        .as_u64()
    };
    assert_eq!(to(1, 720), 720);
    assert_eq!(to(1, 0), 240, "the first free step after the neighbour");
    assert_eq!(to(1, 2400), 720, "the last free step before the neighbour");
    assert_eq!(to(2, 9600), 3840, "no further than the end");
    // No step lies between the neighbours, so the point keeps its own time.
    let points = knots(&[0, 100, 200]);
    assert_eq!(
        between(&points, &[1].into(), 1, TickSpan::new(480), step, end).as_u64(),
        100
    );
}

#[test]
fn a_neighbour_in_the_way_does_not_turn_a_move_around() {
    let (step, end) = (TickSpan::new(240), TickSpan::new(3840));
    let to = |points: &[u64], at| {
        between(&knots(points), &[1].into(), 1, TickSpan::new(at), step, end).as_u64()
    };
    assert_eq!(to(&[0, 100, 960], 0), 100);
    assert_eq!(to(&[0, 300, 400], 480), 300);
    assert_eq!(to(&[0, 300, 960], 480), 480);
}

/// A shortened pattern keeps the points after its end.
#[test]
fn a_point_stays_inside_an_end_that_others_lie_after() {
    let (step, end) = (TickSpan::new(240), TickSpan::new(3840));
    let to = |points: &[u64], index, at| {
        between(
            &knots(points),
            &[index].into(),
            index,
            TickSpan::new(at),
            step,
            end,
        )
        .as_u64()
    };
    assert_eq!(to(&[0, 1920, 5760], 1, 4800), 3840);
    assert_eq!(to(&[0, 3840, 4800], 1, 4080), 3840);
    // Those after the end come back, but go no further out.
    assert_eq!(to(&[0, 3840, 5760], 2, 4800), 4800);
    assert_eq!(to(&[0, 5760], 1, 960), 960);
    assert_eq!(to(&[0, 5760], 1, 6000), 5760);
}

/// Several points stop where the first of them meets a point that stays.
#[test]
fn points_move_as_far_as_all_of_them_can() {
    let points = knots(&[0, 480, 960, 1920, 2880]);
    let (step, end) = (TickSpan::new(240), TickSpan::new(3840));
    let to = |group: &[usize], index, at| {
        let group = group.iter().copied().collect();
        between(&points, &group, index, TickSpan::new(at), step, end).as_u64()
    };
    assert_eq!(to(&[1, 2], 1, 1920), 1200, "the last of them stops");
    assert_eq!(to(&[1, 2], 2, 0), 720, "the first of them stops");
    // The point between them stays, and stops both.
    assert_eq!(to(&[1, 3], 1, 1920), 720);
    assert_eq!(
        to(&[3, 4], 3, 9600),
        2880,
        "the last of them reaches the end"
    );
    assert_eq!(
        to(&[0, 1, 2, 3, 4], 4, 0),
        2880,
        "nothing goes before the start"
    );
}

#[test]
fn moved_points_keep_the_shape_between_them() -> Result<(), Error> {
    let mut points = knots(&[0, 480, 960]);
    for (point, value) in points.iter_mut().zip([0.25_f32, 0.5, 0.75]) {
        point.value = UnitValue::try_from(value)?;
    }
    let group = Group::from([1, 2]);
    let read = |points: Vec<Knot>| -> Vec<_> {
        (points.iter())
            .map(|point| (point.at.as_u64(), shape::level(point)))
            .collect()
    };
    let to = |at, level, scale| -> Result<_, Error> {
        let at = TickSpan::new(at);
        Ok(read(shifted(&points, &group, 1, at, level, scale)?))
    };
    assert_eq!(
        to(720, None, Scale::Percent)?,
        [(0, 0.25), (720, 0.5), (1200, 0.75)]
    );
    // The higher one stops at the top, and the other with it.
    assert_eq!(
        to(480, Some(2.), Scale::Percent)?,
        [(0, 0.25), (480, 0.75), (960, 1.)]
    );
    assert_eq!(
        to(480, Some(-1.), Scale::Percent)?,
        [(0, 0.25), (480, 0.), (960, 0.25)]
    );
    Ok(())
}

#[test]
fn automation_drag_discards_excess_at_group_and_bend_limits() -> Result<(), Error> {
    let mut points = knots(&[0, 480, 960, 1920]);
    points[1].value = UnitValue::try_from(0.25)?;
    points[2].value = UnitValue::try_from(0.75)?;
    let group = Group::from([1, 2]);
    let (step, bars) = (TickSpan::new(240), None);
    let snap = &Snap { step, bars };
    let end = TickSpan::new(3840);
    let mut drag = Motion::new(&points, Handle::Knot(1), &group, snap, end);
    assert_eq!(drag.value(0., 200., 100., false, SLIP), 0.25);
    assert_eq!(drag.value(0., 190., 100., true, SLIP), 0.24);
    assert_eq!(drag.time(0., 200., 12., false, 0.), 720.);
    assert_eq!(drag.time(0., 180., 12., false, 0.), 480.);
    for (from, to) in [(0.25, 0.75), (0.75, 0.25)] {
        points[1].value = UnitValue::try_from(from)?;
        points[2].value = UnitValue::try_from(to)?;
        points[1].curve = AutomationCurve::Linear;
        points[1].curve = shape::bent(&points[1], &points[2], 0.2);
        let mut bend = Motion::new(&points, Handle::Bend(1), &group, snap, end);
        let high = bend.value(0., 200., 100., false, 0.);
        let back = bend.value(0., 190., 100., true, 0.);
        assert!((high - 0.3).abs() < 0.003);
        assert!((high - back - 0.01).abs() < 0.00001);
    }
    Ok(())
}

#[test]
fn shift_applies_to_each_move_before_the_drag_threshold() -> Result<(), Error> {
    let mut points = knots(&[0, 480, 960]);
    points[1].value = UnitValue::try_from(0.5)?;
    let (step, bars) = (TickSpan::new(1), None);
    let mut motion = Motion::new(
        &points,
        Handle::Knot(1),
        &Group::from([1]),
        &Snap { step, bars },
        TickSpan::new(960),
    );
    assert_eq!(motion.time(0., 2., 10., false, 0.), 0.);
    assert_eq!(motion.value(0., 2., 100., true, SLIP), 0.);
    assert_eq!(motion.time(0., 3., 10., true, 0.), 21.);
    assert_eq!(motion.value(0., 3., 100., false, SLIP), 0.012);
    assert_eq!(motion.time(0., 2., 10., true, 0.), 20.);
    Ok(())
}
