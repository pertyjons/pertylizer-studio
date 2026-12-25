//! Independent indexed-policy boundaries, capacity observations and source guard.
use super::*;
use crate::compile::storage::PreparationEntries;
use std::alloc::Layout;
use std::mem::size_of;
use std::sync::atomic::AtomicUsize;

#[test]
fn indexed_cells_keep_aliases_and_refuse_columns_before_the_next_row() {
    let plan = grouped_plan();
    let policy = GroupPolicy::prepare(&plan).unwrap().unwrap();
    assert_eq!(policy.producers.get(), 2);
    assert_eq!(policy.lookup.len(), plan.note_targets().len() * 2);
    let _: &Vec<Option<LogicalInstrumentIdentity>> = &policy.targets;
    let _: &Vec<Option<Range>> = &policy.lookup;
    let _: IdentityProducerCount = policy.producers;
    for node in [2, 22] {
        let note = plan.resolve_note(NodeId::new(node)).unwrap();
        assert_eq!(
            policy.note_range(ProducerId::new(0), note).unwrap(),
            Range { start: 0, len: 1 }
        );
        assert_eq!(
            policy.note_range(ProducerId::new(1), note).unwrap(),
            Range { start: 2, len: 1 }
        );
    }
    let b = plan.resolve_note(NodeId::new(12)).unwrap();
    assert_eq!(
        policy.note_range(ProducerId::new(0), b).unwrap(),
        Range { start: 1, len: 1 }
    );
    assert!(matches!(
        policy.note_range(ProducerId::new(1), b),
        Err(IdentityError::GroupNotGranted { .. })
    ));
    let other = grouped_plan();
    let foreign = other.resolve_note(NodeId::new(2)).unwrap();
    let observed = crate::tests::render_allocation::count_allocs(|| {
        for node in [2, 12, 22] {
            let note = plan.resolve_note(NodeId::new(node)).unwrap();
            for column in [2, u16::MAX] {
                assert!(matches!(
                    policy.note_range(ProducerId::new(column), note),
                    Err(IdentityError::GroupNotGranted { .. })
                ));
            }
        }
        // Wrong plan wins over the invalid producer column, as before indexing.
        assert!(matches!(
            policy.note_range(ProducerId::new(2), foreign),
            Err(IdentityError::GroupTarget { .. })
        ));
    });
    assert_eq!(observed, 0);
    let empty = GroupPolicy {
        plan: plan.id(),
        targets: vec![Some(instrument(1))],
        producers: IdentityProducerCount::new(0),
        lookup: Vec::new(),
    };
    assert!(matches!(
        empty.note_range(ProducerId::new(0), crate::plan::NoteSlot::new(plan.id(), 0)),
        Err(IdentityError::GroupNotGranted { .. })
    ));
}

fn independent_policy_bytes(policy: &GroupPolicy) -> u64 {
    let body = Layout::new::<[AtomicUsize; 2]>()
        .extend(Layout::new::<GroupPolicy>())
        .unwrap()
        .0
        .pad_to_align()
        .size();
    let targets = Layout::array::<Option<LogicalInstrumentIdentity>>(policy.targets.capacity())
        .unwrap()
        .size();
    let cells = Layout::array::<Option<Range>>(policy.lookup.capacity())
        .unwrap()
        .size();
    u64::try_from(body + targets + cells).unwrap()
}

#[test]
fn each_actual_array_capacity_is_observed_independently_of_the_shape() {
    for spare_targets in [false, true] {
        let plan = grouped_plan();
        let mut policy = GroupPolicy::prepare(&plan).unwrap().unwrap();
        let quoted = IdentityGroupStorageQuote::for_plan(&plan)
            .unwrap()
            .retained_view_backing_bound();
        let before = independent_policy_bytes(&policy);
        assert_eq!(before, quoted.get());
        let value = Arc::get_mut(&mut policy).unwrap();
        let expected_added = if spare_targets {
            let old = value.targets.capacity();
            assert_eq!(value.lookup.capacity(), value.lookup.len());
            value.targets.reserve_exact(7);
            u64::try_from(
                (value.targets.capacity() - old) * size_of::<Option<LogicalInstrumentIdentity>>(),
            )
            .unwrap()
        } else {
            let old = value.lookup.capacity();
            assert_eq!(value.targets.capacity(), value.targets.len());
            value.lookup.reserve_exact(7);
            u64::try_from((value.lookup.capacity() - old) * size_of::<Option<Range>>()).unwrap()
        };
        assert!(expected_added > 0);
        assert_eq!(
            policy.retained_backing_bytes().unwrap().get(),
            before + expected_added
        );
        assert_eq!(
            policy.retained_backing_bytes().unwrap().get(),
            independent_policy_bytes(&policy)
        );
        // A targets-capacity product and a dense-length getter each fail one arm.
        assert!(policy.retained_backing_bytes().unwrap() > quoted);
    }
}

#[test]
fn policy_scratch_is_paid_once_at_creation_and_never_in_retained_views() {
    let plan = grouped_plan();
    let quote = IdentityGroupStorageQuote::for_plan(&plan).unwrap();
    let scratch = u64::try_from(
        Layout::array::<GroupRange>(plan.voice_group_grants().len())
            .unwrap()
            .size(),
    )
    .unwrap();
    assert_eq!(
        quote.construction_backing_bound().get(),
        quote.retained_view_backing_bound().get() + scratch
    );
    let mut policy = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        policy = Some(GroupPolicy::prepare(&plan).unwrap().unwrap())
    });
    assert!(measured.bytes_max <= quote.construction_backing_bound().get());
    assert_eq!(
        u64::try_from(measured.bytes_current).unwrap(),
        quote.retained_view_backing_bound().get()
    );
    assert_eq!(
        policy.unwrap().retained_backing_bytes().unwrap(),
        quote.retained_view_backing_bound()
    );
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        for (targets, grants, producers) in
            [(usize::MAX, 0, 2), (1, 0, usize::MAX), (0, usize::MAX, 0)]
        {
            assert_eq!(
                IdentityGroupStorageQuote::for_shape(
                    PreparationEntries::new(targets),
                    PreparationEntries::new(grants),
                    IdentityProducerCount::new(producers)
                ),
                Err(IdentityStorageError::Layout)
            );
        }
    });
    assert_eq!(allocations, 0);
}

// This pin is deliberately independent of the global bare-name call scanner.
// Its exact small algorithm admits no hidden loop, tree query or extra call.
const INDEXED_HOT: &str = r#"
use super::{GroupPolicy, IdentityError, ProducerId, Range};
use crate::{plan::NoteSlot, quantities::HeldNoteCount};
impl GroupPolicy {
 pub(in crate::identity) const fn plan_id(&self) -> crate::plan::PlanId { self.plan }
 pub(in crate::identity) fn note_range(&self, producer: ProducerId, note: NoteSlot,) -> Result<Range, IdentityError> {
  let group = self.targets.get(note.index()).copied().flatten().filter(|_| note.plan() == self.plan).ok_or(IdentityError::GroupTarget { note })?;
  let column = usize::from(producer.as_u16());
  if column >= self.producers.get() { return Err(IdentityError::GroupNotGranted { producer, instrument: group, }); }
  let index = note.index().checked_mul(self.producers.get()).and_then(|start| start.checked_add(column)).ok_or(IdentityError::GroupPolicyLayout)?;
  self.lookup.get(index).copied().flatten().ok_or(IdentityError::GroupNotGranted { producer, instrument: group, })
 }
 pub(in crate::identity) fn note_capacity_error(&self, producer: ProducerId, note: NoteSlot, retired: u32,) -> IdentityError {
  let Some(instrument) = self.targets.get(note.index()).copied().flatten() else { return IdentityError::GroupTarget { note }; };
  match self.note_range(producer, note) {
   Ok(_) if retired > 0 => IdentityError::GroupRangeEroded { producer, instrument, },
   Ok(range) => IdentityError::GroupCapacity { producer, instrument, admitted: HeldNoteCount::measured(range.len), },
   Err(error) => error,
  }
 }
}
"#;
fn normalized(source: &str) -> String {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect()
}
#[test]
fn indexed_hot_source_pin_rejects_hidden_searches_and_allocations() {
    let actual = include_str!("../hot.rs");
    let expected = normalized(INDEXED_HOT);
    assert_eq!(normalized(actual), expected);
    for extra in [
        "for _ in self.lookup.iter() {}",
        "let _probe = self.lookup.iter().any(|cell| cell.is_some());",
        "let _probe = self.lookup.binary_search_by_key(&0, |_| 0);",
        "let _probe = std::collections::BTreeSet::<usize>::new().range(..).count();",
        "let _probe = vec![0_u8; 64];",
    ] {
        let changed = actual.replacen("let column =", &format!("{extra}\nlet column ="), 1);
        assert_ne!(changed, actual);
        assert_ne!(
            normalized(&changed),
            expected,
            "uncontrolled new code: {extra}"
        );
    }
}
