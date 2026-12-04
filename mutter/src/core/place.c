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

typedef struct
{
  MtkRectangle frame;
  gboolean blocks;
} PlacementWindow;

G_STATIC_ASSERT (sizeof (PlacementWindow) == sizeof (int) * 5);
G_STATIC_ASSERT (G_STRUCT_OFFSET (PlacementWindow, blocks) == sizeof (int) * 4);
G_STATIC_ASSERT (G_ALIGNOF (PlacementWindow) == G_ALIGNOF (int));

__attribute__ ((visibility ("hidden")))
gboolean gr8_mtk_find_first_fit (const MtkRectangle    *area,
                                  int                    width,
                                  int                    height,
                                  const PlacementWindow *windows,
                                  gsize                  count,
                                  gboolean               ltr,
                                  int                   *x,
                                  int                   *y);

__attribute__ ((visibility ("hidden")))
void gr8_mtk_find_next_cascade (const MtkRectangle *area,
                                int                 width,
                                int                 height,
                                PlacementWindow    *windows,
                                gsize               count,
                                gboolean            centered,
                                gboolean            ltr,
                                int                 titlebar_height,
                                int                *x,
                                int                *y);

__attribute__ ((visibility ("hidden")))
gboolean gr8_mtk_place_transient (const MtkRectangle *parent,
                                   int                 width,
                                   int                 height,
                                   int                *x,
                                   int                *y);

__attribute__ ((visibility ("hidden")))
void gr8_mtk_find_most_free_space (const MtkRectangle *area,
                                   const MtkRectangle *focus,
                                   const MtkRectangle *window,
                                   int                *x,
                                   int                *y);

static void
find_most_freespace (MetaWindow *window,
                     MetaWindow *focus_window,
                     int        *new_x,
                     int        *new_y)
{
  MtkRectangle work_area;
  MtkRectangle avoid;
  MtkRectangle frame_rect;

  meta_window_get_work_area_current_monitor (focus_window, &work_area);
  meta_window_get_frame_rect (focus_window, &avoid);
  meta_window_get_frame_rect (window, &frame_rect);

  gr8_mtk_find_most_free_space (&work_area, &avoid, &frame_rect, new_x, new_y);
}

static gboolean
window_overlaps_focus_window (MetaWindow *window,
                              int         new_x,
                              int         new_y)
{
  MetaWindow *focus_window;
  MtkRectangle window_frame, focus_frame, overlap;

  focus_window = window->display->focus_window;
  if (focus_window == NULL)
    return FALSE;

  meta_window_get_frame_rect (window, &window_frame);
  window_frame.x = new_x;
  window_frame.y = new_y;

  meta_window_get_frame_rect (focus_window, &focus_frame);

  return mtk_rectangle_intersect (&window_frame,
                                  &focus_frame,
                                  &overlap);
}

static gboolean
window_place_centered (MetaWindow *window)
{
  MetaWindowType type;

  type = window->type;

  return (type == META_WINDOW_DIALOG ||
          type == META_WINDOW_MODAL_DIALOG ||
          type == META_WINDOW_SPLASHSCREEN ||
         (type == META_WINDOW_NORMAL && meta_prefs_get_center_new_windows ()));
}

static void
avoid_being_obscured_as_second_modal_dialog (MetaWindow    *window,
                                             MetaPlaceFlag  flags,
                                             int           *x,
                                             int           *y)
{
  /* We can't center this dialog if it was denied focus and it
   * overlaps with the focus window and this dialog is modal and this
   * dialog is in the same app as the focus window (*phew*...please
   * don't make me say that ten times fast). See bug 307875 comment 11
   * and 12 for details, but basically it means this is probably a
   * second modal dialog for some app while the focus window is the
   * first modal dialog.  We should probably make them simultaneously
   * visible in general, but it becomes mandatory to do so due to
   * buggy apps (e.g. those using gtk+ *sigh*) because in those cases
   * this second modal dialog also happens to be modal to the first
   * dialog in addition to the main window, while it has only let us
   * know about the modal-to-the-main-window part.
   */

  MetaWindow *focus_window;

  focus_window = window->display->focus_window;

  /* denied_focus_and_not_transient is only set when focus_window != NULL */

  if (flags & META_PLACE_FLAG_DENIED_FOCUS_AND_NOT_TRANSIENT &&
      window->type == META_WINDOW_MODAL_DIALOG &&
#ifdef HAVE_XWAYLAND
      meta_window_x11_same_application (window, focus_window) &&
#endif
      window_overlaps_focus_window (window, *x, *y))
    {
      find_most_freespace (window, focus_window, x, y);
      meta_topic (META_DEBUG_PLACEMENT,
                  "Dialog window %s was denied focus but may be modal "
                  "to the focus window; had to move it to avoid the "
                  "focus window",
                  window->desc);
    }
}

static gboolean
window_blocks_placement (MetaWindow *window)
{
  return window->type == META_WINDOW_NORMAL ||
         window->type == META_WINDOW_UTILITY ||
         window->type == META_WINDOW_TOOLBAR ||
         window->type == META_WINDOW_MENU;
}

static PlacementWindow *
snapshot_windows (GList  *windows,
                  gsize  *count)
{
  GList *iter;
  PlacementWindow *placement_windows;
  PlacementWindow *next;

  *count = g_list_length (windows);
  placement_windows = g_new (PlacementWindow, *count);

  for (iter = windows, next = placement_windows; iter; iter = iter->next, next++)
    {
      MetaWindow *window = iter->data;

      meta_window_get_frame_rect (window, &next->frame);
      next->blocks = window_blocks_placement (window);
    }

  return placement_windows;
}

static void
find_next_cascade (MtkRectangle  work_area,
                   GList        *windows,
                   int           width,
                   int           height,
                   int          *new_x,
                   int          *new_y,
                   gboolean      place_centered)
{
  gsize count;
  g_autofree PlacementWindow *placement_windows = snapshot_windows (windows, &count);
  gboolean ltr = clutter_get_text_direction () == CLUTTER_TEXT_DIRECTION_LTR;

  gr8_mtk_find_next_cascade (&work_area, width, height,
                             placement_windows, count, place_centered, ltr,
                             META_WINDOW_TITLEBAR_HEIGHT, new_x, new_y);
}

static gboolean
find_first_fit (MetaWindow         *window,
                GList              *windows,
                MetaLogicalMonitor *logical_monitor,
                int                 width,
                int                 height,
                int                *new_x,
                int                *new_y)
{
  MtkRectangle work_area;
  gsize count;
  g_autofree PlacementWindow *placement_windows = snapshot_windows (windows, &count);
  gboolean ltr = clutter_get_text_direction () == CLUTTER_TEXT_DIRECTION_LTR;

#ifdef WITH_VERBOSE_MODE
  {
    char monitor_location_string[RECT_LENGTH];

    meta_rectangle_to_string (&logical_monitor->rect,
                              monitor_location_string);
    meta_topic (META_DEBUG_PLACEMENT,
                "Natural monitor is %s",
                monitor_location_string);
  }
#endif

  meta_window_get_work_area_for_logical_monitor (window,
                                                 logical_monitor,
                                                 &work_area);

  return gr8_mtk_find_first_fit (&work_area, width, height,
                                placement_windows, count, ltr,
                                new_x, new_y);
}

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

static GList *
find_windows_relevant_for_placement (MetaWindow *window)
{
  GList *windows = NULL;
  g_autoptr (GSList) all_windows = NULL;
  GSList *l;

  all_windows = meta_display_list_windows (window->display, META_LIST_DEFAULT);

  for (l = all_windows; l; l = l->next)
    {
      MetaWindow *other_window = l->data;

      if (other_window == window)
        continue;

      if (!meta_window_showing_on_its_workspace (other_window))
        continue;

      if (!window->on_all_workspaces &&
          !meta_window_located_on_workspace (other_window, window->workspace))
        continue;

      windows = g_list_prepend (windows, other_window);
    }

  return windows;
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
  MetaBackend *backend = meta_context_get_backend (context);
  g_autoptr (GList) windows = NULL;
  MetaLogicalMonitor *logical_monitor = NULL;
  gboolean place_centered = FALSE;
  MtkRectangle work_area;

  meta_topic (META_DEBUG_PLACEMENT, "Placing window %s", window->desc);

  g_return_if_fail (!window->placement.rule);

  switch (window->type)
    {
    /* Run placement algorithm on these. */
    case META_WINDOW_NORMAL:
    case META_WINDOW_DIALOG:
    case META_WINDOW_MODAL_DIALOG:
    case META_WINDOW_SPLASHSCREEN:
      break;

    /* Assume the app knows best how to place these, no placement
     * algorithm ever (other than "leave them as-is")
     */
    case META_WINDOW_DESKTOP:
    case META_WINDOW_DOCK:
    case META_WINDOW_TOOLBAR:
    case META_WINDOW_MENU:
    case META_WINDOW_UTILITY:
    /* override redirect window types: */
    case META_WINDOW_DROPDOWN_MENU:
    case META_WINDOW_POPUP_MENU:
    case META_WINDOW_TOOLTIP:
    case META_WINDOW_NOTIFICATION:
    case META_WINDOW_COMBO:
    case META_WINDOW_DND:
    case META_WINDOW_OVERRIDE_OTHER:
      goto done;
    }

  if (meta_prefs_get_disable_workarounds ())
    {
      switch (window->type)
        {
        /* Only accept USER_POSITION on normal windows because the app is full
         * of shit claiming the user set -geometry for a dialog or dock
         */
        case META_WINDOW_NORMAL:
          if (window->size_hints.flags & META_SIZE_HINTS_USER_POSITION)
            {
              /* don't constrain with placement algorithm */
              meta_topic (META_DEBUG_PLACEMENT,
                          "Honoring USER_POSITION for %s instead of using placement algorithm",
                          window->desc);

              goto done;
            }
          break;

        /* Ignore even USER_POSITION on dialogs, splashscreen */
        case META_WINDOW_DIALOG:
        case META_WINDOW_MODAL_DIALOG:
        case META_WINDOW_SPLASHSCREEN:
          break;

        /* Assume the app knows best how to place these. */
        case META_WINDOW_DESKTOP:
        case META_WINDOW_DOCK:
        case META_WINDOW_TOOLBAR:
        case META_WINDOW_MENU:
        case META_WINDOW_UTILITY:
        /* override redirect window types: */
        case META_WINDOW_DROPDOWN_MENU:
        case META_WINDOW_POPUP_MENU:
        case META_WINDOW_TOOLTIP:
        case META_WINDOW_NOTIFICATION:
        case META_WINDOW_COMBO:
        case META_WINDOW_DND:
        case META_WINDOW_OVERRIDE_OTHER:
          if (window->size_hints.flags & META_SIZE_HINTS_PROGRAM_POSITION)
            {
              meta_topic (META_DEBUG_PLACEMENT,
                          "Not placing non-normal non-dialog window with PROGRAM_POSITION set");
              goto done;
            }
          break;
        }
    }
  else
    {
      /* workarounds enabled */

      if ((window->size_hints.flags & META_SIZE_HINTS_PROGRAM_POSITION) ||
          (window->size_hints.flags & META_SIZE_HINTS_USER_POSITION))
        {
          meta_topic (META_DEBUG_PLACEMENT,
                      "Not placing window with PROGRAM_POSITION or USER_POSITION set");
          avoid_being_obscured_as_second_modal_dialog (window, flags, &x, &y);
          goto done;
        }
    }

  if (!window->showing_for_first_time)
    logical_monitor = meta_window_get_main_logical_monitor (window);
  else
    logical_monitor = meta_backend_get_current_logical_monitor (backend);

  g_warn_if_fail (logical_monitor);

  /* Avoid crashing on the above warning, but we would like to fix the root
   * causes too some day.
   */
  if (!logical_monitor)
    {
      MetaMonitorManager *monitor_manager =
        meta_backend_get_monitor_manager (backend);

      logical_monitor =
        meta_monitor_manager_get_primary_logical_monitor (monitor_manager);

      if (!logical_monitor)
        goto done;
    }

  meta_window_get_work_area_for_logical_monitor (window,
                                                 logical_monitor,
                                                 &work_area);

  if (window->type == META_WINDOW_DIALOG ||
      window->type == META_WINDOW_MODAL_DIALOG ||
      (window->client_type == META_WINDOW_CLIENT_TYPE_WAYLAND &&
       window->type == META_WINDOW_NORMAL))
    {
      MetaWindow *parent = meta_window_get_transient_for (window);

      if (parent)
        {
          MtkRectangle parent_frame_rect;

          meta_window_get_frame_rect (parent, &parent_frame_rect);

          gr8_mtk_place_transient (&parent_frame_rect,
                                   new_width, new_height, &x, &y);

          meta_topic (META_DEBUG_PLACEMENT,
                      "Centered window %s over transient parent",
                      window->desc);

          avoid_being_obscured_as_second_modal_dialog (window, flags, &x, &y);

          goto maybe_automaximize;
        }
    }

  /* FIXME UTILITY with transient set should be stacked up
   * on the sides of the parent window or something.
   */

  windows = find_windows_relevant_for_placement (window);

  place_centered = window_place_centered (window);

  if (place_centered)
    {
      x = work_area.x + (work_area.width - new_width) / 2;
      y = work_area.y + (work_area.height - new_height) / 2;

      meta_topic (META_DEBUG_PLACEMENT, "Centered window %s on monitor %d",
                  window->desc, logical_monitor->number);

      find_next_cascade (work_area, windows, new_width, new_height,
                         &x, &y, place_centered);
    }
  else
    {
      /* "Origin" placement algorithm */
      x = logical_monitor->rect.x;
      y = logical_monitor->rect.y;

      /* No good fit? Fall back to cascading... */
      if (!find_first_fit (window, windows,
                           logical_monitor, new_width, new_height,
                           &x, &y))
        {
          find_next_cascade (work_area, windows, new_width, new_height,
                             &x, &y, place_centered);
        }
    }

  /* If the window is being denied focus and isn't a transient of the
   * focus window, we do NOT want it to overlap with the focus window
   * if at all possible.  This is guaranteed to only be called if the
   * focus_window is non-NULL, and we try to avoid that window.
   */
  if (flags & META_PLACE_FLAG_DENIED_FOCUS_AND_NOT_TRANSIENT)
    {
      MetaWindow    *focus_window;
      gboolean       found_fit;

      focus_window = window->display->focus_window;
      g_assert (focus_window != NULL);

      /* No need to do anything if the window doesn't overlap at all */
      found_fit = !window_overlaps_focus_window (window, x, y);

      /* Try to do a first fit again, this time only taking into account the
       * focus window.
       */
      if (!found_fit)
        {
          GList *focus_window_list;
          focus_window_list = g_list_prepend (NULL, focus_window);

          /* Reset x and y ("origin" placement algorithm) */
          x = logical_monitor->rect.x;
          y = logical_monitor->rect.y;

          found_fit = find_first_fit (window, focus_window_list,
                                      logical_monitor, new_width, new_height,
                                      &x, &y);
          g_list_free (focus_window_list);
        }

      /* If that still didn't work, just place it where we can see as much
       * as possible.
       */
      if (!found_fit)
        find_most_freespace (window, focus_window, &x, &y);
    }

maybe_automaximize:
  if (meta_prefs_get_auto_maximize () &&
      window->showing_for_first_time &&
      window->has_maximize_func)
    {
      int window_area;
      int work_area_area;

      window_area = new_width * new_height;
      work_area_area = work_area.width * work_area.height;

      if (window_area > work_area_area * MAX_UNMAXIMIZED_WINDOW_AREA)
        meta_window_queue_auto_maximize (window);
    }

done:
  *new_x = x;
  *new_y = y;
}
