/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/* Mutter window placement */

/*
 * Copyright (C) 2001 Havoc Pennington
 * Copyright (C) 2002, 2003 Red Hat, Inc.
 * Copyright (C) 2003 Rob Adams
 * Copyright (C) 2005 Elijah Newren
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

#include "core/place.h"

#include <string.h>

#include "backends/meta-backend-private.h"
#include "backends/meta-logical-monitor-private.h"
#include "core/boxes-private.h"
#include "core/window-private.h"
#include "meta/meta-backend.h"
#include "meta/prefs.h"
#include "meta/workspace.h"

#ifdef HAVE_XWAYLAND
#include "x11/window-x11-private.h"
#endif

G_STATIC_ASSERT (META_PLACEMENT_ANCHOR_TOP == (1 << 0));
G_STATIC_ASSERT (META_PLACEMENT_ANCHOR_BOTTOM == (1 << 1));
G_STATIC_ASSERT (META_PLACEMENT_ANCHOR_LEFT == (1 << 2));
G_STATIC_ASSERT (META_PLACEMENT_ANCHOR_RIGHT == (1 << 3));
G_STATIC_ASSERT (META_PLACEMENT_GRAVITY_TOP == (1 << 0));
G_STATIC_ASSERT (META_PLACEMENT_GRAVITY_BOTTOM == (1 << 1));
G_STATIC_ASSERT (META_PLACEMENT_GRAVITY_LEFT == (1 << 2));
G_STATIC_ASSERT (META_PLACEMENT_GRAVITY_RIGHT == (1 << 3));

__attribute__ ((visibility ("hidden")))
void gr8_anchored_position (const MtkRectangle *anchor_rect,
                            guint               anchor,
                            guint               gravity,
                            int                 width,
                            int                 height,
                            int                 offset_x,
                            int                 offset_y,
                            int                *rel_x,
                            int                *rel_y);

void
meta_window_process_placement (MetaWindow        *window,
                               MetaPlacementRule *placement_rule,
                               int               *rel_x,
                               int               *rel_y)
{
  gr8_anchored_position (&placement_rule->anchor_rect,
                         placement_rule->anchor, placement_rule->gravity,
                         placement_rule->width, placement_rule->height,
                         placement_rule->offset_x, placement_rule->offset_y,
                         rel_x, rel_y);
}

typedef struct
{
  MtkRectangle frame;
  guint        window_type;
} PlacementWindow;

typedef struct
{
  MtkRectangle frame;
  guint        window_type;
  guint        attributes;
  int          titlebar_height;
} WindowPlacement;

typedef struct
{
  MtkRectangle     rect;
  PlacementWindow  focus;
  MtkRectangle     window_frame;
  PlacementWindow *windows;
  gsize            count;
} PlacementData;

typedef struct
{
  MetaWindow         *window;
  MetaBackend        *backend;
  MetaLogicalMonitor *monitor;
  PlacementWindow    *windows;
} PlacementContext;

enum
{
  PLACEMENT_POSITION_USER    = 1 << 0,
  PLACEMENT_POSITION_PROGRAM = 1 << 1,
  PLACEMENT_DENIED_FOCUS      = 1 << 2,
  PLACEMENT_WAYLAND          = 1 << 3,
  PLACEMENT_SHOWING_FIRST    = 1 << 4,
  PLACEMENT_CAN_MAXIMIZE     = 1 << 5,
};

enum
{
  PLACEMENT_DISABLE_WORKAROUNDS,
  PLACEMENT_HONOR_USER_POSITION,
  PLACEMENT_HONOR_POSITION_HINTS,
  PLACEMENT_WINDOW_MONITOR,
  PLACEMENT_POINTER_MONITOR,
  PLACEMENT_PRIMARY_MONITOR,
  PLACEMENT_READ_WORK_AREA,
  PLACEMENT_READ_PARENT,
  PLACEMENT_CENTERED_OVER_PARENT,
  PLACEMENT_COLLECT_WINDOWS,
  PLACEMENT_CENTER_PREFERENCE,
  PLACEMENT_CENTERED_ON_MONITOR,
  PLACEMENT_READ_DIRECTION,
  PLACEMENT_READ_FIRST_FIT_AREA,
  PLACEMENT_CHECK_MODAL_APPLICATION,
  PLACEMENT_READ_FOCUS_FRAMES,
  PLACEMENT_READ_FOCUS_WORK_AREA,
  PLACEMENT_MOVED_MODAL,
  PLACEMENT_AUTO_MAXIMIZE_PREFERENCE,
  PLACEMENT_QUEUE_AUTO_MAXIMIZE,
};

G_STATIC_ASSERT (sizeof (PlacementWindow) == sizeof (int) * 5);
G_STATIC_ASSERT (sizeof (WindowPlacement) == sizeof (int) * 7);
G_STATIC_ASSERT (G_STRUCT_OFFSET (PlacementWindow, window_type) == sizeof (int) * 4);
G_STATIC_ASSERT (G_STRUCT_OFFSET (WindowPlacement, window_type) == sizeof (int) * 4);
G_STATIC_ASSERT (G_STRUCT_OFFSET (WindowPlacement, attributes) == sizeof (int) * 5);
G_STATIC_ASSERT (G_STRUCT_OFFSET (WindowPlacement, titlebar_height) == sizeof (int) * 6);
G_STATIC_ASSERT (G_ALIGNOF (PlacementWindow) == G_ALIGNOF (int));
G_STATIC_ASSERT (G_ALIGNOF (WindowPlacement) == G_ALIGNOF (int));

G_STATIC_ASSERT (META_WINDOW_NORMAL == 0);
G_STATIC_ASSERT (META_WINDOW_DIALOG == 3);
G_STATIC_ASSERT (META_WINDOW_MODAL_DIALOG == 4);
G_STATIC_ASSERT (META_WINDOW_TOOLBAR == 5);
G_STATIC_ASSERT (META_WINDOW_MENU == 6);
G_STATIC_ASSERT (META_WINDOW_UTILITY == 7);
G_STATIC_ASSERT (META_WINDOW_SPLASHSCREEN == 8);

__attribute__ ((visibility ("hidden")))
void gr8_place_window (gpointer         context,
                       WindowPlacement *placement,
                       gboolean       (*apply) (gpointer, guint, PlacementData *));

static PlacementWindow *
snapshot_relevant_windows (MetaWindow *window,
                           gsize      *count)
{
  g_autoptr (GSList) all_windows = NULL;
  PlacementWindow *snapshot;
  gsize length, next;
  GSList *l;

  all_windows = meta_display_list_windows (window->display, META_LIST_DEFAULT);
  length = g_slist_length (all_windows);
  snapshot = g_new (PlacementWindow, length);
  next = length;

  for (l = all_windows; l; l = l->next)
    {
      MetaWindow *other_window = l->data;
      PlacementWindow *entry;

      if (other_window == window)
        continue;

      if (!meta_window_showing_on_its_workspace (other_window))
        continue;

      if (!window->on_all_workspaces &&
          !meta_window_located_on_workspace (other_window, window->workspace))
        continue;

      /* Preserve the order of the prepended list used by placement. */
      entry = &snapshot[--next];
      meta_window_get_frame_rect (other_window, &entry->frame);
      entry->window_type = other_window->type;
    }

  *count = length - next;
  if (next != 0 && *count != 0)
    memmove (snapshot, snapshot + next, *count * sizeof (*snapshot));
  return snapshot;
}

static gboolean
apply_placement_effect (gpointer       user_data,
                        guint          effect,
                        PlacementData *data)
{
  PlacementContext *context = user_data;
  MetaWindow *window = context->window;
  MetaWindow *focus_window;
  MetaWindow *parent;
  MetaMonitorManager *monitor_manager;

  switch (effect)
    {
    case PLACEMENT_DISABLE_WORKAROUNDS:
      return meta_prefs_get_disable_workarounds ();

    case PLACEMENT_HONOR_USER_POSITION:
      meta_topic (META_DEBUG_PLACEMENT,
                  "Honoring USER_POSITION for %s instead of using placement algorithm",
                  window->desc);
      return TRUE;

    case PLACEMENT_HONOR_POSITION_HINTS:
      meta_topic (META_DEBUG_PLACEMENT,
                  "Not placing window with PROGRAM_POSITION or USER_POSITION set");
      return TRUE;

    case PLACEMENT_WINDOW_MONITOR:
      context->monitor = meta_window_get_main_logical_monitor (window);
      g_warn_if_fail (context->monitor);
      if (context->monitor)
        data->rect = context->monitor->rect;
      return context->monitor != NULL;

    case PLACEMENT_POINTER_MONITOR:
      context->monitor = meta_backend_get_current_logical_monitor (context->backend);
      g_warn_if_fail (context->monitor);
      if (context->monitor)
        data->rect = context->monitor->rect;
      return context->monitor != NULL;

    case PLACEMENT_PRIMARY_MONITOR:
      monitor_manager = meta_backend_get_monitor_manager (context->backend);
      context->monitor =
        meta_monitor_manager_get_primary_logical_monitor (monitor_manager);
      if (context->monitor)
        data->rect = context->monitor->rect;
      return context->monitor != NULL;

    case PLACEMENT_READ_WORK_AREA:
      meta_window_get_work_area_for_logical_monitor (window, context->monitor,
                                                    &data->rect);
      return TRUE;

    case PLACEMENT_READ_PARENT:
      parent = meta_window_get_transient_for (window);
      if (!parent)
        return FALSE;
      meta_window_get_frame_rect (parent, &data->rect);
      return TRUE;

    case PLACEMENT_CENTERED_OVER_PARENT:
      meta_topic (META_DEBUG_PLACEMENT,
                  "Centered window %s over transient parent",
                  window->desc);
      return TRUE;

    case PLACEMENT_COLLECT_WINDOWS:
      context->windows = snapshot_relevant_windows (window, &data->count);
      data->windows = context->windows;
      return TRUE;

    case PLACEMENT_CENTER_PREFERENCE:
      return meta_prefs_get_center_new_windows ();

    case PLACEMENT_CENTERED_ON_MONITOR:
      meta_topic (META_DEBUG_PLACEMENT, "Centered window %s on monitor %d",
                  window->desc, context->monitor->number);
      return TRUE;

    case PLACEMENT_READ_DIRECTION:
      return clutter_get_text_direction () == CLUTTER_TEXT_DIRECTION_LTR;

    case PLACEMENT_READ_FIRST_FIT_AREA:
#ifdef WITH_VERBOSE_MODE
      {
        char monitor_location_string[RECT_LENGTH];

        meta_rectangle_to_string (&context->monitor->rect, monitor_location_string);
        meta_topic (META_DEBUG_PLACEMENT, "Natural monitor is %s",
                    monitor_location_string);
      }
#endif
      meta_window_get_work_area_for_logical_monitor (window, context->monitor,
                                                    &data->rect);
      return TRUE;

    case PLACEMENT_CHECK_MODAL_APPLICATION:
#ifdef HAVE_XWAYLAND
      focus_window = meta_display_get_focus_window (window->display);
      return focus_window && meta_window_x11_same_application (window, focus_window);
#else
      return TRUE;
#endif

    case PLACEMENT_READ_FOCUS_FRAMES:
      focus_window = meta_display_get_focus_window (window->display);
      if (!focus_window)
        return FALSE;
      meta_window_get_frame_rect (window, &data->rect);
      meta_window_get_frame_rect (focus_window, &data->focus.frame);
      data->focus.window_type = focus_window->type;
      return TRUE;

    case PLACEMENT_READ_FOCUS_WORK_AREA:
      focus_window = meta_display_get_focus_window (window->display);
      if (!focus_window)
        return FALSE;
      meta_window_get_work_area_current_monitor (focus_window, &data->rect);
      meta_window_get_frame_rect (focus_window, &data->focus.frame);
      meta_window_get_frame_rect (window, &data->window_frame);
      return TRUE;

    case PLACEMENT_MOVED_MODAL:
      meta_topic (META_DEBUG_PLACEMENT,
                  "Dialog window %s was denied focus but may be modal "
                  "to the focus window; had to move it to avoid the "
                  "focus window",
                  window->desc);
      return TRUE;

    case PLACEMENT_AUTO_MAXIMIZE_PREFERENCE:
      return meta_prefs_get_auto_maximize ();

    case PLACEMENT_QUEUE_AUTO_MAXIMIZE:
      meta_window_queue_auto_maximize (window);
      return TRUE;
    }

  g_assert_not_reached ();
}

void
meta_window_place (MetaWindow        *window,
                   MetaPlaceFlag      flags,
                   int                x,
                   int                y,
                   int                new_width,
                   int                new_height,
                   int               *new_x,
                   int               *new_y)
{
  MetaDisplay *display = meta_window_get_display (window);
  MetaContext *context = meta_display_get_context (display);
  PlacementContext placement_context = {
    .window = window,
    .backend = meta_context_get_backend (context),
  };
  WindowPlacement placement = {
    .frame = MTK_RECTANGLE_INIT (x, y, new_width, new_height),
    .window_type = window->type,
    .titlebar_height = META_WINDOW_TITLEBAR_HEIGHT,
  };

  meta_topic (META_DEBUG_PLACEMENT, "Placing window %s", window->desc);

  g_return_if_fail (!window->placement.rule);

  MetaSizeHints hints = meta_window_get_normal_hints (window);

  if (hints.flags & META_SIZE_HINTS_USER_POSITION)
    placement.attributes |= PLACEMENT_POSITION_USER;
  if (hints.flags & META_SIZE_HINTS_PROGRAM_POSITION)
    placement.attributes |= PLACEMENT_POSITION_PROGRAM;
  if (flags & META_PLACE_FLAG_DENIED_FOCUS_AND_NOT_TRANSIENT)
    placement.attributes |= PLACEMENT_DENIED_FOCUS;
  if (window->client_type == META_WINDOW_CLIENT_TYPE_WAYLAND)
    placement.attributes |= PLACEMENT_WAYLAND;
  if (meta_window_is_showing_for_first_time (window))
    placement.attributes |= PLACEMENT_SHOWING_FIRST;
  if (window->has_maximize_func)
    placement.attributes |= PLACEMENT_CAN_MAXIMIZE;

  gr8_place_window (&placement_context, &placement, apply_placement_effect);
  g_free (placement_context.windows);
  *new_x = placement.frame.x;
  *new_y = placement.frame.y;
}
