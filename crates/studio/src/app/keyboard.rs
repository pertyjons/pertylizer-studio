//! Keyboard gestures and visual feedback for device-free V2 audition.
//! See `keyboard/input.rs` for shared gestures and `roll/tracker/input.rs`
//! for Tracker-specific step entry and recording.
mod history;
mod input;
use super::{context::Instruments, playback::Controller};
use history::History;
pub(super) use history::Recent;
pub(super) use input::{Gesture, pitch};
use pert_ui::component::*;
use pert_ui::{Icon, ToolEdge, ToolWindow, ToolWindowController, ToolWindowMode, prelude::*};
use perty_core::MidiNote;
use perty_project::identity::InstrumentId;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) fn show(tools: &ToolWindowController, mode: ToolWindowMode) -> Result<(), RuntimeError> {
    tools.set_mode("keyboard", mode)?;
    tools.set_overlay("keyboard", false)?;
    tools.expand("keyboard")?;
    Ok(())
}

pub(super) fn panels(
    icons: &crate::icons::Icons,
    context: Instruments,
    tools: ToolWindowController,
    audition: Rc<Controller>,
) -> Result<(ToolWindow, ToolWindow), RuntimeError> {
    let target = context.target()?;
    let pinned = context.pin();
    let caption = pinned.map(|pin| if pin.is_some() { "Unpin" } else { "Pin" }.to_owned())?;
    let pin_help = pinned.map(|pin| {
        if pin.is_some() {
            "Unpin: let the keyboard follow the selected instrument"
        } else {
            "Pin: keep the keyboard on this instrument"
        }
        .to_owned()
    })?;
    let names = context.names();
    let instrument = ReadSignal::combine((&target, &pinned, &names), |(id, pin, names)| {
        let name = id
            .and_then(|id| names.get(&id))
            .map_or("No instrument", String::as_str);
        let mode = if pin.is_some() { "Pinned" } else { "Following" };
        format!("Keyboard    /    {name}    ·    {mode}")
    })?;
    let latch = audition.clone();
    let pin = Button::icon(icons.pin.clone(), caption.clone(), move |_| {
        context.toggle_pin()
    })
    .enabled(target.map(Option::is_some)?)
    .frameless()
    .key("pin-instrument");
    let controls = Row::new([
        pert_ui::InlineToggle::new(latch.hold(), "Hold notes after the keys are released")
            .icon(icons.sustain_pedal.clone())
            .on_change(move |_, on| latch.hold_changed(on))
            .key("keyboard-hold"),
        pert_ui::Tooltip::new(pin, pin_help).key("pin-instrument-help"),
    ])
    .gap(0);
    let detach = crate::components::panels::header_action(
        "detach-keyboard",
        Icon::OpenInNew,
        "Open keyboard in a separate window",
        move |_| show(&tools, ToolWindowMode::Window),
    );
    let notes = audition.recent();
    let history = ToolWindow::new(
        "note-history",
        "Note history",
        Element::new("note-plot", History::new(notes.read_only())),
    )
    .actions(crate::components::panels::header_action(
        "clear-history",
        Icon::Delete,
        "Clear note history",
        move |_| notes.set(Vec::new()),
    ))
    .edge(ToolEdge::Bottom)
    .group(pert_ui::StripeGroup::End)
    .movable(false)
    .expanded(true)
    .extent(Length::new(141.)?);
    let keyboard = ToolWindow::new(
        "keyboard",
        instrument,
        Row::new([
            controls.key("keyboard-controls"),
            Element::new(
                "piano-keys",
                Keys {
                    keys: RefCell::default(),
                    target,
                    audition,
                    gesture: Gesture::default(),
                },
            )
            .with_grow(1),
        ])
        .align(pert_ui::Align::Stretch)
        .gap(4)
        .key("keyboard-body"),
    )
    .actions(detach)
    .edge(ToolEdge::Bottom)
    .movable(false)
    .expanded(true)
    .extent(Length::new(141.)?);
    Ok((keyboard, history))
}

struct Keys {
    // White keys first so black keys paint on top and win hit tests.
    keys: RefCell<Vec<(MidiNote, Rect)>>,
    target: ReadSignal<Option<InstrumentId>>,
    audition: Rc<Controller>,
    gesture: Gesture,
}

fn is_black(note: MidiNote) -> bool {
    matches!(note.pitch_class(), 1 | 3 | 6 | 8 | 10)
}

fn dark_key() -> Color {
    Color::from_srgb8(28, 33, 42, 255)
}

fn light_key() -> Color {
    Color::from_srgb8(232, 237, 244, 255)
}

/// Text on a piano key.
pub(super) fn key_ink(note: MidiNote) -> Color {
    if is_black(note) {
        light_key()
    } else {
        dark_key()
    }
}

/// Piano keys look the same in both themes, as on an instrument.
pub(super) fn key_color(note: MidiNote) -> Color {
    if is_black(note) {
        dark_key()
    } else {
        light_key()
    }
}

impl Component for Keys {
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        cx.read_paint(&self.audition.status())?;
        cx.read_paint(&self.audition.hold().read_only())?;
        Ok(())
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(360., 104.)?)
    }
    fn arrange(&self, _: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        let mut keys = self.keys.borrow_mut();
        keys.clear();
        let octaves = (1_u8..=7)
            .rev()
            .find(|n| size.width() >= f32::from(*n) * 7. * 24.)
            .unwrap_or(1);
        let start = 60 - (octaves / 2) * 12;
        let width = size.width() / f32::from(octaves * 7);
        for black in [false, true] {
            let mut x = 0.;
            for number in start..start + octaves * 12 {
                // The widest layout spans C1 through B7.
                let Ok(note) = MidiNote::new(number) else {
                    continue;
                };
                let sharp = is_black(note);
                if sharp == black {
                    let rect = if black {
                        Rect::new(x - width * 0.31, 0., width * 0.62, size.height() * 0.61)?
                    } else {
                        Rect::new(x, 0., (width - 1.).max(0.), size.height())?
                    };
                    keys.push((note, rect));
                }
                if !sharp {
                    x += width;
                }
            }
        }
        Ok(())
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        match event.kind() {
            PointerKind::Press(PointerButton::Primary) => {
                let Some(at) = cx.to_local(event.position()) else {
                    return Ok(InputOutcome::Ignored);
                };
                let Some(&(note, _)) = self
                    .keys
                    .borrow()
                    .iter()
                    .rev()
                    .find(|(_, r)| r.contains(at))
                else {
                    return Ok(InputOutcome::Ignored);
                };
                let Some(instrument) = self.target.get()? else {
                    return Ok(InputOutcome::Ignored);
                };
                if self.gesture.first().is_some() {
                    return Ok(InputOutcome::Handled);
                }
                cx.capture_pointer()?;
                if !self.gesture.pointer(&self.audition, instrument, note)? {
                    cx.release_pointer();
                }
            }
            PointerKind::Release(PointerButton::Primary) if self.gesture.first().is_some() => {
                self.gesture.finish(&self.audition)?;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }
    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.gesture.cancel(&self.audition);
        cx.invalidate(Invalidation::Paint);
    }
    fn unmounted(&mut self) {
        // Removing the global keyboard must also retire latched notes.
        self.audition.cancel_keyboard();
    }
    fn inspect(&self) -> ComponentDetails {
        let held = self
            .audition
            .held()
            .map_or_else(String::new, |(_, note)| note.to_string());
        ComponentDetails {
            properties: [
                (
                    "white_keys_midi".to_owned(),
                    pert_ui::InspectValue::List(
                        self.keys
                            .borrow()
                            .iter()
                            .filter(|(note, _)| !is_black(*note))
                            .map(|(note, _)| pert_ui::InspectValue::Number(f64::from(note.as_u8())))
                            .collect(),
                    ),
                ),
                ("held_key".to_owned(), pert_ui::InspectValue::Text(held)),
                (
                    "held_instrument".to_owned(),
                    pert_ui::InspectValue::Text(
                        self.audition
                            .held()
                            .map_or_else(String::new, |(id, _)| Instruments::key(id)),
                    ),
                ),
            ]
            .into_iter()
            .collect(),
            ..ComponentDetails::default()
        }
    }

    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        let held = self.audition.held();
        for &(note, r) in self.keys.borrow().iter() {
            let color = if held.is_some_and(|(_, key)| key == note) {
                p.color(ColorRole::Primary)
            } else {
                key_color(note)
            };
            p.draw_shape(r, Shape::rounded(Length::new(2.)?), ShapeStyle::fill(color))?;
            if note.pitch_class() == 0 && r.width() > 18. && r.height() > 48. {
                let t = p.text(
                    &format!("C{}", note.octave()),
                    None,
                    pert_ui::TextStyle::Caption,
                )?;
                t.paint(
                    p,
                    Point::new(
                        r.x() + (r.width() - t.size().width()) / 2.,
                        r.height() - t.size().height() - 4.,
                    )?,
                    dark_key(),
                )?;
            }
        }
        Ok(())
    }
}

pub(super) fn note_name(note: MidiNote) -> String {
    let pitch = [
        "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
    ][usize::from(note.pitch_class())];
    format!("{pitch}{}", note.octave())
}
