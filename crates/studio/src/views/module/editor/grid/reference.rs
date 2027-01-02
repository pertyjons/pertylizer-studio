//! Chooses a Mod Grid's target or audio tap by name.
pub(crate) mod choices;
use super::*;
use choices::Row as Entry;
use pert_ui::{
    ColorRole, Constraints, Container, ReadSignal, Size, SizeLimits, StateOwner, TextOverflow,
    TextStyle, Tooltip,
};
use perty_project::{
    authoring::revision::ProjectSnapshot,
    document::{DetectorSource, Track},
    graph::NodeDefinition,
    mod_grid::{ModGridAudioTap, ModGridDefinition, ModGridTarget},
    native::{GranularSource, IrSource, WavetableSource},
};
use perty_render::owned_patch::{MixChannel, mod_grid_channels};

/// Widest button, so that a long name cannot stretch the card over its neighbours.
const WIDEST: f32 = 240.;
/// The characters that fit in it and in the Inspector.
const FITS: usize = 30;
/// Widest list of track names beside the Mixer button.
const NAMES: f32 = 180.;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TapKind {
    AudioTap,
    Granular,
    Convolver,
    Wavetable,
}

fn tap_kind(snapshot: &ProjectSnapshot, target: &Target) -> TapKind {
    match snapshot
        .document()
        .data()
        .dsp_nodes()
        .find(|node| node.id == target.node)
        .map(|node| &node.definition)
    {
        Some(NodeDefinition::GranularOsc(_)) => TapKind::Granular,
        Some(NodeDefinition::Convolver(_)) => TapKind::Convolver,
        Some(NodeDefinition::WavetableOscillator(_)) => TapKind::Wavetable,
        _ => TapKind::AudioTap,
    }
}

/// Custom sample-backed caption when a saved `GranularSource::Sample` or `IrSource::Sample`
/// carries a non-default region, root key, or normalization flag.
fn custom_sample_caption(snapshot: &ProjectSnapshot, kind: TapKind, token: &str) -> Option<String> {
    let sample_id = match kind {
        TapKind::Granular => match serde_json::from_str::<GranularSource>(token).ok()? {
            GranularSource::Sample { sample, .. } => sample,
            GranularSource::Waveform(_) => return None,
        },
        TapKind::Convolver => match serde_json::from_str::<IrSource>(token).ok()? {
            IrSource::Sample { sample, .. } => sample,
            IrSource::Generated(_) => return None,
        },
        TapKind::Wavetable => match serde_json::from_str::<WavetableSource>(token).ok()? {
            WavetableSource::Sample { sample, .. } => sample,
            WavetableSource::Bank(_) => return None,
        },
        TapKind::AudioTap => return None,
    };
    let sample = snapshot
        .document()
        .data()
        .sampling
        .samples()
        .iter()
        .find(|s| s.id() == sample_id)?;
    Some(sample.name().to_owned())
}

/// The button that names the current choice, and why it does not play.
fn picker(
    ui: &impl StateOwner,
    widget: Widget,
    token: &str,
    target: &Target,
) -> Result<Element, Error> {
    let snapshot = target.owner.borrow().core.snapshot();
    let kind = tap_kind(&snapshot, target);
    let current = canonical(widget, kind, token)?;
    let shown = entries_for(widget, &snapshot, kind, target, &current)?;
    let (caption, refusal) = match choices::find(&shown, &current) {
        Some((path, choice)) => (path, choice.refusal.clone()),
        None => match custom_sample_caption(&snapshot, kind, &current) {
            Some(name) => (name, None),
            None => (
                "Unlisted parameter".to_owned(),
                Some("points at something that Studio does not list".to_owned()),
            ),
        },
    };
    let help = match (widget, kind) {
        (Widget::Tap, TapKind::Granular) => format!("Granular sound source: {caption}"),
        (Widget::Tap, TapKind::Convolver) => format!("Impulse response source: {caption}"),
        (Widget::Tap, TapKind::Wavetable) => format!("Wavetable source: {caption}"),
        (Widget::Tap, TapKind::AudioTap) => format!("Where the module listens: {caption}"),
        (Widget::Detector, _) => format!("Sidechain detector source: {caption}"),
        _ => format!("What the module changes: {caption}"),
    };
    let open = ui.signal(false);
    let (state, base, at) = (open.clone(), token.to_owned(), target.clone());
    // A large project has thousands of rows, so they wait until the menu opens.
    let name = shortened(&caption);
    let menu = Dynamic::new(open.read_only(), move |ui, open| {
        let rows = if *open {
            entries(widget, &at, &current).map(|rows| items(ui, &rows, &current, &at, &base))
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
    if widget == Widget::Target {
        let aim: ModGridTarget = serde_json::from_str(token)?;
        let strips = strips(target, &aim)?;
        if !strips.is_empty() {
            let mut line: Vec<_> = mixer(ui, target, &strips)?.into_iter().collect();
            line.push(names(&strips)?);
            rows.push(Row::new(line).gap(2).align(Align::Center).key("tracks"));
        } else if matches!(aim, ModGridTarget::Relative(_)) && refusal.is_none() {
            rows.push(
                Label::new("No tracks chosen in Scope")
                    .style(TextStyle::Caption)
                    .color_role(ColorRole::Warning)
                    .key("tracks"),
            );
        }
    }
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

/// The Mixer strips that the target changes, by name.
fn strips(target: &Target, aim: &ModGridTarget) -> Result<Vec<(MixChannel, String)>, Error> {
    let snapshot = target.owner.borrow().core.snapshot();
    let channels = mod_grid_channels(&snapshot, grid(&snapshot, target)?, aim);
    let data = snapshot.document().data();
    let (tracks, returns) = (&data.tracks, &data.returns);
    Ok(channels
        .into_iter()
        .map(|channel| {
            let name = match channel {
                MixChannel::Master => "Master".to_owned(),
                MixChannel::Return(id) => (returns.iter().find(|bus| bus.id == id)).map_or_else(
                    || format!("Return {}", id.as_u64()),
                    |bus| bus.metadata.name.clone(),
                ),
                MixChannel::Track(id) => (tracks.iter().find(|track| track.id() == id))
                    .map_or_else(
                        || format!("Track {}", id.as_u64()),
                        |track| match track {
                            Track::Instrument(track) => track.metadata.name.clone(),
                            Track::Automation(track) => track.metadata.name.clone(),
                        },
                    ),
            };
            (channel, name)
        })
        .collect())
}

/// Opens the Mixer at the strip, or offers the strips when there are several.
fn mixer(
    ui: &impl StateOwner,
    target: &Target,
    strips: &[(MixChannel, String)],
) -> Result<Option<Element>, Error> {
    let Some(link) = &target.mixer else {
        return Ok(None);
    };
    Ok(match strips {
        [] => None,
        [(channel, name)] => {
            let (show, channel) = (link.show.clone(), *channel);
            let help = format!("Show {name} in the Mixer");
            let run = move |cx: &mut pert_ui::EventContext| show(cx, channel);
            Some(toolbar::action(
                "mixer",
                link.icon.clone(),
                help.clone(),
                help,
                true,
                run,
            ))
        }
        strips => {
            let items = strips.iter().map(|(channel, name)| {
                let (show, channel) = (link.show.clone(), *channel);
                let key = match channel {
                    MixChannel::Track(id) => format!("track-{}", id.as_u64()),
                    MixChannel::Return(id) => format!("return-{}", id.as_u64()),
                    MixChannel::Master => "master".to_owned(),
                };
                MenuItem::new(key, name, move |cx| show(cx, channel))
            });
            let menu = Menu::icon(
                ui,
                link.icon.clone(),
                "Show a track in the Mixer",
                items.collect(),
            )?;
            Some(menu.key("mixer"))
        }
    })
}

/// The strips' names, cut so that they fit beside the button.
fn names(strips: &[(MixChannel, String)]) -> Result<Element, Error> {
    let names: Vec<_> = strips.iter().map(|(_, name)| name.as_str()).collect();
    let text = names.join(", ");
    let label = Label::new(text.clone())
        .style(TextStyle::Caption)
        .color_role(ColorRole::Muted)
        .overflow(TextOverflow::Ellipsis)
        .key("track-names");
    let limits = SizeLimits::new(Size::ZERO, Constraints::new(Some(NAMES), None)?)?;
    let slot = Container::new(label).size_limits(limits).key("names");
    Ok(Tooltip::new(slot, format!("Heard in the Mixer as {text}")).key("names-help"))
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
fn canonical(widget: Widget, kind: TapKind, token: &str) -> Result<String, Error> {
    Ok(match (widget, kind) {
        (Widget::Tap, TapKind::Granular) => {
            serde_json::to_string(&serde_json::from_str::<GranularSource>(token)?)?
        }
        (Widget::Tap, TapKind::Convolver) => {
            serde_json::to_string(&serde_json::from_str::<IrSource>(token)?)?
        }
        (Widget::Tap, TapKind::Wavetable) => {
            serde_json::to_string(&serde_json::from_str::<WavetableSource>(token)?)?
        }
        (Widget::Tap, TapKind::AudioTap) => {
            serde_json::to_string(&serde_json::from_str::<ModGridAudioTap>(token)?)?
        }
        (Widget::Detector, _) => {
            serde_json::to_string(&serde_json::from_str::<DetectorSource>(token)?)?
        }
        _ => serde_json::to_string(&serde_json::from_str::<ModGridTarget>(token)?)?,
    })
}

fn entries_for(
    widget: Widget,
    snapshot: &ProjectSnapshot,
    kind: TapKind,
    target: &Target,
    current_token: &str,
) -> Result<Vec<Entry>, Error> {
    match (widget, kind) {
        (Widget::Tap, TapKind::Granular) => {
            choices::granular_sources(snapshot, serde_json::from_str(current_token).ok())
        }
        (Widget::Tap, TapKind::Convolver) => {
            choices::ir_sources(snapshot, serde_json::from_str(current_token).ok())
        }
        (Widget::Tap, TapKind::Wavetable) => choices::wavetable_sources(snapshot),
        (Widget::Tap, TapKind::AudioTap) => choices::taps(snapshot),
        (Widget::Detector, _) => choices::detectors(snapshot, target.node),
        _ => choices::targets(snapshot, grid(snapshot, target)?),
    }
}

fn entries(widget: Widget, target: &Target, current_token: &str) -> Result<Vec<Entry>, Error> {
    let snapshot = target.owner.borrow().core.snapshot();
    entries_for(
        widget,
        &snapshot,
        tap_kind(&snapshot, target),
        target,
        current_token,
    )
}

/// The grid that holds the module.
fn grid<'a>(
    snapshot: &'a ProjectSnapshot,
    target: &Target,
) -> Result<&'a ModGridDefinition, Error> {
    let grids = &snapshot.document().data().mod_grids;
    Ok(grids
        .iter()
        .find(|grid| grid.data().nodes.iter().any(|node| node.id == target.node))
        .ok_or("Module removed")?)
}
