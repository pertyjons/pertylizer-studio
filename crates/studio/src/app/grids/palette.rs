//! A single preset list for toolbar and pointer insertion.
use super::*;
use crate::components::status::Message;
use pert_ui::MenuItem;
use perty_project::{
    authoring::presentation, graph::NodeDefinition, mod_grid::ModGridConfig as Mod,
};

impl Editors {
    pub(super) fn action(
        self: &Rc<Self>,
        view: Workspace,
        status: &crate::console::EditorStatus,
        edit: GridEdit,
        context: Option<GraphId>,
    ) -> impl FnMut(&mut pert_ui::component::EventContext) -> Result<(), RuntimeError> + use<> {
        let weak = Rc::downgrade(self);
        let status = status.clone();
        move |cx: &mut pert_ui::component::EventContext| {
            let (weak, status, mut edit) = (weak.clone(), status.clone(), edit.clone());
            cx.defer(move |ui| {
                let Some(editors) = weak.upgrade() else {
                    return Ok(());
                };
                let insert = || -> Result<(), Error> {
                    if let Some(graph) = context
                        && let Some(memory) = editors.memories.borrow().get(&graph)
                        && let Some(point) = memory.menu_position.take()
                    {
                        match &mut edit {
                            GridEdit::AddNote { position, .. }
                            | GridEdit::AddMod { position, .. } => {
                                *position = Some(memory.saved_at(point)?)
                            }
                            _ => return Err("Expected module preset".into()),
                        }
                    }
                    editors.submit(ui, view, edit)
                };
                if let Err(error) = insert() {
                    status.set(Message::error(error))?
                }
                Ok(())
            })?;
            Ok(())
        }
    }

    pub(super) fn palette(
        self: &Rc<Self>,
        view: Workspace,
        grid: Grid<'_>,
        status: &crate::console::EditorStatus,
        context: bool,
    ) -> Result<Vec<MenuItem>, Error> {
        let graph = grid.id();
        let action = |edit| self.action(view, status, edit, context.then_some(graph));
        let mut add = Vec::new();
        match grid {
            Grid::Notes(_) => {
                for config in presentation::note_grid::creation_presets()? {
                    let info = presentation::note_grid::module(&config).ok_or("Missing preset")?;
                    add.push(
                        MenuItem::new(
                            info.variant,
                            info.name,
                            action(GridEdit::AddNote {
                                graph,
                                config,
                                position: None,
                            }),
                        )
                        .leading_icon(self.icons.module(info.variant)),
                    );
                }
            }
            Grid::Mod(_) => {
                let snapshot = self.owner.borrow().core.snapshot();
                let master = snapshot.document().data().master.id;
                let presets = presentation::mod_grid::creation_presets(master)?;
                let next_ordinal = snapshot.document().data().allocation.high_water().as_u64() + 1;
                for mut config in presets {
                    crate::app::patch::canvas::creation::seed_mod_config(&mut config, next_ordinal);
                    let info = presentation::mod_grid::module(&config).ok_or("Missing preset")?;
                    let title = match &config {
                        Mod::Module { definition, .. } => match **definition {
                            NodeDefinition::KineticModulator(_) => {
                                "Kinetic modulator · Needs a trigger"
                            }
                            NodeDefinition::Mseg(_) => "MSEG · Needs a gate or trigger",
                            NodeDefinition::ClockDivider(_) => "Clock divider · Needs a clock",
                            NodeDefinition::SampleHold(_) => "Sample & Hold · Needs a trigger",
                            NodeDefinition::SlewLimiter(_) => "Slew limiter · Needs an input",
                            NodeDefinition::Mixer(_) => "Control mixer · Needs an input",
                            NodeDefinition::EnvelopeFollower(_) => {
                                "Envelope follower · Needs an Audio Tap"
                            }
                            NodeDefinition::BeatDetector(_) => "Beat detector · Needs an Audio Tap",
                            NodeDefinition::PitchTracker(_) => "Pitch tracker · Needs an Audio Tap",
                            NodeDefinition::Script(_) => "Control Script",
                            // Everyone calls it by its short name.
                            NodeDefinition::Lfo(_) => "LFO",
                            _ => {
                                (presentation::module_type(definition)?)
                                    .ok_or("Missing preset")?
                                    .name
                            }
                        },
                        Mod::Target { .. } => "Target · Master volume",
                        Mod::AudioTap { .. } => "Audio Tap · Master post-effects",
                        _ => info.name,
                    };
                    let variant = match &config {
                        Mod::Module { definition, .. } => {
                            crate::views::module::ModuleType::of(definition)?
                                .variant()
                                .to_owned()
                        }
                        _ => info.variant.to_owned(),
                    };
                    let key = if matches!(config, Mod::Module { .. }) {
                        format!("module-{variant}")
                    } else {
                        variant.clone()
                    };
                    add.push(
                        MenuItem::new(
                            key,
                            title,
                            action(GridEdit::AddMod {
                                position: None,
                                graph,
                                config: Box::new(config),
                            }),
                        )
                        .leading_icon(self.icons.module(&variant)),
                    );
                }
            }
        }
        Ok(add)
    }
}
