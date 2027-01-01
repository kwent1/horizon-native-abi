//! What the three mods that run in one game together have in common.
//! `crates/horizon-mod-host/src/native_c/package/several_tests.rs` runs them.
use mod_api::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

/// How many resource reloads reached this mod: each library has its own.
static RELOADS: AtomicU32 = AtomicU32::new(0);
/// Whether a chat line asked this mod to fail in the next reload.
static FAILS: AtomicBool = AtomicBool::new(false);

struct Files;
impl ClientReloadListener for Files {
    fn prepare(
        &self,
        _: &ClientReloadContext,
    ) -> Result<Box<dyn ReloadApply>, ReloadResourceError> {
        assert!(!FAILS.load(Ordering::Relaxed), "asked to fail");
        Ok(<dyn ReloadApply>::new(|| {
            RELOADS.fetch_add(1, Ordering::Relaxed);
        }))
    }
}

/// Listens to the resource reload under the mod's own name.
pub fn listen(id: &str, event: &mut AddClientReloadListenersEvent) {
    let name = Identifier::parse(&format!("{id}:files")).unwrap();
    let files = FileToIdConverter::json(id).unwrap();
    let added = event.listeners.add_listener(name, files, Arc::new(Files));
    added.unwrap();
}

/// The packages this mod sees, as one component name.
pub fn packages(id: &str, context: &RegistrationContext) -> String {
    let seen: Vec<_> = context.mods().ids().collect();
    format!("{id}:sees/{}", seen.join("/"))
}

/// Adds the mod's name to a chat line, and how many reloads it saw when the line asks. Returns the
/// line as it came.
pub fn sign(event: &mut ClientChatReceivedEvent, name: &str) -> String {
    let line = event.message.plain();
    if line == format!("no reload in {name}") {
        FAILS.store(true, Ordering::Relaxed);
    }
    let count = line
        .contains("reloads")
        .then(|| RELOADS.load(Ordering::Relaxed));
    let count = count.map_or_else(String::new, |count| count.to_string());
    *event.message = Text::literal(format!("{line} {name}{count}"));
    line
}

pub fn says(host: &mut dyn ClientHost, line: &str) {
    host.show_action_bar(Text::literal(line)).unwrap();
}
