//! Which modules this game loads, and how the calls of one compiled against an earlier version of
//! the API meet the game's. Every module carries its whole SDK's calls, so one the game changed or
//! removed since is no reason to refuse it: the module stops only if it makes or answers it.
use super::*;
use std::collections::BTreeSet;

/// The oldest wire revision the game speaks to a native module in. Hooks as they were before it
/// have entries for WebAssembly mods only (`horizon-mod-wasm`'s `published_hooks`).
const OLDEST_REVISION: u32 = 3;

/// The transports ([`mod_api::native_core_layout`], or for the libraries before it
/// `mod_api::WIRE_LAYOUT`) that read and write the same bytes as this build's though their hash is
/// another, because a shared codec's source changed and nothing else. `tools/native_older_mods.py`
/// says when a value belongs here. Empty it when the transport itself changes.
const SAME_TRANSPORT: &[u64] = &[];

/// Before a prepared hook's name, the key of its layout in a module's table.
pub(super) const PREPARED: &str = "prepared::";
/// The trait of the prepared hooks.
const PREPARED_OWNER: &str = "ItemPart";

/// An import the game answers no more.
const STALE: u32 = u32::MAX;

pub(super) struct Accepted {
    pub(super) invoke: Invoke,
    /// The game's calls in the module's revision.
    pub(super) game: &'static Game,
    /// Whether the module's table has its prepared layouts. The first libraries had them in their
    /// core.
    pub(super) prepared_apart: bool,
}

/// Checks what a module says of itself before the game calls it.
pub(super) fn accept(desc: &Descriptor, manifest: u64) -> Result<Accepted, String> {
    if desc.size != size_of::<Descriptor>() as u32 || desc.version != VERSION || desc.reserved != 0
    {
        return Err("native bridge descriptor mismatch: another bridge version".into());
    }
    if desc.target != wire::layout_name(PACKAGE_TARGET) {
        return Err(format!(
            "native bridge descriptor mismatch: not built for {PACKAGE_TARGET}"
        ));
    }
    if desc.manifest != manifest {
        return Err("native bridge descriptor mismatch: built with another manifest".into());
    }
    let revision = desc.revision;
    if revision > wire::REVISION {
        return Err(format!(
            "the mod is newer than this game (ABI revision {revision}, the game has {}): update the game",
            wire::REVISION
        ));
    }
    if revision < OLDEST_REVISION {
        return Err(format!(
            "the mod is too old for this game (ABI revision {revision}, the oldest is {OLDEST_REVISION}): rebuild it"
        ));
    }
    let game = Game::of(revision);
    let listed = SAME_TRANSPORT.contains(&desc.core);
    if desc.core != game.core && desc.core != game.first_core && !listed {
        return Err(format!(
            "the native transport changed since the mod was built ({:#x}, the game has {:#x}): rebuild it",
            desc.core, game.core
        ));
    }
    Ok(Accepted {
        invoke: desc.invoke.ok_or("missing native invocation")?,
        game,
        prepared_apart: desc.core != game.first_core,
    })
}

/// The game's calls as the modules of one wire revision hash them.
pub(super) struct Game {
    core: u64,
    /// The core of the libraries that had the prepared layouts in it.
    first_core: u64,
    /// Each call by name and direction: its hash, and an import's place among the imports.
    calls: HashMap<(&'static str, bool), (u64, u32)>,
    /// The hashes an import had while its access was narrower: a mod built then makes it only
    /// where it still may.
    narrower: HashSet<(&'static str, u64)>,
    prepared: HashMap<&'static str, u64>,
    /// The id the game calls each export by.
    ids: &'static [(u32, &'static str)],
}

impl Game {
    fn of(revision: u32) -> &'static Self {
        static GAMES: Mutex<Vec<(u32, &'static Game)>> = Mutex::new(Vec::new());
        let mut games = GAMES.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((_, game)) = games.iter().find(|(of, _)| *of == revision) {
            return game;
        }
        let game = wire::layouts_of(revision, || {
            let narrower = mod_api::native_call_layouts_of_narrower_access()
                .into_iter()
                .map(|(key, hash, codecs)| match codecs {
                    0 => (key, hash),
                    codecs => (key, wire::layout_mix(hash, codecs)),
                })
                .collect::<Vec<_>>();
            Self {
                core: mod_api::native_core_layout(),
                first_core: wire::layout_mix(
                    mod_api::wire_core_layout(),
                    mod_api::prepared_abi_layout(),
                ),
                ..Self::new(
                    mod_api::native_call_layouts(),
                    &narrower,
                    &mod_api::native_prepared_layouts(),
                    boundary::EXPORT_NAMES,
                )
            }
        });
        let game: &'static Self = Box::leak(Box::new(game));
        games.push((revision, game));
        game
    }

    pub(super) fn new(
        table: Vec<(&'static str, u64, bool)>,
        narrower: &[(&'static str, u64)],
        prepared: &[(&'static str, u64)],
        ids: &'static [(u32, &'static str)],
    ) -> Self {
        let mut next = 0;
        let calls = table.into_iter().map(|(key, hash, export)| {
            let place = next;
            next += u32::from(!export);
            ((key, export), (hash, place))
        });
        Self {
            core: 0,
            first_core: 0,
            calls: calls.collect(),
            narrower: narrower.iter().copied().collect(),
            prepared: prepared.iter().copied().collect(),
            ids,
        }
    }

    /// Resolves the calls of a module once, by name, direction and layout: its imports are numbered
    /// by its own table, never by the game's. `prepared_apart` says that the table has the module's
    /// prepared layouts; without them they are the game's.
    pub(super) fn link(
        &self,
        guest: wire::CallsAnswer,
        prepared_apart: bool,
    ) -> Result<Linked, String> {
        let mut linked = Linked::default();
        // The exports the module answers as the game asks them.
        let mut exports = HashSet::new();
        let mut seen = HashSet::new();
        let mut prepared = HashMap::new();
        // The module's exports the game calls otherwise or no more.
        let mut changed = BTreeSet::new();
        for (key, hash, export) in &guest {
            if !seen.insert((key.as_str(), *export)) {
                return Err(format!("duplicate guest call {key}"));
            }
            if let Some(hook) = key.strip_prefix(PREPARED) {
                prepared.insert(hook, *hash);
                continue;
            }
            let known = self.calls.get_key_value(&(key.as_str(), *export));
            let same = known.filter(|((key, _), (now, _))| {
                now == hash || !export && self.narrower.contains(&(*key, *hash))
            });
            match (same, export) {
                (Some((_, (_, place))), false) => linked.imports.push(*place),
                (None, false) => {
                    let ordinal = linked.imports.len() as u32;
                    linked.stale.insert(ordinal, key.clone());
                    linked.imports.push(STALE);
                }
                (Some(_), true) => {
                    exports.insert(key.as_str());
                }
                (None, true) => {
                    changed.insert(key.clone());
                }
            }
        }
        if prepared_apart {
            for hook in self.prepared.keys().chain(prepared.keys()) {
                let export = format!("{PREPARED_OWNER}::{hook}");
                if self.prepared.get(hook) != prepared.get(hook) && exports.remove(export.as_str())
                {
                    changed.insert(export);
                }
            }
        }
        // Without the answer every callback of its handlers would be silently off.
        for (owner, query) in boundary::SUBSCRIPTION_QUERIES {
            let has = |key: &&str| key.split_once("::").is_some_and(|(of, _)| of == *owner);
            if !exports.contains(*query) && exports.iter().any(has) {
                changed.insert((*query).to_owned());
            }
        }
        if !exports.contains("Hooks::subscribed") {
            return Err(super::changed("Hooks::subscribed"));
        }
        for &(id, name) in self.ids {
            // The guest advertises the public hook and its single prepared layout,
            // not three independent exports for prepare/ask/release. Link those
            // reserved entries to the canonical hook or every preparation is
            // silently treated as an export that this mod never declared.
            let canonical = name
                .strip_prefix("ItemPart::")
                .and_then(|entry| {
                    boundary::PREPARED_EXPORTS
                        .iter()
                        .find_map(|(hook, entries)| {
                            entries
                                .iter()
                                .any(|(alias, _)| *alias == entry)
                                .then_some(*hook)
                        })
                })
                .and_then(|hook| {
                    self.ids.iter().find_map(|(_, key)| {
                        (key.strip_prefix("ItemPart::") == Some(hook)).then_some(*key)
                    })
                })
                .unwrap_or(name);
            if changed.contains(canonical) {
                linked.unanswered.push((id, Unanswered::Changed(canonical)));
            } else if !exports.contains(canonical) {
                linked.unanswered.push((id, Unanswered::Missing));
            }
        }
        linked.unanswered.sort_unstable_by_key(|(id, _)| *id);
        linked.unanswered.dedup_by_key(|(id, _)| *id);
        linked.changed = changed;
        Ok(linked)
    }
}

/// Whether `name` is the call that lists the hooks of a trait's handlers.
pub(super) fn is_subscription_query(name: &str) -> bool {
    (boundary::SUBSCRIPTION_QUERIES.iter()).any(|(_, query)| *query == name)
}

/// Why the game doesn't call an export of a module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unanswered {
    /// It came after the module was built.
    Missing,
    /// The module answers it as it was before.
    Changed(&'static str),
}

/// A module's calls, matched with the game's.
#[derive(Default)]
pub(super) struct Linked {
    /// The game's import for each of the module's, or [`STALE`].
    pub(super) imports: Vec<u32>,
    /// The imports the game changed or removed since, by their place in `imports`.
    pub(super) stale: HashMap<u32, String>,
    /// The ids of the exports the module doesn't answer as the game asks them, sorted.
    pub(super) unanswered: Vec<(u32, Unanswered)>,
    pub(super) changed: BTreeSet<String>,
}

impl Linked {
    /// The game's import for the module's own `ordinal`; else its name, if the module has one.
    pub(super) fn import(&self, ordinal: u32) -> Result<u32, Option<&str>> {
        match self.imports.get(ordinal as usize) {
            Some(&STALE) => Err(self.stale.get(&ordinal).map(String::as_str)),
            Some(&id) => Ok(id),
            None => Err(None),
        }
    }

    pub(super) fn unanswered(&self, id: u32) -> Option<Unanswered> {
        if self.unanswered.is_empty() {
            return None;
        }
        let at = (self.unanswered)
            .binary_search_by_key(&id, |(id, _)| *id)
            .ok()?;
        Some(self.unanswered[at].1)
    }

    /// Logs which calls of the module `id` would stop it.
    pub(super) fn report(&self, id: &str) {
        let mut calls: Vec<&str> = (self.stale.values().chain(&self.changed))
            .map(String::as_str)
            .collect();
        if !calls.is_empty() {
            calls.sort_unstable();
            log::warn!(
                "native module {id} was built against an earlier mod API. It stops if it uses what changed since: {}",
                calls.join(", ")
            );
        }
    }
}
