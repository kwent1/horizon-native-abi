//! A native module's profiler scope: the game holds it, and ends it with the call at the latest.
use super::*;
use crate::ProfilerCalls as _;

/// An open scope, by the game's token. Its guard never leaves the thread.
struct RemoteScope(u64);
impl Drop for RemoteScope {
    fn drop(&mut self) {
        if in_native_call() && !std::thread::panicking() {
            Guest.close_scope(self.0);
        }
    }
}

/// `name`'s scope in the game's profiler; none outside a call of the game's. The outer `None`
/// is a mod built with the game.
pub(crate) fn remote_scope(name: &str) -> Option<Option<Box<dyn Any>>> {
    NATIVE.get()?;
    let scope = in_native_call().then(|| Guest.open_scope(name)).flatten();
    Some(scope.map(|token| Box::new(RemoteScope(token)) as Box<dyn Any>))
}
