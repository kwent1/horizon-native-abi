//! What a native module holds of the game's. The game keeps a table of ids for each thread, and
//! answers only inside a call, but the mod's own threads can use and drop what it holds.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError, Weak};

/// What one thread's next call gives back: dropped where the game could not be told.
#[derive(Debug, Default)]
struct Returned {
    any: AtomicBool,
    ids: Mutex<Vec<Id>>,
}
thread_local! {
    static RETURNED: Arc<Returned> = Arc::default();
}

// exhaustive: wasm boundary plumbing that generated code builds field by field
/// The game's object the mod holds: each of its methods is a call to the game, and it is
/// released when the mod drops it.
#[derive(Debug)]
// no wire: owns a live resource-table lease.
pub struct Held {
    id: Id,
    /// The table `id` is of. Its thread's end freed what was in it.
    thread: Weak<Returned>,
}
impl Held {
    pub fn new(id: Id) -> Self {
        Self {
            id,
            thread: RETURNED.with(Arc::downgrade),
        }
    }
    /// The id, for a call on the thread it belongs to: on another it names something else.
    pub fn id(&self) -> Id {
        assert!(
            self.is_here(),
            "a game object can be used only on the thread the game gave it on"
        );
        self.id
    }
    fn release(id: Id) {
        let mut args = begin();
        args.put(&id);
        host(crate::wire::HOST_RELEASE, args);
    }
    fn is_here(&self) -> bool {
        RETURNED
            .try_with(|here| std::ptr::eq(Arc::as_ptr(here), self.thread.as_ptr()))
            .unwrap_or(false)
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        let in_call = NATIVE.get().is_some_and(|(.., in_call)| in_call());
        if in_call && self.is_here() && !std::thread::panicking() {
            Self::release(self.id);
        } else if let Some(thread) = self.thread.upgrade() {
            let mut ids = thread.ids.lock().unwrap_or_else(PoisonError::into_inner);
            ids.push(self.id);
            thread.any.store(true, Ordering::Release);
        }
    }
}

/// Gives back what was dropped since this thread's last call.
pub(super) fn give_back() {
    // Almost always nothing, which a plain read says for less than a swap.
    if RETURNED.with(|here| here.any.load(Ordering::Relaxed)) {
        release_returned();
    }
}
#[cold]
#[inline(never)]
fn release_returned() {
    let ids = RETURNED.with(|here| {
        if !here.any.swap(false, Ordering::Acquire) {
            return Vec::new();
        }
        std::mem::take(&mut *here.ids.lock().unwrap_or_else(PoisonError::into_inner))
    });
    ids.into_iter().for_each(Held::release);
}
