//! Links: a `HEAD` or `RETURN` mixin's own copy of its target, which calls the next change of the
//! same function instead of holding the function's body, so that mods compiled apart can each have
//! one (`mod_vocab::line_up` joins them when the game starts).
use super::{LoopSlots, Source};
use crate::functions::FunctionIndex;
use quote::{format_ident, quote};
use std::path::Path;
use syn::{FnArg, Pat, ReturnType, Type};

/// A `HEAD` or `RETURN` row that may be a link.
#[derive(Debug, Clone)]
pub struct LinkRow {
    pub target: String,
    /// Whether it is a `RETURN` row.
    pub result: bool,
    /// The `value` of each of its bindings.
    pub bindings: Vec<String>,
}

/// Which of `rows` can be links. One that can't is applied to the function's body with the mod's
/// other mixins: what it reads is there only, or can't outlive the call of the next change.
pub fn links(
    root: &Path,
    index: &FunctionIndex,
    loops: &[LoopSlots],
    rows: &[LinkRow],
) -> Vec<bool> {
    let Ok(mut source) = Source::indexed(root, index) else {
        return vec![false; rows.len()];
    };
    rows.iter()
        .map(|row| {
            // A published loop's copies call each other by name.
            let in_loop = (loops.iter()).any(|l| {
                l.published.entry == row.target || l.published.generic_target() == row.target
            });
            !in_loop
                && index
                    .found(&mut source, &row.target)
                    .is_ok_and(|found| can_link(&found.function.sig, row))
        })
        .collect()
}

/// Which of `targets` have a macro in their body. horizon-mixins refuses a `RETURN` there when it
/// can't tell which macro it is; a link doesn't read the body.
pub fn with_macros<'a>(
    root: &Path,
    index: &FunctionIndex,
    targets: impl Iterator<Item = &'a str>,
) -> Vec<&'a str> {
    struct Macros(bool);
    impl<'ast> syn::visit::Visit<'ast> for Macros {
        fn visit_macro(&mut self, _: &'ast syn::Macro) {
            self.0 = true;
        }
    }
    let Ok(mut source) = Source::indexed(root, index) else {
        return Vec::new();
    };
    targets
        .filter(|target| {
            index.found(&mut source, target).is_ok_and(|found| {
                let mut macros = Macros(false);
                syn::visit::Visit::visit_block(&mut macros, &found.function.block);
                macros.0
            })
        })
        .collect()
}

fn can_link(sig: &syn::Signature, row: &LinkRow) -> bool {
    let mut parameters = Vec::new();
    for input in &sig.inputs {
        match input {
            FnArg::Receiver(_) => parameters.push(("self".to_owned(), true, false)),
            FnArg::Typed(typed) => {
                let Pat::Ident(pat) = &*typed.pat else {
                    return false;
                };
                if pat.by_ref.is_some() || pat.subpat.is_some() {
                    return false;
                }
                let (kept, copied) = keeps(&typed.ty);
                parameters.push((pat.ident.to_string(), kept, copied));
            }
        }
    }
    // A borrowed result may hold a borrow of `self` as far as the next change's type says.
    let mut borrowed = Borrowed(false);
    if let ReturnType::Type(_, ty) = &sig.output {
        syn::visit::Visit::visit_type(&mut borrowed, ty);
    }
    row.bindings.iter().all(|value| {
        let value: String = value.split_whitespace().collect();
        if value.starts_with('$') {
            return row.result && value == "$value";
        }
        let mutable = value.starts_with("&mut");
        let by_value = !value.starts_with('&');
        let name = value
            .trim_start_matches("&mut")
            .trim_start_matches(['&', '*', '(']);
        let name = name.trim_end_matches(')');
        parameters.iter().any(|(known, kept, copied)| {
            known == name
                && match row.result {
                    // The next change has been given the parameter by now.
                    true => *kept && (!borrowed.0 || (!mutable && *copied)),
                    // The next change still needs it.
                    false => *kept || !by_value,
                }
        })
    })
}

/// Whether a parameter of type `ty` can be used after it was passed on, and whether that is
/// because it was copied.
fn keeps(ty: &Type) -> (bool, bool) {
    const PRIMITIVES: &[&str] = &[
        "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16",
        "u32", "u64", "u128", "usize",
    ];
    match ty {
        Type::Reference(reference) => (true, reference.mutability.is_none()),
        Type::Path(path) => {
            let copied = PRIMITIVES.iter().any(|name| path.path.is_ident(name));
            (copied, copied)
        }
        _ => (false, false),
    }
}

struct Borrowed(bool);
impl<'ast> syn::visit::Visit<'ast> for Borrowed {
    fn visit_type_reference(&mut self, _: &'ast syn::TypeReference) {
        self.0 = true;
    }
    fn visit_lifetime(&mut self, lifetime: &'ast syn::Lifetime) {
        self.0 |= lifetime.ident != "static";
    }
    // `Ref<T>` with its lifetime left out can't be told from a type that has none.
    fn visit_path_segment(&mut self, segment: &'ast syn::PathSegment) {
        const HOLDERS: &[&str] = &["Ref", "RefMut", "Cow", "Iter", "IterMut", "Drain"];
        self.0 |= HOLDERS.iter().any(|name| segment.ident == name);
        syn::visit::visit_path_segment(self, segment);
    }
    fn visit_type_impl_trait(&mut self, _: &'ast syn::TypeImplTrait) {
        self.0 = true;
    }
}

/// The items of link `number` of a function: the function horizon-mixins patches, `name`, whose
/// body only calls the next change through `forward`, and `parts`, what the game's line needs.
pub(super) struct Items {
    pub name: syn::Ident,
    pub parts: syn::Ident,
    /// The two functions' signatures, `name`'s first.
    pub signatures: [syn::Signature; 2],
    /// Their bodies.
    pub bodies: [proc_macro2::TokenStream; 2],
    /// The cell the next change is found in.
    pub cell: proc_macro2::TokenStream,
    pub cell_name: syn::Ident,
}

/// `sig` is the copied function's signature, as valid where the copy is; `function` its name in
/// the game and `tag` that with its type's; `body` the path that
/// calls the unlinked copy, for a line that ends with this link.
pub(super) fn items(
    sig: &syn::Signature,
    number: usize,
    (function, tag): (&syn::Ident, &str),
    method: bool,
    body: &proc_macro2::TokenStream,
) -> Items {
    let name = format_ident!("__fnr_link_{}_{}", number, function);
    let forward = format_ident!("__fnr_next_{}_{}", number, function);
    let cell_name = format_ident!("__FNR_NEXT_{}_{}", number, tag);
    let arguments: Vec<syn::Ident> = (sig.inputs.iter())
        .filter_map(|input| match input {
            FnArg::Typed(typed) => match &*typed.pat {
                Pat::Ident(pat) => Some(pat.ident.clone()),
                _ => None,
            },
            FnArg::Receiver(_) => None,
        })
        .collect();
    let receiver = sig.receiver().map(|_| quote!(self,));
    let ty = crate::replace::pointer_type(sig);
    let mut own = sig.clone();
    own.ident = name.clone();
    let mut next = sig.clone();
    next.ident = forward.clone();
    // Only the link itself, whose helpers may change its parameters, binds them as `mut`.
    for input in &mut next.inputs {
        if let FnArg::Typed(typed) = input
            && let Pat::Ident(pat) = &mut *typed.pat
        {
            pat.mutability = None;
        }
    }
    let call = match (method, &receiver) {
        (true, Some(_)) => quote!(self.#forward(#(#arguments),*)),
        (true, None) => quote!(Self::#forward(#(#arguments),*)),
        (false, _) => quote!(#forward(#(#arguments),*)),
    };
    // The call is over before a `RETURN` row's helper borrows what it was given.
    let call = quote! {
        let __fnr_value = #call;
        __fnr_value
    };
    let forwarded = quote! {
        let next = #cell_name.load(::core::sync::atomic::Ordering::Acquire);
        if next.is_null() {
            return #body(#receiver #(#arguments),*);
        }
        // SAFETY: only `mod_vocab::line_up` stores here, the address of a change of this same
        // function, which has this type.
        let next = unsafe { ::core::mem::transmute::<*mut (), #ty>(next) };
        next(#receiver #(#arguments),*)
    };
    Items {
        parts: format_ident!("__FNR_parts_{}_{}", number, tag),
        signatures: [own, next],
        bodies: [call, forwarded],
        cell: quote! {
            static #cell_name: ::core::sync::atomic::AtomicPtr<()> =
                ::core::sync::atomic::AtomicPtr::new(::core::ptr::null_mut());
        },
        name,
        cell_name,
    }
}
