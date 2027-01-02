//! Coordinate an accepted UI choice with preparation before the first block.
//! Only the UI, preparation and analysis workers access this state.
use super::*;
use perty_project::authoring::revision::ProjectSnapshot;

#[derive(Clone, Default)]
pub(super) struct Arming(Arc<Mutex<Choice>>);

#[derive(Default, Clone)]
pub(super) enum Choice {
    #[default]
    Automatic,
    Selected(Arc<ObservationTarget>),
    Rewired(Arc<ObservationTarget>),
}

impl Arming {
    pub(super) fn current(&self) -> Choice {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(super) fn select(
        &self,
        actions: &SyncSender<Action>,
        enabled: &AtomicBool,
        target: ObservationTarget,
    ) -> Result<(), &'static str> {
        let mut choice = self.0.lock().unwrap_or_else(|e| e.into_inner());
        actions
            .try_send(Action::Target)
            .map_err(|_| "Cannot switch source")?;
        *choice = Choice::Selected(Arc::new(target));
        enabled.store(true, Ordering::Release);
        Ok(())
    }

    // A delayed failure must never disarm a newer click, even on the same tap.
    pub(super) fn clear_if_current(&self, selected: &Arc<ObservationTarget>, next: Choice) {
        let mut choice = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(&*choice, Choice::Selected(t) if Arc::ptr_eq(t,selected)) {
            *choice = next;
        }
    }

    pub(super) fn changed(&self, before: &ProjectSnapshot, after: &ProjectSnapshot) {
        if before.revision().instance() != after.revision().instance() {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Choice::Automatic;
            return;
        }
        let Choice::Selected(target) = self.current() else {
            return;
        };
        if !is_probe(&target) {
            return;
        }
        use perty_project::graph::NodeDefinition;
        let old = before.document().data();
        let new = after.document().data();
        let same_node = |x: &perty_project::graph::GraphNode,
                         y: &perty_project::graph::GraphNode| {
            x.id == y.id
                && std::mem::discriminant(&x.definition) == std::mem::discriminant(&y.definition)
                && x.definition.detector_source() == y.definition.detector_source()
                && (!matches!(
                    x.definition,
                    NodeDefinition::ModMatrix(_) | NodeDefinition::Script(_)
                ) || x.definition == y.definition)
        };
        let same =
            old.mod_grids == new.mod_grids
                && old.tracks == new.tracks
                && old.returns == new.returns
                && old
                    .instruments
                    .iter()
                    .map(|i| (i.id, i.channel.id, &i.performance))
                    .eq(new
                        .instruments
                        .iter()
                        .map(|i| (i.id, i.channel.id, &i.performance)))
                && old.dsp_patch_graphs().count() == new.dsp_patch_graphs().count()
                && old
                    .dsp_patch_graphs()
                    .zip(new.dsp_patch_graphs())
                    .all(|(a, b)| {
                        a.id == b.id
                            && a.edges == b.edges
                            && a.output == b.output
                            && a.nodes.len() == b.nodes.len()
                            && a.nodes.iter().zip(&b.nodes).all(|(x, y)| same_node(x, y))
                    })
                && old.dsp_effect_chains().count() == new.dsp_effect_chains().count()
                && old.dsp_effect_chains().zip(new.dsp_effect_chains()).all(
                    |((a, ra), (b, rb))| {
                        a.id == b.id
                            && ra == rb
                            && a.effects.len() == b.effects.len()
                            && a.effects.iter().zip(&b.effects).all(|(x, y)| {
                                x.bypassed == y.bypassed && same_node(&x.node, &y.node)
                            })
                    },
                );
        if !same {
            self.clear_if_current(&target, Choice::Rewired(target.clone()));
        }
    }
}

impl Editor {
    pub(in crate::app) fn check_wiring(&self, before: &ProjectSnapshot, after: &ProjectSnapshot) {
        self.arming.changed(before, after);
    }
}
