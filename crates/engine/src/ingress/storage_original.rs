//! Frozen pre-bounded ingress constructor; test-only semantic oracle.
use super::*;
impl PerformanceIngress {
    #[cfg(feature = "simulated-ingress")]
    pub(super) fn prepare_for_original(
        profile: &HostProfile,
        plan: &CompiledPlan,
        producer: ProducerId,
        renderer: &crate::render::PreparedRenderer,
        mixed_rehearsal: bool,
        time_source: crate::time::TimeSource,
    ) -> Result<Self, IngressPrepareError> {
        let epoch = renderer.epoch();
        // **The store's plan must be the renderer's**, because the entitlement comes from
        // one and the identity range is minted through the other.
        if plan.id() != renderer.plan().id() {
            return Err(IngressPrepareError::ForeignPlan {
                store: plan.id(),
                renderer: renderer.plan().id(),
            });
        }

        let index = usize::from(producer.as_u16());
        let Some(hold_entitlement) = plan.note_producer_holds().get(index).copied() else {
            return Err(IngressPrepareError::UnknownProducer { producer });
        };
        if plan.compiled_note_producer() == Some(producer) {
            return Err(IngressPrepareError::CompiledProducer { producer });
        }
        if plan
            .authored_sources()
            .iter()
            .any(|source| source.producer == producer)
        {
            return Err(IngressPrepareError::AuthoredProducer { producer });
        }
        if let Some(compiled) = plan.compiled_note_producer()
            && !mixed_rehearsal
        {
            return Err(IngressPrepareError::MixedProducerPlan { compiled });
        }

        let capacity = profile
            .limits()
            .events()
            .queues()
            .performance_ingress_capacity();
        let Some(depth) = capacity.as_usize() else {
            return Err(IngressPrepareError::CapacityUnrepresentable { capacity });
        };
        if capacity < hold_entitlement {
            return Err(IngressPrepareError::CapacityBelowEntitlement {
                capacity,
                entitlement: hold_entitlement,
                producer,
            });
        }
        let share = profile.limits().events().shares().release_event_share();
        if share < capacity {
            return Err(IngressPrepareError::ReleaseBacklogShare { share, capacity });
        }
        if plan.stealing() != crate::ir::StealingPolicy::None {
            // The ring contributes at most `capacity` release entries. A steal can
            // defer one further release per identity index in `pending`, outside
            // that ring. Both sets may reach the same destination quantum. This
            // store is currently the only Release-class producer in its stream;
            // a combined host must rederive the partition if that changes.
            let range = plan.note_producer_ranges()[index];
            if u64::from(share.get()) < u64::from(capacity.get()) + u64::from(range.get()) {
                return Err(IngressPrepareError::StealingReleaseBacklogShare {
                    share,
                    capacity,
                    range,
                });
            }
        }

        let Some(id) = issue_ingress_store_id() else {
            return Err(IngressPrepareError::IdentitySpaceExhausted);
        };

        let partition = plan
            .note_producer_ranges()
            .iter()
            .fold(0_usize, |total, range| {
                total.saturating_add(range.get() as usize)
            });
        Ok(Self {
            time_source,
            id,
            entries: vec![None; depth],
            head: 0,
            tail: 0,
            len: 0,
            stealing: plan.stealing(),
            pending: vec![None; partition],
            pending_len: 0,
            delayed_expressions: vec![None; depth],
            expression_head: 0,
            expression_tail: 0,
            expression_len: 0,
            stolen_with_hold: vec![None; hold_entitlement.get() as usize],
            stolen_transferred: vec![None; partition.saturating_mul(4)],
            stolen_next: 0,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
            mixed_bend_budget: if mixed_rehearsal {
                Self::mixed_bend_budget_for(depth, hold_entitlement)
            } else {
                0
            },
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
            mixed_bend_queued: 0,
            producer,
            hold_entitlement,
            forward_event_horizon: profile.limits().events().forward_event_horizon(),
            bend_withheld: false,
            holds_outstanding: EventCount::NONE,
            epoch,
            clock: renderer.clock(),
            last_accepted: None,
            adopted_by: None,
            counters: IngressCounters::default(),
        })
    }
}
