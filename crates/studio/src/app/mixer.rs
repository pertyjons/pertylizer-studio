//! Track and return mixes, upstream of the project master and WAV export.
mod binding;
mod channel;
mod meters;
pub(in crate::app) mod mini;
mod panels;
pub(in crate::app) mod returns;
mod send;
use send::{Route, SendControl};
pub(super) mod strips;
use super::{Session, SongOwner, preview::Workspace, workspace::Editor};
use crate::components::{status, toolbar};
use crate::document::{Error, app_error};
use binding::{Binding, Field};
use channel::{channel, strip, volume};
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
    identity::TrackId,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
use strips::{StripId, all, track, tracks};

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
    id: StripId,
    name: String,
    muted: bool,
    unbound: bool,
    solo: bool,
}

pub(super) struct Mixer {
    master: Binding,
    sends: RefCell<BTreeMap<Route, SendControl>>,
    send_revision: Signal<perty_project::authoring::revision::ProjectRevision>,
    strips: RefCell<BTreeMap<StripId, Strip>>,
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
            sends: RefCell::default(),
            send_revision: ui.signal(snapshot.revision()),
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
        let ids = all(&snapshot).collect::<std::collections::BTreeSet<_>>();
        strips.retain(|id, _| ids.contains(id));
        for id in &ids {
            let (id, mix) = (*id, id.mix(&snapshot)?);
            if let std::collections::btree_map::Entry::Vacant(slot) = strips.entry(id) {
                slot.insert(Strip {
                    volume: Binding::new(ui, owner, Field::Volume(id, mix.volume), &self.status)?,
                    pan: Binding::new(ui, owner, Field::Pan(id, mix.pan), &self.status)?,
                });
            }
        }
        drop(strips);
        let routes = send::routes(&snapshot)?;
        let mut sends = self.sends.borrow_mut();
        sends.retain(|route, _| routes.contains_key(route));
        for (route, level) in routes {
            if let std::collections::btree_map::Entry::Vacant(slot) = sends.entry(route) {
                slot.insert(SendControl::new(ui, owner, route, level, &self.status)?);
            }
        }
        drop(sends);
        self.send_revision.set(snapshot.revision())?;
        self.follow(&snapshot)?;
        Ok(())
    }

    pub fn follow(&self, s: &ProjectSnapshot) -> Result<(), RuntimeError> {
        let master = &s.document().data().master;
        self.master
            .follow(Field::Master(master.id, master.volume))?;
        let strips = self.strips.borrow();
        let routes = send::routes(s).map_err(app_error)?;
        let controls = self.sends.borrow();
        for (route, control) in controls.iter() {
            if let Some(level) = routes.get(route) {
                control.follow(s.revision(), *level)?;
            } else {
                control.retire()?;
            }
        }
        if controls.keys().ne(routes.keys())
            || strips.len() != all(s).count()
            || all(s).any(|id| !strips.contains_key(&id))
        {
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
            state.original.len() != tracks(s).count()
                || tracks(s).any(|t| {
                    !state.original.contains_key(&t.id) || t.mix.mute != (t.id != state.active)
                })
        }) {
            *solo = None;
        }
        let mut headers = Vec::new();
        for id in all(s) {
            let strip = strips
                .get(&id)
                .ok_or_else(|| app_error("Mixer strip missing".into()))?;
            let mix = id.mix(s).map_err(app_error)?;
            strip.volume.follow(Field::Volume(id, mix.volume))?;
            strip.pan.follow(Field::Pan(id, mix.pan))?;
            headers.push(Header {
                id,
                name: id.metadata(s).map_err(app_error)?.name.clone(),
                muted: mix.mute,
                unbound: matches!(id, StripId::Track(t) if track(s,t).is_ok_and(|t|t.instrument.is_none())),
                solo: solo
                    .as_ref()
                    .is_some_and(|state| StripId::Track(state.active) == id),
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

fn mute(owner: &SongOwner, id: StripId) -> Result<(), Error> {
    let s = owner.borrow().core.snapshot();
    let mut mix = id.mix(&s)?.clone();
    mix.mute = !mix.mute;
    owner.borrow_mut().apply(id.set_mix(mix))
}

pub(super) fn view(ui: &Runtime, session: &Session) -> Result<Element, RuntimeError> {
    let bank = session.mixer.clone();
    let owner = session.owner.clone();
    let nav = &session.nav;
    let objects = nav.objects.clone();
    let view = Workspace::Mixer;
    let header = toolbar::Tools::default()
        .subject(nav.objects.navigator(nav, view)?)?
        .group(returns::tools(ui, session)?)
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
    let levels = session.audition.meters();
    let peaks = session.audition.peaks().map(|p| p.dbfs())?;
    let mut meters = Vec::new();
    for (index, side) in ["L", "R"].into_iter().enumerate() {
        let reading = peaks.map(move |p| {
            p[index].map_or_else(
                || format!("{side}  −∞"),
                |db| {
                    format!(
                        "{side}  {:.1}{}",
                        db.as_f32(),
                        if db.as_f32() > 0. { " OVER" } else { "" }
                    )
                },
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
        (
            &bank.headers.read_only(),
            &nav.objects.strip()?,
            &nav.objects.master_selected()?,
        ),
        |(headers, selected, master)| (headers.clone(), *selected, *master),
    )?;
    let channels = Dynamic::new(source, move |_, (headers, selected, master_selected)| {
        let strips = bank.strips.borrow();
        let mut row = Vec::new();
        for h in headers {
            let id = h.id;
            let Some(bound) = strips.get(&id) else {
                continue;
            };
            let strip = strip(
                &owner,
                &bank,
                h,
                bound,
                title_size,
                *selected == Some(id),
                meters::display(levels.clone(), id, h.unbound),
            );
            let strip = panels::Selecting::new(strip, &objects, &bank.status, id);
            row.push(Element::new(format!("select-{}", id.number()), strip));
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
            master.push(crate::components::panels::named(
                &format!("Peak level {side}"),
                ProgressBar::bound(bar.clone()).key(format!("level-{side}")),
            ));
        }
        let fader = vec![
            volume(&bank.master),
            Label::new("Gain").style(TextStyle::Caption).key("gain"),
        ];
        let master = channel(master, fader, *master_selected, "master");
        row.push(Element::new(
            "select-master",
            panels::Selecting::master(master, &objects),
        ));
        Row::new(row).align(Align::Stretch).gap(6).key("strips")
    });
    let body = panels::scroll(channels.key("channels"), "mix-scroll");
    let body = panels::around(ui, session, &feedback, body)?;
    Ok(RegionLayout::new()
        .fixed()
        .top(header)
        .center(body)
        .bottom(status)
        .key("mix"))
}
