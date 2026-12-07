// SPDX-License-Identifier: GPL-2.0-or-later
//! Compare the Rust dispatch decisions and queue semantics with pinned Mutter.
//! Window and backend effects are fixtures. The queue holds actual GObjects.

use std::ffi::{CStr, CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::ptr::{addr_of_mut, null_mut};

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const HEADLESS: c_uint = 1 << 0;
const READY: c_uint = 1 << 1;
const TILE_CHANGED: c_uint = 1 << 2;
const MAXIMIZE_CHANGED: c_uint = 1 << 3;
const FLOATING: c_uint = 1 << 4;
const OVERRIDE_REDIRECT: c_uint = 1 << 5;
const POSITIONED: c_uint = 1 << 6;

const QUEUE: c_uint = 1;
const TILE: c_uint = 2;
const MAXIMIZE: c_uint = 3;
const FULLSCREEN: c_uint = 4;
const MOVE_RESIZE: c_uint = 5;
const RESIZE: c_uint = 6;
const ENTER_NESTED: c_uint = 7;
const EXIT_NESTED: c_uint = 8;

const RECT: [c_int; 4] = [-72, 54, 630, 400];
type Edges = [c_uint; 4];

#[derive(Clone, Copy, Debug, Default)]
enum Effect {
    #[default]
    None,
    SetFullscreen(c_int),
    DispatchNested,
    LoseOutputs,
    LoseOutputsThenDispatchNested,
    Unmanage,
}

#[derive(Clone, Copy, Debug, Default)]
struct Scenario {
    conditions: c_uint,
    current_fullscreen: c_int,
    outer_fullscreen: c_int,
    nested_fullscreen: c_int,
    trigger: c_uint,
    effect: Effect,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Trace {
    events: Vec<c_uint>,
    fullscreen: c_int,
    placed: c_int,
    pending_request: c_uint,
    rect: [c_int; 4],
}

// These types are mirrored by the native fixture below. A fixture GObject's
// data owns its Config. The dispatcher takes a raw pointer to its scoped window.
#[derive(Default)]
#[repr(C)]
struct Config {
    fullscreen: c_int,
    id: c_uint,
    tile_changed: c_int,
    maximize: c_uint,
    floating: c_int,
    positioned: c_int,
    tile_mode: c_uint,
    has_match: c_int,
}

#[repr(C)]
struct Private {
    pending_config: *mut c_void,
    is_ready: c_int,
    pending_fullscreen_only: c_int,
}

#[repr(C)]
struct Window {
    private: Private,
    config: *mut c_void,
    headless: c_int,
    override_redirect: c_int,
    placed: c_int,
    unmanaging: c_int,
    edges: Edges,
    emit: unsafe extern "C" fn(*mut Window, *mut c_void, c_uint, Rectangle),
    context: *mut c_void,
    config_slot: [u64; 5],
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Rectangle {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

const ZERO_RECT: Rectangle = Rectangle {
    x: 0,
    y: 0,
    width: 0,
    height: 0,
};
const MOVE_RECT: Rectangle = Rectangle {
    x: RECT[0],
    y: RECT[1],
    width: RECT[2],
    height: RECT[3],
};

impl Window {
    fn new(config: *mut c_void) -> Self {
        Self {
            private: Private {
                pending_config: null_mut(),
                is_ready: 0,
                pending_fullscreen_only: 0,
            },
            config,
            headless: 0,
            override_redirect: 0,
            placed: 0,
            unmanaging: 0,
            edges: [0; 4],
            emit,
            context: null_mut(),
            config_slot: [0; 5],
        }
    }
}

type Dispatch = unsafe extern "C" fn(*mut Window, *mut c_void);
type NativeDispatch = unsafe extern "C" fn(
    *mut c_void,
    c_uint,
    *const [u64; 5],
    u64,
    unsafe extern "C" fn(*mut c_void, c_uint) -> c_int,
    unsafe extern "C" fn(*mut c_void, c_uint),
);
type Queue = unsafe extern "C" fn(*mut *mut c_void, *mut c_void);
type Take = unsafe extern "C" fn(*mut *mut c_void) -> *mut c_void;
type Slot = *mut [u64; 5];

#[repr(C)]
struct Taken {
    config: *mut c_void,
    phase: c_uint,
    current: c_int,
}

#[derive(Clone, Copy)]
struct PendingPort {
    init: unsafe extern "C" fn(Slot),
    finalize: unsafe extern "C" fn(Slot),
    next: unsafe extern "C" fn(Slot) -> u64,
    queue: unsafe extern "C" fn(Slot, *mut c_void, c_uint, u64, c_int) -> c_int,
    take: unsafe extern "C" fn(Slot) -> Taken,
}

#[derive(Clone, Copy)]
enum PendingDriver {
    Reference(Queue, Take),
    Port(PendingPort),
}

impl PendingDriver {
    // SAFETY: Each window fixture is initialized at its final address and
    // the comparison releases every transferred reference before teardown.
    unsafe fn init(self, window: *mut Window) {
        if let Self::Port(port) = self {
            unsafe { (port.init)(addr_of_mut!((*window).config_slot)) };
        }
    }

    // SAFETY: The caller holds the config and maintains window storage live
    // across potential reentry.
    unsafe fn queue(
        self,
        window: *mut Window,
        config: *mut c_void,
        phase: c_uint,
        generation: u64,
        keep_current: bool,
    ) -> bool {
        unsafe {
            match self {
                Self::Reference(queue, _) => {
                    queue(addr_of_mut!((*window).private.pending_config), config);
                    true
                }
                Self::Port(port) => {
                    (port.queue)(
                        addr_of_mut!((*window).config_slot),
                        config,
                        phase,
                        generation,
                        keep_current.into(),
                    ) != 0
                }
            }
        }
    }

    // SAFETY: The window is initialized and the caller adopts any result.
    unsafe fn take(self, window: *mut Window) -> Taken {
        unsafe {
            match self {
                Self::Reference(_, take) => {
                    let config = take(addr_of_mut!((*window).private.pending_config));
                    Taken {
                        config,
                        phase: 0,
                        current: (!config.is_null()).into(),
                    }
                }
                Self::Port(port) => (port.take)(addr_of_mut!((*window).config_slot)),
            }
        }
    }

    // SAFETY: Call once with an initialized window after taking its request.
    unsafe fn finalize(self, window: *mut Window) {
        if let Self::Port(port) = self {
            unsafe { (port.finalize)(addr_of_mut!((*window).config_slot)) };
        }
    }
}

#[derive(Clone, Copy)]
enum Dispatcher {
    Reference(Dispatch),
    Port(NativeDispatch),
}

#[derive(Clone, Copy)]
struct Driver {
    dispatch: Dispatcher,
    pending: PendingDriver,
}

#[derive(Clone, Copy)]
struct Context {
    driver: Driver,
    scenario: Scenario,
    trace: *mut Trace,
    nested: *mut c_void,
}

struct NativeCall {
    window: *mut Window,
    config: *mut c_void,
    phase: c_uint,
    generation: u64,
}

// SAFETY: Each dispatch and all nested calls use live scoped mock windows and
// requests. Transient callback context pointers are never retained.
unsafe fn run(driver: Driver, window: *mut Window, config: *mut c_void, phase: c_uint) {
    match (driver.dispatch, driver.pending) {
        (Dispatcher::Reference(reference), PendingDriver::Reference(..)) => {
            assert_eq!(phase, 0);
            unsafe { reference(window, config) };
        }
        (Dispatcher::Port(dispatch), PendingDriver::Port(pending)) => {
            // SAFETY: The fixture initializes this slot before dispatch and
            // leaves it pinned through every synchronous nested operation.
            unsafe {
                let slot = addr_of_mut!((*window).config_slot);
                let generation = (pending.next)(slot);
                let mut context = NativeCall {
                    window,
                    config,
                    phase,
                    generation,
                };
                dispatch(
                    addr_of_mut!(context).cast(),
                    phase,
                    slot,
                    generation,
                    probe,
                    apply,
                );
            }
        }
        _ => unreachable!("a fixture uses one driver for dispatch and queue ownership"),
    }
}

unsafe extern "C" fn probe(context: *mut c_void, id: c_uint) -> c_int {
    // SAFETY: run keeps the native call and all its pointees live. Queries
    // borrow data only for this callback, before any possible nested apply.
    unsafe {
        let NativeCall { window, config, .. } = *context.cast::<NativeCall>();
        let current = &*fields((*window).config);
        let requested = &*fields(config);
        match id {
            0 => (*window).unmanaging,
            1 => ((*window).headless != 0 || (*window).private.is_ready == 0).into(),
            2 => requested.tile_changed,
            3 => (requested.maximize != current.maximize).into(),
            4 => (requested.fullscreen != current.fullscreen).into(),
            5 => (requested.floating != 0 && (*window).override_redirect == 0).into(),
            6 => requested.positioned,
            _ => panic!("unknown query {id}"),
        }
    }
}

unsafe extern "C" fn apply(context: *mut c_void, id: c_uint) {
    // SAFETY: The pointers follow the same contract as probe. Do not retain
    // references to the window or config when emit can reenter.
    unsafe {
        let NativeCall {
            window,
            config,
            phase,
            generation,
        } = *context.cast::<NativeCall>();
        let pending = (*(*window).context.cast::<Context>()).driver.pending;
        match id {
            0 => {
                if pending.queue(window, config, phase, generation, false) {
                    emit(window, config, QUEUE, ZERO_RECT);
                }
            }
            1 => emit(window, config, TILE, ZERO_RECT),
            2 => emit(window, config, MAXIMIZE, ZERO_RECT),
            3 => emit(window, config, FULLSCREEN, ZERO_RECT),
            4 => {
                (*window).placed = 1;
                emit(window, config, MOVE_RESIZE, MOVE_RECT);
            }
            5 => emit(window, config, RESIZE, MOVE_RECT),
            6 => {
                if pending.queue(window, config, 1, generation, true) {
                    emit(window, config, QUEUE, ZERO_RECT);
                }
            }
            _ => panic!("unknown action {id}"),
        }
    }
}

unsafe extern "C" fn emit(
    window: *mut Window,
    config: *mut c_void,
    event: c_uint,
    rect: Rectangle,
) {
    // SAFETY: evaluate keeps all pointers live during the dispatch, including
    // nested calls. Copy the context and avoid borrowing across reentry.
    unsafe {
        let Context {
            driver,
            scenario,
            trace,
            nested,
        } = *(*window).context.cast::<Context>();
        (*trace).events.push(event);
        match event {
            QUEUE => {
                if let PendingDriver::Reference(..) = driver.pending {
                    driver.pending.queue(window, config, 0, 0, false);
                }
            }
            TILE => {}
            MAXIMIZE => (*fields((*window).config)).maximize = (*fields(config)).maximize,
            FULLSCREEN => (*fields((*window).config)).fullscreen = (*fields(config)).fullscreen,
            MOVE_RESIZE | RESIZE => {
                (*trace).rect = [rect.x, rect.y, rect.width, rect.height];
                return;
            }
            _ => panic!("unknown event {event}"),
        }
        if (*fields(config)).id != 1 || event != scenario.trigger {
            return;
        }
        match scenario.effect {
            Effect::None => {}
            Effect::SetFullscreen(value) => (*fields((*window).config)).fullscreen = value,
            Effect::LoseOutputs => (*window).headless = 1,
            Effect::Unmanage => (*window).unmanaging = 1,
            Effect::DispatchNested | Effect::LoseOutputsThenDispatchNested => {
                if matches!(scenario.effect, Effect::LoseOutputsThenDispatchNested) {
                    (*window).headless = 1;
                }
                (*trace).events.push(ENTER_NESTED);
                run(driver, window, nested, 0);
                (*trace).events.push(EXIT_NESTED);
            }
        }
    }
}

fn evaluate(driver: Driver, scenario: Scenario) -> Trace {
    evaluate_through_recovery(driver, scenario, None)
}

fn evaluate_through_recovery(
    driver: Driver,
    scenario: Scenario,
    fullscreen_at_recovery: Option<c_int>,
) -> Trace {
    let enabled = |flag| c_int::from(scenario.conditions & flag != 0);
    let current = Object::config(Config {
        fullscreen: scenario.current_fullscreen,
        ..Config::default()
    });
    let outer = Object::config(Config {
        id: 1,
        fullscreen: scenario.outer_fullscreen,
        tile_changed: enabled(TILE_CHANGED),
        maximize: enabled(MAXIMIZE_CHANGED) as c_uint,
        floating: enabled(FLOATING),
        positioned: enabled(POSITIONED),
        ..Config::default()
    });
    let nested = Object::config(Config {
        id: 2,
        fullscreen: scenario.nested_fullscreen,
        maximize: enabled(MAXIMIZE_CHANGED) as c_uint,
        ..Config::default()
    });
    let mut trace = Trace::default();
    let mut context = Context {
        driver,
        scenario,
        trace: addr_of_mut!(trace),
        nested: nested.0,
    };
    let mut window = Window::new(current.0);
    window.private.is_ready = enabled(READY);
    window.headless = enabled(HEADLESS);
    window.override_redirect = enabled(OVERRIDE_REDIRECT);
    window.context = addr_of_mut!(context).cast();
    // SAFETY: The scoped fixture owns all the objects and its context until
    // synchronous dispatch returns. Clear its owned slot before dropping.
    unsafe {
        let window_ptr = addr_of_mut!(window);
        driver.pending.init(window_ptr);
        run(driver, window_ptr, outer.0, 0);
        if let Some(fullscreen) = fullscreen_at_recovery {
            window.headless = 0;
            (*fields(current.0)).fullscreen = fullscreen;
            let taken = driver.pending.take(window_ptr);
            assert_eq!(taken.phase, 1);
            assert_eq!(taken.current, 1);
            assert!(!taken.config.is_null());
            let resumed = Object(taken.config);
            run(driver, window_ptr, resumed.0, taken.phase);
        }
        trace.fullscreen = (*fields(current.0)).fullscreen;
        trace.placed = window.placed;
        let taken = driver.pending.take(window_ptr);
        if !taken.config.is_null() {
            trace.pending_request = (*fields(taken.config)).id;
            drop(Object(taken.config));
        }
        driver.pending.finalize(window_ptr);
    }
    trace
}

type WeakNotify = unsafe extern "C" fn(*mut c_void, *mut c_void);

// SAFETY: These signatures match the GObject API. No variadic properties are
// supplied to g_object_new, so the first property name is null.
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_get_type() -> usize;
    fn g_object_new(
        object_type: usize,
        first_property_name: *const std::ffi::c_char,
        ...
    ) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
    fn g_object_get_data(object: *mut c_void, key: *const std::ffi::c_char) -> *mut c_void;
    fn g_object_set_data_full(
        object: *mut c_void,
        key: *const std::ffi::c_char,
        data: *mut c_void,
        destroy: unsafe extern "C" fn(*mut c_void),
    );
    fn g_object_weak_ref(object: *mut c_void, notify: WeakNotify, data: *mut c_void);
}

struct Object(*mut c_void);

impl Object {
    fn new() -> Self {
        // SAFETY: The base GObject type is instantiable without properties.
        let object = unsafe { g_object_new(g_object_get_type(), null_mut()) };
        assert!(!object.is_null());
        Self(object)
    }

    fn config(config: Config) -> Self {
        unsafe extern "C" fn drop_config(raw: *mut c_void) {
            // SAFETY: The destroy callback receives the owned Box installed below.
            drop(unsafe { Box::from_raw(raw.cast::<Config>()) });
        }
        let object = Self::new();
        let config = Box::into_raw(Box::new(config)).cast();
        // SAFETY: Transfers the box to a live GObject; its unique destroy
        // callback reclaims it when the object finalizes.
        unsafe { g_object_set_data_full(object.0, c"fixture".as_ptr(), config, drop_config) };
        object
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: Each Object owns exactly one live reference.
        unsafe { g_object_unref(self.0) };
    }
}

// SAFETY: Callers pass a live fixture config and bound all uses to its lifetime.
unsafe fn fields(config: *mut c_void) -> *mut Config {
    unsafe { g_object_get_data(config, c"fixture".as_ptr()).cast() }
}

struct QueueProbe {
    window: *mut Window,
    pending: PendingDriver,
    replacement: *mut c_void,
    next: *mut c_void,
    events: Vec<c_uint>,
}

unsafe extern "C" fn finalize_first(data: *mut c_void, _dead: *mut c_void) {
    // SAFETY: queue_trace keeps the probe, slot and next request alive through
    // this callback. No reference is kept across the nested queue call.
    unsafe {
        let probe = data.cast::<QueueProbe>();
        let window = (*probe).window;
        let pending = (*probe).pending;
        let published = pending.take(window);
        assert_eq!(published.config, (*probe).replacement);
        (*probe).events.push(3);
        pending.queue(window, (*probe).next, 0, 0, false);
        drop(Object(published.config));
    }
}

struct FinalizeEvent {
    probe: *mut QueueProbe,
    event: c_uint,
}

unsafe extern "C" fn finalize_other(data: *mut c_void, _dead: *mut c_void) {
    // SAFETY: Each registered event and its probe outlive that object's
    // finalization. No dead object is dereferenced.
    unsafe {
        let FinalizeEvent { probe, event } = *data.cast::<FinalizeEvent>();
        (*probe).events.push(event);
    }
}

fn queue_trace(driver: Driver) -> Vec<c_uint> {
    let mut window = Window::new(null_mut());
    let window = addr_of_mut!(window);
    // SAFETY: The fixture is stationary and live until finalization below.
    unsafe { driver.pending.init(window) };
    let mut probe = QueueProbe {
        window,
        pending: driver.pending,
        replacement: null_mut(),
        next: null_mut(),
        events: Vec::new(),
    };
    let raw = addr_of_mut!(probe);
    let queue = |object| {
        // SAFETY: slot always holds an owned GObject reference or null. All
        // supplied objects remain alive throughout the synchronous call.
        unsafe { driver.pending.queue(window, object, 0, 0, false) }
    };
    let take = || {
        // SAFETY: Same slot invariant. The caller adopts the result.
        unsafe { driver.pending.take(window).config }
    };
    let (mut replace_event, mut later_event, mut take_event) = (
        FinalizeEvent {
            probe: raw,
            event: 5,
        },
        FinalizeEvent {
            probe: raw,
            event: 7,
        },
        FinalizeEvent {
            probe: raw,
            event: 8,
        },
    );
    let first = Object::new();
    let replacement = Object::new();
    let next = Object::new();
    let later = Object::new();
    probe.replacement = replacement.0;
    probe.next = next.0;
    // SAFETY: Probe and event data remain live through each explicit
    // finalization below. The finalizers never access the dead GObjects.
    unsafe {
        g_object_weak_ref(first.0, finalize_first, raw.cast());
        g_object_weak_ref(
            replacement.0,
            finalize_other,
            addr_of_mut!(replace_event).cast(),
        );
        g_object_weak_ref(later.0, finalize_other, addr_of_mut!(later_event).cast());
        g_object_weak_ref(next.0, finalize_other, addr_of_mut!(take_event).cast());
    }
    assert!(take().is_null());
    probe.events.push(1);
    queue(first.0);
    queue(first.0);
    drop(first);
    probe.events.push(2);
    queue(replacement.0);
    probe.events.push(4);
    drop(replacement);
    let next_pointer = next.0;
    drop(next);
    let taken = take();
    assert_eq!(taken, next_pointer);
    assert!(take().is_null());
    probe.events.push(6);
    queue(later.0);
    drop(later);
    drop(Object(take()));
    drop(Object(taken));
    assert!(take().is_null());
    probe.events.push(9);
    // SAFETY: The slot is initialized, still live, and empty.
    unsafe { driver.pending.finalize(window) };
    probe.events
}

struct FinalizePending {
    port: PendingPort,
    slot: Slot,
    replacement: *mut c_void,
    generation: u64,
    ran: bool,
}

unsafe extern "C" fn queue_during_finalize(data: *mut c_void, _: *mut c_void) {
    // SAFETY: The fixture, finalizing slot and replacement are all live.
    // Copy function inputs before invoking the foreign boundary.
    unsafe {
        let event = data.cast::<FinalizePending>();
        let (port, slot, replacement, generation) = (
            (*event).port,
            (*event).slot,
            (*event).replacement,
            (*event).generation,
        );
        assert_eq!((port.queue)(slot, replacement, 0, generation, 0), 0);
        assert!((port.take)(slot).config.is_null());
        (*event).ran = true;
    }
}

fn generated_pending_lifecycles(port: PendingPort) {
    const STEPS: usize = 4096;
    let inputs = [Object::new(), Object::new(), Object::new()];
    let mut slot = [0; 5];
    let slot = addr_of_mut!(slot);
    // SAFETY: The inline slot remains stationary. The inputs have ordinary
    // strong references and every take result is adopted immediately.
    unsafe {
        (port.init)(slot);
        assert_eq!((port.queue)(slot, inputs[0].0, 0, 0, 0), 1);
        assert_eq!((port.next)(slot), 1);
        let stale = (port.take)(slot);
        assert_eq!(
            (stale.config, stale.phase, stale.current),
            (inputs[0].0, 0, 0)
        );
        drop(Object(stale.config));
        assert_eq!((port.queue)(slot, inputs[0].0, 1, 1, 0), 1);
        assert_eq!((port.next)(slot), 2);
        assert_eq!((port.queue)(slot, inputs[0].0, 2, 2, 0), 1);
        let updated = (port.take)(slot);
        assert_eq!(
            (updated.config, updated.phase, updated.current),
            (inputs[0].0, 2, 1)
        );
        drop(Object(updated.config));

        let mut generation = 2;
        let mut model = None;
        let mut random = 0x7d58_50f1_u32;
        for _ in 0..STEPS {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            match (random >> 22) % 4 {
                0 => {
                    generation += 1;
                    assert_eq!((port.next)(slot), generation);
                }
                1 | 2 => {
                    let value = inputs[(random >> 20) as usize % inputs.len()].0;
                    let phase = (random >> 17) % 3;
                    let keep = random & 0x4000 != 0;
                    let proposed = generation - u64::from(random & 0x8000 != 0);
                    let accepted = proposed == generation
                        && !(keep && model.is_some_and(|(_, _, old)| old == generation));
                    assert_eq!(
                        (port.queue)(slot, value, phase, proposed, keep.into()),
                        accepted.into()
                    );
                    if accepted {
                        model = Some((value, phase, generation));
                    }
                }
                _ => {
                    let taken = (port.take)(slot);
                    let actual = (taken.config, taken.phase, taken.current);
                    if let Some((value, phase, old)) = model.take() {
                        assert_eq!(actual, (value, phase, (old == generation).into()));
                        drop(Object(taken.config));
                    } else {
                        assert_eq!(actual, (null_mut(), 0, 0));
                    }
                }
            }
        }

        let last = Object::new();
        let mut event = FinalizePending {
            port,
            slot,
            replacement: inputs[0].0,
            generation,
            ran: false,
        };
        g_object_weak_ref(last.0, queue_during_finalize, addr_of_mut!(event).cast());
        assert_eq!((port.queue)(slot, last.0, 2, generation, 0), 1);
        drop(last);
        (port.finalize)(slot);
        assert!(event.ran);
    }
    println!("{STEPS} generated pending-config lifecycle operations");
}

// SAFETY: Linux loader API. Symbols are called only while the generated library
// remains loaded.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlerror() -> *const std::ffi::c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

struct Library(*mut c_void);

impl Library {
    fn open(path: &CStr) -> Self {
        // SAFETY: path is a NUL-terminated library path. RTLD_NOW is 2 on Linux.
        let handle = unsafe { dlopen(path.as_ptr(), 2) };
        if handle.is_null() {
            // SAFETY: On this thread a failed dlopen supplies a NUL-terminated error.
            panic!("{}", unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
        }
        Self(handle)
    }

    fn symbol(&self, name: &CStr) -> *mut c_void {
        // SAFETY: the library handle is live and name is NUL-terminated.
        let symbol = unsafe { dlsym(self.0, name.as_ptr()) };
        assert!(!symbol.is_null(), "missing {name:?}");
        symbol
    }

    fn reference(&self) -> Driver {
        // SAFETY: All symbols have the signatures declared in the C fixture.
        unsafe {
            Driver {
                dispatch: Dispatcher::Reference(std::mem::transmute::<*mut c_void, Dispatch>(
                    self.symbol(c"meta_window_process_config"),
                )),
                pending: PendingDriver::Reference(
                    std::mem::transmute::<*mut c_void, Queue>(self.symbol(c"queue_reference")),
                    std::mem::transmute::<*mut c_void, Take>(self.symbol(c"take_reference")),
                ),
            }
        }
    }

    fn port(&self) -> Driver {
        // SAFETY: All symbols have the signatures declared by the Rust port.
        unsafe {
            Driver {
                dispatch: Dispatcher::Port(std::mem::transmute::<*mut c_void, NativeDispatch>(
                    self.symbol(c"gr8_process_window_config"),
                )),
                pending: PendingDriver::Port(PendingPort {
                    init: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Slot)>(
                        self.symbol(c"gr8_init_window_config_slot"),
                    ),
                    finalize: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Slot)>(
                        self.symbol(c"gr8_finalize_window_config_slot"),
                    ),
                    next: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Slot) -> u64>(
                        self.symbol(c"gr8_next_window_config_generation"),
                    ),
                    queue: std::mem::transmute::<
                        *mut c_void,
                        unsafe extern "C" fn(Slot, *mut c_void, c_uint, u64, c_int) -> c_int,
                    >(self.symbol(c"gr8_queue_window_config")),
                    take: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Slot) -> Taken>(
                        self.symbol(c"gr8_take_window_config"),
                    ),
                }),
            }
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: This is the owning, live handle; no symbol is in use.
        assert_eq!(unsafe { dlclose(self.0) }, 0);
    }
}

fn original_source() -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/window.c")])
        .output()
        .expect("run git show");
    assert!(output.status.success(), "missing pinned Mutter window.c");
    let source = String::from_utf8(output.stdout).expect("upstream source is UTF-8");
    let definition = |signature: &str| {
        let start = source.find(signature).expect(signature);
        let body = &source[start..];
        let end = body.find("\n}\n").expect("end of C definition");
        &body[..end + 2]
    };
    format!(
        "{ADAPTER_HEADER}\n{}\n{}\n#define meta_window_queue_config(w, c) EMIT(w, c, 1)\n{}\n{}\n#undef meta_window_queue_config\n{ADAPTER_BODY}",
        definition("static void\nmeta_window_queue_config ("),
        definition("\nMetaWindowConfig *\nmeta_window_take_pending_config ("),
        definition("\nvoid\nmeta_window_process_config ("),
        definition("static void\nupdate_edge_constraints ("),
    )
}

fn build_adapter(reference_only: bool) -> CString {
    let directory = Path::new("build/window-dispatch-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let code = directory.join("reference.c");
    let library = directory.join(if reference_only {
        "original-only.so"
    } else {
        "comparison.so"
    });
    fs::write(&code, original_source()).expect("write reference adapter");
    let pkg_config = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("run pkg-config");
    assert!(
        pkg_config.status.success(),
        "find GObject development files"
    );
    let gobject_flags = String::from_utf8(pkg_config.stdout).expect("pkg-config flags");
    let mut command = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    command.args([
        "-std=c17", "-Wall", "-Wextra", "-Werror", "-O2", "-shared", "-fPIC",
    ]);
    command.arg("-Wl,-z,defs").arg(&code);
    if !reference_only {
        command.arg("build/mutter/src/gr8-placement.o");
    }
    let status = command
        .args(gobject_flags.split_whitespace())
        .args(["-lm", "-o"])
        .arg(&library)
        .status()
        .expect("run native compiler");
    assert!(status.success(), "build window dispatch reference adapter");
    CString::new(library.as_os_str().as_encoded_bytes()).expect("library path")
}

fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let reference_only = match arguments.as_slice() {
        [] => false,
        [arg] if arg == "--reference-only" => true,
        _ => panic!("expected no argument or --reference-only"),
    };
    let library = Library::open(&build_adapter(reference_only));
    let reference = library.reference();
    let port = (!reference_only).then(|| library.port());
    let compare = |scenario: Scenario| {
        let expected = evaluate(reference, scenario);
        if let Some(port) = port {
            assert_eq!(evaluate(port, scenario), expected, "{scenario:?}");
        }
        expected
    };

    let all_conditions = HEADLESS
        | READY
        | TILE_CHANGED
        | MAXIMIZE_CHANGED
        | FLOATING
        | OVERRIDE_REDIRECT
        | POSITIONED;
    let mut truth_table_cases = 0;
    for conditions in 0..=all_conditions {
        for (current_fullscreen, outer_fullscreen) in
            [(0, 0), (0, 1), (1, 0), (1, 1), (1, 2), (2, 1)]
        {
            compare(Scenario {
                conditions,
                current_fullscreen,
                outer_fullscreen,
                ..Scenario::default()
            });
            truth_table_cases += 1;
        }
    }

    for (conditions, expected, placed, pending_request) in [
        (READY | FLOATING | POSITIONED, &[MOVE_RESIZE][..], 1, 0),
        (READY | FLOATING, &[RESIZE][..], 0, 0),
        (READY | FLOATING | OVERRIDE_REDIRECT, &[][..], 0, 0),
        (READY | HEADLESS | FLOATING, &[QUEUE][..], 0, 1),
        (FLOATING, &[QUEUE][..], 0, 1),
    ] {
        let trace = compare(Scenario {
            conditions,
            ..Scenario::default()
        });
        assert_eq!(trace.events, expected);
        assert_eq!(trace.placed, placed);
        assert_eq!(trace.pending_request, pending_request);
        if expected == [MOVE_RESIZE] || expected == [RESIZE] {
            assert_eq!(trace.rect, RECT);
        }
    }

    for (conditions, current, outer, nested, trigger, effect, expected, final_fullscreen) in [
        (
            TILE_CHANGED | MAXIMIZE_CHANGED,
            0,
            1,
            0,
            TILE,
            Effect::SetFullscreen(1),
            &[TILE][..],
            1,
        ),
        (
            MAXIMIZE_CHANGED,
            1,
            1,
            0,
            MAXIMIZE,
            Effect::SetFullscreen(0),
            &[MAXIMIZE, FULLSCREEN][..],
            1,
        ),
        (
            TILE_CHANGED,
            0,
            1,
            1,
            TILE,
            Effect::DispatchNested,
            &[TILE, ENTER_NESTED, FULLSCREEN, EXIT_NESTED][..],
            1,
        ),
    ] {
        let trace = compare(Scenario {
            conditions: READY | FLOATING | conditions,
            current_fullscreen: current,
            outer_fullscreen: outer,
            nested_fullscreen: nested,
            trigger,
            effect,
        });
        assert_eq!(trace.events, expected);
        assert_eq!(trace.fullscreen, final_fullscreen);
    }

    // A real nested dispatch advances the shared slot's generation. When
    // maximize resumes, it must preserve the newer request's fullscreen
    // state, while pinned Mutter still applies the older fullscreen change.
    let superseded = Scenario {
        conditions: READY | FLOATING | MAXIMIZE_CHANGED,
        nested_fullscreen: 1,
        trigger: MAXIMIZE,
        effect: Effect::DispatchNested,
        ..Scenario::default()
    };
    let original = evaluate(reference, superseded);
    assert_eq!(
        original.events,
        [MAXIMIZE, ENTER_NESTED, FULLSCREEN, EXIT_NESTED, FULLSCREEN],
    );
    assert_eq!(original.fullscreen, 0);
    if let Some(port) = port {
        let current = evaluate(port, superseded);
        assert_eq!(
            current.events,
            [MAXIMIZE, ENTER_NESTED, FULLSCREEN, EXIT_NESTED],
        );
        assert_eq!(current.fullscreen, 1);
        assert_eq!(current.pending_request, 0);
    }

    // The pinned implementation continued to fullscreen after a synchronous
    // lifecycle change. The port stops at teardown and holds the newest request
    // if monitor loss deferred work.
    for (effect, original, hardened, pending_request) in [
        (
            Effect::LoseOutputs,
            &[TILE, FULLSCREEN][..],
            &[TILE, QUEUE][..],
            1,
        ),
        (Effect::Unmanage, &[TILE, FULLSCREEN][..], &[TILE][..], 0),
        (
            Effect::LoseOutputsThenDispatchNested,
            &[TILE, ENTER_NESTED, QUEUE, EXIT_NESTED, FULLSCREEN][..],
            &[TILE, ENTER_NESTED, QUEUE, EXIT_NESTED][..],
            2,
        ),
    ] {
        let scenario = Scenario {
            conditions: READY | TILE_CHANGED,
            outer_fullscreen: 1,
            trigger: TILE,
            effect,
            ..Scenario::default()
        };
        assert_eq!(evaluate(reference, scenario).events, original);
        if let Some(port) = port {
            let trace = evaluate(port, scenario);
            assert_eq!(trace.events, hardened);
            assert_eq!(trace.pending_request, pending_request);
            assert_eq!(trace.fullscreen, 0);
        }
    }

    // Completing a restore just before the last output disappears must
    // leave the queue empty. Replaying a finished floating request after
    // the output returns could move the window to its old maximized rect.
    let restored = compare(Scenario {
        conditions: READY | MAXIMIZE_CHANGED | FLOATING | POSITIONED,
        trigger: MAXIMIZE,
        effect: Effect::LoseOutputs,
        ..Scenario::default()
    });
    assert_eq!(restored.events, [MAXIMIZE]);
    assert_eq!(restored.pending_request, 0);

    if let Some(port) = port {
        let scenario = Scenario {
            conditions: READY | TILE_CHANGED | FLOATING | POSITIONED,
            outer_fullscreen: 1,
            trigger: TILE,
            effect: Effect::LoseOutputs,
            ..Scenario::default()
        };
        let resumed = evaluate_through_recovery(port, scenario, Some(0));
        assert_eq!(resumed.events, [TILE, QUEUE, FULLSCREEN]);
        assert_eq!(resumed.fullscreen, 1);
        assert_eq!(resumed.pending_request, 0);

        let scenario = Scenario {
            conditions: READY | MAXIMIZE_CHANGED | FLOATING | POSITIONED,
            trigger: MAXIMIZE,
            ..scenario
        };
        let satisfied = evaluate_through_recovery(port, scenario, Some(1));
        assert_eq!(satisfied.events, [MAXIMIZE, QUEUE]);
        assert_eq!(satisfied.fullscreen, 1);
        assert_eq!(satisfied.pending_request, 0);
    }

    let expected_queue = queue_trace(reference);
    assert_eq!(expected_queue, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    if let Some(port) = port {
        assert_eq!(queue_trace(port), expected_queue);
        if let PendingDriver::Port(pending) = port.pending {
            generated_pending_lifecycles(pending);
        }
    }

    // SAFETY: Both symbols use four native unsigned integers for the
    // edge values. The reference adapter takes them as its final argument.
    let update_reference = unsafe {
        std::mem::transmute::<*mut c_void, unsafe extern "C" fn(c_uint, c_uint, c_int, *mut Edges)>(
            library.symbol(c"edges_reference"),
        )
    };
    let update_port = port.map(|_| {
        // SAFETY: The Rust owner takes the same four values as its first
        // argument. Its layout and alignment match this array.
        unsafe {
            std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*mut Edges, c_uint, c_uint, c_int),
            >(library.symbol(c"gr8_window_edge_constraints_update"))
        }
    });
    let mut edge_cases = 0;
    for tile in [0, 1, 2, 3, 4, c_uint::MAX] {
        for maximize in 0..8 {
            for matched in [0, 1, -1] {
                let mut expected = [c_uint::MAX; 4];
                let mut actual = expected;
                // SAFETY: Both functions write no more than four live edge
                // slots. Unknown tile modes may preserve individual entries.
                unsafe { update_reference(tile, maximize, matched, &mut expected) };
                match (tile, maximize, matched) {
                    (1, 0, 1) => assert_eq!(expected, [2, 1, 2, 2]),
                    (4, 1, 0) => assert_eq!(expected, [c_uint::MAX, 2, c_uint::MAX, 2]),
                    _ => {}
                }
                if let Some(update_port) = update_port {
                    // SAFETY: The initialized array holds the four native
                    // edge values, including sentinels for untouched edges.
                    unsafe { update_port(&mut actual, tile, maximize, matched) };
                    assert_eq!(
                        actual, expected,
                        "tile={tile} maximize={maximize} match={matched}"
                    );
                }
                edge_cases += 1;
            }
        }
    }
    let mode = if reference_only {
        "reference only"
    } else {
        "C/Rust parity"
    };
    println!(
        "Window dispatch {mode}: {truth_table_cases} truth-table inputs, 5 geometry/defer probes, 4 reentry/state probes, 4 lifecycle probes, 1 GObject queue probe, {edge_cases} edge-constraint inputs"
    );
    if port.is_some() {
        println!("Window dispatch: 2 fullscreen continuation recovery probes");
    }
}

// These declarations adapt the original functions to the Rust fixture. The
// queued-event observer forwards to the selected real pending-slot function.
const ADAPTER_HEADER: &str = r#"
#include <glib-object.h>
#include <stddef.h>
#include <string.h>
typedef GObject MetaWindowConfig;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct {
  MetaWindowConfig *pending_config;
  gboolean is_ready, pending_fullscreen_only;
} MetaWindowPrivate;
typedef struct {
  int fullscreen;
  unsigned id;
  gboolean tile_changed;
  unsigned maximize;
  gboolean floating, positioned;
  unsigned tile_mode;
  gboolean has_match;
} Config;
typedef struct _MetaWindow MetaWindow;
typedef MetaWindow MetaBackend;
typedef MetaWindow MetaMonitorManager;
struct _MetaWindow {
  MetaWindowPrivate priv;
  MetaWindowConfig *config;
  gboolean headless, override_redirect, placed, unmanaging;
  struct { unsigned top, right, bottom, left; } edge_constraints;
  void (*emit)(MetaWindow *, MetaWindowConfig *, unsigned, MtkRectangle);
  void *context;
};

enum MoveResize { META_MOVE_RESIZE_MOVE_ACTION = 1, META_MOVE_RESIZE_RESIZE_ACTION = 2,
                  META_MOVE_RESIZE_CONSTRAIN = 4 };
enum Tile { META_TILE_NONE, META_TILE_LEFT, META_TILE_RIGHT, META_TILE_MAXIMIZED };
enum Edge { META_EDGE_CONSTRAINT_NONE, META_EDGE_CONSTRAINT_WINDOW, META_EDGE_CONSTRAINT_MONITOR };
enum Maximize { META_MAXIMIZE_HORIZONTAL = 1, META_MAXIMIZE_VERTICAL = 2 };

#define fields(c) ((Config *)g_object_get_data(c, "fixture"))
#define meta_window_get_instance_private(w) (&(w)->priv)
#define backend_from_window(w) (w)
#define meta_backend_get_monitor_manager(b) (b)
#define meta_monitor_manager_is_headless(m) ((m)->headless)
#define meta_window_config_get_is_fullscreen(c) (fields(c)->fullscreen)
#define meta_window_config_get_maximize_flags(c) (fields(c)->maximize)
#define meta_window_config_is_floating(c) (fields(c)->floating)
#define meta_window_config_has_position(c) (fields(c)->positioned)
#define meta_window_config_get_tile_mode(c) (fields(c)->tile_mode)
#define meta_window_config_get_tile_match(c) (fields(c)->has_match)
#define meta_window_config_is_maximized_vertically(c) (fields(c)->maximize & META_MAXIMIZE_VERTICAL)
#define meta_window_config_is_maximized_horizontally(c) (fields(c)->maximize & META_MAXIMIZE_HORIZONTAL)
#define meta_window_config_get_rect(c) ((MtkRectangle){ -72, 54, 630, 400 })
#define tile_config_changed(w, c) (fields(c)->tile_changed)
#define EMIT(w, c, e) ((w)->emit(w, c, e, (MtkRectangle){ 0 }))
#define apply_tile_config(w, c) EMIT(w, c, 2)
#define apply_maximize_config(w, c) EMIT(w, c, 3)
#define apply_fullscreen_config(w, c) EMIT(w, c, 4)
static void meta_window_move_resize(MetaWindow *window, unsigned flags, MtkRectangle rect) {
  g_assert_cmpuint(flags & ~META_MOVE_RESIZE_MOVE_ACTION, ==,
                  META_MOVE_RESIZE_RESIZE_ACTION | META_MOVE_RESIZE_CONSTRAIN);
  window->emit(window, NULL, flags & META_MOVE_RESIZE_MOVE_ACTION ? 5 : 6, rect);
}
"#;

const ADAPTER_BODY: &str = r#"
_Static_assert(offsetof(MetaWindow, priv.pending_config) == 0, "queue slot position");

void queue_reference(MetaWindowConfig **slot, MetaWindowConfig *config) {
  meta_window_queue_config((MetaWindow *)slot, config);
}

MetaWindowConfig *take_reference(MetaWindowConfig **slot) {
  return meta_window_take_pending_config((MetaWindow *)slot);
}

void edges_reference(unsigned tile, unsigned maximize, gboolean matched, unsigned (*edges)[4]) {
  Config config = { .tile_mode = tile, .maximize = maximize, .has_match = matched };
  MetaWindow window = { .config = g_object_new(G_TYPE_OBJECT, NULL) };
  g_object_set_data(window.config, "fixture", &config);
  memcpy(&window.edge_constraints, edges, sizeof(*edges));
  update_edge_constraints(&window);
  memcpy(edges, &window.edge_constraints, sizeof(*edges));
  g_object_unref(window.config);
}
"#;
