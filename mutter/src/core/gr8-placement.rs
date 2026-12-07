#![no_std]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

#[path = "constraint-geometry.rs"]
mod constraint_geometry;
mod constraints;
#[path = "display-event-state.rs"]
mod display_event_state;
#[path = "display-repaint-laters.rs"]
mod display_repaint_laters;
#[path = "focus-activation.rs"]
mod focus_activation;
#[path = "focus-application.rs"]
mod focus_application;
#[path = "focus-selection.rs"]
mod focus_selection;
#[path = "frame-conversion.rs"]
mod frame_conversion;
#[path = "../../mtk/mtk/geometry.rs"]
mod geometry;
#[path = "monitor-selection.rs"]
mod monitor_selection;
#[path = "observed-window.rs"]
mod observed_window;
mod placement;
#[path = "../x11/server-focus.rs"]
mod server_focus;
#[path = "window-dispatch.rs"]
mod window_dispatch;
#[path = "window-mode.rs"]
mod window_mode;
#[path = "window-geometry.rs"]
mod window_geometry;
#[path = "window-pipeline.rs"]
mod window_pipeline;
#[path = "window-state.rs"]
mod window_state;
#[path = "workspace-layout.rs"]
mod workspace_layout;
#[path = "workspace-lifecycle.rs"]
mod workspace_lifecycle;
#[path = "workspace-manager-state.rs"]
mod workspace_manager_state;
#[path = "workspace-membership.rs"]
mod workspace_membership;
#[path = "workspace-switch.rs"]
mod workspace_switch;
