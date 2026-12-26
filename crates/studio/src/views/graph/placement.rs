//! Where cards go when nobody chose a place, and how a view frames them.
use super::{CARD_GAP, Card, GRID_SPACING, MARGIN, NodeId};
use pert_ui::{GeometryError, ViewScale, component::*};
use std::collections::{BTreeMap, BTreeSet};

/// The part of the canvas that a viewport of this size shows.
pub(super) fn visible(view: ViewTransform, size: Size) -> Result<Rect, GeometryError> {
    seen(view, Rect::from_size(size))
}

fn fitting(bounds: Size, size: Size) -> f32 {
    (size.width() / (bounds.width() + 2. * MARGIN))
        .min(size.height() / (bounds.height() + 2. * MARGIN))
}

/// The smallest rectangle around all cards.
fn around(cards: &[Rect]) -> Result<Option<Rect>, GeometryError> {
    let mut bounds: Option<Rect> = None;
    for card in cards {
        bounds = Some(match bounds {
            Some(rect) => rect.union(*card)?,
            None => *card,
        });
    }
    Ok(bounds)
}

/// The view that shows every card, no larger than `most`. The cards keep clear of
/// `map`, which is drawn over the lower right corner.
pub(super) fn framed(
    cards: &[Rect],
    size: Size,
    map: Option<Rect>,
    most: f32,
) -> Result<Option<ViewTransform>, GeometryError> {
    let Some(bounds) = around(cards)? else {
        return Ok(None);
    };
    let inside = |space: Size| {
        let extent = Size::new(bounds.width(), bounds.height())?;
        let scale = ViewScale::new(fitting(extent, space).clamp(ViewScale::MIN.get(), most))?;
        let center = Rect::from_size(space).center();
        let offset = Point::new(
            center.x() - bounds.center().x() * scale.get(),
            center.y() - bounds.center().y() * scale.get(),
        )?;
        Ok::<_, GeometryError>(ViewTransform::new(scale, offset))
    };
    let whole = inside(size)?;
    let Some(map) = map else {
        return Ok(Some(whole));
    };
    let covered = seen(whole, map)?;
    if cards.iter().all(|card| !overlap(*card, covered)) {
        return Ok(Some(whole));
    }
    let beside = inside(Size::new(map.x(), size.height())?)?;
    let above = inside(Size::new(size.width(), map.y())?)?;
    Ok(Some(if beside.scale() > above.scale() {
        beside
    } else {
        above
    }))
}

/// A part of the viewport in canvas coordinates.
fn seen(view: ViewTransform, area: Rect) -> Result<Rect, GeometryError> {
    let top = view.invert(Point::new(area.x(), area.y())?)?;
    let scale = view.scale().get();
    Rect::new(
        top.x(),
        top.y(),
        area.width() / scale,
        area.height() / scale,
    )
}

fn overlap(a: Rect, b: Rect) -> bool {
    let shared = a.intersection(b);
    shared.width() > 0. && shared.height() > 0.
}

/// The view moved no further than needed to show all of `card`. The heading stays
/// in view when the card is larger than the viewport.
pub(super) fn revealed(
    view: ViewTransform,
    size: Size,
    card: Rect,
) -> Result<ViewTransform, GeometryError> {
    let shown = visible(view, size)?;
    if shown.contains_rect(card) {
        return Ok(view);
    }
    let shift = |start: f32, span: f32, from: f32, extent: f32| {
        let end = from + extent + CARD_GAP - (start + span);
        end.max(0.).min(from - CARD_GAP - start)
    };
    let scale = view.scale().get();
    let x = shift(shown.x(), shown.width(), card.x(), card.width());
    let y = shift(shown.y(), shown.height(), card.y(), card.height());
    Ok(ViewTransform::new(
        view.scale(),
        view.offset().offset(-x * scale, -y * scale)?,
    ))
}

/// The part of the window that a canvas has, and the map drawn over it.
#[derive(Clone, Copy)]
pub(super) struct Viewport {
    pub size: Size,
    pub map: Option<Rect>,
}

/// The least space between two cards.
const GAP: f32 = GRID_SPACING;

fn grid_before(at: f32) -> f32 {
    (at / GRID_SPACING).floor() * GRID_SPACING
}
fn grid_after(at: f32) -> f32 {
    (at / GRID_SPACING).ceil() * GRID_SPACING
}

/// The closest point of the painted grid.
pub(super) fn snapped(point: Point) -> Result<Point, GeometryError> {
    let snap = |at: f32| (at / GRID_SPACING).round() * GRID_SPACING;
    Point::new(snap(point.x()), snap(point.y()))
}

/// Whether two cards have the least space between them.
fn clear(a: Rect, b: Rect) -> bool {
    // Positions pass through the saved format, so allow for its rounding.
    let gap = GAP - 0.5;
    a.x() >= b.x() + b.width() + gap
        || b.x() >= a.x() + a.width() + gap
        || a.y() >= b.y() + b.height() + gap
        || b.y() >= a.y() + a.height() + gap
}

/// The grid point closest to `at` where a card of this size is clear of the others.
/// `onward` looks only to the right and below.
pub(super) fn nearest(
    at: Point,
    size: Size,
    others: &[Rect],
    onward: bool,
) -> Result<Point, GeometryError> {
    let at = snapped(at)?;
    let fits = |x, y| {
        let place = Rect::new(x, y, size.width(), size.height())?;
        Ok::<_, GeometryError>(others.iter().all(|other| clear(place, *other)))
    };
    if fits(at.x(), at.y())? {
        return Ok(at);
    }
    let beside = |from: f32, extent: f32, spans: &mut dyn Iterator<Item = (f32, f32)>| {
        let mut places = vec![from];
        for (start, span) in spans {
            places.push(grid_after(start + span + GAP));
            places.push(grid_before(start - GAP - extent));
        }
        places.retain(|place| !onward || *place >= from);
        places
    };
    let columns = beside(
        at.x(),
        size.width(),
        &mut others.iter().map(|o| (o.x(), o.width())),
    );
    let rows = beside(
        at.y(),
        size.height(),
        &mut others.iter().map(|o| (o.y(), o.height())),
    );
    let mut best: Option<(f32, Point)> = None;
    for &x in &columns {
        for &y in &rows {
            let distance = (x - at.x()).hypot(y - at.y());
            if best.is_none_or(|best| distance < best.0) && fits(x, y)? {
                best = Some((distance, Point::new(x, y)?));
            }
        }
    }
    // Past the last card there is always room.
    Ok(best.map_or(at, |best| best.1))
}

/// Cards on the grid with the least space between them. Each stays where it is wanted
/// unless a card above or to the left needs the room.
pub(super) fn separated(cards: &[Card]) -> Result<Vec<(NodeId, Point)>, GeometryError> {
    let mut cards = cards.to_vec();
    let reach = |card: &Card| card.home.x() + card.home.y();
    cards.sort_by(|a, b| reach(a).total_cmp(&reach(b)).then(a.id.cmp(&b.id)));
    let mut taken = Vec::new();
    let mut places = Vec::new();
    for card in cards {
        let at = nearest(card.home, card.size, &taken, true)?;
        taken.push(Rect::new(
            at.x(),
            at.y(),
            card.size.width(),
            card.size.height(),
        )?);
        places.push((card.id, at));
    }
    Ok(places)
}

/// The first place, read from the top left of the view, where a card of this size
/// covers no other card. Right of every card when the view has no such place.
pub(super) fn free_spot(
    view: ViewTransform,
    viewport: Viewport,
    size: Size,
    cards: impl Iterator<Item = Card>,
) -> Result<Point, GeometryError> {
    let corner = view.invert(Point::new(40., 40.)?)?;
    let origin = Point::new(grid_after(corner.x()), grid_after(corner.y()))?;
    let shown = visible(view, viewport.size)?;
    let map = viewport.map.map(|map| seen(view, map));
    let cards = cards
        .map(Card::rect)
        .chain(map)
        .collect::<Result<Vec<_>, _>>()?;
    let after = |start: f32, ends: &mut dyn Iterator<Item = f32>| {
        let mut places: Vec<_> = ends
            .map(|end| grid_after(end + GAP))
            .filter(|place| *place > start)
            .collect();
        places.push(start);
        places.sort_by(f32::total_cmp);
        places
    };
    let columns = after(origin.x(), &mut cards.iter().map(|c| c.x() + c.width()));
    let rows = after(origin.y(), &mut cards.iter().map(|c| c.y() + c.height()));
    for &y in &rows {
        for &x in &columns {
            let place = Rect::new(x, y, size.width(), size.height())?;
            if shown.contains_rect(place) && cards.iter().all(|card| clear(place, *card)) {
                return Point::new(x, y);
            }
        }
    }
    Point::new(columns.last().copied().unwrap_or(origin.x()), origin.y())
}

/// Builds a column for each step of the signal flow. Cards without cables come after or
/// below the others, where no cable passes them, and as many abreast as shows all
/// cards largest in a viewport of this size.
pub(super) fn columns(
    cards: impl Iterator<Item = Card>,
    edges: impl Iterator<Item = (NodeId, NodeId)>,
    viewport: Size,
) -> Result<Vec<(NodeId, Point)>, GeometryError> {
    let edges: Vec<_> = edges.filter(|(from, to)| from != to).collect();
    let joined: BTreeSet<_> = edges.iter().flat_map(|(from, to)| [*from, *to]).collect();
    let (chain, loose): (BTreeMap<_, _>, BTreeMap<_, _>) = cards
        .map(|card| (card.id, card.size))
        .partition(|(id, _)| joined.contains(id));
    let mut chain = Block::columns(&levels(&chain, &edges));
    let loose: Vec<_> = loose.into_iter().collect();
    if !loose.is_empty() {
        let mut best: Option<(f32, Block)> = None;
        for abreast in 1..=loose.len() {
            let block = Block::rows(&loose, abreast);
            for whole in [chain.beside(&block), chain.above(&block)] {
                let scale = whole.scale(viewport)?;
                // Only a clear gain counts, as measured cards vary by a pixel.
                if best.as_ref().is_none_or(|best| scale > best.0 * 1.05) {
                    best = Some((scale, whole));
                }
            }
        }
        if let Some((_, whole)) = best {
            chain = whole;
        }
    }
    (chain.places.into_iter())
        .map(|(id, x, y)| Ok((id, Point::new(MARGIN + x, MARGIN + y)?)))
        .collect()
}

/// Cards placed from a corner at zero, and how far they reach.
#[derive(Clone, Default)]
struct Block {
    places: Vec<(NodeId, f32, f32)>,
    width: f32,
    height: f32,
}

/// Where the next card goes on the grid, at least `gap` after this span.
fn after(span: f32, gap: f32) -> f32 {
    if span > 0. {
        grid_after(span + gap)
    } else {
        0.
    }
}

impl Block {
    fn put(&mut self, (id, size): (NodeId, Size), x: f32, y: f32) {
        self.places.push((id, x, y));
        self.width = self.width.max(x + size.width());
        self.height = self.height.max(y + size.height());
    }
    fn columns(levels: &[Vec<(NodeId, Size)>]) -> Self {
        let mut block = Self::default();
        for level in levels {
            let x = after(block.width, 4. * CARD_GAP);
            let mut y = 0.;
            for &card in level {
                block.put(card, x, y);
                y += after(card.1.height(), 2. * CARD_GAP);
            }
        }
        block
    }
    fn rows(cards: &[(NodeId, Size)], abreast: usize) -> Self {
        let mut block = Self::default();
        for row in cards.chunks(abreast) {
            let y = after(block.height, 2. * CARD_GAP);
            let mut x = 0.;
            for &card in row {
                block.put(card, x, y);
                x += after(card.1.width(), 2. * CARD_GAP);
            }
        }
        block
    }
    fn with(&self, other: &Self, x: f32, y: f32) -> Self {
        let moved = other
            .places
            .iter()
            .map(|(id, at, down)| (*id, at + x, down + y));
        Self {
            places: self.places.iter().copied().chain(moved).collect(),
            width: self.width.max(x + other.width),
            height: self.height.max(y + other.height),
        }
    }
    fn beside(&self, other: &Self) -> Self {
        self.with(other, after(self.width, 4. * CARD_GAP), 0.)
    }
    fn above(&self, other: &Self) -> Self {
        self.with(other, 0., after(self.height, 4. * CARD_GAP))
    }
    fn scale(&self, viewport: Size) -> Result<f32, GeometryError> {
        Ok(fitting(Size::new(self.width, self.height)?, viewport).min(1.))
    }
}

/// Cards by their distance from a source. Stable IDs break ties and feedback cycles,
/// so raising a selected card never changes its place in the result.
fn levels(cards: &BTreeMap<NodeId, Size>, edges: &[(NodeId, NodeId)]) -> Vec<Vec<(NodeId, Size)>> {
    let mut remaining = cards.clone();
    let mut inputs: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();
    for &(from, to) in edges {
        inputs.entry(to).or_default().insert(from);
    }
    let mut levels = Vec::new();
    while let Some(&first) = remaining.keys().next() {
        let mut level: Vec<_> = remaining
            .keys()
            .copied()
            .filter(|id| {
                inputs.get(id).is_none_or(|sources| {
                    sources.iter().all(|source| !remaining.contains_key(source))
                })
            })
            .collect();
        if level.is_empty() {
            level.push(first);
        }
        levels.push(
            (level.into_iter())
                .filter_map(|id| remaining.remove_entry(&id))
                .collect(),
        );
    }
    levels
}

#[cfg(test)]
mod tests;
