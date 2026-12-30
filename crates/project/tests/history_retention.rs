//! EVD-0029: actual requested bytes across cold Application history lifetimes.
#[path = "support/history_retention_fixture.rs"]
mod fixture;

use allocation_counter::{AllocationInfo, measure};
use fixture::FixtureNoteCount;
use perty_core::midi::MidiNote;
use perty_project::{
    assets::SourceFrameCount,
    authoring::{
        operations::{ApplicationCore, HistoryDirection, HistoryUnitCount},
        revision::ProjectSnapshot,
    },
};
use serde::Serialize;

// Primitive fields are experiment output encoding, not Application domain APIs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    phase: &'static str,
    retained_bytes: u64,
    peak_bytes: u64,
    allocated_bytes: u64,
    allocations: u64,
    history_units: usize,
    history_position: usize,
    visible_assets: usize,
}
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct Case {
    notes: usize,
    transactions: usize,
    pcm_frames: u64,
    observations: [Observation; 11],
}
#[derive(Default)]
struct Owners {
    core: Option<ApplicationCore>,
    pin: Option<ProjectSnapshot>,
}
#[derive(Default)]
struct Ledger {
    retained: i64,
    allocated: u64,
}
impl Ledger {
    fn phase(
        &mut self,
        owners: &mut Owners,
        phase: &'static str,
        action: impl FnOnce(&mut Owners),
    ) -> Observation {
        let entry = u64::try_from(self.retained).unwrap();
        let info = measure(|| action(owners));
        self.retained = self.retained.checked_add(info.bytes_current).unwrap();
        self.allocated = self.allocated.checked_add(info.bytes_total).unwrap();
        let core = owners.core.as_ref();
        Observation {
            phase,
            retained_bytes: u64::try_from(self.retained).unwrap(),
            peak_bytes: entry.checked_add(info.bytes_max).unwrap(),
            allocated_bytes: info.bytes_total,
            allocations: info.count_total,
            history_units: core.map_or(0, |core| core.history().len()),
            history_position: core.map_or(0, |core| core.history_position().get()),
            visible_assets: core.map_or(0, |core| core.snapshot().assets().iter().count()),
        }
    }
    fn check(&self, outer: AllocationInfo) {
        assert_eq!(
            self.retained, 0,
            "tracked owners did not release their backing"
        );
        assert_eq!(outer.bytes_current, 0, "lifecycle leaked requested bytes");
        assert_eq!(outer.count_current, 0, "lifecycle leaked allocations");
        assert_eq!(
            outer.bytes_total, self.allocated,
            "allocation outside a measured phase"
        );
    }
}
fn run_case(
    notes: FixtureNoteCount,
    transactions: HistoryUnitCount,
    frames: Option<SourceFrameCount>,
) -> Case {
    let mut owners = Owners::default();
    let mut ledger = Ledger::default();
    let mut rows = [Observation::default(); 11];
    let outer = measure(|| {
        rows[0] = ledger.phase(&mut owners, "open", |owners| {
            owners.core = Some(fixture::open(notes, frames));
        });
        rows[1] = ledger.phase(&mut owners, "append", |owners| {
            for step in 0..transactions.get() {
                fixture::pitch(
                    owners.core.as_mut().unwrap(),
                    MidiNote::new(if step % 2 == 0 { 61 } else { 62 }).unwrap(),
                );
            }
        });
        rows[2] = ledger.phase(&mut owners, "undo_all", |owners| {
            fixture::travel(
                owners.core.as_mut().unwrap(),
                HistoryDirection::Undo,
                transactions,
            );
        });
        rows[3] = ledger.phase(&mut owners, "redo_all", |owners| {
            fixture::travel(
                owners.core.as_mut().unwrap(),
                HistoryDirection::Redo,
                transactions,
            );
        });
        for (slot, phase, additional_cycles) in
            [(4, "cycle_1", 1), (5, "cycle_4", 3), (6, "cycle_16", 12)]
        {
            rows[slot] = ledger.phase(&mut owners, phase, |owners| {
                let core = owners.core.as_mut().unwrap();
                for _ in 0..additional_cycles {
                    fixture::travel(core, HistoryDirection::Undo, transactions);
                    fixture::travel(core, HistoryDirection::Redo, transactions);
                }
            });
        }
        rows[7] = ledger.phase(&mut owners, "pin", |owners| {
            owners.pin = Some(owners.core.as_ref().unwrap().snapshot());
        });
        rows[8] = ledger.phase(&mut owners, "branch", |owners| {
            let core = owners.core.as_mut().unwrap();
            fixture::travel(core, HistoryDirection::Undo, transactions);
            fixture::pitch(core, MidiNote::new(63).unwrap());
        });
        rows[9] = ledger.phase(&mut owners, "drop_pin", |owners| {
            drop(owners.pin.take());
        });
        rows[10] = ledger.phase(&mut owners, "drop_owner", |owners| {
            drop(owners.core.take());
        });
    });
    ledger.check(outer);
    assert_eq!(rows[1].history_units, transactions.get());
    assert_eq!(rows[2].history_position, 0);
    assert_eq!(rows[3].history_position, transactions.get());
    for row in &rows[4..=6] {
        assert_eq!(
            rows[3].retained_bytes, row.retained_bytes,
            "bounded cycle retention grew"
        );
    }
    assert_eq!(
        rows[6].retained_bytes, rows[7].retained_bytes,
        "pin cloned backing"
    );
    assert_eq!(rows[7].allocated_bytes, 0, "pin allocated backing");
    assert_eq!(rows[8].history_units, 1);
    if transactions.get() == 0 {
        for row in &rows[2..=6] {
            assert_eq!(row.allocated_bytes, 0, "empty history allocated");
            assert_eq!(row.allocations, 0, "empty history allocated");
            assert_eq!(row.retained_bytes, rows[1].retained_bytes);
        }
    }
    Case {
        notes: notes.get(),
        transactions: transactions.get(),
        pcm_frames: frames.map_or(0, SourceFrameCount::as_u64),
        observations: rows,
    }
}
fn asset_lifetime(owner_first: bool) -> [Observation; 9] {
    let mut owners = Owners::default();
    let mut ledger = Ledger::default();
    let mut rows = [Observation::default(); 9];
    let outer = measure(|| {
        rows[0] = ledger.phase(&mut owners, "open", |owners| {
            owners.core = Some(fixture::open(FixtureNoteCount::new(1), None));
        });
        rows[1] = ledger.phase(&mut owners, "import", |owners| {
            fixture::import(
                owners.core.as_mut().unwrap(),
                SourceFrameCount::try_from(2_097_152).unwrap(),
            );
        });
        rows[2] = ledger.phase(&mut owners, "pin", |owners| {
            owners.pin = Some(owners.core.as_ref().unwrap().snapshot());
        });
        rows[3] = ledger.phase(&mut owners, "undo_import", |owners| {
            fixture::travel(
                owners.core.as_mut().unwrap(),
                HistoryDirection::Undo,
                HistoryUnitCount::new(1),
            );
        });
        rows[4] = ledger.phase(&mut owners, "discard_redo", |owners| {
            fixture::pitch(owners.core.as_mut().unwrap(), MidiNote::new(63).unwrap());
        });
        if owner_first {
            rows[5] = ledger.phase(&mut owners, "drop_owner", |owners| {
                drop(owners.core.take());
            });
            rows[6] = ledger.phase(&mut owners, "pin_read", |owners| {
                let snapshot = owners.pin.as_ref().unwrap();
                assert_eq!(snapshot.assets().iter().count(), 1);
                assert_eq!(snapshot.document().data().sampling.samples().len(), 1);
                assert!(snapshot.assets().iter().next().unwrap().bytes().len() > 8 * 1024 * 1024);
            });
            rows[7] = ledger.phase(&mut owners, "drop_pin", |owners| {
                drop(owners.pin.take());
            });
        } else {
            rows[5] = ledger.phase(&mut owners, "drop_pin", |owners| {
                drop(owners.pin.take());
            });
            rows[6] = ledger.phase(&mut owners, "owner_read", |owners| {
                let core = owners.core.as_ref().unwrap();
                assert!(core.snapshot().assets().iter().next().is_none());
                assert!(
                    core.history().iter().all(|entry| entry
                        .before()
                        .assets()
                        .iter()
                        .next()
                        .is_none()
                        && entry.after().assets().iter().next().is_none())
                );
            });
            rows[7] = ledger.phase(&mut owners, "drop_owner", |owners| {
                drop(owners.core.take());
            });
        }
        rows[8] = ledger.phase(&mut owners, "empty", |_| {});
    });
    ledger.check(outer);
    assert_eq!(
        rows[2].retained_bytes, rows[1].retained_bytes,
        "lifetime pin cloned backing"
    );
    assert_eq!(rows[2].allocated_bytes, 0, "lifetime pin allocated backing");
    let first_drop = rows[4]
        .retained_bytes
        .checked_sub(rows[5].retained_bytes)
        .unwrap();
    assert!(
        first_drop < 1024 * 1024,
        "first drop released a copied PCM payload"
    );
    assert_eq!(rows[4].visible_assets, 0);
    assert_eq!(rows[4].history_units, 1);
    assert!(
        rows[4].retained_bytes > 8 * 1024 * 1024,
        "shared asset was not retained"
    );
    assert!(
        rows[5].retained_bytes > 8 * 1024 * 1024,
        "remaining holder lost asset custody"
    );
    assert_eq!(rows[5].retained_bytes, rows[6].retained_bytes);
    assert_eq!(rows[7].retained_bytes, 0);
    rows
}

#[test]
fn retention_lifecycle_controls() {
    let small = run_case(FixtureNoteCount::new(1), HistoryUnitCount::new(2), None);
    assert_eq!(small.observations[10].retained_bytes, 0);
    assert_eq!(asset_lifetime(true)[7].retained_bytes, 0);
    assert_eq!(asset_lifetime(false)[7].retained_bytes, 0);
}

#[test]
#[ignore = "EVD-0029 allocation experiment; run explicitly"]
fn history_retention_matrix() {
    assert_eq!(measure(|| {}).bytes_current, 0);
    for note_count in [1, 256, 2048] {
        for transaction_count in [0, 8, 32] {
            let mut smaller_pcm = None;
            for frame_count in [0_u64, 262_144, 2_097_152] {
                let notes = FixtureNoteCount::new(note_count);
                let transactions = HistoryUnitCount::new(transaction_count);
                let frames = if frame_count == 0 {
                    None
                } else {
                    Some(SourceFrameCount::try_from(frame_count).unwrap())
                };
                let first = run_case(notes, transactions, frames);
                println!(
                    "HISTORY_RETENTION {}",
                    serde_json::to_string(&serde_json::json!({"repetition":1,"case":&first}))
                        .unwrap()
                );
                for repetition in 2..=3 {
                    let actual = run_case(notes, transactions, frames);
                    assert_eq!(first, actual);
                    println!(
                        "HISTORY_RETENTION {}",
                        serde_json::to_string(
                            &serde_json::json!({"repetition":repetition,"case":actual})
                        )
                        .unwrap()
                    );
                }
                if frame_count == 262_144 {
                    smaller_pcm = Some(first);
                } else if frame_count == 2_097_152 {
                    let smaller: Case = smaller_pcm.take().unwrap();
                    let payload_difference = (frame_count - smaller.pcm_frames) * 4;
                    for (small, large) in smaller
                        .observations
                        .iter()
                        .zip(first.observations.iter())
                        .take(10)
                    {
                        assert_eq!(
                            large.retained_bytes - small.retained_bytes,
                            payload_difference,
                            "PCM backing was multiplied across document/history captures"
                        );
                    }
                    // Payload-size-dependent temporary copies must be absent
                    // from every editing/restoration phase, not just append.
                    for (small, large) in smaller
                        .observations
                        .iter()
                        .zip(first.observations.iter())
                        .skip(1)
                    {
                        assert_eq!(
                            small.allocated_bytes, large.allocated_bytes,
                            "editing/restoration allocation volume depends on PCM size"
                        );
                    }
                }
            }
        }
    }
    for owner_first in [true, false] {
        let order = if owner_first {
            "owner_first"
        } else {
            "pin_first"
        };
        let first = asset_lifetime(owner_first);
        println!(
            "HISTORY_ASSET_LIFETIME {}",
            serde_json::to_string(
                &serde_json::json!({"drop_order":order,"repetition":1,"observations":first})
            )
            .unwrap()
        );
        for repetition in 2..=3 {
            let actual = asset_lifetime(owner_first);
            assert_eq!(first, actual);
            println!("HISTORY_ASSET_LIFETIME {}", serde_json::to_string(
                &serde_json::json!({"drop_order":order,"repetition":repetition,"observations":actual})).unwrap());
        }
    }
}
