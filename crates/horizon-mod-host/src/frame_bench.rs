//! Developer-only Wasm listener. Use the generated Hooks implementation, Wasmtime,
//! production wire codecs and named import on the same real frame as both native mods.
use horizon_mod_package::{Manifest, runtime::Runtime};
use horizon_mod_wasm::fixture;
use mod_api::{__private::native::BuiltMod, Hooks, ModEntry, Side};

// The fixture has no registration or configuration exports. Only forward its
// subscribed frame, through Horizon's generated WasmMod guest proxy.
struct Guest(horizon_mod_wasm::WasmMod);

#[mod_api::__subscriptions]
impl Hooks for Guest {
    fn render_frame(
        &self,
        host: &dyn mod_api::ClientHost,
        event: &mut mod_api::RenderFrameEvent,
    ) -> mod_api::Flow {
        self.0.render_frame(host, event)
    }
}

fn entity_guest(width: u32, legacy: bool) -> String {
    assert!(matches!(width, 1 | 8));
    let mut bytes = mod_api::wire::Writer::new();
    bytes.put(&"minecraft:overworld".to_string());
    assert_eq!(bytes.bytes().len(), 23);
    let mut body = String::new();
    if legacy {
        for (i, byte) in bytes.bytes().iter().enumerate() {
            body.push_str(&format!(
                "i32.const {} i32.const {byte} i32.store8 ",
                3072 + i
            ));
        }
    }
    let legacy = u32::from(legacy);
    body.push_str(&format!(
        r#"
        i32.const 2048 i32.const {width} i32.const {legacy} call $survey i32.store
        i32.const 2052 i32.const 512 global.get $length memory.copy
        i64.const 8796093022212 global.get $length i64.extend_i32_u i64.add
    "#
    ));
    body
}

pub(super) fn install(native: &mut Runtime, mods: &mut Vec<ModEntry>) {
    horizon_client::frame_bench::COUNTERS
        .set(crate::flight_alloc::snapshot)
        .expect("one counter");
    eprintln!("flight listeners before WASM: {}", mods.len());
    if std::env::var_os("HORIZON_FRAME_WASM").is_none() {
        return;
    }
    assert!(native.built().iter().all(|m| m.id != "fixture"));
    let width = std::env::var("HORIZON_ENTITY_BATCH")
        .ok()
        .map(|s| s.parse::<u32>().unwrap());
    let reads: u32 = std::env::var("HORIZON_FRAME_READS")
        .unwrap_or_else(|_| "1".into())
        .parse()
        .unwrap();
    assert!(matches!(reads, 1 | 4096));
    let legacy = std::env::var_os("HORIZON_ENTITY_LEGACY").is_some();
    let calls: &[(&str, &str)] = if width.is_some() && !legacy {
        &[
            ("ClientSession", "client_level"),
            ("ClientHost", "client_entity_batch"),
        ]
    } else if width.is_some() {
        &[("Host", "level"), ("Backend", "level_entities_in")]
    } else {
        &[("ClientHost", "hud_mode")]
    };
    let survey = if width.is_some() {
        include_str!("entities.wat")
    } else {
        ""
    };
    let (imports, shim) = fixture::host_shim(calls);
    let mut keys = fixture::shim_keys(calls);
    keys.push("Hooks::render_frame");
    // Return Flow, followed by the unchanged event. The real game cancels the
    // frame on a checksum mismatch. The controller refuses any such flight.
    let body = if let Some(width) = width {
        eprintln!("entity-bench wasm width={width}");
        fixture::answering(&keys, &entity_guest(width, legacy))
    } else {
        fixture::answering(
            &keys,
            &format!(
                r#"
        i32.const {reads} local.set 1
        loop
          i32.const 0 i32.const 0 i32.const 2048 i32.const 4 call $call0
          i32.const 4 i32.ne if unreachable end
          local.get 2 i32.const 2048 i32.load i32.const 1 i32.add i32.add local.set 2
          local.get 1 i32.const 1 i32.sub local.tee 1 br_if 0
        end
        i32.const 2048 local.get 2 i32.const {reads} i32.ne i32.store
        i32.const 2052 i32.const 512 global.get $length memory.copy
        i64.const 8796093022212 global.get $length i64.extend_i32_u i64.add
    "#
            ),
        )
    };
    let layout = *mod_api::wire::LAYOUT;
    let bytes = wat::parse_str(format!(
        r#"(module
        (@custom "dylink.0" "\01\04\00\00\00\00")
        (import "env" "memory" (memory 1))
        (import "env" "__indirect_function_table" (table 1 funcref))
        {imports}
        (import "horizon" "host_reply" (func $reply (param i32)))
        (global $length (mut i32) (i32.const 0))
        {shim}
        {survey}
        (func (export "horizon_layout") (result i64) i64.const {layout})
        (func (export "horizon_in") (param i32) (result i32)
          local.get 0 global.set $length i32.const 512)
        (func (export "horizon_hook") (param i32) (result i64) (local i32 i32) {body})
    )"#
    ))
    .unwrap();
    let module = fixture::module(&bytes).expect("frame guest");

    let manifest = Manifest::parse(
        "id='fixture'\nname='Frame probe'\nversion='1.0.0'\napi='0.2'\nside='client'\ncapabilities=['registries']",
    ).unwrap();
    native.push_builtin(
        BuiltMod {
            id: "fixture",
            version: "1.0.0",
            side: Side::Client,
        },
        manifest,
    );
    mods.push(ModEntry::wasm("fixture", Box::new(Guest(module))));
    eprintln!(
        "frame-bench wasm reads={reads} module_bytes={}",
        bytes.len()
    );
}
