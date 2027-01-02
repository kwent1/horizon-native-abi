//! Calls nested through the bridge, on two threads at once.
use super::*;
use mod_api::prelude::ClientViewClientHost;
use mod_api::*;
static MODULE: OnceLock<Module> = OnceLock::new();
thread_local! { static AT: Cell<u32> = const { Cell::new(0) }; }
/// Calls the game back twice at each of four depths, and checks what each side lent.
unsafe extern "C" fn guest(
    token: u64,
    serve: Option<Serve>,
    id: u32,
    input: Bytes,
    out: *mut Bytes,
) -> i32 {
    // SAFETY: the bridge lends the input, its entry and the output slot for this call.
    let sent = unsafe { input.read() }.unwrap().to_vec();
    if id == wire::RELEASE {
        assert!(!sent.is_empty());
    } else if AT.get() < 4 {
        AT.set(AT.get() + 1);
        for _ in 0..2 {
            let mut reply = Bytes::default();
            assert_eq!(
                unsafe { serve.unwrap()(token, 0, Bytes::default(), &mut reply) },
                0
            );
            assert_eq!(unsafe { reply.read() }.unwrap(), [1]);
            // The game's args are still readable after it nested.
            assert_eq!(unsafe { input.read() }.unwrap(), sent);
        }
        AT.set(AT.get() - 1);
    }
    unsafe { out.write_unaligned(Bytes::default()) };
    0
}
struct W;
impl Host for W {}
mod_api::impl_host_areas!(W);
impl ClientHost for W {}
mod_api::impl_client_host_areas!(W, except(client_view));
impl ClientViewClientHost for W {
    fn is_paused(&self) -> bool {
        let m = MODULE.get().unwrap();
        drop(Handler::shared(m, Id(1 << 32)));
        drop(Handler::new(m, Id(1 << 32 | 1)));
        m.client_tick_post(&mut W, &mut ClientTickPostEvent {});
        true
    }
}
#[test]
fn nested_calls_keep_their_buffers() {
    mod_api::__private::initialize().unwrap();
    let linked = OnceLock::new();
    let _ = linked.set(Linked {
        imports: vec![boundary::import_id("ClientHost", "is_paused").unwrap()],
        ..Linked::default()
    });
    let _ = MODULE.set(Module {
        inner: Arc::new(Instance {
            key: 1 << 20,
            id: "n".into(),
            invoke: guest,
            revision: wire::REVISION,
            linked,
            packet_filters: OnceLock::new(),
            left_out: Mutex::default(),
            stopped: AtomicBool::new(false),
            clipboard: AtomicBool::new(false),
            clipboard_refused: AtomicBool::new(false),
            slots: Mutex::default(),
            releases: Releases::default(),
        }),
        subscribed: &[],
        listeners: &[],
    });
    let run = || {
        let _w = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        MODULE
            .get()
            .unwrap()
            .client_tick_post(&mut W, &mut ClientTickPostEvent {});
    };
    thread::scope(|s| {
        s.spawn(run);
        s.spawn(run);
    });
    assert!(!MODULE.get().unwrap().is_stopped());
}
