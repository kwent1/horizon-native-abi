// hidden: the native module boundary's forms of borrowed values, not part of the mod surface
#[doc(hidden)]
pub mod native_calls;
// hidden: as the module above
#[doc(hidden)]
pub use native_calls::{
    BakedModelCalls, BehaviorCalls, BehaviorCxCalls, GoalCalls, GoalCxCalls, OwnedBakedModel,
    OwnedBakedModelKey, ProfilerCalls,
};
