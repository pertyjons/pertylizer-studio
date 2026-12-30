//! Shared chrome and global tools. Editor content stays mounted inside the tabs.
mod appearance;
pub(super) mod commands;
pub(super) mod layout;
pub(super) mod objects;
pub(super) mod preferences;
pub(super) mod views;
pub(super) mod workspace;
use super::{Session, commands::Commands, keyboard, patch::PATCH_HELP, workspace::Editor};
use crate::components::status::{self, Message};
use crate::components::toolbar;
use pert_ui::{
    EdgeMode, Icon, MenuBar, MenuItem, RegionLayout, ToolEdge, ToolGroup, ToolWindowLayout,
    Toolbar, prelude::*,
};
use perty_project::{
    authoring::operations::ProjectOperation,
    automation::SongTick,
    transport::{Meter, TempoBpm},
};

/// The bar and beat at `tick`. Each change of meter starts a new bar.
pub(super) fn bar_and_beat(
    transport: &perty_project::transport::Transport,
    tick: SongTick,
) -> String {
    let beats = |meter: Meter, ticks: u64| {
        let whole = 4 * SongTick::TICKS_PER_QUARTER;
        ticks * u64::from(meter.denominator.as_u16()) / whole
    };
    let (mut bars, mut meter, mut from) = (0, transport.default_meter, 0);
    for change in &transport.meter_changes {
        if change.at > tick {
            break;
        }
        let span = change.at.as_u64() - from;
        let per_bar = u64::from(meter.numerator.as_u16()) * 4 * SongTick::TICKS_PER_QUARTER;
        bars += (span * u64::from(meter.denominator.as_u16())).div_ceil(per_bar);
        (meter, from) = (change.meter, change.at.as_u64());
    }
    let beat = beats(meter, tick.as_u64() - from);
    let per_bar = u64::from(meter.numerator.as_u16());
    format!("{:03}:{:02}", bars + beat / per_bar + 1, beat % per_bar + 1)
}

/// What the field accepts. A project can have another tempo, which stays until it is edited.
const TEMPOS: (f64, f64) = (20., 999.);

/// The tempo that the song starts with, to read or to type.
fn tempo(session: &Session) -> Result<Element, RuntimeError> {
    let (owner, value) = (session.owner.clone(), session.tempo.clone());
    let status = session.nav.status.clone();
    let own = value.get()?;
    let field = pert_ui::InlineDecimal::new(value.clone())
        .unit("BPM")
        .range(TEMPOS.0.min(own), TEMPOS.1.max(own))
        .and_then(|field| field.step(1.))
        .map_err(pert_ui::ApplicationError::new)?
        .on_save(move |_, bpm| {
            let edit = TempoBpm::try_from(bpm)
                .map_err(crate::document::Error::from)
                .and_then(|tempo| {
                    let edit = ProjectOperation::SetSongTempo(tempo);
                    owner.borrow_mut().apply(edit)
                });
            let Err(error) = edit else {
                return Ok(());
            };
            let snapshot = owner.borrow().core.snapshot();
            let transport = &snapshot.document().data().transport;
            value.set(transport.start_tempo().as_f64())?;
            status.set(Message::error(format!("Tempo not changed · {error}")))
        });
    Ok(toolbar::explained(
        "bpm",
        field,
        "Tempo in beats per minute. Later tempo changes in the song keep theirs",
    ))
}

fn transport(ui: &Runtime, session: &Session) -> Result<Toolbar, RuntimeError> {
    let song = session.owner.borrow();
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let nav = &session.nav;
    let transport = &data.transport;
    let meter = format!(
        "{}/{}",
        transport.default_meter.numerator.as_u16(),
        transport.default_meter.denominator.as_u16()
    );
    let meter = ui.signal(meter);
    let play = session.audition.clone();
    let stop = play.clone();
    let repeat = play.clone();
    let meters = transport.clone();
    let position = play
        .position()
        .map(move |tick| bar_and_beat(&meters, tick.unwrap_or(SongTick::new(0))))?;
    let audio = session.audition.clone();
    let panic = session.audition.clone();
    let readout =
        |key: &str,
         name: &'static str,
         icon: &pert_ui::IconGlyph,
         value: ReadSignal<String>,
         hint: &str| toolbar::readout(key, icon.clone(), value, hint, name);
    let transport = Toolbar::new(
        ui,
        [
            ToolGroup::new(
                "playback",
                [
                    toolbar::action(
                        "play",
                        Icon::PlayArrow,
                        "Play arrangement",
                        "Play the arrangement",
                        true,
                        move |_| play.play(),
                    ),
                    toolbar::action(
                        "stop",
                        Icon::Stop,
                        "Stop",
                        "Stop playback",
                        true,
                        move |_| stop.output_changed(),
                    ),
                    pert_ui::InlineToggle::new(repeat.repeat(), "Loop the whole song")
                        .icon(Icon::Repeat)
                        .on_change(move |_, on| {
                            repeat.repeat_changed(on);
                            Ok(())
                        })
                        .key("loop-song"),
                    session.recorder.button(),
                    toolbar::action(
                        "audition-panic",
                        nav.icons.panic.clone(),
                        "Panic",
                        "Panic: stop all notes at once",
                        true,
                        move |_| panic.stop(),
                    ),
                ],
            )
            .essential(),
            ToolGroup::separator("after-playback"),
            ToolGroup::new("navigation", [nav.navigator(ui)?]),
            ToolGroup::separator("after-navigation"),
            super::context::group(ui, session)?,
            ToolGroup::separator("after-instrument"),
            ToolGroup::new("tempo", [tempo(session)?]).essential(),
            ToolGroup::new(
                "song-position",
                [
                    readout(
                        "time-signature",
                        "Project time signature",
                        &nav.icons.time_signature,
                        meter.read_only(),
                        "4/4",
                    ),
                    readout(
                        "position",
                        "Playback position as bar and beat",
                        &nav.icons.timeline_marker,
                        position,
                        "001:01",
                    ),
                ],
            ),
            ToolGroup::separator("after-position"),
            ToolGroup::new(
                "audio",
                [pert_ui::InlineToggle::new(audio.audio(), "Audio output")
                    .icon(nav.icons.headphones.clone())
                    .on_change(move |_, _| audio.output_changed())
                    .key("audio-status")],
            ),
        ],
    )?;

    Ok(transport)
}

pub(super) struct Messages {
    pub(super) file_status: ReadSignal<Message>,
    pub(super) history_warning: ReadSignal<Message>,
    pub(super) recovery_status: ReadSignal<Message>,
}

pub(super) fn build(
    ui: &Runtime,
    session: &Session,
    commands: &Commands,
    tabs: Tabs,
    file_items: Vec<MenuItem>,
    messages: Messages,
) -> Result<Element, RuntimeError> {
    let Messages {
        file_status,
        history_warning,
        recovery_status,
    } = messages;
    let transport = transport(ui, session)?;
    let global = session.nav.defaults.global.clone();
    let (keys, history) = keyboard::panels(
        &commands.icons,
        session.instruments.clone(),
        global.clone(),
        session.audition.clone(),
    )?;
    let nav = &session.nav;
    let status = ReadSignal::combine(
        (
            &file_status,
            &nav.status,
            &history_warning,
            &nav.window_status,
            &recovery_status,
        ),
        |(file, navigation, warning, window, recovery)| {
            Message::joined([warning, navigation, window, recovery, file])
        },
    )?;
    let status = ReadSignal::combine((&session.audition.status(), &status), |(preview, other)| {
        Message::joined([preview, other])
    })?;
    let mark = Dynamic::new(status.map(Message::level)?, |_, level| status::icon(*level))
        .key("status-level");
    let status = status.map(Message::to_string)?;
    let message = pert_ui::SelectableText::new(status.clone())
        .wrap(false)
        .key("status");
    let message = Column::new([pert_ui::Tooltip::new(message, status).key("status-help")])
        .justify(pert_ui::Justify::Center)
        .align(pert_ui::Align::Stretch)
        .key("status-row");
    let footer = pert_ui::Grid::new(
        [pert_ui::Track::weighted(1.)?, pert_ui::Track::CONTENT],
        [
            pert_ui::Container::new(
                Row::new([mark, message.with_grow(1)])
                    .gap(4)
                    .align(pert_ui::Align::Center)
                    .key("status-content"),
            )
            .padding_x(pert_ui::MetricRole::ControlPaddingX)
            .key("message"),
            appearance::controls(ui, commands)?,
        ],
    )?;
    let viewport = ScrollArea::new(Element::new(
        "editor-space",
        super::layout::EditorSpace(vec![tabs.key("views")]),
    ));
    let audition = session.audition.clone();
    let tools = ToolWindowLayout::new(viewport.key("editor-viewport"))
        .center_min_height(Length::new(140.)?)
        .controller(&global)
        .option_icons(commands.icons.panel_options.clone())
        .on_change(move |_, change| {
            if change.key == "keyboard"
                && (!change.expanded || change.kind == pert_ui::ToolWindowChangeKind::Mode)
            {
                if audition.playing_arrangement() {
                    audition.hold().set(false)?;
                } else {
                    audition.stop()?;
                }
            }
            Ok(())
        })
        .edge(ToolEdge::Bottom, EdgeMode::Stripe)
        .window(keys.icon(commands.icons.piano.clone()))
        .window(history.icon(commands.icons.note_history.clone()))
        .window(
            commands
                .console
                .panel(ui)?
                .icon(commands.icons.terminal_box.clone()),
        );
    let workspace = RegionLayout::new()
        .fixed()
        .top(transport.key("transport"))
        .center(tools.key("global-tools-layout"))
        .bottom(footer.key("status-bar"));
    let keyboard_mode = |key, label, mode| {
        let tools = global.clone();
        MenuItem::new(key, label, move |_| keyboard::show(&tools, mode))
    };
    let hide_keyboard = global.clone();
    let dock_tool = |key, label, panel: &'static str| {
        let tools = global.clone();
        MenuItem::new(key, label, move |_| {
            tools.set_mode(panel, pert_ui::ToolWindowMode::Docked)?;
            tools.set_overlay(panel, false)?;
            tools.expand(panel).map(|_| ())
        })
    };
    let menus = MenuBar::new(
        ui,
        vec![
            MenuItem::submenu("file", "File", file_items),
            MenuItem::submenu("edit", "Edit", commands.menu(ui)?),
            MenuItem::submenu(
                "view",
                "View",
                vec![
                    MenuItem::submenu("previews", "Workspace previews", commands.previews(ui)?),
                    MenuItem::submenu("layout", "Layout", super::layout::menu(nav)),
                    keyboard_mode("dock", "Dock keyboard", pert_ui::ToolWindowMode::Docked),
                    keyboard_mode("float", "Float keyboard", pert_ui::ToolWindowMode::Floating),
                    keyboard_mode(
                        "window",
                        "Open keyboard in separate window",
                        pert_ui::ToolWindowMode::Window,
                    ),
                    MenuItem::new("hide", "Hide keyboard", move |_| {
                        hide_keyboard.collapse("keyboard").map(|_| ())
                    }),
                    dock_tool("dock-history", "Dock note history", "note-history"),
                    dock_tool("dock-console", "Dock console", "console"),
                ],
            ),
            MenuItem::submenu(
                "help",
                "Help",
                vec![
                    MenuItem::submenu(
                        "patch-help",
                        "Patch controls",
                        PATCH_HELP
                            .into_iter()
                            .enumerate()
                            .map(|(i, line)| {
                                MenuItem::new(format!("hint-{i}"), line, |_| Ok(())).disabled()
                            })
                            .chain([MenuItem::new(
                                "open-patch",
                                "Open Patch Editor",
                                nav.open(Editor::Patch),
                            )])
                            .collect::<Vec<_>>(),
                    ),
                    MenuItem::new(
                        "about",
                        concat!("Pertylizer Studio ", env!("CARGO_PKG_VERSION")),
                        |_| Ok(()),
                    )
                    .disabled(),
                ],
            ),
        ],
    )?
    .trailing(commands.settings_button(ui)?)
    .content(workspace.key("workspace"));

    Ok(Element::new(
        "window-feedback",
        super::layout::WindowFeedback {
            requests: nav.requests.clone(),
            status: nav.window_status.clone(),
            children: vec![
                pert_ui::CommandPalette::new(session.palette.clone(), menus.key("menu"))
                    .key("command-palette"),
            ],
        },
    ))
}

#[cfg(test)]
mod tests;
