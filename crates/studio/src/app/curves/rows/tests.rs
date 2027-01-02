use super::*;
use perty_project::{
    automation::AutomationCurve,
    sampling::UnitValue,
    timeline::{MixParameter, RelativeTarget},
};

type Checked<T = ()> = Result<T, Error>;
const STEP: TickSpan = TickSpan::new(240);

fn knot(at: u64, value: f32, curve: AutomationCurve) -> Checked<Knot> {
    Ok(Knot {
        at: TickSpan::new(at),
        value: UnitValue::try_from(value)?,
        curve,
    })
}

fn lane(scale: Scale, points: Vec<Knot>) -> Checked<RowLane> {
    let snapshot = crate::app::arrangement_lab()?.core.snapshot();
    let pattern = snapshot.document().data().patterns[0].id;
    let target = RelativeTarget::ThisTrackPerformanceMix(MixParameter::Pan);
    Ok(RowLane {
        id: AutomationLaneId::try_from(900)?,
        name: String::new(),
        short: String::new(),
        scale,
        owner: Owner::Pattern(pattern),
        lane: Lane {
            id: AutomationLaneId::try_from(900)?,
            target: Target::Pattern(target),
            points,
        },
        end: TickSpan::new(3840),
    })
}

fn at(rows: RangeInclusive<u64>) -> Rows {
    Rows {
        range: rows,
        step: STEP,
    }
}

/// The points that an edit leaves.
fn after(op: Option<Op>) -> Checked<Vec<(u64, f32, AutomationCurve)>> {
    use perty_project::authoring::operations::{AutomationEdit, AutomationLaneDraft};
    let Some(Op::Automation(AutomationEdit::Update {
        draft: AutomationLaneDraft::Pattern { points, .. },
        ..
    })) = op
    else {
        return Err("no edit".into());
    };
    let points = points.iter().map(|point| {
        let value = point.value.as_normalized().as_f32();
        (point.at.as_u64(), value, point.curve)
    });
    Ok(points.collect())
}

#[test]
fn rows_show_points_and_what_the_line_passes() -> Checked {
    use AutomationCurve::{Linear, Step};
    let points = vec![
        knot(240, 0., Linear)?,
        knot(1200, 1., Step)?,
        knot(1210, 0.5, Linear)?,
        knot(1500, 0.255, Linear)?,
    ];
    let lane = lane(Scale::Percent, points)?;
    let read: Vec<_> = (0..9).map(|row| lane.cell(row, STEP)).collect();
    let point = |text: &str, after| Cell::Point(text.to_owned(), TickSpan::new(after));
    let between = |text: &str| Cell::Between(text.to_owned());
    assert_eq!(
        read,
        [
            Cell::Blank,
            point("0", 0),
            between("25"),
            between("50"),
            between("75"),
            Cell::Points(2),
            point("25.5", 60),
            between("25.5"),
            between("25.5"),
        ]
    );
    // Wider rows gather more points.
    assert_eq!(lane.cell(1, TickSpan::new(960)), Cell::Points(3));
    Ok(())
}

#[test]
fn tracker_units_stay_in_the_heading_and_precision_stays_in_the_panel() -> Checked {
    let hz = Scale::Script(0., 10000., "Hz");
    let value = 0.38109214;
    let cutoff = lane(hz, vec![knot(0, value, AutomationCurve::Linear)?])?;
    assert_eq!(hz.tracker_heading("Cutoff".into()), "Cutoff (Hz)");
    assert_eq!(
        cutoff.cell(0, STEP),
        Cell::Point("3810.92".into(), TickSpan::new(0))
    );
    assert_eq!(cutoff.readout(120.).as_deref(), Some("3810.92"));
    assert_eq!(hz.number(value), "3810.9213Hz");
    assert_eq!(
        Scale::Percent.tracker_heading("Volume".into()),
        "Volume (%)"
    );
    assert_eq!(Scale::Pan.tracker_heading("Pan".into()), "Pan (%)");
    assert_eq!(Scale::Pan.tracker_value(0.499999), "0");
    assert_eq!(Scale::Mute.tracker_heading("Mute".into()), "Mute");
    Ok(())
}

#[test]
fn a_switch_turns_where_the_renderer_does() -> Checked {
    use AutomationCurve::Linear;
    let points = vec![knot(0, 0., Linear)?, knot(960, 1., Linear)?];
    let lane = lane(Scale::Mute, points)?;
    let read = [1, 2, 3].map(|row| lane.cell(row, STEP));
    assert_eq!(
        read,
        ["Heard", "Muted", "Muted"].map(|text| Cell::Between(text.to_owned()))
    );
    assert_eq!(after(lane.typed(&at(1..=1), "1")?)?[1].0, 240);
    for wrong in ["2", "0.5", ""] {
        assert!(lane.typed(&at(1..=1), wrong).is_err(), "{wrong}");
    }
    Ok(())
}

#[test]
fn a_typed_value_keeps_the_points_place_and_shape() -> Checked {
    use AutomationCurve::{Linear, SCurve, Step};
    let points = vec![knot(250, 0.5, SCurve)?, knot(960, 0.5, Step)?];
    let lane = lane(Scale::Pan, points)?;
    assert_eq!(
        after(lane.typed(&at(1..=1), "-50")?)?[0],
        (250, 0.25, SCurve)
    );
    // A new point stands on the row, and holds where the line held.
    assert_eq!(after(lane.typed(&at(2..=2), "100")?)?[1], (480, 1., Linear));
    assert_eq!(after(lane.typed(&at(6..=6), "0")?)?[2], (1440, 0.5, Step));
    // One value fills a range, and the same value again is no edit.
    let filled = after(lane.typed(&at(1..=4), "0")?)?;
    let times: Vec<_> = filled.iter().map(|point| point.0).collect();
    assert_eq!(times, [250, 480, 720, 960]);
    assert_eq!(lane.typed(&at(1..=1), "0")?, None);
    for wrong in ["101", "-100.1", "-", ".", "1.2.3", "NaN"] {
        assert!(lane.typed(&at(1..=1), wrong).is_err(), "{wrong}");
    }
    Ok(())
}

#[test]
fn a_row_with_several_points_is_not_changed() -> Checked {
    use AutomationCurve::Linear;
    let points = vec![
        knot(0, 0.5, Linear)?,
        knot(10, 0.6, Linear)?,
        knot(240, 0.995, Linear)?,
    ];
    let lane = lane(Scale::Percent, points)?;
    for rows in [at(0..=0), at(0..=1)] {
        assert!(lane.typed(&rows, "10").is_err());
        assert!(lane.step(&rows, true).is_err());
        assert!(lane.clear(&rows).is_err());
    }
    assert_eq!(after(lane.step(&at(1..=2), true)?)?[2].1, 1.);
    assert!(lane.step(&at(2..=2), true).is_err());
    assert_eq!(after(lane.clear(&at(1..=3))?)?.len(), 2);
    assert_eq!(lane.clear(&at(2..=3))?, None);
    Ok(())
}

#[test]
fn copied_rows_replace_what_they_cover() -> Checked {
    use AutomationCurve::{Linear, SCurve, Step};
    let points = vec![
        knot(10, 0.1, SCurve)?,
        knot(480, 0.2, Step)?,
        knot(490, 0.3, Linear)?,
        knot(960, 0.4, Linear)?,
        knot(1210, 0.5, Linear)?,
        knot(3840, 1., Linear)?,
    ];
    let lane = lane(Scale::Percent, points)?;
    let copied = lane.copy(&at(0..=2));
    let times = |op| -> Checked<Vec<u64>> { Ok(after(op)?.iter().map(|p| p.0).collect()) };
    let (op, count) = lane.paste(&copied, &at(3..=3), false)?;
    // Rows 3 to 5 lose their own points, also where the copied row is empty.
    assert_eq!(count, 3);
    assert_eq!(times(op)?, [10, 480, 490, 730, 1200, 1210, 3840]);
    let (op, count) = lane.paste(&copied, &at(3..=4), true)?;
    assert_eq!(count, 2);
    assert_eq!(times(op)?, [10, 480, 490, 730, 1210, 3840]);
    let one = lane.copy(&at(0..=0));
    let (op, count) = lane.paste(&one, &at(3..=5), true)?;
    assert_eq!(count, 3);
    assert_eq!(times(op)?, [10, 480, 490, 730, 970, 1210, 3840]);

    // Rows with points must fit, in length and at the end. Empty ones may go past it.
    let short = Rows {
        range: 0..=0,
        step: TickSpan::new(10),
    };
    assert!(lane.paste(&copied, &short, false).is_err());
    assert!(lane.paste(&copied, &at(14..=14), false).is_err());
    let (op, count) = lane.paste(&lane.copy(&at(0..=1)), &at(15..=15), false)?;
    assert_eq!((times(op)?.last(), count), (Some(&3840), 1));
    // A point after an empty row is not lost without a word.
    let apart = lane.copy(&at(4..=6));
    assert!(
        lane.paste(&lane.copy(&at(0..=2)), &at(15..=15), false)
            .is_err()
    );
    assert!(lane.paste(&apart, &at(15..=15), false).is_err());
    let switch = self::lane(Scale::Mute, vec![knot(0, 1., Step)?])?;
    assert!(switch.paste(&copied, &at(0..=0), false).is_err());
    assert!(
        lane.paste(&switch.copy(&at(0..=0)), &at(0..=0), false)
            .is_ok()
    );
    Ok(())
}

/// Points at the end of the pattern and later belong to the panel alone.
#[test]
fn a_short_last_row_stops_at_the_end() -> Checked {
    use AutomationCurve::Linear;
    let points = vec![
        knot(3700, 0.1, Linear)?,
        knot(3840, 0.2, Linear)?,
        knot(3900, 0.3, Linear)?,
    ];
    let lane = lane(Scale::Percent, points)?;
    let rows = |row| Rows {
        range: row..=row,
        step: TickSpan::new(1000),
    };
    let point = Cell::Point("10".into(), TickSpan::new(700));
    assert_eq!(lane.cell(3, TickSpan::new(1000)), point);
    let times = |op| -> Checked<Vec<u64>> { Ok(after(op)?.iter().map(|p| p.0).collect()) };
    assert_eq!(times(lane.clear(&rows(3))?)?, [3840, 3900]);
    let (op, _) = lane.paste(&lane.copy(&rows(0)), &rows(3), false)?;
    assert_eq!(times(op)?, [3840, 3900]);
    // The point would come after the end.
    let late = self::lane(Scale::Percent, vec![knot(840, 0.5, Linear)?])?;
    assert!(lane.paste(&late.copy(&rows(0)), &rows(3), false).is_err());
    Ok(())
}

#[test]
fn heads_tell_lanes_with_the_same_parameter_apart() {
    let names = [
        "Track → Volume",
        "Instrument → Volume",
        "Filter 1 → Cutoff",
        "Filter 12 · Lead → Cutoff",
        "Reverb → Pre-delay time",
    ]
    .map(str::to_owned);
    let read = names.each_ref().map(|name| short(name, &names));
    assert_eq!(
        read,
        [
            "T Volume",
            "I Volume",
            "F1 Cutoff",
            "F12L Cutoff",
            "Pre-delay…"
        ]
    );
}

#[test]
fn vertical_plot_keeps_off_row_points_and_the_pattern_end() -> Checked {
    use AutomationCurve::{Linear, Step};
    let lane = lane(
        Scale::Percent,
        vec![
            knot(120, 0., Linear)?,
            knot(600, 1., Step)?,
            knot(3840, 0.5, Linear)?,
        ],
    )?;
    assert_eq!(lane.readout(90.), None);
    assert_eq!(lane.readout(360.).as_deref(), Some("50"));
    assert_eq!(
        lane.handles(240., 3840., 400.).collect::<Vec<_>>(),
        [
            (Handle::Bend(0), 360., 0.5),
            (Handle::Knot(1), 600., 1.),
            (Handle::Knot(2), 3840., 0.5)
        ]
    );
    assert_eq!(lane.trace(240., 480.), [(240., 0.25), (480., 0.75)]);
    let preview = lane.preview(Handle::Knot(0), 0., STEP, 0.25)?;
    assert_eq!(after(lane.finish(&preview)?)?[0], (120, 0.25, Linear));
    let blocked = lane.preview(Handle::Knot(0), 1200., STEP, 0.)?;
    assert_eq!(after(lane.finish(&blocked)?)?[0].0, 480);
    assert!(
        lane.finish(&lane.preview(Handle::Knot(0), 0., STEP, 0.)?)?
            .is_none()
    );
    assert_eq!(after(lane.remove_point(2)?)?.len(), 2);
    Ok(())
}
