//! Process-owned immutable answers to Hooks' static metadata methods.
//!
//! The game can keep a subscribed/listener slice (or a serverbound packet list)
//! without retaining its Module. Identical answers must not allocate each time
//! an image is attached, including attempts to attach a fixture or to reload
//! a previously admitted package. Admit complete, checked answers into one
//! bounded interner, rather than leaking one allocation per module.
use super::{HookId, Listener, packet_filters};
use std::sync::Mutex;

// Aggregate limits on distinct, retained nonempty tables and their payload
// storage (including the slice elements, string bytes and static string refs).
// Index bookkeeping is bounded separately by the table count. These are
// process-wide, not a fresh allowance for each image or for each attachment.
// Ordinary catalogs have tens of entries; a packet answer is already bounded
// to 64 KiB on the wire. The limits leave ample room for large modpacks.
const MAX_TABLES: usize = 4096;
const MAX_BYTES: usize = 16 << 20;

#[derive(Clone, Copy)]
pub(super) struct HookTables {
    pub(super) subscribed: &'static [Option<HookId>],
    pub(super) listeners: &'static [Listener],
}
const EMPTY: HookTables = HookTables {
    subscribed: &[],
    listeners: &[],
};

struct Arena {
    hooks: Vec<HookTables>,
    server: Vec<&'static [&'static str]>,
    bytes: usize,
}

impl Arena {
    fn retain(
        &mut self,
        listeners: Vec<Listener>,
        filters: Option<packet_filters::Owned>,
    ) -> Result<(HookTables, Option<packet_filters::Selections>), String> {
        let server = filters.as_ref().and_then(|(_, server)| server.as_deref());
        let existing_hooks = if listeners.is_empty() {
            Some(EMPTY)
        } else {
            self.hooks.iter().copied().find(|known| {
                let key =
                    |l: &Listener| (l.hook.map(|h| h as usize), l.priority, l.receive_cancelled);
                known
                    .listeners
                    .iter()
                    .map(key)
                    .eq(listeners.iter().map(key))
            })
        };
        let existing_server = server.and_then(|names| {
            if names.is_empty() {
                Some(&[][..])
            } else {
                self.server
                    .iter()
                    .copied()
                    .find(|known| known.iter().copied().eq(names.iter().map(String::as_str)))
            }
        });

        // Check both additions before retaining either. A refused registration
        // (whether bad metadata, or exhausted storage) leaves the arena intact.
        let new_hooks = existing_hooks.is_none();
        let new_server = server.is_some() && existing_server.is_none();
        let hook_bytes = if new_hooks {
            listeners
                .len()
                .checked_mul(size_of::<Listener>() + size_of::<Option<HookId>>())
                .ok_or(EXHAUSTED)?
        } else {
            0
        };
        let server_bytes = if new_server {
            string_list_bytes(server.expect("new server table has names")).ok_or(EXHAUSTED)?
        } else {
            0
        };
        let added_tables = usize::from(new_hooks) + usize::from(new_server);
        let total = check_budget(
            self.hooks.len() + self.server.len(),
            self.bytes,
            added_tables,
            hook_bytes.checked_add(server_bytes).ok_or(EXHAUSTED)?,
        )?;

        let hooks = existing_hooks.unwrap_or_else(|| {
            let subscribed = listeners.iter().map(|l| l.hook).collect::<Vec<_>>();
            let hooks = HookTables {
                subscribed: Box::leak(subscribed.into_boxed_slice()),
                listeners: Box::leak(listeners.into_boxed_slice()),
            };
            self.hooks.push(hooks);
            hooks
        });
        let selections = filters.map(|(client, server)| {
            let serverbound = server.map(|names| {
                existing_server.unwrap_or_else(|| {
                    let names: Vec<&'static str> = names
                        .into_iter()
                        .map(|name| &*Box::leak(name.into_boxed_str()))
                        .collect();
                    let names: &'static [&'static str] = Box::leak(names.into_boxed_slice());
                    self.server.push(names);
                    names
                })
            });
            packet_filters::Selections {
                client: client.map(Vec::into_boxed_slice),
                serverbound,
            }
        });
        self.bytes = total;
        Ok((hooks, selections))
    }
}

const EXHAUSTED: &str = "native hook metadata exceeds the process-wide table budget";

fn string_list_bytes(names: &[String]) -> Option<usize> {
    names
        .iter()
        .try_fold(names.len().checked_mul(size_of::<&str>())?, |n, name| {
            n.checked_add(name.len())
        })
}

fn check_budget(
    count: usize,
    bytes: usize,
    new: usize,
    more: usize,
) -> Result<usize, &'static str> {
    if count
        .checked_add(new)
        .is_none_or(|count| count > MAX_TABLES)
    {
        return Err(EXHAUSTED);
    }
    bytes
        .checked_add(more)
        .filter(|bytes| *bytes <= MAX_BYTES)
        .ok_or(EXHAUSTED)
}

pub(super) fn retain(
    listeners: Vec<Listener>,
    filters: Option<packet_filters::Owned>,
) -> Result<(HookTables, Option<packet_filters::Selections>), String> {
    // Each slice has the exact lifetime advertised by Hooks. This is actual
    // process-wide interning storage: the references stay owned and retrievable
    // independently of a Module, not just leaked from an attach call.
    static ARENA: Mutex<Arena> = Mutex::new(Arena {
        hooks: Vec::new(),
        server: Vec::new(),
        bytes: 0,
    });
    ARENA
        .lock()
        .map_err(|_| "native hook metadata interner poisoned")?
        .retain(listeners, filters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_metadata_budget_counts_new_tables_and_bytes_before_admission() {
        assert_eq!(check_budget(MAX_TABLES, MAX_BYTES, 0, 0), Ok(MAX_BYTES));
        assert_eq!(
            check_budget(MAX_TABLES - 2, MAX_BYTES - 20, 2, 20),
            Ok(MAX_BYTES)
        );
        assert_eq!(check_budget(MAX_TABLES, 0, 1, 1), Err(EXHAUSTED));
        assert_eq!(check_budget(0, MAX_BYTES, 1, 1), Err(EXHAUSTED));
        assert_eq!(check_budget(usize::MAX, 0, 1, 0), Err(EXHAUSTED));
        assert_eq!(check_budget(0, usize::MAX, 1, 1), Err(EXHAUSTED));
        // Verify a jointly oversized admission cannot publish either table (even
        // when each would still fit separately). Local arena stays entirely empty.
        let mut arena = Arena {
            hooks: Vec::new(),
            server: Vec::new(),
            bytes: MAX_BYTES - size_of::<Listener>() - size_of::<Option<HookId>>(),
        };
        let one = Listener {
            hook: Some(HookId::ClientPacketBody),
            priority: 0,
            receive_cancelled: false,
        };
        let before = arena.bytes;
        assert!(
            arena
                .retain(vec![one], Some((None, Some(vec!["ping".into()]))))
                .is_err()
        );
        assert!(arena.hooks.is_empty() && arena.server.is_empty());
        assert_eq!(arena.bytes, before);
        // An empty answer does not require an allocation or consume any table.
        assert!(arena.retain(vec![], Some((None, Some(vec![])))).is_ok());
        assert!(arena.hooks.is_empty() && arena.server.is_empty());
        assert_eq!(arena.bytes, before);
        let names = ["ping".to_owned(), "custom:ack".to_owned()];
        assert_eq!(string_list_bytes(&names), Some(size_of::<&str>() * 2 + 14));
    }
}
