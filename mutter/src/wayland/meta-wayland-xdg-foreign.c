/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/*
 * Copyright (C) 2015 Red Hat Inc.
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
 * Written by:
 *     Jonas Ådahl <jadahl@gmail.com>
 */

#include "config.h"

#include "wayland/meta-wayland-xdg-foreign.h"

#include <wayland-server.h>

#include "wayland/meta-wayland-private.h"
#include "wayland/meta-wayland-versions.h"
#include "wayland/meta-wayland-xdg-foreign-private.h"
#include "wayland/meta-wayland-xdg-shell.h"

#include "xdg-foreign-unstable-v2-server-protocol.h"

typedef struct _MetaWaylandXdgExported MetaWaylandXdgExported;
typedef struct _MetaWaylandXdgImported MetaWaylandXdgImported;

G_GNUC_INTERNAL MetaWaylandXdgForeign * gr8_wayland_xdg_foreign_new (void);
G_GNUC_INTERNAL void gr8_wayland_xdg_foreign_free (MetaWaylandXdgForeign *foreign);
G_GNUC_INTERNAL const char * gr8_wayland_xdg_foreign_register (MetaWaylandXdgForeign  *foreign,
                                                               MetaWaylandXdgExported *exported);
G_GNUC_INTERNAL MetaWaylandXdgExported * gr8_wayland_xdg_foreign_lookup (MetaWaylandXdgForeign *foreign,
                                                                         const char            *handle);
G_GNUC_INTERNAL void gr8_wayland_xdg_foreign_unregister (MetaWaylandXdgForeign *foreign,
                                                          const char            *handle);

typedef struct _Gr8XdgForeignImports Gr8XdgForeignImports;

typedef struct
{
  gulong (*observe) (MetaWaylandSurface     *surface,
                      MetaWaylandXdgImported *imported);
  void (*disconnect) (MetaWaylandSurface *surface,
                       gulong              handler);
  void (*transient) (MetaWaylandSurface *child,
                      MetaWaylandSurface *parent);
  void (*clear_resource) (struct wl_resource *resource);
} Gr8XdgForeignImportServices;

G_GNUC_INTERNAL Gr8XdgForeignImports * gr8_wayland_xdg_imports_new (void);
G_GNUC_INTERNAL void gr8_wayland_xdg_imports_free (Gr8XdgForeignImports *imports);
G_GNUC_INTERNAL gboolean gr8_wayland_xdg_imports_invalidate (Gr8XdgForeignImports *imports);
G_GNUC_INTERNAL MetaWaylandXdgImported *
gr8_wayland_xdg_imported_new (Gr8XdgForeignImports              *imports,
                              MetaWaylandSurface                 *parent,
                              struct wl_resource                 *resource,
                              MetaWaylandResourceFunc             send_destroyed,
                              const Gr8XdgForeignImportServices  *services);
G_GNUC_INTERNAL struct wl_resource * gr8_wayland_xdg_imported_resource (MetaWaylandXdgImported *imported);
G_GNUC_INTERNAL void gr8_wayland_xdg_imported_destroy (MetaWaylandXdgImported *imported);
G_GNUC_INTERNAL void gr8_wayland_xdg_imported_set_parent (MetaWaylandXdgImported *imported,
                                                          MetaWaylandSurface     *surface);
G_GNUC_INTERNAL void gr8_wayland_xdg_imported_unmapped (MetaWaylandXdgImported *imported,
                                                        MetaWaylandSurface     *surface);

struct _MetaWaylandXdgExported
{
  MetaWaylandXdgForeign *foreign;
  struct wl_resource *resource;

  MetaWaylandSurface *surface;
  gulong surface_unmapped_handler_id;
  const char *handle; /* Borrowed from the export registry. */

  Gr8XdgForeignImports *imports;
};

static void
xdg_exporter_destroy (struct wl_client   *client,
                      struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

static void
xdg_exported_destroy (struct wl_client   *client,
                      struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

static const struct zxdg_exported_v2_interface meta_xdg_exported_interface = {
  xdg_exported_destroy,
};

static void
retire_exported (MetaWaylandXdgExported *exported,
                  gboolean                resource_destructor)
{
  MetaWaylandXdgForeign *foreign = exported->foreign;
  g_autoptr (MetaWaylandSurface) surface = g_object_ref (exported->surface);

  if (!gr8_wayland_xdg_imports_invalidate (exported->imports))
    {
      if (resource_destructor && exported->resource)
        {
          wl_resource_set_user_data (exported->resource, NULL);
          exported->resource = NULL;
        }
      return;
    }

  g_clear_signal_handler (&exported->surface_unmapped_handler_id, surface);
  if (exported->resource)
    wl_resource_set_user_data (exported->resource, NULL);

  gr8_wayland_xdg_foreign_unregister (foreign, exported->handle);
  gr8_wayland_xdg_imports_free (exported->imports);
  g_free (exported);
}

void
meta_wayland_xdg_exported_resource_destroyed (MetaWaylandXdgExported *exported)
{
  retire_exported (exported, TRUE);
}

static void
xdg_exported_destructor (struct wl_resource *resource)
{
  MetaWaylandXdgExported *exported = wl_resource_get_user_data (resource);

  if (exported)
    meta_wayland_xdg_exported_resource_destroyed (exported);
}

static void
exported_surface_unmapped (MetaWaylandSurface     *surface,
                           MetaWaylandXdgExported *exported)
{
  retire_exported (exported, FALSE);
}

gboolean
meta_wayland_xdg_foreign_is_valid_surface (MetaWaylandSurface *surface,
                                           struct wl_resource *exporter)
{
  if (!surface->role ||
      !meta_wayland_surface_get_window (surface) ||
      !META_IS_WAYLAND_XDG_SURFACE (surface->role))
    {
      wl_resource_post_error (exporter,
                              WL_DISPLAY_ERROR_INVALID_OBJECT,
                              "exported surface had an invalid role");
      return FALSE;
    }
  return TRUE;
}

MetaWaylandXdgExported *
meta_wayland_xdg_foreign_export (MetaWaylandXdgForeign *foreign,
                                 struct wl_resource    *resource,
                                 MetaWaylandSurface    *surface)
{
  MetaWaylandXdgExported *exported;

  exported = g_new0 (MetaWaylandXdgExported, 1);
  exported->foreign = foreign;
  exported->surface = surface;
  exported->resource = resource;
  exported->imports = gr8_wayland_xdg_imports_new ();

  exported->surface_unmapped_handler_id =
    g_signal_connect (surface, "unmapped",
                      G_CALLBACK (exported_surface_unmapped),
                      exported);

  wl_resource_set_implementation (resource,
                                  &meta_xdg_exported_interface,
                                  exported,
                                  xdg_exported_destructor);

  exported->handle = gr8_wayland_xdg_foreign_register (foreign, exported);

  return exported;
}

static void
xdg_exporter_export (struct wl_client   *client,
                     struct wl_resource *resource,
                     uint32_t            id,
                     struct wl_resource *surface_resource)
{
  MetaWaylandXdgForeign *foreign = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = wl_resource_get_user_data (surface_resource);
  struct wl_resource *xdg_exported_resource;
  MetaWaylandXdgExported *exported;
  const char *handle;

  if (!meta_wayland_xdg_foreign_is_valid_surface (surface, resource))
    return;

  xdg_exported_resource =
    wl_resource_create (client,
                        &zxdg_exported_v2_interface,
                        wl_resource_get_version (resource),
                        id);
  if (!xdg_exported_resource)
    {
      wl_client_post_no_memory (client);
      return;
    }

  exported = meta_wayland_xdg_foreign_export (foreign, xdg_exported_resource, surface);
  if (!exported)
    return;

  wl_resource_set_implementation (xdg_exported_resource,
                                  &meta_xdg_exported_interface,
                                  exported,
                                  xdg_exported_destructor);

  handle = meta_wayland_xdg_exported_get_handle (exported);

  zxdg_exported_v2_send_handle (xdg_exported_resource, handle);
}

static const struct zxdg_exporter_v2_interface meta_xdg_exporter_interface = {
  xdg_exporter_destroy,
  xdg_exporter_export,
};

static void
bind_xdg_exporter (struct wl_client *client,
                   void             *data,
                   uint32_t          version,
                   uint32_t          id)
{
  MetaWaylandXdgForeign *foreign = data;
  struct wl_resource *resource;

  resource = wl_resource_create (client,
                                 &zxdg_exporter_v2_interface,
                                 META_ZXDG_EXPORTER_V2_VERSION,
                                 id);

  if (resource == NULL)
    {
      wl_client_post_no_memory (client);
      return;
    }

  wl_resource_set_implementation (resource,
                                  &meta_xdg_exporter_interface,
                                  foreign, NULL);
}

const char *
meta_wayland_xdg_exported_get_handle (MetaWaylandXdgExported *exported)
{
  return exported->handle;
}

static void
xdg_imported_destroy (struct wl_client   *client,
                      struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

static void
imported_parent_of_unmapped (MetaWaylandSurface     *surface,
                             MetaWaylandXdgImported *imported)
{
  gr8_wayland_xdg_imported_unmapped (imported, surface);
}

static gulong
observe_imported_child (MetaWaylandSurface     *surface,
                        MetaWaylandXdgImported *imported)
{
  return g_signal_connect (surface, "unmapped",
                            G_CALLBACK (imported_parent_of_unmapped), imported);
}

static void
disconnect_imported_child (MetaWaylandSurface *surface,
                            gulong              handler)
{
  g_clear_signal_handler (&handler, surface);
}

static void
set_imported_transient (MetaWaylandSurface *child,
                         MetaWaylandSurface *parent)
{
  MetaWindow *window = meta_wayland_surface_get_window (child);

  if (parent)
    meta_window_set_transient_for (window, meta_wayland_surface_get_window (parent));
  else if (window)
    meta_window_set_transient_for (window, NULL);
}

static void
clear_imported_resource (struct wl_resource *resource)
{
  wl_resource_set_user_data (resource, NULL);
}

static const Gr8XdgForeignImportServices import_services = {
  .observe = observe_imported_child,
  .disconnect = disconnect_imported_child,
  .transient = set_imported_transient,
  .clear_resource = clear_imported_resource,
};

static gboolean
is_valid_child (MetaWaylandSurface *surface)
{
  if (!surface)
    return TRUE;

  if (!surface->role)
    return FALSE;

  if (!META_IS_WAYLAND_XDG_TOPLEVEL (surface->role))
    return FALSE;

  if (!meta_wayland_surface_get_window (surface))
    return FALSE;

  return TRUE;
}

void
meta_wayland_xdg_imported_set_parent_of (MetaWaylandXdgImported *imported,
                                         struct wl_resource     *surface_resource)
{
  MetaWaylandSurface *surface;

  if (surface_resource)
    surface = wl_resource_get_user_data (surface_resource);
  else
    surface = NULL;

  if (!is_valid_child (surface))
    {
      struct wl_resource *resource = gr8_wayland_xdg_imported_resource (imported);

      if (resource)
        wl_resource_post_error (resource,
                                WL_DISPLAY_ERROR_INVALID_OBJECT,
                                "set_parent_of was called with an invalid child");
      return;
    }

  gr8_wayland_xdg_imported_set_parent (imported, surface);
}

static void
xdg_imported_set_parent_of (struct wl_client   *client,
                            struct wl_resource *resource,
                            struct wl_resource *surface_resource)
{
  MetaWaylandXdgImported *imported = wl_resource_get_user_data (resource);

  if (!imported)
    return;

  meta_wayland_xdg_imported_set_parent_of (imported, surface_resource);
}

static const struct zxdg_imported_v2_interface meta_xdg_imported_interface = {
  xdg_imported_destroy,
  xdg_imported_set_parent_of,
};

static void
xdg_importer_destroy (struct wl_client   *client,
                      struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

void
meta_wayland_xdg_imported_destroy (MetaWaylandXdgImported *imported)
{
  gr8_wayland_xdg_imported_destroy (imported);
}

static void
xdg_imported_destructor (struct wl_resource *resource)
{
  MetaWaylandXdgImported *imported;

  imported = wl_resource_get_user_data (resource);
  if (!imported)
    return;

  meta_wayland_xdg_imported_destroy (imported);
}

MetaWaylandXdgImported *
meta_wayland_xdg_foreign_import (MetaWaylandXdgForeign   *foreign,
                                 struct wl_resource      *resource,
                                 const char              *handle,
                                 MetaWaylandResourceFunc  send_destroyed_func)
{
  MetaWaylandXdgExported *exported;

  exported = gr8_wayland_xdg_foreign_lookup (foreign, handle);
  if (!exported ||
      !META_IS_WAYLAND_XDG_SURFACE (exported->surface->role))
    return NULL;

  return gr8_wayland_xdg_imported_new (exported->imports, exported->surface,
                                       resource, send_destroyed_func, &import_services);
}

static void
xdg_importer_import (struct wl_client   *client,
                     struct wl_resource *resource,
                     uint32_t            id,
                     const char         *handle)
{
  MetaWaylandXdgForeign *foreign = wl_resource_get_user_data (resource);
  struct wl_resource *xdg_imported_resource;
  MetaWaylandXdgImported *imported;

  xdg_imported_resource =
    wl_resource_create (client,
                        &zxdg_imported_v2_interface,
                        wl_resource_get_version (resource),
                        id);
  if (!xdg_imported_resource)
    {
      wl_client_post_no_memory (client);
      return;
    }

  imported = meta_wayland_xdg_foreign_import (foreign, xdg_imported_resource,
                                              handle,
                                              zxdg_imported_v2_send_destroyed);

  wl_resource_set_implementation (xdg_imported_resource,
                                  &meta_xdg_imported_interface,
                                  imported,
                                  xdg_imported_destructor);

  if (!imported)
    {
      zxdg_imported_v2_send_destroyed (xdg_imported_resource);
      return;
    }
}

static const struct zxdg_importer_v2_interface meta_xdg_importer_interface = {
  xdg_importer_destroy,
  xdg_importer_import,
};

static void
bind_xdg_importer (struct wl_client *client,
                   void             *data,
                   uint32_t          version,
                   uint32_t          id)
{
  MetaWaylandXdgForeign *foreign = data;
  struct wl_resource *resource;

  resource = wl_resource_create (client,
                                 &zxdg_importer_v2_interface,
                                 META_ZXDG_IMPORTER_V2_VERSION,
                                 id);

  if (resource == NULL)
    {
      wl_client_post_no_memory (client);
      return;
    }

  wl_resource_set_implementation (resource,
                                  &meta_xdg_importer_interface,
                                  foreign,
                                  NULL);
}

gboolean
meta_wayland_xdg_foreign_init (MetaWaylandCompositor *compositor)
{
  MetaWaylandXdgForeign *foreign;

  foreign = gr8_wayland_xdg_foreign_new ();
  compositor->foreign = foreign;

  if (wl_global_create (compositor->wayland_display,
                        &zxdg_exporter_v2_interface, 1,
                        foreign,
                        bind_xdg_exporter) == NULL)
    return FALSE;

  if (wl_global_create (compositor->wayland_display,
                        &zxdg_importer_v2_interface, 1,
                        foreign,
                        bind_xdg_importer) == NULL)
    return FALSE;

  return TRUE;
}

void
meta_wayland_xdg_foreign_finalize (MetaWaylandCompositor *compositor)
{
  g_clear_pointer (&compositor->foreign, gr8_wayland_xdg_foreign_free);
}
