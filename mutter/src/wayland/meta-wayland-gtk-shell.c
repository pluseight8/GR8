/*
 * Wayland Support
 *
 * Copyright (C) 2012,2013 Intel Corporation
 *               2013-2016 Red Hat, Inc.
 *
 * This program is free software; you can redistribute it and/or
 * modify it under the terms of the GNU General Public License as
 * published by the Free Software Foundation; either version 2 of the
 * License, or (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful, but
 * WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
 * General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program; if not, see <http://www.gnu.org/licenses/>.
 */

#include "config.h"

#include "wayland/meta-wayland-gtk-shell.h"

#include "core/bell.h"
#include "core/window-private.h"
#include "wayland/meta-wayland-private.h"
#include "wayland/meta-wayland-surface-private.h"
#include "wayland/meta-wayland-versions.h"
#include "wayland/meta-window-wayland.h"

#include "gtk-shell-server-protocol.h"

static GQuark quark_gtk_surface_data = 0;

typedef struct _MetaWaylandGtkSurface
{
  struct wl_resource *resource;
  MetaWaylandSurface *surface;
  gboolean is_modal;
  gulong configure_handler_id;
} MetaWaylandGtkSurface;

typedef struct _Gr8GtkShellResources Gr8GtkShellResources;

#pragma GCC visibility push(hidden)
Gr8GtkShellResources *gr8_gtk_shell_resources_new (void);
void gr8_gtk_shell_resources_free (Gr8GtkShellResources *state);
void gr8_gtk_shell_resources_initialize (const Gr8GtkShellResources *state,
                                         gboolean                    show_fallback_app_menu);
void gr8_gtk_shell_resources_bind (const Gr8GtkShellResources *state,
                                   struct wl_resource         *resource,
                                   void                      (* send) (struct wl_resource *,
                                                                       uint32_t));
void gr8_gtk_shell_resources_unbind (const Gr8GtkShellResources *state,
                                     struct wl_resource         *resource);
void gr8_gtk_shell_resources_update (const Gr8GtkShellResources *state,
                                     gboolean                    show_fallback_app_menu,
                                     void                      (* send) (struct wl_resource *,
                                                                         uint32_t));
#pragma GCC visibility pop

G_STATIC_ASSERT (GTK_SHELL1_CAPABILITY_GLOBAL_APP_MENU == 1);

struct _MetaWaylandGtkShell
{
  GObject parent;

  MetaWaylandCompositor *compositor;

  Gr8GtkShellResources *resources;
};

G_DEFINE_TYPE (MetaWaylandGtkShell, meta_wayland_gtk_shell, G_TYPE_OBJECT)

static void
gtk_surface_destructor (struct wl_resource *resource)
{
  MetaWaylandGtkSurface *gtk_surface = wl_resource_get_user_data (resource);

  if (gtk_surface->surface)
    {
      g_object_steal_qdata (G_OBJECT (gtk_surface->surface),
                            quark_gtk_surface_data);
      g_clear_signal_handler (&gtk_surface->configure_handler_id,
                              gtk_surface->surface);
    }

  g_free (gtk_surface);
}

static void
gtk_surface_set_dbus_properties (struct wl_client   *client,
                                 struct wl_resource *resource,
                                 const char         *application_id,
                                 const char         *app_menu_path,
                                 const char         *menubar_path,
                                 const char         *window_object_path,
                                 const char         *application_object_path,
                                 const char         *unique_bus_name)
{
  MetaWaylandGtkSurface *gtk_surface = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = gtk_surface->surface;
  MetaWindow *window;

  if (!surface)
    return;

  window = meta_wayland_surface_get_window (surface);
  if (!window)
    return;

  meta_window_set_gtk_dbus_properties (window,
                                       application_id,
                                       unique_bus_name,
                                       app_menu_path,
                                       menubar_path,
                                       application_object_path,
                                       window_object_path);
}

static void
gtk_surface_set_modal (struct wl_client   *client,
                       struct wl_resource *resource)
{
  MetaWaylandGtkSurface *gtk_surface = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = gtk_surface->surface;
  MetaWindow *window;

  if (!surface)
    return;

  window = meta_wayland_surface_get_window (surface);
  if (!window)
    return;

  if (gtk_surface->is_modal)
    return;

  gtk_surface->is_modal = TRUE;
  meta_window_set_type (window, META_WINDOW_MODAL_DIALOG);
}

static void
gtk_surface_unset_modal (struct wl_client   *client,
                         struct wl_resource *resource)
{
  MetaWaylandGtkSurface *gtk_surface = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = gtk_surface->surface;
  MetaWindow *window;

  if (!surface)
    return;

  window = meta_wayland_surface_get_window (surface);
  if (!window)
    return;

  if (!gtk_surface->is_modal)
    return;

  gtk_surface->is_modal = FALSE;
  meta_window_set_type (window, META_WINDOW_NORMAL);
}

static void
gtk_surface_present (struct wl_client   *client,
                     struct wl_resource *resource,
                     uint32_t            timestamp)
{
  MetaWaylandGtkSurface *gtk_surface = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = gtk_surface->surface;
  MetaWindow *window;

  if (!surface)
    return;

  window = meta_wayland_surface_get_window (surface);
  if (!window)
    return;

  meta_window_activate_full (window, timestamp,
                             META_CLIENT_TYPE_APPLICATION, NULL);
}

G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaDisplay, g_object_unref)

typedef struct
{
  MetaStartupSequence * (* lookup) (MetaDisplay *, const char *);
  int (* workspace) (MetaStartupSequence *);
  uint64_t (* timestamp) (MetaStartupSequence *);
  void (* complete) (MetaStartupSequence *);
  void (* remove) (MetaDisplay *, MetaStartupSequence *);
  gboolean (* can_activate) (MetaWindow *);
  void (* change_workspace) (MetaWindow *, int, gboolean);
  void (* activate) (MetaWindow *, uint32_t);
  void (* demand_attention) (MetaWindow *);
  void (* warn_duplicate) (const char *);
  uint32_t (* roundtrip) (MetaDisplay *);
  MetaStartupSequence * (* create) (MetaDisplay *, const char *, uint64_t);
  void (* add) (MetaDisplay *, MetaStartupSequence *);
} Gr8GtkStartupServices;

#pragma GCC visibility push(hidden)
void gr8_gtk_shell_request_focus (MetaDisplay                 *display,
                                  MetaWindow                  *window,
                                  const char                  *id,
                                  const Gr8GtkStartupServices *services);
void gr8_gtk_shell_set_startup_id (MetaDisplay                 *display,
                                   const char                  *id,
                                   const Gr8GtkStartupServices *services);
void gr8_gtk_shell_notify_launch (MetaDisplay                 *display,
                                  const char                  *id,
                                  const Gr8GtkStartupServices *services);
#pragma GCC visibility pop

static MetaStartupSequence *
lookup_gtk_startup (MetaDisplay *display,
                    const char  *id)
{
  if (!display->startup_notification)
    return NULL;

  return meta_startup_notification_lookup_sequence (display->startup_notification, id);
}

static void
remove_gtk_startup (MetaDisplay         *display,
                    MetaStartupSequence *sequence)
{
  if (display->startup_notification)
    meta_startup_notification_remove_sequence (display->startup_notification, sequence);
}

static gboolean
can_activate_gtk_window (MetaWindow *window)
{
  return window->display->closing == 0 && !window->unmanaging;
}

static void
activate_gtk_window (MetaWindow *window,
                     uint32_t    timestamp)
{
  meta_window_activate_full (window, timestamp,
                             META_CLIENT_TYPE_APPLICATION, NULL);
}

static void
warn_duplicate_gtk_launch (const char *id)
{
  g_warning ("Naughty client notified launch with duplicate startup_id '%s'", id);
}

static MetaStartupSequence *
create_gtk_startup (MetaDisplay *display,
                    const char  *id,
                    uint64_t     timestamp)
{
  if (display->closing != 0 || !display->startup_notification)
    return NULL;

  return g_object_new (META_TYPE_STARTUP_SEQUENCE,
                       "display", display,
                       "id", id,
                       "timestamp", timestamp,
                       NULL);
}

static void
add_gtk_startup (MetaDisplay         *display,
                 MetaStartupSequence *sequence)
{
  if (display->startup_notification)
    meta_startup_notification_add_sequence (display->startup_notification, sequence);
}

static const Gr8GtkStartupServices gtk_startup_services = {
  .lookup = lookup_gtk_startup,
  .workspace = meta_startup_sequence_get_workspace,
  .timestamp = meta_startup_sequence_get_timestamp,
  .complete = meta_startup_sequence_complete,
  .remove = remove_gtk_startup,
  .can_activate = can_activate_gtk_window,
  .change_workspace = meta_window_change_workspace_by_index,
  .activate = activate_gtk_window,
  .demand_attention = meta_window_set_demands_attention,
  .warn_duplicate = warn_duplicate_gtk_launch,
  .roundtrip = meta_display_get_current_time_roundtrip,
  .create = create_gtk_startup,
  .add = add_gtk_startup,
};

static void
gtk_surface_request_focus (struct wl_client   *client,
                           struct wl_resource *resource,
                           const char         *startup_id)
{
  MetaWaylandGtkSurface *gtk_surface = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = gtk_surface->surface;
  MetaContext *context;
  g_autoptr (MetaDisplay) display = NULL;
  g_autoptr (MetaWindow) window = NULL;
  MetaWindow *target;

  if (!surface)
    return;

  target = meta_wayland_surface_get_window (surface);
  if (!target)
    return;

  context = meta_wayland_compositor_get_context (surface->compositor);
  window = g_object_ref (target);
  display = g_object_ref (meta_context_get_display (context));
  gr8_gtk_shell_request_focus (display, window, startup_id,
                               &gtk_startup_services);
}

static void
gtk_surface_titlebar_gesture (struct wl_client   *client,
                              struct wl_resource *resource,
                              uint32_t            serial,
                              struct wl_resource *seat_resource,
                              uint32_t            gesture)
{
  MetaWaylandGtkSurface *gtk_surface = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = gtk_surface->surface;
  MetaWaylandSeat *seat = wl_resource_get_user_data (seat_resource);
  GDesktopTitlebarAction action = G_DESKTOP_TITLEBAR_ACTION_NONE;
  MetaWindow *window;
  float x, y;

  if (!surface)
    return;

  window = meta_wayland_surface_get_window (surface);
  if (!window)
    return;

  if (!meta_wayland_seat_get_grab_info (seat, surface, serial, FALSE,
                                        NULL, &x, &y))
    return;

  switch (gesture)
    {
    case GTK_SURFACE1_GESTURE_DOUBLE_CLICK:
      action = meta_prefs_get_action_double_click_titlebar ();
      break;
    case GTK_SURFACE1_GESTURE_RIGHT_CLICK:
      action = meta_prefs_get_action_right_click_titlebar ();
      break;
    case GTK_SURFACE1_GESTURE_MIDDLE_CLICK:
      action = meta_prefs_get_action_middle_click_titlebar ();
      break;
    default:
      wl_resource_post_error (resource,
                              GTK_SURFACE1_ERROR_INVALID_GESTURE,
                              "Invalid gesture passed");
      break;
    }

  switch (action)
    {
    case G_DESKTOP_TITLEBAR_ACTION_TOGGLE_MAXIMIZE:
      if (!window->has_maximize_func)
        break;

      if (meta_window_is_maximized (window))
        meta_window_unmaximize (window);
      else
        meta_window_maximize (window);
      break;

    case G_DESKTOP_TITLEBAR_ACTION_TOGGLE_MAXIMIZE_HORIZONTALLY:
      if (!window->has_maximize_func)
        break;

      if (meta_window_get_maximize_flags (window) & META_MAXIMIZE_HORIZONTAL)
        meta_window_set_unmaximize_flags (window, META_MAXIMIZE_HORIZONTAL);
      else
        meta_window_set_maximize_flags (window, META_MAXIMIZE_HORIZONTAL);
      break;

    case G_DESKTOP_TITLEBAR_ACTION_TOGGLE_MAXIMIZE_VERTICALLY:
      if (!window->has_maximize_func)
        break;

      if (meta_window_get_maximize_flags (window) & META_MAXIMIZE_VERTICAL)
        meta_window_set_unmaximize_flags (window, META_MAXIMIZE_VERTICAL);
      else
        meta_window_set_maximize_flags (window, META_MAXIMIZE_VERTICAL);
      break;

    case G_DESKTOP_TITLEBAR_ACTION_MINIMIZE:
      if (!window->has_minimize_func)
        break;

      meta_window_minimize (window);
      break;

    case G_DESKTOP_TITLEBAR_ACTION_LOWER:
      {
        uint32_t timestamp;

        timestamp = meta_display_get_current_time_roundtrip (window->display);
        meta_window_lower_with_transients (window, timestamp);
      }
      break;

    case G_DESKTOP_TITLEBAR_ACTION_MENU:
      meta_window_show_menu (window, META_WINDOW_MENU_WM, (int) x, (int) y);
      break;

    default:
      break;
    }
}

static void
gtk_surface_set_a11y_properties (struct wl_client   *client,
                                 struct wl_resource *resource,
                                 const char         *a11y_dbus_name,
                                 const char         *toplevel_object_path)
{
  MetaWaylandGtkSurface *gtk_surface = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = gtk_surface->surface;
  MetaWindow *window;

  if (!surface)
    return;

  window = meta_wayland_surface_get_window (surface);
  if (!window)
    return;

  meta_window_set_a11y_properties (window,
                                   a11y_dbus_name,
                                   toplevel_object_path);
}

static void
gtk_surface_release (struct wl_client   *client,
                     struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

static const struct gtk_surface1_interface meta_wayland_gtk_surface_interface = {
  gtk_surface_set_dbus_properties,
  gtk_surface_set_modal,
  gtk_surface_unset_modal,
  gtk_surface_present,
  gtk_surface_request_focus,
  gtk_surface_release,
  gtk_surface_titlebar_gesture,
  gtk_surface_set_a11y_properties,
};

static void
gtk_surface_surface_destroyed (MetaWaylandGtkSurface *gtk_surface)
{
  gtk_surface->surface = NULL;
}

static void
fill_edge_states (struct wl_array *states,
                  MetaWindow      *window)
{
  MetaWindowEdgeConstraints edges = meta_window_get_edge_constraints (window);
  uint32_t *s;

  if (edges.top != META_EDGE_CONSTRAINT_MONITOR)
    {
      s = wl_array_add (states, sizeof *s);
      *s = GTK_SURFACE1_EDGE_CONSTRAINT_RESIZABLE_TOP;
    }

  if (edges.right != META_EDGE_CONSTRAINT_MONITOR)
    {
      s = wl_array_add (states, sizeof *s);
      *s = GTK_SURFACE1_EDGE_CONSTRAINT_RESIZABLE_RIGHT;
    }

  if (edges.bottom != META_EDGE_CONSTRAINT_MONITOR)
    {
      s = wl_array_add (states, sizeof *s);
      *s = GTK_SURFACE1_EDGE_CONSTRAINT_RESIZABLE_BOTTOM;
    }

  if (edges.left != META_EDGE_CONSTRAINT_MONITOR)
    {
      s = wl_array_add (states, sizeof *s);
      *s = GTK_SURFACE1_EDGE_CONSTRAINT_RESIZABLE_LEFT;
    }
}

static void
send_configure_edges (MetaWaylandGtkSurface *gtk_surface,
                      MetaWindow            *window)
{
  struct wl_array edge_states;

  wl_array_init (&edge_states);
  fill_edge_states (&edge_states, window);

  gtk_surface1_send_configure_edges (gtk_surface->resource, &edge_states);

  wl_array_release (&edge_states);
}

static void
add_state_value (struct wl_array         *states,
                 enum gtk_surface1_state  state)
{
  uint32_t *s;

  s = wl_array_add (states, sizeof *s);
  *s = state;
}

static void
fill_states (struct wl_array    *states,
             MetaWindow         *window,
             struct wl_resource *resource)
{
  MetaTileMode tile_mode = meta_window_config_get_tile_mode (window->config);
  MetaWindowEdgeConstraints edges;
  int version;

  version = wl_resource_get_version (resource);

  if (version < GTK_SURFACE1_CONFIGURE_EDGES_SINCE_VERSION &&
      (tile_mode == META_TILE_LEFT ||
       tile_mode == META_TILE_RIGHT))
    add_state_value (states, GTK_SURFACE1_STATE_TILED);

  edges = meta_window_get_edge_constraints (window);
  if (version >= GTK_SURFACE1_STATE_TILED_TOP_SINCE_VERSION &&
      edges.top != META_EDGE_CONSTRAINT_NONE)
    add_state_value (states, GTK_SURFACE1_STATE_TILED_TOP);

  if (version >= GTK_SURFACE1_STATE_TILED_RIGHT_SINCE_VERSION &&
      edges.right != META_EDGE_CONSTRAINT_NONE)
    add_state_value (states, GTK_SURFACE1_STATE_TILED_RIGHT);

  if (version >= GTK_SURFACE1_STATE_TILED_BOTTOM_SINCE_VERSION &&
      edges.bottom != META_EDGE_CONSTRAINT_NONE)
    add_state_value (states, GTK_SURFACE1_STATE_TILED_BOTTOM);

  if (version >= GTK_SURFACE1_STATE_TILED_LEFT_SINCE_VERSION &&
      edges.left != META_EDGE_CONSTRAINT_NONE)
    add_state_value (states, GTK_SURFACE1_STATE_TILED_LEFT);
}

static void
send_configure (MetaWaylandGtkSurface *gtk_surface,
                MetaWindow            *window)
{
  struct wl_array states;

  wl_array_init (&states);
  fill_states (&states, window, gtk_surface->resource);

  gtk_surface1_send_configure (gtk_surface->resource, &states);

  wl_array_release (&states);
}

static void
on_configure (MetaWaylandSurface    *surface,
              MetaWaylandGtkSurface *gtk_surface)
{
  MetaWindow *window;

  window = meta_wayland_surface_get_window (surface);
  send_configure (gtk_surface, window);

  if (wl_resource_get_version (gtk_surface->resource) >=
      GTK_SURFACE1_CONFIGURE_EDGES_SINCE_VERSION)
    send_configure_edges (gtk_surface, window);
}

static void
gtk_shell_get_gtk_surface (struct wl_client   *client,
                           struct wl_resource *resource,
                           guint32             id,
                           struct wl_resource *surface_resource)
{
  MetaWaylandSurface *surface = wl_resource_get_user_data (surface_resource);
  MetaWaylandGtkSurface *gtk_surface;

  gtk_surface = g_object_get_qdata (G_OBJECT (surface), quark_gtk_surface_data);
  if (gtk_surface)
    {
      wl_resource_post_error (surface_resource,
                              WL_DISPLAY_ERROR_INVALID_OBJECT,
                              "gtk_shell::get_gtk_surface already requested");
      return;
    }

  gtk_surface = g_new0 (MetaWaylandGtkSurface, 1);
  gtk_surface->surface = surface;
  gtk_surface->resource = wl_resource_create (client,
                                              &gtk_surface1_interface,
                                              wl_resource_get_version (resource),
                                              id);
  wl_resource_set_implementation (gtk_surface->resource,
                                  &meta_wayland_gtk_surface_interface,
                                  gtk_surface, gtk_surface_destructor);

  gtk_surface->configure_handler_id = g_signal_connect (surface,
                                                        "configure",
                                                        G_CALLBACK (on_configure),
                                                        gtk_surface);

  g_object_set_qdata_full (G_OBJECT (surface),
                           quark_gtk_surface_data,
                           gtk_surface,
                           (GDestroyNotify) gtk_surface_surface_destroyed);
}

static void
gtk_shell_set_startup_id (struct wl_client   *client,
                          struct wl_resource *resource,
                          const char         *startup_id)
{
  MetaWaylandGtkShell *gtk_shell = wl_resource_get_user_data (resource);
  MetaContext *context =
    meta_wayland_compositor_get_context (gtk_shell->compositor);
  g_autoptr (MetaDisplay) display =
    g_object_ref (meta_context_get_display (context));

  gr8_gtk_shell_set_startup_id (display, startup_id, &gtk_startup_services);
}

static void
gtk_shell_system_bell (struct wl_client   *client,
                       struct wl_resource *resource,
                       struct wl_resource *gtk_surface_resource)
{
  MetaWaylandGtkShell *gtk_shell = wl_resource_get_user_data (resource);
  MetaContext *context =
    meta_wayland_compositor_get_context (gtk_shell->compositor);
  MetaDisplay *display = meta_context_get_display (context);

  if (gtk_surface_resource)
    {
      MetaWaylandGtkSurface *gtk_surface =
        wl_resource_get_user_data (gtk_surface_resource);
      MetaWaylandSurface *surface = gtk_surface->surface;
      MetaWindow *window;

      window = meta_wayland_surface_get_window (surface);
      if (!window)
        return;

      meta_bell_notify (display, window);
    }
  else
    {
      meta_bell_notify (display, NULL);
    }
}

static void
gtk_shell_notify_launch (struct wl_client   *client,
                         struct wl_resource *resource,
                         const char         *startup_id)
{
  MetaWaylandGtkShell *gtk_shell = wl_resource_get_user_data (resource);
  MetaContext *context =
    meta_wayland_compositor_get_context (gtk_shell->compositor);
  g_autoptr (MetaDisplay) display =
    g_object_ref (meta_context_get_display (context));
  g_autofree char *id = g_strdup (startup_id);

  gr8_gtk_shell_notify_launch (display, id, &gtk_startup_services);
}

static const struct gtk_shell1_interface meta_wayland_gtk_shell_interface = {
  gtk_shell_get_gtk_surface,
  gtk_shell_set_startup_id,
  gtk_shell_system_bell,
  gtk_shell_notify_launch,
};

static void
gtk_shell_destructor (struct wl_resource *resource)
{
  MetaWaylandGtkShell *gtk_shell = wl_resource_get_user_data (resource);

  gr8_gtk_shell_resources_unbind (gtk_shell->resources, resource);
}

static void
bind_gtk_shell (struct wl_client *client,
                void             *data,
                guint32           version,
                guint32           id)
{
  g_autoptr (MetaWaylandGtkShell) gtk_shell = g_object_ref (data);
  struct wl_resource *resource;

  resource = wl_resource_create (client, &gtk_shell1_interface, version, id);
  wl_resource_set_implementation (resource, &meta_wayland_gtk_shell_interface,
                                  data, gtk_shell_destructor);

  gr8_gtk_shell_resources_bind (gtk_shell->resources, resource,
                                 gtk_shell1_send_capabilities);
}

static void
meta_wayland_gtk_shell_init (MetaWaylandGtkShell *gtk_shell)
{
  gtk_shell->resources = gr8_gtk_shell_resources_new ();
}

static void
prefs_changed (MetaPreference pref,
               gpointer       user_data)
{
  g_autoptr (MetaWaylandGtkShell) gtk_shell = NULL;

  if (pref != META_PREF_BUTTON_LAYOUT)
    return;

  gtk_shell = g_object_ref (user_data);

  gr8_gtk_shell_resources_update (gtk_shell->resources,
                                   meta_prefs_get_show_fallback_app_menu (),
                                   gtk_shell1_send_capabilities);
}

static void
meta_wayland_gtk_shell_finalize (GObject *object)
{
  MetaWaylandGtkShell *gtk_shell = META_WAYLAND_GTK_SHELL (object);

  if (gtk_shell->compositor)
    meta_prefs_remove_listener (prefs_changed, gtk_shell);
  gr8_gtk_shell_resources_free (gtk_shell->resources);

  G_OBJECT_CLASS (meta_wayland_gtk_shell_parent_class)->finalize (object);
}

static void
meta_wayland_gtk_shell_class_init (MetaWaylandGtkShellClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);

  object_class->finalize = meta_wayland_gtk_shell_finalize;
  quark_gtk_surface_data =
    g_quark_from_static_string ("-meta-wayland-gtk-shell-surface-data");
}

static MetaWaylandGtkShell *
meta_wayland_gtk_shell_new (MetaWaylandCompositor *compositor)
{
  MetaWaylandGtkShell *gtk_shell;

  gtk_shell = g_object_new (META_TYPE_WAYLAND_GTK_SHELL, NULL);

  if (wl_global_create (compositor->wayland_display,
                        &gtk_shell1_interface,
                        META_GTK_SHELL1_VERSION,
                        gtk_shell, bind_gtk_shell) == NULL)
    g_error ("Failed to register a global gtk-shell object");

  gtk_shell->compositor = compositor;
  gr8_gtk_shell_resources_initialize (gtk_shell->resources,
                                       meta_prefs_get_show_fallback_app_menu ());

  meta_prefs_add_listener (prefs_changed, gtk_shell);

  return gtk_shell;
}

void
meta_wayland_init_gtk_shell (MetaWaylandCompositor *compositor)
{
  g_object_set_data_full (G_OBJECT (compositor), "-meta-wayland-gtk-shell",
                          meta_wayland_gtk_shell_new (compositor),
                          g_object_unref);
}
