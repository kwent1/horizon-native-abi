//! Shape coverage for the native differential fixtures. A shape is a distinct lowering/
//! lifting form, not the name of each ordinary value implementing Wire. Methods with the
//! same form can share a fixture; the import and export directions cannot share credit.
use super::ty::{BorrowedShape, List, Ty, Types};
use super::{Method, Surface, calls, native};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

type Shapes = BTreeSet<String>;

/// Discover the forms in a method's actual argument/return types, recursively through
/// generated borrowed records. Ordinary owned values use their own Wire implementations.
fn shape(types: &Types<'_>, ty: &Ty, role: &str, out: &mut Shapes, seen: &mut Vec<usize>) {
    let mut add = |kind: &str| {
        out.insert(format!("{role}:{kind}"));
    };
    match ty {
        Ty::Unit => add("unit"),
        Ty::Prim(name) => add(&format!("primitive:{name}")),
        Ty::Wide(name) => add(&format!("wide:{name}")),
        Ty::Duration => add("duration"),
        Ty::Str(kind) => add(&format!("string:{kind:?}")),
        Ty::List(item, kind) => {
            add(&format!("list:{kind:?}"));
            if matches!(kind, List::Slice) && calls::has_ref_in_data(ty) {
                add("slice-with-borrowed-elements");
            }
            shape(types, item, role, out, seen);
        }
        Ty::Option(item) => {
            add("option");
            if matches!(
                **item,
                Ty::Ref(..)
                    | Ty::Str(super::ty::Str::Borrowed | super::ty::Str::Static)
                    | Ty::List(_, List::Slice)
            ) {
                add("optional-borrow");
            }
            shape(types, item, role, out, seen);
        }
        Ty::Result(ok, error) => {
            add("result");
            shape(types, ok, role, out, seen);
            shape(types, error, role, out, seen);
        }
        Ty::Tuple(items) => {
            add("tuple");
            for item in items {
                shape(types, item, role, out, seen);
            }
        }
        Ty::Array(item, _) => {
            add("array");
            shape(types, item, role, out, seen);
        }
        Ty::Ref(item, mutable) => {
            add(if *mutable { "mut-ref" } else { "ref" });
            shape(types, item, role, out, seen);
        }
        Ty::Boxed(item) => {
            add("box");
            shape(types, item, role, out, seen);
        }
        Ty::Shared(item) => {
            add("arc");
            shape(types, item, role, out, seen);
        }
        Ty::Dyn(_, mutable) => add(if *mutable { "frame-mut" } else { "frame-ref" }),
        Ty::StrPairVisitor => add("str-pair-visitor"),
        Ty::Handler(name, boxed) => {
            add(if *boxed { "handler-box" } else { "handler-arc" });
            add(if types.shared.contains(name) {
                "handler-shared"
            } else {
                "handler-thread-local"
            });
        }
        Ty::Named(def) => {
            let index = *def;
            let def = &types.defs[index];
            if matches!(def.rust.as_str(), "std::path::Path" | "std::path::PathBuf") {
                add("path");
            } else if def.rust == "mod_api::TicketController" {
                add("ticket-controller");
            } else if !types.borrows(index) {
                add("named-wire");
            } else if !seen.contains(&index) {
                seen.push(index);
                if let Some(lent) = &def.native {
                    match lent {
                        native::Lent::Frame(_) => add("named-frame"),
                        native::Lent::Mirror(owned) => {
                            add("named-mirror");
                            shape(types, owned, role, out, seen);
                        }
                    }
                } else {
                    match &def.borrowed {
                        BorrowedShape::Record(_) => add("borrowed-record"),
                        BorrowedShape::TupleRecord(_) => add("borrowed-tuple-record"),
                        BorrowedShape::Variant(_) => add("borrowed-variant"),
                        BorrowedShape::None => add("borrowed-owned"),
                    }
                    if def.append.is_some() {
                        add("borrowed-append");
                    }
                    if def.projection.is_some() {
                        add("borrowed-projection");
                    }
                    if def.view.is_some() {
                        add("borrowed-view");
                    }
                    if let Some(fields) = def.borrow_fields() {
                        for field in fields {
                            shape(types, &field.ty, role, out, seen);
                        }
                    } else if let BorrowedShape::Variant(cases) = &def.borrowed {
                        for case in cases {
                            for ty in &case.payload {
                                shape(types, ty, role, out, seen);
                            }
                        }
                    }
                    if let Some(append) = &def.append {
                        shape(types, &append.element, role, out, seen);
                    }
                    if let Some(view) = &def.view {
                        shape(types, &view.snapshot, role, out, seen);
                    }
                }
                seen.pop();
            }
        }
    }
}

fn method_shapes(
    types: &Types<'_>,
    m: &Method,
    direction: &str,
    held: bool,
    prepared: bool,
) -> Shapes {
    let mut out = Shapes::new();
    if held {
        out.insert("import:held-handler-call".to_owned());
    }
    if direction == "import" && super::frame_accessor(m) {
        // An infallible accessor is a local proxy, not a serialized return. Its later
        // methods cross, as do the success/failure of a fallible or optional accessor.
        out.insert("import:local-frame-accessor".to_owned());
        return out;
    }
    if direction == "import" && super::optional_frame_accessor(m).is_some() {
        out.insert("import:return:optional-frame-accessor".to_owned());
    } else if direction == "import" && super::fallible_frame_accessor(m).is_some() {
        out.insert("import:return:fallible-frame-accessor".to_owned());
    }
    // These are dedicated branches of the generated boundary, not ordinary
    // owned Wire values or generic borrowed writeback.
    if direction == "export" {
        match (m.owner, m.name.as_str()) {
            ("BlockEntityPart", "block_entity_on_load") => {
                out.insert("export:arg:published-attachment".to_owned());
            }
            ("Hooks", "register_render_pipelines") => {
                out.insert("export:arg:append-pipelines".to_owned());
            }
            ("IPayloadHandler", "handle") => {
                out.insert("export:return:busy-original-buffer".to_owned());
            }
            _ => {}
        }
    }
    if prepared {
        out.insert("export:prepared-hook".to_owned());
    }
    if super::subscriptions().any(|(owner, name)| m.owner == owner && m.name == name) {
        out.insert("export:subscription".to_owned());
    }
    if direction == "import" && calls::counted_ids(&m.ret) {
        out.insert("import:return:counted-ids".to_owned());
    }
    if direction == "import"
        && super::PUBLISHED_FORMS
            .iter()
            .any(|(owner, name, _)| m.owner == *owner && m.name == *name)
    {
        out.insert("import:arg:published-form".to_owned());
    }
    if direction == "import"
        && super::native::PERMITTED
            .iter()
            .any(|(owner, name, ..)| m.owner == *owner && m.name == *name)
    {
        out.insert("import:permission".to_owned());
    }
    if direction == "import" && m.owner == "ConfigFiles" {
        out.insert("import:file-root".to_owned());
    }
    if direction == "import"
        && !held
        && m.owner != "ConfigFiles"
        && m.ret != Ty::Str(super::ty::Str::Static)
        && super::optional_frame_accessor(m).is_none()
        && super::fallible_frame_accessor(m).is_none()
        && m.params
            .iter()
            .all(|(_, ty)| calls::fixed_size(types, ty).is_some())
    {
        // The guest's fixed stack writer omits a dynamic buffer. It is a
        // separate exercised path, including the empty-input fast call.
        out.insert(
            if m.params.is_empty() {
                "import:arg:fixed-empty"
            } else {
                "import:arg:fixed-buffer"
            }
            .to_owned(),
        );
    }
    for (_, ty) in &m.params {
        if calls::is_storage_page_ref(types, ty) {
            out.insert(format!("{direction}:arg:storage-page-writeback"));
        }
        if direction == "import" {
            if matches!(ty, Ty::Str(super::ty::Str::Borrowed)) {
                out.insert("import:arg:direct-utf8".to_owned());
            }
            if matches!(ty, Ty::Array(item, _) if matches!(**item, Ty::Prim(_))) {
                out.insert("import:arg:primitive-array".to_owned());
            }
            if calls::mutable_scalar(ty) {
                out.insert("import:arg:scalar-writeback".to_owned());
            } else if calls::mutable_writeback(types, ty) && !calls::is_storage_page_ref(types, ty)
            {
                out.insert("import:arg:owned-writeback".to_owned());
            }
        } else if let Ty::Ref(inner, true) = ty {
            if matches!(**inner, Ty::List(_, List::Slice)) {
                out.insert("export:arg:slice-writeback".to_owned());
            }
            if let Ty::Named(d) = &**inner
                && types.borrows(*d)
                && let Some(leaves) = calls::writeback_fields(types, *d, "event", true)
            {
                for leaf in leaves {
                    if leaf.optional && leaf.view {
                        out.insert("export:arg:optional-view-writeback".to_owned());
                    } else if leaf.optional {
                        out.insert("export:arg:optional-ref-writeback".to_owned());
                    }
                    if leaf.view && types.defs[*d].rust.ends_with("BlockEntityTickEvent") {
                        out.insert("export:arg:conditional-view-writeback".to_owned());
                    }
                    if leaf.owned == "mod_api::TicketController" {
                        out.insert("export:arg:ticket-controller-writeback".to_owned());
                    }
                    if leaf.owned.starts_with("Vec<")
                        && leaf.owned.contains("mod_api")
                        && !leaf.append
                        && !leaf.view
                        && !leaf.optional
                        && !(m.owner == "Hooks"
                            && m.name == "register_render_pipelines"
                            && leaf.path.ends_with(".pipelines"))
                    {
                        out.insert("export:arg:owned-list-writeback".to_owned());
                    }
                }
            }
        }
        shape(
            types,
            ty,
            &format!("{direction}:arg"),
            &mut out,
            &mut Vec::new(),
        );
        if direction == "import" && calls::mutable_writeback(types, ty) {
            out.insert("import:arg:writeback".to_owned());
        }
    }
    shape(
        types,
        &m.ret,
        &format!("{direction}:return"),
        &mut out,
        &mut Vec::new(),
    );
    out
}

/// Direct handler ownership can cross in either direction. In an import, the
/// arguments originate in the guest and the result in the game; in an export
/// the reverse is true. A held call is another import, not another export.
fn handler_types(types: &Types<'_>, ty: &Ty, out: &mut Shapes, seen: &mut Vec<usize>) {
    match ty {
        Ty::Handler(name, _) => {
            out.insert(name.clone());
        }
        Ty::List(item, _)
        | Ty::Option(item)
        | Ty::Array(item, _)
        | Ty::Ref(item, _)
        | Ty::Boxed(item)
        | Ty::Shared(item) => handler_types(types, item, out, seen),
        Ty::Result(ok, error) => {
            handler_types(types, ok, out, seen);
            handler_types(types, error, out, seen);
        }
        Ty::Tuple(items) => {
            for item in items {
                handler_types(types, item, out, seen);
            }
        }
        Ty::Named(index) if types.borrows(*index) && !seen.contains(index) => {
            seen.push(*index);
            let def = &types.defs[*index];
            if let Some(native::Lent::Mirror(owned)) = &def.native {
                handler_types(types, owned, out, seen);
            }
            if let Some(fields) = def.borrow_fields() {
                for field in fields {
                    handler_types(types, &field.ty, out, seen);
                }
            } else if let BorrowedShape::Variant(cases) = &def.borrowed {
                for case in cases {
                    for payload in &case.payload {
                        handler_types(types, payload, out, seen);
                    }
                }
            }
            if let Some(append) = &def.append {
                handler_types(types, &append.element, out, seen);
            }
            if let Some(view) = &def.view {
                handler_types(types, &view.snapshot, out, seen);
            }
            seen.pop();
        }
        _ => {}
    }
}

/// Ordinary owned Wire records can hide a handler beneath a named type or a
/// type alias. Do not prune an export if any such definition references the
/// trait (even where the record is only returned by the game). This is a
/// conservative guard: capability enums with hidden/generated handlers remain
/// in the inventory unless direct ownership proves a game-only direction.
fn opaque_handler_reference(types: &Types<'_>, owner: &str) -> bool {
    use quote::ToTokens;
    use syn::Item;
    if syn::parse_str::<syn::Ident>(owner).is_err() {
        return true;
    }
    let mentions = |ty: &syn::Type, aliases: &Shapes| {
        ty.to_token_stream()
            .to_string()
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|word| aliases.contains(word))
    };
    let mut aliases = BTreeSet::from([owner.to_owned()]);
    loop {
        let mut found = Vec::new();
        for module in &types.index.modules {
            for item in &module.items {
                if let Item::Type(alias) = item
                    && mentions(&alias.ty, &aliases)
                    && !aliases.contains(&alias.ident.to_string())
                {
                    found.push(alias.ident.to_string());
                }
            }
        }
        if found.is_empty() {
            break;
        }
        aliases.extend(found);
    }
    types
        .by_item
        .iter()
        .filter(|(_, index)| !types.borrows(**index))
        .any(|(id, _)| match types.index.item(*id) {
            Item::Struct(record) => record
                .fields
                .iter()
                .any(|field| mentions(&field.ty, &aliases)),
            Item::Enum(variant) => variant.variants.iter().any(|case| {
                case.fields
                    .iter()
                    .any(|field| mentions(&field.ty, &aliases))
            }),
            _ => false,
        })
}

/// Generated held-resource traits have symmetric stubs, even when no API can
/// give the game an object implemented by a mod. For a game-owned-only handler
/// (e.g. an audio stream returned to its caller), only the held-import route is
/// actually reachable. Keep unknown/opaque transfers and explicit root exports:
/// adding a mod-supplied argument/result immediately restores the export shapes.
fn game_only_handlers(surface: &Surface<'_>) -> Shapes {
    let mut game = Shapes::new();
    let mut guest = Shapes::new();
    for m in &surface.methods {
        let export = super::exports().contains(&m.owner);
        if export {
            for (_, ty) in &m.params {
                handler_types(&surface.types, ty, &mut game, &mut Vec::new());
            }
            handler_types(&surface.types, &m.ret, &mut guest, &mut Vec::new());
        }
        if !export || super::held(m.owner) {
            for (_, ty) in &m.params {
                handler_types(&surface.types, ty, &mut guest, &mut Vec::new());
            }
            handler_types(&surface.types, &m.ret, &mut game, &mut Vec::new());
        }
    }
    game.difference(&guest)
        .filter(|owner| super::held(owner) && !opaque_handler_reference(&surface.types, owner))
        .cloned()
        .collect()
}

/// The generated host's own current gap tables determine which direction of a method
/// is supported. Do not infer support from the checked-in coverage or a manually
/// maintained list: a newly supported direction needs fixture coverage as well.
pub(super) fn generate(
    surface: &Surface<'_>,
    import_gaps: &[String],
    export_gaps: &[String],
    prepared_hooks: &[(String, String)],
) -> String {
    let mut methods = BTreeMap::new();
    let game_only = game_only_handlers(surface);
    for m in surface.methods.iter().chain(&surface.dropped) {
        let name = format!("{}::{}", m.owner, m.name);
        let local = super::frame_accessor(m);
        if !local && surface.dropped.iter().any(|d| std::ptr::eq(d, m)) {
            continue;
        }
        let export = super::exports().contains(&m.owner);
        if export && !game_only.contains(m.owner) && !export_gaps.contains(&name) {
            let prepared = prepared_hooks.iter().any(|(name, _)| m.name == *name);
            methods.insert(
                format!("export:{name}"),
                method_shapes(&surface.types, m, "export", false, prepared),
            );
        }
        let denied = super::WASM_DENIED
            .iter()
            .any(|(owner, name, _)| m.owner == *owner && m.name == *name);
        let permitted = super::native::PERMITTED
            .iter()
            .any(|(owner, name, ..)| m.owner == *owner && m.name == *name);
        if !export && (local || !import_gaps.contains(&name)) && (!denied || permitted) {
            methods.insert(
                format!("import:{name}"),
                method_shapes(&surface.types, m, "import", false, false),
            );
        }
        if super::held(m.owner) && !import_gaps.contains(&format!("held-{name}")) {
            methods.insert(
                format!("held:{name}"),
                method_shapes(&surface.types, m, "import", true, false),
            );
        }
    }
    // The explicit fixture claims live in the examples, not here. A changing method
    // can expose a new shape without allowing an old fixture to claim it automatically.
    let mut code = String::from("pub const CONFORMANCE_SHAPES: &[(&str, &[&str])] = &[\n");
    for (method, shapes) in methods {
        let shapes = shapes.into_iter().collect::<Vec<_>>();
        writeln!(code, "({method:?}, &{shapes:?}),").unwrap();
    }
    code.push_str("];\n");
    code
}
