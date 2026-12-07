// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare pending XSync timeouts, signed resize requests and frame feedback with archived Mutter C.

use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};

mod request {
    include!("../mutter/src/x11/sync-request.rs");

    pub(crate) use frame_feedback::*;

    pub fn snapshot(request: &PendingRequest) -> (i64, i64, bool, bool) {
        let state = request.resize.get();
        (
            state.serial,
            state.wait_serial,
            state.extended,
            state.disabled,
        )
    }
}

use request::*;

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 4096;
type Object = *mut c_void;
type Remove = unsafe extern "C" fn(c_uint) -> c_int;
type Schedule = unsafe extern "C" fn(c_uint, Object) -> c_uint;
type NativeArm = unsafe extern "C" fn(Object, Schedule);
type NativeFinish = unsafe extern "C" fn(Object, Remove);
type NativeExpire = unsafe extern "C" fn(Object);
type NativeFrameDispatch = unsafe extern "C" fn(Object, Delivery, i64, Object, &Services);

#[repr(C)]
#[derive(Default)]
struct NativeState {
    timeout: c_uint,
    serial: i64,
    wait_serial: i64,
    extended: c_int,
    disabled: c_int,
    last_drawn_time: i64,
    frames: Object,
    needs_drawn: c_int,
    window: Object,
    feedback_context: Object,
    feedback_services: *const Services,
}

struct Policy {
    prepare: unsafe extern "C" fn(Object, *mut WireRequest) -> c_int,
    observe: unsafe extern "C" fn(Object, i64) -> c_int,
    complete: unsafe extern "C" fn(Object, i64, Remove),
    waiting: unsafe extern "C" fn(Object) -> c_int,
}

struct FrameQueue {
    queue: NativeExpire,
    assign: unsafe extern "C" fn(Object, i64),
    dispatch: NativeFrameDispatch,
    clear: NativeExpire,
}

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Object;
    fn dlsym(handle: Object, name: *const c_char) -> Object;
    fn dlclose(handle: Object) -> c_int;
}

#[derive(Debug, PartialEq, Eq)]
enum Effect {
    Schedule(c_uint, c_uint),
    Remove(c_uint),
}

#[derive(Default)]
struct Fixture {
    next: c_uint,
    effects: Vec<Effect>,
}

std::thread_local! {
    static FIXTURE: RefCell<Fixture> = RefCell::new(Fixture::default());
}

unsafe extern "C" fn schedule(interval: c_uint, _: Object) -> c_uint {
    FIXTURE.with_borrow_mut(|fixture| {
        fixture.next += 1;
        fixture
            .effects
            .push(Effect::Schedule(interval, fixture.next));
        fixture.next
    })
}

unsafe extern "C" fn arm(counter: Object) -> c_uint {
    // SAFETY: Reuse the same callback-free schedule operation as the C fixture.
    unsafe { schedule(1000, counter) }
}

unsafe extern "C" fn remove(id: c_uint) -> c_int {
    FIXTURE.with_borrow_mut(|fixture| fixture.effects.push(Effect::Remove(id)));
    1
}

fn extract<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let start = source.find(begin).expect("start of archived C function");
    let finish = source[start..]
        .find(end)
        .expect("end of archived C function");
    &source[start..start + finish]
}

fn native() -> CString {
    let source = Command::new("git")
        .args(["show", &format!("{PIN}:src/x11/meta-sync-counter.c")])
        .output()
        .expect("read archived Mutter");
    assert!(source.status.success());
    let source = String::from_utf8(source.stdout).expect("UTF-8 C source");
    let (_, register) = source
        .split_once("  sync_counter->sync_request_timeout_id = mtk_timeout_add_once")
        .unwrap();
    let (register, _) = register
        .split_once("\n\n  meta_compositor_sync_updates_frozen")
        .unwrap();
    let (_, close) = source.split_once("\nmeta_sync_counter_clear (").unwrap();
    let (_, close) = close.split_once("\n{\n").unwrap();
    let (close, _) = close
        .split_once("  meta_sync_counter_destroy_sync_alarm")
        .unwrap();
    let (_, timeout) = source.split_once("\nsync_request_timeout (").unwrap();
    let (_, timeout) = timeout
        .split_once("  sync_counter->sync_request_timeout_id = 0;")
        .unwrap();
    assert!(timeout.starts_with("\n\n  /* We have now waited"));
    let (_, ack) = source.split_once("\nmeta_sync_counter_update (").unwrap();
    let (_, ack) = ack.split_once("      g_clear_handle_id (").unwrap();
    let (ack, _) = ack.split_once("\n    }").unwrap();

    let reserve = extract(
        &source,
        "  wait_serial = sync_counter->sync_request_serial + 240;",
        "\n  ev.type",
    );
    let wire = extract(&source, "  ev.data.l[2] = wait_serial", "\n\n");
    let before_thaw = extract(
        &source,
        "  if (sync_counter->extended_sync_request_counter && new_counter_value % 2 == 0)",
        "\n  meta_compositor_sync_updates_frozen",
    );
    let after_thaw = extract(
        &source,
        "  if (new_counter_value >= sync_counter->sync_request_wait_serial",
        "\n\n  if (needs_frame_drawn)",
    );
    let expiry = extract(
        &source,
        "  sync_counter->disabled = TRUE;",
        "\n  meta_compositor_sync_updates_frozen",
    );
    let waiting = extract(
        &source,
        "gboolean\nmeta_sync_counter_is_waiting (",
        "\ngboolean\nmeta_sync_counter_is_waiting_response",
    );
    let (_, frame_queue) = source
        .split_once("\nvoid\nmeta_sync_counter_queue_frame_drawn (")
        .unwrap();
    let frame_data = extract(
        &source,
        "typedef struct\n{\n  uint64_t sync_request_serial;",
        "\n\nvoid\nmeta_sync_counter_init",
    );

    let directory = Path::new("build/x11-sync-request-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let fixture = directory.join("reference.c");
    let loaded = directory.join("reference.so");
    fs::write(
        &fixture,
        format!(
            r#"
#include <glib.h>
#include <stdint.h>
{frame_data}
typedef struct {{ int64_t global_frame_counter; }} ClutterFrameInfo;
typedef struct MetaWindow MetaWindow;
typedef struct {{
    gint64 (*now)(gpointer);
    void (*send)(gpointer, int, const FrameData *);
}} FrameServices;
typedef struct {{
    guint sync_request_timeout_id;
    gint64 sync_request_serial, sync_request_wait_serial;
    gboolean extended_sync_request_counter, disabled;
    gint64 frame_drawn_time;
    GList *frames;
    gboolean needs_frame_drawn;
    MetaWindow *window;
    gpointer feedback_context;
    const FrameServices *feedback_services;
}} MetaSyncCounter;
typedef struct {{ guint32 low; gint32 high; gboolean extended; }} WireRequest;
#define sync_request_timeout ((GSourceOnceFunc) NULL)
#define mtk_timeout_add_once(ms, ignored, counter) (schedule(ms, counter))
#define mtk_source_set_name_by_id(id, name) ((void) 0)
void arm(MetaSyncCounter *sync_counter, guint (*schedule)(guint, gpointer)) {{
  sync_counter->sync_request_timeout_id = mtk_timeout_add_once{register}
}}
void retire(MetaSyncCounter *sync_counter, gboolean (*mtk_source_remove)(guint)) {{
{close}
}}
void expire(MetaSyncCounter *sync_counter) {{
  sync_counter->sync_request_timeout_id = 0;
{expiry}
}}
void acknowledge(MetaSyncCounter *sync_counter, gboolean (*mtk_source_remove)(guint)) {{
      g_clear_handle_id ({ack}
}}
gboolean prepare(MetaSyncCounter *sync_counter, WireRequest *out) {{
    gint64 wait_serial;
    struct {{ struct {{ glong l[5]; }} data; }} ev;
    if (sync_counter->sync_request_timeout_id || sync_counter->disabled)
        return FALSE;
{reserve}
{wire}
    *out = (WireRequest){{ ev.data.l[2], ev.data.l[3], ev.data.l[4] }};
    return TRUE;
}}
gint observe(MetaSyncCounter *sync_counter, gint64 new_counter_value) {{
    gboolean needs_frame_drawn = FALSE;
    gboolean no_delay_frame = FALSE;
{before_thaw}
    return needs_frame_drawn ? (no_delay_frame ? 2 : 1) : 0;
}}
void complete(MetaSyncCounter *sync_counter, gint64 new_counter_value,
              gboolean (*mtk_source_remove)(guint)) {{
{after_thaw}
}}
{waiting}
static void do_send_frame_drawn(MetaSyncCounter *counter, FrameData *frame) {{
    frame->frame_drawn_time = counter->feedback_services->now(counter->feedback_context);
    counter->frame_drawn_time = frame->frame_drawn_time;
    counter->feedback_services->send(counter->feedback_context, 0, frame);
}}
static void do_send_frame_timings(MetaSyncCounter *counter, FrameData *frame,
                                  int refresh_interval, int64_t presentation_time) {{
    counter->feedback_services->send(counter->feedback_context, 1, frame);
}}
static void send_frame_timings(MetaSyncCounter *counter, FrameData *frame,
                               ClutterFrameInfo *info, int64_t presentation_time) {{
    do_send_frame_timings(counter, frame, 0, presentation_time);
}}
#undef g_warning
#undef g_debug
#define g_warning(...) ((void) 0)
#define g_debug(...) ((void) 0)
void
meta_sync_counter_queue_frame_drawn ({frame_queue}
void dispatch_frames(MetaSyncCounter *counter, int delivery, gint64 frame,
                     gpointer context, const FrameServices *services) {{
    ClutterFrameInfo info = {{ frame }};
    counter->feedback_context = context;
    counter->feedback_services = services;
    switch (delivery) {{
        case 0: meta_sync_counter_send_frame_drawn(counter); break;
        case 1: meta_sync_counter_complete_frame(counter, &info, 0); break;
        case 2: meta_sync_counter_finish_incomplete(counter); break;
    }}
}}
void clear_frames(MetaSyncCounter *counter) {{
    g_clear_list(&counter->frames, g_free);
}}
"#
        ),
    )
    .expect("write fixture");

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "glib-2.0"])
        .output()
        .expect("query GLib");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("UTF-8 pkg-config output");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(&fixture)
        .arg("-o")
        .arg(&loaded)
        .args(flags.split_whitespace())
        .status()
        .expect("compile archived source");
    assert!(status.success());
    CString::new(loaded.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn compare(native_arm: NativeArm, ack: NativeFinish, retire: NativeFinish, expire: NativeExpire) {
    let mut archived = NativeState::default();
    let counter = ptr::from_mut(&mut archived).cast();
    let mut seed = 0x3852_f17d_u32;
    // SAFETY: The Rust request slot owns one reference throughout each
    // transaction and releases it after retirement. The fixture counter is
    // pinned. Callbacks do not dispatch or retain the counter.
    unsafe {
        let mut owner: *const PendingRequest = gr8_x11_sync_request_new();
        for index in 0..STEPS {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            FIXTURE.with_borrow_mut(|fixture| *fixture = Fixture::default());
            let former = archived.timeout;
            match (seed >> 28, former) {
                (0..=7, 0) => native_arm(counter, schedule),
                (8..=10, _) => ack(counter, remove),
                (11..=13, _) => expire(counter),
                (14..=15, _) => retire(counter, remove),
                _ => {}
            }
            let expected = FIXTURE.with_borrow_mut(|fixture| mem::take(&mut fixture.effects));
            FIXTURE.with_borrow_mut(|fixture| *fixture = Fixture::default());

            match (seed >> 28, former) {
                (0..=7, 0) => gr8_x11_sync_request_arm(owner, counter, arm),
                (8..=10, _) => {
                    gr8_x11_sync_request_finish(owner, Completion::Acknowledged, remove);
                }
                (11..=13, _) => {
                    gr8_x11_sync_request_finish(owner, Completion::TimedOut, remove);
                }
                (14..=15, _) => {
                    // Simulate holding a scope reference as native code
                    // retires or replaces the counter during notification.
                    let dispatch = gr8_x11_sync_request_ref(owner);
                    gr8_x11_sync_request_finish(owner, Completion::Retired, remove);
                    gr8_x11_sync_request_unref(owner);
                    owner = gr8_x11_sync_request_new();
                    assert_eq!(gr8_x11_sync_request_is_live(dispatch), 0);
                    assert_eq!(gr8_x11_sync_request_is_live(owner), 1);
                    gr8_x11_sync_request_unref(dispatch);
                }
                _ => {}
            }
            let actual = FIXTURE.with_borrow_mut(|fixture| mem::take(&mut fixture.effects));
            assert_eq!(expected, actual, "operation {index}");
            assert_eq!(
                archived.timeout != 0,
                gr8_x11_sync_request_has_timeout(owner) != 0
            );
        }
        gr8_x11_sync_request_finish(owner, Completion::Retired, remove);
        gr8_x11_sync_request_unref(owner);
    }
}

fn compare_policy(
    policy: Policy,
    native_arm: NativeArm,
    expire: NativeExpire,
    retire: NativeFinish,
) {
    let mut archived = NativeState::default();
    let counter = ptr::from_mut(&mut archived).cast();
    let mut seed = 0x507e_a36c_u32;
    // SAFETY: Both owners and the C fixture stay pinned through all operations.
    // The timer mock only records removal and never dispatches another source.
    unsafe {
        let owner = gr8_x11_sync_request_new();
        for index in 0..STEPS {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            FIXTURE.with_borrow_mut(|fixture| fixture.effects.clear());
            let serial = i64::from(seed as i32) * 1024 + i64::from(seed & 1);
            let mode = c_int::from(seed & 0x1000 != 0);
            let configure = |archived: &mut NativeState, serial: i64| {
                archived.extended = mode;
                archived.serial = serial;
                gr8_x11_sync_request_set_extended(owner, mode);
                gr8_x11_sync_request_seed(owner, (serial >> 32) as i32, serial as u32);
            };
            match seed >> 29 {
                0..=1 => configure(&mut archived, serial),
                2..=3 => {
                    let mut expected = WireRequest::default();
                    let mut actual = WireRequest::default();
                    let prepared = (policy.prepare)(counter, &mut expected);
                    assert_eq!(gr8_x11_sync_request_prepare(owner, &mut actual), prepared);
                    assert_eq!(expected, actual);
                    if prepared != 0 {
                        let id = FIXTURE.with_borrow(|fixture| fixture.next);
                        native_arm(counter, schedule);
                        let c_effect = FIXTURE.with_borrow_mut(|fixture| {
                            fixture.next = id;
                            mem::take(&mut fixture.effects)
                        });
                        gr8_x11_sync_request_arm(owner, counter, arm);
                        let rust_effect =
                            FIXTURE.with_borrow_mut(|fixture| mem::take(&mut fixture.effects));
                        assert_eq!(c_effect, rust_effect);
                    }
                }
                4 if archived.timeout != 0 => {
                    expire(counter);
                    gr8_x11_sync_request_finish(owner, Completion::TimedOut, remove);
                }
                _ => {
                    let observed = match index % 4 {
                        0 => archived.serial + 1,
                        1 => archived.wait_serial,
                        2 => archived.wait_serial | 1,
                        _ => serial,
                    };
                    let expected = (policy.observe)(counter, observed);
                    let mut actual_serial = 0;
                    let actual = gr8_x11_sync_request_begin_update(
                        owner,
                        (observed >> 32) as i32,
                        observed as u32,
                        &mut actual_serial,
                    );
                    assert_eq!(actual as c_int, expected);
                    assert_eq!(actual_serial, observed);
                    if index % 5 == 0 {
                        // A nested native property update can negotiate another mode
                        // before the outer announcement reaches post-thaw completion.
                        configure(&mut archived, serial);
                    }
                    let prior = FIXTURE.with_borrow_mut(|fixture| mem::take(&mut fixture.effects));
                    (policy.complete)(counter, observed, remove);
                    let c_effect =
                        FIXTURE.with_borrow_mut(|fixture| mem::take(&mut fixture.effects));
                    gr8_x11_sync_request_end_update(owner, actual_serial, remove);
                    let rust_effect =
                        FIXTURE.with_borrow_mut(|fixture| mem::take(&mut fixture.effects));
                    assert_eq!(c_effect, rust_effect);
                    assert!(prior.is_empty());
                }
            }
            assert_eq!(
                request::snapshot(&*owner),
                (
                    archived.serial,
                    archived.wait_serial,
                    archived.extended != 0,
                    archived.disabled != 0
                ),
                "operation {index}"
            );
            assert_eq!(
                gr8_x11_sync_request_is_waiting(owner),
                (policy.waiting)(counter)
            );
            assert_eq!(gr8_x11_sync_request_is_extended(owner), archived.extended);
            assert_eq!(
                gr8_x11_sync_request_has_timeout(owner),
                c_int::from(archived.timeout != 0)
            );
        }
        retire(counter, remove);
        gr8_x11_sync_request_finish(owner, Completion::Retired, remove);
        gr8_x11_sync_request_unref(owner);
    }
}

#[derive(Default)]
struct Feedback {
    time: i64,
    effects: Vec<(Message, Frame)>,
}

unsafe extern "C" fn feedback_now(context: Object) -> i64 {
    // SAFETY: Each dispatch pins one feedback collector.
    let feedback = unsafe { &mut *context.cast::<Feedback>() };
    feedback.time += 1;
    feedback.time
}

unsafe extern "C" fn feedback_send(context: Object, message: Message, frame: *const Frame) {
    // SAFETY: The collector and payload remain live for this call.
    let (feedback, frame) = unsafe { (&mut *context.cast::<Feedback>(), *frame) };
    feedback.effects.push((message, frame));
}

fn compare_frames(native: FrameQueue) {
    let mut archived = NativeState::default();
    let counter = ptr::from_mut(&mut archived).cast();
    let mut expected = Feedback::default();
    let mut actual = Feedback::default();
    let services = Services {
        now: feedback_now,
        send: feedback_send,
    };
    let mut seed = 0x7af1_459d_u32;

    // SAFETY: The native state, Rust request and feedback collectors stay
    // alive throughout the comparison. Effects only record copied payloads.
    unsafe {
        let owner = gr8_x11_sync_request_new();
        for index in 0..STEPS {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let frame = (index / 4) as i64;
            match seed >> 29 {
                0..=2 => {
                    let serial = i64::from(seed as i32) * 1024;
                    archived.serial = serial;
                    gr8_x11_sync_request_seed(owner, (serial >> 32) as i32, serial as u32);
                    (native.queue)(counter);
                    gr8_x11_frame_feedback_queue(owner);
                }
                3..=4 => {
                    (native.assign)(counter, frame);
                    gr8_x11_frame_feedback_assign(owner, frame);
                }
                next => {
                    let delivery = match next {
                        5 => Delivery::Drawn,
                        6 => Delivery::Complete,
                        _ => Delivery::Incomplete,
                    };
                    (native.dispatch)(
                        counter,
                        delivery,
                        frame - 1,
                        ptr::from_mut(&mut expected).cast(),
                        &services,
                    );
                    gr8_x11_frame_feedback_dispatch(
                        owner,
                        delivery,
                        frame - 1,
                        ptr::from_mut(&mut actual).cast(),
                        &services,
                    );
                    assert_eq!(expected.effects, actual.effects, "operation {index}");
                    assert_eq!(
                        archived.last_drawn_time,
                        gr8_x11_frame_feedback_last_drawn(owner)
                    );
                    expected.effects.clear();
                    actual.effects.clear();
                }
            }
        }
        (native.clear)(counter);
        gr8_x11_sync_request_finish(owner, Completion::Retired, remove);
        gr8_x11_sync_request_unref(owner);
    }
}

fn main() {
    // SAFETY: The generated shared object supplies exactly the tested ABI.
    // Keep it loaded while running all archive calls.
    unsafe {
        let path = native();
        let handle = dlopen(path.as_ptr(), 2);
        assert!(!handle.is_null());
        let symbol = |name: &CStr| {
            let address = dlsym(handle, name.as_ptr());
            assert!(!address.is_null(), "missing {name:?}");
            address
        };
        compare(
            mem::transmute::<Object, NativeArm>(symbol(c"arm")),
            mem::transmute::<Object, NativeFinish>(symbol(c"acknowledge")),
            mem::transmute::<Object, NativeFinish>(symbol(c"retire")),
            mem::transmute::<Object, NativeExpire>(symbol(c"expire")),
        );
        compare_policy(
            Policy {
                prepare: mem::transmute::<Object, _>(symbol(c"prepare")),
                observe: mem::transmute::<Object, _>(symbol(c"observe")),
                complete: mem::transmute::<Object, _>(symbol(c"complete")),
                waiting: mem::transmute::<Object, _>(symbol(c"meta_sync_counter_is_waiting")),
            },
            mem::transmute::<Object, NativeArm>(symbol(c"arm")),
            mem::transmute::<Object, NativeExpire>(symbol(c"expire")),
            mem::transmute::<Object, NativeFinish>(symbol(c"retire")),
        );
        compare_frames(FrameQueue {
            queue: mem::transmute::<Object, _>(symbol(c"meta_sync_counter_queue_frame_drawn")),
            assign: mem::transmute::<Object, _>(symbol(
                c"meta_sync_counter_assign_counter_to_frames",
            )),
            dispatch: mem::transmute::<Object, _>(symbol(c"dispatch_frames")),
            clear: mem::transmute::<Object, _>(symbol(c"clear_frames")),
        });
        assert_eq!(dlclose(handle), 0);
    }
    println!(
        "{STEPS} archived XSync timeout, {STEPS} signed acknowledgment and {STEPS} frame feedback operations matched"
    );
}
