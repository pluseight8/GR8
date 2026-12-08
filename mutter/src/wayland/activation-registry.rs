// SPDX-License-Identifier: GPL-2.0-or-later
// Wayland activation token ownership from Mutter 51.1.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_ulong, c_void};
use std::ptr;
use std::rc::{Rc, Weak};

type Object = *mut c_void;
type Effect = unsafe extern "C" fn(Object);
type Retire = unsafe extern "C" fn(Sequence);
type Destroy = unsafe extern "C" fn(Object, c_int);

#[repr(C)]
struct Sequence {
    object: Object,
    complete_id: c_ulong,
    timeout_id: c_ulong,
}

#[repr(C)]
struct Commit {
    key: *const c_char,
    app_id: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Authorization {
    seat: Object,
    surface: Object,
    serial: u32,
}

struct Token {
    native: Object,
    registry: Weak<Registry>,
    retire: Retire,
    destroy: Destroy,
    key: OnceCell<Rc<CStr>>,
    app_id: RefCell<Option<CString>>,
    sequence: RefCell<Option<Sequence>>,
    authorization: Cell<Authorization>,
    surface_resource: Cell<Object>,
}

impl Token {
    fn retire_sequence(&self) {
        let sequence = self.sequence.take();
        if let Some(sequence) = sequence {
            // SAFETY: Detach the owning sequence and both handlers before native effects.
            unsafe { (self.retire)(sequence) };
        }
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        let observing_surface = c_int::from(!self.surface_resource.get().is_null());
        // SAFETY: The last reference detaches the native listener before any
        // remaining sequence's release can run GObject observers.
        unsafe { (self.destroy)(self.native, observing_surface) };
        self.retire_sequence();
    }
}

struct Registration(Rc<Token>);

impl Drop for Registration {
    fn drop(&mut self) {
        self.0.retire_sequence();
    }
}

struct Registry {
    tokens: RefCell<HashMap<Rc<CStr>, Registration>>,
    retired: Cell<bool>,
}

impl Registry {
    fn matches(&self, key: &CStr, token: &Rc<Token>) -> bool {
        self.tokens
            .borrow()
            .get(key)
            .is_some_and(|entry| Rc::ptr_eq(&entry.0, token))
    }

    fn remove(&self, key: &CStr, token: &Rc<Token>) {
        if self.matches(key, token) {
            let entry = self.tokens.borrow_mut().remove(key);
            drop(entry);
        }
    }
}

// SAFETY: A native handle keeps one live Rc on the compositor thread.
unsafe fn retain<T>(handle: *const T) -> Rc<T> {
    // SAFETY: Turn the extra reference into an owned scope without taking
    // the reference represented by the native handle.
    unsafe {
        Rc::increment_strong_count(handle);
        Rc::from_raw(handle)
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_wayland_activation_tokens_new() -> *mut Registry {
    Rc::into_raw(Rc::new(Registry {
        tokens: RefCell::new(HashMap::new()),
        retired: Cell::new(false),
    }))
    .cast_mut()
}

/// # Safety
/// The native finalizer consumes its registry handle once on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_tokens_free(registry: *const Registry) {
    // SAFETY: Reclaim the handle transferred to the native activation object.
    let registry = unsafe { Rc::from_raw(registry) };
    registry.retired.set(true);
    let entries = registry.tokens.take();
    drop(entries);
}

/// # Safety
/// A non-null registry and NUL-terminated key are live through the query.
/// The result is borrowed until registration changes.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_tokens_lookup(
    registry: *const Registry,
    key: *const c_char,
) -> Object {
    // SAFETY: The native owner may have detached the registry during retirement.
    let Some(registry) = (unsafe { registry.as_ref() }) else {
        return ptr::null_mut();
    };
    // SAFETY: The caller keeps the immutable key live through this lookup.
    let key = unsafe { CStr::from_ptr(key) };
    registry
        .tokens
        .borrow()
        .get(key)
        .map_or(ptr::null_mut(), |entry| entry.0.native)
}

/// # Safety
/// A live registry creates one resource-owned handle. Native ownership of the
/// token transfers to that handle, and the callbacks remain valid until release.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_new(
    registry: *const Registry,
    native: Object,
    retire: Retire,
    destroy: Destroy,
) -> *mut Token {
    // SAFETY: The caller owns the registry handle during resource creation.
    let registry = unsafe { retain(registry) };
    Rc::into_raw(Rc::new(Token {
        native,
        registry: Rc::downgrade(&registry),
        retire,
        destroy,
        key: OnceCell::new(),
        app_id: RefCell::new(None),
        sequence: RefCell::new(None),
        authorization: Cell::new(Authorization {
            seat: ptr::null_mut(),
            surface: ptr::null_mut(),
            serial: 0,
        }),
        surface_resource: Cell::new(ptr::null_mut()),
    }))
    .cast_mut()
}

/// # Safety
/// The native handle is live and used only on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_ref(token: *mut Token) -> *mut Token {
    // SAFETY: The extra reference becomes the caller's scoped handle.
    unsafe { Rc::increment_strong_count(token) };
    token
}

/// # Safety
/// Consume one handle held by the native resource or a scoped caller.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_unref(token: *const Token) {
    // SAFETY: The caller relinquishes this handle exactly once.
    drop(unsafe { Rc::from_raw(token) });
}

/// # Safety
/// A live compositor-thread handle provides its current commit state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_is_committed(token: *const Token) -> c_int {
    // SAFETY: Read the immutable commit slot from the live owner.
    c_int::from(unsafe { (&*token).key.get().is_some() })
}

/// # Safety
/// The live token and any non-null NUL-terminated app ID are readable.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_set_app_id(
    token: *const Token,
    app_id: *const c_char,
) {
    // SAFETY: Non-null protocol text is readable through the callback-free copy.
    let app_id = (!app_id.is_null()).then(|| unsafe { CStr::from_ptr(app_id) });
    // SAFETY: The token remains live on the compositor thread.
    let mut stored = unsafe { (&*token).app_id.borrow_mut() };
    if stored.as_deref() != app_id {
        *stored = app_id.map(CString::from);
    }
}

/// # Safety
/// The live handle owns the token through the synchronous commit. A non-null
/// returned key stays live, and the borrowed app ID is read before native effects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_commit(
    token: *const Token,
    key: *const c_char,
) -> Commit {
    // SAFETY: Both the owner and the readable key are live through commit.
    let token = unsafe { &*token };
    if token.key.get().is_some() {
        return Commit {
            key: ptr::null(),
            app_id: ptr::null(),
        };
    }
    // SAFETY: The caller supplies NUL-terminated protocol bytes.
    let key = unsafe { CStr::from_ptr(key) };
    let key = Rc::from(CString::from(key).into_boxed_c_str());
    let key = token.key.get_or_init(|| key);
    Commit {
        key: key.as_ptr(),
        app_id: token
            .app_id
            .borrow()
            .as_ref()
            .map_or(ptr::null(), |value| value.as_ptr()),
    }
}

/// # Safety
/// The committed token takes the native sequence reference and its two live
/// handler registrations before startup notification publication.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_set_sequence(
    token: *const Token,
    sequence: Sequence,
) {
    // SAFETY: The new owner is live and receives the sequence only once.
    let mut slot = unsafe { (&*token).sequence.borrow_mut() };
    assert!(slot.is_none());
    *slot = Some(sequence);
}

/// # Safety
/// The live token supplies a sequence borrowed until registration retirement.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_get_sequence(token: *const Token) -> Object {
    // SAFETY: This synchronous getter holds no borrow across native effects.
    unsafe { &*token }
        .sequence
        .borrow()
        .as_ref()
        .map_or(ptr::null_mut(), |sequence| sequence.object)
}

/// # Safety
/// The compositor owns the borrowed seat until its activation owner closes.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_set_serial(
    token: *const Token,
    seat: Object,
    serial: u32,
) {
    // SAFETY: Copy the input tuple through a live token on its owning thread.
    let token = unsafe { &*token };
    let authorization = &token.authorization;
    authorization.set(Authorization {
        seat,
        serial,
        ..authorization.get()
    });
}

/// # Safety
/// The live token observes the native surface through its resource listener.
/// A return of true requires the C bridge to unlink the old listener first.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_set_surface(
    token: *const Token,
    resource: Object,
    surface: Object,
) -> c_int {
    // SAFETY: Native link changes immediately follow this callback-free update.
    let token = unsafe { &*token };
    token.authorization.set(Authorization {
        surface,
        ..token.authorization.get()
    });
    c_int::from(!token.surface_resource.replace(resource).is_null())
}

/// # Safety
/// The native listener supplies its live token and the resource being destroyed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_clear_surface(
    token: *const Token,
    resource: Object,
) -> c_int {
    // SAFETY: This callback consults and clears only its active observation.
    let token = unsafe { &*token };
    if token.surface_resource.get() != resource {
        return 0;
    }
    token.surface_resource.set(ptr::null_mut());
    token.authorization.set(Authorization {
        surface: ptr::null_mut(),
        ..token.authorization.get()
    });
    1
}

/// # Safety
/// The live token supplies a copied tuple for a non-emitting native serial check.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_authorization(
    token: *const Token,
) -> Authorization {
    // SAFETY: No state borrow crosses native authorization.
    unsafe { (*token).authorization.get() }
}

/// # Safety
/// The native caller pins the committed token until registration returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_register(token: *const Token) {
    // SAFETY: Retain the token independently of the issuing Wayland resource.
    let token = unsafe { retain(token) };
    let Some(registry) = token.registry.upgrade() else {
        return;
    };
    if registry.retired.get() {
        return;
    }
    let Some(key) = token.key.get().cloned() else {
        return;
    };
    let prior = registry
        .tokens
        .borrow_mut()
        .insert(key, Registration(token));
    drop(prior);
}

/// # Safety
/// A sequence signal supplies the live token and sequence.
/// The adapter may synchronously retire the registration or native registry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_complete(
    token: *const Token,
    sequence: Object,
    remove_startup: Effect,
) {
    // SAFETY: Pin the token across startup removal and its GObject notifications.
    let token = unsafe { retain(token) };
    let Some(registry) = token.registry.upgrade() else {
        return;
    };
    let Some(key) = token.key.get() else {
        return;
    };
    if registry.matches(key, &token) {
        // SAFETY: GObject keeps the signaling sequence alive for this callback.
        unsafe { remove_startup(sequence) };
        registry.remove(key, &token);
    }
}

/// # Safety
/// The active startup sequence signal supplies the live token.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_expire(token: *const Token) {
    // SAFETY: Keep the resource and registry's native token live during retirement.
    let token = unsafe { retain(token) };
    if let (Some(registry), Some(key)) = (token.registry.upgrade(), token.key.get()) {
        registry.remove(key, &token);
    }
}
