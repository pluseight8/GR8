/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/* Mutter X display handler */

/*
 * Copyright (C) 2001 Havoc Pennington
 * Copyright (C) 2002 Red Hat, Inc.
 * Copyright (C) 2003 Rob Adams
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

#pragma once

#include "meta/display.h"

#include <glib.h>

#include "clutter/clutter.h"
#include "core/keybindings-private.h"
#include "core/meta-pad-action-mapper.h"
#include "core/meta-private-enums.h"
#include "core/meta-tool-action-mapper.h"
#include "core/stack-tracker.h"
#include "core/startup-notification-private.h"
#include "meta/barrier.h"
#include "meta/boxes.h"
#include "meta/common.h"
#include "meta/meta-selection.h"
#include "meta/prefs.h"
#ifdef HAVE_XWAYLAND
#include "meta/meta-x11-types.h"
#endif

typedef struct _MetaBell       MetaBell;
typedef struct _MetaStack      MetaStack;

typedef enum
{
  META_LIST_DEFAULT                   = 0,      /* normal windows */
  META_LIST_INCLUDE_OVERRIDE_REDIRECT = 1 << 0, /* normal and O-R */
  META_LIST_SORTED                    = 1 << 1, /* sort list by mru */
} MetaListWindowsFlags;

#define _NET_WM_STATE_REMOVE        0    /* remove/unset property */
#define _NET_WM_STATE_ADD           1    /* add/set property */
#define _NET_WM_STATE_TOGGLE        2    /* toggle property  */

typedef void (* MetaDisplayWindowFunc) (MetaWindow *window,
                                        gpointer    user_data);


/* To avoid ifdefing MetaX11Display usage when built without X11 support */
#ifndef HAVE_XWAYLAND
typedef struct _MetaX11Display MetaX11Display;
#endif

typedef struct
{
  guint storage[3];
} Gr8DisplayEventState;

#pragma GCC visibility push(hidden)
void gr8_display_event_state_init (Gr8DisplayEventState *state);
guint32 gr8_display_event_time (const Gr8DisplayEventState *state);
void gr8_display_event_time_set (const Gr8DisplayEventState *state,
                                 guint32                     timestamp);
gboolean gr8_display_event_dispatch (const Gr8DisplayEventState *state,
                                     guint32                     timestamp,
                                     MetaDisplay                *display,
                                     const ClutterEvent         *event,
                                     ClutterActor               *event_actor,
                                     gboolean                  (* handle) (MetaDisplay *,
                                                                           const ClutterEvent *,
                                                                           ClutterActor *));
void gr8_display_event_filter_install (const Gr8DisplayEventState *state,
                                       MetaDisplay                *display,
                                       guint                     (* schedule) (MetaDisplay *));
void gr8_display_event_filter_clear (const Gr8DisplayEventState *state,
                                     void                       (* remove) (guint));
#pragma GCC visibility pop

struct _MetaDisplay
{
  GObject parent_instance;

  MetaX11Display *x11_display;

  Gr8DisplayEventState event_state;

  /* Our best guess as to the "currently" focused window (that is, the
   * window that we expect will be focused at the point when the X
   * server processes our next request), and the serial of the request
   * or event that caused this.
   */
  MetaWindow *focus_window;

  /* whether we're using mousenav (only relevant for sloppy&mouse focus modes;
   * !mouse_mode means "keynav mode")
   */
  guint mouse_mode : 1;

  /* Pings which we're waiting for a reply from */
  MetaKeyBindingManager key_binding_manager;

  /* Opening the display */
  unsigned int display_opening : 1;

  /* Closing down the display */
  int closing;

  /* Managed by compositor.c */
  MetaCompositor *compositor;

  ClutterActor *current_pad_osd;
  MetaPadActionMapper *pad_action_mapper;
  MetaToolActionMapper *tool_action_mapper;

  MetaStartupNotification *startup_notification;

  MetaStack *stack;
  MetaStackTracker *stack_tracker;

  MetaBell *bell;
  int64_t last_visual_bell_time_us;
  MetaWorkspaceManager *workspace_manager;

  MetaSoundPlayer *sound_player;

  MetaSelectionSource *selection_source;
  GBytes *saved_clipboard;
  gchar *saved_clipboard_mimetype;
  MetaSelection *selection;
  GCancellable *saved_clipboard_cancellable;
};

struct _MetaDisplayClass
{
  GObjectClass parent_class;
};

__attribute__ ((visibility ("hidden")))
gboolean gr8_xserver_time_is_before (guint64 time1,
                                     guint64 time2);

/**
 * XSERVER_TIME_IS_BEFORE:
 *
 * See the docs for meta_display_xserver_time_is_before().
 */
#define XSERVER_TIME_IS_BEFORE(time1, time2) \
  gr8_xserver_time_is_before ((time1), (time2))

MetaDisplay * meta_display_new (MetaContext  *context,
                                GVariant     *plugin_options,
                                GError      **error);

#ifdef HAVE_XWAYLAND
void meta_display_manage_all_xwindows (MetaDisplay *display);
#endif

/* Each MetaWindow is uniquely identified by a 64-bit "stamp"; unlike a
 * a MetaWindow *, a stamp will never be recycled
 */
MetaWindow* meta_display_lookup_stamp     (MetaDisplay *display,
                                           guint64      stamp);
void        meta_display_register_stamp   (MetaDisplay *display,
                                           guint64      stamp,
                                           MetaWindow  *window);
void        meta_display_unregister_stamp (MetaDisplay *display,
                                           guint64      stamp);

/* A "stack id" is a XID or a stamp */
#define META_STACK_ID_IS_X11(id) ((id) < G_GUINT64_CONSTANT(0x100000000))

META_EXPORT_TEST
MetaWindow* meta_display_lookup_stack_id   (MetaDisplay *display,
                                            guint64      stack_id);

/* for debug logging only; returns a human-description of the stack
 * ID - a small number of buffers are recycled, so the result must
 * be used immediately or copied */
const char *meta_display_describe_stack_id (MetaDisplay *display,
                                            guint64      stack_id);

void        meta_display_register_wayland_window   (MetaDisplay *display,
                                                    MetaWindow  *window);
void        meta_display_unregister_wayland_window (MetaDisplay *display,
                                                    MetaWindow  *window);

void        meta_display_notify_window_created (MetaDisplay  *display,
                                                MetaWindow   *window);

META_EXPORT_TEST
GSList*     meta_display_list_windows        (MetaDisplay          *display,
                                              MetaListWindowsFlags  flags);

void meta_display_ping_window      (MetaWindow  *window,
                                    guint32      serial);
void meta_display_pong_for_serial  (MetaDisplay *display,
                                    guint32      serial);

MetaGravity meta_resize_gravity_from_grab_op (MetaGrabOp op);

gboolean meta_grab_op_is_moving   (MetaGrabOp op);
gboolean meta_grab_op_is_resizing (MetaGrabOp op);
gboolean meta_grab_op_is_mouse    (MetaGrabOp op);

void meta_display_queue_autoraise_callback  (MetaDisplay *display,
                                             MetaWindow  *window);
gboolean meta_display_is_autoraise_target (MetaDisplay *display,
                                          MetaWindow  *window);
void meta_display_remove_autoraise_callback (MetaDisplay *display);

void meta_display_overlay_key_activate (MetaDisplay *display);
void meta_display_accelerator_activate (MetaDisplay           *display,
                                        guint                  action,
                                        const ClutterEvent    *event);
void meta_display_accelerator_deactivate (MetaDisplay           *display,
                                          guint                  action,
                                          const ClutterEvent    *event);
void meta_display_modifiers_accelerator_activate (MetaDisplay *display);

guint64 meta_display_get_focus_operation (MetaDisplay *display);

__attribute__ ((visibility ("hidden")))
gboolean gr8_focus_request_owns_effects (guint64  before,
                                          guint64  after,
                                          gboolean committed_expected_target);

void meta_display_sanity_check_timestamps (MetaDisplay *display,
                                           guint32      timestamp);

__attribute__ ((visibility ("hidden")))
void meta_display_note_user_time (MetaDisplay *display,
                                  guint32      timestamp);

void meta_display_remove_pending_pings_for_window (MetaDisplay *display,
                                                   MetaWindow  *window);

gboolean meta_display_show_resize_popup (MetaDisplay  *display,
                                         gboolean      show,
                                         MtkRectangle *rect,
                                         int           display_w,
                                         int           display_h);

gboolean meta_display_windows_are_interactable (MetaDisplay *display);

void meta_display_queue_focus (MetaDisplay *display,
                               MetaWindow  *window);

void meta_display_show_tablet_mapping_notification (MetaDisplay        *display,
                                                    ClutterInputDevice *pad,
                                                    const gchar        *pretty_name);

void meta_display_notify_pad_group_switch (MetaDisplay        *display,
                                           ClutterInputDevice *pad,
                                           const gchar        *pretty_name,
                                           guint               n_group,
                                           guint               n_mode,
                                           guint               n_modes);

void meta_display_restacked (MetaDisplay *display);

gboolean meta_display_apply_startup_properties (MetaDisplay *display,
                                                MetaWindow  *window);

void meta_display_queue_workarea_recalc  (MetaDisplay *display);
void meta_display_queue_check_fullscreen (MetaDisplay *display);

MetaWindow *meta_display_get_window_from_id (MetaDisplay *display,
                                             uint64_t     window_id);
guint32     meta_display_allocate_window_sequence (MetaDisplay *display);
uint64_t    meta_display_generate_window_id (MetaDisplay *display);

void meta_display_init_x11 (MetaDisplay         *display,
                            GCancellable        *cancellable,
                            GAsyncReadyCallback  callback,
                            gpointer             user_data);
gboolean meta_display_init_x11_finish (MetaDisplay   *display,
                                       GAsyncResult  *result,
                                       GError       **error);

void     meta_display_shutdown_x11 (MetaDisplay  *display);

void meta_display_queue_window (MetaDisplay   *display,
                                MetaWindow    *window,
                                MetaQueueType  queue_types);

void meta_display_unqueue_window (MetaDisplay   *display,
                                  MetaWindow    *window,
                                  MetaQueueType  queue_types);

void meta_display_flush_queued_window (MetaDisplay   *display,
                                       MetaWindow    *window,
                                       MetaQueueType  queue_types);

gboolean meta_display_process_captured_input (MetaDisplay        *display,
                                              const ClutterEvent *event);

void meta_display_cancel_input_capture (MetaDisplay *display);

void meta_display_handle_window_enter (MetaDisplay *display,
                                       MetaWindow  *window,
                                       uint32_t     timestamp_ms,
                                       int          root_x,
                                       int          root_y);

void meta_display_maybe_update_sticky_mouse_focus (MetaDisplay *display);

void meta_display_handle_sticky_mouse_focus_event (MetaDisplay        *display,
                                                   const ClutterEvent *event);
