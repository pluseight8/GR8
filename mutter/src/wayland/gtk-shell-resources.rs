// SPDX-License-Identifier: GPL-2.0-or-later
// GTK shell resource ownership. See meta-wayland-gtk-shell.c for upstream notices.

use core::cell::{Cell, RefCell};
use core::ffi::{c_int, c_void};

type Resource = *mut c_void;
type SendCapabilities = unsafe extern "C" fn(Resource, u32);
const GLOBAL_APP_MENU: u32 = 1;

#[derive(Clone, Copy)]
struct Binding {
    resource: Resource,
    generation: u64,
}

#[derive(Default)]
struct GtkShellResources {
    bindings: RefCell<Vec<Binding>>,
    generation: Cell<u64>,
    capabilities: Cell<u32>,
}

fn capabilities(show_fallback_app_menu: c_int) -> u32 {
    if show_fallback_app_menu == 0 {
        GLOBAL_APP_MENU
    } else {
        0
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_gtk_shell_resources_new() -> *mut GtkShellResources {
    Box::into_raw(Box::new(GtkShellResources::default()))
}

/// # Safety
/// Called once with the owning pointer after libwayland has retired all clients.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_gtk_shell_resources_free(state: *mut GtkShellResources) {
    // SAFETY: The native owner is returning the Box after all resource callbacks.
    unsafe { drop(Box::from_raw(state)) };
}

/// # Safety
/// The native constructor supplies the live controller before registering prefs.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_gtk_shell_resources_initialize(
    state: *const GtkShellResources,
    show_fallback_app_menu: c_int,
) {
    // SAFETY: Only the current mask is changed during construction.
    unsafe {
        (*state)
            .capabilities
            .set(capabilities(show_fallback_app_menu))
    };
}

/// # Safety
/// The caller pins the shell and installs the resource implementation before
/// registration. The native send function borrows a currently bound resource.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_gtk_shell_resources_bind(
    state: *const GtkShellResources,
    resource: Resource,
    send: SendCapabilities,
) {
    // SAFETY: The shell owns the controller until after the synchronous send.
    let state = unsafe { &*state };
    let generation = state.generation.get().wrapping_add(1);
    state.generation.set(generation);
    state.bindings.borrow_mut().push(Binding {
        resource,
        generation,
    });
    // SAFETY: The registration is visible and no borrow survives the send.
    unsafe { send(resource, state.capabilities.get()) };
}

/// # Safety
/// The Wayland resource destructor supplies the live shell and binding identity
/// on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_gtk_shell_resources_unbind(
    state: *const GtkShellResources,
    resource: Resource,
) {
    // SAFETY: The native shell retains the controller through the destructor.
    let mut bindings = unsafe { (*state).bindings.borrow_mut() };
    if let Some(position) = bindings
        .iter()
        .rposition(|entry| entry.resource == resource)
    {
        bindings.remove(position);
    }
}

/// # Safety
/// The native preference listener pins the shell across publication. The send
/// function may retire a binding synchronously.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_gtk_shell_resources_update(
    state: *const GtkShellResources,
    show_fallback_app_menu: c_int,
    send: SendCapabilities,
) {
    // SAFETY: No foreign callback can free the retained shell controller.
    let state = unsafe { &*state };
    let next = capabilities(show_fallback_app_menu);
    if state.capabilities.replace(next) == next {
        return;
    }

    // Take a snapshot before sending. A reentrant bind sends its own initial
    // capabilities, and a replaced binding must not inherit the original send.
    let bindings = state.bindings.borrow().clone();
    for binding in bindings.into_iter().rev() {
        let still_bound = state
            .bindings
            .borrow()
            .iter()
            .any(|entry| entry.generation == binding.generation);
        if still_bound {
            // SAFETY: The binding survived and the list borrow ended before send.
            unsafe { send(binding.resource, state.capabilities.get()) };
        }
    }
}
