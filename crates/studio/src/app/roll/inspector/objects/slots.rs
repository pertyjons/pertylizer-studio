//! The modules that a clip gives the node slots of its pattern.
use super::*;
use crate::app::curves::bindings;
use crate::components::status::Message;
use perty_project::identity::NodeId;

impl Form {
    /// One choice for each slot, or nothing for a pattern without them.
    pub(super) fn slots(
        &self,
        ui: &impl StateOwner,
        data: &ProjectCandidate,
        clip: &PatternPlacement,
    ) -> Result<Option<Element>, Error> {
        let source = pattern(data, clip.pattern)?;
        if source.node_slots.is_empty() {
            return Ok(None);
        }
        let plays = track(data, clip.track)?.instrument;
        let instrument = data
            .instruments
            .iter()
            .find(|entry| Some(entry.id) == plays);
        let mut rows = Vec::new();
        for slot in &source.node_slots {
            let bound: Option<NodeId> = (clip.node_bindings.iter())
                .find(|binding| binding.slot == slot.id)
                .and_then(|binding| binding.node);
            let modules = match instrument {
                Some(instrument) => bindings::modules(source, slot.id, instrument)?,
                None => Vec::new(),
            };
            // The clip came from another instrument, or its module cannot play the lanes.
            let stale = bound.filter(|node| !modules.iter().any(|(id, _)| id == node));
            let choices = [pert_ui::Choice::new(None, "Unbound")]
                .into_iter()
                .chain(stale.map(|node| {
                    let name = format!("Unsuitable module {}", node.as_u64());
                    pert_ui::Choice::new(Some(node), name)
                }))
                .chain(
                    (modules.into_iter()).map(|(id, name)| pert_ui::Choice::new(Some(id), name)),
                );
            let (form, signal) = (self.clone(), ui.signal(bound));
            let (id, slot_id) = (clip.id, slot.id);
            let select =
                pert_ui::Select::new(ui, signal.clone(), choices)?.on_change(move |_, node| {
                    if form.save(|_| Ok(vec![bindings::bind(id, slot_id, *node)]))? {
                        form.missing(|clip| clip.id == id)
                    } else {
                        signal.set(bound)
                    }
                });
            rows.push(Property::new(
                format!("slot-{}", slot.id.as_u64()),
                slot.name.clone(),
                toolbar::explained(
                    &format!("music-slot-{}", slot.id.as_u64()),
                    select,
                    "Module of the clip's instrument that the pattern's automation changes",
                ),
            ));
        }
        Ok(Some(grid(rows)))
    }

    /// Tells about clips that stop the arrangement for want of a module.
    pub(super) fn missing(
        &self,
        chosen: impl Fn(&PatternPlacement) -> bool,
    ) -> Result<(), RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        self.message
            .set(Message::warning(bindings::missing(&snapshot, chosen)))
    }
}
