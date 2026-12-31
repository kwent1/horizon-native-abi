//! What a separate library was refused though a mod built with the game had it: the hit behind a
//! damage hook, biome mappers, profiler scopes and the keys of registries only the game holds.
use super::*;
use mod_api::__private::parts_installation::{
    effect_key, effect_key_slot, entity_type_key, entity_type_key_slot, ticket_controller,
};
use mod_api::prelude::ModStateHost;

/// Shifts one biome where the config says so.
pub(super) struct MirageType;
struct Mirage(String);
impl BiomeMapperType for MirageType {
    fn decode(&self, config: &str) -> Result<Arc<dyn BiomeMapper>, String> {
        match config {
            "{}" => Err("no base".into()),
            base => Ok(Arc::new(Mirage(base.to_owned()))),
        }
    }
}
impl BiomeMapper for Mirage {
    fn additional_biomes(&self) -> Vec<String> {
        vec!["probe:oasis".into(), "probe:dune".into()]
    }
    fn map(&self, base: &str, [x, ..]: [i32; 3], seed: i64) -> Result<Option<u16>, String> {
        match base == self.0 {
            true if x < 0 => Err(format!("no mirage at {x}")),
            true => Ok(Some((seed % 2) as u16)),
            false => Ok(None),
        }
    }
}

/// Registry slots the game issued. This image's own tables have none of them.
const KIND: u32 = 9123;
const EFFECT: u32 = 9124;

pub(super) fn read_hit(level: &mut dyn LevelRandomHost) {
    let Some(hit) = level.hit() else {
        return saw("no hit");
    };
    let victim = hit.victim().unwrap();
    saw((victim.entity().id(), victim.id(), victim.holder()));
    saw(victim.kind().map(entity_type_key_slot));
    saw((victim.health(), victim.absorption(), victim.max_health()));
    let effects = victim.effects().unwrap();
    let id = effects[0].id;
    saw((effects.len(), effects[0].duration));
    saw((
        victim.effect(id).map(|effect| effect.amplifier),
        victim.potion_affected(id),
    ));
    saw((
        victim.attribute_value("minecraft:armor"),
        victim.attribute_value("minecraft:luck"),
    ));
    let count = |stack: Option<&ItemStack>| stack.map(|stack| stack.count());
    saw((
        victim.with_hand_item(Hand::Main, count),
        victim.with_hand_item(Hand::Off, count),
    ));
    saw((victim.no_ai(), hit.causing().is_none()));
    let entity = victim.entity();
    let Some(hit) = level.hit_mut() else {
        return saw("read only");
    };
    saw((
        hit.entity_push(entity, [0.0, 0.5, 0.0]),
        hit.entity_push(entity, [f64::NAN, 0.0, 0.0]),
        hit.living_add_effect(
            LivingRef::new(entity),
            &ActiveEffect::new(id, 20, 1, false, true, true),
        ),
        hit.level_play_sound("a:b", [1.0; 3], SoundSource::Hostile, 1.0, 1.0),
    ));
    saw(hit.victim().map(|victim| victim.id()));
}

struct Hit {
    writable: bool,
    /// Read when asked: a view is no copy.
    health: std::cell::Cell<f32>,
    writes: Vec<String>,
}
impl LevelHost for Hit {}
impl LevelRandomHost for Hit {
    fn hit_host(&self) -> Option<&dyn HitHost> {
        Some(self)
    }
    fn hit_host_mut(&mut self) -> Option<&mut dyn HitHost> {
        self.writable.then_some(self)
    }
}
impl HitHost for Hit {
    fn victim(&self) -> Option<LivingView<'_>> {
        Some(LivingView::new(self, LivingParty::Victim))
    }
    fn entity_push(&mut self, entity: EntityRef, delta: [f64; 3]) -> bool {
        self.writes.push(format!("push {} {delta:?}", entity.id()));
        delta.iter().all(|v| v.is_finite())
    }
    fn living_add_effect(&mut self, living: LivingRef, effect: &ActiveEffect) -> bool {
        self.writes.push(format!(
            "effect {} {} {}",
            living.id(),
            effect_key_slot(effect.id),
            effect.duration
        ));
        true
    }
    fn level_play_sound(
        &mut self,
        sound: &str,
        at: [f64; 3],
        source: SoundSource,
        _: f32,
        _: f32,
    ) -> bool {
        self.writes.push(format!("sound {sound} {at:?} {source:?}"));
        true
    }
}
fn burning() -> ActiveEffect {
    ActiveEffect::new(effect_key(EFFECT), 100, 2, false, true, true)
}
impl LivingReads for Hit {
    fn living_view_entity(&self, _: LivingParty) -> EntityRef {
        EntityRef::new(WorldEpoch::new(1), 42)
    }
    fn living_view_id(&self, _: LivingParty) -> u32 {
        42
    }
    fn living_view_kind(&self, _: LivingParty) -> Option<EntityTypeKey> {
        Some(entity_type_key(KIND))
    }
    fn living_view_holder(&self, _: LivingParty) -> Holder {
        Holder::Entity(42)
    }
    fn living_view_health(&self, _: LivingParty) -> Option<f32> {
        Some(self.health.replace(self.health.get() - 1.0))
    }
    fn living_view_absorption(&self, _: LivingParty) -> Option<f32> {
        None
    }
    fn living_view_max_health(&self, _: LivingParty) -> Option<f32> {
        Some(20.0)
    }
    fn living_view_effect(&self, _: LivingParty, effect: EffectKey) -> Option<ActiveEffect> {
        (effect == effect_key(EFFECT)).then(burning)
    }
    fn living_view_effects(&self, _: LivingParty) -> Option<Vec<ActiveEffect>> {
        Some(vec![burning()])
    }
    fn living_view_potion_affected(&self, _: LivingParty, effect: EffectKey) -> bool {
        effect == effect_key(EFFECT)
    }
    fn living_view_attribute_value(&self, _: LivingParty, id: &str) -> Option<f64> {
        (id == "minecraft:armor").then_some(2.5)
    }
    fn living_view_with_hand_item(
        &self,
        _: LivingParty,
        hand: Hand,
        read: &mut dyn FnMut(Option<&ItemStack>),
    ) {
        let stack = ItemStack::new(mod_api::__private::parts_installation::item_key(5), 3).unwrap();
        read((hand == Hand::Main).then_some(&stack));
    }
    fn living_view_no_ai(&self, _: LivingParty) -> Option<bool> {
        Some(true)
    }
}
/// A damage level with no hit of its own, as every other hook has.
struct NoHit;
impl LevelHost for NoHit {}
impl LevelRandomHost for NoHit {}

fn damage(module: &Module, level: &mut dyn LevelRandomHost) -> Vec<String> {
    module.living_damage_post(
        level,
        &mut LivingDamagePostEvent {
            entity: 42,
            kind: "minecraft:zombie",
            source: &HurtSource {
                damage_type: "minecraft:generic",
                causing: 0,
                direct: 0,
                position: None,
            },
            container: &DamageContainer::new(4.0),
        },
    );
    assert!(!module.is_stopped());
    seen()
}

/// Neither value has a codec, so neither can cross.
static SESSION: AttachmentType<u32> = AttachmentType {
    namespace: "probe",
    name: "session",
    default: || 0,
    codec: None,
    copy_on_death: false,
    sync: false,
};

thread_local! {
    static KEPT: RefCell<Option<mod_api::profiling::Guard>> = const { RefCell::new(None) };
}
pub(super) fn tick(host: &mut dyn ClientHost) {
    let outer = mod_api::profiling::guard("outer");
    let inner = mod_api::profiling::guard("inner");
    drop(outer);
    saw("between");
    drop(inner);
    // Ended with the call it began in, whatever the mod does with it.
    KEPT.set(Some(mod_api::profiling::guard("kept")));
    saw(matches!(host.query(&SESSION), Err(AttachmentError::Decode)));
}

struct Scope(&'static str);
impl Drop for Scope {
    fn drop(&mut self) {
        saw(format_args!("-{}", self.0));
    }
}
static OBSERVED: AtomicBool = AtomicBool::new(false);

impl Host for Hit {}
mod_api::impl_host_areas!(Hit, except(mod_state));
impl ModStateHost for Hit {
    fn attachment_query(&self, _: &str, _: &str) -> AttachmentBatch {
        mod_api::wire::Reader::new(&[0; 4]).take().unwrap()
    }
}
impl ClientHost for Hit {}
mod_api::impl_client_host_areas!(Hit);

struct Tickets;
impl TicketValidation for Tickets {
    fn block_tickets(&self) -> Vec<([i32; 3], TicketSet)> {
        Vec::new()
    }
    fn entity_tickets(&self) -> Vec<(u128, TicketSet)> {
        Vec::new()
    }
    fn remove_block_tickets(&mut self, _: [i32; 3]) -> usize {
        0
    }
    fn remove_entity_tickets(&mut self, _: u128) -> usize {
        0
    }
    fn remove_block_ticket(&mut self, _: [i32; 3], _: [i32; 2], _: bool) -> bool {
        false
    }
    fn remove_entity_ticket(&mut self, _: u128, _: [i32; 2], _: bool) -> bool {
        false
    }
}

pub(super) fn run(module: &Module) {
    // A ticket controller of the game's table, which the library's own does not have.
    module.validate_tickets(
        &mut World(Mutex::default()),
        &mut ValidateTicketsEvent {
            dimension: "minecraft:overworld",
            controller: ticket_controller(77),
            validation: &mut Tickets,
        },
    );
    assert_eq!(seen(), [r#"(77, "")"#]);

    let mut hit = Hit {
        writable: true,
        health: std::cell::Cell::new(9.0),
        writes: Vec::new(),
    };
    let read = [
        "(42, 42, Entity(42))",
        "Some(9123)",
        "(Some(9.0), None, Some(20.0))",
        "(1, 100)",
        "(Some(2), true)",
        "(Some(2.5), None)",
        "(Some(3), None)",
        "(Some(true), true)",
    ];
    let seen_hit = damage(module, &mut hit);
    assert_eq!(seen_hit[..8], read);
    assert_eq!(seen_hit[8..], ["(true, false, true, true)", "Some(42)"]);
    assert_eq!(
        hit.writes,
        [
            "push 42 [0.0, 0.5, 0.0]",
            "push 42 [NaN, 0.0, 0.0]",
            "effect 42 9124 20",
            "sound a:b [1.0, 1.0, 1.0] Hostile"
        ]
    );
    hit.writable = false;
    let seen_hit = damage(module, &mut hit);
    assert_eq!(seen_hit[2], "(Some(8.0), None, Some(20.0))");
    assert_eq!(seen_hit[8..], [r#""read only""#]);
    assert_eq!(damage(module, &mut NoHit), [r#""no hit""#]);

    // Worldgen workers configure and ask a mapper the module gave on this thread.
    let (id, mirage) = mod_api::__private::biome_mapper_type_declarations().remove(0);
    assert_eq!(id, "probe:mirage");
    on_worker(|| {
        assert_eq!(mirage.decode("{}").err().as_deref(), Some("no base"));
        let mapper = mirage.decode("a:sand").unwrap();
        assert_eq!(mapper.additional_biomes(), ["probe:oasis", "probe:dune"]);
        assert_eq!(mapper.map("a:sand", [1, 2, 3], 5), Ok(Some(1)));
        assert_eq!(mapper.map("a:sea", [1, 2, 3], 5), Ok(None));
        let refused = mapper.map("a:sand", [-1, 2, 3], 5);
        assert_eq!(refused, Err("no mirage at -1".into()));
    });

    mod_api::__private::install_profile_spans(
        || OBSERVED.load(Ordering::Relaxed),
        |name| {
            saw(format_args!("+{name}"));
            Box::new(Scope(name))
        },
    );
    let mut ticked = || {
        module.client_tick_post(&mut hit, &mut ClientTickPostEvent {});
        seen()
    };
    assert_eq!(ticked(), [r#""between""#, "true"]);
    OBSERVED.store(true, Ordering::Relaxed);
    let scopes = [
        "+outer",
        "+inner",
        "-outer",
        r#""between""#,
        "-inner",
        "+kept",
        "true",
        "-kept",
    ];
    assert_eq!(ticked(), scopes);
    // The guard kept from that call is dropped in this one, where it ends nothing.
    assert_eq!(ticked(), scopes);
}
