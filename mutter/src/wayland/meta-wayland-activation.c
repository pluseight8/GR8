/*
 * Copyright (C) 2020 Red Hat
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

#include "wayland/meta-wayland-activation.h"

#include <glib.h>
#include <wayland-server.h>

#include "wayland/meta-wayland-private.h"
#include "wayland/meta-wayland-versions.h"

#include "xdg-activation-v1-server-protocol.h"

typedef struct _MetaXdgActivationToken MetaXdgActivationToken;
typedef struct _Gr8WaylandActivationQueue Gr8WaylandActivationQueue;
typedef struct _Gr8WaylandActivationTokens Gr8WaylandActivationTokens;
typedef struct _Gr8WaylandActivationTokenRef Gr8WaylandActivationTokenRef;

typedef struct
{
  MetaStartupSequence *sequence;
  gulong complete_id;
  gulong timeout_id;
} Gr8WaylandTokenSequence;

typedef struct
{
  const char *key;
  const char *app_id;
} Gr8WaylandTokenCommit;

typedef struct
{
  MetaWaylandSeat *seat;
  MetaWaylandSurface *surface;
  uint32_t serial;
} Gr8WaylandTokenAuthorization;

G_GNUC_INTERNAL Gr8WaylandActivationTokens * gr8_wayland_activation_tokens_new (void);
G_GNUC_INTERNAL void gr8_wayland_activation_tokens_free (Gr8WaylandActivationTokens *registry);
G_GNUC_INTERNAL MetaXdgActivationToken *
gr8_wayland_activation_tokens_lookup (Gr8WaylandActivationTokens *registry,
                                      const char                 *key);
G_GNUC_INTERNAL Gr8WaylandActivationTokenRef *
gr8_wayland_activation_token_new (Gr8WaylandActivationTokens *registry,
                                   MetaXdgActivationToken     *token,
                                   void (* retire) (Gr8WaylandTokenSequence),
                                   void (* destroy) (MetaXdgActivationToken *, gboolean));
G_GNUC_INTERNAL Gr8WaylandActivationTokenRef *
gr8_wayland_activation_token_ref (Gr8WaylandActivationTokenRef *token);
G_GNUC_INTERNAL void gr8_wayland_activation_token_unref (Gr8WaylandActivationTokenRef *token);
G_GNUC_INTERNAL gboolean gr8_wayland_activation_token_is_committed (Gr8WaylandActivationTokenRef *token);
G_GNUC_INTERNAL void
gr8_wayland_activation_token_set_app_id (Gr8WaylandActivationTokenRef *token,
                                         const char                   *app_id);
G_GNUC_INTERNAL Gr8WaylandTokenCommit
gr8_wayland_activation_token_commit (Gr8WaylandActivationTokenRef *token,
                                     const char                   *key);
G_GNUC_INTERNAL void
gr8_wayland_activation_token_set_sequence (Gr8WaylandActivationTokenRef *token,
                                           Gr8WaylandTokenSequence       sequence);
G_GNUC_INTERNAL MetaStartupSequence *
gr8_wayland_activation_token_get_sequence (Gr8WaylandActivationTokenRef *token);
G_GNUC_INTERNAL void
gr8_wayland_activation_token_set_serial (Gr8WaylandActivationTokenRef *token,
                                         MetaWaylandSeat              *seat,
                                         uint32_t                      serial);
G_GNUC_INTERNAL gboolean
gr8_wayland_activation_token_set_surface (Gr8WaylandActivationTokenRef *token,
                                          struct wl_resource           *resource,
                                          MetaWaylandSurface           *surface);
G_GNUC_INTERNAL gboolean
gr8_wayland_activation_token_clear_surface (Gr8WaylandActivationTokenRef *token,
                                            struct wl_resource           *resource);
G_GNUC_INTERNAL Gr8WaylandTokenAuthorization
gr8_wayland_activation_token_authorization (Gr8WaylandActivationTokenRef *token);
G_GNUC_INTERNAL void gr8_wayland_activation_token_register (Gr8WaylandActivationTokenRef *token);
G_GNUC_INTERNAL void
gr8_wayland_activation_token_complete (Gr8WaylandActivationTokenRef *token,
                                        MetaStartupSequence          *sequence,
                                        void (* remove) (MetaStartupSequence *));
G_GNUC_INTERNAL void gr8_wayland_activation_token_expire (Gr8WaylandActivationTokenRef *token);

G_DEFINE_AUTOPTR_CLEANUP_FUNC (Gr8WaylandActivationTokenRef,
                              gr8_wayland_activation_token_unref)

struct _MetaWaylandActivation
{
  MetaWaylandCompositor *compositor;
  struct wl_list resource_list;
  struct wl_list token_list;
  Gr8WaylandActivationTokens *tokens;
  Gr8WaylandActivationQueue *pending_activations;
};

struct _MetaXdgActivationToken
{
  Gr8WaylandActivationTokenRef *reference;
  struct wl_resource *resource;
  MetaWaylandActivation *activation;
  struct wl_listener surface_listener;
};

static MetaDisplay *
display_from_activation (MetaWaylandActivation *activation)
{
  MetaContext *context =
    meta_wayland_compositor_get_context (activation->compositor);

  return meta_context_get_display (context);
}

static void
unbind_resource (struct wl_resource *resource)
{
  wl_list_remove (wl_resource_get_link (resource));
}

static void
token_set_serial (struct wl_client   *client,
                  struct wl_resource *resource,
                  uint32_t            serial,
                  struct wl_resource *seat_resource)
{
  MetaXdgActivationToken *token = wl_resource_get_user_data (resource);
  MetaWaylandSeat *seat = wl_resource_get_user_data (seat_resource);

  gr8_wayland_activation_token_set_serial (token->reference, seat, serial);
}

static void
token_set_app_id (struct wl_client   *client,
                  struct wl_resource *resource,
                  const char         *app_id)
{
  MetaXdgActivationToken *token = wl_resource_get_user_data (resource);

  gr8_wayland_activation_token_set_app_id (token->reference, app_id);
}

static void
token_set_surface (struct wl_client   *client,
                   struct wl_resource *resource,
                   struct wl_resource *surface_resource)
{
  MetaXdgActivationToken *token = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = wl_resource_get_user_data (surface_resource);

  if (gr8_wayland_activation_token_set_surface (token->reference, surface_resource, surface))
    wl_list_remove (&token->surface_listener.link);
  wl_resource_add_destroy_listener (surface_resource,
                                    &token->surface_listener);
}

static void
remove_startup_sequence (MetaStartupSequence *sequence)
{
  MetaDisplay *display = meta_startup_sequence_get_display (sequence);

  if (display->startup_notification)
    meta_startup_notification_remove_sequence (display->startup_notification,
                                               sequence);
}

static void
sequence_complete_cb (MetaStartupSequence    *sequence,
                      MetaXdgActivationToken *token)
{
  gr8_wayland_activation_token_complete (token->reference,
                                          sequence, remove_startup_sequence);
}

static void
sequence_timeout_cb (MetaStartupSequence    *sequence,
                     MetaXdgActivationToken *token)
{
  gr8_wayland_activation_token_expire (token->reference);
}

static char *
create_startup_token (MetaWaylandActivation *activation,
                      MetaDisplay           *display)
{
  g_autofree char *uuid = NULL, *token = NULL;

  do
    {
      g_clear_pointer (&uuid, g_free);
      g_clear_pointer (&token, g_free);
      uuid = g_uuid_string_random ();
      token = g_strdup_printf ("%s_TIME%d", uuid,
                               meta_display_get_current_time (display));
    }
  while (gr8_wayland_activation_tokens_lookup (activation->tokens, token));

  return g_steal_pointer (&token);
}

static void
reject_used_token (struct wl_resource *resource)
{
  wl_resource_post_error (resource,
                          XDG_ACTIVATION_TOKEN_V1_ERROR_ALREADY_USED,
                          "Activation token was already used");
}

static void
token_commit (struct wl_client   *client,
              struct wl_resource *resource)
{
  MetaXdgActivationToken *token = wl_resource_get_user_data (resource);
  MetaWaylandActivation *activation = token->activation;
  MetaDisplay *display = display_from_activation (activation);
  uint64_t timestamp;

  if (gr8_wayland_activation_token_is_committed (token->reference))
    {
      reject_used_token (resource);
      return;
    }

  g_autoptr (GObject) held_display = g_object_ref (G_OBJECT (display));
  g_autoptr (Gr8WaylandActivationTokenRef) held_token =
    gr8_wayland_activation_token_ref (token->reference);

  timestamp = meta_display_get_current_time_roundtrip (display);
  if (!token->resource || !display->startup_notification)
    return;

  g_autofree char *key = create_startup_token (activation, display);
  Gr8WaylandTokenCommit commit = gr8_wayland_activation_token_commit (held_token, key);
  if (!commit.key)
    {
      reject_used_token (token->resource);
      return;
    }

  MetaStartupSequence *sequence = g_object_new (META_TYPE_STARTUP_SEQUENCE,
                                                "display", display,
                                                "id", commit.key,
                                                "application-id", commit.app_id,
                                                "timestamp", timestamp,
                                                NULL);
  Gr8WaylandTokenSequence owned_sequence = { .sequence = sequence };

  owned_sequence.complete_id = g_signal_connect (sequence, "complete",
                                                 G_CALLBACK (sequence_complete_cb), token);
  owned_sequence.timeout_id = g_signal_connect (sequence, "timeout",
                                                G_CALLBACK (sequence_timeout_cb), token);
  gr8_wayland_activation_token_set_sequence (held_token, owned_sequence);

  meta_startup_notification_add_sequence (display->startup_notification,
                                          sequence);

  if (token->resource)
    xdg_activation_token_v1_send_done (token->resource, commit.key);
  gr8_wayland_activation_token_register (held_token);
}

static void
token_destroy (struct wl_client   *client,
               struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

static const struct xdg_activation_token_v1_interface token_interface = {
  token_set_serial,
  token_set_app_id,
  token_set_surface,
  token_commit,
  token_destroy,
};

static void
retire_token_sequence (Gr8WaylandTokenSequence owned)
{
  g_clear_signal_handler (&owned.complete_id, owned.sequence);
  g_clear_signal_handler (&owned.timeout_id, owned.sequence);
  g_object_unref (owned.sequence);
}

static void
meta_xdg_activation_token_free (MetaXdgActivationToken *token,
                                gboolean                observing_surface)
{
  if (observing_surface)
    wl_list_remove (&token->surface_listener.link);

  g_free (token);
}

static void
unbind_token_resource (struct wl_resource *resource)
{
  MetaXdgActivationToken *token = wl_resource_get_user_data (resource);

  unbind_resource (resource);
  token->resource = NULL;
  gr8_wayland_activation_token_unref (token->reference);
}

static void
token_handle_surface_destroy (struct wl_listener *listener,
                              void               *data)
{
  MetaXdgActivationToken *token = wl_container_of (listener, token,
                                                   surface_listener);

  if (gr8_wayland_activation_token_clear_surface (token->reference, data))
    wl_list_remove (&token->surface_listener.link);
}

static void
meta_wayland_activation_token_create_new_resource (MetaWaylandActivation *activation,
                                                   struct wl_client      *client,
                                                   struct wl_resource    *activation_resource,
                                                   uint32_t               id)
{
  MetaXdgActivationToken *token;
  struct wl_resource *token_resource;

  token_resource =
    wl_resource_create (client, &xdg_activation_token_v1_interface,
                        wl_resource_get_version (activation_resource),
                        id);
  if (!token_resource)
    {
      wl_client_post_no_memory (client);
      return;
    }

  token = g_new0 (MetaXdgActivationToken, 1);
  token->activation = activation;
  token->resource = token_resource;
  token->reference = gr8_wayland_activation_token_new (activation->tokens, token,
                                                       retire_token_sequence,
                                                       meta_xdg_activation_token_free);
  wl_resource_set_implementation (token_resource, &token_interface,
                                  token, unbind_token_resource);
  wl_resource_set_user_data (token_resource, token);
  wl_list_insert (&activation->token_list,
                  wl_resource_get_link (token_resource));
  token->surface_listener.notify = token_handle_surface_destroy;
}

static void
activation_destroy (struct wl_client   *client,
                    struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

static void
activation_get_activation_token (struct wl_client   *client,
                                 struct wl_resource *resource,
                                 uint32_t            id)
{
  MetaWaylandActivation *activation = wl_resource_get_user_data (resource);

  meta_wayland_activation_token_create_new_resource (activation,
                                                     client,
                                                     resource,
                                                     id);
}

static gboolean
token_can_activate (MetaXdgActivationToken *token)
{
  Gr8WaylandTokenAuthorization state = gr8_wayland_activation_token_authorization (token->reference);
  MetaWaylandSeat *seat = state.seat;

  if (!seat || !state.surface)
    return FALSE;
  if (seat->keyboard &&
      meta_wayland_keyboard_can_grab_surface (seat->keyboard,
                                              state.surface,
                                              state.serial))
    return TRUE;

  return meta_wayland_seat_get_grab_info (seat,
                                          state.surface,
                                          state.serial,
                                          FALSE,
                                          NULL, NULL, NULL);
}

typedef struct
{
  MetaXdgActivationToken *token;
  MetaStartupSequence *sequence;
} Gr8WaylandActivationToken;

typedef struct
{
  Gr8WaylandActivationToken (*lookup_token) (MetaWaylandActivation *activation,
                                             const char            *key);
  MetaStartupSequence * (*lookup_startup) (MetaDisplay *display,
                                           const char  *key);
  gboolean (*authorize) (MetaXdgActivationToken *token);
  uint64_t (*timestamp) (MetaStartupSequence *sequence);
  uint32_t (*last_user_time) (MetaDisplay *display);
  int (*workspace) (MetaStartupSequence *sequence);
  void (*change_workspace) (MetaWindow *window,
                             int         index,
                             gboolean    append);
  void (*activate) (MetaWindow *window,
                     uint32_t    timestamp);
  void (*demand_attention) (MetaWindow *window);
  void (*complete) (MetaStartupSequence *sequence);
} Gr8WaylandActivationServices;

G_GNUC_INTERNAL gboolean
gr8_wayland_maybe_activate (MetaWaylandActivation              *activation,
                            MetaDisplay                        *display,
                            MetaWindow                         *window,
                            const char                         *token_key,
                            gboolean                            unmanaging,
                            gboolean                            mapped,
                            const Gr8WaylandActivationServices *services);

static Gr8WaylandActivationToken
lookup_protocol_token (MetaWaylandActivation *activation,
                       const char            *key)
{
  MetaXdgActivationToken *token = gr8_wayland_activation_tokens_lookup (activation->tokens, key);

  return (Gr8WaylandActivationToken) {
    .token = token,
    .sequence = token ? gr8_wayland_activation_token_get_sequence (token->reference) : NULL,
  };
}

static MetaStartupSequence *
lookup_startup_sequence (MetaDisplay *display,
                         const char  *key)
{
  return meta_startup_notification_lookup_sequence (display->startup_notification,
                                                    key);
}

static void
activate_from_application (MetaWindow *window,
                           uint32_t    timestamp)
{
  meta_window_activate_full (window, timestamp, META_CLIENT_TYPE_APPLICATION, NULL);
}

static const Gr8WaylandActivationServices activation_services = {
  .lookup_token = lookup_protocol_token,
  .lookup_startup = lookup_startup_sequence,
  .authorize = token_can_activate,
  .timestamp = meta_startup_sequence_get_timestamp,
  .last_user_time = meta_display_get_last_user_time,
  .workspace = meta_startup_sequence_get_workspace,
  .change_workspace = meta_window_change_workspace_by_index,
  .activate = activate_from_application,
  .demand_attention = meta_window_set_demands_attention,
  .complete = meta_startup_sequence_complete,
};

static gboolean
maybe_activate (MetaWaylandActivation *activation,
                MetaWindow            *window,
                const char            *token_str)
{
  MetaDisplay *display = display_from_activation (activation);

  return gr8_wayland_maybe_activate (activation, display, window, token_str,
                                     window && window->unmanaging,
                                     window && window->mapped,
                                     &activation_services);
}

typedef struct
{
  gboolean (*dispatch) (MetaWaylandActivation *activation,
                        MetaWindow            *window,
                        const char            *token);
  void (*connect) (MetaWindow                *window,
                    Gr8WaylandActivationQueue *queue);
  void (*disconnect) (MetaWindow                *window,
                       Gr8WaylandActivationQueue *queue);
} Gr8WaylandActivationQueueServices;

G_GNUC_INTERNAL Gr8WaylandActivationQueue *
gr8_wayland_activation_queue_new (MetaWaylandActivation                    *activation,
                                   const Gr8WaylandActivationQueueServices *services);
G_GNUC_INTERNAL void
gr8_wayland_activation_queue_free (Gr8WaylandActivationQueue *queue);
G_GNUC_INTERNAL void
gr8_wayland_activation_queue_request (Gr8WaylandActivationQueue *queue,
                                       MetaWindow                *window,
                                       const char                *token);
G_GNUC_INTERNAL void
gr8_wayland_activation_queue_drain (Gr8WaylandActivationQueue *queue,
                                     MetaWindow                *window);

static void
on_window_mapped_notify (MetaWindow                *window,
                         GParamSpec                *pspec,
                         Gr8WaylandActivationQueue *queue)
{
  gr8_wayland_activation_queue_drain (queue, window);
}

static void
on_window_unmanaged (MetaWindow                *window,
                     Gr8WaylandActivationQueue *queue)
{
  gr8_wayland_activation_queue_drain (queue, window);
}

static void
connect_pending_window (MetaWindow                *window,
                        Gr8WaylandActivationQueue *queue)
{
  g_signal_connect (window, "notify::mapped",
                    G_CALLBACK (on_window_mapped_notify), queue);
  g_signal_connect (window, "unmanaged",
                    G_CALLBACK (on_window_unmanaged), queue);
}

static void
disconnect_pending_window (MetaWindow                *window,
                           Gr8WaylandActivationQueue *queue)
{
  g_signal_handlers_disconnect_by_data (window, queue);
}

static const Gr8WaylandActivationQueueServices queue_services = {
  .dispatch = maybe_activate,
  .connect = connect_pending_window,
  .disconnect = disconnect_pending_window,
};

static void
activation_activate (struct wl_client   *client,
                     struct wl_resource *resource,
                     const char         *token_str,
                     struct wl_resource *surface_resource)
{
  MetaWaylandActivation *activation = wl_resource_get_user_data (resource);
  MetaWaylandSurface *surface = wl_resource_get_user_data (surface_resource);
  MetaWindow *window = meta_wayland_surface_get_window (surface);

  gr8_wayland_activation_queue_request (activation->pending_activations,
                                         window, token_str);
}

static const struct xdg_activation_v1_interface activation_interface = {
  activation_destroy,
  activation_get_activation_token,
  activation_activate,
};

static void
bind_activation (struct wl_client *client,
                 void             *data,
                 uint32_t          version,
                 uint32_t          id)
{
  MetaWaylandCompositor *compositor = data;
  MetaWaylandActivation *activation = compositor->activation;
  struct wl_resource *resource;

  resource = wl_resource_create (client, &xdg_activation_v1_interface,
                                 MIN (version, META_XDG_ACTIVATION_V1_VERSION),
                                 id);
  wl_resource_set_implementation (resource, &activation_interface,
                                  activation, unbind_resource);
  wl_resource_set_user_data (resource, activation);
  wl_list_insert (&activation->resource_list,
                  wl_resource_get_link (resource));
}

void
meta_wayland_activation_finalize (MetaWaylandCompositor *compositor)
{
  g_clear_pointer (&compositor->activation->tokens,
                   gr8_wayland_activation_tokens_free);
  g_clear_pointer (&compositor->activation->pending_activations,
                   gr8_wayland_activation_queue_free);
  g_clear_pointer (&compositor->activation, g_free);
}

void
meta_wayland_activation_init (MetaWaylandCompositor *compositor)
{
  MetaWaylandActivation *activation;

  activation = g_new0 (MetaWaylandActivation, 1);
  activation->compositor = compositor;
  wl_list_init (&activation->resource_list);
  wl_list_init (&activation->token_list);

  activation->tokens = gr8_wayland_activation_tokens_new ();

  activation->pending_activations =
    gr8_wayland_activation_queue_new (activation, &queue_services);

  wl_global_create (compositor->wayland_display,
                    &xdg_activation_v1_interface,
                    META_XDG_ACTIVATION_V1_VERSION,
                    compositor, bind_activation);

  compositor->activation = activation;
}
