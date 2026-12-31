//! Independently expected observables for the bridge's custom published codec branches.
use mod_api::{
    __private::game::{BackendRefOf, Fields, RegistrationContextNew},
    prelude::{BlockEntitiesBackend, ItemsHost, LevelsBackend, LevelsClientBackend},
    *,
};
use std::cell::RefCell;

fn level() -> LevelRef {
    LevelRef::new(WorldEpoch::new(313), DimensionKey::OVERWORLD)
}
const POS: [i32; 3] = [i32::MIN + 14, 64, 17];

#[derive(Default)]
struct World {
    side: i32,
    reads: RefCell<Vec<(i32, u64)>>,
    controllers: RefCell<Vec<(u32, String)>>,
}
impl Host for World {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
mod_api::impl_host_areas!(World, except(items));
impl ItemsHost for World {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        assert_eq!(id.to_string(), "minecraft:stick");
        mod_api::__private::item_key("minecraft:stick")
    }
}
impl Backend for World {}
mod_api::impl_backend_areas!(World, except(block_entities, levels));
impl LevelsClientBackend for World {}
impl LevelsBackend for World {
    fn level_mod_forced_chunks(
        &self,
        lv: LevelRef,
        controller: TicketController,
    ) -> Option<Vec<(TicketOwner, [i32; 2], bool)>> {
        assert_eq!(lv, level());
        self.controllers
            .borrow_mut()
            .push((controller.slot(), controller.id().into()));
        Some(vec![(
            TicketOwner::Entity(u128::MAX - 12),
            [i32::MIN + 16, 27],
            true,
        )])
    }
}
impl BlockEntitiesBackend for World {
    fn block_entity_data(&self, entity: BlockEntityRef) -> Option<Compound> {
        let f = entity.fields();
        assert_eq!((f.level, f.position), (level(), POS));
        self.reads.borrow_mut().push((self.side, f.generation));
        Some([("count".into(), Tag::Int(self.side))].into())
    }
}
impl ClientHost for World {}
mod_api::impl_client_host_areas!(World);
impl ServerHost for World {}
mod_api::impl_server_host_areas!(World);

struct Tickets(bool);
impl TicketValidation for Tickets {
    fn block_tickets(&self) -> Vec<([i32; 3], TicketSet)> {
        if self.0 {
            vec![(
                [1, 2, -3],
                TicketSet {
                    non_natural_spawning: vec![[8, 7]],
                    natural_spawning: vec![],
                },
            )]
        } else {
            vec![]
        }
    }
    fn entity_tickets(&self) -> Vec<(u128, TicketSet)> {
        unreachable!()
    }
    fn remove_block_tickets(&mut self, _: [i32; 3]) -> usize {
        unreachable!()
    }
    fn remove_entity_tickets(&mut self, _: u128) -> usize {
        unreachable!()
    }
    fn remove_block_ticket(&mut self, pos: [i32; 3], chunk: [i32; 2], natural: bool) -> bool {
        assert_eq!((pos, chunk), ([1, 2, -3], [8, 7]));
        if natural || !self.0 {
            false
        } else {
            self.0 = false;
            true
        }
    }
    fn remove_entity_ticket(&mut self, _: u128, _: [i32; 2], _: bool) -> bool {
        unreachable!()
    }
}

struct BusyContext;
impl IPayloadContext for BusyContext {
    fn player(&self) -> Result<PlayerRef, PayloadContextError> {
        unreachable!()
    }
    fn flow(&self) -> PayloadDirection {
        PayloadDirection::ToServer
    }
    fn protocol(&self) -> PayloadProtocol {
        PayloadProtocol::Play
    }
    fn connection_type(&self) -> ConnectionType {
        ConnectionType::Horizon
    }
    fn server_host(&mut self) -> Result<&mut dyn ServerHost, PayloadContextError> {
        unreachable!()
    }
    fn client_host(&mut self) -> Result<&mut dyn ClientHost, PayloadContextError> {
        unreachable!()
    }
    fn reply(
        &mut self,
        _: &PayloadId,
        _: PayloadBytes,
    ) -> Result<PayloadAccepted, PayloadSendError> {
        unreachable!()
    }
    fn check_payload_token(&self, _: &PayloadToken) -> Result<(), PayloadSendError> {
        unreachable!()
    }
    fn disconnect(&mut self, _: Text) {
        unreachable!()
    }
    fn enqueue_work(
        &mut self,
        _: std::sync::Arc<dyn PayloadWork>,
    ) -> Result<PayloadWorkStatus, PayloadContextError> {
        unreachable!()
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Trace {
    controllers: Vec<(u32, String)>,
    reads: Vec<(i32, u64)>,
    pipelines: Vec<RenderPipeline>,
    busy: PayloadHandleError,
}

pub(super) fn trace(hooks: &dyn Hooks) -> Trace {
    let mut world = World::default();
    for (index, id) in ["shape_probe:normal_ticket", "shape_probe:compact_ticket"]
        .into_iter()
        .enumerate()
    {
        let controller = TicketController::from_id(id).unwrap();
        assert_eq!(controller.slot(), index as u32);
        let mut validation = Tickets(true);
        let mut event = ValidateTicketsEvent {
            dimension: "minecraft:overworld",
            controller,
            validation: &mut validation,
        };
        hooks.validate_tickets(&mut world, &mut event);
        assert_eq!(event.controller.slot(), (1 - index) as u32);
        assert_eq!(
            event.controller.id(),
            ["shape_probe:compact_ticket", "shape_probe:normal_ticket"][index]
        );
        assert!(!validation.0);
    }
    let controllers = world.controllers.into_inner();
    assert_eq!(
        controllers,
        [
            (0, "shape_probe:normal_ticket".into()),
            (1, "shape_probe:compact_ticket".into())
        ]
    );

    mod_api::__private::resolve_block_entity_types(
        ["shape_probe:transform", "shape_probe:special_loaded"],
        |_| Some(()),
    )
    .unwrap();
    let id = mod_api::__private::block_entity_type_key("shape_probe:special_loaded").unwrap();
    let entity = mod_api::__private::game::block_entity_ref(level(), POS, 81);
    let mut client = World {
        side: 7,
        ..Default::default()
    };
    let mut server = World {
        side: 9,
        ..Default::default()
    };
    for host in [HostSide::Client(&mut client), HostSide::Server(&mut server)] {
        dispatch_block_entity_on_load(
            host,
            mod_api::__private::BlockEntityOnLoadCall {
                id,
                entity,
                pos: POS,
                level: level(),
            },
        );
    }
    let mut reads = client.reads.into_inner();
    reads.extend(server.reads.into_inner());
    assert_eq!(reads, [(7, 81), (9, 81)]);

    let seed = RenderPipeline::new(
        Identifier::parse("fixture:seed").unwrap(),
        Identifier::parse("fixture:seed_shader").unwrap(),
        PipelineBlend::Translucent,
        WorldDepth::Tested,
    )
    .depth_bias(PipelineDepthBias::new(-2.0, 11).unwrap());
    let mut pipelines = vec![seed.clone()];
    hooks.register_render_pipelines(
        &RegistrationContext::new(),
        &mut RegisterRenderPipelinesEvent {
            pipelines: &mut pipelines,
        },
    );
    let expected = [
        seed,
        RenderPipeline::new(
            Identifier::parse("shape_probe:one").unwrap(),
            Identifier::parse("shape_probe:fragment").unwrap(),
            PipelineBlend::Additive,
            WorldDepth::Tested,
        )
        .depth_bias(PipelineDepthBias::new(-1.0, -10).unwrap()),
        RenderPipeline::new(
            Identifier::parse("shape_probe:two").unwrap(),
            Identifier::parse("shape_probe:other_fragment").unwrap(),
            PipelineBlend::Translucent,
            WorldDepth::Tested,
        )
        .optional(),
    ];
    assert_eq!(pipelines, expected);

    let payloads = mod_api::__private::game::installed_payloads().unwrap();
    let receiver = payloads
        .handler(
            "shape_probe:busy",
            PayloadProtocol::Play,
            PayloadDirection::ToServer,
        )
        .unwrap();
    let data = vec![0, 255, 128, 42];
    let original = data.as_ptr();
    let busy = receiver
        .handle(PayloadBytes(data), &mut BusyContext)
        .unwrap_err();
    let PayloadHandleError::Busy { payload, holder } = &busy else {
        panic!("retryable Busy was lost")
    };
    assert_eq!(payload.0, [0, 255, 128, 42]);
    assert_eq!(
        payload.0.as_ptr(),
        original,
        "the original host buffer was not returned"
    );
    assert_eq!(
        holder,
        &PayloadBusy::new(
            "fixture-owner".into(),
            "fixture-export".into(),
            "fixture-thread".into(),
            42
        )
    );

    Trace {
        controllers,
        reads,
        pipelines,
        busy,
    }
}

pub(super) fn claims() -> &'static [(&'static str, &'static str)] {
    &[
        (
            "import:Registrar::register_ticket_controller",
            "import:return:ticket-controller",
        ),
        (
            "import:Backend::level_mod_forced_chunks",
            "import:arg:ticket-controller",
        ),
        (
            "export:Hooks::validate_tickets",
            "export:arg:ticket-controller",
        ),
        (
            "export:Hooks::validate_tickets",
            "export:arg:ticket-controller-writeback",
        ),
        (
            "export:BlockEntityPart::block_entity_on_load",
            "export:arg:published-attachment",
        ),
        (
            "export:Hooks::register_render_pipelines",
            "export:arg:append-pipelines",
        ),
        (
            "export:IPayloadHandler::handle",
            "export:return:busy-original-buffer",
        ),
        (
            "export:ItemStorage::page",
            "export:arg:storage-page-writeback",
        ),
        (
            "held:ItemStorage::page",
            "import:arg:storage-page-writeback",
        ),
    ]
}
