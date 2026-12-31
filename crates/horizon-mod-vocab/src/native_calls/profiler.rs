//! A module's scopes in the game's profiler, which the game keeps for it.

// hidden: native transport of `profiling::guard`.
/// The game's profiler as a native module reaches it.
#[doc(hidden)]
pub trait ProfilerCalls {
    /// Start a scope, answering what ends it. `None` while nothing records.
    fn open_scope(&self, name: &str) -> Option<u64>;
    /// End a scope of this thread. One that has ended already is left alone.
    fn close_scope(&self, scope: u64);
}
