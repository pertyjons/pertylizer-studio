//! Deliberate mistakes, because an empty list proves nothing by itself.
use super::*;
use pert_ui::{
    Button, Label, Rect, ScrollArea, Size, TextOverflow, Viewport, component::*,
    host::HostIntegration, prelude::*,
};

/// Puts each child exactly where it is told, however wrong that is.
struct Fixed(Vec<(Element, [f32; 4])>, Vec<[f32; 4]>, [f32; 2]);

impl Component for Fixed {
    fn take_children(&mut self) -> Vec<Element> {
        let (children, places) = std::mem::take(&mut self.0).into_iter().unzip();
        self.1 = places;
        children
    }
    fn update(&mut self, _: &mut UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn measure(&self, cx: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        for (at, [_, _, w, h]) in self.1.iter().enumerate() {
            cx.measure(at, Constraints::bounded(Size::new(*w, *h)?))?;
        }
        Ok(Size::new(self.2[0], self.2[1])?)
    }
    fn clips_children(&self) -> bool {
        true
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, _: Size) -> Result<(), RuntimeError> {
        for (at, [x, y, w, h]) in self.1.iter().enumerate() {
            cx.place(at, Rect::new(*x, *y, *w, *h)?)?;
        }
        Ok(())
    }
}

fn button(key: &str) -> Element {
    Button::new(key, |_| Ok(())).key(key)
}

fn found(children: Vec<(Element, [f32; 4])>) -> Result<Vec<(String, String)>, RuntimeError> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(400., 300., 1.)?)?;
    ui.mount_tree(Element::new(
        "fixed",
        Fixed(children, Vec::new(), [400., 300.]),
    ))?;
    ui.flush_windows(ui.now())?;
    let answer = describe(&ui.inspect().components);
    let listed = |kind: &str| -> Vec<(String, String)> {
        let entries = answer[kind].as_array().into_iter().flatten();
        entries
            .filter_map(|entry| Some((kind.to_owned(), entry["key"].as_str()?.to_owned())))
            .collect()
    };
    Ok([listed("cut_off"), listed("shortened")].concat())
}

fn has(found: &[(String, String)], code: &str, keys: &str) -> bool {
    found.iter().any(|(c, k)| c == code && k == keys)
}

#[test]
fn deliberate_mistakes_are_found() -> Result<(), RuntimeError> {
    let good = found(vec![
        (button("one"), [0., 0., 80., 30.]),
        (button("two"), [0., 40., 80., 30.]),
    ])?;
    assert!(good.is_empty(), "{good:?}");

    let cut = found(vec![
        (button("half"), [360., 0., 80., 30.]),
        (button("gone"), [0., 320., 80., 30.]),
    ])?;
    assert!(has(&cut, "cut_off", "half"), "{cut:?}");
    assert!(has(&cut, "cut_off", "gone"), "{cut:?}");

    let label = Label::new("A long name that needs far more room")
        .overflow(TextOverflow::Ellipsis)
        .key("name");
    let short = found(vec![(label, [0., 0., 60., 20.])])?;
    assert!(has(&short, "shortened", "name"), "{short:?}");
    Ok(())
}

#[test]
fn what_no_scrolling_can_show_is_cut_off() -> Result<(), RuntimeError> {
    // The box cuts off half of the button wherever the list is scrolled.
    let places = vec![(button("half"), [60., 0., 80., 30.])];
    let narrow = Element::new("narrow", Fixed(places, Vec::new(), [100., 400.]));
    // The list stretches its content, but not what that places.
    let places = vec![(narrow, [0., 0., 100., 400.])];
    let narrow = Element::new("content", Fixed(places, Vec::new(), [200., 400.]));
    let list = ScrollArea::new(narrow).key("list");
    let found = found(vec![(list, [0., 0., 200., 100.])])?;
    assert!(has(&found, "cut_off", "half"), "{found:?}");
    Ok(())
}

#[test]
fn what_scrolls_into_view_is_not_cut_off() -> Result<(), RuntimeError> {
    let rows = Column::new((0..20).map(|at| button(&format!("row-{at}")))).key("rows");
    let list = ScrollArea::new(rows).key("list");
    let found = found(vec![(list, [0., 0., 200., 100.])])?;
    assert!(
        !found.iter().any(|(code, _)| code == "cut_off"),
        "{found:?}"
    );
    Ok(())
}
