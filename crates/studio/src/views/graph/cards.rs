//! One socket inventory drives cable endpoints, badges, cards and Inspector rows.
use super::*;
use crate::{
    document::Error,
    views::{
        module::{self, Socket},
        module_frame::Chrome,
        outline::{ModuleNavigation, PortLinks},
        ports::{Signal, SocketIndex, socket_key},
    },
};
use perty_project::authoring::presentation::Category;

/// The socket a cable end lands on, added when the type does not declare it.
pub(in crate::views) fn land(
    sockets: &mut Vec<Socket>,
    name: &str,
    side: PortDirection,
    signal: Signal,
) -> Result<Port, Error> {
    if let Some(socket) = sockets
        .iter()
        .find(|s| s.name == name && s.port.direction == side)
    {
        return Ok(socket.port);
    }
    let port = Port {
        direction: side,
        id: SocketIndex::try_from(sockets.len())?,
        signal,
    };
    sockets.push(Socket {
        name: name.to_owned(),
        port,
        text: None,
    });
    Ok(port)
}

impl Scene {
    fn attached(&self, endpoint: Endpoint) -> impl Iterator<Item = &Cable> {
        self.cables
            .iter()
            .filter(move |c| c.from == endpoint || c.to == endpoint)
    }

    pub(in crate::views) fn links(
        &self,
        id: NodeId,
        sockets: &[Socket],
        navigation: &ModuleNavigation,
        category: impl Fn(NodeId) -> Option<Category>,
    ) -> module::Links {
        let mut links = module::Links {
            mixer: navigation.mixer.clone(),
            ..module::Links::default()
        };
        for socket in sockets {
            let Some(field) = socket.text.and_then(|t| t.parameter) else {
                continue;
            };
            let incoming = self
                .attached(Endpoint::new(id, socket.port))
                .collect::<Vec<_>>();
            if incoming.is_empty() {
                continue;
            }
            let sources = |wanted| {
                incoming
                    .iter()
                    .any(|c| category(c.from.module) == Some(wanted))
            };
            links.cables.push((
                field.trim_start_matches('/').to_owned(),
                PortLinks {
                    edges: incoming.iter().map(|c| c.id).collect(),
                    from_envelope: sources(Category::Envelope),
                    from_modulator: sources(Category::Modulator),
                    node: id,
                    navigation: navigation.clone(),
                },
            ));
        }
        links
    }

    pub(in crate::views) fn frame(
        &mut self,
        ui: &mut pert_ui::Runtime,
        id: NodeId,
        chrome: Chrome,
        panel: module::ModulePanel,
        sockets: &[Socket],
    ) -> Result<ModuleFrame, Error> {
        let key = selection_key(id);
        self.modules.add(&key, panel.title, chrome.icon.clone());
        let connections = format!("{key}/connections");
        let params = format!("{key}/parameters");
        let mut shown = Vec::new();
        for socket in sockets {
            let row = format!(
                "{connections}/{}",
                socket_key(socket.port.direction, &socket.name)
            );
            let count = self.attached(Endpoint::new(id, socket.port)).count();
            self.modules.detail(&connections, &row, socket.row(count));
            shown.push(socket.shown(count));
        }
        for (field, content) in panel.fields {
            self.modules
                .detail(&params, &format!("{params}/{field}"), content);
        }
        Ok(ModuleFrame::new(ui, chrome, panel.content, &shown)?)
    }
}
