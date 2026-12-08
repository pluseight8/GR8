// SPDX-License-Identifier: GPL-2.0-or-later
// Wayland activation token ownership from Mutter 51.1.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;
use std::rc::{Rc, Weak};

type Object = *mut c_void;
type Effect = unsafe extern "C" fn(Object);

struct Token {
    native: Object,
    registry: Weak<Registry>,
    retire: Effect,
    destroy: Effect,
}

impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: The final reference transfers this native token for destruction.
        unsafe { (self.destroy)(self.native) };
    }
}

struct Registration(Rc<Token>);

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: The removed registration retains the token through retirement.
        unsafe { (self.0.retire)(self.0.native) };
    }
}

struct Registry {
    tokens: RefCell<HashMap<CString, Registration>>,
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
    retire: Effect,
    destroy: Effect,
) -> *mut Token {
    // SAFETY: The caller owns the registry handle during resource creation.
    let registry = unsafe { retain(registry) };
    Rc::into_raw(Rc::new(Token {
        native,
        registry: Rc::downgrade(&registry),
        retire,
        destroy,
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
/// The caller pins the token and its NUL-terminated key until registration returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_register(
    token: *const Token,
    key: *const c_char,
) {
    // SAFETY: Retain the token independently of the issuing Wayland resource.
    let token = unsafe { retain(token) };
    let Some(registry) = token.registry.upgrade() else {
        return;
    };
    if registry.retired.get() {
        return;
    }
    // SAFETY: The committed token owns the immutable key during this copy.
    let key = CString::from(unsafe { CStr::from_ptr(key) });
    let prior = registry
        .tokens
        .borrow_mut()
        .insert(key, Registration(token));
    drop(prior);
}

/// # Safety
/// A sequence signal supplies the live token, its immutable key and sequence.
/// The adapter may synchronously retire the registration or native registry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_complete(
    token: *const Token,
    key: *const c_char,
    sequence: Object,
    remove_startup: Effect,
) {
    // SAFETY: Pin the token across startup removal and its GObject notifications.
    let token = unsafe { retain(token) };
    let Some(registry) = token.registry.upgrade() else {
        return;
    };
    // SAFETY: The pinned token keeps its immutable key live across removal.
    let key = unsafe { CStr::from_ptr(key) };
    if registry.matches(key, &token) {
        // SAFETY: GObject keeps the signaling sequence alive for this callback.
        unsafe { remove_startup(sequence) };
        registry.remove(key, &token);
    }
}

/// # Safety
/// The active startup sequence signal supplies the live token and immutable key.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_token_expire(token: *const Token, key: *const c_char) {
    // SAFETY: Keep the resource and registry's native token live during retirement.
    let token = unsafe { retain(token) };
    if let Some(registry) = token.registry.upgrade() {
        // SAFETY: The pinned token owns this immutable key through removal.
        registry.remove(unsafe { CStr::from_ptr(key) }, &token);
    }
}
