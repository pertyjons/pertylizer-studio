//! One toolbar per editor tab. Every view keeps the same order: the selected
//! object, edits, display switches, then links to related views at the far end.
//! Each control needs a sentence of help, so no button is left unexplained.
use pert_ui::{
    ColorRole, Constraints, IconSource, InlineReadout, InlineToggle, Permission, SizeLimits,
    StateOwner, TextOverflow, TextSource, ToolGroup, Tooltip,
    component::{Component, EventContext},
    prelude::*,
};

/// Wide enough for ordinary object names, so the next buttons stay still between
/// them. A longer name takes free space and is shortened to this width before
/// another group leaves the toolbar. The tooltip has the full text.
const CAPTION_WIDTH: f32 = 170.;

/// A toolbar in the making. Groups are separated by dividers.
#[derive(Default)]
pub(crate) struct Tools {
    groups: Vec<ToolGroup>,
    count: usize,
    links: Vec<Element>,
}

impl Tools {
    /// Controls that belong together. They move into the overflow menu together.
    pub(crate) fn group(self, controls: impl IntoIterator<Item = Element>) -> Self {
        self.push(controls, |group| group)
    }
    /// Controls that stay in the toolbar in the narrowest window.
    pub(crate) fn essential(self, controls: impl IntoIterator<Item = Element>) -> Self {
        self.push(controls, ToolGroup::essential)
    }
    /// Essential controls that end with the [`caption`] of the selected object.
    pub(crate) fn subject(
        self,
        controls: impl IntoIterator<Item = Element>,
    ) -> Result<Self, RuntimeError> {
        let width = Length::new(CAPTION_WIDTH)?;
        Ok(self.push(controls, |group| group.essential().shrink_to(width)))
    }
    /// Controls with another way to reach them. They leave a narrow toolbar first.
    pub(crate) fn secondary(self, controls: impl IntoIterator<Item = Element>) -> Self {
        self.push(controls, ToolGroup::collapse_first)
    }
    /// Links to related views, at the far end of every toolbar.
    pub(crate) fn links(mut self, links: impl IntoIterator<Item = Element>) -> Self {
        self.links.extend(links);
        self
    }

    fn push(
        mut self,
        controls: impl IntoIterator<Item = Element>,
        policy: impl FnOnce(ToolGroup) -> ToolGroup,
    ) -> Self {
        let controls: Vec<_> = controls.into_iter().collect();
        // pert-ui refuses an empty group.
        if controls.is_empty() {
            return self;
        }
        if self.count > 0 {
            self.groups
                .push(ToolGroup::separator(format!("divider-{}", self.count)));
        }
        self.groups.push(policy(ToolGroup::new(
            format!("group-{}", self.count),
            controls,
        )));
        self.count += 1;
        self
    }

    pub(crate) fn build(
        mut self,
        ui: &impl StateOwner,
        key: &str,
    ) -> Result<Element, RuntimeError> {
        self.groups.push(ToolGroup::spacer("space"));
        if !self.links.is_empty() {
            self.groups.push(ToolGroup::new("links", self.links));
        }
        let bar = pert_ui::Toolbar::new(ui, self.groups)?;
        Ok(pert_ui::Container::new(bar.key("bar"))
            .background_role(ColorRole::SurfaceContainer)
            .key(key.to_owned()))
    }
}

/// An icon button. `name` is what it is called, `help` what it does.
pub(crate) fn action(
    key: &str,
    icon: impl Into<IconSource>,
    name: impl Into<String>,
    help: impl Into<TextSource>,
    enabled: impl Into<Permission>,
    run: impl FnMut(&mut EventContext) -> Result<(), RuntimeError> + 'static,
) -> Element {
    let button = Button::icon(icon, name.into(), run)
        .enabled(enabled)
        .frameless();
    explained(key, button, help)
}

/// The view's main action, which keeps its caption beside the icon.
pub(crate) fn primary(
    key: &str,
    icon: impl Into<IconSource>,
    name: impl Into<String>,
    help: impl Into<TextSource>,
    run: impl FnMut(&mut EventContext) -> Result<(), RuntimeError> + 'static,
) -> Element {
    let button = Button::new(name.into(), run).leading_icon(icon);
    explained(key, button, help)
}

/// A switch that stays lit while it is on. pert-ui shows its name as help.
pub(crate) fn toggle(
    key: &str,
    value: &Signal<bool>,
    icon: impl Into<IconSource>,
    help: impl Into<TextSource>,
) -> Element {
    InlineToggle::new(value.clone(), help)
        .icon(icon)
        .key(key.to_owned())
}

/// Help for a control that has none of its own.
pub(crate) fn explained(
    key: &str,
    control: impl Component + 'static,
    help: impl Into<TextSource>,
) -> Element {
    Tooltip::new(Element::new(key.to_owned(), control), help).key(format!("{key}-help"))
}

/// The name of the selected object, for [`Tools::subject`].
pub(crate) fn caption(key: &str, text: ReadSignal<String>) -> Result<Element, RuntimeError> {
    let label = Label::new(text.clone()).overflow(TextOverflow::Ellipsis);
    let limits = SizeLimits::new(Size::new(CAPTION_WIDTH, 0.)?, Constraints::default())?;
    let slot = pert_ui::Container::new(label.key(key.to_owned())).size_limits(limits);
    Ok(Tooltip::new(slot.key("slot"), text)
        .key(format!("{key}-help"))
        .with_grow(1))
}

/// A value between buttons that lower and raise it.
pub(crate) fn stepper(
    key: &str,
    icon: impl Into<IconSource>,
    value: ReadSignal<String>,
    widest: &str,
    help: &'static str,
    [less, more]: [Element; 2],
) -> [Element; 3] {
    [less, readout(key, icon, value, widest, help), more]
}

/// A value behind an icon. It keeps the width of `widest` while it changes.
pub(crate) fn readout(
    key: &str,
    icon: impl Into<IconSource>,
    value: ReadSignal<String>,
    widest: &str,
    help: impl Into<TextSource>,
) -> Element {
    let help = help.into();
    let readout = InlineReadout::new(value)
        .leading_icon(icon)
        .width_hint(widest)
        .key(key.to_owned())
        .with_label(help.clone());
    Tooltip::new(readout, help).key(format!("{key}-help"))
}

#[cfg(test)]
mod tests;
