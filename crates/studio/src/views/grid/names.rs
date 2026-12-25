//! One address vocabulary for routing links, the palette and the canvas.
use super::*;
use perty_project::{
    authoring::presentation::node_title, identity::EdgeId, mod_grid::ModGridConfig,
};

pub(crate) fn short_name(source: GridSource<'_>) -> Result<&'static str, Error> {
    match source {
        GridSource::Mod(ModGridConfig::Module { definition, .. }) => {
            Ok(module::ModuleType::of(definition)?
                .info
                .map_or("Module", |m| m.short_name))
        }
        _ => Ok(source.info()?.short_name),
    }
}
pub(crate) fn title(id: NodeId, source: GridSource<'_>) -> Result<String, Error> {
    Ok(node_title(short_name(source)?, id))
}

pub(crate) struct Route {
    pub edge: EdgeId,
    pub from: NodeId,
    pub to: NodeId,
    pub label: String,
}
pub(crate) struct Names(BTreeMap<NodeId, String>);
impl Names {
    pub fn new(grid: Grid<'_>) -> Result<Self, Error> {
        grid.nodes()
            .into_iter()
            .map(|(id, source)| Ok((id, title(id, source)?)))
            .collect::<Result<_, _>>()
            .map(Self)
    }
    pub fn into_nodes(self) -> impl Iterator<Item = (NodeId, String)> {
        self.0.into_iter()
    }
    pub fn node(&self, id: NodeId) -> Result<&str, Error> {
        self.0
            .get(&id)
            .map(String::as_str)
            .ok_or_else(|| "Unknown grid module".into())
    }
    pub fn routes(&self, grid: Grid<'_>) -> Result<Vec<Route>, Error> {
        match grid {
            Grid::Notes(g) => g
                .edges
                .iter()
                .map(|e| {
                    let signal = match e.signal {
                        NoteSignal::Notes => "Notes",
                        NoteSignal::Gate => "Gate",
                        NoteSignal::Value => "Value",
                    };
                    let input = match &e.input {
                        NoteInput::Notes => "",
                        NoteInput::Control(key) => key.as_str(),
                    };
                    Ok(Route {
                        edge: e.id,
                        from: e.from,
                        to: e.to,
                        label: format!(
                            "{} → {} · {signal} {input}",
                            self.node(e.from)?,
                            self.node(e.to)?
                        )
                        .trim_end()
                        .to_owned(),
                    })
                })
                .collect(),
            Grid::Mod(g) => g
                .edges
                .iter()
                .map(|e| {
                    Ok(Route {
                        edge: e.id,
                        from: e.from.node,
                        to: e.to.node,
                        label: format!(
                            "{} {} → {} {}",
                            self.node(e.from.node)?,
                            e.from.port.as_str(),
                            self.node(e.to.node)?,
                            e.to.port.as_str()
                        ),
                    })
                })
                .collect(),
        }
    }
}
