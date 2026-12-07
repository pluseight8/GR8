/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/*
 * Copyright (C) 2001 Havoc Pennington
 * Copyright (C) 2002, 2003, 2004 Red Hat, Inc.
 * Copyright (C) 2003, 2004 Rob Adams
 * Copyright (C) 2004-2006 Elijah Newren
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

/**
 * MetaDisplay:
 *
 * Mutter display representation
 *
 * The display is represented as a #MetaDisplay struct.
 */

#include "config.h"

#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "backends/meta-backend-private.h"
#include "backends/meta-cursor-xcursor.h"
#include "backends/meta-cursor-tracker-private.h"
#include "backends/meta-input-capture.h"
#include "backends/meta-input-device-private.h"
#include "backends/meta-input-mapper-private.h"
#include "backends/meta-stage-private.h"
#include "compositor/compositor-private.h"
#include "compositor/meta-compositor-native.h"
#include "compositor/meta-compositor-server.h"
#include "cogl/cogl.h"
#include "core/bell.h"
#include "core/boxes-private.h"
#include "core/display-private.h"
#include "core/events.h"
#include "core/keybindings-private.h"
#include "core/meta-clipboard-manager.h"
#include "core/meta-workspace-manager-private.h"
#include "core/util-private.h"
#include "core/window-private.h"
#include "core/workspace-private.h"
#include "meta/compositor.h"
#include "meta/main.h"
#include "meta/meta-backend.h"
#include "meta/meta-enum-types.h"
#include "meta/meta-sound-player.h"
#include "meta/prefs.h"

#include "wayland/meta-wayland.h"
#include "wayland/meta-wayland-input-device.h"
#include "wayland/meta-wayland-private.h"
#include "wayland/meta-wayland-tablet-seat.h"
#include "wayland/meta-wayland-tablet-pad.h"
#include "wayland/meta-wayland-tablet-manager.h"
#include "wayland/meta-wayland-touch.h"


#ifdef HAVE_XWAYLAND
#include "meta/meta-x11-group.h"
#include "x11/meta-startup-notification-x11.h"
#include "x11/meta-x11-display-private.h"
#include "x11/window-x11.h"
#include "x11/xprops.h"
#include "wayland/meta-xwayland-private.h"
#endif

#include "backends/native/meta-backend-native.h"

typedef struct
{
  MetaDisplay *display;
  int queue_idx;
} MetaQueueRunData;

typedef struct
{
  gsize storage[4];
} Gr8DisplayWindowQueues;

G_STATIC_ASSERT (META_N_QUEUE_TYPES == 2);

#pragma GCC visibility push(hidden)
void gr8_display_window_queues_init (Gr8DisplayWindowQueues *state);
void gr8_display_window_queues_finalize (const Gr8DisplayWindowQueues *state);
void gr8_display_window_queue_prepend (const Gr8DisplayWindowQueues *state,
                                       guint                         index,
                                       MetaDisplay                  *display,
                                       MetaLaters                   *laters,
                                       MetaWindow                   *window,
                                       guint                      (* register_later) (MetaDisplay *, MetaLaters *, guint));
void gr8_display_window_queue_remove (const Gr8DisplayWindowQueues *state,
                                      guint                         index,
                                      MetaLaters                   *laters,
                                      MetaWindow                   *window,
                                      void                       (* cancel) (MetaLaters *, guint));
GList * gr8_display_window_queue_take (const Gr8DisplayWindowQueues *state,
                                       guint                         index);
void gr8_display_window_queues_cancel (const Gr8DisplayWindowQueues *state,
                                       MetaLaters                   *laters,
                                       void                       (* cancel) (MetaLaters *, guint));
#pragma GCC visibility pop

/* Rust initializes and drops the opaque state in this aligned storage. */
typedef struct
{
  guint64 storage[3];
} Gr8DisplayFocusState;

#pragma GCC visibility push(hidden)
void gr8_display_focus_state_init (Gr8DisplayFocusState *state);
void gr8_display_focus_state_finalize (Gr8DisplayFocusState *state);
guint64 gr8_display_focus_state_generation (const Gr8DisplayFocusState *state);
gboolean gr8_display_focus_state_begin (const Gr8DisplayFocusState *state,
                                       guint64                    *generation,
                                       gpointer                    context,
                                       void                     (* stop) (gpointer));
MetaWindow * gr8_display_focus_state_get_window (const Gr8DisplayFocusState *state);
void gr8_display_focus_state_set_window (const Gr8DisplayFocusState *state,
                                         MetaWindow                 *window);
gboolean gr8_display_focus_state_take_notification (const Gr8DisplayFocusState *state);
#pragma GCC visibility pop

typedef struct
{
  gsize storage[3];
} Gr8PointerRest;

typedef struct
{
  int x;
  int y;
} Gr8PointerPosition;

typedef struct
{
  guint (* attach) (GSourceFunc, gpointer, GDestroyNotify);
  gboolean (* remove) (guint);
  GDesktopFocusMode (* mode) (void);
  gboolean (* unmanaging) (MetaWindow *);
  Gr8PointerPosition (* position) (MetaDisplay *);
  gboolean (* has_pointer) (MetaWindow *);
  void (* focus) (MetaDisplay *, MetaWindow *);
} Gr8PointerRestServices;

static const Gr8PointerRestServices pointer_rest_services;

#pragma GCC visibility push(hidden)
void gr8_pointer_rest_init (Gr8PointerRest               *timer,
                            const Gr8PointerRestServices *services);
void gr8_pointer_rest_queue (const Gr8PointerRest *timer,
                             MetaDisplay          *display,
                             MetaWindow           *window,
                             int                   x,
                             int                   y);
void gr8_pointer_rest_shutdown (const Gr8PointerRest *timer);
#pragma GCC visibility pop

typedef struct
{
  guint32 private_storage[2];
} Gr8DisplayTimestamps;

__attribute__ ((visibility ("hidden")))
void gr8_display_timestamps_init (Gr8DisplayTimestamps *times,
                                  guint32               timestamp);
__attribute__ ((visibility ("hidden")))
guint32 gr8_display_timestamps_last_focus (const Gr8DisplayTimestamps *times);
__attribute__ ((visibility ("hidden")))
guint32 gr8_display_timestamps_last_user (const Gr8DisplayTimestamps *times);
__attribute__ ((visibility ("hidden")))
void gr8_display_timestamps_set_focus (Gr8DisplayTimestamps *times,
                                       guint32               timestamp);
__attribute__ ((visibility ("hidden")))
void gr8_display_timestamps_set_user (Gr8DisplayTimestamps *times,
                                      guint32               timestamp);
__attribute__ ((visibility ("hidden")))
void gr8_display_timestamps_note_user (Gr8DisplayTimestamps *times,
                                       guint32               timestamp);

/* Rust initializes and drops the opaque state in this aligned storage. */
typedef struct
{
  gpointer storage[2];
} Gr8DisplayAutoraise;

#pragma GCC visibility push(hidden)
void gr8_display_autoraise_init (Gr8DisplayAutoraise *state);
void gr8_display_autoraise_finalize (Gr8DisplayAutoraise *state);
void gr8_display_autoraise_replace (const Gr8DisplayAutoraise *state,
                                   gpointer                    target,
                                   guint                     (* schedule) (gpointer),
                                   gboolean                  (* remove) (guint));
void gr8_display_autoraise_cancel (const Gr8DisplayAutoraise *state,
                                  gboolean                  (* remove) (guint));
gboolean gr8_display_autoraise_matches (const Gr8DisplayAutoraise *state,
                                       gpointer                    target);
gboolean gr8_display_autoraise_consume (const Gr8DisplayAutoraise *state,
                                       guint                       id,
                                       gpointer                    target);
#pragma GCC visibility pop

typedef struct
{
  gsize storage[2];
} Gr8ObservedWindow;

typedef struct
{
  MetaWindow *window;
  gulong handler;
} Gr8ObservedTarget;

#pragma GCC visibility push(hidden)
void gr8_observed_window_init (Gr8ObservedWindow *state);
void gr8_observed_window_finalize (Gr8ObservedWindow *state);
MetaWindow * gr8_observed_window_get (const Gr8ObservedWindow *state);
void gr8_observed_window_set (const Gr8ObservedWindow *state,
                              MetaWindow              *window,
                              gulong                   handler);
Gr8ObservedTarget gr8_observed_window_take (const Gr8ObservedWindow *state);
#pragma GCC visibility pop

typedef struct
{
  gsize storage[5];
} Gr8StickyMouseFocus;

typedef struct
{
  gboolean has_target;
  float distance;
} Gr8StickyMouseFocusStatus;

#pragma GCC visibility push(hidden)
void gr8_sticky_mouse_focus_init (Gr8StickyMouseFocus *state);
void gr8_sticky_mouse_focus_finalize (Gr8StickyMouseFocus *state);
Gr8ObservedWindow * gr8_sticky_mouse_focus_target (Gr8StickyMouseFocus *state);
Gr8StickyMouseFocusStatus gr8_sticky_mouse_focus_status (const Gr8StickyMouseFocus *state);
void gr8_sticky_mouse_focus_start (const Gr8StickyMouseFocus *state,
                                   graphene_point_t          position);
gboolean gr8_sticky_mouse_focus_motion (const Gr8StickyMouseFocus *state,
                                        graphene_point_t          position,
                                        float                  (* distance) (const graphene_point_t *,
                                                                              const graphene_point_t *,
                                                                              float *, float *));
void gr8_sticky_mouse_focus_queue_idle (const Gr8StickyMouseFocus *state,
                                        GSourceFunc               callback,
                                        gpointer                  display);
void gr8_sticky_mouse_focus_cancel_idle (const Gr8StickyMouseFocus *state);
void gr8_sticky_mouse_focus_finish_idle (const Gr8StickyMouseFocus *state);
void gr8_sticky_mouse_focus_shutdown (const Gr8StickyMouseFocus *state);
#pragma GCC visibility pop

typedef struct
{
  guint storage[2];
} Gr8DisplayRepaintLaters;

typedef enum
{
  GR8_REPAINT_WORK_AREA,
  GR8_REPAINT_FULLSCREEN,
} Gr8DisplayRepaintPhase;

#pragma GCC visibility push(hidden)
void gr8_display_repaint_laters_init (Gr8DisplayRepaintLaters *state);
void gr8_display_repaint_laters_finalize (Gr8DisplayRepaintLaters *state);
gboolean gr8_display_repaint_laters_queue (const Gr8DisplayRepaintLaters *state,
                                            Gr8DisplayRepaintPhase         phase,
                                            MetaDisplay                   *display,
                                            guint                        (* schedule) (MetaDisplay *));
void gr8_display_repaint_laters_consume (const Gr8DisplayRepaintLaters *state,
                                         Gr8DisplayRepaintPhase        phase);
void gr8_display_repaint_laters_cancel (const Gr8DisplayRepaintLaters *state,
                                        MetaLaters                    *laters,
                                        void                         (* remove) (MetaLaters *, guint));
#pragma GCC visibility pop

typedef struct _Gr8DisplayPendingPings Gr8DisplayPendingPings;

typedef struct
{
  guint (* schedule) (guint       timeout,
                      GSourceFunc callback,
                      gpointer    data);
  gboolean (* remove) (guint id);
  gpointer (* retain) (gpointer object);
  void (* release) (gpointer object);
  void (* finish) (MetaWindow *window,
                   guint32     serial,
                   gboolean    alive);
} Gr8DisplayPingServices;

typedef struct
{
  MetaWindow *window;
  guint32 serial;
} Gr8DisplayPingConflict;

#pragma GCC visibility push(hidden)
Gr8DisplayPendingPings *gr8_display_pings_new (MetaDisplay                 *display,
                                               const Gr8DisplayPingServices *services);
void gr8_display_pings_free (Gr8DisplayPendingPings *owner);
Gr8DisplayPingConflict gr8_display_pings_begin (Gr8DisplayPendingPings *owner,
                                                MetaWindow             *window,
                                                guint32                 serial,
                                                guint                   timeout);
void gr8_display_pings_pong (Gr8DisplayPendingPings *owner,
                             guint32                 serial);
void gr8_display_pings_remove_window (Gr8DisplayPendingPings *owner,
                                      MetaWindow             *window);
#pragma GCC visibility pop

typedef struct _Gr8DisplayWindowStamps Gr8DisplayWindowStamps;
typedef struct _Gr8DisplayWaylandWindows Gr8DisplayWaylandWindows;
typedef struct
{
  guint32 storage[1];
} Gr8DisplayWindowSequence;

typedef GSList *(* Gr8PrependWaylandWindows) (MetaWindow *const  *windows,
                                              gsize               n_windows,
                                              GSList             *list,
                                              MetaListWindowsFlags flags);

#pragma GCC visibility push(hidden)
void gr8_display_window_sequence_init (Gr8DisplayWindowSequence *sequence);
guint32 gr8_display_window_sequence_allocate (const Gr8DisplayWindowSequence *sequence);
guint64 gr8_capture_window_id_allocate (guint32 (*random) (void));
Gr8DisplayWindowStamps *gr8_display_window_stamps_new (void);
void gr8_display_window_stamps_free (Gr8DisplayWindowStamps *stamps);
MetaWindow *gr8_display_window_stamps_lookup (const Gr8DisplayWindowStamps *stamps,
                                               guint64                       stamp);
gboolean gr8_display_window_stamps_register (const Gr8DisplayWindowStamps *stamps,
                                             guint64                       stamp,
                                             MetaWindow                   *window);
gboolean gr8_display_window_stamps_unregister (const Gr8DisplayWindowStamps *stamps,
                                               guint64                       stamp);
Gr8DisplayWaylandWindows *gr8_display_wayland_windows_new (void);
void gr8_display_wayland_windows_free (Gr8DisplayWaylandWindows *members);
void gr8_display_wayland_windows_register (const Gr8DisplayWaylandWindows *members,
                                            MetaWindow                     *window);
void gr8_display_wayland_windows_unregister (const Gr8DisplayWaylandWindows *members,
                                              MetaWindow                     *window);
GSList *gr8_display_wayland_windows_prepend (const Gr8DisplayWaylandWindows *members,
                                             GSList                        *list,
                                             MetaListWindowsFlags           flags,
                                             Gr8PrependWaylandWindows       prepend);
#pragma GCC visibility pop

typedef struct _MetaDisplayPrivate
{
  MetaContext *context;

  Gr8DisplayWindowQueues window_queues;

  gboolean enable_input_capture;

  Gr8DisplayFocusState focus_state;
  Gr8DisplayTimestamps timestamps;
  Gr8PointerRest pointer_rest;

  Gr8DisplayAutoraise autoraise;
  Gr8DisplayRepaintLaters repaint_laters;
  Gr8DisplayPendingPings *pending_pings;
  Gr8DisplayWindowStamps *window_stamps;
  Gr8DisplayWaylandWindows *wayland_windows;
  Gr8DisplayWindowSequence window_sequence;

  Gr8ObservedWindow pointer_window;
  Gr8ObservedWindow focus_on_grab_dismissed;

  Gr8StickyMouseFocus mouse_focus;
} MetaDisplayPrivate;

G_DEFINE_TYPE_WITH_PRIVATE (MetaDisplay, meta_display, G_TYPE_OBJECT)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaDisplay, g_object_unref)

/* Signals */
enum
{
  X11_DISPLAY_SETUP,
  X11_DISPLAY_OPENED,
  X11_DISPLAY_CLOSING,
  OVERLAY_KEY,
  ACCELERATOR_ACTIVATED,
  ACCELERATOR_DEACTIVATED,
  MODIFIERS_ACCELERATOR_ACTIVATED,
  FOCUS_WINDOW,
  WINDOW_CREATED,
  WINDOW_DEMANDS_ATTENTION,
  WINDOW_MARKED_URGENT,
  GRAB_OP_BEGIN,
  GRAB_OP_END,
  SHOW_RESIZE_POPUP,
  SHOW_PAD_OSD,
  SHOW_OSD,
  PAD_MODE_SWITCH,
  WINDOW_ENTERED_MONITOR,
  WINDOW_LEFT_MONITOR,
  WORKSPACE_ADDED,
  WORKSPACE_REMOVED,
  WORKSPACE_SWITCHED,
  ACTIVE_WORKSPACE_CHANGED,
  IN_FULLSCREEN_CHANGED,
  SHOWING_DESKTOP_CHANGED,
  RESTACKED,
  WORKAREAS_CHANGED,
  CLOSING,
  INIT_XSERVER,
  WINDOW_VISIBILITY_UPDATED,
  LAST_SIGNAL
};

enum
{
  PROP_0,

  PROP_COMPOSITOR_MODIFIERS,
  PROP_FOCUS_WINDOW,

  N_PROPS
};

static GParamSpec *obj_props[N_PROPS];

static guint display_signals [LAST_SIGNAL] = { 0 };

static void on_monitors_changed_internal (MetaMonitorManager *monitor_manager,
                                          MetaDisplay        *display);

static void    prefs_changed_callback    (MetaPreference pref,
                                          void          *data);

static int mru_cmp (gconstpointer a,
                    gconstpointer b);

static void meta_display_unmanage_windows (MetaDisplay *display,
                                           guint32      timestamp);

static void
meta_display_show_osd (MetaDisplay *display,
                       gint         monitor_idx,
                       const gchar *icon_name,
                       const gchar *message);

static void on_is_grabbed_changed (ClutterStage *stage,
                                   GParamSpec   *pspec,
                                   MetaDisplay  *display);

static void clear_sticky_mouse_focus (MetaDisplay *display);

static MetaBackend *
backend_from_display (MetaDisplay *display)
{
  MetaContext *context = meta_display_get_context (display);

  return meta_context_get_backend (context);
}

static MetaWaylandCompositor *
wayland_compositor_from_display (MetaDisplay *display)
{
  MetaContext *context = meta_display_get_context (display);

  return meta_context_get_wayland_compositor (context);
}

static void
meta_display_get_property(GObject         *object,
                          guint            prop_id,
                          GValue          *value,
                          GParamSpec      *pspec)
{
  MetaDisplay *display = META_DISPLAY (object);

  switch (prop_id)
    {
    case PROP_COMPOSITOR_MODIFIERS:
      g_value_set_flags (value, meta_display_get_compositor_modifiers (display));
      break;
    case PROP_FOCUS_WINDOW:
      g_value_set_object (value, meta_display_get_focus_window (display));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_display_set_property(GObject         *object,
                          guint            prop_id,
                          const GValue    *value,
                          GParamSpec      *pspec)
{
  switch (prop_id)
    {
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_display_finalize (GObject *object)
{
  MetaDisplay *display = META_DISPLAY (object);
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  meta_display_free_events (display);
  gr8_pointer_rest_shutdown (&priv->pointer_rest);
  meta_display_remove_autoraise_callback (display);
  gr8_display_autoraise_finalize (&priv->autoraise);
  gr8_sticky_mouse_focus_finalize (&priv->mouse_focus);
  gr8_display_repaint_laters_finalize (&priv->repaint_laters);
  g_clear_pointer (&priv->pending_pings, gr8_display_pings_free);
  g_clear_pointer (&priv->wayland_windows, gr8_display_wayland_windows_free);
  g_clear_pointer (&priv->window_stamps, gr8_display_window_stamps_free);
  gr8_observed_window_finalize (&priv->pointer_window);
  gr8_observed_window_finalize (&priv->focus_on_grab_dismissed);
  gr8_display_focus_state_finalize (&priv->focus_state);
  gr8_display_window_queues_finalize (&priv->window_queues);
  G_OBJECT_CLASS (meta_display_parent_class)->finalize (object);
}

static void
meta_display_class_init (MetaDisplayClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);

  object_class->get_property = meta_display_get_property;
  object_class->set_property = meta_display_set_property;
  object_class->finalize = meta_display_finalize;

  display_signals[X11_DISPLAY_SETUP] =
    g_signal_new ("x11-display-setup",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  display_signals[X11_DISPLAY_OPENED] =
    g_signal_new ("x11-display-opened",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  display_signals[X11_DISPLAY_CLOSING] =
    g_signal_new ("x11-display-closing",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  display_signals[OVERLAY_KEY] =
    g_signal_new ("overlay-key",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  display_signals[ACCELERATOR_ACTIVATED] =
    g_signal_new ("accelerator-activated",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 3, G_TYPE_UINT, CLUTTER_TYPE_INPUT_DEVICE, G_TYPE_UINT);

  display_signals[ACCELERATOR_DEACTIVATED] =
    g_signal_new ("accelerator-deactivated",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 3, G_TYPE_UINT, CLUTTER_TYPE_INPUT_DEVICE, G_TYPE_UINT);

  /**
   * MetaDisplay::modifiers-accelerator-activated:
   * @display: the #MetaDisplay instance
   *
   * The ::modifiers-accelerator-activated signal will be emitted when
   * a special modifiers-only keybinding is activated.
   */
  display_signals[MODIFIERS_ACCELERATOR_ACTIVATED] =
    g_signal_new ("modifiers-accelerator-activated",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  display_signals[FOCUS_WINDOW] =
    g_signal_new ("focus-window",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 2, META_TYPE_WINDOW, G_TYPE_INT64);

  display_signals[WINDOW_CREATED] =
    g_signal_new ("window-created",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 1, META_TYPE_WINDOW);

  display_signals[WINDOW_DEMANDS_ATTENTION] =
    g_signal_new ("window-demands-attention",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 1, META_TYPE_WINDOW);

  display_signals[WINDOW_MARKED_URGENT] =
    g_signal_new ("window-marked-urgent",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 1,
                  META_TYPE_WINDOW);

  display_signals[GRAB_OP_BEGIN] =
    g_signal_new ("grab-op-begin",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 3,
                  META_TYPE_WINDOW,
                  META_TYPE_GRAB_OP,
                  CLUTTER_TYPE_SPRITE);

  display_signals[GRAB_OP_END] =
    g_signal_new ("grab-op-end",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 2,
                  META_TYPE_WINDOW,
                  META_TYPE_GRAB_OP);

  display_signals[SHOW_RESIZE_POPUP] =
    g_signal_new ("show-resize-popup",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  g_signal_accumulator_true_handled,
                  NULL, NULL,
                  G_TYPE_BOOLEAN, 4,
                  G_TYPE_BOOLEAN, MTK_TYPE_RECTANGLE, G_TYPE_INT, G_TYPE_INT);

  /**
   * MetaDisplay::show-pad-osd:
   * @display: the #MetaDisplay instance
   * @pad: the pad device
   * @settings: the pad device settings
   * @layout_path: path to the layout image
   * @edition_mode: Whether the OSD should be shown in edition mode
   * @monitor_idx: Monitor to show the OSD on
   *
   * Requests the pad button mapping OSD to be shown.
   *
   * Returns: (transfer none) (nullable): The OSD actor
   */
  display_signals[SHOW_PAD_OSD] =
    g_signal_new ("show-pad-osd",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  CLUTTER_TYPE_ACTOR, 5, CLUTTER_TYPE_INPUT_DEVICE,
                  G_TYPE_SETTINGS, G_TYPE_STRING, G_TYPE_BOOLEAN, G_TYPE_INT);

  display_signals[SHOW_OSD] =
    g_signal_new ("show-osd",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 3, G_TYPE_INT, G_TYPE_STRING, G_TYPE_STRING);

  display_signals[PAD_MODE_SWITCH] =
    g_signal_new ("pad-mode-switch",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 3, CLUTTER_TYPE_INPUT_DEVICE,
                  G_TYPE_UINT, G_TYPE_UINT);

  display_signals[WINDOW_ENTERED_MONITOR] =
    g_signal_new ("window-entered-monitor",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 2,
                  G_TYPE_INT,
                  META_TYPE_WINDOW);

  display_signals[WINDOW_LEFT_MONITOR] =
    g_signal_new ("window-left-monitor",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 2,
                  G_TYPE_INT,
                  META_TYPE_WINDOW);

  display_signals[IN_FULLSCREEN_CHANGED] =
    g_signal_new ("in-fullscreen-changed",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  display_signals[SHOWING_DESKTOP_CHANGED] =
    g_signal_new ("showing-desktop-changed",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  display_signals[RESTACKED] =
    g_signal_new ("restacked",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  display_signals[WORKAREAS_CHANGED] =
    g_signal_new ("workareas-changed",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 0);
  display_signals[CLOSING] =
    g_signal_new ("closing",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  display_signals[INIT_XSERVER] =
    g_signal_new ("init-xserver",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, g_signal_accumulator_first_wins,
                  NULL, NULL,
                  G_TYPE_BOOLEAN, 1, G_TYPE_TASK);

  display_signals[WINDOW_VISIBILITY_UPDATED] =
    g_signal_new ("window-visibility-updated",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 3,
                  G_TYPE_POINTER,
                  G_TYPE_POINTER,
                  G_TYPE_POINTER);

  obj_props[PROP_COMPOSITOR_MODIFIERS] =
    g_param_spec_flags ("compositor-modifiers", NULL, NULL,
                        CLUTTER_TYPE_MODIFIER_TYPE,
                        0,
                        G_PARAM_READABLE | G_PARAM_STATIC_NAME);
  obj_props[PROP_FOCUS_WINDOW] =
    g_param_spec_object ("focus-window", NULL, NULL,
                         META_TYPE_WINDOW,
                         G_PARAM_READABLE | G_PARAM_STATIC_NAME);
  g_object_class_install_properties (object_class, N_PROPS, obj_props);
}


static guint
schedule_ping (guint       timeout,
               GSourceFunc callback,
               gpointer    data)
{
  guint id = mtk_timeout_add (timeout, callback, data);

  mtk_source_set_name_by_id (id, "[mutter] meta_display_ping_timeout");
  return id;
}

static void
finish_ping (MetaWindow *window,
             guint32     serial,
             gboolean    alive)
{
  if (alive)
    {
      meta_topic (META_DEBUG_DISPLAY, "Matching ping found for pong %u", serial);
      meta_window_set_alive (window, TRUE);
      return;
    }

  meta_window_set_alive (window, FALSE);

  /* notify::is-alive may unmanage the window or close the display. */
  if (!window->unmanaging && !window->display->closing)
    meta_window_show_close_dialog (window);

  meta_topic (META_DEBUG_DISPLAY,
              "Ping %u on window %s timed out", serial, window->desc);
}

static const Gr8DisplayPingServices ping_services = {
  .schedule = schedule_ping,
  .remove = mtk_source_remove,
  .retain = g_object_ref,
  .release = g_object_unref,
  .finish = finish_ping,
};

void
meta_display_remove_pending_pings_for_window (MetaDisplay *display,
                                              MetaWindow  *window)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  gr8_display_pings_remove_window (priv->pending_pings, window);
}

static MetaCompositor *
create_compositor (MetaDisplay *display)
{
  MetaBackend *backend = backend_from_display (display);

  if (META_IS_BACKEND_NATIVE (backend))
    return META_COMPOSITOR (meta_compositor_native_new (display, backend));

  g_assert_not_reached ();
}

static void
meta_display_init (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  G_STATIC_ASSERT (META_CURRENT_TIME == 0);
  gr8_display_event_state_init (&display->event_state);
  gr8_display_window_sequence_init (&priv->window_sequence);
  gr8_display_focus_state_init (&priv->focus_state);
  gr8_display_window_queues_init (&priv->window_queues);
  gr8_display_timestamps_init (&priv->timestamps, META_CURRENT_TIME);
  gr8_display_autoraise_init (&priv->autoraise);
  gr8_display_repaint_laters_init (&priv->repaint_laters);
  priv->pending_pings = gr8_display_pings_new (display, &ping_services);
  gr8_pointer_rest_init (&priv->pointer_rest, &pointer_rest_services);
  gr8_observed_window_init (&priv->pointer_window);
  gr8_observed_window_init (&priv->focus_on_grab_dismissed);
  gr8_sticky_mouse_focus_init (&priv->mouse_focus);
}

static void
on_monitor_privacy_screen_changed (MetaDisplay        *display,
                                   MetaLogicalMonitor *logical_monitor,
                                   gboolean            enabled)
{
  meta_display_show_osd (display,
                         logical_monitor->number,
                         enabled ? "screen-privacy-symbolic"
                                 : "screen-privacy-disabled-symbolic",
                         enabled ? _("Privacy Screen Enabled")
                                 : _("Privacy Screen Disabled"));
}

gboolean
meta_display_process_captured_input (MetaDisplay        *display,
                                     const ClutterEvent *event)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  MetaContext *context = priv->context;
  MetaBackend *backend = meta_context_get_backend (context);
  MetaInputCapture *input_capture = meta_backend_get_input_capture (backend);

  if (!priv->enable_input_capture)
    return FALSE;

  /* Check for the cancel key combo, but let the event flow through, so
   * that meta_input_capture_process_event() can account for all press
   * and release events, even the one from the key combo itself.
   */
  meta_display_process_keybinding_event (display,
                                         "cancel-input-capture",
                                         event);

  return meta_input_capture_process_event (input_capture, event);
}

void
meta_display_cancel_input_capture (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  MetaContext *context = priv->context;
  MetaBackend *backend = meta_context_get_backend (context);
  MetaInputCapture *input_capture = meta_backend_get_input_capture (backend);

  meta_input_capture_notify_cancelled (input_capture);
}

static void
enable_input_capture (MetaInputCapture *input_capture,
                      gpointer          user_data)
{
  MetaDisplay *display = META_DISPLAY (user_data);
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  g_return_if_fail (!priv->enable_input_capture);

  priv->enable_input_capture = TRUE;
}

static void
disable_input_capture (MetaInputCapture *input_capture,
                       gpointer          user_data)
{
  MetaDisplay *display = META_DISPLAY (user_data);
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  g_return_if_fail (priv->enable_input_capture);

  priv->enable_input_capture = FALSE;
}

#ifdef HAVE_XWAYLAND
gboolean
meta_display_init_x11_finish (MetaDisplay   *display,
                              GAsyncResult  *result,
                              GError       **error)
{
  MetaX11Display *x11_display;

  g_assert (g_task_get_source_tag (G_TASK (result)) == meta_display_init_x11);

  if (!g_task_propagate_boolean (G_TASK (result), error))
    {
      if (*error == NULL)
        g_set_error (error, G_IO_ERROR, G_IO_ERROR_FAILED, "Unknown error");

      return FALSE;
    }

  if (display->x11_display)
    return TRUE;

  x11_display = meta_x11_display_new (display, error);
  if (!x11_display)
    return FALSE;

  display->x11_display = x11_display;
  g_signal_emit (display, display_signals[X11_DISPLAY_SETUP], 0);

  meta_x11_display_create_guard_window (x11_display);

  if (!display->display_opening)
    g_signal_emit (display, display_signals[X11_DISPLAY_OPENED], 0);

  return TRUE;
}

static void
on_xserver_started (MetaXWaylandManager *manager,
                    GAsyncResult        *result,
                    gpointer             user_data)
{
  g_autoptr (GTask) task = user_data;
  MetaDisplay *display = g_task_get_source_object (task);
  GError *error = NULL;
  gboolean retval = FALSE;

  if (!meta_xwayland_start_xserver_finish (manager, result, &error))
    {
      if (error)
        g_task_return_error (task, error);
      else
        g_task_return_boolean (task, FALSE);

      return;
    }

  g_signal_emit (display, display_signals[INIT_XSERVER], 0, task, &retval);

  if (!retval)
    {
      /* No handlers for this signal, proceed right away */
      g_task_return_boolean (task, TRUE);
    }
}

void
meta_display_init_x11 (MetaDisplay         *display,
                       GCancellable        *cancellable,
                       GAsyncReadyCallback  callback,
                       gpointer             user_data)
{
  g_autoptr (GTask) task = NULL;
  MetaWaylandCompositor *compositor;

  task = g_task_new (display, cancellable, callback, user_data);
  g_task_set_source_tag (task, meta_display_init_x11);

  compositor = wayland_compositor_from_display (display);

  meta_xwayland_start_xserver (&compositor->xwayland_manager,
                               cancellable,
                               (GAsyncReadyCallback) on_xserver_started,
                               g_steal_pointer (&task));
}

static void
on_mandatory_x11_initialized (MetaDisplay  *display,
                              GAsyncResult *result,
                              gpointer      user_data)
{
  g_autoptr (GError) error = NULL;

  if (!meta_display_init_x11_finish (display, result, &error))
    g_critical ("Failed to init X11 display: %s", error->message);
}
#endif /* HAVE_XWAYLAND */

#ifdef HAVE_XWAYLAND
void
meta_display_shutdown_x11 (MetaDisplay *display)
{
  if (!display->x11_display)
    return;

  meta_stack_freeze (display->stack);
  g_signal_emit (display, display_signals[X11_DISPLAY_CLOSING], 0);
  g_object_run_dispose (G_OBJECT (display->x11_display));
  g_clear_object (&display->x11_display);
  meta_stack_thaw (display->stack);
}
#endif

MetaDisplay *
meta_display_new (MetaContext  *context,
                  GVariant     *plugin_options,
                  GError      **error)
{
  MetaBackend *backend = meta_context_get_backend (context);
  ClutterActor *stage = meta_backend_get_stage (backend);
  MetaDisplay *display;
  MetaDisplayPrivate *priv;
  guint32 timestamp = 0;
  MetaMonitorManager *monitor_manager;
  MetaInputCapture *input_capture;

  display = g_object_new (META_TYPE_DISPLAY, NULL);

  priv = meta_display_get_instance_private (display);
  priv->context = context;

  display->closing = 0;
  display->display_opening = TRUE;

  display->workspace_manager = NULL;
#ifdef HAVE_XWAYLAND
  display->x11_display = NULL;
#endif

  display->mouse_mode = TRUE; /* Only relevant for mouse or sloppy focus */

  meta_display_init_keys (display);

  meta_prefs_add_listener (prefs_changed_callback, display);

  /* Get events */
  meta_display_init_events (display);

  priv->window_stamps = gr8_display_window_stamps_new ();
  priv->wayland_windows = gr8_display_wayland_windows_new ();

  monitor_manager = meta_backend_get_monitor_manager (backend);
  g_signal_connect (monitor_manager, "monitors-changed-internal",
                    G_CALLBACK (on_monitors_changed_internal), display);
  g_signal_connect_object (monitor_manager, "monitor-privacy-screen-changed",
                           G_CALLBACK (on_monitor_privacy_screen_changed),
                           display, G_CONNECT_SWAPPED);

  display->pad_action_mapper = meta_pad_action_mapper_new (monitor_manager);
  display->tool_action_mapper = meta_tool_action_mapper_new (backend);
  display->startup_notification = meta_startup_notification_new (display);

  input_capture = meta_backend_get_input_capture (backend);
  meta_input_capture_set_event_router (input_capture,
                                       enable_input_capture,
                                       disable_input_capture,
                                       display);

  display->compositor = create_compositor (display);

  display->stack = meta_stack_new (display);
  display->stack_tracker = meta_stack_tracker_new (display->stack);

  display->workspace_manager = meta_workspace_manager_new (display);

  display->bell = meta_bell_new (display);

  display->selection = meta_selection_new (display);
  meta_clipboard_manager_init (display);


#ifdef HAVE_XWAYLAND
  MetaWaylandCompositor *wayland_compositor =
    wayland_compositor_from_display (display);
  MetaX11DisplayPolicy x11_display_policy;

  meta_xwayland_init_display (&wayland_compositor->xwayland_manager,
                              display);

  x11_display_policy = meta_context_get_x11_display_policy (context);
  if (x11_display_policy == META_X11_DISPLAY_POLICY_MANDATORY)
    {
      meta_display_init_x11 (display, NULL,
                              (GAsyncReadyCallback) on_mandatory_x11_initialized,
                              NULL);
    }
#endif /* HAVE_XWAYLAND */
  timestamp = meta_display_get_current_time_roundtrip (display);


  gr8_display_timestamps_init (&priv->timestamps, timestamp);

  if (!meta_compositor_manage (display->compositor, plugin_options, error))
    {
      g_object_unref (display);
      return NULL;
    }

#ifdef HAVE_XWAYLAND
  if (display->x11_display)
    {
      g_signal_emit (display, display_signals[X11_DISPLAY_OPENED], 0);
      meta_x11_display_restore_active_workspace (display->x11_display);
      meta_x11_display_create_guard_window (display->x11_display);
    }
#endif

  meta_display_unset_input_focus (display, timestamp);

  g_signal_connect (stage, "notify::is-grabbed",
                    G_CALLBACK (on_is_grabbed_changed), display);

  display->sound_player = g_object_new (META_TYPE_SOUND_PLAYER, NULL);

  /* Done opening new display */
  display->display_opening = FALSE;

  return display;
}

static gint
ptrcmp (gconstpointer a, gconstpointer b)
{
  if (a < b)
    return -1;
  else if (a > b)
    return 1;
  else
    return 0;
}

static gboolean
window_matches_list_flags (MetaWindow          *window,
                           MetaListWindowsFlags flags)
{
  return META_IS_WINDOW (window) && !window->unmanaging &&
         (!window->override_redirect || (flags & META_LIST_INCLUDE_OVERRIDE_REDIRECT) != 0);
}

#ifdef HAVE_XWAYLAND
typedef struct
{
  GSList *windows;
  MetaListWindowsFlags flags;
} X11WindowList;

static void
prepend_x_window (gpointer key G_GNUC_UNUSED,
                  gpointer value,
                  gpointer user_data)
{
  MetaWindow *window = value;
  X11WindowList *list = user_data;

  if (window_matches_list_flags (window, list->flags))
    list->windows = g_slist_prepend (list->windows, window);
}
#endif

static GSList *
prepend_wayland_windows (MetaWindow *const   *windows,
                         gsize               n_windows,
                         GSList             *list,
                         MetaListWindowsFlags flags)
{
  for (gsize i = 0; i < n_windows; i++)
    {
      if (window_matches_list_flags (windows[i], flags))
        list = g_slist_prepend (list, windows[i]);
    }

  return list;
}

/**
 * meta_display_list_windows:
 * @display: a #MetaDisplay
 * @flags: options for listing
 *
 * Lists windows for the display, the @flags parameter for
 * now determines whether override-redirect windows will be
 * included.
 *
 * Return value: (transfer container): the list of windows.
 */
GSList*
meta_display_list_windows (MetaDisplay          *display,
                           MetaListWindowsFlags  flags)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  GSList *winlist;
  GSList *prev;
  GSList *tmp;

  winlist = NULL;

#ifdef HAVE_XWAYLAND
  if (display->x11_display)
    {
      X11WindowList list = { winlist, flags };

      meta_x11_display_foreach_x_window (display->x11_display,
                                         prepend_x_window, &list);
      winlist = list.windows;
    }
#endif

  winlist = gr8_display_wayland_windows_prepend (priv->wayland_windows, winlist,
                                                 flags, prepend_wayland_windows);

  /* Uniquify the list, since both frame windows and plain
   * windows are in the hash
   */
  winlist = g_slist_sort (winlist, ptrcmp);

  prev = NULL;
  tmp = winlist;
  while (tmp != NULL)
    {
      GSList *next;

      next = tmp->next;

      if (next &&
          next->data == tmp->data)
        {
          /* Delete tmp from list */

          if (prev)
            prev->next = next;

          if (tmp == winlist)
            winlist = next;

          g_slist_free_1 (tmp);

          /* leave prev unchanged */
        }
      else
        {
          prev = tmp;
        }

      tmp = next;
    }

  if (flags & META_LIST_SORTED)
    winlist = g_slist_sort (winlist, mru_cmp);

  return winlist;
}

void
meta_display_close (MetaDisplay *display,
                    guint32      timestamp)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  MetaBackend *backend = backend_from_display (display);
  ClutterActor *stage = meta_backend_get_stage (backend);
  MetaCompositor *compositor;
  MetaLaters *laters;

  if (display->closing != 0)
    {
      /* The display's already been closed. */
      return;
    }

  display->closing += 1;
  gr8_sticky_mouse_focus_shutdown (&priv->mouse_focus);

  g_signal_emit (display, display_signals[CLOSING], 0);

  meta_display_unmanage_windows (display, timestamp);
  meta_compositor_unmanage (display->compositor);

  meta_prefs_remove_listener (prefs_changed_callback, display);

  meta_display_remove_autoraise_callback (display);

  gr8_pointer_rest_shutdown (&priv->pointer_rest);

  compositor = meta_display_get_compositor (display);
  laters = meta_compositor_get_laters (compositor);
  gr8_display_window_queues_cancel (&priv->window_queues, laters,
                                    meta_laters_remove);
  gr8_display_repaint_laters_cancel (&priv->repaint_laters, laters, meta_laters_remove);

  /* Stop caring about events */
  meta_display_free_events (display);

  g_clear_pointer (&display->stack_tracker,
                   meta_stack_tracker_free);

  g_clear_pointer (&display->compositor, meta_compositor_destroy);
#ifdef HAVE_XWAYLAND
  meta_display_shutdown_x11 (display);
#endif
  g_clear_object (&display->stack);

  /* Must be after all calls to meta_window_unmanage() since they
   * unregister windows
   */
  g_clear_pointer (&priv->wayland_windows, gr8_display_wayland_windows_free);
  g_clear_pointer (&priv->window_stamps, gr8_display_window_stamps_free);

  meta_display_shutdown_keys (display);

  g_signal_handlers_disconnect_by_func (stage, on_is_grabbed_changed, display);

  g_clear_object (&display->bell);
  g_clear_object (&display->startup_notification);
  g_clear_object (&display->workspace_manager);
  g_clear_object (&display->sound_player);

  meta_clipboard_manager_shutdown (display);
  g_clear_object (&display->selection);
  g_clear_object (&display->pad_action_mapper);
}

gboolean
meta_grab_op_is_mouse (MetaGrabOp op)
{
  return (op & META_GRAB_OP_WINDOW_FLAG_KEYBOARD) == 0;
}

gboolean
meta_grab_op_is_resizing (MetaGrabOp op)
{
  return (op & META_GRAB_OP_WINDOW_DIR_MASK) != 0 ||
    (op & META_GRAB_OP_KEYBOARD_RESIZING_UNKNOWN) ==
    META_GRAB_OP_KEYBOARD_RESIZING_UNKNOWN;
}

gboolean
meta_grab_op_is_moving (MetaGrabOp op)
{
  return !meta_grab_op_is_resizing (op);
}

/**
 * meta_display_windows_are_interactable:
 * @op: A #MetaGrabOp
 *
 * Whether windows can be interacted with.
 */
gboolean
meta_display_windows_are_interactable (MetaDisplay *display)
{
  MetaBackend *backend = backend_from_display (display);
  MetaStage *stage = META_STAGE (meta_backend_get_stage (backend));

  if (clutter_stage_get_grab_actor (CLUTTER_STAGE (stage)))
    return FALSE;

  return TRUE;
}

static void
clear_observed_window (Gr8ObservedWindow *state)
{
  Gr8ObservedTarget target = gr8_observed_window_take (state);

  g_clear_signal_handler (&target.handler, target.window);
}

static void
observe_window (Gr8ObservedWindow *state,
                 MetaDisplay       *display,
                 MetaWindow        *window,
                 GCallback          unmanaging)
{
  clear_observed_window (state);

  if (window)
    {
      gulong handler = g_signal_connect (window, "unmanaging",
                                          unmanaging, display);

      gr8_observed_window_set (state, window, handler);
    }
}

static void
on_is_grabbed_changed (ClutterStage *stage,
                       GParamSpec   *pspec,
                       MetaDisplay  *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  MetaWindow *window =
    gr8_observed_window_get (&priv->focus_on_grab_dismissed);

  if (!window)
    return;

  meta_window_focus (window, META_CURRENT_TIME);
  clear_observed_window (&priv->focus_on_grab_dismissed);
}

static void
focus_on_grab_dismissed_unmanaging_cb (MetaWindow  *window,
                                       MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  g_return_if_fail (
    gr8_observed_window_get (&priv->focus_on_grab_dismissed) == window);

  clear_observed_window (&priv->focus_on_grab_dismissed);
}

void
meta_display_queue_focus (MetaDisplay *display,
                          MetaWindow  *window)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  observe_window (&priv->focus_on_grab_dismissed, display, window,
                  G_CALLBACK (focus_on_grab_dismissed_unmanaging_cb));
}

/**
 * meta_display_xserver_time_is_before:
 * @display: a #MetaDisplay
 * @time1: An event timestamp
 * @time2: An event timestamp
 *
 * Xserver time can wraparound, thus comparing two timestamps needs to take
 * this into account. If no wraparound has occurred, this is equivalent to
 *   time1 < time2
 * Otherwise, we need to account for the fact that wraparound can occur
 * and the fact that a timestamp of 0 must be special-cased since it
 * means "older than anything else".
 *
 * Note that this is NOT an equivalent for time1 <= time2; if that's what
 * you need then you'll need to swap the order of the arguments and negate
 * the result.
 */
gboolean
meta_display_xserver_time_is_before (MetaDisplay   *display,
                                     guint32        time1,
                                     guint32        time2)
{
  return XSERVER_TIME_IS_BEFORE(time1, time2);
}

/**
 * meta_display_get_last_user_time:
 * @display: a #MetaDisplay
 *
 * Returns: Timestamp of the last user interaction event with a window
 */
guint32
meta_display_get_last_user_time (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  return gr8_display_timestamps_last_user (&priv->timestamps);
}

void
meta_display_note_user_time (MetaDisplay *display,
                             guint32      timestamp)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  gr8_display_timestamps_note_user (&priv->timestamps, timestamp);
}

/* Get time of current event, or CurrentTime if none. */
guint32
meta_display_get_current_time (MetaDisplay *display)
{
  return gr8_display_event_time (&display->event_state);
}

guint32
meta_display_get_current_time_roundtrip (MetaDisplay *display)
{
  if (!display->x11_display)
    /* Xwayland uses monotonic clock, so lets use it here as well */
    return (guint32) (g_get_monotonic_time () / 1000);
  else
#ifdef HAVE_XWAYLAND
    return meta_x11_display_get_current_time_roundtrip (display->x11_display);
#else
    g_assert_not_reached ();
#endif
}

typedef enum
{
  GR8_AUTORAISE_NONE,
  GR8_AUTORAISE_RAISE,
  GR8_AUTORAISE_POINTER_OUTSIDE,
} Gr8AutoraiseAction;

__attribute__ ((visibility ("hidden")))
Gr8AutoraiseAction gr8_pointer_autoraise (gboolean   on_top,
                                         gboolean (*has_pointer) (gpointer),
                                         gpointer   window);

static gboolean
autoraise_target_has_pointer (gpointer data)
{
  return meta_window_has_pointer (data);
}

static gboolean
window_raise_with_delay_callback (void *data)
{
  g_autoptr (MetaWindow) window = g_object_ref (data);
  MetaDisplay *display = window->display;
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  guint source_id = g_source_get_id (g_main_current_source ());

  if (!gr8_display_autoraise_consume (&priv->autoraise, source_id, window))
    return G_SOURCE_REMOVE;

  switch (gr8_pointer_autoraise (meta_stack_get_top (display->stack) == window,
                                 autoraise_target_has_pointer, window))
    {
    case GR8_AUTORAISE_NONE:
      break;
    case GR8_AUTORAISE_RAISE:
      meta_window_raise (window);
      break;
    case GR8_AUTORAISE_POINTER_OUTSIDE:
      meta_topic (META_DEBUG_FOCUS,
                  "Pointer not inside window, not raising %s",
                  window->desc);
      break;
    }

  return G_SOURCE_REMOVE;
}

static guint
schedule_autoraise (gpointer window)
{
  guint id = mtk_timeout_add_full (G_PRIORITY_DEFAULT,
                                  meta_prefs_get_auto_raise_delay (),
                                  window_raise_with_delay_callback,
                                  window, NULL);
  mtk_source_set_name_by_id (id, "[mutter] window_raise_with_delay_callback");
  return id;
}

void
meta_display_queue_autoraise_callback (MetaDisplay *display,
                                       MetaWindow  *window)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  meta_topic (META_DEBUG_FOCUS,
              "Queuing an autoraise timeout for %s with delay %d",
              window->desc,
              meta_prefs_get_auto_raise_delay ());

  gr8_display_autoraise_replace (&priv->autoraise, window,
                                 schedule_autoraise, mtk_source_remove);
}

static void
meta_window_set_inactive_since (MetaWindow  *window,
                                int64_t      inactive_since_us)
{
  GFile *file = NULL;
  g_autoptr (GFileInfo) file_info = NULL;
  g_autofree char *timestamp = NULL;

  timestamp = g_strdup_printf ("%" G_GINT64_FORMAT, inactive_since_us);

  file = meta_window_get_unit_cgroup (window);
  if (!file)
    return;

  file_info = g_file_info_new ();
  g_file_info_set_attribute_string (file_info,
                                    "xattr::xdg.inactive-since", timestamp);

  if (!g_file_set_attributes_from_info (file, file_info,
                                        G_FILE_QUERY_INFO_NONE,
                                        NULL, NULL))
    return;
}

enum
{
  GR8_FOCUS_TIMESTAMP_ACCEPT,
  GR8_FOCUS_TIMESTAMP_ROUNDTRIP,
  GR8_FOCUS_TIMESTAMP_CLAMP_TO_FOCUS,
  GR8_FOCUS_TIMESTAMP_REJECT,
};

__attribute__ ((visibility ("hidden")))
guint gr8_focus_timestamp_policy (const Gr8DisplayTimestamps *times,
                                  guint32                    *timestamp);

static gboolean
meta_display_timestamp_too_old (MetaDisplay *display,
                                guint32     *timestamp)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  /* FIXME: If Soeren's suggestion in bug 151984 is implemented, it will allow
   * us to sanity check the timestamp here and ensure it doesn't correspond to
   * a future time (though we would want to rename to
   * timestamp_too_old_or_in_future).
   */

  switch (gr8_focus_timestamp_policy (&priv->timestamps, timestamp))
    {
    case GR8_FOCUS_TIMESTAMP_ACCEPT:
    case GR8_FOCUS_TIMESTAMP_CLAMP_TO_FOCUS:
      return FALSE;
    case GR8_FOCUS_TIMESTAMP_ROUNDTRIP:
      *timestamp = meta_display_get_current_time_roundtrip (display);
      return FALSE;
    case GR8_FOCUS_TIMESTAMP_REJECT:
      return TRUE;
    default:
      g_assert_not_reached ();
    }
}

typedef enum
{
  GR8_DISPLAY_FOCUS_BEGIN,
  GR8_DISPLAY_FOCUS_REQUEST_BACKEND,
  GR8_DISPLAY_FOCUS_BLUR,
  GR8_DISPLAY_FOCUS_INSTALL,
  GR8_DISPLAY_FOCUS_PUBLISH,
  GR8_DISPLAY_FOCUS_COMPLETE,
  GR8_DISPLAY_FOCUS_RECOVER,
} Gr8DisplayFocusEffect;

enum
{
  GR8_DISPLAY_FOCUS_DISPLAY_LIVE = 1 << 0,
  GR8_DISPLAY_FOCUS_AVAILABLE = 1 << 1,
  GR8_DISPLAY_FOCUS_SAME_TARGET = 1 << 2,
};

typedef struct
{
  MetaDisplay *display;
  MetaWindow *target;
  MetaWindow *previous;
  guint32 timestamp;
  guint64 generation;
  int closing;
  gboolean was_showing;
  gboolean previous_accounted;
} Gr8DisplayFocus;

__attribute__ ((visibility ("hidden")))
void gr8_apply_display_focus (gpointer                    context,
                              const Gr8DisplayFocusState *state,
                              guint64                    *generation,
                              guint                    (* effect) (gpointer, Gr8DisplayFocusEffect));

guint64
meta_display_get_focus_operation (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  return gr8_display_focus_state_generation (&priv->focus_state);
}

static gboolean
focus_window_is_showing (MetaWindow *window)
{
  return window && !window->unmanaging && window->mapped && !window->hidden;
}

static gboolean
focus_target_is_available (Gr8DisplayFocus *focus)
{
  return !focus->target ||
    (!focus->target->unmanaging &&
     (!focus->was_showing || focus_window_is_showing (focus->target)));
}

static void
finish_previous_focus (Gr8DisplayFocus *focus,
                       gboolean         publish)
{
  MetaWindow *current = meta_display_get_focus_window (focus->display);

  if (!focus->previous || !current ||
      !meta_window_unit_cgroup_equal (focus->previous, current))
    {
      if (focus->previous)
        meta_window_set_inactive_since (focus->previous, g_get_monotonic_time ());
      if (publish && current)
        meta_window_set_inactive_since (current, -1);
    }

  focus->previous_accounted = TRUE;
}

static void
stop_display_focus_emission (gpointer display)
{
  /* A backend can connect after another listener, e.g. when Xwayland starts
   * on demand. The outstanding focus signal can be underneath another one. */
  g_signal_stop_emission (display, display_signals[FOCUS_WINDOW], 0);
}

static guint
apply_display_focus_effect (gpointer              data,
                            Gr8DisplayFocusEffect effect)
{
  Gr8DisplayFocus *focus = data;
  MetaDisplay *display = focus->display;
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  MetaWindow *target = focus->target;
  guint status = 0;

  switch (effect)
    {
    case GR8_DISPLAY_FOCUS_BEGIN:
      {
        if (!focus_target_is_available (focus))
          return 0;

        /* Timestamp validation can roundtrip. Reserve the operation only
         * after that roundtrip and publish its time before reentrant effects. */
        if (meta_display_timestamp_too_old (display, &focus->timestamp) ||
            display->closing != focus->closing ||
            !focus_target_is_available (focus) ||
            !gr8_display_focus_state_begin (&priv->focus_state, &focus->generation,
                                            display, stop_display_focus_emission))
          return 0;

        gr8_display_timestamps_set_focus (&priv->timestamps, focus->timestamp);
        gr8_sticky_mouse_focus_cancel_idle (&priv->mouse_focus);
        break;
      }
    case GR8_DISPLAY_FOCUS_REQUEST_BACKEND:
      g_signal_emit (display, display_signals[FOCUS_WINDOW], 0,
                     target, ms2us (focus->timestamp));
      break;
    case GR8_DISPLAY_FOCUS_BLUR:
      {
        MetaWindow *previous = meta_display_get_focus_window (display);

        if (previous)
          {
            focus->previous = g_object_ref (previous);
            gr8_display_focus_state_set_window (&priv->focus_state, NULL);
            meta_window_set_focused_internal (focus->previous, FALSE);
          }
      }
      break;
    case GR8_DISPLAY_FOCUS_INSTALL:
      gr8_display_focus_state_set_window (&priv->focus_state, target);
      meta_topic (META_DEBUG_FOCUS, "* Focus --> %s", target ? target->desc : "NULL");
      if (target)
        meta_window_set_focused_internal (target, TRUE);
      break;
    case GR8_DISPLAY_FOCUS_PUBLISH:
      if (gr8_display_focus_state_take_notification (&priv->focus_state))
        {
          finish_previous_focus (focus, TRUE);
          g_object_notify_by_pspec (G_OBJECT (display), obj_props[PROP_FOCUS_WINDOW]);
        }
      break;
    case GR8_DISPLAY_FOCUS_COMPLETE:
      if (!target || !meta_display_is_autoraise_target (display, target))
        meta_display_remove_autoraise_callback (display);
      break;
    case GR8_DISPLAY_FOCUS_RECOVER:
      {
        MetaWindow *current = meta_display_get_focus_window (display);

        /* The backend has already seen the rejected target. Resend the live
         * previous window or explicitly clear backend focus. */
        if (focus_window_is_showing (current))
          meta_display_set_input_focus (display, current, focus->timestamp);
        else if (focus_window_is_showing (focus->previous))
          meta_display_set_input_focus (display, focus->previous, focus->timestamp);
        else
          meta_display_unset_input_focus (display, focus->timestamp);
      }
      break;
    }

  if (display->closing == focus->closing)
    status |= GR8_DISPLAY_FOCUS_DISPLAY_LIVE;
  if (focus_target_is_available (focus))
    status |= GR8_DISPLAY_FOCUS_AVAILABLE;
  if (meta_display_get_focus_window (display) == target)
    status |= GR8_DISPLAY_FOCUS_SAME_TARGET;
  return status;
}

void
meta_display_set_input_focus (MetaDisplay *display,
                              MetaWindow  *window,
                              guint32      timestamp)
{
  g_autoptr (GObject) hold_display = g_object_ref (G_OBJECT (display));
  g_autoptr (MetaWindow) hold_target = window ? g_object_ref (window) : NULL;
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  Gr8DisplayFocus focus = {
    .display = META_DISPLAY (hold_display),
    .target = hold_target,
    .timestamp = timestamp,
    .closing = display->closing,
    .was_showing = focus_window_is_showing (window),
  };

  gr8_apply_display_focus (&focus, &priv->focus_state, &focus.generation,
                           apply_display_focus_effect);
  if (focus.previous && !focus.previous_accounted && display->closing == focus.closing)
    finish_previous_focus (&focus, FALSE);
  g_clear_object (&focus.previous);
}

void
meta_display_unset_input_focus (MetaDisplay *display,
                                guint32      timestamp)
{
  meta_display_set_input_focus (display, NULL, timestamp);
}

void
meta_display_register_wayland_window (MetaDisplay *display,
                                      MetaWindow  *window)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  gr8_display_wayland_windows_register (priv->wayland_windows, window);
}

void
meta_display_unregister_wayland_window (MetaDisplay *display,
                                        MetaWindow  *window)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  gr8_display_wayland_windows_unregister (priv->wayland_windows, window);
}

MetaWindow*
meta_display_lookup_stamp (MetaDisplay *display,
                           guint64       stamp)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  return gr8_display_window_stamps_lookup (priv->window_stamps, stamp);
}

void
meta_display_register_stamp (MetaDisplay *display,
                             guint64      stamp,
                             MetaWindow  *window)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  if (!gr8_display_window_stamps_register (priv->window_stamps, stamp, window))
    g_return_if_reached ();
}

void
meta_display_unregister_stamp (MetaDisplay *display,
                               guint64      stamp)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  if (!gr8_display_window_stamps_unregister (priv->window_stamps, stamp))
    g_return_if_reached ();
}

MetaWindow*
meta_display_lookup_stack_id (MetaDisplay *display,
                              guint64      stack_id)
{
#ifdef HAVE_XWAYLAND
  if (META_STACK_ID_IS_X11 (stack_id))
    {
      if (!display->x11_display)
        return NULL;
      return meta_x11_display_lookup_x_window (display->x11_display,
                                               (Window)stack_id);
    }
#endif
  return meta_display_lookup_stamp (display, stack_id);
}

/* We return a pointer into a ring of static buffers. This is to make
 * using this function for debug-logging convenient and avoid temporary
 * strings that must be freed. */
const char *
meta_display_describe_stack_id (MetaDisplay *display,
                                guint64      stack_id)
{
  /* 0x<64-bit: 16 characters> (<10 characters of title>)\0' */
  static char buffer[5][32];
  MetaWindow *window;
  static int pos = 0;
  char *result;
  const char *title;

  result = buffer[pos];
  pos = (pos + 1) % 5;

  window = meta_display_lookup_stack_id (display, stack_id);
  title = window ? meta_window_get_title (window) : NULL;

  if (title)
    snprintf (result, sizeof(buffer[0]), "%#" G_GINT64_MODIFIER "x (%.10s)", stack_id, title);
  else
    snprintf (result, sizeof(buffer[0]), "%#" G_GINT64_MODIFIER "x", stack_id);

  return result;
}

typedef struct
{
  MetaDisplay *display;
  MetaWindow *window;
} Gr8WindowCreation;

__attribute__ ((visibility ("hidden")))
void gr8_window_publish_creation (Gr8WindowCreation *creation,
                                  gboolean (* emit_created) (Gr8WindowCreation *),
                                  void (* emit_attention) (Gr8WindowCreation *));

static gboolean
emit_window_created (Gr8WindowCreation *creation)
{
  g_signal_emit (creation->display, display_signals[WINDOW_CREATED], 0, creation->window);

  return creation->window->wm_state_demands_attention;
}

static void
emit_creation_attention (Gr8WindowCreation *creation)
{
  g_signal_emit_by_name (creation->display, "window-demands-attention", creation->window);
}

void
meta_display_notify_window_created (MetaDisplay *display,
                                    MetaWindow  *window)
{
  g_autoptr (GObject) hold_display = g_object_ref (G_OBJECT (display));
  g_autoptr (MetaWindow) hold_window = g_object_ref (window);
  Gr8WindowCreation creation = { META_DISPLAY (hold_display), hold_window };

  COGL_TRACE_BEGIN_SCOPED (MetaDisplayNotifyWindowCreated,
                           "Meta::Display::notify_window_created()");
  gr8_window_publish_creation (&creation, emit_window_created, emit_creation_attention);
}

/**
 * meta_display_is_grabbed:
 * @display: The #MetaDisplay that the window is on

 * Returns %TRUE if there is an ongoing grab operation.
 *
 * Return value: Whether there is an active display grab operation.
 */
gboolean
meta_display_is_grabbed (MetaDisplay *display)
{
  return meta_compositor_get_current_window_drag (display->compositor) != NULL;
}

static void
meta_display_queue_retheme_all_windows (MetaDisplay *display)
{
  GSList* windows;
  GSList *tmp;

  windows = meta_display_list_windows (display, META_LIST_DEFAULT);
  tmp = windows;
  while (tmp != NULL)
    {
      MetaWindow *window = tmp->data;

      meta_window_queue (window, META_QUEUE_MOVE_RESIZE);
      meta_window_frame_size_changed (window);

      tmp = tmp->next;
    }

  g_slist_free (windows);
}

/**
 * meta_display_ping_window:
 * @window: The #MetaWindow to send the ping to
 * @serial: The nonzero timestamp used to correlate the response.
 *
 * Sends a ping request to a window. The window must respond to
 * the configured timeout to remain responsive. Start a request only
 * when the backend supports pings and neither the window nor the
 * serial has a pending request.
 */
void
meta_display_ping_window (MetaWindow *window,
                          guint32     serial)
{
  MetaDisplay *display;
  MetaDisplayPrivate *priv;
  Gr8DisplayPingConflict conflict;
  unsigned int check_alive_timeout;

  /* Unmanage has already committed to removing the window's registration. */
  if (window->unmanaging)
    return;

  display = window->display;
  priv = meta_display_get_instance_private (display);

  check_alive_timeout = meta_prefs_get_check_alive_timeout ();
  if (check_alive_timeout == 0)
    return;

  if (serial == 0)
    {
      g_warning ("Tried to ping window %s with a bad serial! Not allowed.",
                 window->desc);
      return;
    }

  if (!meta_window_can_ping (window))
    return;

  conflict = gr8_display_pings_begin (priv->pending_pings,
                                     window, serial, check_alive_timeout);
  if (conflict.window)
    {
      if (conflict.window == window)
        meta_topic (META_DEBUG_DISPLAY,
                    "Window %s already is being pinged with serial %u",
                    window->desc, conflict.serial);
      else
        meta_topic (META_DEBUG_DISPLAY,
                    "Ping serial %u was reused for window %s, "
                    "previous use was for window %s.",
                    serial, window->desc, conflict.window->desc);
      return;
    }

  meta_topic (META_DEBUG_DISPLAY,
              "Sending ping with serial %u to window %s",
              serial, window->desc);

  META_WINDOW_GET_CLASS (window)->ping (window, serial);

  window->events_during_ping = 0;
}

/**
 * meta_display_pong_for_serial:
 * @display: the display we got the pong from
 * @serial: the serial in the pong response
 *
 * Process the pong (the response message) from the ping we sent
 * to the window. This involves removing the timeout, calling the
 * reply handler function, and freeing memory.
 */
void
meta_display_pong_for_serial (MetaDisplay    *display,
                              guint32         serial)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  meta_topic (META_DEBUG_DISPLAY, "Received a pong with serial %u", serial);

  gr8_display_pings_pong (priv->pending_pings, serial);
}

static gboolean
in_tab_chain (MetaWindow  *window,
              MetaTabList  type)
{
  gboolean in_normal_tab_chain_type;
  gboolean in_normal_tab_chain;
  gboolean in_dock_tab_chain;
  gboolean in_group_tab_chain = FALSE;
#ifdef HAVE_XWAYLAND
  MetaWindow *focus = meta_display_get_focus_window (window->display);
  MetaGroup *focus_group = NULL;
  MetaGroup *window_group = NULL;

  if (focus && focus->client_type == META_WINDOW_CLIENT_TYPE_X11)
    focus_group = meta_window_x11_get_group (focus);

  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    window_group = meta_window_x11_get_group (window);

  in_group_tab_chain = meta_window_is_focusable (window) && (!focus_group || window_group == focus_group);
#endif

  in_normal_tab_chain_type = window->type != META_WINDOW_DOCK && window->type != META_WINDOW_DESKTOP;
  in_normal_tab_chain = meta_window_is_focusable (window) && in_normal_tab_chain_type && !window->skip_taskbar;
  in_dock_tab_chain = meta_window_is_focusable (window) && (!in_normal_tab_chain_type || window->skip_taskbar);

  return (type == META_TAB_LIST_NORMAL && in_normal_tab_chain)
         || (type == META_TAB_LIST_DOCKS && in_dock_tab_chain)
         || (type == META_TAB_LIST_GROUP && in_group_tab_chain)
         || (type == META_TAB_LIST_NORMAL_ALL && in_normal_tab_chain_type)
         || (type == META_TAB_LIST_NORMAL_ALL_MRU && in_normal_tab_chain_type);
}

static MetaWindow*
find_tab_forward (MetaDisplay   *display,
                  MetaTabList    type,
                  MetaWorkspace *workspace,
                  GList         *start,
                  gboolean       skip_first)
{
  g_autolist (GObject) mru = NULL;
  GList *tmp;

  g_return_val_if_fail (start != NULL, NULL);
  g_return_val_if_fail (workspace != NULL, NULL);

  tmp = start;
  if (skip_first)
    tmp = tmp->next;

  while (tmp != NULL)
    {
      MetaWindow *window = tmp->data;

      if (in_tab_chain (window, type))
        return window;

      tmp = tmp->next;
    }

  mru = meta_workspace_ref_mru_snapshot (workspace);
  tmp = mru;
  while (tmp)
    {
      MetaWindow *window = tmp->data;

      if (in_tab_chain (window, type))
        return window;

      tmp = tmp->next;
    }

  return NULL;
}

static MetaWindow*
find_tab_backward (MetaDisplay   *display,
                   MetaTabList    type,
                   MetaWorkspace *workspace,
                   GList         *start,
                   gboolean       skip_last)
{
  g_autolist (GObject) mru = NULL;
  GList *tmp;

  g_return_val_if_fail (start != NULL, NULL);
  g_return_val_if_fail (workspace != NULL, NULL);

  tmp = start;
  if (skip_last)
    tmp = tmp->prev;
  while (tmp != NULL)
    {
      MetaWindow *window = tmp->data;

      if (in_tab_chain (window, type))
        return window;

      tmp = tmp->prev;
    }

  mru = meta_workspace_ref_mru_snapshot (workspace);
  tmp = g_list_last (mru);
  while (tmp)
    {
      MetaWindow *window = tmp->data;

      if (in_tab_chain (window, type))
        return window;

      tmp = tmp->prev;
    }

  return NULL;
}

static int
mru_cmp (gconstpointer a,
         gconstpointer b)
{
  guint32 time_a, time_b;

  time_a = meta_window_get_user_time ((MetaWindow *)a);
  time_b = meta_window_get_user_time ((MetaWindow *)b);

  if (time_a > time_b)
    return -1;
  else if (time_a < time_b)
    return 1;
  else
    return 0;
}

/**
 * meta_display_list_all_windows:
 * @display: a #MetaDisplay
 *
 * List all windows, including override-redirect ones. The windows are
 * in no particular order.
 *
 * Returns: (transfer container) (element-type Meta.Window): List of windows
 */
GList *
meta_display_list_all_windows (MetaDisplay *display)
{
  GList *all_windows = NULL;
  g_autoptr (GSList) windows = NULL;
  GSList *l;

  windows = meta_display_list_windows (display,
                                       META_LIST_INCLUDE_OVERRIDE_REDIRECT);

  /* Yay for mixing GList and GSList in the API */
  for (l = windows; l; l = l->next)
    all_windows = g_list_prepend (all_windows, l->data);
  return all_windows;
}

/**
 * meta_display_get_tab_list:
 * @display: a #MetaDisplay
 * @type: type of tab list
 * @workspace: (nullable): origin workspace
 *
 * Determine the list of windows that should be displayed for Alt-TAB
 * functionality.  The windows are returned in most recently used order.
 * If @workspace is not %NULL, the list only contains windows that are on
 * @workspace or have the demands-attention hint set; otherwise it contains
 * all windows.
 *
 * Returns: (transfer container) (element-type Meta.Window): List of windows
 */
GList*
meta_display_get_tab_list (MetaDisplay   *display,
                           MetaTabList    type,
                           MetaWorkspace *workspace)
{
  GList *tab_list = NULL;
  GList *global_mru_list = NULL;
  g_autolist (GObject) workspace_mru = NULL;
  GList *minimized_tabs = NULL;
  GList *unminimized_tabs = NULL;
  GList *mru_list, *l;
  GSList *windows = meta_display_list_windows (display, META_LIST_DEFAULT);
  GSList *w;

  if (workspace == NULL)
    {
      /* Yay for mixing GList and GSList in the API */
      for (w = windows; w; w = w->next)
        global_mru_list = g_list_prepend (global_mru_list, w->data);
      global_mru_list = g_list_sort (global_mru_list, mru_cmp);
    }

  if (workspace)
    workspace_mru = meta_workspace_ref_mru_snapshot (workspace);
  mru_list = workspace ? workspace_mru : global_mru_list;

  /* Windows MRU ordering strategy:
   * - NORMAL_ALL_MRU: Pure MRU order
   * - Default: Unminimized windows first, minimized last (less intrusive)
   */
  for (l = mru_list; l; l = l->next)
    {
      MetaWindow *window = l->data;

      if (in_tab_chain (window, type))
        {
          if (type == META_TAB_LIST_NORMAL_ALL_MRU)
            tab_list = g_list_prepend (tab_list, window);
          else if (window->minimized)
            minimized_tabs = g_list_prepend (minimized_tabs, window);
          else
            unminimized_tabs = g_list_prepend (unminimized_tabs, window);
        }
    }

  if (type != META_TAB_LIST_NORMAL_ALL_MRU)
    tab_list = g_list_concat (minimized_tabs, unminimized_tabs);

  tab_list = g_list_reverse (tab_list);

  /* If filtering by workspace, include windows from
   * other workspaces that demand attention
   */
  if (workspace)
    for (w = windows; w; w = w->next)
      {
        MetaWindow *l_window = w->data;

        if (l_window->wm_state_demands_attention &&
            !meta_window_located_on_workspace (l_window, workspace) &&
            in_tab_chain (l_window, type))
          tab_list = g_list_prepend (tab_list, l_window);
      }

  g_list_free (global_mru_list);
  g_slist_free (windows);

  return tab_list;
}

/**
 * meta_display_get_tab_next:
 * @display: a #MetaDisplay
 * @type: type of tab list
 * @workspace: origin workspace
 * @window: (nullable): starting window
 * @backward: If %TRUE, look for the previous window.
 *
 * Determine the next window that should be displayed for Alt-TAB
 * functionality.
 *
 * Returns: (transfer none): Next window
 *
 */
MetaWindow*
meta_display_get_tab_next (MetaDisplay   *display,
                           MetaTabList    type,
                           MetaWorkspace *workspace,
                           MetaWindow    *window,
                           gboolean       backward)
{
  gboolean skip;
  GList *tab_list;
  MetaWindow *ret;
  tab_list = meta_display_get_tab_list (display, type, workspace);

  if (tab_list == NULL)
    return NULL;

  if (window != NULL)
    {
      g_assert (window->display == display);

      if (backward)
        ret = find_tab_backward (display, type, workspace, g_list_find (tab_list, window), TRUE);
      else
        ret = find_tab_forward (display, type, workspace, g_list_find (tab_list, window), TRUE);
    }
  else
    {
      MetaWindow *focus = meta_display_get_focus_window (display);

      skip = focus && tab_list->data == focus;
      if (backward)
        ret = find_tab_backward (display, type, workspace, tab_list, skip);
      else
        ret = find_tab_forward (display, type, workspace, tab_list, skip);
    }

  g_list_free (tab_list);
  return ret;
}

/**
 * meta_display_get_tab_current:
 * @display: a #MetaDisplay
 * @type: type of tab list
 * @workspace: origin workspace
 *
 * Determine the active window that should be displayed for Alt-TAB.
 *
 * Returns: (transfer none): Current window
 *
 */
MetaWindow*
meta_display_get_tab_current (MetaDisplay   *display,
                              MetaTabList    type,
                              MetaWorkspace *workspace)
{
  MetaWindow *window;

  window = meta_display_get_focus_window (display);

  if (window != NULL &&
      in_tab_chain (window, type) &&
      (workspace == NULL ||
       meta_window_located_on_workspace (window, workspace)))
    return window;
  else
    return NULL;
}

MetaGravity
meta_resize_gravity_from_grab_op (MetaGrabOp op)
{
  MetaGravity gravity;

  op &= ~(META_GRAB_OP_WINDOW_FLAG_UNCONSTRAINED);

  gravity = -1;
  switch (op)
    {
    case META_GRAB_OP_RESIZING_SE:
    case META_GRAB_OP_KEYBOARD_RESIZING_SE:
      gravity = META_GRAVITY_NORTH_WEST;
      break;
    case META_GRAB_OP_KEYBOARD_RESIZING_S:
    case META_GRAB_OP_RESIZING_S:
      gravity = META_GRAVITY_NORTH;
      break;
    case META_GRAB_OP_KEYBOARD_RESIZING_SW:
    case META_GRAB_OP_RESIZING_SW:
      gravity = META_GRAVITY_NORTH_EAST;
      break;
    case META_GRAB_OP_KEYBOARD_RESIZING_N:
    case META_GRAB_OP_RESIZING_N:
      gravity = META_GRAVITY_SOUTH;
      break;
    case META_GRAB_OP_KEYBOARD_RESIZING_NE:
    case META_GRAB_OP_RESIZING_NE:
      gravity = META_GRAVITY_SOUTH_WEST;
      break;
    case META_GRAB_OP_KEYBOARD_RESIZING_NW:
    case META_GRAB_OP_RESIZING_NW:
      gravity = META_GRAVITY_SOUTH_EAST;
      break;
    case META_GRAB_OP_KEYBOARD_RESIZING_E:
    case META_GRAB_OP_RESIZING_E:
      gravity = META_GRAVITY_WEST;
      break;
    case META_GRAB_OP_KEYBOARD_RESIZING_W:
    case META_GRAB_OP_RESIZING_W:
      gravity = META_GRAVITY_EAST;
      break;
    case META_GRAB_OP_KEYBOARD_RESIZING_UNKNOWN:
      gravity = META_GRAVITY_CENTER;
      break;
    default:
      break;
    }

  return gravity;
}

#ifdef HAVE_XWAYLAND
void
meta_display_manage_all_xwindows (MetaDisplay *display)
{
  guint64 *_children;
  guint64 *children;
  int n_children, i;

  meta_stack_freeze (display->stack);
  meta_stack_tracker_get_stack (display->stack_tracker, &_children, &n_children);

  /* Copy the stack as it will be modified as part of the loop */
  children = g_memdup2 (_children, sizeof (uint64_t) * n_children);

  for (i = 0; i < n_children; ++i)
    {
      if (!META_STACK_ID_IS_X11 (children[i]))
        continue;
      meta_window_x11_new (display, children[i], TRUE,
                           META_COMP_EFFECT_NONE);
    }

  g_free (children);
  meta_stack_thaw (display->stack);
}
#endif

static void
meta_display_unmanage_windows (MetaDisplay *display,
                               guint32      timestamp)
{
  GSList *tmp;
  GSList *winlist;

  winlist = meta_display_list_windows (display,
                                       META_LIST_INCLUDE_OVERRIDE_REDIRECT);
  winlist = g_slist_sort (winlist, meta_window_stack_position_compare);
  g_slist_foreach (winlist, (GFunc)g_object_ref, NULL);

  /* Unmanage all windows */
  tmp = winlist;
  while (tmp != NULL)
    {
      MetaWindow *window = tmp->data;

      /* Check if already unmanaged for safety - in particular, catch
       * the case where unmanaging a parent window can cause attached
       * dialogs to be (temporarily) unmanaged.
       */
      if (!window->unmanaging)
        meta_window_unmanage (window, timestamp);
      g_object_unref (window);

      tmp = tmp->next;
    }
  g_slist_free (winlist);
}

/**
 * meta_display_sort_windows_by_stacking:
 * @display: a #MetaDisplay
 * @windows: (element-type MetaWindow): Set of windows
 *
 * Sorts a set of windows according to their current stacking order. If windows
 * from multiple screens are present in the set of input windows, then all the
 * windows on screen 0 are sorted below all the windows on screen 1, and so forth.
 * Since the stacking order of override-redirect windows isn't controlled by
 * Metacity, if override-redirect windows are in the input, the result may not
 * correspond to the actual stacking order in the X server.
 *
 * An example of using this would be to sort the list of transient dialogs for a
 * window into their current stacking order.
 *
 * Returns: (transfer container) (element-type MetaWindow): Input windows sorted by stacking order, from lowest to highest
 */
GSList *
meta_display_sort_windows_by_stacking (MetaDisplay *display,
                                       GSList      *windows)
{
  GSList *copy = g_slist_copy (windows);

  copy = g_slist_sort (copy, meta_window_stack_position_compare);

  return copy;
}

static void
prefs_changed_callback (MetaPreference pref,
                        void          *data)
{
  MetaDisplay *display = data;

  switch (pref)
    {
    case META_PREF_DRAGGABLE_BORDER_WIDTH:
      meta_display_queue_retheme_all_windows (display);
      break;
    case META_PREF_FOCUS_MODE:
      switch (meta_prefs_get_focus_mode ())
        {
        case G_DESKTOP_FOCUS_MODE_SLOPPY:
        case G_DESKTOP_FOCUS_MODE_MOUSE:
          break;
        case G_DESKTOP_FOCUS_MODE_CLICK:
          clear_sticky_mouse_focus (display);
          break;
        }
      break;
    default:
      break;
    }
}

void
meta_display_sanity_check_timestamps (MetaDisplay *display,
                                      guint32      timestamp)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  guint32 last_focus = gr8_display_timestamps_last_focus (&priv->timestamps);
  guint32 last_user;

  if (XSERVER_TIME_IS_BEFORE (timestamp, last_focus))
    {
      meta_topic (META_DEBUG_X11,
                  "last_focus_time (%u) is greater than comparison "
                  "timestamp (%u).  This most likely represents a buggy "
                  "client sending inaccurate timestamps in messages such as "
                  "_NET_ACTIVE_WINDOW.  Trying to work around...",
                  last_focus, timestamp);
      gr8_display_timestamps_set_focus (&priv->timestamps, timestamp);
    }
  last_user = gr8_display_timestamps_last_user (&priv->timestamps);
  if (XSERVER_TIME_IS_BEFORE (timestamp, last_user))
    {
      GSList *windows;
      GSList *tmp;

      meta_topic (META_DEBUG_X11,
                  "last_user_time (%u) is greater than comparison "
                  "timestamp (%u).  This most likely represents a buggy "
                  "client sending inaccurate timestamps in messages such as "
                  "_NET_ACTIVE_WINDOW.  Trying to work around...",
                  last_user, timestamp);
      gr8_display_timestamps_set_user (&priv->timestamps, timestamp);

      windows = meta_display_list_windows (display, META_LIST_DEFAULT);
      tmp = windows;
      while (tmp != NULL)
        {
          MetaWindow *window = tmp->data;

          if (XSERVER_TIME_IS_BEFORE (timestamp, window->net_wm_user_time))
            {
              meta_topic (META_DEBUG_X11,
                          "%s appears to be one of the offending windows "
                          "with a timestamp of %u.  Working around...",
                          window->desc, window->net_wm_user_time);
              window->net_wm_user_time_set = FALSE;
              meta_window_set_user_time (window, timestamp);
            }

          tmp = tmp->next;
        }

      g_slist_free (windows);
    }
}

gboolean
meta_display_is_autoraise_target (MetaDisplay *display,
                                 MetaWindow  *window)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  return gr8_display_autoraise_matches (&priv->autoraise, window);
}

void
meta_display_remove_autoraise_callback (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  gr8_display_autoraise_cancel (&priv->autoraise, mtk_source_remove);
}

void
meta_display_overlay_key_activate (MetaDisplay *display)
{
  g_signal_emit (display, display_signals[OVERLAY_KEY], 0);
}

void
meta_display_accelerator_activate (MetaDisplay           *display,
                                   guint                  action,
                                   const ClutterEvent    *event)
{
  g_signal_emit (display, display_signals[ACCELERATOR_ACTIVATED], 0,
                 action,
                 clutter_event_get_source_device (event),
                 clutter_event_get_time (event));
}

void
meta_display_accelerator_deactivate (MetaDisplay           *display,
                                     guint                  action,
                                     const ClutterEvent    *event)
{
  g_signal_emit (display, display_signals[ACCELERATOR_DEACTIVATED], 0,
                 action,
                 clutter_event_get_source_device (event),
                 clutter_event_get_time (event));
}

void
meta_display_modifiers_accelerator_activate (MetaDisplay *display)
{
  g_signal_emit (display, display_signals[MODIFIERS_ACCELERATOR_ACTIVATED], 0);
}

/**
 * meta_display_get_context:
 * @display: a #MetaDisplay
 *
 * Returns: (transfer none): the #MetaContext
 */
MetaContext *
meta_display_get_context (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  return priv->context;
}

/**
 * meta_display_get_compositor:
 * @display: a #MetaDisplay
 *
 * Returns: (transfer none): the #MetaCompositor
 */
MetaCompositor *
meta_display_get_compositor (MetaDisplay *display)
{
  return display->compositor;
}

/**
 * meta_display_get_size:
 * @display: A #MetaDisplay
 * @width: (out): The width of the screen
 * @height: (out): The height of the screen
 *
 * Retrieve the size of the display.
 */
void
meta_display_get_size (MetaDisplay *display,
                       int         *width,
                       int         *height)
{
  MetaBackend *backend = backend_from_display (display);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  int display_width, display_height;

  meta_monitor_manager_get_screen_size (monitor_manager,
                                        &display_width,
                                        &display_height);

  if (width != NULL)
    *width = display_width;

  if (height != NULL)
    *height = display_height;
}

/**
 * meta_display_get_focus_window:
 * @display: a #MetaDisplay
 *
 * Get our best guess as to the "currently" focused window (that is,
 * the window that we expect will be focused at the point when the X
 * server processes our next request).
 *
 * Return Value: (transfer none): The current focus window
 */
MetaWindow *
meta_display_get_focus_window (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  return gr8_display_focus_state_get_window (&priv->focus_state);
}

/**
 * meta_display_clear_mouse_mode:
 * @display: a #MetaDisplay
 *
 * Sets the mouse-mode flag to %FALSE, which means that motion events are
 * no longer ignored in mouse or sloppy focus.
 * This is an internal function. It should be used only for reimplementing
 * keybindings, and only in a manner compatible with core code.
 */
void
meta_display_clear_mouse_mode (MetaDisplay *display)
{
  display->mouse_mode = FALSE;
}

gboolean
meta_display_show_resize_popup (MetaDisplay  *display,
                                gboolean      show,
                                MtkRectangle *rect,
                                int           display_w,
                                int           display_h)
{
  gboolean result = FALSE;

  g_signal_emit (display,
                 display_signals[SHOW_RESIZE_POPUP], 0,
                 show, rect, display_w, display_h, &result);

  return result;
}

void
meta_display_request_pad_osd (MetaDisplay        *display,
                              ClutterInputDevice *pad,
                              gboolean            edition_mode)
{
  MetaBackend *backend = backend_from_display (display);
  MetaInputMapper *input_mapper;
  const gchar *layout_path = NULL;
  ClutterActor *osd;
  MetaLogicalMonitor *logical_monitor = NULL;
  GSettings *settings = NULL;
#ifdef HAVE_LIBWACOM
  WacomDevice *wacom_device;
#endif

  /* Avoid emitting the signal while there is an OSD being currently
   * displayed, the first OSD will have to be dismissed before showing
   * any other one.
   */
  if (display->current_pad_osd)
    return;

  input_mapper = meta_backend_get_input_mapper (backend_from_display (display));

  if (input_mapper)
    {
      settings = meta_input_mapper_get_tablet_settings (input_mapper, pad);
      logical_monitor =
        meta_input_mapper_get_device_logical_monitor (input_mapper, pad);
#ifdef HAVE_LIBWACOM
      wacom_device = meta_input_device_get_wacom_device (META_INPUT_DEVICE (pad));
      if (wacom_device)
        layout_path = libwacom_get_layout_filename (wacom_device);
#endif
    }

  if (!layout_path || !settings)
    return;

  if (!logical_monitor)
    logical_monitor = meta_backend_get_current_logical_monitor (backend);

  g_signal_emit (display, display_signals[SHOW_PAD_OSD], 0,
                 pad, settings, layout_path,
                 edition_mode, logical_monitor->number, &osd);

  if (osd)
    {
      display->current_pad_osd = osd;
      g_object_add_weak_pointer (G_OBJECT (display->current_pad_osd),
                                 (gpointer *) &display->current_pad_osd);
    }
}

char *
meta_display_get_pad_button_label (MetaDisplay        *display,
                                   ClutterInputDevice *pad,
                                   int                 button)
{
  MetaWaylandCompositor *compositor;
  MetaWaylandTabletSeat *tablet_seat;
  MetaWaylandTabletPad *tablet_pad = NULL;
  char *label;

  /* First, lookup the action, as imposed by settings */
  label = meta_pad_action_mapper_get_button_label (display->pad_action_mapper,
                                                   pad, button);
  if (label)
    return label;

  /* Second, lookup the actions set by the clients */
  compositor = wayland_compositor_from_display (display);
  tablet_seat = meta_wayland_tablet_manager_ensure_seat (compositor->tablet_manager,
                                                          compositor->seat);
  if (tablet_seat)
    tablet_pad = meta_wayland_tablet_seat_lookup_pad (tablet_seat, pad);

  if (tablet_pad)
    {
      label = meta_wayland_tablet_pad_get_button_label (tablet_pad,
                                                        button);
    }

  if (label)
    return label;

  return NULL;
}

char *
meta_display_get_pad_feature_label (MetaDisplay        *display,
                                    ClutterInputDevice *pad,
                                    MetaPadFeatureType  feature,
                                    MetaPadDirection    direction,
                                    int                 feature_number)
{
  MetaWaylandCompositor *compositor;
  MetaWaylandTabletSeat *tablet_seat;
  MetaWaylandTabletPad *tablet_pad = NULL;
  char *label;

  /* First, lookup the action, as imposed by settings */
  label = meta_pad_action_mapper_get_feature_label (display->pad_action_mapper,
                                                    pad, feature,
                                                    direction,
                                                    feature_number);
  if (label)
    return label;

  /* Second, lookup the actions set by the clients */

  compositor = wayland_compositor_from_display (display);
  tablet_seat = meta_wayland_tablet_manager_ensure_seat (compositor->tablet_manager,
                                                          compositor->seat);
  if (tablet_seat)
    tablet_pad = meta_wayland_tablet_seat_lookup_pad (tablet_seat, pad);

  if (tablet_pad)
    {
      label = meta_wayland_tablet_pad_get_feature_label (tablet_pad,
                                                          feature,
                                                          feature_number);
    }

  if (label)
    return label;

  return NULL;
}

static void
meta_display_show_osd (MetaDisplay *display,
                       gint         monitor_idx,
                       const gchar *icon_name,
                       const gchar *message)
{
  g_signal_emit (display, display_signals[SHOW_OSD], 0,
                 monitor_idx, icon_name, message);
}

static gint
lookup_tablet_monitor (MetaDisplay        *display,
                       ClutterInputDevice *device)
{
  MetaInputMapper *input_mapper;
  MetaLogicalMonitor *monitor;
  gint monitor_idx = -1;

  input_mapper = meta_backend_get_input_mapper (backend_from_display (display));
  if (!input_mapper)
    return -1;

  monitor = meta_input_mapper_get_device_logical_monitor (input_mapper, device);

  if (monitor)
    {
      monitor_idx = meta_display_get_monitor_index_for_rect (display,
                                                             &monitor->rect);
    }

  return monitor_idx;
}

void
meta_display_show_tablet_mapping_notification (MetaDisplay        *display,
                                               ClutterInputDevice *pad,
                                               const gchar        *pretty_name)
{
  if (!pretty_name)
    pretty_name = clutter_input_device_get_device_name (pad);
  meta_display_show_osd (display, lookup_tablet_monitor (display, pad),
                         "input-tablet-symbolic", pretty_name);
}

void
meta_display_notify_pad_group_switch (MetaDisplay        *display,
                                      ClutterInputDevice *pad,
                                      const gchar        *pretty_name,
                                      guint               n_group,
                                      guint               n_mode,
                                      guint               n_modes)
{
  GString *message;
  guint i;

  if (!pretty_name)
    pretty_name = clutter_input_device_get_device_name (pad);

  message = g_string_new (pretty_name);
  g_string_append (message, "\n\n");
  for (i = 0; i < n_modes; i++)
    {
      if (i > 0)
        g_string_append_c (message, ' ');
      g_string_append (message, (i == n_mode) ? "●" : "○");
    }

  meta_display_show_osd (display, lookup_tablet_monitor (display, pad),
                         "input-tablet-symbolic", message->str);

  g_signal_emit (display, display_signals[PAD_MODE_SWITCH], 0, pad,
                 n_group, n_mode);

  g_string_free (message, TRUE);
}

static void
meta_display_foreach_window (MetaDisplay           *display,
                             MetaListWindowsFlags   flags,
                             MetaDisplayWindowFunc  func,
                             gpointer               data)
{
  GSList *windows;

  /* If we end up doing this often, just keeping a list
   * of windows might be sensible.
   */

  windows = meta_display_list_windows (display, flags);

  /* Updating one window can emit signals that unmanage another window. */
  for (GSList *l = windows; l; l = l->next)
    g_object_ref (l->data);

  for (GSList *l = windows; l; l = l->next)
    {
      MetaWindow *window = l->data;

      if (!window->unmanaging)
        func (window, data);
    }

  g_slist_free_full (windows, g_object_unref);
}

static void
meta_display_resize_func (MetaWindow *window,
                          gpointer    user_data)
{
  if (meta_window_has_struts (window))
    {
      meta_window_update_struts (window);
    }
  meta_window_queue (window, META_QUEUE_MOVE_RESIZE);

  meta_window_recalc_features (window);
}

static void
on_monitors_changed_internal (MetaMonitorManager *monitor_manager,
                              MetaDisplay        *display)
{
  meta_workspace_manager_reload_work_areas (display->workspace_manager);

  /* Fix up monitor for all windows on this display */
  meta_display_foreach_window (display, META_LIST_INCLUDE_OVERRIDE_REDIRECT,
                               (MetaDisplayWindowFunc)
                               meta_window_update_for_monitors_changed, 0);

  /* Queue a resize on all the windows */
  meta_display_foreach_window (display, META_LIST_DEFAULT,
                               meta_display_resize_func, 0);

  meta_display_queue_check_fullscreen (display);
}

void
meta_display_restacked (MetaDisplay *display)
{
  g_signal_emit (display, display_signals[RESTACKED], 0);
}

static MetaStartupSequence *
find_startup_sequence_by_wmclass (MetaDisplay *display,
                                  MetaWindow  *window)
{
  GSList *startup_sequences, *l;

  startup_sequences =
    meta_startup_notification_get_sequences (display->startup_notification);

  for (l = startup_sequences; l; l = l->next)
    {
      MetaStartupSequence *sequence = l->data;
      const char *wmclass;
      const char *window_class;
      const char *window_instance;

      wmclass = meta_startup_sequence_get_wmclass (sequence);
      window_class = meta_window_get_wm_class (window);
      window_instance = meta_window_get_wm_class_instance (window);

      if (wmclass != NULL &&
          ((window_class && strcmp (wmclass, window_class) == 0) ||
           (window_instance && strcmp (wmclass, window_instance) == 0)))
        return sequence;
    }

  return NULL;
}

typedef enum
{
  GR8_STARTUP_CAPTURE_ID,
  GR8_STARTUP_ADOPT_LEGACY,
  GR8_STARTUP_LOOKUP_ID,
  GR8_STARTUP_FOUND,
  GR8_STARTUP_READ_WORKSPACE,
  GR8_STARTUP_SET_WORKSPACE,
  GR8_STARTUP_READ_TIMESTAMP,
  GR8_STARTUP_SET_TIMESTAMP,
  GR8_STARTUP_MISSING,
} Gr8StartupEffect;

enum
{
  GR8_STARTUP_HAS_ID = 1 << 0,
  GR8_STARTUP_HAS_SEQUENCE = 1 << 1,
  GR8_STARTUP_HAS_VALUE = 1 << 2,
};

typedef struct
{
  guint flags;
  guint32 value;
} Gr8StartupObservation;

typedef struct
{
  MetaDisplay *display;
  MetaWindow *window;
  MetaStartupSequence *sequence;
  char *id;
} Gr8StartupProperties;

__attribute__ ((visibility ("hidden")))
gboolean gr8_window_apply_startup_properties (Gr8StartupProperties  *properties,
                                               Gr8StartupObservation (* apply) (Gr8StartupProperties *,
                                                                                 Gr8StartupEffect,
                                                                                 guint32));

static Gr8StartupObservation
apply_startup_property (Gr8StartupProperties *properties,
                        Gr8StartupEffect      effect,
                        guint32               value)
{
  MetaDisplay *display = properties->display;
  MetaWindow *window = properties->window;
  MetaStartupSequence *sequence;

  switch (effect)
    {
    case GR8_STARTUP_CAPTURE_ID:
      properties->id = g_strdup (meta_window_get_startup_id (window));
      meta_topic (META_DEBUG_STARTUP,
                  "Applying startup props to %s id \"%s\"",
                  window->desc, properties->id ?: "(none)");
      break;
    case GR8_STARTUP_ADOPT_LEGACY:
      if (!display->startup_notification)
        break;
      sequence = find_startup_sequence_by_wmclass (display, window);
      if (sequence)
        {
          /* Completion emits signals that can remove the selected sequence. */
          properties->sequence = g_object_ref (sequence);
          g_assert (meta_window_get_stored_startup_id (window) == NULL);
          meta_window_set_startup_id (window, meta_startup_sequence_get_id (sequence));
          properties->id = g_strdup (meta_window_get_stored_startup_id (window));
          meta_topic (META_DEBUG_STARTUP,
                      "Ending legacy sequence %s due to window %s",
                      meta_startup_sequence_get_id (sequence), window->desc);
          meta_startup_sequence_complete (sequence);
        }
      break;
    case GR8_STARTUP_LOOKUP_ID:
      if (!display->startup_notification)
        break;
      sequence = meta_startup_notification_lookup_sequence (display->startup_notification,
                                                            properties->id);
      if (sequence)
        properties->sequence = g_object_ref (sequence);
      break;
    case GR8_STARTUP_FOUND:
      meta_topic (META_DEBUG_STARTUP,
                  "Found startup sequence for window %s ID \"%s\"",
                  window->desc, properties->id);
      break;
    case GR8_STARTUP_READ_WORKSPACE:
      if (!meta_window_get_initial_workspace (window).present)
        return (Gr8StartupObservation) {
          GR8_STARTUP_HAS_VALUE,
          (guint32) meta_startup_sequence_get_workspace (properties->sequence),
        };
      return (Gr8StartupObservation) { 0 };
    case GR8_STARTUP_SET_WORKSPACE:
      meta_topic (META_DEBUG_STARTUP,
                  "Setting initial window workspace to %d based on startup info",
                  (int) value);
      meta_window_set_initial_workspace (window, (int) value);
      break;
    case GR8_STARTUP_READ_TIMESTAMP:
      if (!meta_window_get_startup_time (window).present)
        return (Gr8StartupObservation) {
          GR8_STARTUP_HAS_VALUE,
          (guint32) meta_startup_sequence_get_timestamp (properties->sequence),
        };
      return (Gr8StartupObservation) { 0 };
    case GR8_STARTUP_SET_TIMESTAMP:
      meta_topic (META_DEBUG_STARTUP,
                  "Setting initial window timestamp to %u based on startup info",
                  value);
      meta_window_set_startup_time (window, value);
      break;
    case GR8_STARTUP_MISSING:
      meta_topic (META_DEBUG_STARTUP,
                  "Did not find startup sequence for window %s ID \"%s\"",
                  window->desc, properties->id);
      break;
    }

  return (Gr8StartupObservation) {
    (properties->id ? GR8_STARTUP_HAS_ID : 0) |
    (properties->sequence ? GR8_STARTUP_HAS_SEQUENCE : 0),
    0,
  };
}

/* Apply startup properties that the window did not already specify. */
gboolean
meta_display_apply_startup_properties (MetaDisplay *display,
                                       MetaWindow  *window)
{
  g_autoptr (GObject) hold_display = g_object_ref (G_OBJECT (display));
  g_autoptr (MetaWindow) hold_window = g_object_ref (window);
  Gr8StartupProperties properties = {
    .display = META_DISPLAY (hold_display),
    .window = hold_window,
  };
  gboolean changed = gr8_window_apply_startup_properties (&properties, apply_startup_property);

  g_clear_object (&properties.sequence);
  g_free (properties.id);
  return changed;
}

static gboolean
set_work_area_later_func (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  meta_topic (META_DEBUG_WORKAREA,
              "Running work area hint computation function");

  gr8_display_repaint_laters_consume (&priv->repaint_laters, GR8_REPAINT_WORK_AREA);

  g_signal_emit (display, display_signals[WORKAREAS_CHANGED], 0);

  return FALSE;
}

static guint
schedule_work_area (MetaDisplay *display)
{
  MetaLaters *laters = meta_compositor_get_laters (display->compositor);

  return meta_laters_add (laters, META_LATER_BEFORE_REDRAW,
                          (GSourceFunc) set_work_area_later_func, display, NULL);
}

void
meta_display_queue_workarea_recalc (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  if (gr8_display_repaint_laters_queue (&priv->repaint_laters, GR8_REPAINT_WORK_AREA,
                                       display, schedule_work_area))
    meta_topic (META_DEBUG_WORKAREA, "Queued work area hint computation function");
}

static void
classify_window_monitor_coverage (MetaWindow  *window,
                                  GList       *logical_monitors,
                                  GSList     **obscured_monitors,
                                  GSList     **fullscreen_monitors)
{
  gboolean covers_monitors = FALSE;

  if (window->hidden)
    return;

  if (meta_window_is_fullscreen (window))
    {
      covers_monitors = TRUE;
    }
  else if (window->override_redirect)
    {
      /* We want to handle the case where an application is creating an
       * override-redirect window the size of the screen (monitor) and treat
       * it similarly to a fullscreen window, though it doesn't have fullscreen
       * window management behavior. (Being O-R, it's not managed at all.)
       */
      if (meta_window_is_monitor_sized (window))
        covers_monitors = TRUE;
    }
  else if (meta_window_is_maximized (window))
    {
      MetaLogicalMonitor *logical_monitor;

      logical_monitor = meta_window_get_main_logical_monitor (window);
      if (!g_slist_find (*obscured_monitors, logical_monitor))
        *obscured_monitors = g_slist_prepend (*obscured_monitors,
                                              logical_monitor);
    }

  if (covers_monitors)
    {
      MtkRectangle window_rect;

      meta_window_get_frame_rect (window, &window_rect);

      for (GList *l = logical_monitors; l; l = l->next)
        {
          MetaLogicalMonitor *logical_monitor = l->data;

          if (mtk_rectangle_overlap (&window_rect,
                                     &logical_monitor->rect) &&
              !g_slist_find (*fullscreen_monitors, logical_monitor) &&
              !g_slist_find (*obscured_monitors, logical_monitor))
            *fullscreen_monitors = g_slist_prepend (*fullscreen_monitors,
                                                    logical_monitor);
        }
    }
}

static gboolean
check_fullscreen_func (gpointer data)
{
  MetaDisplay *display = data;
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  MetaBackend *backend = backend_from_display (display);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  GList *logical_monitors, *l;
  MetaWindow *window;
  GSList *fullscreen_monitors = NULL;
  GSList *obscured_monitors = NULL;
  gboolean in_fullscreen_changed = FALSE;
  MetaWindowActor *top_window_group_actor = NULL;
  MetaWindow *top_window_group_window = NULL;

  gr8_display_repaint_laters_consume (&priv->repaint_laters, GR8_REPAINT_FULLSCREEN);

  logical_monitors =
    meta_monitor_manager_get_logical_monitors (monitor_manager);

  /* We consider a monitor in fullscreen if it contains a fullscreen window;
   * however we make an exception for maximized windows above the fullscreen
   * one, as in that case window+chrome fully obscure the fullscreen window.
   */
  for (window = meta_stack_get_top (display->stack);
       window;
       window = meta_stack_get_below (display->stack, window, FALSE))
    {
      classify_window_monitor_coverage (window,
                                        logical_monitors,
                                        &obscured_monitors, &fullscreen_monitors);
    }

  /* Also consider O-R windows which are not part of the stack */
  top_window_group_actor = meta_compositor_get_top_window_actor (display->compositor);
  if (top_window_group_actor)
    {
      top_window_group_window = meta_window_actor_get_meta_window (top_window_group_actor);
      classify_window_monitor_coverage (top_window_group_window,
                                        logical_monitors,
                                        &obscured_monitors, &fullscreen_monitors);
    }

  g_slist_free (obscured_monitors);

  for (l = logical_monitors; l; l = l->next)
    {
      MetaLogicalMonitor *logical_monitor = l->data;
      gboolean in_fullscreen;

      in_fullscreen = g_slist_find (fullscreen_monitors,
                                    logical_monitor) != NULL;
      if (in_fullscreen != logical_monitor->in_fullscreen)
        {
          logical_monitor->in_fullscreen = in_fullscreen;
          in_fullscreen_changed = TRUE;
        }
    }

  g_slist_free (fullscreen_monitors);

  if (in_fullscreen_changed)
    {
      /* DOCK window stacking depends on the monitor's fullscreen
         status so we need to trigger a re-layering. */
      MetaWindow *top_window = meta_stack_get_top (display->stack);
      if (top_window)
        meta_stack_update_layer (display->stack);

      g_signal_emit (display, display_signals[IN_FULLSCREEN_CHANGED], 0, NULL);
    }

  return FALSE;
}

static guint
schedule_check_fullscreen (MetaDisplay *display)
{
  MetaLaters *laters = meta_compositor_get_laters (display->compositor);

  return meta_laters_add (laters, META_LATER_CHECK_FULLSCREEN,
                          check_fullscreen_func, display, NULL);
}

void
meta_display_queue_check_fullscreen (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  gr8_display_repaint_laters_queue (&priv->repaint_laters, GR8_REPAINT_FULLSCREEN,
                                    display, schedule_check_fullscreen);
}

int
meta_display_get_monitor_index_for_rect (MetaDisplay  *display,
                                         MtkRectangle *rect)
{
  MetaBackend *backend = backend_from_display (display);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *logical_monitor;

  logical_monitor =
    meta_monitor_manager_get_logical_monitor_from_rect (monitor_manager, rect);
  if (!logical_monitor)
    return -1;

  return logical_monitor->number;
}

int
meta_display_get_monitor_neighbor_index (MetaDisplay         *display,
                                         int                  which_monitor,
                                         MetaDisplayDirection direction)
{
  MetaBackend *backend = backend_from_display (display);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *logical_monitor;
  MetaLogicalMonitor *neighbor;

  logical_monitor =
    meta_monitor_manager_get_logical_monitor_from_number (monitor_manager,
                                                          which_monitor);
  neighbor = meta_monitor_manager_get_logical_monitor_neighbor (monitor_manager,
                                                                logical_monitor,
                                                                direction);
  return neighbor ? neighbor->number : -1;
}

/**
 * meta_display_get_current_monitor:
 * @display: a #MetaDisplay
 *
 * Gets the index of the monitor that currently has the mouse pointer.
 *
 * Return value: a monitor index
 */
int
meta_display_get_current_monitor (MetaDisplay *display)
{
  MetaBackend *backend = backend_from_display (display);
  MetaLogicalMonitor *logical_monitor;

  logical_monitor = meta_backend_get_current_logical_monitor (backend);

  /* Pretend its the first when there is no actual current monitor. */
  if (!logical_monitor)
    return 0;

  return logical_monitor->number;
}

/**
 * meta_display_get_n_monitors:
 * @display: a #MetaDisplay
 *
 * Gets the number of monitors that are joined together to form @display.
 *
 * Return value: the number of monitors
 */
int
meta_display_get_n_monitors (MetaDisplay *display)
{
  MetaBackend *backend = backend_from_display (display);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);

  g_return_val_if_fail (META_IS_DISPLAY (display), 0);

  return meta_monitor_manager_get_num_logical_monitors (monitor_manager);
}

/**
 * meta_display_get_primary_monitor:
 * @display: a #MetaDisplay
 *
 * Gets the index of the primary monitor on this @display.
 *
 * Return value: a monitor index
 */
int
meta_display_get_primary_monitor (MetaDisplay *display)
{
  MetaBackend *backend = backend_from_display (display);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *logical_monitor;

  g_return_val_if_fail (META_IS_DISPLAY (display), 0);

  logical_monitor =
    meta_monitor_manager_get_primary_logical_monitor (monitor_manager);
  if (logical_monitor)
    return logical_monitor->number;
  else
    return 0;
}

/**
 * meta_display_get_monitor_geometry:
 * @display: a #MetaDisplay
 * @monitor: the monitor number
 * @geometry: (out): location to store the monitor geometry
 *
 * Stores the location and size of the indicated @monitor in @geometry.
 */
void
meta_display_get_monitor_geometry (MetaDisplay  *display,
                                   int           monitor,
                                   MtkRectangle *geometry)
{
  MetaBackend *backend = backend_from_display (display);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *logical_monitor;
#ifndef G_DISABLE_CHECKS
  int n_logical_monitors =
    meta_monitor_manager_get_num_logical_monitors (monitor_manager);
#endif

  g_return_if_fail (META_IS_DISPLAY (display));
  g_return_if_fail (monitor >= 0 && monitor < n_logical_monitors);
  g_return_if_fail (geometry != NULL);

  logical_monitor =
    meta_monitor_manager_get_logical_monitor_from_number (monitor_manager,
                                                          monitor);
  *geometry = logical_monitor->rect;
}

/**
 * meta_display_get_monitor_scale:
 * @display: a #MetaDisplay
 * @monitor: the monitor number
 *
 * Gets the monitor scaling value for the given @monitor.
 *
 * Return value: the monitor scaling value
 */
float
meta_display_get_monitor_scale (MetaDisplay *display,
                                int          monitor)
{
  MetaBackend *backend = backend_from_display (display);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *logical_monitor;
#ifndef G_DISABLE_CHECKS
  int n_logical_monitors =
    meta_monitor_manager_get_num_logical_monitors (monitor_manager);
#endif

  g_return_val_if_fail (META_IS_DISPLAY (display), 1.0f);
  g_return_val_if_fail (monitor >= 0 && monitor < n_logical_monitors, 1.0f);

  logical_monitor =
    meta_monitor_manager_get_logical_monitor_from_number (monitor_manager,
                                                          monitor);
  return logical_monitor->scale;
}

/**
 * meta_display_get_monitor_in_fullscreen:
 * @display: a #MetaDisplay
 * @monitor: the monitor number
 *
 * Determines whether there is a fullscreen window obscuring the specified
 * monitor. If there is a fullscreen window, the desktop environment will
 * typically hide any controls that might obscure the fullscreen window.
 *
 * You can get notification when this changes by connecting to
 * MetaDisplay::in-fullscreen-changed.
 *
 * Returns: %TRUE if there is a fullscreen window covering the specified monitor.
 */
gboolean
meta_display_get_monitor_in_fullscreen (MetaDisplay *display,
                                        int          monitor)
{
  MetaBackend *backend = backend_from_display (display);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *logical_monitor;
#ifndef G_DISABLE_CHECKS
  int n_logical_monitors =
    meta_monitor_manager_get_num_logical_monitors (monitor_manager);
#endif

  g_return_val_if_fail (META_IS_DISPLAY (display), FALSE);
  g_return_val_if_fail (monitor >= 0 &&
                        monitor < n_logical_monitors, FALSE);

  logical_monitor =
    meta_monitor_manager_get_logical_monitor_from_number (monitor_manager,
                                                          monitor);

  /* We use -1 as a flag to mean "not known yet" for notification
  purposes */ return logical_monitor->in_fullscreen == TRUE;
}

void
meta_display_focus_default_window (MetaDisplay *display,
                                   guint32      timestamp)
{
  MetaWorkspaceManager *workspace_manager = display->workspace_manager;

  meta_workspace_focus_default_window (meta_workspace_manager_get_active_workspace (workspace_manager),
                                       NULL,
                                       timestamp);
}

/**
 * meta_display_get_workspace_manager:
 * @display: a #MetaDisplay
 *
 * Returns: (transfer none): The workspace manager of the display
 */
MetaWorkspaceManager *
meta_display_get_workspace_manager (MetaDisplay *display)
{
  return display->workspace_manager;
}

MetaStartupNotification *
meta_display_get_startup_notification (MetaDisplay *display)
{
  return display->startup_notification;
}

MetaWindow *
meta_display_get_window_from_id (MetaDisplay *display,
                                 uint64_t     window_id)
{
  g_autoptr (GSList) windows = NULL;
  GSList *l;

  windows = meta_display_list_windows (display, META_LIST_DEFAULT);
  for (l = windows; l; l = l->next)
    {
      MetaWindow *window = l->data;

      if (window->id == window_id)
        return window;
    }

  return NULL;
}

uint64_t
meta_display_generate_window_id (MetaDisplay *display)
{
  return gr8_capture_window_id_allocate (g_random_int);
}

guint32
meta_display_allocate_window_sequence (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  return gr8_display_window_sequence_allocate (&priv->window_sequence);
}

/**
 * meta_display_get_sound_player:
 * @display: a #MetaDisplay
 *
 * Returns: (transfer none): The sound player of the display
 */
MetaSoundPlayer *
meta_display_get_sound_player (MetaDisplay *display)
{
  return display->sound_player;
}

/**
 * meta_display_get_selection:
 * @display: a #MetaDisplay
 *
 * Returns: (transfer none): The selection manager of the display
 */
MetaSelection *
meta_display_get_selection (MetaDisplay *display)
{
  return display->selection;
}

#ifdef WITH_VERBOSE_MODE
static const char* meta_window_queue_names[META_N_QUEUE_TYPES] =
  {
    "calc-showing",
    "move-resize",
  };
#endif

static void
warn_on_incorrectly_unmanaged_window (MetaWindow *window)
{
  g_warn_if_fail (!window->unmanaging);
}

static void
update_window_visibilities (MetaDisplay *display,
                            GList       *windows)
{
  g_autoptr (GList) unplaced = NULL;
  g_autoptr (GList) should_show = NULL;
  g_autoptr (GList) should_hide = NULL;
  GList *l;

  COGL_TRACE_BEGIN_SCOPED (MetaDisplayUpdateVisibility,
                           "Meta::Display::update_window_visibilities()");

  for (l = windows; l; l = l->next)
    {
      MetaWindow *window = l->data;

      if (!window->placed)
        unplaced = g_list_prepend (unplaced, window);
      else if (meta_window_should_be_showing (window))
        should_show = g_list_prepend (should_show, window);
      else
        should_hide = g_list_prepend (should_hide, window);
    }

  /* Sort bottom to top */
  unplaced = g_list_sort (unplaced, meta_window_stack_position_compare);
  should_hide = g_list_sort (should_hide, meta_window_stack_position_compare);

  /* Sort top to bottom */
  should_show = g_list_sort (should_show, meta_window_stack_position_compare);
  should_show = g_list_reverse (should_show);

  COGL_TRACE_BEGIN_SCOPED (MetaDisplayShowUnplacedWindows,
                           "Meta::Display::update_window_visibilities#show_unplaced()");
  g_list_foreach (unplaced, (GFunc) meta_window_update_visibility, NULL);
  COGL_TRACE_END (MetaDisplayShowUnplacedWindows);

  meta_stack_freeze (display->stack);

  COGL_TRACE_BEGIN_SCOPED (MetaDisplayShowWindows,
                           "Meta::Display::update_window_visibilities#show()");
  g_list_foreach (should_show, (GFunc) meta_window_update_visibility, NULL);
  COGL_TRACE_END (MetaDisplayShowWindows);

  COGL_TRACE_BEGIN_SCOPED (MetaDisplayHideWindows,
                           "Meta::Display::update_window_visibilities#hide()");
  g_list_foreach (should_hide, (GFunc) meta_window_update_visibility, NULL);
  COGL_TRACE_END (MetaDisplayHideWindows);

  meta_stack_thaw (display->stack);

  g_list_foreach (windows, (GFunc) meta_window_clear_queued, NULL);

  g_signal_emit (display, display_signals[WINDOW_VISIBILITY_UPDATED], 0,
                 unplaced, should_show, should_hide);

  g_list_foreach (windows, (GFunc) warn_on_incorrectly_unmanaged_window, NULL);
}

static void
move_resize (MetaDisplay *display,
             GList       *windows)
{
  g_list_foreach (windows, (GFunc) meta_window_idle_move_resize, NULL);
  g_list_foreach (windows, (GFunc) warn_on_incorrectly_unmanaged_window, NULL);
}

typedef void (* WindowQueueFunc) (MetaDisplay *display,
                                  GList       *windows);

static const WindowQueueFunc window_queue_func[META_N_QUEUE_TYPES] =
{
  update_window_visibilities,
  move_resize,
};

static gboolean
window_queue_run_later_func (gpointer user_data)
{
  MetaQueueRunData *run_data = user_data;
  g_autoptr (MetaDisplay) display = g_object_ref (run_data->display);
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  g_autolist (GObject) windows = NULL;
  int queue_idx = run_data->queue_idx;

  windows = gr8_display_window_queue_take (&priv->window_queues, queue_idx);
  window_queue_func[queue_idx] (display, windows);

  return G_SOURCE_REMOVE;
}

static guint
schedule_window_queue_later (MetaDisplay *display,
                             MetaLaters  *laters,
                             guint        queue_idx)
{
  static const MetaLaterType queue_phases[META_N_QUEUE_TYPES] =
  {
    META_LATER_CALC_SHOWING,
    META_LATER_RESIZE,
  };
  MetaQueueRunData *run_data = g_new (MetaQueueRunData, 1);

  *run_data = (MetaQueueRunData) { display, queue_idx };
  return meta_laters_add (laters, queue_phases[queue_idx],
                         window_queue_run_later_func, run_data, g_free);
}

void
meta_display_queue_window (MetaDisplay   *display,
                           MetaWindow    *window,
                           MetaQueueType  queue_types)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  MetaCompositor *compositor = display->compositor;
  MetaLaters *laters = meta_compositor_get_laters (compositor);
  int queue_idx;

  for (queue_idx = 0; queue_idx < META_N_QUEUE_TYPES; queue_idx++)
    {
      if (!(queue_types & 1 << queue_idx))
        continue;

      meta_topic (META_DEBUG_WINDOW_STATE,
                  "Queueing %s for window '%s'",
                  meta_window_queue_names[queue_idx],
                  meta_window_get_description (window));

      gr8_display_window_queue_prepend (&priv->window_queues, queue_idx,
                                        display, laters, window,
                                        schedule_window_queue_later);
    }
}

void
meta_display_unqueue_window (MetaDisplay   *display,
                             MetaWindow    *window,
                             MetaQueueType  queue_types)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  MetaCompositor *compositor = display->compositor;
  MetaLaters *laters = meta_compositor_get_laters (compositor);
  int queue_idx;

  for (queue_idx = 0; queue_idx < META_N_QUEUE_TYPES; queue_idx++)
    {
      if (!(queue_types & 1 << queue_idx))
        continue;

      meta_topic (META_DEBUG_WINDOW_STATE,
                  "Unqueuing %s for window '%s'",
                  meta_window_queue_names[queue_idx],
                  window->desc);

      gr8_display_window_queue_remove (&priv->window_queues, queue_idx,
                                       laters, window, meta_laters_remove);
    }
}

void
meta_display_flush_queued_window (MetaDisplay   *display,
                                  MetaWindow    *window,
                                  MetaQueueType  queue_types)
{
  g_autoptr (GList) windows = NULL;
  g_autoptr (MetaWindow) held_window = g_object_ref (window);
  int queue_idx;

  meta_display_unqueue_window (display, window, queue_types);

  windows = g_list_prepend (windows, held_window);

  for (queue_idx = 0; queue_idx < META_N_QUEUE_TYPES; queue_idx++)
    {
      if (!(queue_types & 1 << queue_idx))
        continue;

      meta_topic (META_DEBUG_WINDOW_STATE,
                  "Running %s for window '%s'",
                  meta_window_queue_names[queue_idx],
                  window->desc);

      window_queue_func[queue_idx] (display, windows);
    }
}

typedef enum
{
  GR8_POINTER_NONE,
  GR8_POINTER_FOCUS,
  GR8_POINTER_CLEAR,
  GR8_POINTER_WAIT_FOR_REST,
  GR8_POINTER_RAISE,
  GR8_POINTER_SET_MOUSE_MODE,
} Gr8PointerAction;

typedef struct
{
  int mode;
  gboolean sticky_focus;
  float sticky_distance;
  gboolean changes_on_rest;
} Gr8PointerEnter;

G_STATIC_ASSERT (G_DESKTOP_FOCUS_MODE_CLICK == 0);
G_STATIC_ASSERT (G_DESKTOP_FOCUS_MODE_SLOPPY == 1);
G_STATIC_ASSERT (G_DESKTOP_FOCUS_MODE_MOUSE == 2);

__attribute__ ((visibility ("hidden")))
void gr8_focus_pointer_enter (Gr8PointerEnter  event,
                              gboolean       (*is_dock) (gpointer),
                              void           (*apply) (gpointer, Gr8PointerAction),
                              gpointer          context);

__attribute__ ((visibility ("hidden")))
Gr8PointerAction gr8_focus_pointer_target (int      mode,
                                          gboolean has_target,
                                          gboolean override_redirect,
                                          gboolean desktop,
                                          gboolean has_focus);

static gboolean
focus_mouse_mode (MetaDisplay *display,
                  MetaWindow  *window,
                  uint32_t     timestamp_ms)
{
  g_autoptr (MetaWindow) held_window = window ? g_object_ref (window) : NULL;
  guint64 generation = meta_display_get_focus_operation (display);
  int closing = display->closing;
  MetaWindow *previous = meta_display_get_focus_window (display);
  gboolean previous_focus_unmanaging = previous && previous->unmanaging;

  switch (gr8_focus_pointer_target (meta_prefs_get_focus_mode (),
                                    held_window != NULL,
                                    held_window && held_window->override_redirect,
                                    held_window && held_window->type == META_WINDOW_DESKTOP,
                                    previous != NULL))
    {
    case GR8_POINTER_NONE:
      break;
    case GR8_POINTER_FOCUS:
      meta_topic (META_DEBUG_FOCUS,
                  "Focusing %s at time %u.", held_window->desc, timestamp_ms);

      meta_window_focus (held_window, timestamp_ms);

      if (display->closing != closing ||
          !meta_window_focus_request_is_current (held_window, generation,
                                                 previous_focus_unmanaging))
        return FALSE;

      if (meta_prefs_get_auto_raise ())
        meta_display_queue_autoraise_callback (display, held_window);
      else
        meta_topic (META_DEBUG_FOCUS, "Auto raise is disabled");
      break;
    case GR8_POINTER_CLEAR:
      meta_topic (META_DEBUG_FOCUS,
                  "Unsetting focus from %s due to mouse entering "
                  "the DESKTOP window",
                  previous->desc);
      meta_display_unset_input_focus (display, timestamp_ms);
      break;
    default:
      g_assert_not_reached ();
    }

  return TRUE;
}

static Gr8PointerPosition
sample_pointer_position (MetaDisplay *display)
{
  MetaBackend *backend = backend_from_display (display);
  MetaCursorTracker *cursor_tracker = meta_backend_get_cursor_tracker (backend);
  graphene_point_t point;

  meta_cursor_tracker_get_pointer (cursor_tracker, &point, NULL);

  return (Gr8PointerPosition) { (int) point.x, (int) point.y };
}

static gboolean
rest_target_unmanaging (MetaWindow *window)
{
  return window->unmanaging;
}

static void
focus_on_pointer_rest (MetaDisplay *display,
                       MetaWindow  *window)
{
  focus_mouse_mode (display, window,
                    meta_display_get_current_time_roundtrip (display));
}

/* The interval, in milliseconds, we use in focus-follows-mouse
 * mode to check whether the pointer has stopped moving after a
 * crossing event.
 */
static guint
attach_pointer_rest_source (GSourceFunc    callback,
                            gpointer       data,
                            GDestroyNotify destroy)
{
  guint source = mtk_timeout_add_full (G_PRIORITY_DEFAULT, 25,
                                      callback, data, destroy);

  mtk_source_set_name_by_id (source, "[mutter] focus_on_pointer_rest_callback");
  return source;
}

static const Gr8PointerRestServices pointer_rest_services = {
  .attach = attach_pointer_rest_source,
  .remove = mtk_source_remove,
  .mode = meta_prefs_get_focus_mode,
  .unmanaging = rest_target_unmanaging,
  .position = sample_pointer_position,
  .has_pointer = meta_window_has_pointer,
  .focus = focus_on_pointer_rest,
};

static void
queue_pointer_rest_callback (MetaDisplay *display,
                             MetaWindow  *window,
                             int          pointer_x,
                             int          pointer_y)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  gr8_pointer_rest_queue (&priv->pointer_rest, display, window, pointer_x, pointer_y);
}

static void
on_pointer_window_unmanaging (MetaWindow  *window,
                              MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  clear_observed_window (&priv->pointer_window);
}

typedef struct
{
  MetaDisplay *display;
  MetaWindow *window;
  uint32_t timestamp;
  int root_x;
  int root_y;
  gboolean current;
} Gr8PointerEnterContext;

static gboolean
pointer_window_is_dock (gpointer data)
{
  Gr8PointerEnterContext *context = data;
  MetaWindow *window = context->window;

  return context->current && window &&
         !window->unmanaging && window->type == META_WINDOW_DOCK;
}

static void
apply_pointer_enter_action (gpointer         data,
                            Gr8PointerAction action)
{
  Gr8PointerEnterContext *context = data;

  switch (action)
    {
    case GR8_POINTER_WAIT_FOR_REST:
      queue_pointer_rest_callback (context->display, context->window,
                                   context->root_x, context->root_y);
      break;
    case GR8_POINTER_FOCUS:
      context->current = focus_mouse_mode (context->display,
                                           context->window, context->timestamp);
      break;
    case GR8_POINTER_RAISE:
      meta_window_raise (context->window);
      break;
    case GR8_POINTER_SET_MOUSE_MODE:
      context->display->mouse_mode = TRUE;
      break;
    default:
      g_assert_not_reached ();
    }
}

void
meta_display_handle_window_enter (MetaDisplay *display,
                                  MetaWindow  *window,
                                  uint32_t     timestamp_ms,
                                  int          root_x,
                                  int          root_y)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  g_autoptr (MetaWindow) held_window = window ? g_object_ref (window) : NULL;
  g_autoptr (GObject) hold_display = g_object_ref (G_OBJECT (display));
  Gr8PointerEnterContext context = {
    .display = display,
    .window = held_window,
    .timestamp = timestamp_ms,
    .root_x = root_x,
    .root_y = root_y,
    .current = TRUE,
  };
  Gr8PointerEnter event;
  Gr8StickyMouseFocusStatus sticky;

  if (gr8_observed_window_get (&priv->pointer_window) != window)
    observe_window (&priv->pointer_window, display, window,
                    G_CALLBACK (on_pointer_window_unmanaging));

  sticky = gr8_sticky_mouse_focus_status (&priv->mouse_focus);
  event = (Gr8PointerEnter) {
    .mode = meta_prefs_get_focus_mode (),
    .sticky_focus = sticky.has_target,
    .sticky_distance = sticky.distance,
    .changes_on_rest = meta_prefs_get_focus_change_on_pointer_rest (),
  };
  gr8_focus_pointer_enter (event, pointer_window_is_dock,
                           apply_pointer_enter_action, &context);
}

static void
clear_sticky_mouse_focus (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  clear_observed_window (gr8_sticky_mouse_focus_target (&priv->mouse_focus));
}

static gboolean
invalidate_mouse_focus_cb (gpointer user_data)
{
  MetaDisplay *display = META_DISPLAY (user_data);
  g_autoptr (GObject) hold_display = g_object_ref (G_OBJECT (display));
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  if (!display->closing)
    focus_mouse_mode (display, gr8_observed_window_get (&priv->pointer_window),
                      META_CURRENT_TIME);

  gr8_sticky_mouse_focus_finish_idle (&priv->mouse_focus);
  return G_SOURCE_REMOVE;
}

static void
invalidate_sticky_mouse_focus (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);

  gr8_sticky_mouse_focus_queue_idle (&priv->mouse_focus,
                                     invalidate_mouse_focus_cb, display);
  clear_sticky_mouse_focus (display);
}

static void
on_mouse_focus_sticky_focus_unmanaged (MetaWindow  *window,
                                       MetaDisplay *display)
{
  clear_sticky_mouse_focus (display);
}

void
meta_display_maybe_update_sticky_mouse_focus (MetaDisplay *display)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  MetaWindow *window;

  switch (meta_prefs_get_focus_mode ())
    {
    case G_DESKTOP_FOCUS_MODE_SLOPPY:
    case G_DESKTOP_FOCUS_MODE_MOUSE:
      break;
    case G_DESKTOP_FOCUS_MODE_CLICK:
      return;
    }

  clear_sticky_mouse_focus (display);

  window = meta_display_get_focus_window (display);
  if (window)
    {
      MetaBackend *backend = backend_from_display (display);
      ClutterBackend *clutter_backend =
        meta_backend_get_clutter_backend (backend);
      ClutterStage *stage = CLUTTER_STAGE (meta_backend_get_stage (backend));
      ClutterSprite *sprite =
        clutter_backend_get_pointer_sprite (clutter_backend, stage);
      graphene_point_t position;
      gulong handler;

      handler =
        g_signal_connect (window, "unmanaging",
                          G_CALLBACK (on_mouse_focus_sticky_focus_unmanaged),
                          display);
      gr8_observed_window_set (gr8_sticky_mouse_focus_target (&priv->mouse_focus),
                               window, handler);
      clutter_sprite_get_coords (sprite, &position);
      gr8_sticky_mouse_focus_start (&priv->mouse_focus, position);
    }
}

void
meta_display_handle_sticky_mouse_focus_event (MetaDisplay        *display,
                                              const ClutterEvent *event)
{
  MetaDisplayPrivate *priv = meta_display_get_instance_private (display);
  graphene_point_t pointer_position;

  if (!gr8_sticky_mouse_focus_status (&priv->mouse_focus).has_target)
    return;

  clutter_event_get_position (event, &pointer_position);
  if (gr8_sticky_mouse_focus_motion (&priv->mouse_focus, pointer_position,
                                     graphene_point_distance))
    invalidate_sticky_mouse_focus (display);
}
