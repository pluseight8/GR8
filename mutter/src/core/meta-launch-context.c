/*
 * Copyright (C) 2018 Red Hat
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
 * Author: Carlos Garnacho <carlosg@gnome.org>
 */

#include "config.h"

#include <gio/gdesktopappinfo.h>

#include "core/display-private.h"
#include "meta/meta-launch-context.h"

#ifdef HAVE_XWAYLAND
#include "x11/meta-startup-notification-x11.h"
#endif

typedef struct _MetaLaunchContext MetaLaunchContext;

typedef struct
{
  int (*workspace_index) (MetaWorkspace *workspace);
  char * (*try_x11) (MetaDisplay *display, GAppInfo *info,
                     uint32_t timestamp, int workspace_idx);
  char * (*new_id) (void);
  const char * (*application_id) (GAppInfo *info);
  MetaStartupNotification * (*notification) (MetaDisplay *display);
  MetaStartupSequence * (*create_sequence) (MetaDisplay *display, GAppInfo *info,
                                            const char *id, const char *application_id,
                                            uint32_t timestamp, int workspace_idx);
  void (*add_sequence) (MetaStartupNotification *notification, MetaStartupSequence *sequence);
  MetaStartupSequence * (*lookup_sequence) (MetaStartupNotification *notification, const char *id);
  void (*complete_sequence) (MetaStartupSequence *sequence);
  void (*remove_sequence) (MetaStartupNotification *notification, MetaStartupSequence *sequence);
} Gr8LaunchServices;

G_GNUC_INTERNAL void gr8_launch_context_init (gpointer state);
G_GNUC_INTERNAL void gr8_launch_context_finalize (gpointer state);
G_GNUC_INTERNAL MetaWorkspace * gr8_launch_context_get_workspace (gconstpointer state);
G_GNUC_INTERNAL void gr8_launch_context_set_workspace (gpointer state,
                                                      MetaWorkspace *workspace);
G_GNUC_INTERNAL uint32_t gr8_launch_context_get_timestamp (gconstpointer state);
G_GNUC_INTERNAL void gr8_launch_context_set_timestamp (gpointer state,
                                                      uint32_t timestamp);
G_GNUC_INTERNAL char * gr8_launch_context_startup_id (gconstpointer state,
                                                     MetaDisplay *display,
                                                     GAppInfo *info,
                                                     const Gr8LaunchServices *services);
G_GNUC_INTERNAL void gr8_launch_context_failed (MetaDisplay *display,
                                               const char *id,
                                               const Gr8LaunchServices *services);

struct _MetaLaunchContext
{
  GAppLaunchContext parent_instance;
  MetaDisplay *display;
  gpointer launch_state[2];
};

G_DEFINE_TYPE (MetaLaunchContext, meta_launch_context,
               G_TYPE_APP_LAUNCH_CONTEXT)

enum
{
  PROP_DISPLAY = 1,
  PROP_WORKSPACE,
  PROP_TIMESTAMP,
  N_PROPS
};

static GParamSpec *props[N_PROPS] = { 0, };

static void
meta_launch_context_set_property (GObject      *object,
                                  guint         prop_id,
                                  const GValue *value,
                                  GParamSpec   *pspec)
{
  MetaLaunchContext *context = META_LAUNCH_CONTEXT (object);

  switch (prop_id)
    {
    case PROP_DISPLAY:
      context->display = g_value_get_object (value);
      break;
    case PROP_WORKSPACE:
      meta_launch_context_set_workspace (context,
                                         g_value_get_object (value));
      break;
    case PROP_TIMESTAMP:
      meta_launch_context_set_timestamp (context,
                                         g_value_get_uint (value));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
    }
}

static void
meta_launch_context_get_property (GObject    *object,
                                  guint       prop_id,
                                  GValue     *value,
                                  GParamSpec *pspec)
{
  MetaLaunchContext *context = META_LAUNCH_CONTEXT (object);

  switch (prop_id)
    {
    case PROP_DISPLAY:
      g_value_set_object (value, context->display);
      break;
    case PROP_WORKSPACE:
      g_value_set_object (value, gr8_launch_context_get_workspace (context->launch_state));
      break;
    case PROP_TIMESTAMP:
      g_value_set_uint (value, gr8_launch_context_get_timestamp (context->launch_state));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
    }
}

static void
meta_launch_context_constructed (GObject *object)
{
  MetaLaunchContext *context = META_LAUNCH_CONTEXT (object);
  const char *x11_display, *wayland_display;

  G_OBJECT_CLASS (meta_launch_context_parent_class)->constructed (object);

  x11_display = getenv ("DISPLAY");
  wayland_display = getenv ("WAYLAND_DISPLAY");

  if (x11_display)
    {
      g_app_launch_context_setenv (G_APP_LAUNCH_CONTEXT (context),
                                   "DISPLAY", x11_display);
    }

  if (wayland_display)
    {
      g_app_launch_context_setenv (G_APP_LAUNCH_CONTEXT (context),
                                   "WAYLAND_DISPLAY", wayland_display);
    }
}

static const char *
get_launch_application_id (GAppInfo *info)
{
  if (G_IS_DESKTOP_APP_INFO (info))
    return g_desktop_app_info_get_filename (G_DESKTOP_APP_INFO (info));

  return NULL;
}

#ifdef HAVE_XWAYLAND
static char *
try_x11_launch (MetaDisplay *display,
                GAppInfo    *info,
                uint32_t     timestamp,
                int          workspace_idx)
{
  if (!display->x11_display)
    return NULL;

  /* The legacy monitor must see the sequence's full lifetime. */
  return meta_x11_startup_notification_launch (display->x11_display, info,
                                              timestamp, workspace_idx);
}
#endif

static MetaStartupSequence *
create_launch_sequence (MetaDisplay *display,
                        GAppInfo    *info,
                        const char  *id,
                        const char  *application_id,
                        uint32_t     timestamp,
                        int          workspace_idx)
{
  return g_object_new (META_TYPE_STARTUP_SEQUENCE,
                       "display", display,
                       "id", id,
                       "application-id", application_id,
                       "name", info ? g_app_info_get_name (info) : NULL,
                       "workspace", workspace_idx,
                       "timestamp", (uint64_t) timestamp,
                       NULL);
}

static const Gr8LaunchServices launch_services = {
  .workspace_index = meta_workspace_index,
#ifdef HAVE_XWAYLAND
  .try_x11 = try_x11_launch,
#endif
  .new_id = g_uuid_string_random,
  .application_id = get_launch_application_id,
  .notification = meta_display_get_startup_notification,
  .create_sequence = create_launch_sequence,
  .add_sequence = meta_startup_notification_add_sequence,
  .lookup_sequence = meta_startup_notification_lookup_sequence,
  .complete_sequence = meta_startup_sequence_complete,
  .remove_sequence = meta_startup_notification_remove_sequence,
};

static gchar *
meta_launch_context_get_startup_notify_id (GAppLaunchContext *launch_context,
                                          GAppInfo          *info,
                                          GList             *files)
{
  MetaLaunchContext *context = META_LAUNCH_CONTEXT (launch_context);

  return gr8_launch_context_startup_id (context->launch_state, context->display,
                                       info, &launch_services);
}

static void
meta_launch_context_launch_failed (GAppLaunchContext *launch_context,
                                   const gchar       *startup_notify_id)
{
  MetaLaunchContext *context = META_LAUNCH_CONTEXT (launch_context);

  gr8_launch_context_failed (context->display, startup_notify_id, &launch_services);
}

static void
meta_launch_context_finalize (GObject *object)
{
  MetaLaunchContext *context = META_LAUNCH_CONTEXT (object);

  gr8_launch_context_finalize (context->launch_state);
  G_OBJECT_CLASS (meta_launch_context_parent_class)->finalize (object);
}

static void
meta_launch_context_class_init (MetaLaunchContextClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);
  GAppLaunchContextClass *ctx_class = G_APP_LAUNCH_CONTEXT_CLASS (klass);

  object_class->constructed = meta_launch_context_constructed;
  object_class->finalize = meta_launch_context_finalize;
  object_class->set_property = meta_launch_context_set_property;
  object_class->get_property = meta_launch_context_get_property;

  ctx_class->get_startup_notify_id = meta_launch_context_get_startup_notify_id;
  ctx_class->launch_failed = meta_launch_context_launch_failed;

  props[PROP_DISPLAY] =
    g_param_spec_object ("display", NULL, NULL,
                         META_TYPE_DISPLAY,
                         G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_NAME);
  props[PROP_WORKSPACE] =
    g_param_spec_object ("workspace", NULL, NULL,
                         META_TYPE_WORKSPACE,
                         G_PARAM_READWRITE | G_PARAM_STATIC_NAME);
  props[PROP_TIMESTAMP] =
    g_param_spec_uint ("timestamp", NULL, NULL,
                       0, G_MAXUINT32, 0,
                       G_PARAM_READWRITE | G_PARAM_STATIC_NAME);

  g_object_class_install_properties (object_class, N_PROPS, props);
}

static void
meta_launch_context_init (MetaLaunchContext *context)
{
  gr8_launch_context_init (context->launch_state);
}

void
meta_launch_context_set_workspace (MetaLaunchContext *context,
                                   MetaWorkspace     *workspace)
{
  g_return_if_fail (META_IS_LAUNCH_CONTEXT (context));
  g_return_if_fail (META_IS_WORKSPACE (workspace));

  gr8_launch_context_set_workspace (context->launch_state, workspace);
}

void
meta_launch_context_set_timestamp (MetaLaunchContext *context,
                                   uint32_t           timestamp)
{
  g_return_if_fail (META_IS_LAUNCH_CONTEXT (context));

  gr8_launch_context_set_timestamp (context->launch_state, timestamp);
}
