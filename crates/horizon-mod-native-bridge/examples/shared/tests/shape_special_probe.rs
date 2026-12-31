//! Special codec paths that are not ordinary Wire fields. Shared with the exact Rust dylib.
use mod_api::*;
use std::sync::{Arc, Mutex};

const POS: [i32; 3] = [i32::MIN + 14, 64, 17];
const EPOCH: u64 = 313;
pub(super) fn level() -> LevelRef {
    LevelRef::new(WorldEpoch::new(EPOCH), DimensionKey::OVERWORLD)
}

#[derive(Default)]
pub(super) struct TicketProbe(Mutex<Option<[TicketController; 2]>>);
impl TicketProbe {
    pub(super) fn register(&self, r: &mut dyn Registrar) {
        let a = r.register_ticket_controller("normal_ticket", true);
        let b = r.register_ticket_controller_with_footprint(
            "compact_ticket",
            true,
            TicketFootprint::Compact1x1,
        );
        assert_ne!(a, b);
        assert_eq!([a.slot(), b.slot()], [0, 1]);
        *self.0.lock().unwrap() = Some([a, b]);
    }

    pub(super) fn validate(&self, host: &mut dyn ServerHost, event: &mut ValidateTicketsEvent<'_>) {
        assert_eq!(event.dimension, "minecraft:overworld");
        let retained = self.0.lock().unwrap().unwrap()[event.controller.slot() as usize];
        assert_eq!(retained, event.controller);
        assert_eq!(
            event.controller.id(),
            ["shape_probe:normal_ticket", "shape_probe:compact_ticket"]
                [event.controller.slot() as usize]
        );
        let expected = vec![(
            TicketOwner::Entity(u128::MAX - 12),
            [i32::MIN + 16, 27],
            true,
        )];
        assert_eq!(level().mod_forced_chunks(host, retained), Some(expected));

        let pos = [1, 2, -3];
        assert_eq!(
            event.validation.block_tickets(),
            vec![(
                pos,
                TicketSet {
                    non_natural_spawning: vec![[8, 7]],
                    natural_spawning: vec![]
                }
            )]
        );
        assert!(!event.validation.remove_block_ticket(pos, [8, 7], true));
        assert!(event.validation.remove_block_ticket(pos, [8, 7], false));
        assert!(event.validation.block_tickets().is_empty());

        // A held provider hands back a mod-owned handler whose page is written
        // back across the boundary. This exercises both directions in one call.
        let key = host
            .item_key(&Identifier::parse("minecraft:stick").unwrap())
            .unwrap();
        let mut index = 0;
        let (provider, owner, _) = host
            .capability_providers()
            .item_provider(ITEM_STORAGE.name, key, &mut index)
            .unwrap();
        assert_eq!(owner, "shape_probe");
        assert_eq!(index, 1);
        let provider = provider.lookup(&ITEM_STORAGE).unwrap();
        let storage = provider
            .provide(host, &ItemPlace::ItemEntity { id: 733 })
            .unwrap();
        let mut page = StoragePage::new(2).unwrap();
        let expected = ItemResource::of(&ItemStack::new(key, 1).unwrap());
        assert_eq!(storage.page(host, 0, &mut page), Ok(Some(2)));
        assert_eq!(page.limit(), 2);
        assert_eq!(
            page.entries(),
            &[(expected.clone(), u64::MAX), (expected.clone(), 37)]
        );
        assert_eq!(storage.page(host, 2, &mut page), Ok(None));
        assert_eq!(page.limit(), 2);
        assert_eq!(page.entries(), &[(expected, 5)]);
        event.controller = self.0.lock().unwrap().unwrap()[1 - retained.slot() as usize];
    }
}

struct Loaded;
#[mod_api::horizon_part]
impl BlockPart for Loaded {}
#[mod_api::horizon_part]
impl BlockEntityPart for Loaded {
    fn block_entity_on_load(&self, host: HostSide, event: &mut BlockEntityOnLoadEvent) {
        assert_eq!(event.pos, POS);
        assert_eq!(event.level, level());
        let (host, marker) = match host {
            HostSide::Client(h) => (h as &dyn Host, 7),
            HostSide::Server(h) => (h as &dyn Host, 9),
        };
        assert_eq!(
            event.entity.data(host).unwrap().get(&"count".into()),
            Some(&Tag::Int(marker))
        );
    }
}

struct Stored(ItemResource);
impl ItemStorage for Stored {
    fn amount(&self, _: &mut dyn ServerHost, resource: &ItemResource) -> Result<u64, StorageError> {
        Ok(if *resource == self.0 { 37 } else { 0 })
    }
    fn space_for(&self, _: &mut dyn ServerHost, _: &ItemResource) -> Result<u64, StorageError> {
        Ok(0)
    }
    fn insert(&self, _: &mut dyn ServerHost, _: &Transaction, _: &ItemResource, _: u64) -> u64 {
        0
    }
    fn extract(&self, _: &mut dyn ServerHost, _: &Transaction, _: &ItemResource, _: u64) -> u64 {
        0
    }
    fn page(
        &self,
        _: &mut dyn ServerHost,
        cursor: u64,
        page: &mut StoragePage,
    ) -> Result<Option<u64>, StorageError> {
        assert_eq!(page.limit(), 2);
        page.clear();
        match cursor {
            0 => {
                assert!(page.push(self.0.clone(), u64::MAX));
                assert!(page.push(self.0.clone(), 37));
                assert!(!page.push(self.0.clone(), 100));
                Ok(Some(2))
            }
            2 => {
                assert!(page.push(self.0.clone(), 5));
                Ok(None)
            }
            _ => unreachable!(),
        }
    }
}

struct Busy;
impl IPayloadHandler for Busy {
    fn handle(
        &self,
        payload: PayloadBytes,
        _: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        // The transport's error branch must preserve the original application bytes,
        // independent of which allocator encoded the callback answer.
        Err(PayloadHandleError::Busy {
            payload,
            holder: PayloadBusy::new(
                "fixture-owner".into(),
                "fixture-export".into(),
                "fixture-thread".into(),
                42,
            ),
        })
    }
}

pub(super) fn register(r: &mut dyn Registrar) {
    let kind = r.block_entity_type("special_loaded").build();
    r.block_entity_part(&kind, Loaded).unwrap();
    r.item_capability(&ITEM_STORAGE, "minecraft:stick", |host, at| {
        assert_eq!(at, &ItemPlace::ItemEntity { id: 733 });
        let key = host
            .item_key(&Identifier::parse("minecraft:stick").unwrap())
            .unwrap();
        let item = ItemResource::of(&ItemStack::new(key, 1).unwrap());
        Some(Box::new(Stored(item)) as Box<dyn ItemStorage>)
    });
    r.payload_handlers().registrar("1").play_bidirectional(
        PayloadId("shape_probe:busy".into()),
        Arc::new(Busy),
        Some(Arc::new(Busy)),
    );
}

pub(super) fn pipelines(event: &mut RegisterRenderPipelinesEvent<'_>) {
    assert_eq!(event.pipelines.len(), 1);
    assert_eq!(event.pipelines[0].id.to_string(), "fixture:seed");
    event.pipelines.push(
        RenderPipeline::new(
            Identifier::parse("shape_probe:one").unwrap(),
            Identifier::parse("shape_probe:fragment").unwrap(),
            PipelineBlend::Additive,
            WorldDepth::Tested,
        )
        .depth_bias(PipelineDepthBias::new(-1.0, -10).unwrap()),
    );
    event.pipelines.push(
        RenderPipeline::new(
            Identifier::parse("shape_probe:two").unwrap(),
            Identifier::parse("shape_probe:other_fragment").unwrap(),
            PipelineBlend::Translucent,
            WorldDepth::Tested,
        )
        .optional(),
    );
}
