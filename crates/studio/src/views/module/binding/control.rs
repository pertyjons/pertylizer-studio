//! Builds the control bound to a field.
use super::*;

pub(in crate::views::module) fn dial_spec(
    label: &str,
    travel: &Travel,
    initial: f32,
    reset: f32,
) -> Result<ParameterSpec<f32>, Error> {
    let minimum = travel.minimum.min(initial).min(reset);
    // A progressive dial keeps its scale and holds a typed value beyond it,
    // so the field holds every finite value above its minimum.
    if travel.scale.is_some() {
        return Ok(ParameterSpec::new(label, minimum, f32::MAX, reset)?);
    }
    let maximum = travel.maximum.max(initial).max(reset);
    let mapping = match travel.curve {
        DialCurve::Logarithmic if minimum > 0. => ParameterMapping::Logarithmic,
        DialCurve::Quadratic => ParameterMapping::Power(pert_ui::PowerExponent::new(2.)?),
        _ => ParameterMapping::Linear,
    };
    Ok(ParameterSpec::new(label, minimum, maximum, reset)?.with_mapping(mapping)?)
}

/// A field's controls, ready to be shown on a card and in a tree.
#[derive(Clone)]
pub(in crate::views::module) enum Control {
    Dial(Bound<f32>),
    Step(Bound<i64>),
    Switch(Bound<bool>),
    Choice {
        choice: Bound<ChoiceId>,
        exact: Option<Bound<f32>>,
    },
    Reference(
        Signal<String>,
        perty_project::authoring::parameter_domains::grid::Exact,
    ),
}

pub(in crate::views::module) fn control(
    ui: &mut Runtime,
    target: &Target,
    field: &Field,
    live: &mut Live,
) -> Result<Control, Error> {
    let label = &field.label;
    let dial = |ui: &mut Runtime, suffix: &str, travel: &Travel, live: &mut Live| {
        let initial = f32::decode(&field.value)?;
        let spec = dial_spec(label, travel, initial, f32::decode(&field.reset)?)?;
        let preview = if suffix.is_empty() {
            let sink = target
                .owner
                .borrow()
                .patch_preview(target.node, &target.path);
            let convert: fn(&f32) -> song::LiveGesture = if sink
                .as_ref()
                .is_some_and(|(_, target)| target.cutoff_node().is_some())
            {
                |value| {
                    perty_core::units::Hertz::new(*value)
                        .ok()
                        .and_then(|hz| perty_project::values::Frequency::try_from(hz).ok())
                        .and_then(|freq| {
                            perty_render::owned_patch::jobs::ParameterValue::new(
                                freq.as_hertz().as_f32(),
                            )
                            .ok()
                        })
                        .map_or(song::LiveGesture::Invalid, song::LiveGesture::Preview)
                }
            } else {
                |value| {
                    perty_render::owned_patch::jobs::ParameterValue::new(*value)
                        .map_or(song::LiveGesture::Invalid, song::LiveGesture::Preview)
                }
            };
            Some(Preview { sink, convert })
        } else {
            None
        };
        bind_with_preview(ui, target, suffix, spec, initial, live, preview)
    };
    Ok(match &field.kind {
        Kind::Dial(travel) => Control::Dial(dial(ui, "", travel, live)?),
        Kind::Step { minimum, maximum } => {
            let initial = i64::decode(&field.value)?;
            let reset = i64::decode(&field.reset)?;
            let spec = ParameterSpec::stepped(
                label,
                (*minimum).min(initial).min(reset),
                (*maximum).max(initial).max(reset),
                reset,
            )?;
            Control::Step(bind(ui, target, "", spec, initial, live)?)
        }
        Kind::Switch => {
            let spec = ParameterSpec::boolean(label, bool::decode(&field.reset)?)?;
            let initial = bool::decode(&field.value)?;
            let preview = Some(Preview {
                sink: target
                    .owner
                    .borrow()
                    .patch_preview(target.node, &target.path),
                convert: |value: &bool| {
                    let gate = if *value { 1.0 } else { 0.0 };
                    perty_render::owned_patch::jobs::ParameterValue::new(gate)
                        .map_or(song::LiveGesture::Invalid, song::LiveGesture::Preview)
                },
            });
            Control::Switch(bind_with_preview(
                ui, target, "", spec, initial, live, preview,
            )?)
        }
        Kind::Choice {
            options,
            exact,
            groups,
        } => {
            let initial = ChoiceId::decode(&field.value)?;
            let reset = ChoiceId::decode(&field.reset)?;
            let mut items = Vec::new();
            for option in options {
                let item = ChoiceOption::new(ChoiceId::decode(&option.value)?, &option.label);
                let item = match option.help {
                    Some(help) => item.with_description(help),
                    None => item,
                };
                match groups.get(&option.value.to_string()) {
                    Some(group) => items.extend(ChoiceOptionGroup::new(group, [item])),
                    None => items.push(item),
                }
            }
            for value in [&initial, &reset] {
                if !items.iter().any(|item| item.id() == value) {
                    items.push(ChoiceOption::new(value.clone(), value.as_str()));
                }
            }
            let spec = ParameterSpec::choices(label, items, reset)?;
            Control::Choice {
                choice: bind(ui, target, "", spec, initial, live)?,
                exact: exact
                    .as_ref()
                    .map(|travel| dial(ui, ".exact", travel, live))
                    .transpose()?,
            }
        }
        Kind::Reference(kind) => {
            let token = ui.signal(field.value.to_string());
            let shown = token.clone();
            let sync: FieldSync = Rc::new(move |value| shown.set(value.to_string()));
            follow(target, sync, live);
            Control::Reference(token, *kind)
        }
    })
}
