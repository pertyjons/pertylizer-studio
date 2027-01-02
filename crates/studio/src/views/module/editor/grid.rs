//! Compact editors for structured fields. The field binding remains the sole writer.
use super::{Commit, Control, Fields, Kind, Registered, Target};
use crate::components::toolbar;
use crate::document::Error;
use pert_ui::{Dynamic, InlineText, InlineToggle, Menu, MenuItem, TextArea, prelude::*};
use perty_project::{authoring::parameter_domains::grid::Exact, note_grid::ArpRate};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::module) enum Widget {
    Scale,
    Transpose,
    Intervals,
    Steps,
    Offsets,
    Rate,
    Source,
    Name,
    Target,
    Tap,
    Detector,
}
impl Widget {
    fn key(self) -> &'static str {
        match self {
            Self::Scale => "mask",
            Self::Transpose => "semitones",
            Self::Intervals => "intervals",
            Self::Steps => "steps",
            Self::Offsets => "custom",
            Self::Rate => "rate",
            Self::Source => "source",
            Self::Name => "name",
            Self::Target => "target",
            Self::Tap => "source",
            Self::Detector => "detector_source",
        }
    }

    fn exact(kind: Exact, key: &str) -> Option<Self> {
        match kind {
            Exact::Reference if key == Self::Target.key() => Some(Self::Target),
            Exact::Reference if key == Self::Tap.key() => Some(Self::Tap),
            Exact::Reference if key == Self::Detector.key() => Some(Self::Detector),
            Exact::Name => Some(Self::Name),
            Exact::Source => Some(Self::Source),
            Exact::Steps => Some(Self::Steps),
            Exact::Intervals => Some(Self::Intervals),
            Exact::Offsets => Some(Self::Offsets),
            Exact::Rate => Some(Self::Rate),
            _ => None,
        }
    }
}

pub(in crate::views::module) fn registered(
    fields: &[super::super::field::Field],
) -> Vec<Registered> {
    use super::super::field::Kind as FieldKind;
    use Widget::*;
    fields
        .iter()
        .filter_map(|field| match field.kind {
            FieldKind::Reference(kind) => Widget::exact(kind, field.key()),
            FieldKind::Step { .. } if field.key() == Scale.key() => Some(Scale),
            FieldKind::Step { .. } if field.key() == Transpose.key() => Some(Transpose),
            _ => None,
        })
        .map(|widget| Registered {
            kind: Kind::Grid(widget),
            anchor: widget.key(),
            hides: match widget {
                Scale => |k| k == Scale.key(),
                Transpose => |_| false,
                Intervals => |k| k == Intervals.key(),
                Steps => |k| k == Steps.key(),
                Offsets => |k| k == Offsets.key(),
                Rate => |k| k == Rate.key(),
                Source => |k| k == Source.key(),
                Name => |k| k == Name.key(),
                Target => |k| k == Target.key(),
                Tap => |k| k == Tap.key(),
                Detector => |k| k == Detector.key(),
            },
        })
        .collect()
}

mod entry;
pub(in crate::views::module) mod mod_script;
pub(crate) mod reference;
mod script;
mod sequence;
mod steps;
use entry::Draft;
pub(in crate::views::module) use entry::row;

fn write(target: &Target, token: &str) -> Result<(), RuntimeError> {
    Commit::apply(
        target,
        &[(target.path.clone(), token.to_owned())],
        target.revision(),
    )
}

pub(super) fn build(
    ui: &mut Runtime,
    widget: Widget,
    fields: &Fields<'_>,
    columns: usize,
    live: &mut super::Live,
) -> Result<Option<Element>, Error> {
    let Some((_, control, target)) = fields.0.iter().find(|(k, ..)| *k == widget.key()) else {
        return Ok(None);
    };
    let target = (*target).clone();
    let key = format!("{}-editor", widget.key());
    if let (Widget::Scale, Control::Step(mask)) = (widget, control) {
        return Ok(Some(
            Dynamic::new(mask.parameter.snapshot(), move |ui, state| {
                let bits = state.base;
                let menu = sequence::scales(ui, &target, bits)
                    .unwrap_or_else(|e| Label::new(e.to_string()).key("error"));
                let mut rows = vec![menu, Label::new("Semitones above root").key("caption")];
                for row in 0..3 {
                    let buttons = (0..4)
                        .map(|column| {
                            let index = row * 4 + column;
                            let flag = 1_i64 << index;
                            let target = target.clone();
                            InlineToggle::controlled(
                                bits & flag != 0,
                                format!("Semitone {index}"),
                                move |_, _| write(&target, &(bits ^ flag).to_string()),
                            )
                            .glyph(index.to_string())
                            .key(format!("tone-{index}"))
                        })
                        .collect::<Vec<_>>();
                    rows.push(Row::new(buttons).gap(2).key(format!("octave-{row}")));
                }
                Column::new(rows).gap(2).key("scale")
            })
            .key(key),
        ));
    }
    if let (Widget::Transpose, Control::Step(semitones)) = (widget, control) {
        return Ok(Some(
            Dynamic::new(semitones.parameter.snapshot(), move |_, state| {
                let min = i64::from(perty_project::note_grid::TransposeSemitones::MIN);
                let max = i64::from(perty_project::note_grid::TransposeSemitones::MAX);
                let current = state.base;
                let can_down = current - 12 >= min;
                let can_up = current + 12 <= max;
                let down_val = (current - 12).to_string();
                let up_val = (current + 12).to_string();
                let down = target.clone();
                let zero = target.clone();
                let up = target.clone();
                let down_btn = if can_down {
                    Button::new("-1 Oct", move |_| write(&down, &down_val)).key("octave-down")
                } else {
                    Button::new("-1 Oct", move |_| Ok(()))
                        .disabled()
                        .key("octave-down")
                };
                let up_btn = if can_up {
                    Button::new("+1 Oct", move |_| write(&up, &up_val)).key("octave-up")
                } else {
                    Button::new("+1 Oct", move |_| Ok(()))
                        .disabled()
                        .key("octave-up")
                };
                Row::new([
                    down_btn,
                    Button::new("0", move |_| write(&zero, "0")).key("octave-reset"),
                    up_btn,
                ])
                .gap(4)
                .key("octave-shortcuts")
            })
            .key(key),
        ));
    }
    let Control::Reference(token, _) = control else {
        return Ok(None);
    };
    if matches!(widget, Widget::Target | Widget::Tap | Widget::Detector) {
        let picker = reference::element(widget, token, &target)?;
        return Ok(Some(Row::new([picker]).key(key)));
    }
    let plot = if widget == Widget::Steps {
        Some(Commit::new(ui, &target, live)?)
    } else {
        None
    };
    Ok(Some(
        Dynamic::new(token.read_only(), move |ui, token| {
            let result = structured(ui, widget, token, target.clone()).and_then(|entry| {
                let Some(commit) = &plot else {
                    return Ok(entry);
                };
                steps::bank(token, commit.clone(), columns, entry)
            });
            result.unwrap_or_else(|e| Label::new(e.to_string()).key("error"))
        })
        .key(key),
    ))
}

fn structured(
    ui: &impl pert_ui::StateOwner,
    widget: Widget,
    token: &str,
    target: Target,
) -> Result<Element, Error> {
    let value: Value = serde_json::from_str(token)?;
    let draft = Draft::new(&target, token);

    match widget {
        Widget::Scale | Widget::Transpose | Widget::Target | Widget::Tap | Widget::Detector => {
            Err("Unexpected structured field".into())
        }
        Widget::Source => {
            script::editor(ui, value.as_str().ok_or("Expected note script")?, &target)
        }
        Widget::Name => {
            let name = value.as_str().ok_or("Expected macro name")?;
            Ok(InlineText::controlled(name.to_owned(), move |_, text| {
                draft.save(Value::String(text.to_owned()))
            })
            .key("macro-name"))
            .map(|entry| entry.with_label("Macro name"))
        }
        Widget::Rate => rate(ui, token, target, true),
        Widget::Intervals | Widget::Offsets | Widget::Steps => {
            let values = value.as_array().ok_or("Expected numeric sequence")?;
            let mut rows = sequence::controls(ui, widget, values, &target)?;
            let text = values
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            rows.push(
                InlineText::controlled(text, move |_, input| {
                    let token = format!("[{input}]");
                    // Each entry is one number, including when a pasted list is malformed.
                    if !serde_json::from_str::<Vec<Value>>(&token)
                        .is_ok_and(|v| v.iter().all(Value::is_number))
                    {
                        return target.status.set("Enter comma-separated numbers.".into());
                    }
                    draft.token(token)
                })
                .key("sequence"),
            );
            Ok(Column::new(rows).gap(2).key("bank"))
        }
    }
}

fn rate(
    ui: &impl pert_ui::StateOwner,
    token: &str,
    target: Target,
    expanded: bool,
) -> Result<Element, Error> {
    use ArpRate::*;
    let current: ArpRate = serde_json::from_str(token)?;
    let choices = [
        ("1/4", Quarter),
        ("1/4 dotted", QuarterDotted),
        ("1/4 triplet", QuarterTriplet),
        ("1/8", Eighth),
        ("1/8 dotted", EighthDotted),
        ("1/8 triplet", EighthTriplet),
        ("1/16", Sixteenth),
        ("1/16 dotted", SixteenthDotted),
        ("1/16 triplet", SixteenthTriplet),
        ("1/32", ThirtySecond),
        ("1/32 dotted", ThirtySecondDotted),
        ("1/32 triplet", ThirtySecondTriplet),
        (
            "Ticks",
            Ticks(perty_project::note_grid::ArpTicks::try_from(240)?),
        ),
        (
            "mHz",
            MilliHertz(perty_project::note_grid::ArpMilliHertz::try_from(1000)?),
        ),
    ];
    let mut items = Vec::new();
    let mut caption = "Rate".to_owned();
    for (label, choice) in choices {
        let draft = Draft::new(&target, token);
        let same = std::mem::discriminant(&current) == std::mem::discriminant(&choice);
        if same {
            caption = format!("Rate · {label}");
        }
        let encoded = serde_json::to_string(if same { &current } else { &choice })?;
        items.push(MenuItem::new(label, label, move |_| {
            draft.token(encoded.clone())
        }));
    }
    let mut rows = vec![toolbar::explained(
        "division",
        Menu::new(ui, caption, items)?,
        "How often the module steps",
    )];
    if let Value::Object(object) = serde_json::to_value(current)?
        && let Some((key, value)) = object.into_iter().next()
    {
        let draft = Draft::new(&target, token);

        rows.push(
            InlineText::controlled(value.to_string(), move |_, input| {
                let Ok(number) = input.trim().parse::<u64>() else {
                    return target.status.set("Enter an unsigned integer.".into());
                };
                draft.save(serde_json::json!({(key.clone()):number}))
            })
            .key("exact"),
        );
    }
    Ok(if expanded {
        Column::new(rows).key("rate-controls")
    } else {
        Row::new(rows).gap(4).key("rate-row")
    })
}
