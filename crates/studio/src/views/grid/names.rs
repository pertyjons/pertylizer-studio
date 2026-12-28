//! One address vocabulary for routing links, the palette and the canvas.
use super::*;
use perty_project::{authoring::presentation::node_title, identity::EdgeId};

pub(crate) fn title(id: NodeId, source: GridSource<'_>) -> Result<String, Error> {
    Ok(node_title(source.short_name()?, id))
}

pub(crate) struct Route {
    pub edge: EdgeId,
    pub from: NodeId,
    pub to: NodeId,
    pub label: String,
}
/// The module titles, and what their cards call each socket.
pub(crate) struct Names {
    titles: BTreeMap<NodeId, String>,
    sockets: BTreeMap<NodeId, Vec<Socket>>,
}
impl Names {
    pub fn new(grid: Grid<'_>) -> Result<Self, Error> {
        let mut names = Self {
            titles: BTreeMap::new(),
            sockets: BTreeMap::new(),
        };
        for (id, source) in grid.nodes() {
            names.titles.insert(id, title(id, source)?);
            let sockets = ModuleSpec::grid(id, source)?.kind.sockets()?;
            names.sockets.insert(id, sockets);
        }
        Ok(names)
    }
    pub fn into_nodes(self) -> impl Iterator<Item = (NodeId, String)> {
        self.titles.into_iter()
    }
    pub fn node(&self, id: NodeId) -> Result<&str, Error> {
        self.titles
            .get(&id)
            .map(String::as_str)
            .ok_or_else(|| "Unknown grid module".into())
    }
    /// A socket's name on its card, or its key when the type does not declare it.
    fn socket<'a>(&self, id: NodeId, direction: PortDirection, key: &'a str) -> &'a str {
        (self.sockets.get(&id).into_iter().flatten())
            .find(|socket| socket.port.direction == direction && socket.name == key)
            .and_then(|socket| socket.text)
            .map_or(key, |text| text.short_name)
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
                        NoteInput::Control(key) => {
                            self.socket(e.to, PortDirection::Input, key.as_str())
                        }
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
                            self.socket(e.from.node, PortDirection::Output, e.from.port.as_str()),
                            self.node(e.to.node)?,
                            self.socket(e.to.node, PortDirection::Input, e.to.port.as_str())
                        ),
                    })
                })
                .collect(),
        }
    }
}
