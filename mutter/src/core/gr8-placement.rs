#![no_std]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

#[path = "constraint-geometry.rs"]
mod constraint_geometry;
mod constraints;
#[path = "display-event-state.rs"]
mod display_event_state;
#[path = "display-repaint-laters.rs"]
mod display_repaint_laters;
#[path = "display-window-queues.rs"]
mod display_window_queues;
#[path = "focus-activation.rs"]
mod focus_activation;
#[path = "focus-application.rs"]
mod focus_application;
#[path = "focus-selection.rs"]
mod focus_selection;
#[path = "frame-conversion.rs"]
mod frame_conversion;
#[path = "launch-context.rs"]
mod launch_context;
#[path = "../../mtk/mtk/geometry.rs"]
mod geometry;
#[path = "monitor-selection.rs"]
mod monitor_selection;
#[path = "observed-window.rs"]
mod observed_window;
mod placement;
#[path = "startup-sequence-state.rs"]
mod startup_sequence_state;
#[path = "startup-sequences.rs"]
mod startup_sequences;
#[path = "sticky-mouse-focus.rs"]
mod sticky_mouse_focus;
#[path = "../x11/server-focus.rs"]
mod server_focus;
#[path = "../x11/workspace-requests.rs"]
mod workspace_requests;
#[path = "../x11/window-property-publication.rs"]
mod x11_window_property_publication;
#[path = "window-dispatch.rs"]
mod window_dispatch;
#[path = "window-frame-extents.rs"]
mod window_frame_extents;
#[path = "window-mode.rs"]
mod window_mode;
#[path = "window-geometry.rs"]
mod window_geometry;
#[path = "window-pipeline.rs"]
mod window_pipeline;
#[path = "window-size-hints.rs"]
mod window_size_hints;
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
#[path = "../wayland/xdg-toplevel-size-hints.rs"]
mod xdg_toplevel_size_hints;
#[path = "../wayland/activation-dispatch.rs"]
mod wayland_activation_dispatch;
#[path = "../wayland/buffer-mapping.rs"]
mod buffer_mapping;
#[path = "../wayland/idle-inhibition.rs"]
mod wayland_idle_inhibition;
#[path = "../wayland/frame-callbacks.rs"]
mod wayland_frame_callbacks;
#[path = "../wayland/gtk-shell-startup.rs"]
mod gtk_shell_startup;
#[path = "../wayland/window-geometry-scale.rs"]
mod window_geometry_scale;
#[path = "../wayland/output-snapshot.rs"]
mod wayland_output_snapshot;
#[path = "../wayland/fractional-scale.rs"]
mod fractional_scale;
#[path = "../wayland/pending-configure-ack.rs"]
mod pending_configure_ack;
#[path = "../wayland/pending-schedule.rs"]
mod pending_schedule;
#[path = "../wayland/configure-snapshots.rs"]
mod configure_snapshots;
#[path = "../wayland/deferred-state-change.rs"]
mod deferred_state_change;
#[path = "../wayland/suspend-observation.rs"]
mod suspend_observation;
#[path = "../wayland/surface-regions.rs"]
mod surface_regions;
#[path = "../wayland/surface-resource.rs"]
mod surface_resource;
#[path = "../wayland/viewport.rs"]
mod viewport;
#[path = "../wayland/presentation-sequence.rs"]
mod presentation_sequence;
#[cfg(gr8_xwayland)]
#[path = "../wayland/xwayland-coordinates.rs"]
mod xwayland_coordinates;
#[path = "../wayland/xdg-surface-geometry.rs"]
mod xdg_surface_geometry;
#[path = "../wayland/popup-reposition.rs"]
mod popup_reposition;
#[path = "../wayland/xdg-popup-lifecycle.rs"]
mod xdg_popup_lifecycle;
#[path = "../wayland/popup-grab.rs"]
mod popup_grab;
#[path = "../compositor/drag-tile-preview.rs"]
mod drag_tile_preview;
