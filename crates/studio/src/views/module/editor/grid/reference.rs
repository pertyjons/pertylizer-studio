//! Chooses a Mod Grid's target or audio tap by name.
pub(crate) mod choices;
use super::*;
use choices::Row as Entry;
use pert_ui::{
    ColorRole, Constraints, Container, ReadSignal, Size, SizeLimits, StateOwner, TextStyle, Tooltip,
};
use perty_project::mod_grid::{ModGridAudioTap, ModGridTarget};

/// Widest button, so that a long name cannot stretch the card over its neighbours.
const WIDEST: f32 = 240.;
/// The characters that fit in it and in the Inspector.
const FITS: usize = 30;

/// The picker of one field. It follows the field and every edit that can rename or
/// silence what the field points at.
pub(super) fn element(
    widget: Widget,
    token: &Signal<String>,
    target: &Target,
) -> Result<Element, Error> {
    let revision = target.owner.borrow().revision.clone();
    let target = target.clone();
    let failed = |error: Error| Label::new(error.to_string()).key("error");
    Ok(match revision {
        Some(revision) => {
            let source = ReadSignal::combine((token, &revision), |(token, revision)| {
                (token.clone(), *revision)
            })?;
            Dynamic::new(source, move |ui, (token, _)| {
                picker(ui, widget, token, &target).unwrap_or_else(failed)
            })
            .key("reference")
        }
        None => Dynamic::new(token.read_only(), move |ui, token| {
            picker(ui, widget, token, &target).unwrap_or_else(failed)
        })
        .key("reference"),
    })
}

/// The button that names the current choice, and why it does not play.
fn picker(
    ui: &impl StateOwner,
    widget: Widget,
    token: &str,
    target: &Target,
) -> Result<Element, Error> {
    let current = canonical(widget, token)?;
    let shown = entries(widget, target)?;
    let (caption, refusal) = match choices::find(&shown, &current) {
        Some((path, choice)) => (path, choice.refusal.as_ref().map(ToString::to_string)),
        None => (
            "Unlisted parameter".to_owned(),
            Some("points at something that Studio does not list".to_owned()),
        ),
    };
    let help = if widget == Widget::Tap {
        format!("Where the module listens: {caption}")
    } else {
        format!("What the module changes: {caption}")
    };
    let open = ui.signal(false);
    let (state, base, at) = (open.clone(), token.to_owned(), target.clone());
    // A large project has thousands of rows, so they wait until the menu opens.
    let name = shortened(&caption);
    let menu = Dynamic::new(open.read_only(), move |ui, open| {
        let rows = if *open {
            entries(widget, &at).map(|rows| items(ui, &rows, &current, &at, &base))
        } else {
            Ok(vec![MenuItem::new("closed", "Loading", |_| Ok(()))])
        };
        rows.and_then(|rows| Ok(Menu::with_state(state.clone(), name.clone(), rows)?))
            .map_or_else(
                |error| Label::new(error.to_string()).key("error"),
                |menu| menu.key("menu"),
            )
    });
    let limits = SizeLimits::new(Size::ZERO, Constraints::new(Some(WIDEST), None)?)?;
    let choice = Container::new(menu.key("names")).size_limits(limits);
    let mut rows = vec![toolbar::explained("choice", choice, help)];
    if let Some(reason) = refusal {
        let text = Label::new("Does not play")
            .style(TextStyle::Caption)
            .color_role(ColorRole::Warning)
            .key("text");
        let reason = format!("This module {reason}.");
        rows.push(Tooltip::new(text, reason).key("refusal"));
    }
    Ok(Column::new(rows).gap(2).key("picker"))
}

/// The name on the button. The parameter at the end says most, so a long name loses
/// the kind of its owner first and then the end of the owner's name.
fn shortened(caption: &str) -> String {
    let length = caption.chars().count();
    let Some((owner, rest)) = caption.split_once(" → ").filter(|_| length > FITS) else {
        return caption.to_owned();
    };
    let owner = ["Track ", "Instrument ", "Return "]
        .iter()
        .find_map(|kind| owner.strip_prefix(kind))
        .unwrap_or(owner);
    let room = FITS.saturating_sub(rest.chars().count() + 3).max(4);
    if owner.chars().count() <= room {
        return format!("{owner} → {rest}");
    }
    let start: String = owner.chars().take(room - 1).collect();
    format!("{}… → {rest}", start.trim_end())
}

/// The rows of one menu level. Those that do not play come last, under their reason.
fn items(
    ui: &impl StateOwner,
    rows: &[Entry],
    current: &str,
    target: &Target,
    base: &str,
) -> Vec<MenuItem> {
    let mut playing = Vec::new();
    let mut silent: Vec<(String, Vec<MenuItem>)> = Vec::new();
    for row in rows {
        match row {
            Entry::Choice(choice) if choice.offered() => {
                let draft = Draft::new(target, base);
                let token = choice.token.clone();
                let chosen = token == current;
                let item = MenuItem::new(&choice.key, &choice.label, move |_| {
                    if chosen {
                        return Ok(());
                    }
                    draft.token(token.clone())
                })
                .selected_signal(ui.signal(chosen));
                let Some(refusal) = &choice.refusal else {
                    playing.push(item);
                    continue;
                };
                let reason = refusal.to_string();
                match silent.iter_mut().find(|(known, _)| *known == reason) {
                    Some((_, items)) => items.push(item),
                    None => silent.push((reason, vec![item])),
                }
            }
            Entry::Choice(_) => {}
            Entry::Group(group) => {
                let items = items(ui, &group.rows, current, target, base);
                if !items.is_empty() {
                    let label = if plays(&group.rows) {
                        group.label.clone()
                    } else {
                        format!("{} · does not play", group.label)
                    };
                    playing.push(MenuItem::submenu(&group.key, label, items));
                }
            }
        }
    }
    for (index, (reason, items)) in silent.into_iter().enumerate() {
        let heading = format!("Does not play: {reason}");
        playing.push(MenuItem::separator());
        playing.push(MenuItem::new(format!("reason-{index}"), heading, |_| Ok(())).disabled());
        playing.extend(items);
    }
    playing
}

fn plays(rows: &[Entry]) -> bool {
    rows.iter().any(|row| match row {
        Entry::Choice(choice) => choice.refusal.is_none(),
        Entry::Group(group) => plays(&group.rows),
    })
}

/// The token as `choices` writes it, whatever order the document's keys have.
fn canonical(widget: Widget, token: &str) -> Result<String, Error> {
    Ok(if widget == Widget::Tap {
        serde_json::to_string(&serde_json::from_str::<ModGridAudioTap>(token)?)?
    } else {
        serde_json::to_string(&serde_json::from_str::<ModGridTarget>(token)?)?
    })
}

fn entries(widget: Widget, target: &Target) -> Result<Vec<Entry>, Error> {
    let snapshot = target.owner.borrow().core.snapshot();
    if widget == Widget::Tap {
        return choices::taps(&snapshot);
    }
    let grids = &snapshot.document().data().mod_grids;
    let grid = grids
        .iter()
        .find(|grid| grid.data().nodes.iter().any(|node| node.id == target.node))
        .ok_or("Module removed")?;
    choices::targets(&snapshot, grid)
}
