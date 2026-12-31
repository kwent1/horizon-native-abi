//! The forms native mod API values cross the native module boundary in, where the API's own
//! shape is a live borrow, a closure or an object called through `&mut self`.
//!
//! The generator's native mode (`horizon-mod-api-gen`) uses three conventions, each a set of
//! hidden functions beside the type's conversion here:
//!
//! - A *frame* lends an object of the game for one call: `__native_frame` gives the game's side
//!   the trait that serves the module's calls, `__native_remote` and `__native_from` build the
//!   module's own value over those calls.
//! - A *mirror* is copied out and back: `__native_owned`, `__native_lend` and `__native_apply`.
//! - A *cell* turns a handler called through `&mut self` into a shared one.
//!
//! The WebAssembly boundary uses none of them.
mod baking;
mod biomes;
mod brain;
mod handlers;
mod values;

pub use baking::{BakedModelCalls, OwnedBakedModel, OwnedBakedModelKey, RemoteBakedModels};
pub(crate) use biomes::biome_cell;
pub use biomes::resolve_biomes;
pub use brain::{
    BehaviorCalls, BehaviorCxCalls, GoalCalls, GoalCxCalls, RemoteBehaviorCx,
    RemoteBehaviorRegistrar, RemoteGoalCx,
};
