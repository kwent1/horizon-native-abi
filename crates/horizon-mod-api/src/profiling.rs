//! Named scopes in Horizon's built-in profiler. Not on wasm.

use std::{any::Any, cell::Cell, cell::RefCell, sync::OnceLock};

/// The game's scope for a name.
type Provider = fn(&'static str) -> Box<dyn Any>;
/// Whether anything would see a scope (something records or samples), and what makes one.
static PROVIDER: OnceLock<(fn() -> bool, Provider)> = OnceLock::new();

/// A named profiler scope. Dropping it ends the measurement on the current thread. In a mod
/// loaded as its own library a scope also ends with the call of the mod it was started in.
#[must_use = "keep the guard until the end of the measured scope"]
// no wire: the guard owns a scope in the native thread that opened it.
pub struct Guard {
    _game_guard: Option<Box<dyn Any>>,
}

/// Start a named scope in the running game's timing report. Standalone mod
/// tests have no recorder, and a mod loaded as its own library has none on its
/// own threads. Declare the name once and reuse it on every call.
pub fn guard(name: &'static str) -> Guard {
    #[cfg(feature = "native-guest")]
    if let Some(scope) = crate::wire::guest::remote_scope(name) {
        return Guard { _game_guard: scope };
    }
    Guard {
        _game_guard: start(|| Some(name)),
    }
}

/// `name`'s scope, asked for only while something would see it.
fn start(name: impl FnOnce() -> Option<&'static str>) -> Option<Box<dyn Any>> {
    let (observed, scope) = PROVIDER.get()?;
    observed().then(name).flatten().map(scope)
}

pub(crate) fn install(observed: fn() -> bool, provider: Provider) {
    PROVIDER.get_or_init(|| (observed, provider));
}

thread_local! {
    /// The scopes separately built mods have open on this thread, oldest first, by token.
    static OPEN: RefCell<Vec<(u64, Box<dyn Any>)>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

// hidden: the game's side of a native module's scopes, not part of the mod surface.
/// Opens and closes a separately built mod's scopes in the game's profiler.
#[doc(hidden)]
#[derive(Debug)]
// exhaustive: a unit the generated boundary names; it holds nothing
// no wire: the game's service behind the call, reached by its trait.
pub struct GameScopes;

impl GameScopes {
    /// Every scope this thread opens from now on is numbered from here.
    pub fn mark() -> u64 {
        NEXT.get()
    }
    /// Ends what was opened since `mark` and not closed, newest first.
    pub fn close_since(mark: u64) {
        if NEXT.get() == mark {
            return;
        }
        let newest = || OPEN.with_borrow_mut(|open| open.pop_if(|(scope, _)| *scope >= mark));
        while newest().is_some() {}
    }
}

impl crate::ProfilerCalls for GameScopes {
    fn open_scope(&self, name: &str) -> Option<u64> {
        let scope = start(|| crate::wire::intern(name).ok())?;
        let token = NEXT.replace(NEXT.get() + 1);
        OPEN.with_borrow_mut(|open| open.push((token, scope)));
        Some(token)
    }
    fn close_scope(&self, scope: u64) {
        // Dropped once the list is free again: ending a scope runs the game's code.
        let _ended = OPEN.with_borrow_mut(|open| {
            let at = open.iter().rposition(|(token, _)| *token == scope)?;
            Some(open.remove(at))
        });
    }
}
