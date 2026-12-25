//! Instrument-track mixes, upstream of the project master and WAV export.
mod binding;
mod panels;
use super::{Session, SongOwner, preview::Workspace, workspace::Editor};
use crate::components::{status, toolbar};
use crate::document::{Error, app_error};
use binding::{Binding, Field};
use pert_ui::{
    Align, Capacity, ColorRole, Dynamic, Mailbox, RegionLayout, ScrollArea, ScrollAxes, TextStyle,
    prelude::*,
};
use pert_ui_extras::{ArcOrigin, Fader, Knob};
use perty_project::{
    authoring::{
        operations::{AtomicEdit, ProjectOperation as Op, TrackEdit},
        revision::ProjectSnapshot,
    },
    document::{InstrumentTrack, Track},
    identity::TrackId,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

fn tracks(s: &ProjectSnapshot) -> impl Iterator<Item = &InstrumentTrack> {
    s.document().data().tracks.iter().filter_map(|t| match t {
        Track::Instrument(i) => Some(i),
        Track::Automation(_) => None,
    })
}
fn track(s: &ProjectSnapshot, id: TrackId) -> Result<&InstrumentTrack, Error> {
    tracks(s)
        .find(|t| t.id == id)
        .ok_or_else(|| "Track removed".into())
}

struct Strip {
    volume: Binding,
    pan: Binding,
}

type Mutes = BTreeMap<TrackId, bool>;
#[derive(Clone)]
struct Solo {
    active: TrackId,
    original: Mutes,
}

#[derive(PartialEq, Clone)]
struct Header {
    id: TrackId,
    name: String,
    muted: bool,
    solo: bool,
}

pub(super) struct Mixer {
    master: Binding,
    strips: RefCell<BTreeMap<TrackId, Strip>>,
    headers: Signal<Vec<Header>>,
    status: Signal<String>,
    solo: RefCell<Option<Solo>>,
    refresh: Mailbox<()>,
    queued: Rc<Cell<bool>>,
}

impl Mixer {
    pub fn new(ui: &mut Runtime, owner: &SongOwner) -> Result<Rc<Self>, Error> {
        let snapshot = owner.borrow().core.snapshot();
        let status = ui.signal(String::new());
        let master = Binding::new(
            ui,
            owner,
            Field::Master(
                snapshot.document().data().master.id,
                snapshot.document().data().master.volume,
            ),
            &status,
        )?;
        let queued = Rc::new(Cell::new(false));
        let target = Rc::new(std::cell::OnceCell::<std::rc::Weak<Self>>::new());
        let refresh = {
            let (owner, target, queued) = (owner.clone(), target.clone(), queued.clone());
            ui.mailbox(Capacity::new(1)?, move |ui, ()| {
                queued.set(false);
                if let Some(bank) = target.get().and_then(std::rc::Weak::upgrade) {
                    bank.rebuild(ui, &owner).map_err(app_error)?;
                }
                Ok(())
            })?
        };
        let bank = Rc::new(Self {
            master,
            strips: RefCell::default(),
            headers: ui.signal(Vec::new()),
            status,
            solo: RefCell::default(),
            refresh,
            queued,
        });
        target
            .set(Rc::downgrade(&bank))
            .map_err(|_| "Mixer already mounted")?;
        bank.rebuild(ui, owner)?;
        Ok(bank)
    }

    fn rebuild(&self, ui: &mut Runtime, owner: &SongOwner) -> Result<(), Error> {
        let snapshot = owner.borrow().core.snapshot();
        let mut strips = self.strips.borrow_mut();
        let ids = tracks(&snapshot)
            .map(|t| t.id)
            .collect::<std::collections::BTreeSet<_>>();
        strips.retain(|id, _| ids.contains(id));
        for t in tracks(&snapshot) {
            let id = t.id;
            if let std::collections::btree_map::Entry::Vacant(slot) = strips.entry(id) {
                slot.insert(Strip {
                    volume: Binding::new(ui, owner, Field::Volume(id, t.mix.volume), &self.status)?,
                    pan: Binding::new(ui, owner, Field::Pan(id, t.mix.pan), &self.status)?,
                });
            }
        }
        drop(strips);
        self.follow(&snapshot)?;
        Ok(())
    }

    pub fn follow(&self, s: &ProjectSnapshot) -> Result<(), RuntimeError> {
        let master = &s.document().data().master;
        self.master
            .follow(Field::Master(master.id, master.volume))?;
        let strips = self.strips.borrow();
        if strips.len() != tracks(s).count() || tracks(s).any(|t| !strips.contains_key(&t.id)) {
            // Creating new parameter hosts needs a writable runtime after publication.
            if !self.queued.replace(true) {
                self.refresh.sender().send(()).map_err(|e| {
                    self.queued.set(false);
                    app_error(format!("Mixer refresh failed: {e:?}").into())
                })?;
            }
            return Ok(());
        }
        let mut solo = self.solo.borrow_mut();
        if solo.as_ref().is_some_and(|state| {
            state.original.len() != strips.len()
                || tracks(s).any(|t| {
                    !state.original.contains_key(&t.id) || t.mix.mute != (t.id != state.active)
                })
        }) {
            *solo = None;
        }
        let mut headers = Vec::new();
        for t in tracks(s) {
            let strip = strips
                .get(&t.id)
                .ok_or_else(|| app_error("Mixer strip missing".into()))?;
            strip.volume.follow(Field::Volume(t.id, t.mix.volume))?;
            strip.pan.follow(Field::Pan(t.id, t.mix.pan))?;
            headers.push(Header {
                id: t.id,
                name: t.metadata.name.clone(),
                muted: t.mix.mute,
                solo: solo.as_ref().is_some_and(|state| state.active == t.id),
            });
        }
        self.headers.set(headers)
    }

    fn isolate(&self, owner: &SongOwner, id: TrackId) -> Result<(), Error> {
        let s = owner.borrow().core.snapshot();
        track(&s, id)?;
        if self.queued.get() {
            return Err("Track list changed. Retry after the mixer refreshes.".into());
        }
        let previous = self.solo.borrow().clone();
        let restore = previous.as_ref().is_some_and(|state| state.active == id);
        let original = previous.as_ref().map_or_else(
            || tracks(&s).map(|t| (t.id, t.mix.mute)).collect(),
            |state| state.original.clone(),
        );
        let mut ops = Vec::new();
        for t in tracks(&s) {
            let mute = if restore {
                *original
                    .get(&t.id)
                    .ok_or("Track list changed during solo")?
            } else {
                t.id != id
            };
            if t.mix.mute != mute {
                let mut mix = t.mix.clone();
                mix.mute = mute;
                ops.push(Op::Track(TrackEdit::SetMix { track: t.id, mix }));
            }
        }
        if restore {
            self.solo.take();
        } else {
            self.solo.replace(Some(Solo {
                active: id,
                original,
            }));
        }
        if ops.is_empty() {
            self.follow(&s)?;
        } else if let Err(error) = owner.borrow_mut().apply_all(AtomicEdit::new(ops)) {
            self.solo.replace(previous);
            return Err(error);
        }
        Ok(())
    }
}

fn mute(owner: &SongOwner, id: TrackId) -> Result<(), Error> {
    let s = owner.borrow().core.snapshot();
    let mut mix = track(&s, id)?.mix.clone();
    mix.mute = !mix.mute;
    owner
        .borrow_mut()
        .apply(Op::Track(TrackEdit::SetMix { track: id, mix }))
}

fn volume(binding: &Binding) -> Element {
    Fader::new(binding.parameter.clone())
        .width(72.into())
        .height(150.into())
        .travel(150.into())
        .show_value(true)
        .key("volume")
}

/// The heading stays at the top and the fader at the bottom of every channel.
fn channel(heading: Vec<Element>, fader: Vec<Element>, selected: bool, key: &str) -> Element {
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

fn strip_key(id: TrackId) -> String {
    format!("track-{}", id.as_u64())
}

pub(super) fn view(ui: &Runtime, session: &Session) -> Result<Element, RuntimeError> {
    let bank = session.mixer.clone();
    let owner = session.owner.clone();
    let nav = &session.nav;
    let objects = nav.objects.clone();
    let view = Workspace::Mixer;
    let header = toolbar::Tools::default()
        .essential(nav.objects.navigator(nav, view)?)
        .links([
            nav.objects.related(nav, view),
            nav.link(Editor::Preview(Workspace::Arrangement)),
            nav.link(Editor::Preview(Workspace::Analyze)),
        ])
        .build(ui, "mixer-tools")?;
    let hint = session.audition.analyze.meter()?.map(|reading| {
        if reading.is_empty() {
            "Drag a fader or knob to change it · Double-click to reset · Solo mutes the other tracks".to_owned()
        } else {
            reading.clone()
        }
    })?;
    let message = ReadSignal::combine(
        (&bank.status.read_only(), &bank.headers.read_only()),
        |(error, headers)| {
            if error.is_empty() && headers.iter().any(|h| h.solo) {
                "Solo changes project mutes. Click the lit S again to restore them before saving or exporting the full mix."
                    .to_owned()
            } else {
                error.clone()
            }
        },
    )?;
    let status = status::line("mix-status", &message, &hint)?;
    let peaks = session.audition.peaks().map(|p| p.dbfs())?;
    let mut meters = Vec::new();
    for (index, side) in ["L", "R"].into_iter().enumerate() {
        let reading = peaks.map(move |p| {
            p[index].map_or_else(
                || format!("{side}  −∞"),
                |db| format!("{side}  {:.1}", db.as_f32()),
            )
        })?;
        let bar = peaks.map(move |p| {
            // Only the display saturates, over a 60 dB range.
            let fraction = p[index].map_or(0., |db| (1. + db.as_f32() / 60.).clamp(0., 1.));
            pert_ui::parameter::NormalizedValue::try_from(fraction)
                .map_or(ProgressStatus::Idle, ProgressStatus::Determinate)
        })?;
        meters.push((side, reading, bar));
    }
    let title_size = Size::new(136., 20.)?;
    let icons = session.nav.icons.clone();
    let feedback = bank.status.clone();
    let source = ReadSignal::combine(
        (&bank.headers.read_only(), &nav.objects.track()?),
        |(headers, selected)| (headers.clone(), *selected),
    )?;
    let channels = Dynamic::new(source, move |_, (headers, selected)| {
        let strips = bank.strips.borrow();
        let mut row = Vec::new();
        for h in headers {
            let id = h.id;
            let Some(strip) = strips.get(&id) else {
                continue;
            };
            let strip = track_strip(&owner, &bank, h, strip, title_size, *selected == Some(id));
            let strip = panels::Selecting::new(strip, &objects, &bank.status, id);
            row.push(Element::new(format!("select-{}", id.as_u64()), strip));
        }
        if row.is_empty() {
            row.push(Label::new("Add an instrument track in Arrangement.").key("empty"));
        }
        let mut master = vec![
            Label::new("Master")
                .leading_icon(icons.master_track.clone())
                .key("name"),
            Label::new("Peak · dBFS")
                .style(TextStyle::Caption)
                .key("scale"),
        ];
        for (side, reading, bar) in &meters {
            master.push(
                Label::new(reading.clone())
                    .style(TextStyle::Caption)
                    .key(format!("peak-{side}")),
            );
            master.push(ProgressBar::bound(bar.clone()).key(format!("level-{side}")));
        }
        let fader = vec![
            volume(&bank.master),
            Label::new("Gain").style(TextStyle::Caption).key("gain"),
        ];
        row.push(channel(master, fader, false, "master"));
        Row::new(row).align(Align::Stretch).gap(6).key("strips")
    });
    let body = ScrollArea::new(channels.key("channels"))
        .axes(ScrollAxes::Both)
        .key("mix-scroll");
    let body = panels::around(ui, session, &feedback, body)?;
    Ok(RegionLayout::new()
        .fixed()
        .top(header)
        .center(body)
        .bottom(status)
        .key("mix"))
}

fn track_strip(
    owner: &SongOwner,
    bank: &Rc<Mixer>,
    h: &Header,
    strip: &Strip,
    title_size: Size,
    selected: bool,
) -> Element {
    let id = h.id;
    let mut buttons = Vec::new();
    for (key, letter, on, help) in [
        (
            "mute",
            "M",
            h.muted,
            if h.muted {
                "Unmute this track"
            } else {
                "Mute this track"
            },
        ),
        (
            "solo",
            "S",
            h.solo,
            if h.solo {
                "End solo and restore the other tracks' mutes"
            } else {
                "Solo this track by muting the others"
            },
        ),
    ] {
        let (owner, bank) = (owner.clone(), bank.clone());
        buttons.push(
            pert_ui::InlineToggle::controlled(on, help, move |_, _| {
                let result = if key == "mute" {
                    mute(&owner, id)
                } else {
                    bank.isolate(&owner, id)
                };
                bank.status
                    .set(result.err().map_or_else(String::new, |e| e.to_string()))
            })
            .glyph(letter)
            .key(format!("{key}-{}", id.as_u64())),
        );
    }
    channel(
        vec![
            Label::new(format!("Track {}", id.as_u64()))
                .style(TextStyle::Caption)
                .key("number"),
            Container::new(
                Row::new([Label::new(h.name.clone())
                    .overflow(pert_ui::TextOverflow::Ellipsis)
                    .key("name")])
                .justify(pert_ui::Justify::Center)
                .key("title-row"),
            )
            .preferred_size(title_size)
            .key("title"),
            Row::new(buttons).gap(4).key("switches"),
            Knob::new(strip.pan.parameter.clone())
                .arc_origin(ArcOrigin::Default)
                .show_value(true)
                .key("pan"),
            Label::new("Pan").style(TextStyle::Caption).key("pan-title"),
        ],
        vec![
            volume(&strip.volume),
            Label::new(if h.muted { "Muted" } else { "Volume" })
                .style(TextStyle::Caption)
                .key("volume-title"),
        ],
        selected,
        &strip_key(id),
    )
}
