//! Connects external sidechain detectors.
use super::*;

pub(super) fn count(values: &[usize]) -> Result<u32> {
    let total = values
        .iter()
        .try_fold(0_usize, |n, v| n.checked_add(*v))
        .ok_or(Fault::Overflow("effect source count"))?;
    u32::try_from(total).map_err(|_| Fault::Overflow("effect source count"))
}

fn external_compressors(instance: &InstrumentInstance) -> impl Iterator<Item = NodeId> + '_ {
    instance.channel.inserts.nodes.iter().filter_map(|node| {
        matches!(&node.definition, NodeDefinition::Compressor(settings) if settings.sidechain_enabled)
            .then_some(node.id)
    })
}

/// Whether a compressor of the instrument listens to something outside it.
pub(in super::super) fn listens_outside(instance: &InstrumentInstance) -> bool {
    let own = perty_project::document::AudioTapOwner::Channel(instance.channel.id);
    detector_edge_count(instance) > 0
        && (instance.performance.sidechain.as_ref()).is_some_and(|tap| tap.owner != own)
}

pub(in super::super) fn detector_edge_count(instance: &InstrumentInstance) -> usize {
    if instance.performance.sidechain.is_some() {
        external_compressors(instance).count()
    } else {
        0
    }
}

/// Which of an instrument's compressors to connect.
#[derive(Clone, Copy)]
pub(in super::super) enum Detectors {
    Instrument,
    /// Those on the way to the sends of the tracks that share it.
    Sends,
}

/// The signal that an external detector listens to.
fn detector_source(
    snapshot: &ProjectSnapshot,
    tap: &perty_project::document::AudioTap,
    listener: perty_project::identity::ChannelId,
    authored: &BTreeMap<NodeId, CoreNode>,
    derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
) -> Result<CoreNode> {
    use perty_project::document::{AudioTapOwner, TapPosition};
    let ns = namespace(snapshot);
    Ok(match tap.owner {
        AudioTapOwner::Channel(channel)
            if channel == listener && tap.position != TapPosition::PreEffects =>
        {
            return Err(unsupported(channel, "it listens to its own output"));
        }
        AudioTapOwner::Channel(channel) => {
            let source = snapshot
                .document()
                .data()
                .instruments
                .iter()
                .find(|other| other.channel.id == channel)
                .ok_or_else(|| unsupported(channel, "sidechain channel source"))?;
            let at_role = |role| -> Result<CoreNode> {
                derived
                    .get(&checked(DerivedNodeIdentity::new(role))?)
                    .copied()
                    .ok_or_else(|| {
                        unsupported(channel, "sidechain channel outside the compiled graph")
                    })
            };
            let pre_effects = || -> Result<CoreNode> {
                at_role(DerivedNodeRole::InstanceTrim {
                    owner: checked(LogicalInstrumentIdentity::new(ns, source.id.as_u64()))?,
                })
            };
            match tap.position {
                TapPosition::PreEffects => pre_effects()?,
                TapPosition::PostEffects | TapPosition::PreFader => {
                    if let Some(last) = source.channel.insert_order.last() {
                        *authored
                            .get(last)
                            .ok_or_else(|| unsupported(*last, "sidechain terminal insert"))?
                    } else {
                        pre_effects()?
                    }
                }
                TapPosition::PostFader => at_role(DerivedNodeRole::ChannelMix {
                    owner: checked(LogicalChannelIdentity::new(ns, channel.as_u64()))?,
                })?,
            }
        }
        AudioTapOwner::Bus(bus) if bus == snapshot.document().data().master.id => {
            return Err(unsupported(
                bus,
                "master sidechain would feed an instrument output back into its own detector",
            ));
        }
        AudioTapOwner::Bus(bus_id) => {
            let bus = snapshot
                .document()
                .data()
                .returns
                .iter()
                .find(|other| other.id == bus_id)
                .ok_or_else(|| unsupported(bus_id, "sidechain return bus source"))?;
            let owner = checked(LogicalBusIdentity::new(ns, bus.id.as_u64()))?;
            let at_role = |role| -> Result<CoreNode> {
                derived
                    .get(&checked(DerivedNodeIdentity::new(role))?)
                    .copied()
                    .ok_or_else(|| {
                        unsupported(bus_id, "sidechain return bus outside the compiled graph")
                    })
            };
            let pre_effects =
                || -> Result<CoreNode> { at_role(DerivedNodeRole::ReturnInputSum { owner }) };
            match tap.position {
                TapPosition::PreEffects => pre_effects()?,
                TapPosition::PostEffects | TapPosition::PreFader => {
                    if let Some(last) = bus.effect_order.last() {
                        *authored
                            .get(last)
                            .ok_or_else(|| unsupported(*last, "sidechain return terminal effect"))?
                    } else {
                        pre_effects()?
                    }
                }
                TapPosition::PostFader => at_role(DerivedNodeRole::ReturnMix { owner })?,
            }
        }
    })
}

/// A source that does not play leaves the detectors unconnected.
pub(in super::super) fn connect_detectors(
    mut builder: GraphIrBuilder,
    snapshot: &ProjectSnapshot,
    instance: &InstrumentInstance,
    authored: &BTreeMap<NodeId, CoreNode>,
    derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
    detectors: Detectors,
    dispositions: &mut Vec<Disposition>,
) -> Result<GraphIrBuilder> {
    let Some(tap) = &instance.performance.sidechain else {
        return Ok(builder);
    };
    if external_compressors(instance).next().is_none() {
        return Ok(builder);
    }
    let output = match detector_source(snapshot, tap, instance.channel.id, authored, derived) {
        Ok(output) => output,
        Err(fault) => {
            let what = format!("the sidechain of {}", instance.name);
            note(dispositions, Disposition::left_out(snapshot, &what, &fault));
            return Ok(builder);
        }
    };
    for compressor in external_compressors(instance) {
        let targets = match detectors {
            Detectors::Instrument => vec![
                *authored
                    .get(&compressor)
                    .ok_or_else(|| unsupported(compressor, "sidechain detector"))?,
            ],
            Detectors::Sends => send_chains::inserts(snapshot, derived, compressor)?,
        };
        for target in targets {
            builder = builder.connect(
                (output, PortId::FIRST),
                (target, PortId::new(1)),
                SignalDomain::Audio,
            );
        }
    }
    Ok(builder)
}
