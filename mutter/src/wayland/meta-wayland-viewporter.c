/*
 * Wayland Support
 *
 * Copyright (C) 2018-2019 Robert Mader <robert.mader@posteo.de>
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
 *
 */

#include "config.h"

#include <glib.h>

#include "wayland/meta-wayland-private.h"
#include "wayland/meta-wayland-subsurface.h"
#include "wayland/meta-wayland-surface-private.h"
#include "wayland/meta-wayland-versions.h"
#include "wayland/meta-wayland-viewporter.h"

#include "viewporter-server-protocol.h"

typedef struct
{
  float x, y, width, height;
} Gr8ViewportSource;

typedef enum
{
  GR8_VIEWPORT_APPLIED,
  GR8_VIEWPORT_NO_SURFACE,
  GR8_VIEWPORT_BAD_VALUE,
} Gr8ViewportRequest;

G_GNUC_INTERNAL gboolean gr8_viewport_is_bound (gconstpointer state);
G_GNUC_INTERNAL void gr8_viewport_attach (gpointer state, struct wl_resource *resource, gulong handler);
G_GNUC_INTERNAL gulong gr8_viewport_detach (gpointer state, struct wl_resource *resource);
G_GNUC_INTERNAL struct wl_resource * gr8_viewport_retire (gpointer state);
G_GNUC_INTERNAL Gr8ViewportRequest gr8_viewport_set_source (MetaWaylandSurface *surface,
                                                          wl_fixed_t x, wl_fixed_t y,
                                                          wl_fixed_t width, wl_fixed_t height,
                                                          gboolean (*set) (MetaWaylandSurface *, const Gr8ViewportSource *));
G_GNUC_INTERNAL Gr8ViewportRequest gr8_viewport_set_destination (MetaWaylandSurface *surface,
                                                               int width, int height,
                                                               gboolean (*set) (MetaWaylandSurface *, int, int));

static void
wp_viewport_destructor (struct wl_resource *resource)
{
  MetaWaylandSurface *surface;
  MetaWaylandSurfaceState *pending;
  gulong handler;

  surface = wl_resource_get_user_data (resource);
  if (!surface)
    return;

  handler = gr8_viewport_detach (surface->viewport.binding, resource);
  if (!handler)
    return;

  g_clear_signal_handler (&handler, surface);

  pending = meta_wayland_surface_get_pending_state (surface);
  if (pending)
    {
      pending->viewport_src_rect.size.width = -1;
      pending->viewport_dst_width = -1;
      pending->has_new_viewport_src_rect = TRUE;
      pending->has_new_viewport_dst_size = TRUE;
    }
}

static void
on_surface_destroyed (MetaWaylandSurface *surface)
{
  struct wl_resource *resource = gr8_viewport_retire (surface->viewport.binding);

  if (resource)
    wl_resource_set_user_data (resource, NULL);
}

static void
wp_viewport_destroy (struct wl_client   *client,
                     struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

static gboolean
set_pending_viewport_source (MetaWaylandSurface      *surface,
                             const Gr8ViewportSource *source)
{
  MetaWaylandSurfaceState *pending = meta_wayland_surface_get_pending_state (surface);

  if (!pending)
    return FALSE;

  pending->viewport_src_rect.origin.x = source->x;
  pending->viewport_src_rect.origin.y = source->y;
  pending->viewport_src_rect.size.width = source->width;
  pending->viewport_src_rect.size.height = source->height;
  pending->has_new_viewport_src_rect = TRUE;
  return TRUE;
}

static gboolean
set_pending_viewport_destination (MetaWaylandSurface *surface,
                                  int                 width,
                                  int                 height)
{
  MetaWaylandSurfaceState *pending = meta_wayland_surface_get_pending_state (surface);

  if (!pending)
    return FALSE;

  pending->viewport_dst_width = width;
  pending->viewport_dst_height = height;
  pending->has_new_viewport_dst_size = TRUE;
  return TRUE;
}

static void
wp_viewport_set_source (struct wl_client   *client,
                        struct wl_resource *resource,
                        wl_fixed_t          src_x,
                        wl_fixed_t          src_y,
                        wl_fixed_t          src_width,
                        wl_fixed_t          src_height)
{
  MetaWaylandSurface *surface = wl_resource_get_user_data (resource);

  switch (gr8_viewport_set_source (surface, src_x, src_y, src_width, src_height,
                                  set_pending_viewport_source))
    {
    case GR8_VIEWPORT_APPLIED:
      break;
    case GR8_VIEWPORT_NO_SURFACE:
      wl_resource_post_error (resource,
                              WP_VIEWPORT_ERROR_NO_SURFACE,
                              "wl_surface for this viewport no longer exists");
      break;
    case GR8_VIEWPORT_BAD_VALUE:
      wl_resource_post_error (resource,
                              WP_VIEWPORT_ERROR_BAD_VALUE,
                              "x and y values must be zero or positive and "
                              "width and height valuest must be positive or "
                              "all values must be -1 to unset the viewport");
      break;
    }
}

static void
wp_viewport_set_destination (struct wl_client   *client,
                             struct wl_resource *resource,
                             int                 dst_width,
                             int                 dst_height)
{
  MetaWaylandSurface *surface = wl_resource_get_user_data (resource);

  switch (gr8_viewport_set_destination (surface, dst_width, dst_height,
                                       set_pending_viewport_destination))
    {
    case GR8_VIEWPORT_APPLIED:
      break;
    case GR8_VIEWPORT_NO_SURFACE:
      wl_resource_post_error (resource,
                              WP_VIEWPORT_ERROR_NO_SURFACE,
                              "wl_surface for this viewport no longer exists");
      break;
    case GR8_VIEWPORT_BAD_VALUE:
      wl_resource_post_error (resource,
                              WP_VIEWPORT_ERROR_BAD_VALUE,
                              "all values must be either positive or -1");
      break;
    }
}

static const struct wp_viewport_interface meta_wayland_viewport_interface = {
  wp_viewport_destroy,
  wp_viewport_set_source,
  wp_viewport_set_destination,
};

static void
wp_viewporter_destroy (struct wl_client   *client,
                       struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

static void
wp_viewporter_get_viewport (struct wl_client   *client,
                            struct wl_resource *resource,
                            uint32_t            viewport_id,
                            struct wl_resource *surface_resource)
{
  MetaWaylandSurface *surface;
  struct wl_resource *viewport_resource;
  gulong handler;

  surface = wl_resource_get_user_data (surface_resource);
  if (gr8_viewport_is_bound (surface->viewport.binding))
    {
      wl_resource_post_error (resource,
                              WP_VIEWPORTER_ERROR_VIEWPORT_EXISTS,
                              "viewport already exists on surface");
      return;
    }

  viewport_resource = wl_resource_create (client,
                                          &wp_viewport_interface,
                                          wl_resource_get_version (resource),
                                          viewport_id);
  wl_resource_set_implementation (viewport_resource,
                                  &meta_wayland_viewport_interface,
                                  surface,
                                  wp_viewport_destructor);

  handler = g_signal_connect (surface, "destroy",
                              G_CALLBACK (on_surface_destroyed), NULL);
  gr8_viewport_attach (surface->viewport.binding, viewport_resource, handler);
}

static const struct wp_viewporter_interface meta_wayland_viewporter_interface = {
  wp_viewporter_destroy,
  wp_viewporter_get_viewport,
};

static void
wp_viewporter_bind (struct wl_client *client,
                    void             *data,
                    uint32_t          version,
                    uint32_t          id)
{
  struct wl_resource *resource;

  resource = wl_resource_create (client,
                                 &wp_viewporter_interface,
                                 version,
                                 id);
  wl_resource_set_implementation (resource,
                                  &meta_wayland_viewporter_interface,
                                  data,
                                  NULL);
}

void
meta_wayland_init_viewporter (MetaWaylandCompositor *compositor)
{
  if (wl_global_create (compositor->wayland_display,
                        &wp_viewporter_interface,
                        META_WP_VIEWPORTER_VERSION,
                        compositor,
                        wp_viewporter_bind) == NULL)
    g_error ("Failed to register a global wl-viewporter object");
}
