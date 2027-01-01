//! Render one bound field on a card, in a table or in the inspector.
use super::super::binding::Bound;
use super::*;
use crate::components::status::Message;
// A typed value can replace the parameter scale. Recompute the preferred
// arc and reset tick on the new scale, without rebuilding during previews.
fn dial(parameter: Parameter<f32>, travel: Option<field::Travel>) -> Element {
    let revision = match parameter.snapshot().map(|state| state.revision) {
        Ok(revision) => revision,
        Err(error) => return Label::new(error.to_string()).key("error"),
    };
    Dynamic::new(revision, move |_, _| {
        match dial_face(&parameter, travel.as_ref()) {
            Ok(knob) => knob.key("knob"),
            Err(error) => Label::new(error.to_string()).key("error"),
        }
    })
    .key("dial-scale")
}

fn dial_face(
    parameter: &Parameter<f32>,
    travel: Option<&field::Travel>,
) -> Result<Knob<f32>, Error> {
    let spec = parameter.spec()?;
    let mut knob = Knob::new(parameter.clone()).show_effective(true);
    if spec.minimum() < 0. && spec.maximum() > 0. && spec.default_value() == 0. {
        knob = knob.arc_origin(ArcOrigin::Default);
    }
    if let Some(travel) = travel
        && (spec.minimum() < travel.minimum || spec.maximum() > travel.maximum)
    {
        let start = spec.normalize(&travel.minimum)?;
        let end = spec.normalize(&travel.maximum)?;
        // Extreme typed values can compress both ends into the same pixel.
        if start < end {
            knob = knob.working_range(start, end)?;
        }
        knob = knob.markers([spec.normalize(&spec.default_value())?]);
    }
    Ok(knob)
}

impl Part {
    pub(super) fn bind(
        ui: &mut Runtime,
        owner: &Rc<RefCell<Song>>,
        node: perty_project::identity::NodeId,
        status: &Signal<Message>,
        field: Field,
        live: &mut Live,
    ) -> Result<Self, Error> {
        let target = Target {
            owner: owner.clone(),
            node,
            path: field.path.clone(),
            status: status.clone(),
            mixer: None,
        };
        let dialled = matches!(
            field.kind,
            field::Kind::Step { minimum, maximum } if maximum - minimum < DIALLED_VALUES
        );
        let travel = match &field.kind {
            field::Kind::Dial(travel) => Some(travel.clone()),
            _ => None,
        };
        let control = control(ui, &target, &field, live)?;
        let tooltip = |text: String| -> Result<TextSource, Error> {
            let readout = field.readout.clone();
            Ok(match &control {
                Control::Dial(bound) => bound
                    .parameter
                    .snapshot()
                    .map(move |s| {
                        let value = readout.exact(*s.preview_or_base());
                        format!("{text}\nValue: {}", readout.with_unit(&value))
                    })?
                    .into(),
                Control::Step(bound) => bound
                    .parameter
                    .snapshot()
                    .map(move |s| {
                        let value = readout.whole(*s.preview_or_base());
                        format!("{text}\nValue: {}", readout.with_unit(&value))
                    })?
                    .into(),
                _ => text.into(),
            })
        };
        let name = field.key().to_owned();
        let key = name.replace('/', "-");
        let help = tooltip(field.help)?;
        let hint = tooltip(field.hint)?;
        Ok(Self {
            travel,
            dialled,
            control,
            name,
            key,
            label: field.label,
            caption: field.caption,
            help,
            hint,
            readout: field.readout,
            target,
        })
    }

    fn number(&self, place: Place) -> Option<Element> {
        self.number_of(&self.control, place)
    }

    fn number_of(&self, control: &Control, place: Place) -> Option<Element> {
        let (target, readout) = (self.target.clone(), self.readout.clone());
        Some(match control {
            Control::Dial(bound)
            | Control::Choice {
                exact: Some(bound), ..
            } => NumberValue::new(bound.clone(), target, readout, &self.label, place).key("value"),
            Control::Step(bound) => {
                NumberValue::new(bound.clone(), target, readout, &self.label, place).key("value")
            }
            _ => return None,
        })
    }

    /// The control as one cell of a card.
    pub(in crate::views::module) fn cell(&self, links: Option<&Links>) -> Element {
        let routed = links.and_then(|links| links.routed.clone());
        let links = links.and_then(|links| links.of(&self.key));
        let anchor = match &self.control {
            Control::Dial(bound) => {
                let knob = match self.travel.as_ref().and_then(|travel| travel.scale) {
                    Some(scale) => {
                        Element::new("knob", ProgressiveKnob::new(bound.parameter.clone(), scale))
                    }
                    None => dial(bound.parameter.clone(), self.travel.clone()),
                };
                self.number(Place::Cell).map(|value| {
                    NumberCell::new(
                        &self.caption,
                        Some(knob),
                        value,
                        links.map(PortLinks::element),
                        marks(links),
                    )
                    .routed(routed.clone(), &self.key)
                    .key("cell")
                })
            }
            // A short count turns on a dial, a detent per value; a register,
            // mask or seed keeps the stepper, whose text takes any value.
            Control::Step(bound) if self.dialled => {
                let centered = bound.parameter.spec().is_ok_and(|spec| {
                    spec.minimum() < 0 && spec.maximum() > 0 && spec.default_value() == 0
                });
                let knob = Knob::new(bound.parameter.clone()).arc_origin(if centered {
                    ArcOrigin::Default
                } else {
                    ArcOrigin::Minimum
                });
                self.number(Place::Cell).map(|value| {
                    NumberCell::new(
                        &self.caption,
                        Some(knob.key("knob")),
                        value,
                        links.map(PortLinks::element),
                        marks(links),
                    )
                    .routed(routed.clone(), &self.key)
                    .key("cell")
                })
            }
            Control::Step(_) => self.number(Place::Stepper).map(|value| {
                NumberCell::new(
                    &self.caption,
                    None,
                    value,
                    links.map(PortLinks::element),
                    marks(links),
                )
                .routed(routed.clone(), &self.key)
                .key("cell")
            }),
            _ => None,
        };
        let anchor = anchor.unwrap_or_else(|| self.compact(&self.caption));
        Tooltip::new(anchor, self.hint.clone()).key(self.key.clone())
    }

    /// The control alone, for a table cell or a row that has its own caption.
    pub(in crate::views::module) fn compact(&self, caption: &str) -> Element {
        match &self.control {
            Control::Dial(_) | Control::Step(_) => self
                .number(Place::Row)
                .unwrap_or_else(|| Label::new(String::new()).key("value")),
            Control::Switch(bound) => {
                let toggle =
                    Toggle::for_parameter(bound.parameter.clone()).label(caption.to_owned());
                Tooltip::new(toggle.key("toggle"), self.help.clone()).key("toggle-help")
            }
            Control::Choice { choice, .. } => {
                Tooltip::new(select(&choice.parameter, caption), self.help.clone())
                    .key("choice-help")
            }
            Control::Reference(token, kind) => {
                editor::grid::row(*kind, &self.label, token, &self.target, false)
            }
        }
    }

    pub(super) fn outline(
        self: Rc<Self>,
        links: Option<Rc<Links>>,
        row_key: String,
    ) -> OutlineContent {
        OutlineContent::Control {
            status: self.target.status.clone(),
            label: self.label.clone(),
            build: Rc::new(move |style| self.row(links.as_deref(), &row_key, style)),
        }
    }

    fn decimal(&self, bound: &Bound<f32>) -> Element {
        let target = self.target.clone();
        let bound = bound.clone();
        match pert_ui::InlineDecimal::for_parameter(bound.parameter.clone())
            .step(self.readout.inspector_step())
            .and_then(|field| {
                field.on_range_request(move |_, value| {
                    // pert-ui reports the shortest decimal for the parameter's f32.
                    // Leaving the spec unchanged tells the editor to reject an
                    // unrepresentable draft and keep it visible for correction.
                    let Ok(native) = value.to_string().parse::<f32>() else {
                        return Ok(());
                    };
                    if native.is_finite() {
                        bound.request_range(&target, native)?;
                    }
                    Ok(())
                })
            }) {
            Ok(field) => field
                .format(self.readout.inspector_format())
                .unit(self.readout.unit.to_string())
                .key("value"),
            Err(error) => Label::new(error.to_string()).key("step-error"),
        }
    }

    fn property(&self) -> Element {
        match &self.control {
            Control::Dial(bound) => self.decimal(bound),
            Control::Step(bound) => {
                let target = self.target.clone();
                let bound = bound.clone();
                match pert_ui::InlineInteger::for_parameter(bound.parameter.clone())
                    .on_range_request(move |_, value| bound.request_range(&target, value))
                {
                    Ok(field) => field
                        .format(self.readout.inspector_whole())
                        .unit(self.readout.unit.to_string())
                        .key("value"),
                    Err(error) => Label::new(error.to_string()).key("range-error"),
                }
            }
            Control::Choice { choice, exact } => {
                let shown = choice.parameter.clone();
                let select = Dynamic::new(shown.snapshot(), move |cx, _| {
                    pert_ui::Select::for_parameter(cx, shown.clone()).key("selector")
                })
                .key("choice");
                match exact {
                    Some(bound) => Column::new([select, self.decimal(bound)])
                        .align(pert_ui::Align::Stretch)
                        .gap(4)
                        .key("options"),
                    None => select,
                }
            }
            Control::Switch(_) => self.compact(""),
            Control::Reference(token, kind) => {
                editor::grid::row(*kind, &self.label, token, &self.target, true)
            }
        }
    }

    fn row(&self, links: Option<&Links>, row_key: &str, style: RowStyle) -> Element {
        if style == RowStyle::Property {
            return Tooltip::new(self.property(), self.help.clone()).key(row_key);
        }
        let mut items = Vec::new();
        match &self.control {
            Control::Switch(_) => items.push(self.compact(&self.label)),
            Control::Choice { .. } => {
                items.push(self.compact(&self.label));
                items.extend(self.number(Place::Row));
            }
            _ => {
                items.push(Label::new(self.label.clone()).key("caption"));
                items.push(self.compact(""));
            }
        }
        if !self.readout.unit.is_empty() && items.iter().any(|item| item.key() == "value") {
            items.push(Label::new(self.readout.unit.to_string()).key("unit"));
        }
        if let Some(links) = links.and_then(|links| links.of(&self.key)) {
            items.push(links.element());
        }
        Tooltip::new(
            Row::new(items).gap(4).key(row_key).slot("row"),
            self.help.clone(),
        )
        .key("parameter")
    }
}

fn select(parameter: &Parameter<pert_ui::parameter::ChoiceId>, caption: &str) -> Element {
    let shown = parameter.clone();
    let caption = caption.to_owned();
    Dynamic::new(parameter.snapshot(), move |cx, _| {
        let select = pert_ui::InlineSelect::for_parameter(cx, shown.clone());
        if caption.is_empty() {
            select.key("selector")
        } else {
            select.label(caption.clone()).key("selector")
        }
    })
    .key("choice")
}

/// The most values a stepped field may have and still turn on a dial.
const DIALLED_VALUES: i64 = 128;

/// The source marks beside a modulated number.
fn marks(links: Option<&PortLinks>) -> Marks {
    links.map_or_else(Marks::default, |links| Marks {
        lfo: links.from_modulator,
        envelope: links.from_envelope,
    })
}

#[cfg(test)]
mod tests;
