/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/* Mutter size/position constraints */

/*
 * Copyright (C) 2002, 2003 Red Hat, Inc.
 * Copyright (C) 2003, 2004 Rob Adams
 * Copyright (C) 2005, 2006 Elijah Newren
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

#include "core/constraints.h"

#include <stdlib.h>
#include <math.h>

#include "backends/meta-backend-private.h"
#include "backends/meta-logical-monitor-private.h"
#include "backends/meta-monitor-manager-private.h"
#include "compositor/compositor-private.h"
#include "core/boxes-private.h"
#include "core/meta-window-config-private.h"
#include "core/meta-workspace-manager-private.h"
#include "core/place.h"
#include "core/workspace-private.h"
#include "meta/meta-external-constraint.h"
#include "meta/prefs.h"

#ifdef HAVE_XWAYLAND
#include "x11/meta-x11-frame.h"
#include "x11/window-x11-private.h"
#endif

/*
This is the short and sweet version of how to hack on this file; see
doc/how-constraints-works.txt for the gory details.  The basics of
understanding this file can be shown by the steps needed to add a new
constraint, which are:
  1) Add a new entry in the ConstraintPriority enum; higher values
    have higher priority
  2) Write a new function following the format of the example below,
    "constrain_whatever".
  3) Add your function and its debug name to all_constraints.

An example constraint function, constrain_whatever:
```c
// constrain_whatever does the following:
//   Quits (returning true) if priority is higher than PRIORITY_WHATEVER
//   If check_only is TRUE
//     Returns whether the constraint is satisfied or not
//   otherwise
//     Enforces the constraint
// Note that the value of PRIORITY_WHATEVER is centralized with the
// priorities of other constraints in the definition of ConstrainPriority
// for easier maintenance and shuffling of priorities.
static gboolean
constrain_whatever (MetaWindow         *window,
                    ConstraintInfo     *info,
                    ConstraintPriority  priority,
                    gboolean            check_only)
{
  if (priority > PRIORITY_WHATEVER)
    return TRUE;

  // Determine whether constraint applies; note that if the constraint
  // cannot possibly be satisfied, constraint_applies should be set to
  // false.  If we don't do this, all constraints with a lesser priority
  // will be dropped along with this one, and we'd rather apply as many as
  // possible.
  if (!constraint_applies)
    return TRUE;

  // Determine whether constraint is already satisfied; if we're only
  // checking the status of whether the constraint is satisfied, we end
  // here.
  if (check_only || constraint_already_satisfied)
    return constraint_already_satisfied;

  // Enforce constraints

  // Note that we exited early if check_only is FALSE; also,
  // we know we can return TRUE here because we exited early
  // if the constraint could not be satisfied; not that the
  // return value is heeded in this case...
  return TRUE;
}
```
*/

typedef guint ConstraintPriority;

enum
{
  PRIORITY_MINIMUM = 0, /* Dummy value used for loop start = min(all priorities) */
  PRIORITY_ASPECT_RATIO = 0,
  PRIORITY_ENTIRELY_VISIBLE_ON_SINGLE_MONITOR = 0,
  PRIORITY_ENTIRELY_VISIBLE_ON_WORKAREA = 1,
  PRIORITY_SIZE_HINTS_INCREMENTS = 1,
  PRIORITY_MAXIMIZATION = 2,
  PRIORITY_TILING = 2,
  PRIORITY_FULLSCREEN = 2,
  PRIORITY_SIZE_HINTS_LIMITS = 3,
  PRIORITY_TITLEBAR_VISIBLE = 4,
  PRIORITY_PARTIALLY_VISIBLE_ON_WORKAREA = 4,
  PRIORITY_CUSTOM_RULE = 4,
  PRIORITY_EXTERNAL_CONSTRAINT = 5, /* External constraints - highest priority */
  PRIORITY_MAXIMUM = 5 /* Dummy value used for loop end = max(all priorities) */
};

typedef enum
{
  ACTION_MOVE,
  ACTION_RESIZE,
  ACTION_MOVE_AND_RESIZE
} ActionType;

typedef struct
{
  MetaBackend *backend;

  MtkRectangle         orig;
  MtkRectangle         current;
  MtkRectangle         temporary;
  int                  rel_x;
  int                  rel_y;
  ActionType           action_type;
  gboolean             is_user_action;

  /* I know that these two things probably look similar at first, but they
   * have much different uses.  See doc/how-constraints-works.txt for for
   * explanation of the differences and similarity between resize_gravity
   * and fixed_directions
   */
  MetaGravity          resize_gravity;
  FixedDirections      fixed_directions;

  /* work_area_monitor - current monitor region minus struts
   * entire_monitor    - current monitor, including strut regions
   */
  MtkRectangle         work_area_monitor;
  MtkRectangle         entire_monitor;

  /* Spanning rectangles for the non-covered (by struts) region of the
   * screen and also for just the current monitor
   */
  GList  *usable_screen_region;
  GList  *usable_monitor_region;
  Gr8WorkAreaSnapshot *work_area_snapshot;
  GSList *struts;

  MetaMoveResizeFlags  flags;
  MetaWindow *window;
  MetaWorkspace *workspace;
  Gr8WorkspaceGenerations workspace_generations;
  guint64 membership_serial;
  Gr8GeometryCurrent is_current;
  gconstpointer operation;
} ConstraintInfo;

static void
clear_constraint_info (ConstraintInfo *info)
{
  g_clear_object (&info->workspace);
  g_clear_pointer (&info->work_area_snapshot, gr8_work_area_snapshot_unref);
  g_list_free_full (info->usable_screen_region, (GDestroyNotify) mtk_rectangle_free);
  g_list_free_full (info->usable_monitor_region, (GDestroyNotify) mtk_rectangle_free);
  g_slist_free_full (info->struts, g_free);
}

G_DEFINE_AUTO_CLEANUP_CLEAR_FUNC (ConstraintInfo, clear_constraint_info)

static gboolean
constraint_snapshot_is_current (gconstpointer context)
{
  const ConstraintInfo *info = context;
  MetaWorkspaceManager *manager;
  Gr8WorkspaceGenerations generations;

  if (!info->is_current (info->operation))
    return FALSE;

  manager = info->workspace->display->workspace_manager;
  if (!manager || info->workspace != meta_workspace_manager_get_active_workspace (manager))
    return FALSE;

  generations = gr8_workspace_manager_get_generations (&manager->state);
  return info->workspace_generations.activation == generations.activation &&
         info->workspace_generations.lifecycle == generations.lifecycle &&
         info->workspace_generations.work_area == generations.work_area &&
         info->membership_serial == meta_window_get_workspace_membership_serial (info->window);
}

static gboolean
constraint_is_current (MetaWindow     *window,
                       ConstraintInfo *info)
{
  return constraint_snapshot_is_current (info);
}

static gboolean do_screen_and_monitor_relative_constraints (MetaWindow     *window,
                                                            GList          *region_spanning_rectangles,
                                                            ConstraintInfo *info,
                                                            gboolean        check_only);
static gboolean constrain_external           (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_custom_rule        (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_modal_dialog       (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_maximization       (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_tiling             (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_fullscreen         (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_size_increments    (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_size_limits        (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_aspect_ratio       (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_to_single_monitor  (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_fully_onscreen     (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_titlebar_visible   (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);
static gboolean constrain_partially_onscreen (MetaWindow         *window,
                                              ConstraintInfo     *info,
                                              ConstraintPriority  priority,
                                              gboolean            check_only);

static gboolean setup_constraint_info        (MetaBackend         *backend,
                                          ConstraintInfo      *info,
                                          MetaWindow          *window,
                                          MetaMoveResizeFlags  flags,
                                          MetaGravity          resize_gravity,
                                          const MtkRectangle  *orig,
                                          MtkRectangle        *new);
static void place_window_if_needed       (MetaWindow     *window,
                                          MetaPlaceFlag   place_flags,
                                          ConstraintInfo *info);
static void update_onscreen_requirements (MetaWindow     *window,
                                          ConstraintInfo *info);

typedef gboolean (* ConstraintFunc) (MetaWindow         *window,
                                     ConstraintInfo     *info,
                                     ConstraintPriority  priority,
                                     gboolean            check_only);

typedef struct {
  ConstraintFunc func;
  const char* name;
} Constraint;

static const Constraint all_constraints[] = {
  {constrain_custom_rule,        "constrain_custom_rule"},
  {constrain_modal_dialog,       "constrain_modal_dialog"},
  {constrain_maximization,       "constrain_maximization"},
  {constrain_tiling,             "constrain_tiling"},
  {constrain_fullscreen,         "constrain_fullscreen"},
  {constrain_size_increments,    "constrain_size_increments"},
  {constrain_size_limits,        "constrain_size_limits"},
  {constrain_aspect_ratio,       "constrain_aspect_ratio"},
  {constrain_to_single_monitor,  "constrain_to_single_monitor"},
  {constrain_fully_onscreen,     "constrain_fully_onscreen"},
  {constrain_titlebar_visible,   "constrain_titlebar_visible"},
  {constrain_partially_onscreen, "constrain_partially_onscreen"},
  {constrain_external,           "constrain_external"},
};

typedef void (*ConstraintLog) (MetaWindow     *window,
                               ConstraintInfo *info,
                               const char     *name,
                               gboolean        check_only);

__attribute__ ((visibility ("hidden")))
gboolean gr8_solve_constraints (MetaWindow         *window,
                            ConstraintInfo     *info,
                            const Constraint   *table,
                            gsize               count,
                            ConstraintPriority  minimum,
                            ConstraintPriority  maximum,
                            ConstraintLog       log,
                            gboolean          (*validate) (MetaWindow *, ConstraintInfo *));

static void
log_constraint (MetaWindow     *window,
                ConstraintInfo *info,
                const char     *name,
                gboolean        check_only)
{
  if (!check_only)
    {
      meta_topic (META_DEBUG_GEOMETRY,
                  "info->current is %d,%d %dx%d after %s",
                  info->current.x, info->current.y,
                  info->current.width, info->current.height,
                  name);
    }
  else
    {
      meta_topic (META_DEBUG_GEOMETRY,
                  "constraint %s not satisfied.", name);
    }
}

gboolean
meta_window_constrain (MetaWindow          *window,
                       MetaMoveResizeFlags  flags,
                       MetaPlaceFlag        place_flags,
                       MetaGravity          resize_gravity,
                       const MtkRectangle  *orig,
                       MtkRectangle        *new,
                       MtkRectangle        *temporary,
                       int                 *rel_x,
                       int                 *rel_y,
                       Gr8GeometryCurrent   is_current,
                       gconstpointer        operation)
{
  MetaDisplay *display = meta_window_get_display (window);
  MetaContext *context = meta_display_get_context (display);
  MetaBackend *backend = meta_context_get_backend (context);
  g_auto (ConstraintInfo) info = {
    .window = window,
    .is_current = is_current,
    .operation = operation,
  };

  meta_topic (META_DEBUG_GEOMETRY,
              "Constraining %s in move from %d,%d %dx%d to %d,%d %dx%d",
              window->desc,
              orig->x, orig->y, orig->width, orig->height,
              new->x,  new->y,  new->width,  new->height);

  if (!setup_constraint_info (backend, &info, window, flags,
                              resize_gravity, orig, new))
    return info.workspace == NULL;
  if (!constraint_is_current (window, &info))
    return FALSE;

  place_window_if_needed (window, place_flags, &info);
  if (!constraint_is_current (window, &info) ||
      !gr8_solve_constraints (window, &info, all_constraints,
                              G_N_ELEMENTS (all_constraints),
                              PRIORITY_MINIMUM, PRIORITY_MAXIMUM,
                              log_constraint, constraint_is_current))
    return FALSE;

  /* Make sure we use the constrained position */
  *new = info.current;
  *temporary = info.temporary;
  *rel_x = info.rel_x;
  *rel_y = info.rel_y;

  /* We may need to update window->require_fully_onscreen,
   * window->require_on_single_monitor, and perhaps other quantities
   * if this was a user move or user move-and-resize operation.
   */
  update_onscreen_requirements (window, &info);
  return TRUE;
}

typedef struct
{
  MtkRectangle original, requested, current, anchor, parent;
  MetaMoveResizeFlags flags;
  gboolean x11;
  gboolean has_rule;
  ActionType action;
  gboolean user_action;
  FixedDirections fixed_axes;
} Gr8ConstraintSetup;

typedef struct
{
  MetaWindow *window;
  MetaMonitorManager *manager;
} Gr8ConstraintMonitors;

enum
{
  GR8_CONSTRAINT_ANCHOR,
  GR8_CONSTRAINT_PARENT,
  GR8_CONSTRAINT_PROPOSED,
  GR8_CONSTRAINT_TARGET,
  GR8_CONSTRAINT_PRIMARY,
};

G_STATIC_ASSERT (sizeof (Gr8ConstraintSetup) == 26 * sizeof (int));
G_STATIC_ASSERT (ACTION_MOVE == 0 && ACTION_RESIZE == 1 && ACTION_MOVE_AND_RESIZE == 2);
G_STATIC_ASSERT (META_MOVE_RESIZE_USER_ACTION == 1 << 1);
G_STATIC_ASSERT (META_MOVE_RESIZE_MOVE_ACTION == 1 << 2);
G_STATIC_ASSERT (META_MOVE_RESIZE_RESIZE_ACTION == 1 << 3);
G_STATIC_ASSERT (META_MOVE_RESIZE_RECT_INVALID == 1 << 14);
G_STATIC_ASSERT (FIXED_DIRECTION_X == 1 && FIXED_DIRECTION_Y == 2);

__attribute__ ((visibility ("hidden")))
gpointer gr8_prepare_constraint_geometry (Gr8ConstraintSetup *setup,
                                          gpointer            context,
                                          gpointer          (*lookup) (gpointer, guint, const MtkRectangle *));

static gpointer
gr8_lookup_constraint_monitor (gpointer            context,
                               guint               source,
                               const MtkRectangle *rect)
{
  Gr8ConstraintMonitors *monitors = context;
  MtkRectangle lookup_rect;

  switch (source)
    {
    case GR8_CONSTRAINT_TARGET:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Constraining using window target monitor");
      return monitors->window->target_monitor;
    case GR8_CONSTRAINT_PRIMARY:
      g_warning ("No sensible logical monitor could be used for constraining");
      return meta_monitor_manager_get_primary_logical_monitor (monitors->manager);
    case GR8_CONSTRAINT_PROPOSED:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Constraining using monitor from new rectangle");
      G_GNUC_FALLTHROUGH;
    case GR8_CONSTRAINT_ANCHOR:
    case GR8_CONSTRAINT_PARENT:
      lookup_rect = *rect;
      return meta_monitor_manager_get_logical_monitor_from_rect (monitors->manager, &lookup_rect);
    default:
      g_assert_not_reached ();
    }
}

__attribute__ ((visibility ("hidden")))
gboolean gr8_constraint_monitor_bounds (MtkRectangle        selected,
                                         const MtkRectangle *span,
                                         gboolean            selected_only,
                                         gboolean            fullscreen,
                                         MtkRectangle       *output);

static gboolean
setup_constraint_info (MetaBackend         *backend,
                       ConstraintInfo      *info,
                       MetaWindow          *window,
                       MetaMoveResizeFlags  flags,
                       MetaGravity          resize_gravity,
                       const MtkRectangle  *orig,
                       MtkRectangle        *new)
{
  MetaLogicalMonitor *logical_monitor;
  g_autoptr (MetaLogicalMonitor) held_monitor = NULL;
  MetaWorkspace *cur_workspace;
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;
  MtkRectangle span[4];
  const MtkRectangle *span_rects = NULL;
  gboolean fullscreen;
  gboolean selected_only = FALSE;
  MetaPlacementRule *placement_rule = meta_window_get_placement_rule (window);
  Gr8ConstraintMonitors monitors = {
    .window = window,
    .manager = meta_backend_get_monitor_manager (backend),
  };
  Gr8ConstraintSetup setup = {
    .original = *orig,
    .requested = *new,
    .flags = flags,
#ifdef HAVE_XWAYLAND
    .x11 = window->client_type == META_WINDOW_CLIENT_TYPE_X11,
#endif
    .has_rule = placement_rule != NULL,
  };

  if (placement_rule)
    {
      setup.anchor = placement_rule->anchor_rect;
      setup.parent = placement_rule->parent_rect;
    }

  logical_monitor = gr8_prepare_constraint_geometry (&setup, &monitors,
                                                     gr8_lookup_constraint_monitor);
  info->backend = backend;
  info->orig = *orig;
  info->current = setup.current;
  info->temporary = *orig;
  info->rel_x = info->rel_y = 0;
  info->flags = flags;
  info->resize_gravity = resize_gravity;
  info->action_type = setup.action;
  info->is_user_action = setup.user_action;
  info->fixed_directions = setup.fixed_axes;

  if (!logical_monitor)
    return FALSE;
  held_monitor = g_object_ref (logical_monitor);

  cur_workspace = meta_workspace_manager_get_active_workspace (workspace_manager);
  if (!cur_workspace)
    return FALSE;

  info->workspace = g_object_ref (cur_workspace);
  info->workspace_generations = gr8_workspace_manager_get_generations (&workspace_manager->state);
  info->membership_serial = meta_window_get_workspace_membership_serial (window);

  /* Keep the same workspace generation for all reads in this solve.
   * Legacy constraints can modify their own GLib rectangle copies. */
  info->work_area_snapshot = meta_workspace_ref_work_area_snapshot (cur_workspace);
  if (!info->work_area_snapshot || !constraint_is_current (window, info))
    return FALSE;

  meta_window_get_work_area_for_logical_monitor (window,
                                                 logical_monitor,
                                                 &info->work_area_monitor);
  if (!constraint_is_current (window, info))
    return FALSE;

  fullscreen = meta_window_is_fullscreen (window);
  if (fullscreen && meta_window_has_fullscreen_monitors (window))
    {
      span[0] = window->fullscreen_monitors.top->rect;
      span[1] = window->fullscreen_monitors.bottom->rect;
      span[2] = window->fullscreen_monitors.left->rect;
      span[3] = window->fullscreen_monitors.right->rect;
      span_rects = span;
      selected_only =
        window->fullscreen_monitors.top == logical_monitor &&
        window->fullscreen_monitors.bottom == logical_monitor &&
        window->fullscreen_monitors.left == logical_monitor &&
        window->fullscreen_monitors.right == logical_monitor;
    }

  if (gr8_constraint_monitor_bounds (logical_monitor->rect, span_rects, selected_only,
                                     fullscreen, &info->entire_monitor))
    meta_window_adjust_fullscreen_monitor_rect (window, &info->entire_monitor);

  info->usable_screen_region =
    gr8_work_area_snapshot_copy_region (info->work_area_snapshot, NULL);
  info->usable_monitor_region =
    gr8_work_area_snapshot_copy_region (info->work_area_snapshot, logical_monitor);

  /* Log all this information for debugging */
  meta_topic (META_DEBUG_GEOMETRY,
              "Setting up constraint info:\n"
              "  orig: %d,%d %dx%d\n"
              "  new : %d,%d %dx%d\n"
              "  action_type     : %s\n"
              "  is_user_action  : %s\n"
              "  resize_gravity  : %s\n"
              "  fixed_directions: %s\n"
              "  work_area_monitor: %d,%d %dx%d\n"
              "  entire_monitor   : %d,%d %dx%d",
              info->orig.x, info->orig.y, info->orig.width, info->orig.height,
              info->current.x, info->current.y,
                info->current.width, info->current.height,
              (info->action_type == ACTION_MOVE) ? "Move" :
                (info->action_type == ACTION_RESIZE) ? "Resize" :
                (info->action_type == ACTION_MOVE_AND_RESIZE) ? "Move&Resize" :
                "Freakin' Invalid Stupid",
              (info->is_user_action) ? "true" : "false",
              meta_gravity_to_string (info->resize_gravity),
              (info->fixed_directions == FIXED_DIRECTION_NONE) ? "None" :
                (info->fixed_directions == FIXED_DIRECTION_X) ? "X fixed" :
                (info->fixed_directions == FIXED_DIRECTION_Y) ? "Y fixed" :
                "Freakin' Invalid Stupid",
              info->work_area_monitor.x, info->work_area_monitor.y,
                info->work_area_monitor.width,
                info->work_area_monitor.height,
              info->entire_monitor.x, info->entire_monitor.y,
                info->entire_monitor.width, info->entire_monitor.height);

  return TRUE;
}

static MtkRectangle *
get_start_rect_for_resize (MetaWindow     *window,
                           ConstraintInfo *info)
{
  if (!info->is_user_action && info->action_type == ACTION_MOVE_AND_RESIZE)
    return &info->current;
  else
    return &info->orig;
}

typedef struct
{
  MtkRectangle rect, parent;
  int rel_x, rel_y;
} Gr8ConstraintPlacement;

typedef struct
{
  MetaWindow *window;
  ConstraintInfo *info;
  MetaPlaceFlag flags;
} Gr8ConstraintPlacementContext;

enum
{
  GR8_PLACEMENT_PLACED = 1 << 0,
  GR8_PLACEMENT_MAXIMIZED = 1 << 1,
  GR8_PLACEMENT_FULLSCREEN = 1 << 2,
  GR8_PLACEMENT_MINIMIZED = 1 << 3,
  GR8_PLACEMENT_REPARENT_PENDING = 1 << 4,
  GR8_PLACEMENT_MINIMIZE_AFTER = 1 << 5,
};

enum
{
  GR8_PLACEMENT_PLACE_ON_MONITOR,
  GR8_PLACEMENT_PUBLISH_POSITION,
  GR8_PLACEMENT_MINIMIZE,
};

G_STATIC_ASSERT (META_PLACE_FLAG_CALCULATE == 1 << 2);

__attribute__ ((visibility ("hidden")))
void gr8_place_window_for_constraints (guint                   state,
                                       MetaPlaceFlag           flags,
                                       const MetaPlacementRule *rule,
                                       Gr8ConstraintPlacement  *position,
                                       gpointer                 context,
                                       int                    (*apply) (gpointer, guint, Gr8ConstraintPlacement *));

static guint
gr8_constraint_placement_state (MetaWindow *window)
{
  return (window->placed ? GR8_PLACEMENT_PLACED : 0) |
         (meta_window_config_is_any_maximized (window->config) ? GR8_PLACEMENT_MAXIMIZED : 0) |
         (meta_window_is_fullscreen (window) ? GR8_PLACEMENT_FULLSCREEN : 0) |
         (window->minimized ? GR8_PLACEMENT_MINIMIZED : 0) |
         (meta_window_frame_transition (window, META_WINDOW_FRAME_REPARENT_PENDING)
          ? GR8_PLACEMENT_REPARENT_PENDING : 0) |
         (window->minimize_after_placement ? GR8_PLACEMENT_MINIMIZE_AFTER : 0);
}

static int
gr8_apply_constraint_placement (gpointer                context,
                                guint                   effect,
                                Gr8ConstraintPlacement *position)
{
  Gr8ConstraintPlacementContext *placement = context;
  MetaWindow *window = placement->window;
  ConstraintInfo *info = placement->info;

  switch (effect)
    {
    case GR8_PLACEMENT_PLACE_ON_MONITOR:
      {
        MetaMonitorManager *manager = meta_backend_get_monitor_manager (info->backend);
        MetaLogicalMonitor *monitor;

        meta_window_place (window, placement->flags, info->orig.x, info->orig.y,
                           position->rect.width, position->rect.height,
                           &position->rect.x, &position->rect.y);
        if (!constraint_is_current (window, info))
          return -1;

        monitor = meta_monitor_manager_get_logical_monitor_from_rect (manager, &position->rect);
        if (!monitor)
          return -1;

        info->entire_monitor = monitor->rect;
        meta_window_get_work_area_for_logical_monitor (window, monitor, &info->work_area_monitor);
        if (!constraint_is_current (window, info))
          return -1;
        g_list_free_full (info->usable_monitor_region, (GDestroyNotify) mtk_rectangle_free);
        info->usable_monitor_region =
          gr8_work_area_snapshot_copy_region (info->work_area_snapshot, monitor);
        return 0;
      }
    case GR8_PLACEMENT_PUBLISH_POSITION:
      info->current.x = position->rect.x;
      info->current.y = position->rect.y;
      info->rel_x = position->rel_x;
      info->rel_y = position->rel_y;
      info->fixed_directions = FIXED_DIRECTION_NONE;
      return gr8_constraint_placement_state (window);
    case GR8_PLACEMENT_MINIMIZE:
      window->minimize_after_placement = FALSE;
      meta_window_minimize (window);
      return 0;
    default:
      g_assert_not_reached ();
    }
}

static void
place_window_if_needed (MetaWindow     *window,
                        MetaPlaceFlag   place_flags,
                        ConstraintInfo *info)
{
  MetaPlacementRule *rule = meta_window_get_placement_rule (window);
  Gr8ConstraintPlacement position = {
    .rect = info->current,
    .rel_x = info->rel_x,
    .rel_y = info->rel_y,
  };
  Gr8ConstraintPlacementContext context = { window, info, place_flags };

  if (rule)
    position.parent = rule->parent_rect;

  gr8_place_window_for_constraints (gr8_constraint_placement_state (window),
                                    place_flags, rule, &position, &context,
                                    gr8_apply_constraint_placement);
}

enum
{
  GR8_UPDATE_ONSCREEN_REQUIREMENTS = 1 << 0,
  GR8_REQUIRE_FULLY_ONSCREEN = 1 << 1,
  GR8_REQUIRE_SINGLE_MONITOR = 1 << 2,
  GR8_HAS_TITLEBAR = 1 << 3,
  GR8_REQUIRE_TITLEBAR_VISIBLE = 1 << 4,
};

G_STATIC_ASSERT (META_WINDOW_DESKTOP == 1 && META_WINDOW_DOCK == 2);

__attribute__ ((visibility ("hidden")))
guint gr8_onscreen_requirements (MetaWindowType      window_type,
                                 gboolean            fullscreen,
                                 MtkRectangle        current,
                                 const GList        *screen,
                                 const GList        *monitor,
                                 const MtkRectangle *titlebar);

static void
update_onscreen_requirements (MetaWindow     *window,
                              ConstraintInfo *info)
{
  const MtkRectangle *titlebar = NULL;
  guint requirements;
#ifdef HAVE_XWAYLAND
  MtkRectangle titlebar_rect;

  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11 &&
      window->decorated && meta_window_x11_get_frame (window))
    {
      meta_window_get_frame_rect (window, &titlebar_rect);
      titlebar_rect.height = META_WINDOW_TITLEBAR_HEIGHT;
      titlebar = &titlebar_rect;
    }
#endif

  requirements = gr8_onscreen_requirements (window->type, meta_window_is_fullscreen (window),
                                            info->current, info->usable_screen_region,
                                            info->usable_monitor_region, titlebar);
  if (!(requirements & GR8_UPDATE_ONSCREEN_REQUIREMENTS))
    return;

#define APPLY_REQUIREMENT(field, flag) G_STMT_START                         \
  {                                                                         \
    gboolean required = (requirements & (flag)) != 0;                       \
    gboolean changed = window->field != required;                            \
    window->field = required;                                               \
    if (changed)                                                            \
      meta_topic (META_DEBUG_GEOMETRY, #field " for %s toggled to %s",         \
                  window->desc, required ? "TRUE" : "FALSE");                 \
  } G_STMT_END

  APPLY_REQUIREMENT (require_fully_onscreen, GR8_REQUIRE_FULLY_ONSCREEN);
  APPLY_REQUIREMENT (require_on_single_monitor, GR8_REQUIRE_SINGLE_MONITOR);
  if (requirements & GR8_HAS_TITLEBAR)
    APPLY_REQUIREMENT (require_titlebar_visible, GR8_REQUIRE_TITLEBAR_VISIBLE);

#undef APPLY_REQUIREMENT
}

static inline void
get_size_limits (MetaWindow   *window,
                 MtkRectangle *min_size,
                 MtkRectangle *max_size)
{
  MetaSizeHints hints = meta_window_get_normal_hints (window);

  /* We pack the results into MtkRectangle structs just for convenience; we
   * don't actually use the position of those rects.
   */
  min_size->x = min_size->y = max_size->x = max_size->y = 0;
  min_size->width  = hints.min_width;
  min_size->height = hints.min_height;
  max_size->width  = hints.max_width;
  max_size->height = hints.max_height;

  meta_window_client_rect_to_frame_rect (window, min_size, min_size);
  meta_window_client_rect_to_frame_rect (window, max_size, max_size);
}

typedef struct
{
  MtkRectangle rect;
  int rel_x;
  int rel_y;
} Gr8AnchoredFrame;

G_STATIC_ASSERT (sizeof (MtkRectangle) == 4 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, anchor_rect) == 0);
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, gravity) == 4 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, anchor) == 5 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, constraint_adjustment) == 6 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, offset_x) == 7 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, offset_y) == 8 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, width) == 9 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, height) == 10 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, is_reactive) == 11 * sizeof (int));
G_STATIC_ASSERT (G_ALIGNOF (MetaPlacementRule) == G_ALIGNOF (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (Gr8AnchoredFrame, rel_x) == 4 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (Gr8AnchoredFrame, rel_y) == 5 * sizeof (int));
G_STATIC_ASSERT (sizeof (Gr8AnchoredFrame) == 6 * sizeof (int));
G_STATIC_ASSERT (G_ALIGNOF (Gr8AnchoredFrame) == G_ALIGNOF (int));

G_STATIC_ASSERT (META_PLACEMENT_CONSTRAINT_ADJUSTMENT_SLIDE_X == (1 << 0));
G_STATIC_ASSERT (META_PLACEMENT_CONSTRAINT_ADJUSTMENT_SLIDE_Y == (1 << 1));
G_STATIC_ASSERT (META_PLACEMENT_CONSTRAINT_ADJUSTMENT_FLIP_X == (1 << 2));
G_STATIC_ASSERT (META_PLACEMENT_CONSTRAINT_ADJUSTMENT_FLIP_Y == (1 << 3));
G_STATIC_ASSERT (META_PLACEMENT_CONSTRAINT_ADJUSTMENT_RESIZE_X == (1 << 4));
G_STATIC_ASSERT (META_PLACEMENT_CONSTRAINT_ADJUSTMENT_RESIZE_Y == (1 << 5));

typedef struct
{
  Gr8AnchoredFrame frame;
  MtkRectangle temporary;
  MtkRectangle parent;
  MtkRectangle area;
  struct {
    int x, y;
    int rel_x, rel_y;
  } pending;
  int rel_x, rel_y;
  MetaPlacementState state;
} Gr8PopupConstraint;

G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaPlacementRule, parent_rect) == 12 * sizeof (int));
G_STATIC_ASSERT (sizeof (MetaPlacementRule) == 16 * sizeof (int));
G_STATIC_ASSERT (sizeof (Gr8PopupConstraint) == 25 * sizeof (int));
G_STATIC_ASSERT (META_PLACEMENT_STATE_UNCONSTRAINED == 0);
G_STATIC_ASSERT (META_PLACEMENT_STATE_CONSTRAINED_PENDING == 1);
G_STATIC_ASSERT (META_PLACEMENT_STATE_CONSTRAINED_CONFIGURED == 2);
G_STATIC_ASSERT (META_PLACEMENT_STATE_CONSTRAINED_FINISHED == 3);
G_STATIC_ASSERT (META_PLACEMENT_STATE_INVALIDATED == 4);

__attribute__ ((visibility ("hidden")))
gboolean gr8_constrain_popup (MetaPlacementRule   *rule,
                              Gr8PopupConstraint *popup,
                              gboolean            check_only);

static MetaExternalConstraintFlags
get_external_constraint_flags (ConstraintInfo *info)
{
  MetaExternalConstraintFlags flags = META_EXTERNAL_CONSTRAINT_FLAGS_NONE;

  if (info->flags & META_MOVE_RESIZE_MOVE_ACTION)
    flags |= META_EXTERNAL_CONSTRAINT_FLAGS_MOVE;
  if (info->flags & META_MOVE_RESIZE_RESIZE_ACTION)
    flags |= META_EXTERNAL_CONSTRAINT_FLAGS_RESIZE;

  return flags;
}

static gboolean
constrain_external (MetaWindow         *window,
                    ConstraintInfo     *info,
                    ConstraintPriority  priority,
                    gboolean            check_only)
{
  MtkRectangle current_rect = info->current;
  gboolean constraint_satisfied;

  if (priority > PRIORITY_EXTERNAL_CONSTRAINT)
    return TRUE;

  constraint_satisfied =
    meta_window_apply_external_constraints (window,
                                            info->resize_gravity,
                                            &current_rect,
                                            get_external_constraint_flags (info),
                                            constraint_snapshot_is_current, info);

  if (check_only)
    return constraint_satisfied;

  info->current = current_rect;

  return constraint_satisfied;
}

static gboolean
constrain_custom_rule (MetaWindow         *window,
                       ConstraintInfo     *info,
                       ConstraintPriority  priority,
                       gboolean            check_only)
{
  MetaPlacementRule *placement_rule;
  MetaWindow *parent;
  Gr8PopupConstraint popup;
  gboolean satisfied;

  if (priority > PRIORITY_CUSTOM_RULE)
    return TRUE;

  placement_rule = meta_window_get_placement_rule (window);
  if (!placement_rule)
    return TRUE;

  parent = meta_window_get_transient_for (window);
  if (!parent)
    return TRUE;

  popup = (Gr8PopupConstraint) {
    .frame = { info->current, info->rel_x, info->rel_y },
    .temporary = info->temporary,
    .parent = meta_window_config_get_rect (parent->config),
    .area = info->work_area_monitor,
    .pending = {
      window->placement.pending.x, window->placement.pending.y,
      window->placement.pending.rel_x, window->placement.pending.rel_y,
    },
    .rel_x = window->placement.current.rel_x,
    .rel_y = window->placement.current.rel_y,
    .state = window->placement.state,
  };
  satisfied = gr8_constrain_popup (placement_rule, &popup, check_only);
  if (check_only)
    return satisfied;

  info->current = popup.frame.rect;
  info->temporary = popup.temporary;
  info->rel_x = popup.frame.rel_x;
  info->rel_y = popup.frame.rel_y;
  window->placement.state = popup.state;
  window->placement.pending.x = popup.pending.x;
  window->placement.pending.y = popup.pending.y;
  window->placement.pending.rel_x = popup.pending.rel_x;
  window->placement.pending.rel_y = popup.pending.rel_y;
  return satisfied;
}

__attribute__ ((visibility ("hidden")))
int gr8_center_modal (const MtkRectangle *parent,
                      MtkRectangle       *child,
                      gboolean            check_only);

static gboolean
constrain_modal_dialog (MetaWindow         *window,
                        ConstraintInfo     *info,
                        ConstraintPriority  priority,
                        gboolean            check_only)
{
  MetaWindow *parent = meta_window_get_transient_for (window);
  MtkRectangle parent_rect;
  int result;

  if (!parent ||
      !meta_window_is_attached_dialog (window) ||
      meta_window_get_placement_rule (window))
    return TRUE;

  if (meta_window_is_fullscreen (window))
    return TRUE;

  meta_window_get_frame_rect (parent, &parent_rect);
  result = gr8_center_modal (&parent_rect, &info->current, check_only);
  if (result >= 0)
    return result;

  /* The calculated position above may need adjustment to make sure the
   * dialog does not end up partially off-screen */
  return do_screen_and_monitor_relative_constraints (window,
                                                     info->usable_screen_region,
                                                     info,
                                                     check_only);
}

typedef enum
{
  GR8_MODE_CONSTRAINT_MAXIMIZE = 0,
  GR8_MODE_CONSTRAINT_TILE = 1,
  GR8_MODE_CONSTRAINT_FULLSCREEN = 2,
} Gr8ModeConstraintKind;

typedef enum
{
  GR8_TARGET_TILE = 0,
  GR8_TARGET_WORK_AREA = 1,
  GR8_TARGET_HORIZONTAL_STRUTS = 2,
  GR8_TARGET_VERTICAL_STRUTS = 3,
  GR8_TARGET_MONITOR = 4,
  GR8_TARGET_BOUNDED_MONITOR = 5,
} Gr8TargetSource;

typedef struct
{
  guint kind, priority, threshold, max_flags, tile_mode;
  gboolean fullscreen, x11;
} Gr8ModeConstraint;

typedef struct
{
  MtkRectangle rect, min, max;
} Gr8ModeTarget;

G_STATIC_ASSERT (META_MAXIMIZE_HORIZONTAL == 1);
G_STATIC_ASSERT (META_MAXIMIZE_VERTICAL == 2);
G_STATIC_ASSERT (META_TILE_MAXIMIZED == 3);

typedef void (*Gr8ResolveModeTarget) (MetaWindow     *window,
                                     ConstraintInfo *info,
                                     guint           source,
                                     Gr8ModeTarget  *target);

__attribute__ ((visibility ("hidden")))
gboolean gr8_constrain_window_mode (MetaWindow              *window,
                                   ConstraintInfo          *info,
                                   MtkRectangle            *current,
                                   const Gr8ModeConstraint *request,
                                   gboolean                 check_only,
                                   Gr8ResolveModeTarget     resolve);

static void
resolve_mode_target (MetaWindow     *window,
                     ConstraintInfo *info,
                     guint           source,
                     Gr8ModeTarget  *target)
{
  switch ((Gr8TargetSource) source)
    {
    case GR8_TARGET_TILE:
      meta_window_get_tile_area (window,
                                 meta_window_config_get_tile_mode (window->config),
                                 &target->rect);
      break;
    case GR8_TARGET_WORK_AREA:
      target->rect = info->work_area_monitor;
      break;
    case GR8_TARGET_HORIZONTAL_STRUTS:
    case GR8_TARGET_VERTICAL_STRUTS:
      {
        MetaDirection direction = source == GR8_TARGET_HORIZONTAL_STRUTS
          ? META_DIRECTION_HORIZONTAL : META_DIRECTION_VERTICAL;

        if (!info->struts)
          info->struts = gr8_work_area_snapshot_copy_struts (info->work_area_snapshot);
        target->rect = info->current;
        meta_rectangle_expand_to_avoiding_struts (&target->rect,
                                                  &info->entire_monitor,
                                                  direction,
                                                  info->struts);
        break;
      }
    case GR8_TARGET_MONITOR:
      target->rect = info->entire_monitor;
      return;
    case GR8_TARGET_BOUNDED_MONITOR:
      target->rect = info->entire_monitor;
      break;
    default:
      g_assert_not_reached ();
    }

  get_size_limits (window, &target->min, &target->max);
}

static gboolean
constrain_window_mode (MetaWindow            *window,
                       ConstraintInfo        *info,
                       ConstraintPriority     priority,
                       ConstraintPriority     threshold,
                       gboolean               check_only,
                       Gr8ModeConstraintKind  kind)
{
  Gr8ModeConstraint request = {
    .kind = kind,
    .priority = priority,
    .threshold = threshold,
    .max_flags = meta_window_config_get_maximize_flags (window->config),
    .tile_mode = meta_window_config_get_tile_mode (window->config),
    .fullscreen = meta_window_is_fullscreen (window),
#ifdef HAVE_XWAYLAND
    .x11 = window->client_type == META_WINDOW_CLIENT_TYPE_X11,
#endif
  };

  return gr8_constrain_window_mode (window, info, &info->current,
                                   &request, check_only, resolve_mode_target);
}

static gboolean
constrain_maximization (MetaWindow         *window,
                        ConstraintInfo     *info,
                        ConstraintPriority  priority,
                        gboolean            check_only)
{
  return constrain_window_mode (window, info, priority, PRIORITY_MAXIMIZATION,
                                check_only, GR8_MODE_CONSTRAINT_MAXIMIZE);
}

static gboolean
constrain_tiling (MetaWindow         *window,
                  ConstraintInfo     *info,
                  ConstraintPriority  priority,
                  gboolean            check_only)
{
  return constrain_window_mode (window, info, priority, PRIORITY_TILING,
                                check_only, GR8_MODE_CONSTRAINT_TILE);
}

static gboolean
constrain_fullscreen (MetaWindow         *window,
                      ConstraintInfo     *info,
                      ConstraintPriority  priority,
                      gboolean            check_only)
{
  return constrain_window_mode (window, info, priority, PRIORITY_FULLSCREEN,
                                check_only, GR8_MODE_CONSTRAINT_FULLSCREEN);
}

/* The Rust snapshot contains only the scalar inputs to each calculation. */
typedef struct
{
  int width;
  int height;
} Gr8ResizeSize;

G_STATIC_ASSERT (sizeof (Gr8ResizeSize) == 2 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (Gr8ResizeSize, height) == sizeof (int));
G_STATIC_ASSERT (G_ALIGNOF (Gr8ResizeSize) == G_ALIGNOF (int));
G_STATIC_ASSERT (META_GRAVITY_NORTH == 2);
G_STATIC_ASSERT (META_GRAVITY_WEST == 4);
G_STATIC_ASSERT (META_GRAVITY_EAST == 6);
G_STATIC_ASSERT (META_GRAVITY_SOUTH == 8);

__attribute__ ((visibility ("hidden")))
gboolean gr8_constrain_size_limits (Gr8ResizeSize  current,
                                    Gr8ResizeSize  min,
                                    Gr8ResizeSize  max,
                                    unsigned int   maximized,
                                    Gr8ResizeSize *output);

__attribute__ ((visibility ("hidden")))
gboolean gr8_constrain_size_increments (Gr8ResizeSize  current,
                                        Gr8ResizeSize  base,
                                        Gr8ResizeSize  step,
                                        Gr8ResizeSize  min,
                                        unsigned int   maximized,
                                        Gr8ResizeSize *output);

__attribute__ ((visibility ("hidden")))
gboolean gr8_constrain_aspect_ratio (Gr8ResizeSize  current,
                                     double         min,
                                     double         max,
                                     unsigned int   gravity,
                                     Gr8ResizeSize *output);

__attribute__ ((visibility ("hidden")))
void gr8_constraint_visibility_margin (int  size,
                                       int *onscreen,
                                       int *offscreen);

static unsigned int
get_maximized_axes (MetaWindow *window)
{
  return (meta_window_config_is_maximized_horizontally (window->config) ? 1u : 0u) |
         (meta_window_config_is_maximized_vertically (window->config) ? 2u : 0u);
}

static void
resize_client_with_gravity (MetaWindow     *window,
                            ConstraintInfo *info,
                            MtkRectangle   *client_rect,
                            Gr8ResizeSize   size)
{
  client_rect->width = size.width;
  client_rect->height = size.height;
  meta_window_client_rect_to_frame_rect (window, client_rect, client_rect);
  meta_rectangle_resize_with_gravity (get_start_rect_for_resize (window, info),
                                      &info->current,
                                      info->resize_gravity,
                                      client_rect->width,
                                      client_rect->height);
}

enum
{
  GR8_INCREMENT_OR_ASPECT,
  GR8_SIZE_LIMITS,
  GR8_SINGLE_MONITOR,
  GR8_FULLY_ONSCREEN,
  GR8_TITLEBAR_VISIBLE,
  GR8_PARTIALLY_ONSCREEN,
};

enum
{
  GR8_CONSTRAINT_MAXIMIZED = 1 << 1,
  GR8_CONSTRAINT_FULLSCREEN = 1 << 2,
  GR8_CONSTRAINT_TILED = 1 << 6,
  GR8_CONSTRAINT_MOVE_ONLY = 1 << 7,
  GR8_CONSTRAINT_WAYLAND = 1 << 8,
  GR8_CONSTRAINT_COMMIT = 1 << 9,
  GR8_CONSTRAINT_REQUIRED = 1 << 10,
  GR8_CONSTRAINT_USER = 1 << 11,
  GR8_CONSTRAINT_CLIENT_MOVE = 1 << 12,
  GR8_CONSTRAINT_ONE_MONITOR = 1 << 13,
  GR8_CONSTRAINT_RULE = 1 << 14,
  GR8_CONSTRAINT_UNCONSTRAINED_DRAG = 1 << 15,
  GR8_CONSTRAINT_SAME_TOP_RESIZE = 1 << 16,
};

__attribute__ ((visibility ("hidden")))
gboolean gr8_constraint_applicable (guint          kind,
                                     guint          state,
                                     MetaWindowType type,
                                     MtkRectangle   rect);

static guint
gr8_resize_constraint_facts (MetaWindow     *window,
                             ConstraintInfo *info)
{
  return (meta_window_is_maximized (window) ? GR8_CONSTRAINT_MAXIMIZED : 0) |
         (meta_window_is_fullscreen (window) ? GR8_CONSTRAINT_FULLSCREEN : 0) |
         (meta_window_is_tiled_side_by_side (window) ? GR8_CONSTRAINT_TILED : 0) |
         (info->action_type == ACTION_MOVE ? GR8_CONSTRAINT_MOVE_ONLY : 0);
}

static guint
gr8_visibility_constraint_facts (MetaWindow     *window,
                                 ConstraintInfo *info)
{
  return (meta_window_is_fullscreen (window) ? GR8_CONSTRAINT_FULLSCREEN : 0) |
         (meta_window_get_placement_rule (window) ? GR8_CONSTRAINT_RULE : 0) |
         (info->is_user_action ? GR8_CONSTRAINT_USER : 0);
}

static gboolean
constrain_size_increments (MetaWindow         *window,
                           ConstraintInfo     *info,
                           ConstraintPriority  priority,
                           gboolean            check_only)
{
  Gr8ResizeSize size;
  MtkRectangle client_rect;

  if (priority > PRIORITY_SIZE_HINTS_INCREMENTS ||
      !gr8_constraint_applicable (GR8_INCREMENT_OR_ASPECT,
                                 gr8_resize_constraint_facts (window, info),
                                 window->type, info->current))
    return TRUE;

  meta_window_frame_rect_to_client_rect (window, &info->current, &client_rect);
  MetaSizeHints hints = meta_window_get_normal_hints (window);

  if (!gr8_constrain_size_increments (
        (Gr8ResizeSize) { client_rect.width, client_rect.height },
        (Gr8ResizeSize) { hints.base_width, hints.base_height },
        (Gr8ResizeSize) { hints.width_inc, hints.height_inc },
        (Gr8ResizeSize) { hints.min_width, hints.min_height },
        get_maximized_axes (window), &size))
    return TRUE;
  if (check_only)
    return FALSE;

  resize_client_with_gravity (window, info, &client_rect, size);
  return TRUE;
}

static gboolean
constrain_size_limits (MetaWindow         *window,
                        ConstraintInfo     *info,
                        ConstraintPriority  priority,
                        gboolean            check_only)
{
  Gr8ResizeSize size;
  MtkRectangle min_size, max_size;
  guint facts;

  if (priority > PRIORITY_SIZE_HINTS_LIMITS)
    return TRUE;

  facts =
    (info->action_type == ACTION_MOVE ? GR8_CONSTRAINT_MOVE_ONLY : 0) |
    (window->client_type == META_WINDOW_CLIENT_TYPE_WAYLAND ? GR8_CONSTRAINT_WAYLAND : 0) |
    (meta_window_is_fullscreen (window) ? GR8_CONSTRAINT_FULLSCREEN : 0) |
    ((info->flags & META_MOVE_RESIZE_WAYLAND_FINISH_MOVE_RESIZE) ? GR8_CONSTRAINT_COMMIT : 0);
  if (!gr8_constraint_applicable (GR8_SIZE_LIMITS, facts, window->type, info->current))
    return TRUE;

  get_size_limits (window, &min_size, &max_size);
  if (!gr8_constrain_size_limits (
        (Gr8ResizeSize) { info->current.width, info->current.height },
        (Gr8ResizeSize) { min_size.width, min_size.height },
        (Gr8ResizeSize) { max_size.width, max_size.height },
        get_maximized_axes (window), &size))
    return TRUE;
  if (check_only)
    return FALSE;

  meta_rectangle_resize_with_gravity (get_start_rect_for_resize (window, info),
                                      &info->current,
                                      info->resize_gravity,
                                      size.width, size.height);
  return TRUE;
}

static gboolean
constrain_aspect_ratio (MetaWindow         *window,
                        ConstraintInfo     *info,
                        ConstraintPriority  priority,
                        gboolean            check_only)
{
  Gr8ResizeSize size;
  MtkRectangle client_rect;
  double min_aspect, max_aspect;

  if (priority > PRIORITY_ASPECT_RATIO)
    return TRUE;

  MetaSizeHints hints = meta_window_get_normal_hints (window);

  min_aspect = hints.min_aspect.x /
               (double) hints.min_aspect.y;
  max_aspect = hints.max_aspect.x /
               (double) hints.max_aspect.y;
  if (!gr8_constraint_applicable (GR8_INCREMENT_OR_ASPECT,
                                  gr8_resize_constraint_facts (window, info),
                                  window->type, info->current))
    return TRUE;

  meta_window_frame_rect_to_client_rect (window, &info->current, &client_rect);
  if (!gr8_constrain_aspect_ratio (
        (Gr8ResizeSize) { client_rect.width, client_rect.height },
        min_aspect, max_aspect, info->resize_gravity, &size))
    return TRUE;
  if (check_only)
    return FALSE;

  resize_client_with_gravity (window, info, &client_rect, size);
  return TRUE;
}

G_STATIC_ASSERT (ACTION_MOVE == 0);
G_STATIC_ASSERT (ACTION_RESIZE == 1);

__attribute__ ((visibility ("hidden")))
gboolean gr8_constrain_to_region (const GList        *region,
                                   guint               fixed_directions,
                                   guint               action,
                                   gboolean            user_action,
                                   gboolean            check_only,
                                   const MtkRectangle *minimum,
                                   MtkRectangle       *current,
                                   void              (*warn) (guint));

static void
warn_region_constraint (guint warning)
{
  switch (warning)
    {
    case 0:
      g_warning ("No rect whose size to clamp to found!");
      return;
    case 1:
      g_warning ("No rect to clip to found!");
      return;
    case 2:
      g_warning ("No rect to shove into found!");
      return;
    }

  g_assert_not_reached ();
}

static gboolean
do_screen_and_monitor_relative_constraints (
  MetaWindow     *window,
  GList          *region_spanning_rectangles,
  ConstraintInfo *info,
  gboolean        check_only)
{
  MtkRectangle min_size, max_size;

#ifdef WITH_VERBOSE_MODE
  if (meta_is_verbose ())
    {
      /* First, log some debugging information */
      char spanning_region[1 + 28 * g_list_length (region_spanning_rectangles)];

      meta_topic (META_DEBUG_GEOMETRY,
                  "screen/monitor constraint; region_spanning_rectangles: %s",
                  meta_rectangle_region_to_string (region_spanning_rectangles, ", ",
                                                   spanning_region));
    }
#endif

  get_size_limits (window, &min_size, &max_size);
  return gr8_constrain_to_region (region_spanning_rectangles,
                                  info->fixed_directions, info->action_type,
                                  info->is_user_action, check_only, &min_size,
                                  &info->current, warn_region_constraint);
}

static gboolean
constrain_to_single_monitor (MetaWindow         *window,
                             ConstraintInfo     *info,
                             ConstraintPriority  priority,
                             gboolean            check_only)
{
  /* a quirk for x11 clients that tries to move their windows
   * by themselves when doing interactive moves.
   */
  gboolean client_driven_interactive_move = TRUE;
  guint facts;
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (info->backend);

  if (priority > PRIORITY_ENTIRELY_VISIBLE_ON_SINGLE_MONITOR)
    return TRUE;

#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    client_driven_interactive_move = meta_window_x11_get_frame (window) == NULL;
#endif

  facts = gr8_visibility_constraint_facts (window, info) |
          (window->require_on_single_monitor ? GR8_CONSTRAINT_REQUIRED : 0) |
          (client_driven_interactive_move ? GR8_CONSTRAINT_CLIENT_MOVE : 0) |
          (meta_monitor_manager_get_num_logical_monitors (monitor_manager) == 1
           ? GR8_CONSTRAINT_ONE_MONITOR : 0);
  if (!gr8_constraint_applicable (GR8_SINGLE_MONITOR, facts, window->type, info->current))
    return TRUE;

  /* Have a helper function handle the constraint for us */
  return do_screen_and_monitor_relative_constraints (window,
                                                     info->usable_monitor_region,
                                                     info,
                                                     check_only);
}

static gboolean
constrain_fully_onscreen (MetaWindow         *window,
                          ConstraintInfo     *info,
                          ConstraintPriority  priority,
                          gboolean            check_only)
{
  guint facts;

  if (priority > PRIORITY_ENTIRELY_VISIBLE_ON_WORKAREA)
    return TRUE;

  facts = gr8_visibility_constraint_facts (window, info) |
          (window->require_fully_onscreen ? GR8_CONSTRAINT_REQUIRED : 0);
  if (!gr8_constraint_applicable (GR8_FULLY_ONSCREEN, facts, window->type, info->current))
    return TRUE;

  /* Have a helper function handle the constraint for us */
  return do_screen_and_monitor_relative_constraints (window,
                                                     info->usable_screen_region,
                                                     info,
                                                     check_only);
}

typedef struct
{
  int horizontal, top, bottom, min_width, min_height;
} Gr8VisibilityMargin;

typedef gboolean (*Gr8VisibilitySolver) (MetaWindow     *window,
                                         GList          *region,
                                         ConstraintInfo *info,
                                         gboolean        check_only);

__attribute__ ((visibility ("hidden")))
gboolean gr8_constrain_visibility (MetaWindow                *window,
                                   GList                     *region,
                                   ConstraintInfo            *info,
                                   gboolean                   check_only,
                                   const Gr8VisibilityMargin *margin,
                                   Gr8VisibilitySolver        resolve);

static gboolean
constrain_visible_region (MetaWindow     *window,
                          ConstraintInfo *info,
                          gboolean        check_only,
                          gboolean        titlebar_only)
{
  Gr8VisibilityMargin margin;
#ifdef HAVE_XWAYLAND
  MetaFrameBorders borders;
#endif

  gr8_constraint_visibility_margin (info->current.width,
                                    &margin.min_width, &margin.horizontal);
  gr8_constraint_visibility_margin (info->current.height,
                                    &margin.min_height, &margin.bottom);
  margin.top = titlebar_only ? 0 : margin.bottom;

  /* A server-side titlebar may touch the bottom panel. */
#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11 &&
      meta_window_x11_get_frame_borders (window, &borders))
    {
      margin.min_height = borders.visible.top;
      margin.bottom = info->current.height - borders.visible.top;
    }
#endif

  return gr8_constrain_visibility (window, info->usable_screen_region, info,
                                   check_only, &margin,
                                   do_screen_and_monitor_relative_constraints);
}

static gboolean
constrain_titlebar_visible (MetaWindow         *window,
                            ConstraintInfo     *info,
                            ConstraintPriority  priority,
                            gboolean            check_only)
{
  MetaWindowDrag *window_drag;
  guint facts;

  if (priority > PRIORITY_TITLEBAR_VISIBLE)
    return TRUE;

  window_drag = meta_compositor_get_current_window_drag (window->display->compositor);
  facts = gr8_visibility_constraint_facts (window, info) |
          (window->require_titlebar_visible ? GR8_CONSTRAINT_REQUIRED : 0);
  if (!window_drag ||
      (meta_window_drag_get_grab_op (window_drag) & META_GRAB_OP_WINDOW_FLAG_UNCONSTRAINED) != 0)
    facts |= GR8_CONSTRAINT_UNCONSTRAINED_DRAG;

  if (window_drag &&
      meta_grab_op_is_resizing (meta_window_drag_get_grab_op (window_drag)) &&
      info->orig.y == info->current.y)
    facts |= GR8_CONSTRAINT_SAME_TOP_RESIZE;

  if (!gr8_constraint_applicable (GR8_TITLEBAR_VISIBLE, facts, window->type, info->current))
    return TRUE;

  return constrain_visible_region (window, info, check_only, TRUE);
}

static gboolean
constrain_partially_onscreen (MetaWindow         *window,
                              ConstraintInfo     *info,
                              ConstraintPriority  priority,
                              gboolean            check_only)
{
  if (priority > PRIORITY_PARTIALLY_VISIBLE_ON_WORKAREA)
    return TRUE;

  if (!gr8_constraint_applicable (GR8_PARTIALLY_ONSCREEN,
                                  gr8_visibility_constraint_facts (window, info),
                                  window->type, info->current))
    return TRUE;

  return constrain_visible_region (window, info, check_only, FALSE);
}
