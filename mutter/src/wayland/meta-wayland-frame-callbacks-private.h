/* SPDX-License-Identifier: GPL-2.0-or-later */

#pragma once

#include <glib.h>
#include <wayland-server-core.h>

typedef struct
{
  guintptr opaque[2];
} Gr8WaylandFrameCallbacks;

enum
{
  GR8_FRAME_CALLBACKS_NONE,
  GR8_FRAME_CALLBACKS_PENDING,
  GR8_FRAME_CALLBACKS_FIRST,
};

G_STATIC_ASSERT (sizeof (Gr8WaylandFrameCallbacks) == sizeof (struct wl_list));
G_STATIC_ASSERT (G_ALIGNOF (Gr8WaylandFrameCallbacks) == G_ALIGNOF (struct wl_list));
G_STATIC_ASSERT (G_STRUCT_OFFSET (struct wl_list, prev) == 0);
G_STATIC_ASSERT (G_STRUCT_OFFSET (struct wl_list, next) == sizeof (guintptr));
G_STATIC_ASSERT (G_STRUCT_OFFSET (struct wl_listener, link) == 0);
G_STATIC_ASSERT (G_STRUCT_OFFSET (struct wl_listener, notify) == sizeof (struct wl_list));
G_STATIC_ASSERT (sizeof (struct wl_listener) == 3 * sizeof (guintptr));

G_GNUC_INTERNAL void
gr8_wayland_frame_callbacks_init (Gr8WaylandFrameCallbacks *callbacks);

G_GNUC_INTERNAL gboolean
gr8_wayland_frame_callbacks_is_empty (const Gr8WaylandFrameCallbacks *callbacks);

G_GNUC_INTERNAL void
gr8_wayland_frame_callbacks_push (Gr8WaylandFrameCallbacks *callbacks,
                                  struct wl_list           *link);

G_GNUC_INTERNAL void
gr8_wayland_frame_callbacks_remove (struct wl_list *link);

G_GNUC_INTERNAL int
gr8_wayland_frame_callbacks_take (Gr8WaylandFrameCallbacks *callbacks,
                                  Gr8WaylandFrameCallbacks *pending,
                                  gboolean                  prepend);

G_GNUC_INTERNAL void
gr8_wayland_frame_callbacks_drain (Gr8WaylandFrameCallbacks *callbacks,
                                   uint32_t                  timestamp,
                                   void (* send_done) (struct wl_resource *, uint32_t),
                                   void (* watch_destroy) (struct wl_resource *, struct wl_listener *),
                                   void (* destroy) (struct wl_resource *));
