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

#include "config.h"

#include "core/meta-workspace-manager-private.h"

#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "core/window-private.h"
#include "core/workspace-private.h"
#include "meta/meta-enum-types.h"
#include "meta/prefs.h"
#include "meta/util.h"

G_DEFINE_TYPE (MetaWorkspaceManager, meta_workspace_manager, G_TYPE_OBJECT)

enum
{
  WORKSPACE_ADDED,
  WORKSPACE_REMOVED,
  WORKSPACE_SWITCHED,
  WORKSPACES_REORDERED,
  ACTIVE_WORKSPACE_CHANGED,
  SHOWING_DESKTOP_CHANGED,
  LAST_SIGNAL
};

enum
{
  PROP_0,

  PROP_LAYOUT_COLUMNS,
  PROP_LAYOUT_ROWS,

  PROP_N_WORKSPACES
};

static guint workspace_manager_signals [LAST_SIGNAL] = { 0 };

static void prefs_changed_callback (MetaPreference pref,
                                    gpointer       data);

static void meta_workspace_manager_init_workspaces (MetaWorkspaceManager *workspace_manager);

static void
meta_workspace_manager_get_property (GObject    *object,
                                     guint       prop_id,
                                     GValue     *value,
                                     GParamSpec *pspec)
{
  MetaWorkspaceManager *workspace_manager = META_WORKSPACE_MANAGER (object);

  switch (prop_id)
    {
    case PROP_LAYOUT_COLUMNS:
      g_value_set_int (value, meta_workspace_manager_get_layout_columns (workspace_manager));
      break;
    case PROP_LAYOUT_ROWS:
      g_value_set_int (value, meta_workspace_manager_get_layout_rows (workspace_manager));
      break;
    case PROP_N_WORKSPACES:
      g_value_set_int (value, meta_workspace_manager_get_n_workspaces (workspace_manager));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_workspace_manager_finalize (GObject *object)
{
  MetaWorkspaceManager *workspace_manager = META_WORKSPACE_MANAGER (object);
  MetaWorkspace *workspace;

  meta_prefs_remove_listener (prefs_changed_callback, workspace_manager);

  gr8_workspace_collection_set_active (&workspace_manager->state, NULL);
  while ((workspace = meta_workspace_manager_get_workspace_by_index (workspace_manager, 0)))
    meta_workspace_remove (workspace);

  gr8_workspace_manager_state_finalize (&workspace_manager->state);
  G_OBJECT_CLASS (meta_workspace_manager_parent_class)->finalize (object);
}

static void
meta_workspace_manager_class_init (MetaWorkspaceManagerClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);

  object_class->get_property = meta_workspace_manager_get_property;

  object_class->finalize = meta_workspace_manager_finalize;

  workspace_manager_signals[WORKSPACE_ADDED] =
    g_signal_new ("workspace-added",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE,
                  1,
                  G_TYPE_INT);

  workspace_manager_signals[WORKSPACE_REMOVED] =
    g_signal_new ("workspace-removed",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE,
                  1,
                  G_TYPE_INT);

  workspace_manager_signals[WORKSPACE_SWITCHED] =
    g_signal_new ("workspace-switched",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE,
                  3,
                  G_TYPE_INT,
                  G_TYPE_INT,
                  META_TYPE_MOTION_DIRECTION);

  /* Emitted when calling meta_workspace_manager_reorder_workspace.
   *
   * This signal is emitted when a workspace has been reordered to
   * a different index. Note that other workspaces can change
   * their index too when reordering happens.
   */
  workspace_manager_signals[WORKSPACES_REORDERED] =
    g_signal_new ("workspaces-reordered",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  workspace_manager_signals[ACTIVE_WORKSPACE_CHANGED] =
    g_signal_new ("active-workspace-changed",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  workspace_manager_signals[SHOWING_DESKTOP_CHANGED] =
    g_signal_new ("showing-desktop-changed",
                  G_TYPE_FROM_CLASS (klass),
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  g_object_class_install_property (object_class,
                                   PROP_LAYOUT_COLUMNS,
                                   g_param_spec_int ("layout-columns", NULL, NULL,
                                                     -1, G_MAXINT, 1,
                                                     G_PARAM_READABLE | G_PARAM_STATIC_STRINGS));

  g_object_class_install_property (object_class,
                                   PROP_LAYOUT_ROWS,
                                   g_param_spec_int ("layout-rows", NULL, NULL,
                                                     -1, G_MAXINT, -1,
                                                     G_PARAM_READABLE | G_PARAM_STATIC_STRINGS));

  g_object_class_install_property (object_class,
                                   PROP_N_WORKSPACES,
                                   g_param_spec_int ("n-workspaces", NULL, NULL,
                                                     1, G_MAXINT, 1,
                                                     G_PARAM_READABLE | G_PARAM_STATIC_NAME));
}

static void
meta_workspace_manager_init (MetaWorkspaceManager *workspace_manager)
{
  gr8_workspace_manager_state_init (&workspace_manager->state);
}

static gpointer
ref_workspace (gconstpointer workspace,
               gpointer      user_data)
{
  return g_object_ref ((gpointer) workspace);
}

GList *
meta_workspace_manager_ref_snapshot (MetaWorkspaceManager *manager)
{
  /* The collection holds an ordinary GObject reference to every entry. */
  return g_list_copy_deep (meta_workspace_manager_get_workspaces (manager),
                           ref_workspace, NULL);
}

void
meta_workspace_manager_reload_work_areas (MetaWorkspaceManager *workspace_manager)
{
  g_autoptr (MetaWorkspaceManager) hold_manager = g_object_ref (workspace_manager);
  g_autolist (GObject) workspaces = meta_workspace_manager_ref_snapshot (workspace_manager);

  /* Invalidation can release the last snapshot reference to a monitor. */
  for (GList *l = workspaces; l; l = l->next)
    {
      if (meta_workspace_manager_has_workspace (hold_manager, l->data))
        meta_workspace_invalidate_work_area (l->data);
    }
}

MetaWorkspaceManager *
meta_workspace_manager_new (MetaDisplay *display)
{
  MetaWorkspaceManager *workspace_manager;

  workspace_manager = g_object_new (META_TYPE_WORKSPACE_MANAGER, NULL);

  workspace_manager->display = display;

  /* This is the default layout extracted from default
   * variable values in update_num_workspaces ()
   * This can be overridden using _NET_DESKTOP_LAYOUT in
   * meta_x11_display_new (), if it's specified */
  meta_workspace_manager_update_workspace_layout (workspace_manager,
                                                  META_DISPLAY_TOPLEFT,
                                                  FALSE,
                                                  1,
                                                  -1);

  /* There must be at least one workspace at all times,
   * so create that required workspace.
   */
  meta_workspace_new (workspace_manager);

  meta_workspace_manager_init_workspaces (workspace_manager);

  meta_prefs_add_listener (prefs_changed_callback, workspace_manager);

  return workspace_manager;
}

void
meta_workspace_manager_init_workspaces (MetaWorkspaceManager *workspace_manager)
{
  int num;

  g_return_if_fail (META_IS_WORKSPACE_MANAGER (workspace_manager));

  if (meta_prefs_get_dynamic_workspaces ())
    /* This will be properly updated using _NET_NUMBER_OF_DESKTOPS
     * (if set) in meta_x11_display_new () */
    num = 1;
  else
    num = meta_prefs_get_num_workspaces ();

  meta_workspace_manager_update_num_workspaces (workspace_manager, META_CURRENT_TIME, num);

  meta_workspace_activate (meta_workspace_manager_get_workspace_by_index (workspace_manager, 0),
                           META_CURRENT_TIME);

  meta_workspace_manager_reload_work_areas (workspace_manager);
}

int
meta_workspace_manager_get_n_workspaces (MetaWorkspaceManager *workspace_manager)
{
  return gr8_workspace_collection_count (&workspace_manager->state);
}

/**
 * meta_workspace_manager_get_workspace_by_index:
 * @workspace_manager: a #MetaWorkspaceManager
 * @index: index of one of the display's workspaces
 *
 * Gets the workspace object for one of a workspace manager's workspaces given the workspace
 * index. It's valid to call this function with an out-of-range index and it
 * will robustly return %NULL.
 *
 * Return value: (transfer none) (nullable): the workspace object with specified
 *   index, or %NULL if the index is out of range.
 */
MetaWorkspace *
meta_workspace_manager_get_workspace_by_index (MetaWorkspaceManager *workspace_manager,
                                               int                   idx)
{
  return gr8_workspace_collection_at (&workspace_manager->state, idx);
}

typedef enum
{
  GR8_WORKSPACE_LIFECYCLE_INSPECT,
  GR8_WORKSPACE_LIFECYCLE_CREATE,
  GR8_WORKSPACE_LIFECYCLE_ACTIVATE_SUBJECT,
  GR8_WORKSPACE_LIFECYCLE_SELECT_NEIGHBOR,
  GR8_WORKSPACE_LIFECYCLE_RELOCATE,
  GR8_WORKSPACE_LIFECYCLE_ACTIVATE_REPLACEMENT,
  GR8_WORKSPACE_LIFECYCLE_DETACH,
  GR8_WORKSPACE_LIFECYCLE_SYNC_PREFERENCES,
  GR8_WORKSPACE_LIFECYCLE_ACTIVE_CHANGED,
  GR8_WORKSPACE_LIFECYCLE_INDEX_CHANGED,
  GR8_WORKSPACE_LIFECYCLE_QUEUE_WORKAREA,
  GR8_WORKSPACE_LIFECYCLE_ADDED,
  GR8_WORKSPACE_LIFECYCLE_REMOVED,
  GR8_WORKSPACE_LIFECYCLE_COUNT_CHANGED,
  GR8_WORKSPACE_LIFECYCLE_CAPTURE_TAIL,
  GR8_WORKSPACE_LIFECYCLE_SELECT_TAIL_WORKSPACE,
  GR8_WORKSPACE_LIFECYCLE_INSPECT_ACTIVE_TAIL,
  GR8_WORKSPACE_LIFECYCLE_SELECT_CREATED_WORKSPACE,
} Gr8WorkspaceLifecycleEffect;

enum
{
  GR8_WORKSPACE_LIFECYCLE_LIVE = 1 << 0,
  GR8_WORKSPACE_LIFECYCLE_CURRENT = 1 << 1,
  GR8_WORKSPACE_LIFECYCLE_MEMBER = 1 << 2,
  GR8_WORKSPACE_LIFECYCLE_ACTIVE = 1 << 3,
  GR8_WORKSPACE_LIFECYCLE_EMPTY = 1 << 4,
  GR8_WORKSPACE_LIFECYCLE_REPLACEMENT_MEMBER = 1 << 5,
  GR8_WORKSPACE_LIFECYCLE_STATIC = 1 << 6,
  GR8_WORKSPACE_LIFECYCLE_ACTIVE_INDEX_CHANGED = 1 << 7,
  GR8_WORKSPACE_LIFECYCLE_DETACHED = 1 << 8,
  GR8_WORKSPACE_LIFECYCLE_NEWER_ACTIVATION = 1 << 9,
  GR8_WORKSPACE_LIFECYCLE_ACTIVE_IN_TAIL = 1 << 10,
};

typedef enum
{
  GR8_WORKSPACE_LIFECYCLE_APPEND,
  GR8_WORKSPACE_LIFECYCLE_REMOVE,
  GR8_WORKSPACE_LIFECYCLE_RESIZE,
} Gr8WorkspaceLifecycleAction;

typedef struct
{
  guint flags;
  int index, count, affected, created;
} Gr8WorkspaceLifecycleState;

typedef struct
{
  MetaWorkspaceManager *manager;
  MetaDisplay *display;
  MetaWorkspace *subject;
  MetaWorkspace *replacement;
  GPtrArray *affected;
  GPtrArray *created;
  guint32 timestamp;
  guint64 generation;
  guint64 activation_generation;
  int closing;
  int removed_index;
  Gr8WorkspaceLifecycleAction action;
} Gr8WorkspaceLifecycle;

__attribute__ ((visibility ("hidden")))
gboolean gr8_workspace_lifecycle (gpointer                     context,
                                  Gr8WorkspaceLifecycleAction  action,
                                  int                          argument,
                                  Gr8WorkspaceLifecycleState (*apply) (gpointer,
                                                                        Gr8WorkspaceLifecycleEffect,
                                                                        int));

static gboolean
workspace_has_only_sticky_windows (MetaWorkspace *workspace)
{
  g_autolist (GObject) windows = meta_workspace_ref_member_snapshot (workspace);

  for (GList *link = windows; link; link = link->next)
    {
      MetaWindow *window = link->data;

      if (!window->on_all_workspaces)
        return FALSE;
    }

  return TRUE;
}

static void
capture_workspace_links (GPtrArray *affected,
                         GList     *first,
                         GList     *past_last,
                         gboolean   reverse)
{
  /* Notifications use captured workspace identities, not the list links. */
  for (GList *link = first; link != past_last; link = reverse ? link->prev : link->next)
    g_ptr_array_add (affected, g_object_ref (link->data));
}

static Gr8WorkspaceLifecycleState
apply_workspace_lifecycle (gpointer                    data,
                           Gr8WorkspaceLifecycleEffect effect,
                           int                         index)
{
  Gr8WorkspaceLifecycle *lifecycle = data;
  MetaWorkspaceManager *manager = lifecycle->manager;
  MetaDisplay *display = lifecycle->display;
  Gr8WorkspaceLifecycleState state = { .index = -1 };
  Gr8WorkspaceGenerations generations;

  if (display->closing != lifecycle->closing)
    return state;

  switch (effect)
    {
    case GR8_WORKSPACE_LIFECYCLE_INSPECT:
      break;
    case GR8_WORKSPACE_LIFECYCLE_CREATE:
      {
        MetaWorkspace *workspace = meta_workspace_new (manager);

        g_set_object (&lifecycle->subject, workspace);
        if (workspace && lifecycle->action == GR8_WORKSPACE_LIFECYCLE_RESIZE)
          g_ptr_array_add (lifecycle->created, g_object_ref (workspace));
        break;
      }
    case GR8_WORKSPACE_LIFECYCLE_ACTIVATE_SUBJECT:
      if (meta_workspace_manager_has_workspace (manager, lifecycle->subject))
        meta_workspace_activate (lifecycle->subject, lifecycle->timestamp);
      break;
    case GR8_WORKSPACE_LIFECYCLE_SELECT_NEIGHBOR:
      g_set_object (&lifecycle->replacement,
                    meta_workspace_manager_get_workspace_by_index (manager, index));
      break;
    case GR8_WORKSPACE_LIFECYCLE_RELOCATE:
      if (meta_workspace_manager_has_workspace (manager, lifecycle->subject) &&
          meta_workspace_manager_has_workspace (manager, lifecycle->replacement))
        meta_workspace_relocate_windows (lifecycle->subject, lifecycle->replacement);
      break;
    case GR8_WORKSPACE_LIFECYCLE_ACTIVATE_REPLACEMENT:
      if (meta_workspace_manager_has_workspace (manager, lifecycle->replacement))
        meta_workspace_activate (lifecycle->replacement, lifecycle->timestamp);
      break;
    case GR8_WORKSPACE_LIFECYCLE_DETACH:
      {
        MetaWorkspace *workspace = lifecycle->subject;
        GList *workspaces = meta_workspace_manager_get_workspaces (manager);
        GList *link = g_list_find (workspaces, workspace);

        if (!link || workspace == meta_workspace_manager_get_active_workspace (manager) ||
            (!link->prev && !link->next) || !workspace_has_only_sticky_windows (workspace))
          break;

        if (lifecycle->action == GR8_WORKSPACE_LIFECYCLE_REMOVE)
          {
            lifecycle->removed_index = g_list_position (workspaces, link);
            if (lifecycle->removed_index < meta_workspace_manager_get_active_workspace_index (manager))
              state.flags |= GR8_WORKSPACE_LIFECYCLE_ACTIVE_INDEX_CHANGED;

            capture_workspace_links (lifecycle->affected, link->next, NULL, FALSE);
          }
        meta_workspace_remove (workspace);
        state.flags |= GR8_WORKSPACE_LIFECYCLE_DETACHED;
        break;
      }
    case GR8_WORKSPACE_LIFECYCLE_SYNC_PREFERENCES:
      meta_prefs_set_num_workspaces (meta_workspace_manager_get_n_workspaces (manager));
      break;
    case GR8_WORKSPACE_LIFECYCLE_ACTIVE_CHANGED:
      g_signal_emit (manager, workspace_manager_signals[ACTIVE_WORKSPACE_CHANGED], 0, NULL);
      break;
    case GR8_WORKSPACE_LIFECYCLE_INDEX_CHANGED:
      {
        MetaWorkspace *workspace = g_ptr_array_index (lifecycle->affected, index);

        if (meta_workspace_manager_has_workspace (manager, workspace))
          meta_workspace_index_changed (workspace);
        break;
      }
    case GR8_WORKSPACE_LIFECYCLE_QUEUE_WORKAREA:
      meta_display_queue_workarea_recalc (display);
      break;
    case GR8_WORKSPACE_LIFECYCLE_ADDED:
      {
        int position = gr8_workspace_collection_index (&manager->state, lifecycle->subject);

        if (position >= 0)
          g_signal_emit (manager, workspace_manager_signals[WORKSPACE_ADDED], 0, position);
        break;
      }
    case GR8_WORKSPACE_LIFECYCLE_REMOVED:
      g_signal_emit (manager, workspace_manager_signals[WORKSPACE_REMOVED],
                     0, lifecycle->removed_index);
      break;
    case GR8_WORKSPACE_LIFECYCLE_COUNT_CHANGED:
      g_object_notify (G_OBJECT (manager), "n-workspaces");
      break;
    case GR8_WORKSPACE_LIFECYCLE_CAPTURE_TAIL:
      {
        GList *anchor = g_list_nth (meta_workspace_manager_get_workspaces (manager), index);

        if (anchor)
          {
            g_set_object (&lifecycle->replacement, anchor->data);
            capture_workspace_links (lifecycle->affected, g_list_last (anchor), anchor, TRUE);
          }
        break;
      }
    case GR8_WORKSPACE_LIFECYCLE_SELECT_TAIL_WORKSPACE:
      g_set_object (&lifecycle->subject, g_ptr_array_index (lifecycle->affected, index));
      break;
    case GR8_WORKSPACE_LIFECYCLE_INSPECT_ACTIVE_TAIL:
      if (g_ptr_array_find (lifecycle->affected, meta_workspace_manager_get_active_workspace (manager), NULL))
        state.flags |= GR8_WORKSPACE_LIFECYCLE_ACTIVE_IN_TAIL;
      break;
    case GR8_WORKSPACE_LIFECYCLE_SELECT_CREATED_WORKSPACE:
      g_set_object (&lifecycle->subject, g_ptr_array_index (lifecycle->created, index));
      break;
    }

  if (display->closing != lifecycle->closing)
    return state;

  state.flags |= GR8_WORKSPACE_LIFECYCLE_LIVE;
  generations = gr8_workspace_manager_get_generations (&manager->state);
  if (generations.lifecycle == lifecycle->generation)
    state.flags |= GR8_WORKSPACE_LIFECYCLE_CURRENT;
  if (generations.activation != lifecycle->activation_generation)
    state.flags |= GR8_WORKSPACE_LIFECYCLE_NEWER_ACTIVATION;

  state.index = gr8_workspace_collection_index (&manager->state, lifecycle->subject);
  if (state.index >= 0)
    {
      state.flags |= GR8_WORKSPACE_LIFECYCLE_MEMBER;
      if (meta_workspace_manager_get_active_workspace (manager) == lifecycle->subject)
        state.flags |= GR8_WORKSPACE_LIFECYCLE_ACTIVE;
      if (lifecycle->action != GR8_WORKSPACE_LIFECYCLE_APPEND &&
          workspace_has_only_sticky_windows (lifecycle->subject))
        state.flags |= GR8_WORKSPACE_LIFECYCLE_EMPTY;
    }

  if (meta_workspace_manager_has_workspace (manager, lifecycle->replacement))
    state.flags |= GR8_WORKSPACE_LIFECYCLE_REPLACEMENT_MEMBER;
  if (!meta_prefs_get_dynamic_workspaces ())
    state.flags |= GR8_WORKSPACE_LIFECYCLE_STATIC;
  state.count = meta_workspace_manager_get_n_workspaces (manager);
  state.affected = lifecycle->affected->len;
  state.created = lifecycle->created->len;
  return state;
}

static MetaWorkspace *
run_workspace_lifecycle (MetaWorkspaceManager       *manager,
                         MetaWorkspace              *subject,
                         guint32                     timestamp,
                         Gr8WorkspaceLifecycleAction action,
                         int                         argument)
{
  g_autoptr (MetaWorkspaceManager) hold_manager = g_object_ref (manager);
  g_autoptr (GObject) hold_display = g_object_ref (G_OBJECT (manager->display));
  g_autoptr (GPtrArray) affected = g_ptr_array_new_with_free_func (g_object_unref);
  g_autoptr (GPtrArray) created = g_ptr_array_new_with_free_func (g_object_unref);
  Gr8WorkspaceLifecycle lifecycle = {
    .manager = hold_manager,
    .display = META_DISPLAY (hold_display),
    .subject = subject ? g_object_ref (subject) : NULL,
    .affected = affected,
    .created = created,
    .timestamp = timestamp,
    .generation = gr8_workspace_manager_advance_lifecycle (&manager->state),
    .activation_generation = meta_workspace_get_switch_generation (manager),
    .closing = manager->display->closing,
    .action = action,
  };
  MetaWorkspace *result = NULL;

  if (gr8_workspace_lifecycle (&lifecycle, action, argument, apply_workspace_lifecycle))
    result = lifecycle.subject;

  g_clear_object (&lifecycle.subject);
  g_clear_object (&lifecycle.replacement);
  return result;
}

void
meta_workspace_manager_remove_workspace (MetaWorkspaceManager *workspace_manager,
                                         MetaWorkspace        *workspace,
                                         guint32               timestamp)
{
  if (!meta_workspace_manager_has_workspace (workspace_manager, workspace) ||
      meta_workspace_manager_get_n_workspaces (workspace_manager) <= 1)
    return;

  run_workspace_lifecycle (workspace_manager, workspace, timestamp, GR8_WORKSPACE_LIFECYCLE_REMOVE, 0);
}

/**
 * meta_workspace_manager_append_new_workspace:
 * @workspace_manager: a #MetaWorkspaceManager
 * @activate: %TRUE if the workspace should be switched to after creation
 * @timestamp: if switching to a new workspace, timestamp to be used when
 *   focusing a window on the new workspace. (Doesn't hurt to pass a valid
 *   timestamp when available even if not switching workspaces.)
 *
 * Append a new workspace to the workspace manager and (optionally) switch to that
 * display.
 *
 * Return value: (transfer none): the newly appended workspace.
 */
MetaWorkspace *
meta_workspace_manager_append_new_workspace (MetaWorkspaceManager *workspace_manager,
                                             gboolean              activate,
                                             guint32               timestamp)
{
  return run_workspace_lifecycle (workspace_manager, NULL, timestamp,
                                  GR8_WORKSPACE_LIFECYCLE_APPEND, activate);
}

void
meta_workspace_manager_update_num_workspaces (MetaWorkspaceManager *workspace_manager,
                                              guint32               timestamp,
                                              int                   new_num)
{
  if (new_num <= 0 ||
      meta_workspace_manager_get_n_workspaces (workspace_manager) == new_num)
    return;

  run_workspace_lifecycle (workspace_manager, NULL, timestamp, GR8_WORKSPACE_LIFECYCLE_RESIZE, new_num);
}

typedef enum
{
  GR8_WORKSPACE_REORDER_COMMIT,
  GR8_WORKSPACE_REORDER_ACTIVE_CHANGED,
  GR8_WORKSPACE_REORDER_INDEX_CHANGED,
  GR8_WORKSPACE_REORDER_QUEUE_WORKAREA,
  GR8_WORKSPACE_REORDER_REORDERED,
} Gr8WorkspaceReorderEffect;

typedef struct
{
  gboolean live;
  int active_index;
  int affected;
} Gr8WorkspaceReorderState;

typedef struct
{
  MetaWorkspaceManager *manager;
  MetaWorkspace *workspace;
  GPtrArray *affected;
  int original_index;
  int closing;
} Gr8WorkspaceReorder;

__attribute__ ((visibility ("hidden")))
void gr8_reorder_workspaces (gpointer                   context,
                             int                        index,
                             int                        new_index,
                             int                        active_index,
                             Gr8WorkspaceReorderState (*apply) (gpointer,
                                                                Gr8WorkspaceReorderEffect,
                                                                int));

static Gr8WorkspaceReorderState
apply_workspace_reorder (gpointer                  data,
                         Gr8WorkspaceReorderEffect effect,
                         int                       index)
{
  Gr8WorkspaceReorder *reorder = data;
  MetaWorkspaceManager *manager = reorder->manager;
  MetaDisplay *display = manager->display;
  Gr8WorkspaceReorderState state = { 0 };

  switch (effect)
    {
    case GR8_WORKSPACE_REORDER_COMMIT:
      {
        GList *workspaces;
        int first = MIN (reorder->original_index, index);
        int last = MAX (reorder->original_index, index);

        if (!gr8_workspace_collection_reorder (&manager->state, reorder->workspace, index))
          return state;
        gr8_workspace_manager_advance_lifecycle (&manager->state);

        /* Pin the affected identities before a signal can remove or
         * rearrange their GList links.
         */
        workspaces = meta_workspace_manager_get_workspaces (manager);
        capture_workspace_links (reorder->affected, g_list_nth (workspaces, first),
                                 g_list_nth (workspaces, last + 1), FALSE);

        state.affected = reorder->affected->len;
        state.active_index = meta_workspace_manager_get_active_workspace_index (manager);
        break;
      }
    case GR8_WORKSPACE_REORDER_ACTIVE_CHANGED:
      g_signal_emit (manager, workspace_manager_signals[ACTIVE_WORKSPACE_CHANGED], 0, NULL);
      break;
    case GR8_WORKSPACE_REORDER_INDEX_CHANGED:
      {
        MetaWorkspace *workspace = g_ptr_array_index (reorder->affected, index);

        if (meta_workspace_manager_has_workspace (manager, workspace))
          meta_workspace_index_changed (workspace);
        break;
      }
    case GR8_WORKSPACE_REORDER_QUEUE_WORKAREA:
      meta_display_queue_workarea_recalc (display);
      break;
    case GR8_WORKSPACE_REORDER_REORDERED:
      g_signal_emit (manager, workspace_manager_signals[WORKSPACES_REORDERED], 0, NULL);
      break;
    }

  state.live = display->closing == reorder->closing;
  return state;
}

/**
 * meta_workspace_manager_reorder_workspace:
 * @workspace_manager: a #MetaWorkspaceManager
 * @workspace: a #MetaWorkspace to reorder
 * @new_index: the new index of the passed workspace
 *
 * Reorder a workspace to a new index. If the workspace is currently active
 * the "active-workspace-changed" signal will be emitted.
 * If the workspace's index is the same as @new_index or the workspace
 * will not be found in the list, this function will return.
 *
 * Calling this function will also emit the "workspaces-reordered" signal.
 */
void
meta_workspace_manager_reorder_workspace (MetaWorkspaceManager *workspace_manager,
                                          MetaWorkspace        *workspace,
                                          int                   new_index)
{
  int index;
  g_autoptr (MetaWorkspaceManager) hold_manager = NULL;
  g_autoptr (GObject) hold_display = NULL;
  g_autoptr (GPtrArray) affected = NULL;
  Gr8WorkspaceReorder reorder;

  g_return_if_fail (META_IS_WORKSPACE_MANAGER (workspace_manager));
  g_return_if_fail (new_index >= 0 &&
                    new_index < meta_workspace_manager_get_n_workspaces (workspace_manager));

  index = gr8_workspace_collection_index (&workspace_manager->state, workspace);
  g_return_if_fail (index >= 0);

  hold_manager = g_object_ref (workspace_manager);
  hold_display = g_object_ref (G_OBJECT (workspace_manager->display));
  affected = g_ptr_array_new_with_free_func (g_object_unref);
  reorder = (Gr8WorkspaceReorder) {
    .manager = hold_manager,
    .workspace = workspace,
    .affected = affected,
    .original_index = index,
    .closing = workspace_manager->display->closing,
  };
  gr8_reorder_workspaces (&reorder, index, new_index,
                          meta_workspace_manager_get_active_workspace_index (workspace_manager),
                          apply_workspace_reorder);
}

void
meta_workspace_manager_update_workspace_layout (MetaWorkspaceManager *workspace_manager,
                                                MetaDisplayCorner     starting_corner,
                                                gboolean              vertical_layout,
                                                int                   n_rows,
                                                int                   n_columns)
{
  Gr8WorkspaceLayoutParameters layout = {
    .rows = n_rows,
    .columns = n_columns,
    .corner = starting_corner,
    .vertical = vertical_layout != FALSE,
  };

  g_return_if_fail (META_IS_WORKSPACE_MANAGER (workspace_manager));
  g_return_if_fail (n_rows > 0 || n_columns > 0);
  g_return_if_fail (n_rows != 0 && n_columns != 0);

  if (!gr8_workspace_manager_update_layout (&workspace_manager->state, layout))
    return;

  meta_topic (META_DEBUG_WORKSPACES,
              "Workspace layout rows = %d cols = %d orientation = %d starting corner = %u",
              layout.rows, layout.columns, layout.vertical, layout.corner);
  g_object_notify (G_OBJECT (workspace_manager), "layout-columns");
  g_object_notify (G_OBJECT (workspace_manager), "layout-rows");
}

/**
 * meta_workspace_manager_override_workspace_layout:
 * @workspace_manager: a #MetaWorkspaceManager
 * @starting_corner: the corner at which the first workspace is found
 * @vertical_layout: if %TRUE the workspaces are laid out in columns rather than rows
 * @n_rows: number of rows of workspaces, or -1 to determine the number of rows from
 *   @n_columns and the total number of workspaces
 * @n_columns: number of columns of workspaces, or -1 to determine the number of columns from
 *   @n_rows and the total number of workspaces
 *
 * Explicitly set the layout of workspaces. Once this has been called, the contents of the
 * _NET_DESKTOP_LAYOUT property on the root window are completely ignored.
 */
void
meta_workspace_manager_override_workspace_layout (MetaWorkspaceManager *workspace_manager,
                                                  MetaDisplayCorner     starting_corner,
                                                  gboolean              vertical_layout,
                                                  int                   n_rows,
                                                  int                   n_columns)
{
  gr8_workspace_manager_set_layout_overridden (&workspace_manager->state, FALSE);

  meta_workspace_manager_update_workspace_layout (workspace_manager,
                                                  starting_corner,
                                                  vertical_layout,
                                                  n_rows,
                                                  n_columns);

  gr8_workspace_manager_set_layout_overridden (&workspace_manager->state, TRUE);
}

#ifdef WITH_VERBOSE_MODE
static const char *
meta_workspace_manager_corner_to_string (MetaDisplayCorner corner)
{
  switch (corner)
    {
    case META_DISPLAY_TOPLEFT:
      return "TopLeft";
    case META_DISPLAY_TOPRIGHT:
      return "TopRight";
    case META_DISPLAY_BOTTOMLEFT:
      return "BottomLeft";
    case META_DISPLAY_BOTTOMRIGHT:
      return "BottomRight";
    }

  return "Unknown";
}
#endif /* WITH_VERBOSE_MODE */

typedef struct
{
  int index;
  int row;
  int column;
} Gr8WorkspaceNeighbor;

typedef struct
{
  gboolean found;
  int direction;
} Gr8WorkspaceSoundDirection;

G_STATIC_ASSERT (META_DISPLAY_TOPLEFT == 0);
G_STATIC_ASSERT (META_DISPLAY_TOPRIGHT == 1);
G_STATIC_ASSERT (META_DISPLAY_BOTTOMLEFT == 2);
G_STATIC_ASSERT (META_DISPLAY_BOTTOMRIGHT == 3);
G_STATIC_ASSERT (META_MOTION_UP == -1);
G_STATIC_ASSERT (META_MOTION_DOWN == -2);
G_STATIC_ASSERT (META_MOTION_LEFT == -3);
G_STATIC_ASSERT (META_MOTION_RIGHT == -4);
G_STATIC_ASSERT (META_MOTION_UP_LEFT == -5);
G_STATIC_ASSERT (META_MOTION_UP_RIGHT == -6);
G_STATIC_ASSERT (META_MOTION_DOWN_LEFT == -7);
G_STATIC_ASSERT (META_MOTION_DOWN_RIGHT == -8);
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaWorkspaceLayout, cols) == sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaWorkspaceLayout, grid) == 2 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaWorkspaceLayout, grid_area) ==
                 2 * sizeof (int) + sizeof (int *));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaWorkspaceLayout, current_row) ==
                 3 * sizeof (int) + sizeof (int *));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaWorkspaceLayout, current_col) ==
                 4 * sizeof (int) + sizeof (int *));

__attribute__ ((visibility ("hidden")))
MetaWorkspaceLayout gr8_workspace_layout_build (const Gr8WorkspaceManagerState *state,
                                                int                            num_workspaces,
                                                int                            current,
                                                int *                        (*allocate) (gsize));

__attribute__ ((visibility ("hidden")))
Gr8WorkspaceNeighbor gr8_workspace_layout_neighbor (const Gr8WorkspaceManagerState *state,
                                                    int                            num_workspaces,
                                                    int                            current,
                                                    int                            direction,
                                                    gboolean                       ltr);

__attribute__ ((visibility ("hidden")))
int gr8_workspace_layout_switch_direction (const Gr8WorkspaceManagerState *state,
                                            int                            num_workspaces,
                                            int                            from,
                                            int                            to,
                                            gboolean                       rtl);

__attribute__ ((visibility ("hidden")))
Gr8WorkspaceSoundDirection gr8_workspace_layout_sound_direction (const Gr8WorkspaceManagerState *state,
                                                                  int                            num_workspaces,
                                                                  int                            from,
                                                                  int                            to);

static int *
allocate_workspace_grid (gsize area)
{
  return g_try_new (int, area);
}

void
meta_workspace_manager_calc_workspace_layout (MetaWorkspaceManager *workspace_manager,
                                              int                   num_workspaces,
                                              int                   current_space,
                                              MetaWorkspaceLayout  *layout)
{
  *layout = gr8_workspace_layout_build (&workspace_manager->state, num_workspaces,
                                        current_space,
                                        allocate_workspace_grid);

#ifdef WITH_VERBOSE_MODE
  if (meta_is_topic_enabled (META_DEBUG_WORKSPACES))
    {
      Gr8WorkspaceLayoutParameters parameters = gr8_workspace_manager_get_layout (&workspace_manager->state);
      g_autoptr (GString) str = NULL;
      int r, c;

      meta_topic (META_DEBUG_WORKSPACES,
                  "Getting layout rows = %d cols = %d current = %d "
                  "num_spaces = %d vertical = %s corner = %s",
                  layout->rows, layout->cols, current_space, num_workspaces,
                  parameters.vertical ? "(true)" : "(false)",
                  meta_workspace_manager_corner_to_string (parameters.corner));

      str = g_string_new ("Workspace layout:");
      r = 0;
      while (r < layout->rows)
        {
          g_string_append (str, "\n");
          c = 0;
          while (c < layout->cols)
            {
              if (r == layout->current_row &&
                  c == layout->current_col)
                {
                  g_string_append_printf (str, "*%2d ",
                                          layout->grid[r * layout->cols + c]);
                }
              else
                {
                  g_string_append_printf (str, "%3d ",
                                          layout->grid[r * layout->cols + c]);
                }
              ++c;
            }
          ++r;
        }
      meta_topic (META_DEBUG_WORKSPACES,
                  "%s", str->str);
    }
#endif /* WITH_VERBOSE_MODE */
}

void
meta_workspace_manager_free_workspace_layout (MetaWorkspaceLayout *layout)
{
  g_free (layout->grid);
}

int
meta_workspace_manager_get_neighbor_index (MetaWorkspaceManager *workspace_manager,
                                           int                   current,
                                           MetaMotionDirection   direction,
                                           gboolean              ltr)
{
  int num_workspaces =
    meta_workspace_manager_get_n_workspaces (workspace_manager);
  Gr8WorkspaceNeighbor neighbor =
    gr8_workspace_layout_neighbor (&workspace_manager->state, num_workspaces,
                                   current, direction, ltr);

  if (neighbor.index >= num_workspaces)
    meta_bug ("calc_workspace_layout left an invalid (too-high) workspace number %d in the grid",
              neighbor.index);

  meta_topic (META_DEBUG_WORKSPACES,
              "Neighbor workspace is %d at row %d col %d",
              neighbor.index, neighbor.row, neighbor.column);

  return neighbor.index;
}

MetaMotionDirection
meta_workspace_manager_get_switch_direction (MetaWorkspaceManager *workspace_manager,
                                             int                   from,
                                             int                   to,
                                             gboolean              rtl)
{
  int num_workspaces =
    meta_workspace_manager_get_n_workspaces (workspace_manager);

  return gr8_workspace_layout_switch_direction (&workspace_manager->state, num_workspaces,
                                                from, to, rtl);
}

gboolean
meta_workspace_manager_get_switch_sound_direction (MetaWorkspaceManager *workspace_manager,
                                                   int                   from,
                                                   int                   to,
                                                   MetaMotionDirection  *direction)
{
  int num_workspaces =
    meta_workspace_manager_get_n_workspaces (workspace_manager);
  Gr8WorkspaceSoundDirection result =
    gr8_workspace_layout_sound_direction (&workspace_manager->state, num_workspaces,
                                          from, to);

  *direction = result.direction;
  return result.found;
}

static void
queue_windows_showing (MetaWorkspaceManager *workspace_manager)
{
  GSList *windows, *l;

  /* Must operate on all windows on display instead of just on the
   * active_workspace's window list, because the active_workspace's
   * window list may not contain the on_all_workspace windows.
   */
  windows = meta_display_list_windows (workspace_manager->display, META_LIST_DEFAULT);

  for (l = windows; l; l = l->next)
    {
      MetaWindow *w = l->data;

      meta_window_queue (w, META_QUEUE_CALC_SHOWING);
    }

  g_slist_free (windows);
}

void
meta_workspace_manager_minimize_all_on_active_workspace_except (MetaWorkspaceManager *workspace_manager,
                                                                MetaWindow           *keep)
{
  MetaWorkspace *workspace = meta_workspace_manager_get_active_workspace (workspace_manager);
  g_autoptr (GObject) hold_workspace = g_object_ref (G_OBJECT (workspace));
  g_autolist (GObject) windows = meta_workspace_ref_member_snapshot (workspace);

  for (GList *l = windows; l; l = l->next)
    {
      MetaWindow *w = l->data;

      if (w->has_minimize_func && w != keep &&
          meta_workspace_contains_window (workspace, w))
        meta_window_minimize (w);
    }
}

void
meta_workspace_manager_show_desktop (MetaWorkspaceManager *workspace_manager,
                                     guint32               timestamp)
{
  g_autolist (GObject) mru = NULL;

  if (meta_workspace_manager_get_active_workspace (workspace_manager)->showing_desktop)
    return;

  meta_workspace_manager_get_active_workspace (workspace_manager)->showing_desktop = TRUE;

  queue_windows_showing (workspace_manager);

  /* Focus the most recently used META_WINDOW_DESKTOP window, if there is one;
   * see bug 159257.
   */
  mru = meta_workspace_ref_mru_snapshot (meta_workspace_manager_get_active_workspace (workspace_manager));
  for (GList *l = mru; l; l = l->next)
    {
      MetaWindow *w = l->data;

      if (w->type == META_WINDOW_DESKTOP)
        {
          meta_window_focus (w, timestamp);
          break;
        }
    }

  g_signal_emit (workspace_manager,
                 workspace_manager_signals[SHOWING_DESKTOP_CHANGED],
                 0, NULL);
}

void
meta_workspace_manager_unshow_desktop (MetaWorkspaceManager *workspace_manager)
{
  if (!meta_workspace_manager_get_active_workspace (workspace_manager)->showing_desktop)
    return;

  meta_workspace_manager_get_active_workspace (workspace_manager)->showing_desktop = FALSE;

  queue_windows_showing (workspace_manager);

  g_signal_emit (workspace_manager,
                 workspace_manager_signals[SHOWING_DESKTOP_CHANGED],
                 0, NULL);
}

/**
 * meta_workspace_manager_get_workspaces: (skip)
 * @workspace_manager: a #MetaWorkspaceManager
 *
 * Returns: (transfer none) (element-type Meta.Workspace): The workspaces for @display
 */
GList *
meta_workspace_manager_get_workspaces (MetaWorkspaceManager *workspace_manager)
{
  return gr8_workspace_collection_list (&workspace_manager->state);
}

int
meta_workspace_manager_get_active_workspace_index (MetaWorkspaceManager *workspace_manager)
{
  MetaWorkspace *active = meta_workspace_manager_get_active_workspace (workspace_manager);

  if (!active)
    return -1;

  return meta_workspace_index (active);
}

/**
 * meta_workspace_manager_get_active_workspace:
 * @workspace_manager: A #MetaWorkspaceManager
 *
 * Returns: (transfer none): The current workspace
 */
MetaWorkspace *
meta_workspace_manager_get_active_workspace (MetaWorkspaceManager *workspace_manager)
{
  return gr8_workspace_collection_active (&workspace_manager->state);
}

void
meta_workspace_manager_workspace_switched (MetaWorkspaceManager *workspace_manager,
                                           int                   from,
                                           int                   to,
                                           MetaMotionDirection   direction)
{
  g_signal_emit (workspace_manager,
                 workspace_manager_signals[WORKSPACE_SWITCHED], 0,
                 from, to, direction);
}

static void
prefs_changed_callback (MetaPreference pref,
                        gpointer       data)
{
  MetaWorkspaceManager *workspace_manager = data;

  if ((pref == META_PREF_NUM_WORKSPACES ||
       pref == META_PREF_DYNAMIC_WORKSPACES) &&
      !meta_prefs_get_dynamic_workspaces ())
    {
      guint32 timestamp;
      int new_num;

      timestamp =
        meta_display_get_current_time_roundtrip (workspace_manager->display);
      new_num = meta_prefs_get_num_workspaces ();
      meta_workspace_manager_update_num_workspaces (workspace_manager,
                                                    timestamp, new_num);
    }
}

int
meta_workspace_manager_get_layout_columns (MetaWorkspaceManager *workspace_manager)
{
  g_return_val_if_fail (META_IS_WORKSPACE_MANAGER (workspace_manager), -1);

  return gr8_workspace_manager_get_layout (&workspace_manager->state).columns;
}

int
meta_workspace_manager_get_layout_rows (MetaWorkspaceManager *workspace_manager)
{
  g_return_val_if_fail (META_IS_WORKSPACE_MANAGER (workspace_manager), -1);

  return gr8_workspace_manager_get_layout (&workspace_manager->state).rows;
}
