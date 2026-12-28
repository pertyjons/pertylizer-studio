//! How a strip looks: its heading at the top and its fader at the bottom.
use super::*;

pub(super) fn volume(binding: &Binding) -> Element {
    Fader::new(binding.parameter.clone())
        .width(72.into())
        .height(150.into())
        .travel(150.into())
        .show_value(true)
        .key("volume")
}

/// The heading stays at the top and the fader at the bottom of every channel.
pub(super) fn channel(
    heading: Vec<Element>,
    fader: Vec<Element>,
    selected: bool,
    key: &str,
) -> Element {
    let part = |items, key: &str| Column::new(items).align(Align::Center).gap(6).key(key);
    Container::new(
        Column::new([part(heading, "heading"), part(fader, "fader")])
            .align(Align::Center)
            .justify(pert_ui::Justify::SpaceBetween)
            .gap(6)
            .key("controls"),
    )
    .background_role(ColorRole::SurfaceContainer)
    .border_role(if selected {
        ColorRole::Primary
    } else {
        ColorRole::Outline
    })
    .padding(10)
    .key(key)
}

/// The strip of a track or a return. A return has no solo.
pub(super) fn strip(
    owner: &SongOwner,
    bank: &Rc<Mixer>,
    h: &Header,
    bound: &Strip,
    title_size: Size,
    selected: bool,
    meter: Element,
) -> Element {
    let id = h.id;
    channel(
        vec![
            Label::new(id.object().label())
                .style(TextStyle::Caption)
                .key("number"),
            Container::new(
                // A column bounds the label's width, so a long name ends in an ellipsis.
                Column::new([Label::new(h.name.clone())
                    .overflow(pert_ui::TextOverflow::Ellipsis)
                    .key("name")])
                .align(Align::Center)
                .key("title-row"),
            )
            .preferred_size(title_size)
            .key("title"),
            switches(owner, bank, h, ""),
            Knob::new(bound.pan.parameter.clone())
                .arc_origin(ArcOrigin::Default)
                .show_value(true)
                .key("pan"),
            Label::new("Pan").style(TextStyle::Caption).key("pan-title"),
        ],
        vec![
            meter,
            volume(&bound.volume),
            Label::new(if h.muted { "Muted" } else { "Volume" })
                .style(TextStyle::Caption)
                .key("volume-title"),
        ],
        selected,
        &id.key(),
    )
}

pub(super) fn switches(owner: &SongOwner, bank: &Rc<Mixer>, h: &Header, prefix: &str) -> Element {
    let id = h.id;
    let noun = id.noun();
    let mut buttons = Vec::new();
    for (key, letter, on, help) in [
        (
            "mute",
            "M",
            h.muted,
            if h.muted {
                format!("Unmute this {noun}")
            } else {
                format!("Mute this {noun}")
            },
        ),
        (
            "solo",
            "S",
            h.solo,
            if h.solo {
                "End solo and restore the other tracks' mutes".to_owned()
            } else {
                "Solo this track by muting the others".to_owned()
            },
        ),
    ] {
        let solo = match id {
            StripId::Track(track) if key == "solo" => Some(track),
            StripId::Return(_) if key == "solo" => continue,
            _ => None,
        };
        let (owner, bank) = (owner.clone(), bank.clone());
        buttons.push(
            pert_ui::InlineToggle::controlled(on, help, move |_, _| {
                let result = match solo {
                    Some(track) => bank.isolate(&owner, track),
                    None => mute(&owner, id),
                };
                bank.status
                    .set(result.err().map_or_else(String::new, |e| e.to_string()))
            })
            .glyph(letter)
            .key(format!("{prefix}{key}-{}", id.number())),
        );
    }
    Row::new(buttons).gap(4).key("switches")
}
