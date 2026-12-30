//! An authored observer card is a second view of the document's single reader.
//! Its scope and spectrum reuse the Analyze worker's immutable scenes.
use super::*;
use crate::app::{
    playback,
    preview::Workspace,
    workspace::{Editor as Destination, Navigation},
};
use crate::components::toolbar;
use pert_ui::component::*;
use std::rc::Rc;

use perty_project::graph::NodeDefinition;

pub(in crate::app) fn cards(
    player: &Rc<playback::Controller>,
    nav: &Navigation,
) -> crate::views::patch::MonitorCard {
    let player = Rc::downgrade(player);
    let nav = nav.clone();
    use crate::views::patch::{MonitorCard, probes};
    let opener = player.clone();
    let destination = nav.clone();
    MonitorCard {
        notice: nav.status.clone(),
        menus: Rc::default(),
        open: Rc::new(move |ui, target| {
            let Some(player) = opener.upgrade() else {
                return Ok(());
            };
            let editor = &player.analyze;
            if !matches_source(&editor.frame.get()?, &target) && !(editor.picker())(target)? {
                return destination
                    .status
                    .set(Message::error("Cannot switch source"));
            }
            destination.show(
                ui,
                Destination::Preview(Workspace::Analyze),
                crate::app::workspace::Visit::Open,
            )
        }),
        card: Rc::new(move |ui, node| {
            let Some(target) = probes::observer(node) else {
                return Ok(None);
            };
            let Some(player) = player.upgrade() else {
                return Ok(None);
            };
            let spectrum = matches!(node.definition, NodeDefinition::SpectrumAnalyzer(_));
            player.analyze.card(ui, &nav, target, spectrum).map(Some)
        }),
    }
}

fn matches_source(frame: &Frame, target: &ObservationTarget) -> bool {
    frame
        .0
        .clip
        .as_ref()
        .and_then(|clip| clip.source.as_ref())
        .is_some_and(|s| &s.target == target)
}

impl Editor {
    pub(super) fn picker(
        &self,
    ) -> impl Fn(ObservationTarget) -> Result<bool, RuntimeError> + Clone + 'static {
        let arming = self.arming.clone();
        let enabled = self.enabled.clone();
        let tx = self.actions.clone();
        let cancel = self.jobs.cancellation.clone();
        move |target| {
            if arming.select(&tx, &enabled, target.clone()).is_err() {
                return Ok(false);
            }
            cancel.cancel();
            Ok(true)
        }
    }

    pub(super) fn mode(
        &self,
        ui: &Runtime,
        target: &ObservationTarget,
        spectrum: bool,
    ) -> Signal<bool> {
        self.modes
            .borrow_mut()
            .entry(target.clone())
            .or_insert_with(|| ui.signal(spectrum))
            .clone()
    }

    pub(super) fn card(
        &self,
        ui: &Runtime,
        nav: &Navigation,
        target: ObservationTarget,
        spectrum: bool,
    ) -> Result<Element, RuntimeError> {
        let frame = self.frame.read_only();
        let choice = self.mode(ui, &target, spectrum);
        let scope = Monitor {
            current: frame.get()?,
            frame: frame.clone(),
            target: target.clone(),
            spectrum,
            choice: choice.read_only(),
        };
        let select = |open: bool| {
            let frame = frame.clone();
            let target = target.clone();
            let pick = self.picker();
            let notice = nav.status.clone();
            let mut visit = nav.open(Destination::Preview(Workspace::Analyze));
            move |cx: &mut EventContext| {
                if !open || !matches_source(&frame.get()?, &target) {
                    if !pick(target.clone())? {
                        return notice.set(Message::error("Cannot switch source"));
                    }
                    notice.set(Message::info(
                        "Monitor selected · play its instrument or restart transport",
                    ))?;
                }
                if open {
                    visit(cx)?;
                }
                Ok(())
            }
        };
        let tx = self.actions.clone();
        let notice = nav.status.clone();
        let cancel = self.jobs.cancellation.clone();
        let frozen_target = target.clone();
        let frozen_frame = frame.clone();
        let freeze = Button::new("Freeze", move |_| {
            let shown = frozen_frame.get()?;
            if !matches_source(&shown, &frozen_target) {
                return notice.set("Select Live and play this monitor first".into());
            }
            notice.set(match tx.try_send(Action::Freeze(shown.0.clip.clone())) {
                Ok(()) => {
                    cancel.cancel();
                    Message::info("Monitor frozen")
                }
                Err(_) => Message::error("Cannot freeze monitor"),
            })
        });
        Ok(Column::new([
            Element::new("monitor-graph", scope),
            Row::new([
                toolbar::explained(
                    "monitor-live",
                    Button::new("Live", select(false)),
                    "Follow the signal at this monitor",
                ),
                toolbar::explained("monitor-freeze", freeze, "Hold the shown capture"),
                pert_ui::InlineToggle::new(choice, "Spectrum").key("monitor-mode"),
            ])
            .gap(4)
            .key("monitor-tools"),
            toolbar::explained(
                "monitor-open",
                Button::new("Open in Analyze", select(true)),
                "Show this monitor's signal in the Analyze view",
            ),
        ])
        .gap(4)
        .key("monitor"))
    }
}

struct Monitor {
    current: Frame,
    frame: ReadSignal<Frame>,
    target: ObservationTarget,
    spectrum: bool,
    choice: ReadSignal<bool>,
}
impl Component for Monitor {
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.current = cx.read_paint(&self.frame)?;
        self.spectrum = cx.read_paint(&self.choice)?;
        Ok(())
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(322., 162.)?)
    }
    fn arrange(&self, _: &mut ArrangeContext<'_>, _: Size) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        let selected = matches_source(&self.current, &self.target);
        let label = if selected || self.current.0.status_target.as_ref() == Some(&self.target) {
            &self.current.0.status
        } else if matches!(self.target, ObservationTarget::VoiceObserverNode { .. }) {
            "Select Live · voice 1 · play a key"
        } else {
            "Select Live · play a key or start transport"
        };
        p.text(
            label,
            Some(p.size().width() - 12.),
            pert_ui::TextStyle::Caption,
        )?
        .paint(p, Point::new(6., 4.)?, p.color(ColorRole::OnSurface))?;
        if selected && let Some(scene) = self.current.0.scenes.get(usize::from(self.spectrum)) {
            display::paint_scene(p, scene, 44., p.size().height() - 44., true)?;
        }
        Ok(())
    }
}
