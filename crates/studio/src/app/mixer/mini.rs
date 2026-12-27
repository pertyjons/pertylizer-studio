//! Compact controls for Arrangement, using the same parameters as Mixer.
use super::*;

use pert_ui::{ToolEdge, ToolWindow};
use perty_project::identity::InstrumentId;

pub(in crate::app) const KEY: &str = "mini-mixer";
pub(in crate::app) const HEIGHT: f32 = 272.;

pub(in crate::app) fn window(
    session: &Session,
    visible: ReadSignal<bool>,
    reveal: Signal<Option<TrackId>>,
) -> Result<ToolWindow, RuntimeError> {
    let bank = session.mixer.clone();
    let nav = session.nav.clone();
    let projection = session.projection.clone();
    let owner = session.owner.clone();
    let levels = session.audition.meters();
    let state = ReadSignal::combine(
        (
            &visible,
            &bank.headers.read_only(),
            &nav.objects.strip()?,
            &nav.objects.master_selected()?,
            &nav.objects.revision(),
        ),
        |(open, headers, strip, master, revision)| {
            open.then(|| (headers.clone(), *strip, *master, *revision))
        },
    )?;
    let content = Dynamic::new(state, move |_, state| {
        let Some((headers, selected, master, _)) = state else {
            return Label::new("").key("closed");
        };
        let s = owner.borrow().core.snapshot();
        let strips = bank.strips.borrow();
        let mut row = Vec::new();
        for h in headers {
            let id = h.id;
            let Some(strip) = strips.get(&id) else {
                continue;
            };
            let mut actions = vec![channel::switches(&owner, &bank, h, "mini-")];
            if let StripId::Track(track_id) = id
                && let Ok(t) = track(&s, track_id)
                && let Some(instrument) = t.instrument
            {
                actions.push(patch(
                    &nav,
                    &projection,
                    &owner,
                    &bank.status,
                    track_id,
                    instrument,
                ));
            }
            let mut controls = vec![
                Row::new([
                    knob(&strip.volume, "Volume", "volume"),
                    knob(&strip.pan, "Pan", "pan"),
                    Column::new(actions)
                        .gap(4)
                        .align(Align::Center)
                        .key("actions"),
                ])
                .gap(8)
                .align(Align::Center)
                .key("balance"),
                meters::display(levels.clone(), id, h.unbound),
            ];
            match sends(&bank, &s, id) {
                Ok(items) => controls.extend(items),
                Err(e) => controls.push(Label::new(e.to_string()).key("error")),
            }
            let title = Label::new(h.name.clone())
                .overflow(pert_ui::TextOverflow::Ellipsis)
                .key("name");
            let body = card(
                title,
                controls,
                *selected == Some(id),
                &format!("mini-{}", id.key()),
            );
            let wrapper = panels::Selecting::mini(body, &nav.objects, &bank.status, id, &reveal);
            row.push(Element::new(
                format!("mini-select-{}", id.number()),
                wrapper,
            ));
        }
        let body = card(
            Label::new("Master").key("name"),
            vec![
                knob(&bank.master, "Gain", "volume"),
                meters::master_display(levels.clone()),
            ],
            *master,
            "mini-master",
        );
        row.push(Element::new(
            "mini-select-master",
            panels::Selecting::master(body, &nav.objects),
        ));
        Row::new(row)
            .gap(5)
            .align(Align::Stretch)
            .key("mini-strips")
    });
    let status = Label::new(session.mixer.status.read_only())
        .style(TextStyle::Caption)
        .overflow(pert_ui::TextOverflow::Wrap)
        .key("mini-status");
    let scroll = panels::scroll(content.key("mini-content"), "mini-scroll");
    let body = RegionLayout::new()
        .fixed()
        .center(scroll)
        .bottom(status)
        .key("mini-body");
    Ok(ToolWindow::new(KEY, "Mini Mixer", body)
        .edge(ToolEdge::Bottom)
        .icon(session.nav.icons.mixer.clone())
        .expanded(false)
        .extent(Length::new(HEIGHT)?))
}

fn card(title: Element, controls: Vec<Element>, selected: bool, key: &str) -> Element {
    Container::new(
        Column::new(std::iter::once(title).chain(controls).collect::<Vec<_>>())
            .align(Align::Center)
            .gap(3)
            .key("controls"),
    )
    .background_role(ColorRole::SurfaceContainer)
    .border_role(if selected {
        ColorRole::Primary
    } else {
        ColorRole::Outline
    })
    .padding(6)
    .key(key)
}

fn knob(binding: &Binding, name: &str, key: &str) -> Element {
    Column::new([
        Knob::new(binding.parameter.clone())
            .diameter(34.into())
            .show_value(true)
            .key(key),
        Label::new(name.to_owned())
            .style(TextStyle::Caption)
            .key("caption"),
    ])
    .align(Align::Center)
    .key(format!("{key}-group"))
}

fn sends(bank: &Rc<Mixer>, s: &ProjectSnapshot, id: StripId) -> Result<Vec<Element>, Error> {
    let mut items = Vec::new();
    let sends = id.sends(s)?;
    if sends.is_empty() {
        return Ok(items);
    }
    if let Some(reason) = id.shared_warning(s)? {
        items.push(
            Label::new(reason)
                .overflow(pert_ui::TextOverflow::Wrap)
                .key("shared-send"),
        );
        return Ok(items);
    }
    for send in sends {
        let bus = strips::bus(s.document().data(), send.target)?;
        let name = format!(
            "{} · {}{}",
            bus.metadata.name,
            if send.pre_fader { "Pre" } else { "Post" },
            if send.enabled { "" } else { " · Off" }
        );
        items.push(
            Row::new([
                bank.send_knob(id, send.target),
                Label::new(name)
                    .style(TextStyle::Caption)
                    .key("destination"),
            ])
            .gap(4)
            .key(format!("mini-send-{}", send.target.as_u64())),
        );
    }
    Ok(items)
}

fn patch(
    nav: &crate::app::workspace::Navigation,
    projection: &Rc<crate::app::patch::canvas::Palette>,
    owner: &SongOwner,
    status: &Signal<String>,
    track_id: TrackId,
    instrument: InstrumentId,
) -> Element {
    let projection = projection.clone();
    let (owner, status) = (owner.clone(), status.clone());
    let mut open = nav.open(Editor::Patch);
    let button = Button::new("Patch", move |cx| {
        let snapshot = owner.borrow().core.snapshot();
        if !track(&snapshot, track_id).is_ok_and(|t| t.instrument == Some(instrument)) {
            return status.set("Track or instrument binding changed".into());
        }
        if !projection.open_instrument(instrument)? {
            return status.set("This instrument is unavailable in Patch Editor".into());
        }
        status.set(String::new())?;
        open(cx)
    });
    toolbar::explained(
        "open-patch",
        button,
        "Open this track’s instrument in Patch Editor",
    )
}
