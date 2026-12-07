// SPDX-License-Identifier: GPL-2.0-or-later
// Port of default focus candidate selection from Mutter 51.1 workspace.c.
// The original copyright and license notices are retained in workspace.c.

use crate::geometry::Rectangle;
use core::ffi::{c_int, c_uint, c_void};

#[path = "display-autoraise.rs"]
mod display_autoraise;

#[repr(C)]
struct ListNode {
    data: *mut c_void,
    next: *const ListNode,
    previous: *const ListNode,
}

#[derive(PartialEq, Eq)]
enum CandidatePriority {
    Invalid,
    Primary,
    Fallback,
}

impl From<c_int> for CandidatePriority {
    fn from(priority: c_int) -> Self {
        match priority {
            1 => Self::Primary,
            2 => Self::Fallback,
            _ => Self::Invalid,
        }
    }
}

fn select_candidate<T>(candidates: impl IntoIterator<Item = (T, c_int)>) -> Option<T> {
    let mut fallback = None;
    for (candidate, priority) in candidates {
        match CandidatePriority::from(priority) {
            CandidatePriority::Primary => return Some(candidate),
            CandidatePriority::Fallback if fallback.is_none() => fallback = Some(candidate),
            _ => {}
        }
    }
    fallback
}

/// # Safety
///
/// The caller must keep the list and its candidates alive until the iterator
/// is dropped. Classification must preserve the list.
unsafe fn candidates(
    mut entry: *const ListNode,
    mut classify: impl FnMut(*mut c_void) -> c_int,
) -> impl Iterator<Item = (*mut c_void, c_int)> {
    core::iter::from_fn(move || {
        if entry.is_null() {
            return None;
        }
        // SAFETY: C provides a live GLib list. Read both fields before calling
        // the classifier. Keep no Rust references across the callback.
        let (candidate, next) = unsafe { ((*entry).data, (*entry).next) };
        entry = next;
        Some((candidate, classify(candidate)))
    })
}

/// # Safety
///
/// The caller owns an acyclic, readable GList of live candidates and supplies
/// a synchronous classification callback. The callback and any functions it
/// invokes must preserve the list, candidates and context through this call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_choose_focus(
    entry: *const ListNode,
    classify: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    context: *mut c_void,
) -> *mut c_void {
    // SAFETY: C owns the list and live window candidates. The synchronous
    // classifier reads those windows and the call-local context.
    let entries = unsafe { candidates(entry, |candidate| classify(candidate, context)) };
    select_candidate(entries).unwrap_or(core::ptr::null_mut())
}

/// # Safety
///
/// The list, windows and context satisfy the same requirements as
/// `gr8_choose_focus`. Classification can write a frame to the temporary
/// output during the call, but cannot retain that pointer.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_choose_focus_at_point(
    entry: *const ListNode,
    classify: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Rectangle) -> c_int,
    context: *mut c_void,
    x: c_int,
    y: c_int,
) -> *mut c_void {
    // SAFETY: C keeps the copied stack list, the candidate windows and the
    // context live while the classifier reads them.
    let entries = unsafe {
        candidates(entry, |candidate| {
            let mut frame = Rectangle::default();
            let priority = classify(candidate, context, &mut frame);
            if frame.contains_point(x as f32, y as f32) {
                priority
            } else {
                0
            }
        })
    };
    select_candidate(entries).unwrap_or(core::ptr::null_mut())
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusSource {
    Pointer,
    Ancestor,
    Mru,
}

#[repr(C)]
#[derive(Clone, Copy)]
enum FocusEffect {
    DeferPointer,
    Rejected,
    Raise,
    QueueAutoraise,
    ClearPointer,
    ClearMru,
}

#[derive(PartialEq, Eq)]
enum FocusMode {
    Click,
    Sloppy,
    Mouse,
}

impl From<c_int> for FocusMode {
    fn from(mode: c_int) -> Self {
        match mode {
            0 => Self::Click,
            2 => Self::Mouse,
            _ => Self::Sloppy,
        }
    }
}

#[repr(C)]
struct FocusPreferences {
    mode: c_int,
    mouse_mode: c_int,
    raise_on_click: c_int,
    auto_raise: c_int,
    is_autoraise_target: c_int,
}

impl FocusPreferences {
    fn focus_mode(&self) -> FocusMode {
        self.mode.into()
    }
}

#[repr(C)]
struct FocusObservation {
    invalidated: c_int,
    candidate_unavailable: c_int,
    is_async: c_int,
    still_avoided: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WorkspaceFocusOps {
    preferences: unsafe extern "C" fn(*mut c_void) -> FocusPreferences,
    select: unsafe extern "C" fn(*mut c_void, FocusSource) -> c_int,
    focus: unsafe extern "C" fn(*mut c_void, FocusSource) -> FocusObservation,
    effect: unsafe extern "C" fn(*mut c_void, FocusEffect),
}

/// # Safety
///
/// The immutable callback table and its call-local context must remain live
/// through this invocation, including nested focus requests. The callbacks
/// own the temporary GObject references and validate current object state
/// after focus effects. Rust retains no window or workspace references.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_focus_workspace_default(
    ops: *const WorkspaceFocusOps,
    context: *mut c_void,
    workspace_has_focus: c_int,
    timestamp: c_uint,
) {
    // SAFETY: C provides a live immutable table and owns the callback context.
    unsafe {
        let ops = ops.read();
        if workspace_has_focus == 0 {
            let preferences = (ops.preferences)(context);
            if preferences.focus_mode() != FocusMode::Click && preferences.mouse_mode != 0 {
                if CandidatePriority::from((ops.select)(context, FocusSource::Pointer))
                    == CandidatePriority::Primary
                {
                    let unavailable = if timestamp == 0 {
                        // EnterNotify will carry a real X server timestamp.
                        (ops.effect)(context, FocusEffect::DeferPointer);
                        false
                    } else {
                        let observation = (ops.focus)(context, FocusSource::Pointer);
                        if observation.invalidated != 0 {
                            return;
                        }
                        observation.candidate_unavailable != 0
                    };

                    if !unavailable {
                        let preferences = (ops.preferences)(context);
                        if preferences.auto_raise != 0 && preferences.is_autoraise_target == 0 {
                            (ops.effect)(context, FocusEffect::QueueAutoraise);
                        }
                        return;
                    }
                }

                if (ops.preferences)(context).focus_mode() == FocusMode::Mouse {
                    (ops.effect)(context, FocusEffect::ClearPointer);
                    return;
                }
            }
        }

        for source in [FocusSource::Ancestor, FocusSource::Mru] {
            if CandidatePriority::from((ops.select)(context, source)) == CandidatePriority::Invalid
            {
                continue;
            }

            let observation = (ops.focus)(context, source);
            if observation.invalidated != 0 {
                return;
            }
            // Globally active X11 clients accept focus asynchronously.
            if observation.candidate_unavailable == 0
                && (observation.is_async != 0 || observation.still_avoided == 0)
            {
                let preferences = (ops.preferences)(context);
                if preferences.focus_mode() == FocusMode::Click && preferences.raise_on_click != 0 {
                    (ops.effect)(context, FocusEffect::Raise);
                }
                return;
            }

            (ops.effect)(context, FocusEffect::Rejected);
        }

        (ops.effect)(context, FocusEffect::ClearMru);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PointerAction {
    None,
    Focus,
    Clear,
    WaitForRest,
    Raise,
    SetMouseMode,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PointerEnter {
    mode: c_int,
    sticky_focus: c_int,
    sticky_distance: f32,
    changes_on_rest: c_int,
}

/// # Safety
///
/// The synchronous callbacks use a live call-local context that owns a
/// strong window reference. The dock query must revalidate management state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_focus_pointer_enter(
    event: PointerEnter,
    is_dock: unsafe extern "C" fn(*mut c_void) -> c_int,
    apply: unsafe extern "C" fn(*mut c_void, PointerAction),
    context: *mut c_void,
) {
    // SAFETY: C owns the live context throughout callback dispatch. The
    // dock query after a focus callback uses the live window type.
    unsafe {
        if FocusMode::from(event.mode) != FocusMode::Click {
            apply(context, PointerAction::SetMouseMode);
            if (event.sticky_focus == 0 || event.sticky_distance > 0.0) && is_dock(context) == 0 {
                let action = if event.changes_on_rest != 0 {
                    PointerAction::WaitForRest
                } else {
                    PointerAction::Focus
                };
                apply(context, action);
            }
        }

        if is_dock(context) != 0 {
            apply(context, PointerAction::Raise);
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_focus_pointer_target(
    mode: c_int,
    has_target: c_int,
    override_redirect: c_int,
    desktop: c_int,
    has_focus: c_int,
) -> PointerAction {
    if has_target != 0 && override_redirect != 0 {
        return PointerAction::None;
    }
    if has_target != 0 && desktop == 0 {
        return PointerAction::Focus;
    }
    // Mouse mode clears focus on entering the desktop. It must not
    // infer that the pointer left a toplevel from crossing into an
    // override-redirect child.
    if FocusMode::from(mode) == FocusMode::Mouse && has_focus != 0 {
        return PointerAction::Clear;
    }
    PointerAction::None
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PointerPosition {
    x: c_int,
    y: c_int,
}

#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
struct PointerRestDecision {
    action: PointerAction,
    position: PointerPosition,
}

/// # Safety
///
/// The synchronous position and containment callbacks may read the live
/// call-local context. Its owner must keep it valid through this invocation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_focus_pointer_rest(
    mode: c_int,
    target_unmanaging: c_int,
    previous: PointerPosition,
    position: unsafe extern "C" fn(*mut c_void) -> PointerPosition,
    has_pointer: unsafe extern "C" fn(*mut c_void) -> c_int,
    context: *mut c_void,
) -> PointerRestDecision {
    let mut decision = PointerRestDecision {
        action: PointerAction::None,
        position: previous,
    };
    if target_unmanaging != 0 || FocusMode::from(mode) == FocusMode::Click {
        return decision;
    }

    // SAFETY: C owns the live context throughout both synchronous queries.
    decision.position = unsafe { position(context) };
    if decision.position != previous {
        decision.action = PointerAction::WaitForRest;
    // SAFETY: As above. Containment is needed only after the pointer stops.
    } else if unsafe { has_pointer(context) } != 0 {
        decision.action = PointerAction::Focus;
    }
    decision
}

#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
enum AutoraiseAction {
    None,
    Raise,
    PointerOutside,
}

/// # Safety
///
/// The caller owns a live window through the synchronous pointer query.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pointer_autoraise(
    on_top: c_int,
    has_pointer: unsafe extern "C" fn(*mut c_void) -> c_int,
    window: *mut c_void,
) -> AutoraiseAction {
    if on_top != 0 {
        return AutoraiseAction::None;
    }
    // SAFETY: C owns the live window used by the containment query.
    if unsafe { has_pointer(window) } != 0 {
        AutoraiseAction::Raise
    } else {
        AutoraiseAction::PointerOutside
    }
}

#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
enum ClickFocus {
    Propagate,
    Request,
    Keep,
}

#[unsafe(no_mangle)]
extern "C" fn gr8_click_focus(
    supported_press: c_int,
    override_redirect: c_int,
    dock: c_int,
) -> ClickFocus {
    if supported_press == 0 || override_redirect != 0 {
        ClickFocus::Propagate
    } else if dock != 0 {
        ClickFocus::Keep
    } else {
        ClickFocus::Request
    }
}

#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
enum ClickAction {
    None,
    Raise,
    KeepOrder,
    Resize,
    Menu,
    MenuAndRaise,
    Move,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ClickBinding {
    button: c_uint,
    resize_button: c_int,
    menu_button: c_int,
    event_modifiers: c_uint,
    grab_modifiers: c_uint,
    grab_allowed: c_int,
    raise_on_click: c_int,
}

#[unsafe(no_mangle)]
extern "C" fn gr8_click_action(binding: ClickBinding) -> ClickAction {
    let active_modifiers = binding.event_modifiers & binding.grab_modifiers;
    let raise = binding.raise_on_click != 0;
    if active_modifiers == 0 {
        return if raise {
            ClickAction::Raise
        } else {
            ClickAction::KeepOrder
        };
    }
    if binding.grab_allowed == 0 || active_modifiers != binding.grab_modifiers {
        return ClickAction::None;
    }
    // The preference API returns int and Mutter compares it to (int) button.
    let button = binding.button as c_int;
    if button == binding.resize_button {
        ClickAction::Resize
    } else if button == binding.menu_button {
        if raise {
            ClickAction::MenuAndRaise
        } else {
            ClickAction::Menu
        }
    } else if button == 1 {
        ClickAction::Move
    } else {
        ClickAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_precedes_all_fallbacks_and_older_primaries() {
        let candidates = [(0, 0), (1, 2), (2, 1), (3, 1), (4, 2)];
        assert_eq!(select_candidate(candidates), Some(2));
    }

    #[test]
    fn earliest_fallback_wins_if_no_primary_is_eligible() {
        assert_eq!(select_candidate([(0, 0), (1, 2), (2, 2)]), Some(1));
        assert_eq!(select_candidate([(0, 0)]), None);
        assert_eq!(select_candidate::<u32>([]), None);
    }

    #[test]
    fn point_selection_uses_stacking_order_desktop_fallback_and_half_open_frames() {
        let frame = Rectangle {
            x: -20,
            y: -10,
            width: 10,
            height: 20,
        };
        let candidates = [(2, frame), (1, frame), (1, frame), (0, frame)];
        let mut list = candidates.map(|_| ListNode {
            data: core::ptr::null_mut(),
            next: core::ptr::null(),
            previous: core::ptr::null(),
        });
        for (index, node) in list.iter_mut().enumerate() {
            node.data = core::ptr::from_ref(&candidates[index]).cast_mut().cast();
        }
        for index in 0..list.len() - 1 {
            list[index].next = &list[index + 1];
        }

        unsafe extern "C" fn classify(
            candidate: *mut c_void,
            _context: *mut c_void,
            frame: *mut Rectangle,
        ) -> c_int {
            // SAFETY: The test passes a pointer to a live candidate and output.
            let (priority, bounds) = unsafe { candidate.cast::<(c_int, Rectangle)>().read() };
            // SAFETY: The output points to storage for one Rectangle.
            unsafe { frame.write(bounds) };
            priority
        }

        let choose = |entry: &ListNode, x, y| {
            // SAFETY: The list, candidate array and classifier remain live.
            unsafe { gr8_choose_focus_at_point(entry, classify, core::ptr::null_mut(), x, y) }
        };
        assert_eq!(choose(&list[0], -20, -10), list[1].data);
        assert_eq!(choose(&list[0], -11, 9), list[1].data);
        assert!(choose(&list[0], -10, 0).is_null());
        assert!(choose(&list[0], -15, 10).is_null());
        list[0].next = &list[3];
        assert_eq!(choose(&list[0], -15, 0), list[0].data);
    }

    #[test]
    fn pointer_enter_applies_mouse_mode_and_checks_dock_after_focus() {
        struct Crossing {
            dock: bool,
            becomes_dock: bool,
            effects: [PointerAction; 3],
            count: usize,
        }

        unsafe extern "C" fn is_dock(context: *mut c_void) -> c_int {
            // SAFETY: This test passes a live Crossing for the invocation.
            c_int::from(unsafe { (*context.cast::<Crossing>()).dock })
        }

        unsafe extern "C" fn apply(context: *mut c_void, action: PointerAction) {
            // SAFETY: The test controls this live Crossing and callback order.
            let context = unsafe { &mut *context.cast::<Crossing>() };
            context.effects[context.count] = action;
            context.count += 1;
            if action == PointerAction::Focus {
                context.dock = context.becomes_dock;
            }
        }

        let run = |mode, sticky_focus, sticky_distance, changes_on_rest, dock, becomes_dock| {
            let mut context = Crossing {
                dock,
                becomes_dock,
                effects: [PointerAction::None; 3],
                count: 0,
            };
            let input = PointerEnter {
                mode,
                sticky_focus,
                sticky_distance,
                changes_on_rest,
            };
            // SAFETY: The test context and callbacks remain live for dispatch.
            unsafe {
                gr8_focus_pointer_enter(input, is_dock, apply, (&raw mut context).cast());
            }
            context.effects
        };
        use PointerAction::*;
        assert_eq!(run(0, 0, 0.0, 0, false, false), [None; 3]);
        assert_eq!(run(0, 1, 0.0, 1, true, false), [Raise, None, None]);
        assert_eq!(run(1, 1, 0.0, 0, false, false), [SetMouseMode, None, None]);
        assert_eq!(
            run(1, 1, f32::NAN, 1, false, false),
            [SetMouseMode, None, None]
        );
        assert_eq!(
            run(2, 1, 0.125, 1, false, false),
            [SetMouseMode, WaitForRest, None]
        );
        assert_eq!(run(2, 0, 0.0, 0, false, true), [SetMouseMode, Focus, Raise]);
        assert_eq!(run(2, 1, 0.0, 1, true, false), [SetMouseMode, Raise, None]);
    }

    #[test]
    fn pointer_desktop_clears_only_mouse_focus_and_override_redirect_is_ignored() {
        use PointerAction::*;
        for mode in [0, 1, 2] {
            assert_eq!(gr8_focus_pointer_target(mode, 1, 1, 0, 1), None);
            assert_eq!(gr8_focus_pointer_target(mode, 1, 0, 0, 0), Focus);
            assert_eq!(gr8_focus_pointer_target(mode, 0, 0, 0, 0), None);
            let desktop = if mode == 2 { Clear } else { None };
            assert_eq!(gr8_focus_pointer_target(mode, 1, 0, 1, 1), desktop);
            assert_eq!(gr8_focus_pointer_target(mode, 0, 0, 0, 1), desktop);
        }
    }

    #[test]
    fn pointer_rest_and_autoraise_preserve_query_order() {
        struct Pointer {
            position: PointerPosition,
            inside: bool,
            queries: u32,
        }
        unsafe extern "C" fn position(context: *mut c_void) -> PointerPosition {
            // SAFETY: The test passes a live Pointer and runs synchronously.
            let pointer = unsafe { &mut *context.cast::<Pointer>() };
            pointer.queries = pointer.queries * 10 + 1;
            pointer.position
        }
        unsafe extern "C" fn has_pointer(context: *mut c_void) -> c_int {
            // SAFETY: The test passes a live Pointer and runs synchronously.
            let pointer = unsafe { &mut *context.cast::<Pointer>() };
            pointer.queries = pointer.queries * 10 + 2;
            c_int::from(pointer.inside)
        }

        let start = PointerPosition { x: -12, y: 0 };
        let mut pointer = Pointer {
            position: start,
            inside: true,
            queries: 0,
        };
        let poll = |mode, unmanaging, previous, context: &mut Pointer| {
            // SAFETY: Callbacks read and mutate one live Pointer.
            unsafe {
                gr8_focus_pointer_rest(
                    mode,
                    unmanaging,
                    previous,
                    position,
                    has_pointer,
                    core::ptr::from_mut(context).cast(),
                )
            }
        };
        use PointerAction::*;
        assert_eq!(poll(0, 0, start, &mut pointer).action, None);
        assert_eq!(poll(2, 1, start, &mut pointer).action, None);
        assert_eq!(pointer.queries, 0);

        pointer.position.x += 1;
        let moving = poll(1, 0, start, &mut pointer);
        assert_eq!(moving.action, WaitForRest);
        assert_eq!(moving.position, pointer.position);
        assert_eq!(pointer.queries, 1);
        pointer.queries = 0;
        assert_eq!(poll(1, 0, moving.position, &mut pointer).action, Focus);
        assert_eq!(pointer.queries, 12);

        pointer.queries = 0;
        let raise = |top, context: &mut Pointer| {
            // SAFETY: The live context is confined to the synchronous query.
            unsafe { gr8_pointer_autoraise(top, has_pointer, core::ptr::from_mut(context).cast()) }
        };
        assert_eq!(raise(1, &mut pointer), AutoraiseAction::None);
        assert_eq!(pointer.queries, 0);
        assert_eq!(raise(0, &mut pointer), AutoraiseAction::Raise);
        assert_eq!(pointer.queries, 2);
        pointer.inside = false;
        assert_eq!(raise(0, &mut pointer), AutoraiseAction::PointerOutside);
    }

    #[test]
    fn click_focus_ignores_unsupported_events_and_dock_requests() {
        assert_eq!(gr8_click_focus(0, 0, 0), ClickFocus::Propagate);
        assert_eq!(gr8_click_focus(1, 1, 1), ClickFocus::Propagate);
        assert_eq!(gr8_click_focus(1, 0, 1), ClickFocus::Keep);
        assert_eq!(gr8_click_focus(1, 0, 0), ClickFocus::Request);
    }

    #[test]
    fn click_bindings_keep_passive_grab_precedence_and_no_modifier_path() {
        use ClickAction::*;
        let binding = ClickBinding {
            button: 1,
            resize_button: 2,
            menu_button: 3,
            event_modifiers: 0b1100,
            grab_modifiers: 0b1100,
            grab_allowed: 1,
            raise_on_click: 1,
        };
        assert_eq!(gr8_click_action(binding), Move);
        assert_eq!(
            gr8_click_action(ClickBinding {
                button: 2,
                ..binding
            }),
            Resize
        );
        assert_eq!(
            gr8_click_action(ClickBinding {
                button: 3,
                ..binding
            }),
            MenuAndRaise
        );
        assert_eq!(
            gr8_click_action(ClickBinding {
                button: 3,
                raise_on_click: 0,
                ..binding
            }),
            Menu
        );
        assert_eq!(
            gr8_click_action(ClickBinding {
                resize_button: 1,
                menu_button: 1,
                ..binding
            }),
            Resize
        );
        assert_eq!(
            gr8_click_action(ClickBinding {
                grab_allowed: 0,
                ..binding
            }),
            None
        );
        assert_eq!(
            gr8_click_action(ClickBinding {
                event_modifiers: 0b0100,
                ..binding
            }),
            None
        );
        assert_eq!(
            gr8_click_action(ClickBinding {
                event_modifiers: 0b0011,
                grab_allowed: 0,
                ..binding
            }),
            Raise
        );
        assert_eq!(
            gr8_click_action(ClickBinding {
                grab_modifiers: 0,
                raise_on_click: 0,
                ..binding
            }),
            KeepOrder
        );
    }
}
