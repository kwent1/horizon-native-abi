//! Every public declaration of the mod API against the generated native catalog
//! ([`crate::generate_native_host`]): what crosses, what is compiled into the mod, and what does
//! neither yet. The surface walk finds declarations without looking at the catalog, so a method
//! the generator never detected shows up here instead of nowhere.
//!
//! Three things need a line in `native-coverage.toml`, and [`Report::problems`] names each one
//! without it: a trait on neither side of the boundary, a method the generator skips, and source
//! that behaves differently in a wasm guest. A line for something the catalog has since taken
//! over is a problem too.
use super::*;
use serde::Deserialize;
use syn::visit::Visit;

const RULES: &str = include_str!("../../native-coverage.toml");
const SOURCES: &[&str] = &["crates/horizon-mod-vocab/src", "crates/horizon-mod-api/src"];
/// The guest transport: choosing between its wasm and native forms is what it is for.
const TRANSPORT: &str = "wire_guest.rs";

/// Where a declaration's code runs when a separately built native library uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// In the catalog; the detail is the catalog's own status.
    Catalog,
    /// Compiled into the mod, making the catalog calls the detail names.
    Wrapper,
    /// Compiled into the mod, making no call of its own.
    Local,
    /// A type, constant or macro: there is nothing to call.
    Data,
    /// Kept on the exact-build route on purpose.
    Pinned,
    /// Callable by a mod built with the game, but not across the boundary yet.
    Missing,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    ids: Vec<String>,
    class: Class,
    why: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rules {
    declaration: Vec<Rule>,
}

pub struct Row {
    pub id: String,
    pub class: Class,
    pub detail: String,
}

pub struct Report {
    pub rows: Vec<Row>,
    pub problems: Vec<String>,
}

impl Report {
    /// Tab separated, one declaration a line.
    pub fn table(&self) -> String {
        let mut out = String::from("declaration\tclass\tdetail\n");
        for row in &self.rows {
            let class = format!("{:?}", row.class).to_lowercase();
            out.push_str(&format!("{}\t{class}\t{}\n", row.id, row.detail));
        }
        out
    }

    pub fn counts(&self) -> BTreeMap<Class, usize> {
        let mut counts = BTreeMap::new();
        for row in &self.rows {
            *counts.entry(row.class).or_default() += 1;
        }
        counts
    }
}

/// Audits the source tree at `root`.
pub fn audit(root: &Path) -> Result<Report, String> {
    // Both read the whole API and share nothing.
    let (export, inventory) = std::thread::scope(|scope| {
        let inventory = std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn_scoped(scope, || crate::generate_native_host(root))
            .map_err(|e| e.to_string())?;
        let export = export(root)?;
        let (_, inventory) = inventory
            .join()
            .map_err(|_| "the native generator panicked".to_string())??;
        Ok::<_, String>((export, inventory))
    })?;
    let wrappers = export.boundary.map(|b| b.wrappers).unwrap_or_default();
    let source = Source::read(root)?;
    classify(&export.surface, &inventory, &wrappers, &source, RULES)
}

/// What the surface leaves out, read from the source text.
#[derive(Default)]
struct Source {
    /// `skipped:<trait>::<method>`: hidden trait methods with no `#[access]`, which the generator
    /// passes over. A mod library runs the trait's default body instead of the game's.
    skipped: Vec<String>,
    /// `guest:<file>`: files that pick behaviour by `cfg(target_arch = "wasm32")`. A native mod
    /// library is as separate from the game as a wasm guest, but compiles the other branch.
    branches: Vec<String>,
    /// `native:<path>`: public functions of a module compiled for native targets alone.
    native: Vec<String>,
}

impl Source {
    fn read(root: &Path) -> Result<Self, String> {
        let mut out = Self::default();
        for folder in SOURCES {
            let base = root.join(folder);
            let mut pending = vec![base.clone()];
            while let Some(path) = pending.pop() {
                if path.is_dir() {
                    let entries =
                        std::fs::read_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                    for entry in entries {
                        pending.push(entry.map_err(|e| e.to_string())?.path());
                    }
                    continue;
                }
                let name = path
                    .strip_prefix(&base)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if !name.ends_with(".rs") || name.contains("test") || name.ends_with(TRANSPORT) {
                    continue;
                }
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                out.file(&name, &text)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
        out.skipped.sort();
        out.branches.sort();
        out.native.sort();
        Ok(out)
    }

    fn file(&mut self, name: &str, text: &str) -> Result<(), syn::Error> {
        // As text: the branches inside `macro_rules!` bodies are no syntax tree.
        let branch = |line: &str| {
            line.split_whitespace()
                .collect::<String>()
                .contains("#[cfg(target_arch=\"wasm32\")]")
        };
        if text.lines().any(branch) {
            self.branches.push(format!("guest:{name}"));
        }
        self.visit_file(&syn::parse_file(text)?);
        Ok(())
    }
}

/// `#[cfg(not(target_arch = "wasm32"))]`.
fn native_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| match &attr.meta {
        syn::Meta::List(list) if list.path.is_ident("cfg") => {
            list.tokens.to_string().replace(' ', "") == "not(target_arch=\"wasm32\")"
        }
        _ => false,
    })
}

impl<'ast> Visit<'ast> for Source {
    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        for member in &item.items {
            if let syn::TraitItem::Fn(function) = member
                && hidden(&function.attrs)
                && !has_attr(&function.attrs, "access")
            {
                self.skipped
                    .push(format!("skipped:{}::{}", item.ident, function.sig.ident));
            }
        }
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if matches!(item.vis, Visibility::Public(_))
            && native_only(&item.attrs)
            && !hidden(&item.attrs)
        {
            self.native.push(item.ident.to_string());
        }
        if compiled(&item.attrs) {
            syn::visit::visit_item_mod(self, item);
        }
    }
}

/// The path of the trait or type and the member an id or a catalog name (`Host::level`) ends in,
/// without generic arguments.
fn member(id: &str) -> (&str, &str) {
    let path = match id.split_once(':') {
        Some((_, path)) if !path.starts_with(':') => path,
        _ => id,
    };
    let (owner, name) = path.rsplit_once("::").unwrap_or(("", path));
    (owner.split('<').next().unwrap_or(owner), name)
}

fn last(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

fn classify(
    surface: &Surface,
    inventory: &str,
    wrappers: &BTreeMap<String, Vec<String>>,
    source: &Source,
    rules: &str,
) -> Result<Report, String> {
    let rules: Rules = toml::from_str(rules).map_err(|e| format!("native-coverage.toml: {e}"))?;
    let mut listed: BTreeMap<&str, &Rule> = BTreeMap::new();
    let mut problems = Vec::new();
    for rule in &rules.declaration {
        if rule.why.trim().is_empty() {
            problems.push(format!("{:?} has no reason", rule.ids));
        }
        if matches!(rule.class, Class::Catalog | Class::Wrapper | Class::Data) {
            problems.push(format!("{:?}: this class is found, not listed", rule.ids));
        }
        for id in &rule.ids {
            if listed.insert(id, rule).is_some() {
                problems.push(format!("{id} is listed twice"));
            }
        }
    }
    let mut catalog: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    for line in inventory.lines().skip(1) {
        let mut cells = line.split('\t');
        let (Some(name), Some(status)) = (cells.next(), cells.next()) else {
            return Err(format!("native inventory line: {line}"));
        };
        let (owner, method) = member(name);
        catalog.entry(owner).or_default().insert(method, status);
    }
    // The trait itself by its path (`RandomSource` is not `feature::RandomSource`), or the union
    // an area trait is part of (`ScreensClientHost` of `ClientHost`): the longest catalog owner
    // that ends its name.
    let status = |owner: &str, method: &str| {
        let name = last(owner);
        catalog
            .iter()
            .filter(|(known, _)| {
                **known == owner || !known.contains("::") && name.ends_with(**known)
            })
            .max_by_key(|(known, _)| (**known == owner, known.len()))
            .and_then(|(_, methods)| methods.get(method))
            .copied()
    };

    let mut rows = Vec::new();
    let mut used = BTreeSet::new();
    let mut stale: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut place = |id: &str, listing: &str, found: Option<(Class, String)>| {
        let rule = listed.get_key_value(listing);
        match (found, rule) {
            (Some((class, detail)), None) => rows.push(Row {
                id: id.to_owned(),
                class,
                detail,
            }),
            (Some((class, detail)), Some((key, _))) => {
                used.insert(*key);
                stale
                    .entry(*key)
                    .or_default()
                    .push(format!("{id} ({class:?} {detail})"));
            }
            (None, Some((key, rule))) => {
                used.insert(*key);
                rows.push(Row {
                    id: id.to_owned(),
                    class: rule.class,
                    detail: rule.why.trim().to_owned(),
                });
            }
            (None, None) => problems.push(format!(
                "{id} does not cross to a native mod library and is not classified: \
                 bind it, or add {listing} to native-coverage.toml"
            )),
        }
    };

    for hook in &surface.hooks {
        let name = member(&hook.id).1;
        let found = ["Hooks"]
            .into_iter()
            .chain(
                catalog
                    .keys()
                    .copied()
                    .filter(|owner| owner.ends_with("Part")),
            )
            .find_map(|owner| catalog.get(owner)?.get(name));
        place(
            &hook.id,
            &hook.id,
            found.map(|status| (Class::Catalog, (*status).to_owned())),
        );
    }
    for item in &surface.traits {
        for method in &item.methods {
            let (owner, name) = member(&method.id);
            let found = status(owner, name).map(|s| (Class::Catalog, s.to_owned()));
            // Its own line, or its trait's when the trait as a whole is off the boundary.
            let listing =
                if listed.contains_key(method.id.as_str()) || item.contract.role != Role::None {
                    &method.id
                } else {
                    &item.id
                };
            place(&method.id, listing, found);
        }
        if item.methods.is_empty() && item.contract.role == Role::None {
            place(&item.id, &item.id, None);
        }
    }
    for function in surface.handles.iter().chain(&surface.functions) {
        let (owner, name) = member(&function.id);
        let free = function.id.starts_with("fn:");
        let key = if free {
            format!("fn:{name}")
        } else {
            format!("{}::{name}", last(owner))
        };
        let module = source
            .native
            .iter()
            .any(|module| free && function.id.starts_with(&format!("fn:{module}::")));
        let found = match wrappers.get(&key) {
            Some(calls) => Some((Class::Wrapper, calls.join(" "))),
            // Written for the game's own image: nothing says it works in another.
            None if module || !function.contract.wasm => None,
            None if listed.contains_key(function.id.as_str()) => None,
            None => Some((Class::Local, String::new())),
        };
        place(&function.id, &function.id, found);
    }
    for id in &source.skipped {
        let (owner, name) = member(id);
        // A trait listed as a whole answers for its hidden methods.
        let whole = surface.traits.iter().find(|t| {
            member(&t.id).1 == owner
                && t.contract.role == Role::None
                && listed.contains_key(t.id.as_str())
        });
        let bound = surface
            .traits
            .iter()
            .any(|t| member(&t.id).1 == owner && t.contract.role != Role::None);
        if !bound && whole.is_none() {
            // Not a trait a mod can name.
            continue;
        }
        let listing = whole.map_or(id.as_str(), |t| t.id.as_str());
        place(
            id,
            listing,
            status(owner, name).map(|s| (Class::Catalog, s.to_owned())),
        );
    }
    for id in &source.branches {
        place(id, id, None);
    }
    for (id, kind) in (surface.types.iter().map(|t| (&t.id, "type")))
        .chain(surface.macros.iter().map(|m| (&m.id, "macro")))
    {
        place(id, id, Some((Class::Data, kind.to_owned())));
    }
    for (id, found) in stale {
        problems.push(format!(
            "{id} crosses now, remove it from native-coverage.toml: {}",
            found.join(", ")
        ));
    }
    for id in listed.keys() {
        if !used.contains(id) {
            problems.push(format!("{id}: no such declaration, remove its line"));
        }
    }
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    problems.sort();
    Ok(Report { rows, problems })
}

#[cfg(test)]
#[path = "native_coverage_tests.rs"]
mod tests;
