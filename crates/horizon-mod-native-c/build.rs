//! Derive just the requested vocabulary. No game build number, catalog position or docs.
use quote::{ToTokens, quote};
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};
use syn::{Item, TraitItem};

fn read(path: &str) -> Vec<Item> {
    let file = format!("../horizon-mod-vocab/src/{path}.rs");
    println!("cargo:rerun-if-changed={file}");
    syn::parse_file(&fs::read_to_string(file).unwrap())
        .unwrap()
        .items
}

fn method(path: &str, owner: &str, name: &str) -> syn::TraitItemFn {
    for item in read(path) {
        if let Item::Trait(area) = item
            && area.ident == owner
        {
            for member in area.items {
                if let TraitItem::Fn(mut method) = member
                    && method.sig.ident == name
                {
                    method.attrs.retain(|a| !a.path().is_ident("doc"));
                    return method;
                }
            }
        }
    }
    panic!("missing {owner}::{name}");
}

fn fingerprint(text: &str) -> u64 {
    u64::from_le_bytes(Sha256::digest(text.as_bytes())[..8].try_into().unwrap())
}

fn main() {
    let hook = method("hooks/client_setup", "Hooks", "client_setup");
    let frame = method("hooks/render_frame", "Hooks", "render_frame");
    let level = method("host/entities", "EntitiesHost", "level");
    let entities = method("host/levels", "LevelsBackend", "level_entities_in");
    let entity_id = fingerprint("LevelRef::entities_in@overworld");
    let entity_hash = fingerprint(&format!(
        "{}|{}|minecraft:overworld|C(u64,*Box6f64,*Row(u64,u32,u32),u32)->i32|owned:64|negative:error",
        level.to_token_stream(),
        entities.to_token_stream()
    ));
    let ids = method(
        "host/client_view",
        "ClientViewClientHost",
        "client_entity_batch",
    );
    let ids_id = fingerprint("ClientHost::client_entity_batch@overworld_ids");
    let ids_hash = fingerprint(&format!(
        "{}|{}|minecraft:overworld|C(u64,*Box6f64,*u32,u32)->i32|owned:64|negative:error",
        level.to_token_stream(),
        ids.to_token_stream()
    ));
    let frame_name = &frame.sig.ident;
    let frame_id = fingerprint(&format!("Hooks::{frame_name}"));
    let frame_hash = fingerprint(&format!(
        "{}|C(*const HostV1,u32,u64)->i32|sync:client:world_frame|uncancelled:continue=0,cancel=1",
        frame.to_token_stream()
    ));
    let call = method("host/client_view", "ClientViewClientHost", "hud_mode");
    let mode = read("client/hud_mode")
        .into_iter()
        .find_map(|item| match item {
            Item::Enum(e) if e.ident == "HudMode" => Some(e),
            _ => None,
        })
        .unwrap();
    let variants: Vec<_> = mode
        .variants
        .iter()
        .map(|v| {
            assert!(matches!(v.fields, syn::Fields::Unit) && v.discriminant.is_none());
            &v.ident
        })
        .collect();
    let tags: Vec<_> = (0..i32::try_from(variants.len()).unwrap()).collect();
    let mapping = quote! { #(#variants = #tags),* };
    let hook_name = &hook.sig.ident;
    let call_sig = &call.sig;
    let call_name = &call.sig.ident;
    let hook_id = fingerprint(&format!("Hooks::{hook_name}"));
    let call_id = fingerprint(&format!("ClientHost::{call_name}"));
    let hook_hash = fingerprint(&format!(
        "{}|C(*const HostV1,u32,u64)->i32|sync:client:once",
        hook.to_token_stream()
    ));
    let call_hash = fingerprint(&format!(
        "{}|C(u64)->i32|negative:error|{mapping}",
        call.to_token_stream()
    ));
    let target = env::var("TARGET").unwrap();
    let target_hash = fingerprint(&target);
    let core = fingerprint(
        "horizon.native.c/1|C(out:Descriptor*,capacity:u32)->i32|Header(size:u32,major:u16,minor:u16,core:u64,target:u64)|Item(id:u64,sig:u64)|Descriptor(Header,hook:Item,call:Item,manifest:u64,callback)|Host(Header,call:Item,read)|scoped:u64:thread:no-nesting|ok:0,invalid:-1,abi:-2,panic:-3,tag:-4",
    );
    let generated = quote! {
        pub const TARGET: &str = #target;
        pub const TARGET_HASH: u64 = #target_hash;
        pub const CORE: u64 = #core;
        pub const HOOK: Item = Item { id: #hook_id, signature: #hook_hash };
        pub const ENTITY_CALL: Item = Item { id: #entity_id, signature: #entity_hash };
        pub const ENTITY_IDS_CALL: Item = Item { id: #ids_id, signature: #ids_hash };
        pub const FRAME_HOOK: Item = Item { id: #frame_id, signature: #frame_hash };
        pub const CALL: Item = Item { id: #call_id, signature: #call_hash };
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        #[repr(i32)]
        pub enum HudMode { #mapping }
        impl HudMode {
            pub fn decode(tag: i32) -> Option<Self> {
                match tag { #(#tags => Some(Self::#variants),)* _ => None }
            }
        }
        #[macro_export]
        macro_rules! encode_hud_mode {
            ($value:expr) => {{
                use mod_api::HudMode;
                match $value { #(HudMode::#variants => #tags,)* _ => $crate::BAD_TAG }
            }};
        }
        pub trait ClientHost {
            #call_sig;
            /// Scoped projection of LevelRef::entities_in for the current overworld.
            fn overworld_entities_in(&self, _min:[f64;3], _max:[f64;3]) -> Option<EntityBatch> { None }
            /// Owned network IDs for immediate use within the displayed overworld.
            /// Use overworld_entities_in when retaining an entity across world epochs.
            fn overworld_entity_ids(&self, min:[f64;3], max:[f64;3]) -> Option<EntityIds> {
                self.overworld_entities_in(min,max).map(EntityIds::from)
            }
        }
        impl ClientHost for Client {
            #call_sig {
                HudMode::decode((self.read.expect("undeclared hud_mode"))(self.handle)).expect("native-c: hud_mode failed")
            }
            fn overworld_entities_in(&self,min:[f64;3],max:[f64;3])->Option<EntityBatch>{
                self.query(min,max)
            }
            fn overworld_entity_ids(&self,min:[f64;3],max:[f64;3])->Option<EntityIds>{
                self.query_ids(min,max)
            }
        }
        pub struct ClientSetupEvent;
        pub struct RenderFrameEvent { pub cancelled: bool }
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        #[repr(i32)]
        pub enum Flow { Continue = 0, Cancel = 1 }
        pub trait Hooks {
            fn #hook_name(&self, _host: &mut dyn ClientHost, _event: &mut ClientSetupEvent) {}
            fn #frame_name(&self, _host: &dyn ClientHost, _event: &mut RenderFrameEvent) -> Flow {
                Flow::Continue
            }
        }
    };
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("api.rs"),
        generated.to_string(),
    )
    .unwrap();
}
