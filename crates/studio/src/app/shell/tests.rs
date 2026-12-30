use super::*;
use perty_project::transport::MeterChange;

#[test]
fn the_position_follows_the_meter() -> Result<(), Box<dyn std::error::Error>> {
    let meter = |beats: u16, unit: u16| -> Result<Meter, Box<dyn std::error::Error>> {
        Ok(Meter {
            numerator: beats.try_into()?,
            denominator: unit.try_into()?,
        })
    };
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let mut transport = song.core.snapshot().document().data().transport.clone();
    transport.default_meter = meter(3, 4)?;
    transport.meter_changes = vec![MeterChange {
        at: SongTick::new(6 * 960),
        meter: meter(6, 8)?,
    }];
    for (tick, shown) in [
        (0, "001:01"),
        (2 * 960, "001:03"),
        (3 * 960, "002:01"),
        (6 * 960, "003:01"),
        (6 * 960 + 480, "003:02"),
        (9 * 960, "004:01"),
    ] {
        assert_eq!(bar_and_beat(&transport, SongTick::new(tick)), shown);
    }
    transport.default_meter = meter(4, 4)?;
    transport.meter_changes.clear();
    assert_eq!(bar_and_beat(&transport, SongTick::new(7 * 960)), "002:04");
    Ok(())
}
