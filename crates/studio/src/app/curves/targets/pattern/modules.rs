//! The modules that a pattern's lane can change, through slots that its clips bind.
use super::*;
use perty_project::patterns::Pattern;

/// The modules of every instrument that plays the pattern.
pub(super) fn sections(
    snapshot: &ProjectSnapshot,
    reach: &Reach<'_>,
    pattern: &Pattern,
) -> Result<Vec<Section>, Error> {
    let data = snapshot.document().data();
    let mut playing: Vec<&InstrumentInstance> = Vec::new();
    for clip in clips(data, pattern.id) {
        if let Some(instrument) = instrument(data, clip.track)
            && !playing.iter().any(|known| known.id == instrument.id)
        {
            playing.push(instrument);
        }
    }
    let mut sections = Vec::new();
    for instrument in &playing {
        for (node, mut section) in module_sections(reach, instrument)? {
            let module = Module {
                instrument,
                node,
                name: section.label.clone(),
            };
            for choice in &mut section.choices {
                module.aim(snapshot, reach, pattern, choice)?;
            }
            if playing.len() > 1 {
                section.label = format!("{} · {}", section.label, instrument.name);
                let same = |other: &&&InstrumentInstance| other.name == instrument.name;
                if playing.iter().filter(same).count() > 1 {
                    section.label = format!("{} ({})", section.label, instrument.id.as_u64());
                }
            }
            sections.push(section);
        }
    }
    Ok(sections)
}

/// A module that a pattern can automate.
struct Module<'a> {
    instrument: &'a InstrumentInstance,
    node: NodeId,
    name: String,
}

impl Module<'_> {
    /// Turns a track's choice into the pattern's, through a slot that means the module
    /// in every clip of its instrument, or through a new one.
    fn aim(
        &self,
        snapshot: &ProjectSnapshot,
        reach: &Reach<'_>,
        pattern: &Pattern,
        choice: &mut Choice,
    ) -> Result<(), Error> {
        let Target::Track(TrackLaneTarget::Absolute(AbsoluteTarget { parameter, .. })) =
            &choice.target
        else {
            return Err("A module has no parameter of its own".into());
        };
        let parameter = parameter.clone();
        let mut slots: Vec<_> = pattern.node_slots.iter().map(|slot| slot.id).collect();
        slots.sort();
        let own = choice.refusal;
        for slot in slots {
            let parameter = self.written(pattern, slot, parameter.clone())?;
            let through = Some(slot);
            if let Some(refusal) =
                self.stands(snapshot, reach, pattern, through, &parameter, own)?
            {
                choice.target = Target::Pattern(RelativeTarget::Node { slot, parameter });
                choice.refusal = refusal;
                return Ok(());
            }
        }
        choice.refusal = self
            .stands(snapshot, reach, pattern, None, &parameter, own)?
            .flatten();
        choice.target = Target::Module(NewSlot {
            name: self.unused(pattern),
            node: self.node,
            instrument: self.instrument.id,
            parameter,
        });
        Ok(())
    }

    /// The parameter as a lane of the slot already has it, which can be by an older name.
    fn written(
        &self,
        pattern: &Pattern,
        slot: NodeBindingSlotId,
        parameter: ParameterSelector,
    ) -> Result<ParameterSelector, Error> {
        let graphs = [
            &self.instrument.patch.graph,
            &self.instrument.channel.inserts,
        ];
        let node = (graphs.into_iter().flat_map(|graph| &graph.nodes))
            .find(|node| node.id == self.node)
            .ok_or("Module removed")?;
        for lane in &pattern.automation {
            if let RelativeTarget::Node {
                slot: used,
                parameter: written,
            } = &lane.target
                && *used == slot
                && standing::current(&node.definition, written)? == parameter
            {
                return Ok(written.clone());
            }
        }
        Ok(parameter)
    }

    /// A name for a new slot, which says more while others are called the same.
    fn unused(&self, pattern: &Pattern) -> String {
        let longer = format!("{} · {}", self.name, self.instrument.name);
        let free = |name: &String| pattern.node_slots.iter().all(|slot| slot.name != *name);
        [self.name.clone(), longer.clone()]
            .into_iter()
            .chain((2_u64..).map(|number| format!("{longer} ({number})")))
            .find(free)
            .unwrap_or(longer)
    }

    /// How a lane for the parameter stands with every clip, in their order, when they
    /// reach the module through `slot` or a new one. `own` is what refuses it on this
    /// instrument. Nothing if the slot cannot carry it: a clip of this instrument binds
    /// something else, or the module of another clip has no such parameter.
    fn stands(
        &self,
        snapshot: &ProjectSnapshot,
        reach: &Reach<'_>,
        pattern: &Pattern,
        slot: Option<NodeBindingSlotId>,
        parameter: &ParameterSelector,
        own: Option<Refusal>,
    ) -> Result<Option<Option<Refusal>>, Error> {
        let data = snapshot.document().data();
        let mut refused = None;
        for clip in clips(data, pattern.id) {
            let bound = (clip.node_bindings.iter())
                .find(|binding| Some(binding.slot) == slot)
                .and_then(|binding| binding.node);
            // Every module of the slot must have the parameter, also one that the clip
            // kept from another instrument.
            if let Some(bound) = bound.filter(|bound| *bound != self.node)
                && !standing::node(data, bound)
                    .map(|node| standing::supports(&node.definition, parameter))
                    .transpose()?
                    .unwrap_or(false)
            {
                return Ok(None);
            }
            let refusal = match instrument(data, clip.track) {
                None => Some(Refusal::Silent),
                Some(plays) if plays.id == self.instrument.id => {
                    if slot.is_some() && bound != Some(self.node) {
                        return Ok(None);
                    }
                    own
                }
                Some(plays) => match bound.filter(|node| plays.has_module(*node)) {
                    Some(node) => {
                        let target = AbsoluteTarget {
                            owner: TargetOwner::Node(node),
                            parameter: parameter.clone(),
                        };
                        standing::absolute(snapshot, reach, &target)?.1
                    }
                    None => Some(Refusal::Unbound),
                },
            };
            refused = refused.or(refusal);
        }
        Ok(Some(refused))
    }
}
