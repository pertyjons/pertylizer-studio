//! Automatic places and framing, without a window.
use super::*;

type Checked = Result<(), Box<dyn std::error::Error>>;

fn card(
    id: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> Result<Card, Box<dyn std::error::Error>> {
    Ok(Card {
        id: NodeId::try_from(id)?,
        home: Point::new(x, y)?,
        position: Point::new(x, y)?,
        size: Size::new(width, height)?,
    })
}
#[test]
fn new_cards_never_cover_others_and_come_into_view() -> Checked {
    let viewport = Size::new(1000., 600.)?;
    let space = Viewport {
        size: viewport,
        map: None,
    };
    let mut view = ViewTransform::IDENTITY;
    let mut cards = vec![
        card(1, 24., 24., 300., 200.)?,
        card(2, 24., 236., 420., 200.)?,
    ];
    for id in 3..20 {
        let size = Size::new(280., 180.)?;
        let position = free_spot(view, space, size, cards.iter().copied())?;
        let added = Card {
            home: position,
            id: NodeId::try_from(id)?,
            position,
            size,
        };
        for other in &cards {
            let shared = added.rect()?.intersection(other.rect()?);
            assert!(
                shared.width() == 0. || shared.height() == 0.,
                "{added:?} {other:?}"
            );
        }
        view = revealed(view, viewport, added.rect()?)?;
        assert!(
            visible(view, viewport)?.contains_rect(added.rect()?),
            "{added:?}"
        );
        cards.push(added);
    }
    // The view stays when there is room for the card in it.
    let still = revealed(view, viewport, cards[cards.len() - 1].rect()?)?;
    assert_eq!(still, view);
    Ok(())
}

#[test]
fn framing_shows_everything_beside_the_map_and_never_enlarges() -> Checked {
    let viewport = Size::new(900., 500.)?;
    let map = Rect::new(700., 380., 190., 110.)?;
    for (width, height) in [(200., 100.), (4000., 300.), (600., 9000.), (900., 500.)] {
        let bounds = Rect::new(-350., 70., width, height)?;
        let view = framed(&[bounds], viewport, Some(map), 1.)?.ok_or("view")?;
        assert!(visible(view, viewport)?.contains_rect(bounds));
        assert!(!overlap(seen(view, map)?, bounds), "{width} x {height}");
        assert!(view.scale().get() <= 1.);
    }
    assert!(framed(&[], viewport, None, 1.)?.is_none());
    Ok(())
}

#[test]
fn cards_without_cables_stay_out_of_the_chain() -> Checked {
    let cards = (1..=8)
        .map(|id| card(id, 0., 0., 200., 150.))
        .collect::<Result<Vec<_>, _>>()?;
    // The chain 1 → 5 → 3, with a loop back to the start.
    let id = |id: u64| NodeId::try_from(id);
    let edges = [(id(1)?, id(5)?), (id(5)?, id(3)?), (id(3)?, id(3)?)];
    for viewport in [Size::ZERO, Size::new(1000., 400.)?, Size::new(300., 900.)?] {
        let places = columns(cards.iter().copied(), edges.into_iter(), viewport)?;
        assert_eq!(places.len(), cards.len());
        let (chain, loose) = places.split_at(3);
        assert_eq!(
            [chain[0].0, chain[1].0, chain[2].0],
            [id(1)?, id(5)?, id(3)?]
        );
        assert!(chain.windows(2).all(|pair| pair[0].1.x() < pair[1].1.x()));
        let end = chain[2].1.x() + 200.;
        for (_, at) in loose {
            assert!(
                at.x() > end || at.y() > MARGIN + 150.,
                "{at:?} at {viewport:?}"
            );
        }
    }
    Ok(())
}

fn placed(cards: &[Card]) -> Result<Vec<Rect>, Box<dyn std::error::Error>> {
    let places = separated(cards)?;
    let mut rects = Vec::new();
    for card in cards {
        let at = places.iter().find(|p| p.0 == card.id).ok_or("place")?.1;
        assert_eq!(snapped(at)?, at);
        rects.push(Rect::new(
            at.x(),
            at.y(),
            card.size.width(),
            card.size.height(),
        )?);
    }
    for (at, rect) in rects.iter().enumerate() {
        assert!(
            rects[..at].iter().all(|other| clear(*rect, *other)),
            "{rects:?}"
        );
    }
    Ok(rects)
}

#[test]
fn larger_cards_move_their_neighbours_and_give_the_room_back() -> Checked {
    // A filter wider than its column, an amplifier after it and an envelope below.
    let mut cards = [
        card(1, 24., 24., 440., 280.)?,
        card(2, 450., 24., 280., 170.)?,
        card(3, 744., 24., 270., 230.)?,
        card(4, 48., 312., 410., 340.)?,
    ];
    let wide = placed(&cards)?;
    assert_eq!((wide[0].x(), wide[0].y()), (24., 24.));
    assert!(wide[1].x() >= 488. && wide[1].y() == 24.);
    assert!(wide[2].x() > wide[1].x() && wide[3].y() > 304.);
    let before = placed(&cards)?;
    cards[0].size = Size::new(440., 420.)?;
    assert!(placed(&cards)?[3].y() > before[3].y());
    cards[0].size = Size::new(440., 280.)?;
    assert_eq!(placed(&cards)?, before);
    Ok(())
}

#[test]
fn a_card_dropped_on_another_goes_to_the_closest_free_place() -> Checked {
    let other = Rect::new(240., 240., 200., 100.)?;
    let size = Size::new(100., 100.)?;
    let drop = |x, y| nearest(Point::new(x, y)?, size, &[other], false);
    assert_eq!(drop(20., 30.)?, Point::new(24., 24.)?);
    // Left, right and below, a whole cell away or more.
    assert_eq!(drop(170., 250.)?, Point::new(96., 240.)?);
    assert_eq!(drop(430., 240.)?, Point::new(480., 240.)?);
    assert_eq!(drop(300., 330.)?, Point::new(312., 384.)?);
    Ok(())
}
