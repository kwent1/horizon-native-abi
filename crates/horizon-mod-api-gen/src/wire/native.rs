//! What the boundary carries to a trusted native module and not to a WebAssembly one: the
//! methods documented `Not on wasm`, the handlers and contexts they name, and the types whose
//! owned form `mod_vocab::native_calls` writes by hand.
//!
//! The WebAssembly tables never see any of it: generation is in this mode only inside [`Mode`].
use super::ty::{Ty, Types};
use super::{borrowed, calls, codecs, names, prepared, surface_with_index};
use crate::index::Index;
use std::cell::Cell;
use std::collections::HashSet;
use std::path::Path;

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}

/// Whether the native boundary is being generated.
pub(super) fn active() -> bool {
    ACTIVE.get()
}

/// The guest's object for a held `id`. A native one knows the thread its id belongs to.
pub(super) fn held_value() -> &'static str {
    if active() {
        "crate::wire::guest::Held::new(id)"
    } else {
        "crate::wire::guest::Held(id)"
    }
}
/// Writes the id a held object's method starts with.
pub(super) fn held_id() -> &'static str {
    if active() {
        "w.put(&self.id());"
    } else {
        "w.put(&self.0);"
    }
}

/// Generates for the native boundary until it drops.
pub(super) struct Mode(bool);
impl Mode {
    pub(super) fn enter(native: bool) -> Self {
        Self(ACTIVE.replace(native))
    }
}
impl Drop for Mode {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

/// Traits only a native module calls.
pub(super) const IMPORTS: &[&str] = &[
    "feature::RandomSource",
    "ChunkAccess",
    "ChunkBiomes",
    "FeatureContext",
    "PlacementModifierContext",
    "StructurePlacementBiomes",
    "HolderSetLookup",
    "FaceSpritePickers",
    "GoalRegistrarBackend",
    "GoalCxCalls",
    "BehaviorRegistrarBackend",
    "BehaviorCxCalls",
    "BakedModelCalls",
    "HitHost",
    "LivingReads",
    "ProfilerCalls",
];

/// Traits only a native module implements.
pub(super) const EXPORTS: &[&str] = &[
    "EntityPart",
    "GoalCalls",
    "BehaviorCalls",
    "PresetSpawnCenter",
    "BiomeSource",
    "DensityFunctionType",
    "DensityFunction",
    "StructureCandidateSelector",
    "StructurePlacementType",
    "ChunkGenerator",
    "FeatureType",
    "PlacementModifierType",
    "__private::ErasedHolderSetKind",
    "FaceSpritePicker",
    "InventorySlot",
    "BiomeMapperType",
    "BiomeMapper",
];

/// The methods a native module has by a permission its manifest asks for, the check on
/// `horizon_mod_native_bridge::Module` that tells, and what the manifest names it.
pub(super) const PERMITTED: &[(&str, &str, &str, &str)] = &[
    (
        "ClientHost",
        "clipboard_text",
        "permits_clipboard",
        "clipboard",
    ),
    (
        "ClientHost",
        "set_clipboard_text",
        "permits_clipboard",
        "clipboard",
    ),
];

pub(super) const SUBSCRIBED: (&str, &str) = ("EntityPart", "entity_subscribed");

/// Whether a `#[doc(hidden)]` method is one a native module calls.
pub(super) fn hidden_call(owner: &str, name: &str) -> bool {
    active()
        && matches!(
            (owner, name),
            ("ChunkBiomes", "__native_fill")
                | ("Registrar", "add_biome_mapper_type")
                | ("LevelRandomHost", "hit_host" | "hit_host_mut")
                | ("HitHost", "__native_party")
                | ("LivingReads", "__native_hand_item")
        )
}

/// The methods the guest answers through others, each with its whole definition.
const COMPUTED: &[(&str, &str, &str)] = &[
    (
        "ChunkBiomes",
        "fill_biomes_from_noise",
        "fn fill_biomes_from_noise(&mut self, resolver: &mut dyn FnMut([i32; 3]) -> std::borrow::Cow<'static, str>) { let (palette, cells) = crate::native_calls::resolve_biomes(self, resolver); crate::ChunkBiomes::__native_fill(self, palette, cells); }",
    ),
    (
        "HitHost",
        "victim",
        "fn victim(&self) -> Option<crate::LivingView<'_>> { crate::HitHost::__native_party(self, crate::LivingParty::Victim).then(|| crate::LivingView::new(self, crate::LivingParty::Victim)) }",
    ),
    (
        "HitHost",
        "causing",
        "fn causing(&self) -> Option<crate::LivingView<'_>> { crate::HitHost::__native_party(self, crate::LivingParty::Causing).then(|| crate::LivingView::new(self, crate::LivingParty::Causing)) }",
    ),
    (
        "LivingReads",
        "living_view_with_hand_item",
        "fn living_view_with_hand_item(&self, party: crate::LivingParty, hand: crate::Hand, read: &mut dyn FnMut(Option<&crate::ItemStack>)) { read(crate::LivingReads::__native_hand_item(self, party, hand).as_ref()); }",
    ),
];

/// Whether the guest answers a method through others.
pub(super) fn computed(owner: &str, name: &str) -> bool {
    active() && COMPUTED.iter().any(|(o, n, _)| (*o, *n) == (owner, name))
}

/// The definitions the guest answers `owner` with, beyond its calls.
pub(super) fn computed_in(owner: &str) -> String {
    (COMPUTED.iter())
        .filter(|(o, ..)| active() && *o == owner)
        .flat_map(|(.., definition)| [definition, "\n"])
        .collect()
}

/// Whether handlers of trait `owner` may be called and dropped on any thread: it is `Send` and
/// `Sync` by its declaration, or by that of a trait it extends.
pub(super) fn shared(types: &mut Types<'_>, owner: &str) -> Result<bool, String> {
    if owner == super::ERASED {
        return Ok(true);
    }
    let api = types.index.module("mod_api", &[])?;
    let mut pending = vec![(api, super::owner_parts(owner)?.0)];
    let mut auto = HashSet::new();
    while let Some((module, path)) = pending.pop() {
        if let Some(name) = path
            .last()
            .filter(|name| matches!(name.as_str(), "Send" | "Sync"))
        {
            auto.insert(name.clone());
            continue;
        }
        let Ok(crate::index::Found::Item(id)) = types.index.resolve_path(module, &path) else {
            continue;
        };
        let syn::Item::Trait(item) = types.index.item(id) else {
            continue;
        };
        pending.extend(item.supertraits.iter().filter_map(|bound| {
            match bound {
                syn::TypeParamBound::Trait(bound) => Some((
                    id.module,
                    bound
                        .path
                        .segments
                        .iter()
                        .map(|s| s.ident.to_string())
                        .collect(),
                )),
                _ => None,
            }
        }));
    }
    Ok(auto.len() == 2)
}

/// How a type `mod_vocab::native_calls` carries crosses, by the hidden functions it has there.
#[derive(Clone, Debug)]
pub(super) enum Lent {
    /// The game serves the calls of this trait for the time of one call.
    Frame(String),
    /// It is copied out as this type, and what the module left is applied to it.
    Mirror(Ty),
}

/// Reads how the type named `name` in `module` is lent, from the vocabulary's sources.
pub(super) fn lent(types: &mut Types<'_>, name: &str) -> Result<Option<Lent>, String> {
    if !active() {
        return Ok(None);
    }
    let mut found = None;
    for area in ["baking", "brain", "values"] {
        let module = types
            .index
            .module("mod_api", &["native_calls".into(), area.into()])?;
        for item in &types.index.modules[module].items {
            let syn::Item::Impl(item) = item else {
                continue;
            };
            if item.trait_.is_some()
                || !matches!(&*item.self_ty, syn::Type::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == name))
            {
                continue;
            }
            for function in &item.items {
                let syn::ImplItem::Fn(function) = function else {
                    continue;
                };
                if function.sig.ident == "__native_frame" || function.sig.ident == "__native_apply"
                {
                    found = Some((module, function.sig.clone()));
                }
            }
        }
    }
    let Some((module, sig)) = found else {
        return Ok(None);
    };
    if sig.ident == "__native_apply" {
        let Some(syn::FnArg::Typed(owned)) = sig.inputs.last() else {
            return Err(format!("{name}::__native_apply takes no owned value"));
        };
        return Ok(Some(Lent::Mirror(types.ty(module, &owned.ty, &[])?)));
    }
    match &sig.output {
        syn::ReturnType::Type(_, ty) => match types.ty(module, ty, &[])? {
            Ty::Dyn(calls, true) => Ok(Some(Lent::Frame(calls))),
            _ => Err(format!("{name}::__native_frame lends no trait")),
        },
        syn::ReturnType::Default => Err(format!("{name}::__native_frame lends nothing")),
    }
}

/// A frame's setup on the guest: its remote, then the value over it, both named after `name`.
pub(super) fn frame_in_guest(rust: &str, name: &str) -> String {
    format!(
        "let mut {name}_guest = Guest; let mut {name}_remote = {rust}::__native_remote(&mut {name}_guest); let mut {name} = {rust}::__native_from(&mut {name}_remote);"
    )
}

/// The helpers and tables of the native boundary: the vocabulary's half, without the helpers
/// `wasm`, the WebAssembly one, already has, and the guest's.
pub(crate) fn generate(
    root: &Path,
    index: Index<'_>,
    providers: &str,
    wasm: &str,
) -> Result<super::Generated, String> {
    let _mode = Mode::enter(true);
    let mut index = index;
    index.add_included("capability_providers_generated.rs", providers.to_owned());
    let surface = surface_with_index(root, index, None, None)?;
    names::check_names(&surface.methods)?;
    let codecs = codecs::Codecs::read(root, &surface.types.index)?;
    let shared: HashSet<&str> = wasm.lines().collect();
    let mut wire: String = renamed(&borrowed::calls(&surface.types))
        .lines()
        .filter(|line| line.starts_with("//") || !shared.contains(line))
        .flat_map(|line| [line, "\n"])
        .collect();
    wire.push_str(&renamed(&names::layouts(
        &surface.types,
        &surface.methods,
        &surface.dropped,
        &codecs,
    )));
    let prepared = crate::Catalog::load(root)?
        .hooks
        .into_iter()
        .filter_map(|hook| hook.prepared.map(|field| (hook.name, field)))
        .collect::<Vec<_>>();
    wire.push_str(&core(
        &codecs,
        &prepared::describe(&surface.methods, &prepared)?,
    ));
    let mut guest = calls::guest(
        &surface.types,
        &surface.methods,
        &surface.dropped,
        &surface.excused,
        &surface.parts,
    );
    guest.push_str(&calls::hook_names(&surface.hooks));
    guest.push_str(&calls::dispatch(&surface.types, &surface.methods, &prepared).0);
    let mut sources = surface.types.index.read.take();
    sources.extend(codecs.sources);
    Ok(super::Generated {
        wire,
        guest: renamed(&guest),
        sources,
    })
}

/// What a native module and the game compare beside the calls: the transport, which has to be the
/// same, and each prepared hook's own entries, which matter only to a mod with that hook.
fn core(codecs: &codecs::Codecs, abis: &[prepared::Abi]) -> String {
    let mut code = format!(
        "/// What every native module and the game must agree on exactly.\n#[doc(hidden)]\npub fn native_core_layout() -> u64 {{ let mut hash = crate::wire::layout_mix(crate::wire::layout_name(\"native core\"), {:#x}); {} for &(name, value) in crate::wire::PROTOCOL {{ hash = crate::wire::layout_mix(crate::wire::layout_mix(hash, crate::wire::layout_name(name)), value); }} hash }}\n/// Each prepared hook, with the layout of the calls that prepare, ask and release it.\n#[doc(hidden)]\npub fn native_prepared_layouts() -> ::std::vec::Vec<(&'static str, u64)> {{ vec![",
        super::core(
            codecs.shared(&super::CONTROL_OWNED.join(" ")),
            super::FILE_ROOTS
        ),
        super::control(),
    );
    for abi in abis {
        let abi = std::slice::from_ref(abi);
        code.push_str(&format!(
            "({:?}, crate::wire::layout_mix({{ {} }}, {:#x})),",
            abi[0].hook,
            prepared::layout_code(abi),
            codecs.reached(&super::core_owned(abi).join(" ")),
        ));
    }
    code.push_str("] }\n");
    code
}

/// The vocabulary holds both boundaries' helpers and tables side by side, numbered apart.
pub(super) fn renamed(code: &str) -> String {
    [
        ("__wire_record_", "__native_record_"),
        ("call_layouts_before_codecs", "native_layouts_before_codecs"),
        ("call_layouts", "native_call_layouts"),
        ("owned_layouts", "native_owned_layouts"),
    ]
    .iter()
    .fold(code.to_owned(), |code, (from, to)| code.replace(from, to))
}
