//! Numeric banks keep their native ordering. A preset is one history entry.
use super::*;
use crate::components::toolbar;
use perty_project::note_grid::{
    ArpMode, ChordPrefixCount, ChordSelection, ChromaticInterval, ScaleMask,
};

pub(super) fn scales(
    ui: &impl pert_ui::StateOwner,
    target: &Target,
    base: i64,
) -> Result<Element, Error> {
    let bits = ScaleMask::try_from(u16::try_from(base)?)?;
    let mut caption = "Custom scale";
    let mut items = Vec::new();
    for (name, mask) in [
        ("Major", 2741),
        ("Natural minor", 1453),
        ("Dorian", 1709),
        ("Major pentatonic", 661),
        ("Minor pentatonic", 1193),
        ("Chromatic", 4095),
        ("Pass through", 0),
    ] {
        let mask = ScaleMask::try_from(mask)?;
        if bits == mask {
            caption = name;
        }
        let at = target.clone();
        let token = serde_json::to_string(&mask)?;
        items.push(MenuItem::new(name, name, move |_| write(&at, &token)));
    }
    Ok(toolbar::explained(
        "scale-preset",
        Menu::new(ui, caption, items)?,
        "Choose the notes of the scale",
    ))
}

fn presets(
    ui: &impl pert_ui::StateOwner,
    widget: Widget,
    values: &[Value],
    target: &Target,
) -> Result<Element, Error> {
    let chord = widget == Widget::Intervals;
    let presets: &[(&str, &[i8])] = if chord {
        &[
            ("Major", &[0, 4, 7]),
            ("Minor", &[0, 3, 7]),
            ("Dominant 7", &[0, 4, 7, 10]),
            ("Major 7", &[0, 4, 7, 11]),
            ("Minor 7", &[0, 3, 7, 10]),
        ]
    } else {
        &[
            ("Major climb", &[0, 4, 7, 12]),
            ("Minor climb", &[0, 3, 7, 12]),
            ("Up and down", &[0, 4, 7, 12, 7, 4]),
            ("Octaves", &[0, 12, 0, -12]),
        ]
    };
    let mut items = Vec::new();
    for &(name, notes) in presets {
        let mut bank: Vec<_> = notes.iter().copied().map(ChromaticInterval::new).collect();
        let other = if chord {
            // Retain every inactive entry beyond the new prefix.
            for value in values.iter().skip(notes.len()) {
                bank.push(serde_json::from_value(value.clone())?);
            }
            let selection =
                ChordSelection::Prefix(ChordPrefixCount::new(u32::try_from(notes.len())?));
            ("/selection".into(), serde_json::to_string(&selection)?)
        } else {
            ("/mode".into(), serde_json::to_string(&ArpMode::Custom)?)
        };
        let fields = [(target.path.clone(), serde_json::to_string(&bank)?), other];
        let at = target.clone();
        items.push(MenuItem::new(name, name, move |_| {
            Commit::apply(&at, &fields, at.revision())
        }));
    }
    let (caption, help) = if chord {
        ("Chord preset", "Replace the offsets with those of a chord")
    } else {
        (
            "Custom pattern",
            "Replace the steps with a ready-made pattern",
        )
    };
    Ok(toolbar::explained(
        "preset",
        Menu::new(ui, caption, items)?,
        help,
    ))
}

pub(super) fn controls(
    ui: &impl pert_ui::StateOwner,
    widget: Widget,
    values: &[Value],
    target: &Target,
) -> Result<Vec<Element>, Error> {
    let mut rows = Vec::new();
    let limit = match widget {
        Widget::Steps => 64,
        Widget::Intervals => 8,
        _ => 16,
    };
    if widget != Widget::Steps {
        rows.push(presets(ui, widget, values, target)?);
        let offsets = std::rc::Rc::new(values.to_vec());
        for (row, chunk) in values.chunks(4).take(limit / 4).enumerate() {
            let mut cells = Vec::new();
            for (column, value) in chunk.iter().enumerate() {
                let index = row * 4 + column;
                let draft = Draft::new(target, &serde_json::to_string(values)?);
                let at = target.clone();
                let bank = offsets.clone();
                cells.push(
                    InlineText::controlled(value.to_string(), move |_, text| {
                        let Ok(interval) = text.trim().parse::<i8>() else {
                            return at.status.set("Enter an integer from -128 to 127.".into());
                        };
                        let mut next = bank.as_ref().clone();
                        next[index] = Value::from(interval);
                        draft.save(Value::Array(next))
                    })
                    .key(format!("offset-{index}")),
                );
            }
            rows.push(Row::new(cells).gap(2).key(format!("offsets-{row}")));
        }
    }
    let mut actions = vec![];
    if !values.is_empty() {
        let token = serde_json::to_string(&values[..values.len() - 1])?;
        let at = target.clone();
        actions.push(toolbar::explained(
            "remove-last",
            Button::new("−", move |_| write(&at, &token)),
            "Remove the last value",
        ));
    }
    let unit = if widget == Widget::Steps {
        "steps"
    } else {
        "offsets"
    };
    actions.push(Label::new(format!("{} {unit}", values.len())).key("caption"));
    if values.len() < limit {
        let mut longer = values.to_vec();
        longer.push(Value::from(0));
        let token = serde_json::to_string(&longer)?;
        let at = target.clone();
        actions.push(toolbar::explained(
            "append",
            Button::new("+", move |_| write(&at, &token)),
            "Add a value",
        ));
    }
    rows.push(Row::new(actions).gap(2).key("length"));
    Ok(rows)
}
