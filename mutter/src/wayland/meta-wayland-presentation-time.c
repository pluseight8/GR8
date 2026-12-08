/*
 * presentation-time protocol
 *
 * Copyright (C) 2020 Ivan Molodetskikh <yalterz@gmail.com>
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

#include "compositor/meta-surface-actor-wayland.h"
#include "wayland/meta-wayland-cursor-surface.h"
#include "wayland/meta-wayland-presentation-time-private.h"
#include "wayland/meta-wayland-private.h"
#include "wayland/meta-wayland-surface-private.h"
#include "wayland/meta-wayland-outputs.h"
#include "wayland/meta-wayland-versions.h"

#include "presentation-time-server-protocol.h"

static void
wp_presentation_feedback_destructor (struct wl_resource *resource)
{
  MetaWaylandPresentationFeedback *feedback =
    wl_resource_get_user_data (resource);

  wl_list_remove (&feedback->link);
  g_clear_object (&feedback->surface);
  g_free (feedback);
}

static void
wp_presentation_destroy (struct wl_client   *client,
                         struct wl_resource *resource)
{
  wl_resource_destroy (resource);
}

static void
wp_presentation_feedback (struct wl_client   *client,
                          struct wl_resource *resource,
                          struct wl_resource *surface_resource,
                          uint32_t            callback_id)
{
  MetaWaylandSurface *surface = wl_resource_get_user_data (surface_resource);
  MetaWaylandSurfaceState *pending;
  MetaWaylandPresentationFeedback *feedback;

  feedback = g_new0 (MetaWaylandPresentationFeedback, 1);
  wl_list_init (&feedback->link);
  feedback->resource = wl_resource_create (client,
                                           &wp_presentation_feedback_interface,
                                           wl_resource_get_version (resource),
                                           callback_id);
  wl_resource_set_implementation (feedback->resource,
                                  NULL,
                                  feedback,
                                  wp_presentation_feedback_destructor);

  if (surface == NULL)
    {
      g_warn_if_reached ();
      meta_wayland_presentation_feedback_discard (feedback);
      return;
    }

  pending = meta_wayland_surface_get_pending_state (surface);
  wl_list_insert (&pending->presentation_feedback_list, &feedback->link);

  feedback->surface = g_object_ref (surface);
}

static const struct wp_presentation_interface
meta_wayland_presentation_interface = {
  wp_presentation_destroy,
  wp_presentation_feedback,
};

static void
wp_presentation_bind (struct wl_client *client,
                      void             *data,
                      uint32_t          version,
                      uint32_t          id)
{
  struct wl_resource *resource;

  resource = wl_resource_create (client,
                                 &wp_presentation_interface,
                                 version,
                                 id);
  wl_resource_set_implementation (resource,
                                  &meta_wayland_presentation_interface,
                                  NULL,
                                  NULL);

  /* Presentation timestamps in Mutter are guaranteed to be CLOCK_MONOTONIC. */
  wp_presentation_send_clock_id (resource, CLOCK_MONOTONIC);
}

static struct wl_list *
meta_wayland_presentation_time_ensure_feedbacks (MetaWaylandPresentationTime *presentation_time,
                                                 ClutterStageView            *stage_view,
                                                 int64_t                      view_frame_counter);

static void
on_after_paint (ClutterStage          *stage,
                ClutterStageView      *stage_view,
                ClutterFrame          *frame,
                MetaWaylandCompositor *compositor)
{
  struct wl_list *feedbacks;
  GList *l;

  feedbacks =
    meta_wayland_presentation_time_ensure_feedbacks (&compositor->presentation_time,
                                                     stage_view, frame->frame_count);

  l = compositor->presentation_time.feedback_surfaces;
  while (l)
    {
      GList *l_cur = l;
      MetaWaylandSurface *surface = l->data;
      MetaSurfaceActor *actor;

      l = l->next;

      actor = meta_wayland_surface_get_actor (surface);
      if (!actor)
        continue;

      if (!meta_surface_actor_wayland_is_view_primary (actor,
                                                       stage_view))
        continue;

      if (!wl_list_empty (&surface->presentation_time.feedback_list))
        {
          /* Add feedbacks to the list to be fired on presentation. */
          wl_list_insert_list (feedbacks,
                               &surface->presentation_time.feedback_list);
          wl_list_init (&surface->presentation_time.feedback_list);
        }

      compositor->presentation_time.feedback_surfaces =
        g_list_delete_link (compositor->presentation_time.feedback_surfaces,
                            l_cur);
    }
}

static void
destroy_feedback_list (gpointer data)
{
  struct wl_list *feedbacks = data;

  while (!wl_list_empty (feedbacks))
    {
      MetaWaylandPresentationFeedback *feedback =
        wl_container_of (feedbacks->next, feedback, link);

      meta_wayland_presentation_feedback_discard (feedback);
    }

  g_free (feedbacks);
}

static void
on_monitors_changed (MetaMonitorManager    *manager,
                     MetaWaylandCompositor *compositor)
{
  /* All ClutterStageViews were re-created, so clear our map. */
  g_hash_table_remove_all (compositor->presentation_time.feedbacks);
}

void
meta_wayland_presentation_time_finalize (MetaWaylandCompositor *compositor)
{
  MetaBackend *backend = meta_context_get_backend (compositor->context);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);

  g_hash_table_destroy (compositor->presentation_time.feedbacks);

  g_signal_handlers_disconnect_by_func (monitor_manager, on_monitors_changed,
                                        compositor);
  g_signal_handlers_disconnect_by_func (monitor_manager, on_after_paint,
                                        compositor);
}

void
meta_wayland_init_presentation_time (MetaWaylandCompositor *compositor)
{
  MetaContext *context = compositor->context;
  MetaBackend *backend = meta_context_get_backend (context);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  ClutterActor *stage = meta_backend_get_stage (backend);

  compositor->presentation_time.feedbacks =
    g_hash_table_new_full (NULL, NULL, NULL,
                           (GDestroyNotify) g_hash_table_destroy);

  g_signal_connect (monitor_manager, "monitors-changed-internal",
                    G_CALLBACK (on_monitors_changed), compositor);

  g_signal_connect (stage, "after-paint",
                    G_CALLBACK (on_after_paint), compositor);

  if (wl_global_create (compositor->wayland_display,
                        &wp_presentation_interface,
                        META_WP_PRESENTATION_VERSION,
                        NULL,
                        wp_presentation_bind) == NULL)
    g_error ("Failed to register a global wp_presentation object");
}

void
meta_wayland_presentation_feedback_discard (MetaWaylandPresentationFeedback *feedback)
{
  wp_presentation_feedback_send_discarded (feedback->resource);
  wl_resource_destroy (feedback->resource);
}

typedef struct
{
  const MetaWaylandOutput *output;
  int64_t view_frame_counter;
  int64_t time_us;
  uint32_t drm_sequence;
  uint32_t flags;
  float refresh_rate;
  int protocol_version;
  gboolean variable_refresh_rate;
} Gr8PresentationFrame;

typedef struct
{
  uint32_t seconds_hi, seconds_lo, nanoseconds;
  uint32_t refresh_ns, sequence_hi, sequence_lo, flags;
  gboolean invalid_vsync_sequence;
} Gr8PresentedFrame;

G_STATIC_ASSERT (CLUTTER_FRAME_INFO_FLAG_HW_CLOCK == (1 << 0));
G_STATIC_ASSERT (CLUTTER_FRAME_INFO_FLAG_ZERO_COPY == (1 << 1));
G_STATIC_ASSERT (CLUTTER_FRAME_INFO_FLAG_VSYNC == (1 << 2));
G_STATIC_ASSERT (WP_PRESENTATION_FEEDBACK_KIND_VSYNC == (1 << 0));
G_STATIC_ASSERT (WP_PRESENTATION_FEEDBACK_KIND_HW_CLOCK == (1 << 1));
G_STATIC_ASSERT (WP_PRESENTATION_FEEDBACK_KIND_HW_COMPLETION == (1 << 2));
G_STATIC_ASSERT (WP_PRESENTATION_FEEDBACK_KIND_ZERO_COPY == (1 << 3));

G_GNUC_INTERNAL Gr8PresentedFrame gr8_presentation_frame (gpointer                    state,
                                                           const Gr8PresentationFrame *frame);

void
meta_wayland_presentation_feedback_present (MetaWaylandPresentationFeedback *feedback,
                                            ClutterFrameInfo                *frame_info,
                                            MetaWaylandOutput               *output)
{
  MetaWaylandSurface *surface = feedback->surface;
  const GList *l;
  MetaMonitorMode *mode;
  Gr8PresentationFrame frame;
  Gr8PresentedFrame presented;

  if (output == NULL)
    {
      g_warning ("Output is NULL while sending presentation feedback");
      meta_wayland_presentation_feedback_discard (feedback);
      return;
    }

  mode = meta_wayland_output_get_monitor_mode (output);
  frame = (Gr8PresentationFrame) {
    .output = output,
    .view_frame_counter = frame_info->view_frame_counter,
    .time_us = frame_info->presentation_time,
    .drm_sequence = frame_info->sequence,
    .flags = frame_info->flags,
    .refresh_rate = frame_info->refresh_rate,
    .protocol_version = wl_resource_get_version (feedback->resource),
    .variable_refresh_rate = meta_monitor_mode_get_refresh_rate_mode (mode) ==
                             META_CRTC_REFRESH_RATE_MODE_VARIABLE,
  };
  presented = gr8_presentation_frame (surface->presentation_time.sequence, &frame);
  if (presented.invalid_vsync_sequence)
    g_warning_once ("Invalid sequence for VSYNC frame info");

  for (l = meta_wayland_output_get_resources (output); l; l = l->next)
    {
      struct wl_resource *output_resource = l->data;

      if (feedback->resource->client == output_resource->client)
        {
          wp_presentation_feedback_send_sync_output (feedback->resource,
                                                     output_resource);
        }
    }

  wp_presentation_feedback_send_presented (feedback->resource,
                                           presented.seconds_hi,
                                           presented.seconds_lo,
                                           presented.nanoseconds,
                                           presented.refresh_ns,
                                           presented.sequence_hi,
                                           presented.sequence_lo,
                                           presented.flags);

  wl_resource_destroy (feedback->resource);
}

static struct wl_list *
meta_wayland_presentation_time_ensure_feedbacks (MetaWaylandPresentationTime *presentation_time,
                                                 ClutterStageView            *stage_view,
                                                 int64_t                      view_frame_counter)
{
  GHashTable *hash_table;
  struct wl_list *list;

  hash_table = g_hash_table_lookup (presentation_time->feedbacks, stage_view);
  if (!hash_table)
    {
      hash_table = g_hash_table_new_full (g_int64_hash, g_int64_equal, g_free,
                                          destroy_feedback_list);
      g_hash_table_insert (presentation_time->feedbacks, stage_view, hash_table);
    }

  list = g_hash_table_lookup (hash_table, &view_frame_counter);
  if (!list)
    {
      int64_t *key;

      key = g_new (int64_t, 1);
      *key = view_frame_counter;
      list = g_new0 (struct wl_list, 1);
      wl_list_init (list);
      g_hash_table_insert (hash_table, key, list);
    }

  return list;
}

static MetaWaylandOutput *
get_output_for_stage_view (MetaWaylandCompositor *compositor,
                           ClutterStageView      *stage_view)
{
  MetaCrtc *crtc;
  MetaOutput *output;
  MetaMonitor *monitor;

  crtc = meta_renderer_view_get_crtc (META_RENDERER_VIEW (stage_view));

  /*
   * All outputs occupy the same region of the screen, as their contents are
   * the same, so pick the first one.
   */
  output = meta_crtc_get_outputs (crtc)->data;

  monitor = meta_output_get_monitor (output);
  return g_hash_table_lookup (compositor->outputs,
                              meta_monitor_get_spec (monitor));
}

void
meta_wayland_presentation_time_present_feedbacks (MetaWaylandCompositor *compositor,
                                                  ClutterStageView      *stage_view,
                                                  ClutterFrameInfo      *frame_info)
{
  struct wl_list *feedbacks;
  GHashTable *hash_table;
  GHashTableIter iter;
  int64_t *key;

  hash_table = g_hash_table_lookup (compositor->presentation_time.feedbacks,
                                    stage_view);
  if (!hash_table)
    return;

  g_hash_table_iter_init (&iter, hash_table);
  while (g_hash_table_iter_next (&iter, (gpointer *) &key, (gpointer *)&feedbacks))
    {
      MetaWaylandPresentationFeedback *feedback, *next;

      if (*key > frame_info->view_frame_counter)
        continue;

      if (*key == frame_info->view_frame_counter)
        {
          MetaWaylandOutput *output;

          output = get_output_for_stage_view (compositor, stage_view);
          wl_list_for_each_safe (feedback, next, feedbacks, link)
            {
              meta_wayland_presentation_feedback_present (feedback,
                                                          frame_info,
                                                          output);
            }
        }

      /* This discards feedbacks for older frames which were never presented */
      g_hash_table_iter_remove (&iter);
    }

  g_hash_table_remove (hash_table, &frame_info->view_frame_counter);
}

void
meta_wayland_presentation_time_cursor_painted (MetaWaylandPresentationTime *presentation_time,
                                               ClutterStageView            *stage_view,
                                               int64_t                      view_frame_counter,
                                               MetaWaylandCursorSurface    *cursor_surface)
{
  MetaWaylandSurfaceRole *role = META_WAYLAND_SURFACE_ROLE (cursor_surface);
  MetaWaylandSurface *surface = meta_wayland_surface_role_get_surface (role);
  struct wl_list *feedbacks;

  if (wl_list_empty (&surface->presentation_time.feedback_list))
    return;

  /* Add new feedbacks. */
  feedbacks =
    meta_wayland_presentation_time_ensure_feedbacks (presentation_time,
                                                     stage_view,
                                                     view_frame_counter);
  wl_list_insert_list (feedbacks,
                       &surface->presentation_time.feedback_list);
  wl_list_init (&surface->presentation_time.feedback_list);
}
