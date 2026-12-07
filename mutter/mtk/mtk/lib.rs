#![no_std]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

mod geometry;
mod rectangle;
mod transform;

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../src/core/work-area-cache.rs"]
mod work_area_cache;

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
#[path = "../../src/core/window-state.rs"]
mod window_state;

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
