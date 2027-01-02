//! Connects effect-local external sidechain detectors across channels, returns and master.
use super::*;
use perty_project::{
    document::{AudioTap, AudioTapOwner, DetectorSource, TapPosition},
    graph::EffectChain,
    identity::{BusId, ChannelId},
};

pub(super) fn count(values: &[usize]) -> Result<u32> {
    let total = values
        .iter()
        .try_fold(0_usize, |n, v| n.checked_add(*v))
        .ok_or(Fault::Overflow("effect source count"))?;
    u32::try_from(total).map_err(|_| Fault::Overflow("effect source count"))
}

/// Active effects in `chain` configured with an external detector tap.
fn external_detectors(chain: &EffectChain) -> impl Iterator<Item = (NodeId, AudioTap)> + '_ {
    chain
        .active_nodes()
        .filter_map(|node| match node.definition.detector_source() {
            Some(DetectorSource::External(tap)) => Some((node.id, tap)),
            _ => None,
        })
}

/// Count of active external detector edges in `chain`.
pub(in super::super) fn detector_edge_count(chain: &EffectChain) -> usize {
    external_detectors(chain).count()
}

/// Snapshot of every active effect's detector routing across channels, returns and master.
/// Used to ensure any detector routing change triggers a full recompile rather than a
/// stale settings-only exchange that retains outdated cycle-breaking decisions.
pub(in super::super) fn all_detector_sources(
    snapshot: &ProjectSnapshot,
) -> Vec<(NodeId, DetectorSource)> {
    let data = snapshot.document().data();
    data.dsp_effect_chains()
        .flat_map(|(chain, _)| chain.active_nodes())
        .filter_map(|node| {
            node.definition
                .detector_source()
                .map(|source| (node.id, source))
        })
        .collect()
}

/// Whether any active effect on `instance`'s channel or the master listens outside `instance`.
pub(in super::super) fn listens_outside(
    snapshot: &ProjectSnapshot,
    instance: &InstrumentInstance,
) -> bool {
    let own = AudioTapOwner::Channel(instance.channel.id);
    external_detectors(&instance.channel.inserts)
        .chain(external_detectors(
            &snapshot.document().data().master.effects,
        ))
        .any(|(_, tap)| tap.owner != own)
}

/// Where a detector-capable effect sits in the mixer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum DetectorListener {
    Channel(ChannelId),
    Return(BusId),
    Master(BusId),
}

impl DetectorListener {
    fn is_own(self, owner: AudioTapOwner) -> bool {
        match (self, owner) {
            (Self::Channel(a), AudioTapOwner::Channel(b)) => a == b,
            (Self::Return(a) | Self::Master(a), AudioTapOwner::Bus(b)) => a == b,
            _ => false,
        }
    }
}

/// Every active effect node in the project whose external detector reads outside its own chain
/// (and could therefore participate in an inter-strip cycle).
pub(in super::super) fn external_detector_nodes(
    snapshot: &ProjectSnapshot,
) -> Vec<(NodeId, String)> {
    let data = snapshot.document().data();
    let mut nodes = Vec::new();
    for inst in &data.instruments {
        let listener = DetectorListener::Channel(inst.channel.id);
        for (id, tap) in external_detectors(&inst.channel.inserts) {
            if !listener.is_own(tap.owner) {
                nodes.push((id, inst.name.clone()));
            }
        }
    }
    for bus in &data.returns {
        let listener = DetectorListener::Return(bus.id);
        for (id, tap) in external_detectors(&bus.effects) {
            if !listener.is_own(tap.owner) {
                nodes.push((id, bus.metadata.name.clone()));
            }
        }
    }
    for (id, _tap) in external_detectors(&data.master.effects) {
        nodes.push((id, "Master".to_owned()));
    }
    nodes
}

/// Which of an instrument's compressors to connect.
#[derive(Clone, Copy)]
pub(in super::super) enum Detectors {
    Instrument,
    /// Those on the way to the sends of the tracks that share it.
    Sends,
}

/// Shared graph lookup state for wiring external sidechain detectors.
#[derive(Clone, Copy)]
pub(in super::super) struct DetectorWiring<'a> {
    pub snapshot: &'a ProjectSnapshot,
    pub authored: &'a BTreeMap<NodeId, CoreNode>,
    pub derived: &'a BTreeMap<DerivedNodeIdentity, CoreNode>,
    pub unheard: &'a BTreeSet<NodeId>,
}

/// Which external detector taps to wire in a pass.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum DetectorScope {
    All,
    OwnOnly,
    ExternalOnly,
    /// Standalone single-instrument mode: only wire master detectors listening to this
    /// instrument's channel or illegally to master itself (ignoring other strips).
    StandaloneMaster {
        channel: ChannelId,
        master: BusId,
    },
}

impl DetectorScope {
    fn includes(self, listener: DetectorListener, owner: AudioTapOwner) -> bool {
        match self {
            Self::All => true,
            Self::OwnOnly => listener.is_own(owner),
            Self::ExternalOnly => !listener.is_own(owner),
            Self::StandaloneMaster { channel, master } => {
                owner == AudioTapOwner::Channel(channel) || owner == AudioTapOwner::Bus(master)
            }
        }
    }
}

/// The signal that an external detector listens to.
fn detector_source(
    wiring: DetectorWiring<'_>,
    tap: &AudioTap,
    listener: DetectorListener,
) -> Result<CoreNode> {
    let data = wiring.snapshot.document().data();
    let ns = namespace(wiring.snapshot);
    if tap.owner == AudioTapOwner::Bus(data.master.id) {
        return Err(unsupported(
            data.master.id,
            "master sidechain would feed an output back into its own detector",
        ));
    }
    if listener.is_own(tap.owner) && tap.position != TapPosition::PreEffects {
        return Err(match tap.owner {
            AudioTapOwner::Channel(channel) => unsupported(channel, "it listens to its own output"),
            AudioTapOwner::Bus(bus) => unsupported(bus, "it listens to its own output"),
        });
    }
    Ok(match tap.owner {
        AudioTapOwner::Channel(channel) => {
            let source = data
                .instruments
                .iter()
                .find(|other| other.channel.id == channel)
                .ok_or_else(|| unsupported(channel, "sidechain channel source"))?;
            let at_role = |role| -> Result<CoreNode> {
                wiring
                    .derived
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
                TapPosition::PostEffects => {
                    if let Some(last) = source.channel.inserts.last_active_id() {
                        *wiring
                            .authored
                            .get(&last)
                            .ok_or_else(|| unsupported(last, "sidechain terminal insert"))?
                    } else {
                        pre_effects()?
                    }
                }
                TapPosition::PostFader => at_role(DerivedNodeRole::ChannelMix {
                    owner: checked(LogicalChannelIdentity::new(ns, channel.as_u64()))?,
                })?,
            }
        }
        AudioTapOwner::Bus(bus_id) => {
            let bus = data
                .returns
                .iter()
                .find(|other| other.id == bus_id)
                .ok_or_else(|| unsupported(bus_id, "sidechain return bus source"))?;
            let owner = checked(LogicalBusIdentity::new(ns, bus.id.as_u64()))?;
            let at_role = |role| -> Result<CoreNode> {
                wiring
                    .derived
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
                TapPosition::PostEffects => {
                    if let Some(last) = bus.effects.last_active_id() {
                        *wiring
                            .authored
                            .get(&last)
                            .ok_or_else(|| unsupported(last, "sidechain return terminal effect"))?
                    } else {
                        pre_effects()?
                    }
                }
                TapPosition::PostFader => at_role(DerivedNodeRole::ReturnMix { owner })?,
            }
        }
    })
}

impl DetectorWiring<'_> {
    fn connect(
        self,
        mut builder: GraphIrBuilder,
        chain: &EffectChain,
        owner: (DetectorListener, &str),
        selection: (DetectorScope, Detectors),
        dispositions: &mut Vec<Disposition>,
    ) -> Result<GraphIrBuilder> {
        let (listener, label) = owner;
        let (scope, detectors) = selection;
        for (node_id, tap) in external_detectors(chain) {
            if !scope.includes(listener, tap.owner) || self.unheard.contains(&node_id) {
                continue;
            }
            let output = match detector_source(self, &tap, listener) {
                Ok(output) => output,
                Err(fault) => {
                    let what = format!("the sidechain of {label}");
                    note(
                        dispositions,
                        Disposition::left_out(self.snapshot, &what, &fault),
                    );
                    continue;
                }
            };
            let targets = match detectors {
                Detectors::Instrument => vec![
                    *self
                        .authored
                        .get(&node_id)
                        .ok_or_else(|| unsupported(node_id, "sidechain detector"))?,
                ],
                Detectors::Sends => send_chains::inserts(self.snapshot, self.derived, node_id)?,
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
}

/// Connects external detectors on an instrument's channel chain (either its own
/// strip or the send copies for shared-instrument tracks).
pub(in super::super) fn connect_instrument_detectors(
    builder: GraphIrBuilder,
    wiring: DetectorWiring<'_>,
    instance: &InstrumentInstance,
    detectors: Detectors,
    scope: DetectorScope,
    dispositions: &mut Vec<Disposition>,
) -> Result<GraphIrBuilder> {
    wiring.connect(
        builder,
        &instance.channel.inserts,
        (
            DetectorListener::Channel(instance.channel.id),
            &instance.name,
        ),
        (scope, detectors),
        dispositions,
    )
}

/// Connects external detectors on a return bus or master effect chain.
pub(in super::super) fn connect_chain_detectors(
    builder: GraphIrBuilder,
    wiring: DetectorWiring<'_>,
    chain: &EffectChain,
    listener: DetectorListener,
    label: &str,
    dispositions: &mut Vec<Disposition>,
) -> Result<GraphIrBuilder> {
    wiring.connect(
        builder,
        chain,
        (listener, label),
        (DetectorScope::All, Detectors::Instrument),
        dispositions,
    )
}

/// Connects master detectors that can resolve during standalone single-instrument lowering.
pub(in super::super) fn connect_standalone_master_detectors(
    builder: GraphIrBuilder,
    wiring: DetectorWiring<'_>,
    channel: ChannelId,
    dispositions: &mut Vec<Disposition>,
) -> Result<GraphIrBuilder> {
    let master = &wiring.snapshot.document().data().master;
    wiring.connect(
        builder,
        &master.effects,
        (DetectorListener::Master(master.id), "Master"),
        (
            DetectorScope::StandaloneMaster {
                channel,
                master: master.id,
            },
            Detectors::Instrument,
        ),
        dispositions,
    )
}
