//! Display names shared by patch cards, Inspector routing and the cable picker.
use crate::{document::Error, views::module::ModuleType};
use perty_project::{
    authoring::presentation::{PortDirection, socket_key},
    graph::{GraphDefinition, GraphEndpoint, GraphNode, NodeDefinition},
    identity::NodeId,
};
use std::collections::BTreeMap;
fn title(key: &str) -> String {
    let words = key.replace('_', " ");
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

/// Each node's display name and native variant, and the names of the Scripts in Mod Matrix
/// rows.
#[derive(Clone)]
pub(crate) struct PatchNames(
    BTreeMap<NodeId, (String, ModuleType)>,
    BTreeMap<NodeId, String>,
);
impl PatchNames {
    pub fn new<'a>(nodes: impl IntoIterator<Item = &'a GraphNode>) -> Result<Self, Error> {
        let mut names = BTreeMap::new();
        let mut occurrences = BTreeMap::new();
        let mut scripts = BTreeMap::new();
        for node in nodes {
            let kind = ModuleType::of(&node.definition)?;
            let number = occurrences.entry(kind.variant().to_owned()).or_insert(0);
            *number += 1;
            let caption = kind
                .info
                .map_or_else(|| title(kind.variant()), |m| m.short_name.to_owned());
            let name = format!("{caption} {number}");
            if let NodeDefinition::ModMatrix(matrix) = &node.definition {
                scripts.extend(matrix.slots().iter().filter_map(|slot| {
                    let row = slot.position.as_u16() + 1;
                    Some((slot.script.as_ref()?.id(), format!("{name} · Slot {row}")))
                }));
            }
            names.insert(node.id, (name, kind));
        }
        Ok(Self(names, scripts))
    }
    /// Resolve the display metadata shared by the canvas and Inspector.
    /// Script and matrix source eligibility still use their own contracts.
    pub fn for_patch<'a>(
        voice: &'a GraphDefinition,
        inserts: impl IntoIterator<Item = &'a GraphNode>,
    ) -> Result<Self, Error> {
        let mut names = Self::new(voice.nodes.iter().chain(inserts))?;
        for mixer in perty_project::voice_signals::control_mixers(voice) {
            let (_, kind) = names.0.get_mut(&mixer).ok_or("Missing mixer")?;
            for port in &mut kind.ports {
                port.signal = crate::views::ports::Signal::Control;
                port.domain = "control";
                if port.direction == PortDirection::Output {
                    port.name = "Control output";
                }
            }
        }
        Ok(names)
    }
    pub fn kind(&self, id: NodeId) -> Option<&ModuleType> {
        self.0.get(&id).map(|(_, kind)| kind)
    }
    pub fn module(&self, id: NodeId) -> Result<&str, Error> {
        self.0
            .get(&id)
            .map(|(name, _)| name)
            .or_else(|| self.1.get(&id))
            .map(String::as_str)
            .ok_or_else(|| "Unknown module in patch".into())
    }
    pub fn connection(&self, from: &GraphEndpoint, to: &GraphEndpoint) -> Result<String, Error> {
        let endpoint = |ep: &GraphEndpoint, direction| -> Result<String, Error> {
            let (name, kind) = self.0.get(&ep.node).ok_or("Unknown cable endpoint")?;
            let key = socket_key(ep.port.as_str());
            Ok(format!(
                "{name} · {}",
                kind.ports
                    .iter()
                    .find(|p| p.key == key && p.direction == direction)
                    .map_or(key, |p| p.short_name)
            ))
        };
        Ok(format!(
            "{} → {}",
            endpoint(from, PortDirection::Output)?,
            endpoint(to, PortDirection::Input)?
        ))
    }
}
