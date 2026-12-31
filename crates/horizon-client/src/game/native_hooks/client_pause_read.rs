use super::*;

/// Helpers for native mods, kept as stable as the hook points.
// Native mods use these; nothing in Horizon does.
#[allow(dead_code)]
impl Game<'_> {
    /// The two-build replay's unrelated API addition.
    pub(in crate::game) fn replay_marker(&self) -> bool {
        true
    }
    /// The applied client pause state, not whether a pause screen is open.
    pub(in crate::game) fn is_paused(&self) -> bool {
        self.pause
    }
}
