// SPDX-License-Identifier: GPL-2.0-or-later
// Window presentation from Mutter 51.1. Upstream notices remain in window.c.

use core::cell::Cell;
use core::ffi::{c_int, c_uint, c_void};
use core::mem::{align_of, size_of};

type Query = unsafe extern "C" fn(*mut c_void) -> c_int;
type Apply = unsafe extern "C" fn(*mut c_void, c_int, c_int);

#[repr(C)]
enum VisibilityQuery {
    DesktopState,
    NotifyShowDesktop,
    AncestorMinimized,
    WaylandBuffer,
    X11Frame,
}

type ObserveVisibility = unsafe extern "C" fn(*mut c_void, VisibilityQuery) -> c_uint;

const SHOWING_DESKTOP: c_uint = 1 << 0;
const DESKTOP_ROLE: c_uint = 1 << 1;
const WAYLAND: c_int = 0;
const X11: c_int = 1;

/// # Safety
/// The native caller keeps the window live for the synchronous observations.
/// The diagnostic may dispatch callbacks. No window observation follows it.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_showing_on_workspace(
    window: *mut c_void,
    minimized: c_int,
    inhibited: c_int,
    observe: ObserveVisibility,
) -> c_int {
    // SAFETY: Each request receives the live native window and holds no Rust
    // references to its mutable fields.
    let observe = |query| unsafe { observe(window, query) };
    let desktop = observe(VisibilityQuery::DesktopState);
    if minimized != 0 || inhibited != 0 {
        return 0;
    }
    if desktop & SHOWING_DESKTOP != 0 && desktop & DESKTOP_ROLE == 0 {
        observe(VisibilityQuery::NotifyShowDesktop);
        return 0;
    }
    c_int::from(observe(VisibilityQuery::AncestorMinimized) == 0)
}

/// # Safety
/// The native caller keeps the window live and provides a synchronous
/// observation of its protocol-specific readiness.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_can_show(
    window: *mut c_void,
    postponed: c_int,
    protocol: c_int,
    decorated: c_int,
    observe: ObserveVisibility,
) -> c_int {
    if postponed != 0 {
        return 0;
    }
    let query = match protocol {
        WAYLAND => VisibilityQuery::WaylandBuffer,
        X11 if decorated != 0 => VisibilityQuery::X11Frame,
        _ => return 1,
    };
    // SAFETY: The native adapter queries only the selected protocol object.
    c_int::from(unsafe { observe(window, query) != 0 })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Show,
    Hide,
    Destroy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
enum Effect {
    Create = 0,
    Unminimize = 1,
    Destroy = 2,
    Minimize = 3,
    None = 4,
}

impl Effect {
    fn from_c(value: c_int) -> Self {
        match value {
            0 => Self::Create,
            1 => Self::Unminimize,
            2 => Self::Destroy,
            3 => Self::Minimize,
            _ => Self::None,
        }
    }

    fn for_action(self, action: Action) -> Self {
        match (action, self) {
            (Action::Show, Self::Create | Self::Unminimize)
            | (Action::Hide, Self::Destroy | Self::Minimize) => self,
            (Action::Destroy, _) => Self::Destroy,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy)]
struct State {
    pending_epoch: u64,
    visibility_epoch: u64,
    pending: Effect,
    registered: bool,
    visible: bool,
}

struct Presentation(Cell<State>);

const _: () = {
    assert!(size_of::<Presentation>() <= size_of::<[u64; 3]>());
    assert!(align_of::<Presentation>() <= align_of::<[u64; 3]>());
};

impl Presentation {
    fn new() -> Self {
        Self(Cell::new(State {
            pending_epoch: 0,
            visibility_epoch: 0,
            pending: Effect::None,
            registered: false,
            visible: false,
        }))
    }

    fn set_pending(&self, pending: Effect) {
        let current = self.0.get();
        self.0.set(State {
            pending,
            pending_epoch: current.pending_epoch.wrapping_add(1),
            ..current
        });
    }

    fn begin(&self, action: Action) -> Option<State> {
        let current = self.0.get();
        let visible = action == Action::Show;
        if current.visible == visible {
            return None;
        }

        let published = State {
            visible,
            visibility_epoch: current.visibility_epoch.wrapping_add(1),
            ..current
        };
        self.0.set(published);
        Some(published)
    }

    fn finish(&self, published: State) {
        let current = self.0.get();
        if current.visibility_epoch == published.visibility_epoch
            && current.pending_epoch == published.pending_epoch
        {
            self.set_pending(Effect::None);
        }
    }

    fn set_registered(&self, registered: bool) {
        self.0.set(State {
            registered,
            ..self.0.get()
        });
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_presentation_init(state: *mut Presentation) {
    // SAFETY: The caller owns the uninitialized destination.
    unsafe { state.write(Presentation::new()) };
}

/// SAFETY: A live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_presentation_visible(state: *const Presentation) -> c_int {
    // SAFETY: This synchronous read invokes no callbacks.
    c_int::from(unsafe { &*state }.0.get().visible)
}

/// SAFETY: A live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_presentation_registered(state: *const Presentation) -> c_int {
    // SAFETY: This synchronous read invokes no callbacks.
    c_int::from(unsafe { &*state }.0.get().registered)
}

/// SAFETY: A live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_presentation_set_registered(
    state: *const Presentation,
    registered: c_int,
) {
    // SAFETY: This synchronous mutation invokes no callbacks.
    unsafe { &*state }.set_registered(registered != 0);
}

/// SAFETY: A live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_presentation_pending(state: *const Presentation) -> c_int {
    // SAFETY: This synchronous read invokes no callbacks.
    unsafe { &*state }.0.get().pending as c_int
}

/// SAFETY: A live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_presentation_set_pending(
    state: *const Presentation,
    effect: c_int,
) {
    // SAFETY: This synchronous mutation invokes no callbacks.
    unsafe { &*state }.set_pending(Effect::from_c(effect));
}

#[repr(C)]
enum ConstructionEffect {
    IsStackable,
    Facts,
    AddStack,
    OverrideLayer,
    PublishProtocolState,
    AddCompositor,
    ThawStack,
    QueueStackSync,
    LeaveShowDesktop,
    QueueVisibility,
    Unminimize,
    Finish,
}

const OVERRIDE_REDIRECT: c_uint = 1 << 0;
const OPENING_DISPLAY: c_uint = 1 << 1;
const INITIALLY_ICONIC: c_uint = 1 << 2;

/// # Safety
/// The synchronous native adapter holds the window and display through the
/// constructor. State is the initialized inline presentation owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_finish_construction(
    state: *const Presentation,
    context: *mut c_void,
    apply: unsafe extern "C" fn(*mut c_void, ConstructionEffect) -> c_uint,
) {
    use ConstructionEffect::*;
    // SAFETY: The caller owns a valid adapter for all effects. No Rust
    // reference to the presentation owner is held across an effect.
    let apply = |effect| unsafe { apply(context, effect) };

    // Stack position is required before move/resize and actor registration.
    if apply(IsStackable) != 0 {
        apply(AddStack);
    } else if apply(Facts) & OVERRIDE_REDIRECT != 0 {
        apply(OverrideLayer);
    }
    if apply(Facts) & OVERRIDE_REDIRECT == 0 {
        apply(PublishProtocolState);
    }
    apply(AddCompositor);
    // SAFETY: Registration is published after the native actor is added.
    unsafe { &*state }.set_registered(true);

    // The setup phase owns a stack freeze. Flush it before the visibility
    // queue can expose either the window or any already-managed transients.
    apply(ThawStack);
    apply(QueueStackSync);
    apply(LeaveShowDesktop);
    apply(QueueVisibility);
    // Keep an explicitly iconic window and preserve the previous window
    // manager's hidden state while opening a display.
    if apply(Facts) & (OVERRIDE_REDIRECT | OPENING_DISPLAY | INITIALLY_ICONIC) == 0 {
        apply(Unminimize);
    }
    apply(Finish);
}

/// # Safety
/// The native caller retains the display and window through signal delivery.
/// The first callback returns the live demands-attention state after emission.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_publish_creation(
    context: *mut c_void,
    emit_created: unsafe extern "C" fn(*mut c_void) -> c_int,
    emit_attention: unsafe extern "C" fn(*mut c_void),
) {
    // SAFETY: Both synchronous effects receive the same held native context.
    unsafe {
        if emit_created(context) != 0 {
            emit_attention(context);
        }
    }
}

/// SAFETY: The native caller retains the window and initialized state
/// through deferred reference release. The queries and effect run
/// synchronously on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_presentation_publish(
    state: *const Presentation,
    window: *mut c_void,
    action: c_uint,
    has_buffer: Query,
    tied_to_drag: Query,
    apply: Apply,
) {
    let action = match action {
        0 => Action::Show,
        1 => Action::Hide,
        2 => Action::Destroy,
        _ => return,
    };
    // SAFETY: The owner stays valid. The buffer is queried only for a live
    // window that needs to be shown, without keeping any state borrow.
    let skip =
        unsafe { action == Action::Show && ((&*state).0.get().visible || has_buffer(window) == 0) };
    if skip {
        return;
    }
    // SAFETY: Store visibility before the native drag query or actor effect.
    let Some(published) = (unsafe { &*state }).begin(action) else {
        return;
    };
    // SAFETY: The live native drag query takes no Rust state borrow. Tear-down
    // always uses its destroy effect and does not consult the drag.
    let effect = if action != Action::Destroy && unsafe { tied_to_drag(window) != 0 } {
        Effect::None
    } else {
        published.pending.for_action(action)
    };
    // SAFETY: A reentrant native query can replace the selected visibility.
    if unsafe { &*state }.0.get().visibility_epoch != published.visibility_epoch {
        return;
    }
    // SAFETY: The adapter applies this effect while holding its live
    // compositor and actor. The state itself is not borrowed across it.
    unsafe { apply(window, c_int::from(published.visible), effect as c_int) };
    if action != Action::Destroy {
        // SAFETY: The window remains pinned through the conditional completion.
        unsafe { &*state }.finish(published);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_only_the_current_publication_and_pending_effect() {
        let owner = Presentation::new();
        owner.set_pending(Effect::Create);
        let show = owner.begin(Action::Show).unwrap();
        owner.set_pending(Effect::Minimize);
        owner.finish(show);
        assert_eq!(owner.0.get().pending, Effect::Minimize);
        let hide = owner.begin(Action::Hide).unwrap();
        let destroy = owner.begin(Action::Destroy);
        assert!(destroy.is_none());
        owner.finish(hide);
        assert_eq!(owner.0.get().pending, Effect::None);
    }

    #[test]
    fn destroy_invalidates_show_completion_without_replacing_its_effect() {
        let owner = Presentation::new();
        owner.set_pending(Effect::Create);
        let show = owner.begin(Action::Show).unwrap();
        owner.begin(Action::Destroy).unwrap();
        owner.finish(show);
        assert!(!owner.0.get().visible);
        assert_eq!(owner.0.get().pending, Effect::Create);
    }
}
