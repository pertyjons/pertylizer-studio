//! The list of routes on a Mod Matrix card.
use super::*;

/// What a route's fields hold, as its status reads them.
#[derive(Clone, PartialEq)]
pub(super) struct Route {
    pub(super) source: String,
    pub(super) destination: String,
    pub(super) enabled: bool,
    pub(super) amount: f32,
    pub(super) hosted: bool,
}

/// The card's list of routes, or none when a slot lacks a field.
pub(in crate::views::module) fn list(
    ui: &mut Runtime,
    parts: &[Part],
    choices: Rc<Choices>,
    matrix: &ModMatrixDefinition,
    commit: Commit,
    show: Option<ShowRoute>,
) -> Result<Option<Element>, Error> {
    let mut slots = Vec::new();
    for entry in matrix.slots() {
        // The register addresses a slot by its array index, which is its
        // position: a matrix holds every position once, in order.
        let Some(found) = Slot::find(parts, usize::from(entry.position.as_u8())) else {
            return Ok(None);
        };
        slots.push((entry.position, entry.script.is_some(), found));
    }
    let mut routes = Vec::new();
    // Whether every slot before this one holds a route.
    let mut filled: ReadSignal<bool> = ui.signal(true).read_only();
    for (position, hosted, slot) in &slots {
        let (position, hosted, index) = (*position, *hosted, position.as_u8());
        let (Some(source), Some(destination)) =
            (Slot::token(slot.source)?, Slot::token(slot.destination)?)
        else {
            return Ok(None);
        };
        let (Control::Dial(amount), Control::Switch(enabled)) =
            (&slot.amount.control, &slot.enabled.control)
        else {
            return Ok(None);
        };
        let used = ReadSignal::combine((&source, &destination), move |(source, destination)| {
            hosted || source != "null" || destination != "null"
        })?;
        let shown = ReadSignal::combine((&used, &filled), |(used, filled)| *used || *filled)?;
        filled = ReadSignal::combine((&filled, &used), |(filled, used)| *filled && *used)?;
        let amount_state = amount.parameter.snapshot().map(|state| state.base)?;
        let enabled_state = enabled.parameter.snapshot().map(|state| state.base)?;
        let route = ReadSignal::combine(
            (&source, &destination, &enabled_state, &amount_state),
            move |(source, destination, enabled, amount)| Route {
                source: source.clone(),
                destination: destination.clone(),
                enabled: *enabled,
                amount: *amount,
                hosted,
            },
        )?;
        let judged = choices.clone();
        let status = route.map(move |route| judged.status(route))?;
        let number = index + 1;
        let heading = used.map(move |used| {
            if *used {
                format!("Route {number}")
            } else {
                "New route".to_owned()
            }
        })?;
        let arrow = amount_state.map(|amount| if *amount < 0.0 { "↑" } else { "↓" }.to_owned())?;
        // A Script's route keeps its slot: only its own vocabulary removes it.
        let removable = used.map(move |used| *used && !hosted)?;
        let reveal = show.clone().map(|show| {
            let button = Button::icon(Icon::Visibility, "Show route", move |_| show(position))
                .frameless()
                .key("button");
            View::new(Tooltip::new(button, "Outline the route's modules").key("tip"))
                .visible_signal(used.clone())
                .key("show")
        });
        let clear = commit.clone();
        let paths: Vec<String> = [slot.source, slot.destination, slot.amount, slot.enabled]
            .iter()
            .map(|part| part.target.path.clone())
            .collect();
        let remove = Button::icon(Icon::Delete, "Remove route", move |_| {
            let fields = paths
                .iter()
                .zip(["null", "null", "0", "true"])
                .map(|(path, token)| (path.clone(), token.to_owned()))
                .collect();
            clear.send(fields, clear.revision())
        })
        .frameless();
        let header = Row::new([
            Row::new([
                Tooltip::new(
                    Label::new(heading).style(TextStyle::Caption).key("text"),
                    HELP,
                )
                .key("heading"),
                Dynamic::new(status, |_, status| {
                    let text = Label::new(status.text)
                        .style(TextStyle::Caption)
                        .color_role(status.role)
                        .key("text");
                    if status.detail.is_empty() {
                        text
                    } else {
                        Tooltip::new(text, status.detail).key("detail")
                    }
                })
                .key("status"),
            ])
            .gap(6)
            .key("title"),
            Row::new(
                reveal.into_iter().chain([View::new(
                    Tooltip::new(remove.key("button"), "Remove route").key("tip"),
                )
                .visible_signal(removable)
                .key("remove")]),
            )
            .gap(2)
            .key("actions"),
        ])
        .justify(pert_ui::Justify::SpaceBetween)
        .key("header");
        let amount_row = Row::new([
            Label::new(arrow).key("arrow"),
            slot.amount.cell(None),
            slot.enabled.compact("On"),
        ])
        .gap(8)
        .key("amount");
        let from = slot.source.compact("From");
        let to = slot.destination.compact("To");
        let content = Column::new([
            header,
            Container::new(from).key("source"),
            amount_row,
            Container::new(to).key("destination"),
        ])
        .gap(4)
        .align(pert_ui::Align::Stretch)
        .key("route");
        // The space between routes is inside each, so a hidden one takes none.
        routes.push(
            View::new(
                Container::new(Group::new(content).key("frame"))
                    .padding(3)
                    .key("space"),
            )
            .visible_signal(shown)
            .key(format!("route-{index}")),
        );
    }
    Ok(Some(
        Column::new(routes)
            .gap(0)
            .align(pert_ui::Align::Stretch)
            .key("route-list"),
    ))
}
