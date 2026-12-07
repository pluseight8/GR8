/*
 * Copyright (C) 2022 Red Hat Inc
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

#include "compositor/compositor-private.h"
#include "core/window-private.h"
#include "mtk/mtk.h"
#include "mtk/mtk-x11.h"
#include "x11/meta-sync-counter.h"
#include "x11/meta-x11-display-private.h"
#include "x11/window-x11-private.h"

typedef enum
{
  GR8_X11_SYNC_ACKNOWLEDGED,
  GR8_X11_SYNC_TIMED_OUT,
  GR8_X11_SYNC_RETIRED,
} Gr8X11SyncCompletion;

typedef enum
{
  GR8_X11_SYNC_NO_FRAME,
  GR8_X11_SYNC_DRAW_FRAME,
  GR8_X11_SYNC_DRAW_FRAME_IMMEDIATELY,
} Gr8X11FrameFeedback;

typedef struct
{
  guint32 low;
  gint32 high;
  gboolean extended;
} Gr8X11SyncWire;

#pragma GCC visibility push(hidden)
Gr8X11SyncRequest *gr8_x11_sync_request_new (void);
Gr8X11SyncRequest *gr8_x11_sync_request_ref (Gr8X11SyncRequest *request);
void gr8_x11_sync_request_unref (Gr8X11SyncRequest *request);
gboolean gr8_x11_sync_request_has_timeout (Gr8X11SyncRequest *request);
gboolean gr8_x11_sync_request_is_live (Gr8X11SyncRequest *request);
void gr8_x11_sync_request_set_extended (Gr8X11SyncRequest *request,
                                        gboolean           extended);
void gr8_x11_sync_request_seed (Gr8X11SyncRequest *request,
                                gint32             high,
                                guint32            low);
gboolean gr8_x11_sync_request_is_extended (Gr8X11SyncRequest *request);
gboolean gr8_x11_sync_request_is_waiting (Gr8X11SyncRequest *request);
gboolean gr8_x11_sync_request_prepare (Gr8X11SyncRequest *request,
                                       Gr8X11SyncWire    *wire);
Gr8X11FrameFeedback gr8_x11_sync_request_begin_update (Gr8X11SyncRequest *request,
                                                       gint32             high,
                                                       guint32            low,
                                                       gint64            *serial);
void gr8_x11_sync_request_end_update (Gr8X11SyncRequest *request,
                                      gint64             serial,
                                      gboolean         (* remove) (guint));
void gr8_x11_sync_request_arm (Gr8X11SyncRequest *request,
                               MetaSyncCounter   *sync_counter,
                               guint            (* schedule) (MetaSyncCounter *));
gboolean gr8_x11_sync_request_finish (Gr8X11SyncRequest    *request,
                                      Gr8X11SyncCompletion  completion,
                                      gboolean            (* remove) (guint));
#pragma GCC visibility pop

G_DEFINE_AUTOPTR_CLEANUP_FUNC (Gr8X11SyncRequest, gr8_x11_sync_request_unref);

/* Copy of the frame-feedback.rs payload, borrowed for one native effect. */
typedef struct
{
  uint64_t sync_request_serial;
  int64_t frame_counter;
  int64_t frame_drawn_time;
} FrameData;

typedef enum
{
  GR8_X11_FEEDBACK_AFTER_PAINT,
  GR8_X11_FEEDBACK_COMPLETE,
  GR8_X11_FEEDBACK_INCOMPLETE,
} Gr8X11FeedbackDelivery;

typedef enum
{
  GR8_X11_FEEDBACK_DRAWN,
  GR8_X11_FEEDBACK_TIMINGS,
} Gr8X11FeedbackMessage;

typedef struct
{
  Gr8X11SyncRequest *request;
  MetaWindow *window;
  Window xwindow;
  Gr8X11FeedbackDelivery delivery;
  int64_t frame_counter;
  float refresh_rate;
  int64_t presentation_time;
} FeedbackDispatch;

typedef struct
{
  int64_t (* now) (FeedbackDispatch *);
  void (* send) (FeedbackDispatch *, Gr8X11FeedbackMessage, const FrameData *);
} Gr8X11FeedbackServices;

#pragma GCC visibility push(hidden)
void gr8_x11_frame_feedback_queue (Gr8X11SyncRequest *request);
void gr8_x11_frame_feedback_assign (Gr8X11SyncRequest *request,
                                    gint64             counter);
gint64 gr8_x11_frame_feedback_last_drawn (Gr8X11SyncRequest *request);
void gr8_x11_frame_feedback_dispatch (Gr8X11SyncRequest            *request,
                                      Gr8X11FeedbackDelivery       delivery,
                                      gint64                       counter,
                                      FeedbackDispatch             *dispatch,
                                      const Gr8X11FeedbackServices *services);
#pragma GCC visibility pop

void
meta_sync_counter_init (MetaSyncCounter *sync_counter,
                        MetaWindow      *window,
                        Window           xwindow)
{
  sync_counter->window = window;
  sync_counter->xwindow = xwindow;
  sync_counter->pending_request = gr8_x11_sync_request_new ();
}

void
meta_sync_counter_clear (MetaSyncCounter *sync_counter)
{
  gr8_x11_sync_request_finish (sync_counter->pending_request,
                               GR8_X11_SYNC_RETIRED, mtk_source_remove);
  meta_sync_counter_destroy_sync_alarm (sync_counter);
  g_clear_pointer (&sync_counter->pending_request, gr8_x11_sync_request_unref);
  sync_counter->window = NULL;
  sync_counter->xwindow = None;
}

void
meta_sync_counter_set_counter (MetaSyncCounter *sync_counter,
                               XSyncCounter     counter,
                               gboolean         extended)
{
  meta_sync_counter_destroy_sync_alarm (sync_counter);
  sync_counter->sync_request_counter = None;

  sync_counter->sync_request_counter = counter;
  gr8_x11_sync_request_set_extended (sync_counter->pending_request, extended);

  if (sync_counter->sync_request_counter != None)
    {
      meta_topic (META_DEBUG_X11,
                  "Window has _NET_WM_SYNC_REQUEST_COUNTER 0x%lx (extended=%s)",
                  sync_counter->sync_request_counter,
                  meta_sync_counter_is_extended (sync_counter) ? "true" : "false");
    }

  if (meta_sync_counter_is_extended (sync_counter))
    meta_sync_counter_create_sync_alarm (sync_counter);
}

void
meta_sync_counter_create_sync_alarm (MetaSyncCounter *sync_counter)
{
  MetaWindow *window = sync_counter->window;
  MetaX11Display *x11_display = window->display->x11_display;
  XSyncAlarmAttributes values;
  XSyncValue init;

  if (sync_counter->sync_request_counter == None ||
      sync_counter->sync_request_alarm != None)
    return;

  mtk_x11_error_trap_push (x11_display->xdisplay);

  /* In the new (extended style), the counter value is initialized by
   * the client before mapping the window. In the old style, we're
   * responsible for setting the initial value of the counter.
   */
  if (meta_sync_counter_is_extended (sync_counter))
    {
      if (!XSyncQueryCounter (x11_display->xdisplay,
                              sync_counter->sync_request_counter,
                              &init))
        {
          mtk_x11_error_trap_pop (x11_display->xdisplay);
          sync_counter->sync_request_counter = None;
          return;
        }

      gr8_x11_sync_request_seed (sync_counter->pending_request,
                                 XSyncValueHigh32 (init),
                                 XSyncValueLow32 (init));
    }
  else
    {
      XSyncIntToValue (&init, 0);
      XSyncSetCounter (x11_display->xdisplay,
                       sync_counter->sync_request_counter, init);
      gr8_x11_sync_request_seed (sync_counter->pending_request, 0, 0);
    }

  values.trigger.counter = sync_counter->sync_request_counter;
  values.trigger.test_type = XSyncPositiveComparison;

  /* Initialize to one greater than the current value */
  values.trigger.value_type = XSyncRelative;
  XSyncIntToValue (&values.trigger.wait_value, 1);

  /* After triggering, increment test_value by this until
   * until the test condition is false */
  XSyncIntToValue (&values.delta, 1);

  /* we want events (on by default anyway) */
  values.events = True;

  sync_counter->sync_request_alarm = XSyncCreateAlarm (x11_display->xdisplay,
                                                       XSyncCACounter |
                                                       XSyncCAValueType |
                                                       XSyncCAValue |
                                                       XSyncCATestType |
                                                       XSyncCADelta |
                                                       XSyncCAEvents,
                                                       &values);

  if (mtk_x11_error_trap_pop_with_return (x11_display->xdisplay) == Success)
    {
      meta_x11_display_register_sync_alarm (x11_display,
                                            sync_counter->sync_request_alarm,
                                            sync_counter);
    }
  else
    {
      sync_counter->sync_request_alarm = None;
      sync_counter->sync_request_counter = None;
    }
}

void
meta_sync_counter_destroy_sync_alarm (MetaSyncCounter *sync_counter)
{
  MetaWindow *window = sync_counter->window;
  MetaX11Display *x11_display = window->display->x11_display;

  if (sync_counter->sync_request_alarm == None)
    return;

  /* Remove the routing entry before destroying the native alarm. */
  meta_x11_display_unregister_sync_alarm (x11_display,
                                          sync_counter->sync_request_alarm);
  XSyncDestroyAlarm (x11_display->xdisplay,
                     sync_counter->sync_request_alarm);
  sync_counter->sync_request_alarm = None;
}

static void
sync_request_timeout (gpointer data)
{
  MetaSyncCounter *sync_counter = data;
  MetaWindow *window;
  MetaDisplay *display;

  if (!gr8_x11_sync_request_finish (sync_counter->pending_request,
                                   GR8_X11_SYNC_TIMED_OUT, mtk_source_remove))
    return;

  window = g_object_ref (sync_counter->window);
  display = g_object_ref (window->display);

  meta_compositor_sync_updates_frozen (display->compositor, window);

  if (!window->unmanaging && !display->closing)
    {
      MetaWindowDrag *window_drag =
        meta_compositor_get_current_window_drag (display->compositor);

      if (window_drag &&
          window == meta_window_drag_get_window (window_drag) &&
          meta_grab_op_is_resizing (meta_window_drag_get_grab_op (window_drag)))
        meta_window_x11_check_update_resize (window);
    }

  g_object_unref (window);
  g_object_unref (display);
}

static guint
schedule_sync_request_timeout (MetaSyncCounter *sync_counter)
{
  guint id = mtk_timeout_add_once (1000, sync_request_timeout, sync_counter);

  mtk_source_set_name_by_id (id, "[mutter] sync_request_timeout");
  return id;
}

void
meta_sync_counter_send_request (MetaSyncCounter *sync_counter)
{
  MetaWindow *window = sync_counter->window;
  MetaX11Display *x11_display = window->display->x11_display;
  XClientMessageEvent ev = { 0, };
  Gr8X11SyncWire wire;

  if (sync_counter->sync_request_counter == None ||
      sync_counter->sync_request_alarm == None ||
      !gr8_x11_sync_request_prepare (sync_counter->pending_request, &wire))
    return;

  ev.type = ClientMessage;
  ev.window = sync_counter->xwindow;
  ev.message_type = x11_display->atom_WM_PROTOCOLS;
  ev.format = 32;
  ev.data.l[0] = x11_display->atom__NET_WM_SYNC_REQUEST;
  /* FIXME: meta_display_get_current_time() is bad, but since calls
   * come from meta_window_move_resize_internal (which in turn come
   * from all over), I'm not sure what we can do to fix it.  Do we
   * want to use _roundtrip, though?
   */
  ev.data.l[1] = meta_display_get_current_time (window->display);
  ev.data.l[2] = wire.low;
  ev.data.l[3] = wire.high;
  ev.data.l[4] = wire.extended;

  /* We don't need to trap errors here as we are already
   * inside an error_trap_push()/pop() pair.
   */
  XSendEvent (x11_display->xdisplay,
	      sync_counter->xwindow, False, 0, (XEvent*) &ev);

  /* We give the window 1 sec to respond to _NET_WM_SYNC_REQUEST;
   * if this time expires, we consider the window unresponsive
   * and resize it unsynchronized.
   */
  gr8_x11_sync_request_arm (sync_counter->pending_request,
                            sync_counter, schedule_sync_request_timeout);

  meta_compositor_sync_updates_frozen (window->display->compositor, window);
}

void
meta_sync_counter_update (MetaSyncCounter *sync_counter,
                          XSyncValue        counter_value)
{
  g_autoptr (MetaWindow) window = g_object_ref (sync_counter->window);
  g_autoptr (Gr8X11SyncRequest) request =
    gr8_x11_sync_request_ref (sync_counter->pending_request);
  Gr8X11FrameFeedback feedback;
  gint64 serial;

  COGL_TRACE_BEGIN_SCOPED (MetaWindowSyncRequestCounter, "Meta::SyncCounter::update()");

  feedback = gr8_x11_sync_request_begin_update (request,
                                              XSyncValueHigh32 (counter_value),
                                              XSyncValueLow32 (counter_value),
                                              &serial);
  meta_compositor_sync_updates_frozen (window->display->compositor, window);

  /* Thaw emits signals that can unmanage the window or free its frame.
   * Only the independently retained request can validate the counter. */
  if (!gr8_x11_sync_request_is_live (request) || window->unmanaging)
    return;

  gr8_x11_sync_request_end_update (request, serial, mtk_source_remove);

  if (feedback != GR8_X11_SYNC_NO_FRAME)
    {
      meta_sync_counter_queue_frame_drawn (sync_counter);
      meta_compositor_queue_frame_drawn (window->display->compositor, window,
                                         feedback == GR8_X11_SYNC_DRAW_FRAME_IMMEDIATELY);
    }

#ifdef HAVE_PROFILER
  if (G_UNLIKELY (cogl_is_tracing_enabled ()))
    {
      g_autofree char *description = NULL;

      description =
        g_strdup_printf ("sync request serial: %" G_GINT64_FORMAT ", "
                         "needs frame drawn: %s",
                         serial,
                         feedback != GR8_X11_SYNC_NO_FRAME ? "yes" : "no");
      COGL_TRACE_DESCRIBE (MetaWindowSyncRequestCounter, description);
    }
#endif
}

gboolean
meta_sync_counter_is_extended (MetaSyncCounter *sync_counter)
{
  return gr8_x11_sync_request_is_extended (sync_counter->pending_request);
}

gboolean
meta_sync_counter_is_waiting (MetaSyncCounter *sync_counter)
{
  return gr8_x11_sync_request_is_waiting (sync_counter->pending_request);
}

gboolean
meta_sync_counter_is_waiting_response (MetaSyncCounter *sync_counter)
{
  return sync_counter->pending_request &&
         gr8_x11_sync_request_has_timeout (sync_counter->pending_request);
}

static void
do_send_frame_drawn (FeedbackDispatch *dispatch,
                     const FrameData  *frame)
{
  MetaDisplay *display = meta_window_get_display (dispatch->window);
  Display *xdisplay = meta_x11_display_get_xdisplay (display->x11_display);
  XClientMessageEvent ev = { 0, };

  COGL_TRACE_BEGIN_SCOPED (MetaWindowActorX11FrameDrawn,
                           "Meta::SyncCounter::do_send_frame_drawn()");

  ev.type = ClientMessage;
  ev.window = dispatch->xwindow;
  ev.message_type = display->x11_display->atom__NET_WM_FRAME_DRAWN;
  ev.format = 32;
  ev.data.l[0] = frame->sync_request_serial & G_GUINT64_CONSTANT (0xffffffff);
  ev.data.l[1] = frame->sync_request_serial >> 32;
  ev.data.l[2] = frame->frame_drawn_time & G_GUINT64_CONSTANT (0xffffffff);
  ev.data.l[3] = frame->frame_drawn_time >> 32;

  mtk_x11_error_trap_push (xdisplay);
  XSendEvent (xdisplay, ev.window, False, 0, (XEvent *) &ev);
  XFlush (xdisplay);
  mtk_x11_error_trap_pop (xdisplay);

#ifdef HAVE_PROFILER
  if (G_UNLIKELY (cogl_is_tracing_enabled ()))
    {
      g_autofree char *description = NULL;

      description = g_strdup_printf ("frame drawn time: %" G_GINT64_FORMAT ", "
                                     "sync request serial: %" G_GINT64_FORMAT,
                                     frame->frame_drawn_time,
                                     frame->sync_request_serial);
      COGL_TRACE_DESCRIBE (MetaWindowActorX11FrameDrawn,
                           description);
    }
#endif
}

static void
do_send_frame_timings (FeedbackDispatch *dispatch,
                       const FrameData  *frame,
                       int               refresh_interval,
                       int64_t           presentation_time)
{
  MetaDisplay *display = meta_window_get_display (dispatch->window);
  Display *xdisplay = meta_x11_display_get_xdisplay (display->x11_display);
  XClientMessageEvent ev = { 0, };

  COGL_TRACE_BEGIN_SCOPED (MetaWindowActorX11FrameTimings,
                           "Meta::SyncCounter::do_send_frame_timings()");

  ev.type = ClientMessage;
  ev.window = dispatch->xwindow;
  ev.message_type = display->x11_display->atom__NET_WM_FRAME_TIMINGS;
  ev.format = 32;
  ev.data.l[0] = frame->sync_request_serial & G_GUINT64_CONSTANT (0xffffffff);
  ev.data.l[1] = frame->sync_request_serial >> 32;

  if (presentation_time != 0)
    {
      MetaCompositor *compositor = display->compositor;
      int64_t presentation_time_server, presentation_time_offset;

      presentation_time_server =
        meta_compositor_monotonic_to_high_res_xserver_time (compositor,
                                                            presentation_time);
      presentation_time_offset = presentation_time_server - frame->frame_drawn_time;
      if (presentation_time_offset == 0)
        presentation_time_offset = 1;

      if ((int32_t) presentation_time_offset == presentation_time_offset)
        ev.data.l[2] = presentation_time_offset;
    }

  ev.data.l[3] = refresh_interval;
  ev.data.l[4] = 1000 * META_SYNC_DELAY;

  mtk_x11_error_trap_push (xdisplay);
  XSendEvent (xdisplay, ev.window, False, 0, (XEvent *) &ev);
  XFlush (xdisplay);
  mtk_x11_error_trap_pop (xdisplay);

#ifdef HAVE_PROFILER
  if (G_UNLIKELY (cogl_is_tracing_enabled ()))
    {
      g_autofree char *description = NULL;

      description =
        g_strdup_printf ("refresh interval: %d, "
                         "presentation time: %" G_GINT64_FORMAT ", "
                         "sync request serial: %" G_GINT64_FORMAT,
                         refresh_interval,
                         frame->sync_request_serial,
                         presentation_time);
      COGL_TRACE_DESCRIBE (MetaWindowActorX11FrameTimings, description);
    }
#endif
}

static int64_t
read_frame_time (FeedbackDispatch *dispatch)
{
  MetaDisplay *display = meta_window_get_display (dispatch->window);

  return meta_compositor_monotonic_to_high_res_xserver_time (
    display->compositor, g_get_monotonic_time ());
}

static void
send_frame_feedback (FeedbackDispatch       *dispatch,
                     Gr8X11FeedbackMessage   message,
                     const FrameData        *frame)
{
  int refresh_interval = 0;

  if (message == GR8_X11_FEEDBACK_DRAWN)
    {
      do_send_frame_drawn (dispatch, frame);
      return;
    }

  if (dispatch->delivery == GR8_X11_FEEDBACK_COMPLETE)
    {
      if (G_UNLIKELY (frame->frame_drawn_time == 0))
        g_warning ("%s: Frame has assigned frame counter but no frame drawn time",
                   dispatch->window->desc);
      if (!gr8_x11_sync_request_is_live (dispatch->request))
        return;

      if (G_UNLIKELY (frame->frame_counter < dispatch->frame_counter))
        g_debug ("%s: frame_complete callback never occurred for frame %" G_GINT64_FORMAT,
                 dispatch->window->desc, frame->frame_counter);
      if (!gr8_x11_sync_request_is_live (dispatch->request))
        return;

      /* A refresh rate of zero means unknown. */
      if (dispatch->refresh_rate >= 1.0)
        refresh_interval = (int) (0.5 + 1000000 / dispatch->refresh_rate);
    }

  do_send_frame_timings (dispatch, frame, refresh_interval,
                         dispatch->presentation_time);
}

static const Gr8X11FeedbackServices feedback_services = {
  .now = read_frame_time,
  .send = send_frame_feedback,
};

static void
dispatch_frame_feedback (MetaSyncCounter        *sync_counter,
                         Gr8X11FeedbackDelivery  delivery,
                         ClutterFrameInfo       *frame_info,
                         int64_t                 presentation_time)
{
  FeedbackDispatch dispatch = {
    .request = sync_counter->pending_request,
    .window = sync_counter->window,
    .xwindow = sync_counter->xwindow,
    .delivery = delivery,
    .frame_counter = frame_info ? frame_info->global_frame_counter : 0,
    .refresh_rate = frame_info ? frame_info->refresh_rate : 0,
    .presentation_time = presentation_time,
  };
  gr8_x11_frame_feedback_dispatch (dispatch.request, delivery, dispatch.frame_counter,
                                   &dispatch, &feedback_services);
}

int64_t
meta_sync_counter_get_frame_drawn_time (MetaSyncCounter *sync_counter)
{
  return gr8_x11_frame_feedback_last_drawn (sync_counter->pending_request);
}

void
meta_sync_counter_queue_frame_drawn (MetaSyncCounter *sync_counter)
{
  gr8_x11_frame_feedback_queue (sync_counter->pending_request);
}

void
meta_sync_counter_assign_counter_to_frames (MetaSyncCounter *sync_counter,
                                            int64_t          counter)
{
  gr8_x11_frame_feedback_assign (sync_counter->pending_request, counter);
}

void
meta_sync_counter_complete_frame (MetaSyncCounter  *sync_counter,
                                  ClutterFrameInfo *frame_info,
                                  int64_t           presentation_time)
{
  dispatch_frame_feedback (sync_counter, GR8_X11_FEEDBACK_COMPLETE,
                           frame_info, presentation_time);
}

void
meta_sync_counter_finish_incomplete (MetaSyncCounter *sync_counter)
{
  dispatch_frame_feedback (sync_counter, GR8_X11_FEEDBACK_INCOMPLETE, NULL, 0);
}

void
meta_sync_counter_send_frame_drawn (MetaSyncCounter *sync_counter)
{
  dispatch_frame_feedback (sync_counter, GR8_X11_FEEDBACK_AFTER_PAINT, NULL, 0);
}
