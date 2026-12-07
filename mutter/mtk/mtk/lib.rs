#![no_std]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

mod geometry;
mod rectangle;
mod transform;

#[cfg(test)]
#[path = "../../src/core/display-window-queues.rs"]
mod display_window_queues;

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../src/core/work-area-cache.rs"]
mod work_area_cache;

#[cfg(test)]
#[path = "../../src/core/window-struts.rs"]
mod window_struts;

#[cfg(test)]
#[path = "../../src/core/workspace-members.rs"]
mod workspace_members;

#[cfg(test)]
#[path = "../../src/core/constraint-geometry.rs"]
mod constraint_geometry;

#[cfg(test)]
#[path = "../../src/core/display-event-state.rs"]
mod display_event_state;

#[cfg(test)]
#[path = "../../src/core/display-pings.rs"]
mod display_pings;

#[cfg(test)]
#[path = "../../src/core/display-repaint-laters.rs"]
mod display_repaint_laters;

#[cfg(test)]
#[path = "../../src/core/display-wayland-windows.rs"]
mod display_wayland_windows;

#[cfg(test)]
#[path = "../../src/core/display-window-stamps.rs"]
mod display_window_stamps;

#[cfg(test)]
#[path = "../../src/core/window-identity.rs"]
mod window_identity;

#[cfg(test)]
#[path = "../../src/x11/group-registry.rs"]
mod group_registry;

#[cfg(test)]
#[path = "../../src/x11/server-focus.rs"]
mod server_focus;

#[cfg(test)]
#[path = "../../src/x11/sync-alarms.rs"]
mod sync_alarms;

#[cfg(test)]
#[path = "../../src/x11/sync-request.rs"]
mod sync_request;

#[cfg(test)]
#[path = "../../src/x11/delayed-focus.rs"]
mod delayed_focus;

#[cfg(test)]
#[path = "../../src/core/observed-window.rs"]
mod observed_window;

#[cfg(test)]
#[path = "../../src/core/sticky-mouse-focus.rs"]
mod sticky_mouse_focus;

#[cfg(test)]
#[path = "../../src/core/focus-activation.rs"]
mod focus_activation;

#[cfg(test)]
#[path = "../../src/core/focus-application.rs"]
mod focus_application;

#[cfg(test)]
#[path = "../../src/core/focus-selection.rs"]
mod focus_selection;

#[cfg(test)]
#[path = "../../src/core/frame-conversion.rs"]
mod frame_conversion;

#[cfg(test)]
#[path = "../../src/core/window-frame-extents.rs"]
mod window_frame_extents;

#[cfg(test)]
#[path = "../../src/core/monitor-selection.rs"]
mod monitor_selection;

#[cfg(test)]
#[path = "../../src/core/constraints.rs"]
mod constraints;

#[cfg(test)]
#[path = "../../src/core/placement.rs"]
mod placement;

#[cfg(test)]
#[path = "../../src/core/window-dispatch.rs"]
mod window_dispatch;

#[cfg(test)]
#[path = "../../src/core/window-mode.rs"]
mod window_mode;

#[cfg(test)]
#[path = "../../src/core/window-geometry.rs"]
mod window_geometry;
#[cfg(test)]
#[path = "../../src/core/window-pipeline.rs"]
mod window_pipeline;

#[cfg(test)]
#[path = "../../src/core/window-size-hints.rs"]
mod window_size_hints;

#[cfg(test)]
#[path = "../../src/core/window-state.rs"]
mod window_state;

#[cfg(test)]
#[path = "../../src/wayland/xdg-toplevel-size-hints.rs"]
mod xdg_toplevel_size_hints;

#[cfg(test)]
#[path = "../../src/wayland/window-geometry-scale.rs"]
mod window_geometry_scale;

#[cfg(test)]
#[path = "../../src/wayland/pending-configure-ack.rs"]
mod pending_configure_ack;

#[cfg(test)]
#[path = "../../src/wayland/configure-snapshots.rs"]
mod configure_snapshots;

#[cfg(test)]
#[path = "../../src/wayland/deferred-state-change.rs"]
mod deferred_state_change;

#[cfg(test)]
#[path = "../../src/wayland/suspend-observation.rs"]
mod suspend_observation;

#[cfg(test)]
#[path = "../../src/wayland/xdg-surface-geometry.rs"]
mod xdg_surface_geometry;

#[cfg(test)]
#[path = "../../src/wayland/popup-reposition.rs"]
mod popup_reposition;

#[cfg(test)]
#[path = "../../src/wayland/xdg-popup-lifecycle.rs"]
mod xdg_popup_lifecycle;

#[cfg(test)]
#[path = "../../src/wayland/popup-grab.rs"]
mod popup_grab;

#[cfg(test)]
#[path = "../../src/compositor/drag-tile-preview.rs"]
mod drag_tile_preview;

#[cfg(test)]
#[path = "../../src/wayland/pending-configurations.rs"]
mod pending_configurations;

#[cfg(test)]
#[path = "../../src/core/workspace-layout.rs"]
mod workspace_layout;

#[cfg(test)]
#[path = "../../src/core/workspace-lifecycle.rs"]
mod workspace_lifecycle;

#[cfg(test)]
#[path = "../../src/core/workspace-manager-state.rs"]
mod workspace_manager_state;

#[cfg(test)]
#[path = "../../src/core/workspace-membership.rs"]
mod workspace_membership;

#[cfg(test)]
#[path = "../../src/core/workspace-switch.rs"]
mod workspace_switch;
