//! Entity goals and brain behaviors: objects a mod gives the game and the game drives through
//! `&mut self`, each call lending a context of the mob.
use crate::entity::behaviors::{BehaviorCxBackend, BehaviorRegistrarBackend, RegisteredBehavior};
use crate::entity::goals::{GoalCxBackend, GoalRegistrarBackend};
use crate::wire::{Reader, Wire, WireError, Writer, layout_name};
use crate::{
    Behavior, BehaviorCx, BehaviorRefusal, BehaviorRegistrar, BrainMemory, BrainWalkTarget,
    GoalContext, GoalFlags, GoalRegistrar, Host, LegacyRandom, LivingRef, MemoryStatus, MobRef,
    MoveToPathError, PathNode, RandomPos,
};
// By another name: `AdvancementFrame` has a `Goal` too, and a WebAssembly call's hash covers
// every hand-written codec named like something it reaches.
use crate::Goal as MobGoal;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A handler the game calls through `&mut self`, one call at a time.
struct Cell<T: ?Sized>(Mutex<Box<T>>);
impl<T: ?Sized> Cell<T> {
    fn new(value: Box<T>) -> Arc<Self> {
        Arc::new(Self(Mutex::new(value)))
    }
    fn get(&self) -> MutexGuard<'_, Box<T>> {
        // A panic stops the module, so nothing reads the state it left.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

// hidden: native transport of a goal, which the game calls through `&mut self`.
#[doc(hidden)]
pub trait GoalCalls: Send + Sync + 'static {
    fn can_use(&self, cx: &mut GoalContext<'_>) -> bool;
    fn can_continue(&self, cx: &mut GoalContext<'_>) -> bool;
    fn start(&self, cx: &mut GoalContext<'_>);
    fn stop(&self, cx: &mut GoalContext<'_>);
    fn tick(&self, cx: &mut GoalContext<'_>);
    fn flags(&self) -> GoalFlags;
    fn requires_update_every_tick(&self) -> bool;
    fn is_interruptable(&self) -> bool;
    fn name(&self) -> &'static str;
}
// hidden: native transport of a behavior, which the game calls through `&mut self`.
#[doc(hidden)]
pub trait BehaviorCalls: Send + Sync + 'static {
    fn check_extra_start_conditions(&self, cx: &mut BehaviorCx<'_>) -> bool;
    fn start(&self, cx: &mut BehaviorCx<'_>);
    fn can_still_use(&self, cx: &mut BehaviorCx<'_>) -> bool;
    fn tick(&self, cx: &mut BehaviorCx<'_>);
    fn stop(&self, cx: &mut BehaviorCx<'_>);
    fn name(&self) -> &'static str;
}

macro_rules! cell {
    ($handler:ident, $name:literal, $calls:ident, $cx:ident, { $($call:ident -> $ret:ty;)* } { $($ask:ident -> $answer:ty;)* }) => {
        impl $calls for Cell<dyn $handler> {
            $(fn $call(&self, cx: &mut $cx<'_>) -> $ret {
                self.get().$call(cx)
            })*
            $(fn $ask(&self) -> $answer {
                self.get().$ask()
            })*
        }
        crate::wire::wire_handlers::arc_handler!(dyn $calls, $name);
        /// Crosses as the shared handler that locks it for each call.
        impl Wire for Box<dyn $handler> {
            const LAYOUT_SEED: u64 = layout_name(concat!("Box<", $name, ">"));
            const MIN: usize = 8;
            fn layout(visiting: &mut Vec<&'static str>) -> u64 {
                <Arc<dyn $calls> as Wire>::layout(visiting)
            }
            fn put(&self, out: &mut Writer) {
                out.fail(WireError::Invalid("a boxed handler needs owned encoding"));
            }
            fn put_owned(self, out: &mut Writer) {
                out.put_owned(Cell::new(self) as Arc<dyn $calls>);
            }
            fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
                struct Remote(Arc<dyn $calls>);
                impl $handler for Remote {
                    $(fn $call(&mut self, cx: &mut $cx<'_>) -> $ret {
                        self.0.$call(cx)
                    })*
                    $(fn $ask(&self) -> $answer {
                        self.0.$ask()
                    })*
                }
                Ok(Box::new(Remote(input.take()?)))
            }
        }
    };
}

cell!(MobGoal, "GoalCalls", GoalCalls, GoalContext, {
    can_use -> bool;
    can_continue -> bool;
    start -> ();
    stop -> ();
    tick -> ();
} {
    flags -> GoalFlags;
    requires_update_every_tick -> bool;
    is_interruptable -> bool;
    name -> &'static str;
});
cell!(Behavior, "BehaviorCalls", BehaviorCalls, BehaviorCx, {
    check_extra_start_conditions -> bool;
    start -> ();
    can_still_use -> bool;
    tick -> ();
    stop -> ();
} {
    name -> &'static str;
});

// hidden: a goal context's calls as a module makes them.
/// [`GoalCxBackend`], with the mob's random handed over by its state.
#[doc(hidden)]
pub trait GoalCxCalls {
    fn host(&self) -> &dyn Host;
    fn mob(&self) -> MobRef;
    fn take_random(&mut self) -> LegacyRandom;
    fn put_random(&mut self, random: LegacyRandom);
    fn random_pos(&mut self, kind: RandomPos, horizontal: i32, vertical: i32) -> Option<[f64; 3]>;
    fn move_to(&mut self, at: [f64; 3], speed: f64) -> bool;
    fn move_to_path(&mut self, path: Vec<PathNode>, speed: f64) -> Result<(), MoveToPathError>;
    fn stop_navigation(&mut self);
    fn look_at(&mut self, at: [f64; 3]);
    fn set_target(&mut self, target: Option<LivingRef>) -> bool;
    fn attack(&mut self, target: LivingRef) -> bool;
    fn jump(&mut self);
    fn delta_movement(&self) -> [f64; 3];
    fn set_delta_movement(&mut self, velocity: [f64; 3]) -> bool;
    fn add_delta_movement(&mut self, delta: [f64; 3]) -> bool;
}
impl GoalCxCalls for GoalContext<'_> {
    fn host(&self) -> &dyn Host {
        GoalContext::host(self)
    }
    fn mob(&self) -> MobRef {
        GoalContext::mob(self)
    }
    fn take_random(&mut self) -> LegacyRandom {
        self.random().clone()
    }
    fn put_random(&mut self, random: LegacyRandom) {
        self.random()
            .restore(random.state(), random.cached_gaussian());
    }
    fn random_pos(&mut self, kind: RandomPos, horizontal: i32, vertical: i32) -> Option<[f64; 3]> {
        GoalContext::random_pos(self, kind, horizontal, vertical)
    }
    fn move_to(&mut self, at: [f64; 3], speed: f64) -> bool {
        GoalContext::move_to(self, at, speed)
    }
    fn move_to_path(&mut self, path: Vec<PathNode>, speed: f64) -> Result<(), MoveToPathError> {
        GoalContext::move_to_path(self, path, speed)
    }
    fn stop_navigation(&mut self) {
        GoalContext::stop_navigation(self)
    }
    fn look_at(&mut self, at: [f64; 3]) {
        GoalContext::look_at(self, at)
    }
    fn set_target(&mut self, target: Option<LivingRef>) -> bool {
        GoalContext::set_target(self, target)
    }
    fn attack(&mut self, target: LivingRef) -> bool {
        GoalContext::attack(self, target)
    }
    fn jump(&mut self) {
        GoalContext::jump(self)
    }
    fn delta_movement(&self) -> [f64; 3] {
        GoalContext::delta_movement(self)
    }
    fn set_delta_movement(&mut self, velocity: [f64; 3]) -> bool {
        GoalContext::set_delta_movement(self, velocity)
    }
    fn add_delta_movement(&mut self, delta: [f64; 3]) -> bool {
        GoalContext::add_delta_movement(self, delta)
    }
}

// hidden: a module's side of a goal context.
// no wire: borrows the call's own proxies.
/// Draws come from a copy of the mob's random, which goes back before the next call that could
/// read it and when the context ends.
// exhaustive: its fields are private, so mods cannot build or destructure it
#[doc(hidden)]
pub struct RemoteGoalCx<'a> {
    calls: &'a mut dyn GoalCxCalls,
    random: Option<LegacyRandom>,
}
impl RemoteGoalCx<'_> {
    fn calls(&mut self) -> &mut dyn GoalCxCalls {
        if let Some(random) = self.random.take() {
            self.calls.put_random(random);
        }
        self.calls
    }
}
impl Drop for RemoteGoalCx<'_> {
    fn drop(&mut self) {
        // A panicking module is stopped: its draws are lost with it.
        if !std::thread::panicking() {
            self.calls();
        }
    }
}
impl GoalCxBackend for RemoteGoalCx<'_> {
    fn host(&self) -> &dyn Host {
        self.calls.host()
    }
    fn mob(&self) -> MobRef {
        self.calls.mob()
    }
    fn random(&mut self) -> &mut LegacyRandom {
        let calls = &mut self.calls;
        self.random.get_or_insert_with(|| calls.take_random())
    }
    fn random_pos(&mut self, kind: RandomPos, horizontal: i32, vertical: i32) -> Option<[f64; 3]> {
        self.calls().random_pos(kind, horizontal, vertical)
    }
    fn move_to(&mut self, at: [f64; 3], speed: f64) -> bool {
        self.calls().move_to(at, speed)
    }
    fn move_to_path(&mut self, path: Vec<PathNode>, speed: f64) -> Result<(), MoveToPathError> {
        self.calls().move_to_path(path, speed)
    }
    fn stop_navigation(&mut self) {
        self.calls().stop_navigation()
    }
    fn look_at(&mut self, at: [f64; 3]) {
        self.calls().look_at(at)
    }
    fn set_target(&mut self, target: Option<LivingRef>) -> bool {
        self.calls().set_target(target)
    }
    fn attack(&mut self, target: LivingRef) -> bool {
        self.calls().attack(target)
    }
    fn jump(&mut self) {
        self.calls().jump()
    }
    fn delta_movement(&self) -> [f64; 3] {
        self.calls.delta_movement()
    }
    fn set_delta_movement(&mut self, velocity: [f64; 3]) -> bool {
        self.calls().set_delta_movement(velocity)
    }
    fn add_delta_movement(&mut self, delta: [f64; 3]) -> bool {
        self.calls().add_delta_movement(delta)
    }
}
impl<'a> GoalContext<'a> {
    // hidden: native transport of the borrowed context.
    #[doc(hidden)]
    pub fn __native_frame(&mut self) -> &mut dyn GoalCxCalls {
        self
    }
    // hidden: native transport of the borrowed context.
    #[doc(hidden)]
    pub fn __native_remote(calls: &'a mut dyn GoalCxCalls) -> RemoteGoalCx<'a> {
        RemoteGoalCx {
            calls,
            random: None,
        }
    }
    // hidden: native transport of the borrowed context.
    #[doc(hidden)]
    pub fn __native_from(remote: &'a mut RemoteGoalCx<'_>) -> Self {
        Self::new(remote)
    }
}

impl<'a> GoalRegistrar<'a> {
    // hidden: native transport of the borrowed registrar.
    #[doc(hidden)]
    pub fn __native_frame(&mut self) -> &mut dyn GoalRegistrarBackend {
        self.backend_mut()
    }
    // hidden: native transport of the borrowed registrar.
    #[doc(hidden)]
    pub fn __native_remote(
        calls: &'a mut dyn GoalRegistrarBackend,
    ) -> &'a mut dyn GoalRegistrarBackend {
        calls
    }
    // hidden: native transport of the borrowed registrar.
    #[doc(hidden)]
    pub fn __native_from(remote: &'a mut &mut dyn GoalRegistrarBackend) -> Self {
        Self::new(&mut **remote)
    }
}

// hidden: a behavior context's calls as a module makes them.
/// [`BehaviorCxBackend`] over the context itself.
#[doc(hidden)]
pub trait BehaviorCxCalls {
    fn host(&self) -> &dyn Host;
    fn mob(&self) -> MobRef;
    fn walk_target(&self) -> Option<BrainWalkTarget>;
    fn look_target(&self) -> Option<[f64; 3]>;
    fn attack_target(&self) -> Option<LivingRef>;
    fn set_brain_target(&mut self, target: Option<LivingRef>) -> bool;
    fn set_walk_target(&mut self, at: [i32; 3], speed: f64, close: i32);
}
macro_rules! behavior_cx {
    ($trait:ident for $type:ty, $self:ident => $calls:expr, $calls_mut:expr) => {
        impl $trait for $type {
            fn host(&$self) -> &dyn Host {
                $calls.host()
            }
            fn mob(&$self) -> MobRef {
                $calls.mob()
            }
            fn walk_target(&$self) -> Option<BrainWalkTarget> {
                $calls.walk_target()
            }
            fn look_target(&$self) -> Option<[f64; 3]> {
                $calls.look_target()
            }
            fn attack_target(&$self) -> Option<LivingRef> {
                $calls.attack_target()
            }
            fn set_brain_target(&mut $self, target: Option<LivingRef>) -> bool {
                $calls_mut.set_brain_target(target)
            }
            fn set_walk_target(&mut $self, at: [i32; 3], speed: f64, close: i32) {
                $calls_mut.set_walk_target(at, speed, close)
            }
        }
    };
}
// hidden: a module's side of a behavior context.
// no wire: borrows the call's own proxies.
// exhaustive: its fields are private, so mods cannot build or destructure it
#[doc(hidden)]
pub struct RemoteBehaviorCx<'a>(&'a mut dyn BehaviorCxCalls);
behavior_cx!(BehaviorCxBackend for RemoteBehaviorCx<'_>, self => self.0, self.0);
behavior_cx!(BehaviorCxCalls for BehaviorCx<'_>, self => self.backend(), self.backend_mut());
impl<'a> BehaviorCx<'a> {
    // hidden: native transport of the borrowed context.
    #[doc(hidden)]
    pub fn __native_frame(&mut self) -> &mut dyn BehaviorCxCalls {
        self
    }
    // hidden: native transport of the borrowed context.
    #[doc(hidden)]
    pub fn __native_remote(calls: &'a mut dyn BehaviorCxCalls) -> RemoteBehaviorCx<'a> {
        RemoteBehaviorCx(calls)
    }
    // hidden: native transport of the borrowed context.
    #[doc(hidden)]
    pub fn __native_from(remote: &'a mut RemoteBehaviorCx<'_>) -> Self {
        Self::new(remote)
    }
}

// hidden: a module's side of a behavior registrar.
// no wire: borrows the call's own proxies.
// exhaustive: its fields are private, so mods cannot build or destructure it
#[doc(hidden)]
pub struct RemoteBehaviorRegistrar<'a> {
    calls: &'a mut dyn BehaviorRegistrarBackend,
    mob: String,
}
impl<'a> BehaviorRegistrar<'a> {
    // hidden: native transport of the borrowed registrar.
    #[doc(hidden)]
    pub fn __native_frame(&mut self) -> &mut dyn BehaviorRegistrarBackend {
        self
    }
    // hidden: native transport of the borrowed registrar.
    #[doc(hidden)]
    pub fn __native_remote(
        calls: &'a mut dyn BehaviorRegistrarBackend,
    ) -> RemoteBehaviorRegistrar<'a> {
        let mob = calls.mob_id().to_owned();
        RemoteBehaviorRegistrar { calls, mob }
    }
    // hidden: native transport of the borrowed registrar. The game's own registrar fills in
    // who registers when the behavior reaches it.
    #[doc(hidden)]
    pub fn __native_from(remote: &'a mut RemoteBehaviorRegistrar<'_>) -> Self {
        Self::new(&mut *remote.calls, &remote.mob, "", "")
    }
}

/// Entry conditions are static in the API and a brain is built for every mob: equal lists share
/// one allocation, kept for the life of the game like the module that wrote them.
fn entry(list: Vec<(BrainMemory, MemoryStatus)>) -> &'static [(BrainMemory, MemoryStatus)] {
    static LISTS: Mutex<Vec<&'static [(BrainMemory, MemoryStatus)]>> = Mutex::new(Vec::new());
    let mut lists = LISTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = lists.iter().find(|known| **known == list) {
        return known;
    }
    lists.push(list.leak());
    lists[lists.len() - 1]
}

impl Wire for RegisteredBehavior {
    const LAYOUT_SEED: u64 = layout_name("RegisteredBehavior");
    const MIN: usize = 8;
    fn layout(visiting: &mut Vec<&'static str>) -> u64 {
        type Body = (crate::Activity, [i32; 3], Vec<(BrainMemory, MemoryStatus)>);
        crate::wire::layout_mix(
            crate::wire::layout_mix(Self::LAYOUT_SEED, <Body as Wire>::layout(visiting)),
            <Box<dyn Behavior> as Wire>::layout(visiting),
        )
    }
    fn put(&self, out: &mut Writer) {
        out.fail(WireError::Invalid("a boxed handler needs owned encoding"));
    }
    fn put_owned(self, out: &mut Writer) {
        out.put(&self.activity);
        out.put(&[self.priority, self.min, self.max]);
        out.put(self.entry);
        out.put_owned(self.behavior);
    }
    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let activity = input.take()?;
        let [priority, min, max] = input.take()?;
        Ok(Self {
            mod_id: "",
            part: "",
            activity,
            priority,
            min,
            max,
            entry: entry(input.take()?),
            behavior: input.take()?,
        })
    }
}

/// What a module registers takes the name of the registrar it was lent.
impl BehaviorRegistrarBackend for BehaviorRegistrar<'_> {
    fn add_behavior(&mut self, registration: RegisteredBehavior) -> Result<(), BehaviorRefusal> {
        self.register(registration)
    }
    fn mob_id(&self) -> &str {
        self.registered_mob()
    }
}
