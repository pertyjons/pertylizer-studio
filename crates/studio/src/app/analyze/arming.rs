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
        let same = old.mod_grids == new.mod_grids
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
            && old.dsp_graph_captures().count() == new.dsp_graph_captures().count()
            && old
                .dsp_graph_captures()
                .zip(new.dsp_graph_captures())
                .all(|(a, b)| {
                    a.graph().id == b.graph().id
                        && a.graph().edges == b.graph().edges
                        && a.graph().output == b.graph().output
                        && a.processing_order() == b.processing_order()
                        && a.graph().nodes.len() == b.graph().nodes.len()
                        && a.graph().nodes.iter().zip(&b.graph().nodes).all(|(x, y)| {
                            x.id == y.id
                                && std::mem::discriminant(&x.definition)
                                    == std::mem::discriminant(&y.definition)
                                && (!matches!(
                                    x.definition,
                                    NodeDefinition::ModMatrix(_) | NodeDefinition::Script(_)
                                ) || x.definition == y.definition)
                        })
                });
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
