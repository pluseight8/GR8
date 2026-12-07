/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/*
 * Copyright (C) 2001 Havoc Pennington
 * Copyright (C) 2003 Rob Adams
 * Copyright (C) 2004, 2005 Elijah Newren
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
 * MetaWorkspace:
 *
 * Workspaces
 *
 * A workspace is a set of windows which all live on the same
 * screen.  (You may also see the name "desktop" around the place,
 * which is the EWMH's name for the same thing.)  Only one workspace
 * of a screen may be active at once; all windows on all other workspaces
 * are unmapped.
 */

#include "config.h"

#include "meta/workspace.h"

#include <string.h>

#include "backends/meta-backend-private.h"
#include "backends/meta-cursor-tracker-private.h"
#include "backends/meta-logical-monitor-private.h"
#include "cogl/cogl.h"
#include "compositor/compositor-private.h"
#include "core/boxes-private.h"
#include "core/meta-workspace-manager-private.h"
#include "core/workspace-private.h"
#include "meta/prefs.h"

void meta_workspace_queue_calc_showing   (MetaWorkspace *workspace);

G_DEFINE_TYPE (MetaWorkspace, meta_workspace, G_TYPE_OBJECT);

enum
{
  PROP_0,

  PROP_N_WINDOWS,
  PROP_WORKSPACE_INDEX,
  PROP_ACTIVE,

  PROP_LAST,
};

static GParamSpec *obj_props[PROP_LAST];

enum
{
  WINDOW_ADDED,
  WINDOW_REMOVED,

  LAST_SIGNAL
};

static guint signals[LAST_SIGNAL] = { 0 };

typedef struct
{
  MetaLogicalMonitor *object;
  MtkRectangle bounds;
  float scale;
  MtkMonitorTransform transform;
} Gr8MonitorInput;

G_STATIC_ASSERT (sizeof (MetaStrut) == 20 && G_STRUCT_OFFSET (MetaStrut, side) == 16);
G_STATIC_ASSERT (sizeof (MetaEdge) == 24 && G_STRUCT_OFFSET (MetaEdge, edge_type) == 20);
G_STATIC_ASSERT (META_SIDE_LEFT == 1 && META_SIDE_RIGHT == 2 &&
                 META_SIDE_TOP == 4 && META_SIDE_BOTTOM == 8);

Gr8WorkAreaCache * gr8_work_area_cache_new (void);
void gr8_work_area_cache_free (Gr8WorkAreaCache *cache);
Gr8WorkAreaSnapshot * gr8_work_area_cache_invalidate (Gr8WorkAreaCache *cache, gboolean retire);
gboolean gr8_work_area_cache_retired (const Gr8WorkAreaCache *cache);
Gr8WorkAreaSnapshot * gr8_work_area_cache_current (const Gr8WorkAreaCache *cache);
guint64 gr8_work_area_cache_begin (Gr8WorkAreaCache *cache);
Gr8WorkAreaSnapshot * gr8_work_area_build (const Gr8WorkAreaCache *cache,
                                          MtkRectangle base,
                                          const Gr8MonitorInput *monitors, gsize n_monitors,
                                          const MetaStrut *struts, gsize n_struts);
void gr8_work_area_cache_finish (Gr8WorkAreaCache *cache, guint64 ticket,
                                 Gr8WorkAreaSnapshot *snapshot, gboolean valid);
gboolean gr8_work_area_cache_set_builtin (Gr8WorkAreaCache *cache, const GSList *struts);
GSList * gr8_work_area_cache_copy_builtin (const Gr8WorkAreaCache *cache);
void gr8_work_area_extend_strut (MetaStrut *strut, MtkRectangle screen);
gboolean gr8_work_area_cache_read_rect (const Gr8WorkAreaCache *cache,
                                       MetaLogicalMonitor     *monitor,
                                       MtkRectangle           *out);
void gr8_work_area_warning (guint kind, int size);
Gr8WorkspaceMembers *gr8_workspace_members_new (void);
void gr8_workspace_members_free (Gr8WorkspaceMembers *members);
void gr8_workspace_members_clear (Gr8WorkspaceMembers *members);
gboolean gr8_workspace_members_contains (Gr8WorkspaceMembers *members,
                                         MetaWindow          *window);
guint gr8_workspace_members_count (Gr8WorkspaceMembers *members);
void gr8_workspace_members_prepend (Gr8WorkspaceMembers *members,
                                    MetaWindow          *window);
void gr8_workspace_members_unlink (Gr8WorkspaceMembers *members,
                                   MetaWindow          *window);
void gr8_workspace_members_promote (Gr8WorkspaceMembers *members,
                                    MetaWindow          *window,
                                    gboolean             on_target,
                                    gboolean             explicitly_sticky,
                                    gboolean             sticky,
                                    gboolean          (* is_sticky) (MetaWindow *));
gboolean gr8_workspace_members_demote (Gr8WorkspaceMembers *members,
                                       MetaWindow          *window);
void gr8_workspace_members_after (Gr8WorkspaceMembers *members,
                                   MetaWindow          *window,
                                   MetaWindow          *anchor);
GList *gr8_workspace_members_snapshot (Gr8WorkspaceMembers *members,
                                       gboolean             mru);

typedef struct _MetaWorkspaceFocusableAncestorData
{
  MetaWorkspace *workspace;
  MetaWindow *out_window;
} MetaWorkspaceFocusableAncestorData;

static void
meta_workspace_get_property (GObject      *object,
                             guint         prop_id,
                             GValue       *value,
                             GParamSpec   *pspec)
{
  MetaWorkspace *ws = META_WORKSPACE (object);

  switch (prop_id)
    {
    case PROP_N_WINDOWS:
      g_value_set_uint (value, gr8_workspace_members_count (ws->members));
      break;
    case PROP_WORKSPACE_INDEX:
      g_value_set_uint (value, meta_workspace_index (ws));
      break;
    case PROP_ACTIVE:
      g_value_set_boolean (value, meta_workspace_manager_get_active_workspace (ws->manager) == ws);
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_workspace_finalize (GObject *object)
{
  MetaWorkspace *workspace = META_WORKSPACE (object);

  gr8_workspace_members_free (workspace->members);
  gr8_work_area_cache_free (workspace->work_area_cache);
  G_OBJECT_CLASS (meta_workspace_parent_class)->finalize (object);
}

static void
meta_workspace_class_init (MetaWorkspaceClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);
  object_class->finalize = meta_workspace_finalize;
  object_class->get_property = meta_workspace_get_property;

  signals[WINDOW_ADDED] = g_signal_new ("window-added",
                                        G_TYPE_FROM_CLASS (klass),
                                        G_SIGNAL_RUN_LAST,
                                        0,
                                        NULL, NULL, NULL,
                                        G_TYPE_NONE, 1,
                                        META_TYPE_WINDOW);
  signals[WINDOW_REMOVED] = g_signal_new ("window-removed",
                                          G_TYPE_FROM_CLASS (klass),
                                          G_SIGNAL_RUN_LAST,
                                          0,
                                          NULL, NULL, NULL,
                                          G_TYPE_NONE, 1,
                                          META_TYPE_WINDOW);

  obj_props[PROP_N_WINDOWS] = g_param_spec_uint ("n-windows", NULL, NULL,
                                                 0, G_MAXUINT, 0,
                                                 G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_WORKSPACE_INDEX] = g_param_spec_uint ("workspace-index", NULL, NULL,
                                                       0, G_MAXUINT, 0,
                                                       G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_ACTIVE] = g_param_spec_boolean ("active", NULL, NULL,
                                                 FALSE,
                                                 G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  g_object_class_install_properties (object_class, PROP_LAST, obj_props);
}

static void
meta_workspace_init (MetaWorkspace *workspace)
{
  workspace->work_area_cache = gr8_work_area_cache_new ();
  workspace->members = gr8_workspace_members_new ();
}

MetaWorkspace *
meta_workspace_new (MetaWorkspaceManager *workspace_manager)
{
  MetaDisplay *display = workspace_manager->display;
  MetaWorkspace *workspace;
  g_autoptr (GObject) display_ref = g_object_ref (G_OBJECT (display));
  g_autoptr (GObject) manager_ref = g_object_ref (G_OBJECT (workspace_manager));
  g_autoptr (GObject) hold = NULL;

  workspace = g_object_new (META_TYPE_WORKSPACE, NULL);
  hold = g_object_ref (G_OBJECT (workspace));

  workspace->display = display;
  workspace->manager = workspace_manager;

  gr8_workspace_collection_append (&workspace_manager->state,
                                    g_list_prepend (NULL, workspace));

  workspace->showing_desktop = FALSE;

  meta_workspace_populate_sticky (workspace);

  return meta_workspace_manager_has_workspace (workspace_manager, workspace) ? workspace : NULL;
}

/* Ensure that the workspace is empty by making sure that
 * all of our windows are on-all-workspaces. */
static void
assert_workspace_empty (MetaWorkspace *workspace)
{
#ifndef G_DISABLE_ASSERT
  g_autolist (GObject) windows = meta_workspace_ref_member_snapshot (workspace);
  for (GList *l = windows; l; l = l->next)
    {
      MetaWindow *window = l->data;
      g_assert (window->on_all_workspaces);
    }
#endif
}

void
meta_workspace_remove (MetaWorkspace *workspace)
{
  MetaWorkspaceManager *manager = workspace->manager;
  g_autoptr (Gr8WorkAreaSnapshot) previous = NULL;
  GList *detached;

  g_return_if_fail (workspace != meta_workspace_manager_get_active_workspace (manager));

  assert_workspace_empty (workspace);

  detached = gr8_workspace_collection_detach (&manager->state, workspace);
  g_return_if_fail (detached);
  g_list_free_1 (detached);

  previous = gr8_work_area_cache_invalidate (workspace->work_area_cache, TRUE);

  gr8_workspace_members_clear (workspace->members);

  g_object_unref (workspace);

  /* don't bother to reset names, pagers can just ignore
   * extra ones
   */
}

static void
update_workspace_default_focus (MetaWorkspace *workspace,
                                MetaWindow    *not_this_one)
{
  MetaWorkspaceManager *manager = workspace->manager;
  MetaWorkspace *active = meta_workspace_manager_get_active_workspace (manager);
  guint64 generation = meta_workspace_get_switch_generation (manager);
  int closing = workspace->display->closing;
  GSList *windows = meta_display_list_windows (workspace->display, META_LIST_DEFAULT);

  for (GSList *l = windows; l; l = l->next)
    g_object_ref (l->data);

  for (GSList *l = windows; l; l = l->next)
    {
      MetaWindow *window = l->data;

      if (workspace->display->closing != closing ||
          workspace->display->workspace_manager != manager ||
          meta_workspace_manager_get_active_workspace (manager) != active ||
          meta_workspace_get_switch_generation (manager) != generation ||
          !meta_workspace_manager_has_workspace (manager, workspace))
        break;
      if (!window->unmanaging && window != not_this_one &&
          meta_window_located_on_workspace (window, workspace))
        meta_window_update_appears_focused (window);
    }
  g_slist_free_full (windows, g_object_unref);
}

/* Native storage and signals. Rust sequences the edits and notifications. */
GList *
meta_workspace_ref_member_snapshot (MetaWorkspace *workspace)
{
  return gr8_workspace_members_snapshot (workspace->members, FALSE);
}

GList *
meta_workspace_ref_mru_snapshot (MetaWorkspace *workspace)
{
  return gr8_workspace_members_snapshot (workspace->members, TRUE);
}

gboolean
meta_workspace_contains_window (MetaWorkspace *workspace,
                                 MetaWindow    *window)
{
  return gr8_workspace_members_contains (workspace->members, window);
}

static gboolean
mru_window_is_sticky (MetaWindow *window)
{
  return window->workspace == NULL;
}

void
meta_workspace_mru_promote (MetaWorkspace *workspace,
                             MetaWindow    *window,
                             gboolean       on_target)
{
  gr8_workspace_members_promote (workspace->members, window, on_target,
                                 window->on_all_workspaces_requested,
                                 window->on_all_workspaces, mru_window_is_sticky);
}

gboolean
meta_workspace_mru_demote (MetaWorkspace *workspace,
                            MetaWindow    *window)
{
  return gr8_workspace_members_demote (workspace->members, window);
}

void
meta_workspace_mru_after (MetaWorkspace *workspace,
                           MetaWindow    *window,
                           MetaWindow    *anchor)
{
  gr8_workspace_members_after (workspace->members, window, anchor);
}

void
meta_workspace_membership_effect (MetaWorkspace       *workspace,
                                  MetaWindow          *window,
                                  Gr8MembershipEffect  effect)
{
  switch (effect)
    {
    case GR8_MEMBERSHIP_UNLINK:
      gr8_workspace_members_unlink (workspace->members, window);
      break;
    case GR8_MEMBERSHIP_PREPEND:
      gr8_workspace_members_prepend (workspace->members, window);
      break;
    case GR8_MEMBERSHIP_INVALIDATE:
      if (meta_window_has_struts (window))
        meta_workspace_invalidate_work_area (workspace);
      break;
    case GR8_MEMBERSHIP_UPDATE_FOCUS:
      if (workspace != meta_workspace_manager_get_active_workspace (workspace->manager))
        update_workspace_default_focus (workspace, window);
      break;
    case GR8_MEMBERSHIP_REMOVED:
      g_signal_emit (workspace, signals[WINDOW_REMOVED], 0, window);
      break;
    case GR8_MEMBERSHIP_ADDED:
      g_signal_emit (workspace, signals[WINDOW_ADDED], 0, window);
      break;
    case GR8_MEMBERSHIP_COUNT:
      g_object_notify_by_pspec (G_OBJECT (workspace), obj_props[PROP_N_WINDOWS]);
      break;
    default:
      g_assert_not_reached ();
    }
}

void
meta_workspace_relocate_windows (MetaWorkspace *workspace,
                                 MetaWorkspace *new_home)
{
  MetaWorkspaceManager *manager = workspace->manager;
  g_autoptr (GObject) source = g_object_ref (G_OBJECT (workspace));
  g_autoptr (GObject) destination = g_object_ref (G_OBJECT (new_home));
  g_autolist (GObject) windows = NULL;

  g_return_if_fail (workspace != new_home);

  windows = meta_workspace_ref_member_snapshot (workspace);
  for (GList *l = windows; l; l = l->next)
    {
      MetaWindow *window = l->data;

      if (!meta_workspace_manager_has_workspace (manager, workspace) ||
          !meta_workspace_manager_has_workspace (manager, new_home))
        break;
      if (!window->unmanaging && window->workspace == workspace)
        meta_window_change_workspace (window, new_home);
    }
}

void
meta_workspace_queue_calc_showing  (MetaWorkspace *workspace)
{
  g_autolist (GObject) windows = meta_workspace_ref_member_snapshot (workspace);

  for (GList *l = windows; l; l = l->next)
    meta_window_queue (l->data, META_QUEUE_CALC_SHOWING);
}

static void
workspace_switch_sound (MetaWorkspace *from,
                        MetaWorkspace *to)
{
  MetaSoundPlayer *player;
  MetaMotionDirection direction;
  const char *sound_name;

  if (!meta_workspace_manager_get_switch_sound_direction (from->manager,
                                                           meta_workspace_index (from),
                                                           meta_workspace_index (to),
                                                           &direction))
    {
      g_warning ("Failed to find destination workspace in layout");
      return;
    }

  switch (direction)
    {
    case META_MOTION_LEFT:
      sound_name = "desktop-switch-left";
      break;
    case META_MOTION_RIGHT:
      sound_name = "desktop-switch-right";
      break;
    case META_MOTION_UP:
      sound_name = "desktop-switch-up";
      break;
    case META_MOTION_DOWN:
      sound_name = "desktop-switch-down";
      break;
    default:
      g_warn_if_reached ();
      return;
    }

  player = meta_display_get_sound_player (from->display);
  meta_sound_player_play_from_theme (player,
                                     sound_name, _("Workspace switched"),
                                     NULL);
}

static void
workspace_a11y_notification (MetaWorkspace *workspace)
{
  MetaContext *context = meta_display_get_context (workspace->display);
  MetaBackend *backend = meta_context_get_backend (context);
  ClutterActor *stage = meta_backend_get_stage (backend);
  AtkObject *stage_accessible = clutter_actor_get_accessible (stage);
  int index;

  if (!stage_accessible)
    return;

  index = meta_workspace_index (workspace);
  g_signal_emit_by_name (stage_accessible,
                         "notification",
                         meta_prefs_get_workspace_name (index),
                         ATK_LIVE_POLITE,
                         NULL);
}

typedef struct _Gr8WorkspaceActivation Gr8WorkspaceActivation;

struct _Gr8WorkspaceActivationScope
{
  /* The workspace last submitted to the compositor in this call stack.
   * Early GObject signals can advance active_workspace before the scene. */
  MetaWorkspace *presented;
  Gr8WorkspaceActivation *deferred;
  gboolean submitting_animation;
};

typedef enum
{
  GR8_WORKSPACE_SNAPSHOT,
  GR8_WORKSPACE_FOCUS_SAME,
  GR8_WORKSPACE_PREPARE,
  GR8_WORKSPACE_SET_ACTIVE,
  GR8_WORKSPACE_NOTIFY_MANAGER,
  GR8_WORKSPACE_NOTIFY_NEW,
  GR8_WORKSPACE_ACCESSIBILITY,
  GR8_WORKSPACE_NOTIFY_PREVIOUS,
  GR8_WORKSPACE_SHOW_DESKTOP,
  GR8_WORKSPACE_MOVE_DRAGGED_WINDOW,
  GR8_WORKSPACE_QUEUE_VISIBILITY,
  GR8_WORKSPACE_ANIMATE,
  GR8_WORKSPACE_CHOOSE_FOCUS,
  GR8_WORKSPACE_ACTIVATE_WINDOW,
  GR8_WORKSPACE_REFRESH_FOCUS_APPEARANCE,
  GR8_WORKSPACE_RAISE_DRAGGED_WINDOW,
  GR8_WORKSPACE_FOCUS_DEFAULT,
  GR8_WORKSPACE_COMPLETE,
  GR8_WORKSPACE_RECOVER,
} Gr8WorkspaceEffect;

enum
{
  GR8_WORKSPACE_CURRENT = 1 << 0,
  GR8_WORKSPACE_SAME = 1 << 1,
  GR8_WORKSPACE_HAS_PREVIOUS = 1 << 2,
  GR8_WORKSPACE_EXPLICIT_FOCUS = 1 << 3,
  GR8_WORKSPACE_DRAGGED_WINDOW = 1 << 4,
  GR8_WORKSPACE_NEWER_LOCAL_FOCUS = 1 << 5,
  GR8_WORKSPACE_DEFERRED = 1 << 6,
};

struct _Gr8WorkspaceActivation
{
  MetaWorkspaceManager *manager;
  Gr8WorkspaceActivationScope *scope;
  MetaWorkspace *target;
  MetaWorkspace *previous;
  MetaWorkspace *animation_from;
  MetaWindow *focus;
  MetaWindowDrag *drag;
  guint32 timestamp;
  guint64 generation;
  guint64 focus_generation;
  MetaMotionDirection direction;
  gboolean installed;
  gboolean previous_notified;
  int closing;
};

__attribute__ ((visibility ("hidden")))
void gr8_activate_workspace (gpointer context,
                             guint (*effect) (gpointer, Gr8WorkspaceEffect));

__attribute__ ((visibility ("hidden")))
void gr8_resume_workspace_switch (gpointer context,
                                  guint (*effect) (gpointer, Gr8WorkspaceEffect));

static void
clear_workspace_activation (Gr8WorkspaceActivation *activation)
{
  g_clear_object (&activation->drag);
  g_clear_object (&activation->focus);
  g_clear_object (&activation->animation_from);
  g_clear_object (&activation->previous);
  g_clear_object (&activation->target);
}

static void
free_deferred_activation (Gr8WorkspaceActivation *activation)
{
  clear_workspace_activation (activation);
  g_free (activation);
}

static void
defer_workspace_animation (Gr8WorkspaceActivation *activation)
{
  Gr8WorkspaceActivation *deferred = g_new (Gr8WorkspaceActivation, 1);

  *deferred = *activation;
  deferred->target = g_object_ref (activation->target);
  if (deferred->previous)
    g_object_ref (deferred->previous);
  if (deferred->focus)
    g_object_ref (deferred->focus);
  if (deferred->drag)
    g_object_ref (deferred->drag);

  g_clear_pointer (&activation->scope->deferred, free_deferred_activation);
  activation->scope->deferred = deferred;
}

guint64
meta_workspace_get_switch_generation (MetaWorkspaceManager *manager)
{
  return gr8_workspace_manager_get_generations (&manager->state).activation;
}

static gboolean
activation_has_workspace (Gr8WorkspaceActivation *activation,
                          MetaWorkspace          *workspace)
{
  return workspace && meta_workspace_manager_has_workspace (activation->manager, workspace);
}

static MetaWindow *
activation_get_dragged_window (Gr8WorkspaceActivation *activation)
{
  MetaCompositor *compositor = activation->manager->display->compositor;
  MetaWindowDrag *drag = activation->drag;
  MetaWindow *window;

  if (!compositor || !drag ||
      meta_compositor_get_current_window_drag (compositor) != drag ||
      meta_window_drag_is_ending (drag) ||
      !meta_grab_op_is_moving (meta_window_drag_get_grab_op (drag)))
    return NULL;

  window = meta_window_drag_get_window (drag);
  return window && !window->unmanaging ? window : NULL;
}

static void
activation_queue_visibility (Gr8WorkspaceActivation *activation)
{
  MetaWorkspace *presented = activation->scope->presented;
  MetaWorkspace *previous = activation->previous;

  if (activation_has_workspace (activation, previous))
    meta_workspace_queue_calc_showing (previous);
  if (presented != previous && presented != activation->target &&
      activation_has_workspace (activation, presented))
    meta_workspace_queue_calc_showing (presented);
  if (activation_has_workspace (activation, activation->target))
    meta_workspace_queue_calc_showing (activation->target);
}

static gboolean
activation_is_current (Gr8WorkspaceActivation *activation)
{
  MetaWorkspaceManager *manager = activation->manager;

  return activation->generation == meta_workspace_get_switch_generation (manager) &&
         activation->closing == manager->display->closing &&
         activation_has_workspace (activation, activation->target) &&
         (!activation->installed || meta_workspace_manager_get_active_workspace (manager) == activation->target);
}

static guint
apply_workspace_activation (gpointer           data,
                            Gr8WorkspaceEffect effect)
{
  Gr8WorkspaceActivation *activation = data;
  MetaWorkspaceManager *manager = activation->manager;
  MetaDisplay *display = manager->display;
  MetaWorkspace *target = activation->target;
  MetaWorkspace *previous = activation->previous;
  guint status = 0;

  switch (effect)
    {
    case GR8_WORKSPACE_SNAPSHOT:
      if (previous == target)
        status |= GR8_WORKSPACE_SAME;
      if (previous)
        status |= GR8_WORKSPACE_HAS_PREVIOUS;
      break;
    case GR8_WORKSPACE_FOCUS_SAME:
      if (activation->focus && !activation->focus->unmanaging)
        meta_window_activate (activation->focus, activation->timestamp);
      break;
    case GR8_WORKSPACE_PREPARE:
      {
        MetaWindowDrag *drag = display->compositor
          ? meta_compositor_get_current_window_drag (display->compositor) : NULL;

        if (drag)
          {
            activation->drag = g_object_ref (drag);
            meta_window_drag_update_edges (drag);
          }
        if (activation_is_current (activation) &&
            activation_has_workspace (activation, previous))
          workspace_switch_sound (previous, target);
        break;
      }
    case GR8_WORKSPACE_SET_ACTIVE:
      if (!gr8_workspace_collection_set_active (&manager->state, target))
        return 0;
      activation->generation = gr8_workspace_manager_advance_activation (&manager->state);
      activation->installed = TRUE;
      if (!previous && !activation->scope->presented)
        activation->scope->presented = g_object_ref (target);
      break;
    case GR8_WORKSPACE_NOTIFY_MANAGER:
      g_signal_emit_by_name (manager, "active-workspace-changed");
      break;
    case GR8_WORKSPACE_NOTIFY_NEW:
      g_object_notify_by_pspec (G_OBJECT (target), obj_props[PROP_ACTIVE]);
      break;
    case GR8_WORKSPACE_ACCESSIBILITY:
      workspace_a11y_notification (target);
      break;
    case GR8_WORKSPACE_NOTIFY_PREVIOUS:
      activation->previous_notified = TRUE;
      if (activation_has_workspace (activation, previous))
        g_object_notify_by_pspec (G_OBJECT (previous), obj_props[PROP_ACTIVE]);
      break;
    case GR8_WORKSPACE_SHOW_DESKTOP:
      if (activation->scope->presented &&
          activation->scope->presented->showing_desktop != target->showing_desktop)
        g_signal_emit_by_name (manager, "showing-desktop-changed");
      break;
    case GR8_WORKSPACE_MOVE_DRAGGED_WINDOW:
      {
        MetaWindow *window = activation_get_dragged_window (activation);
        if (window && !meta_window_located_on_workspace (window, target))
          {
            g_autoptr (MetaWindow) held_window = g_object_ref (window);
            meta_window_change_workspace (held_window, target);
          }
        break;
      }
    case GR8_WORKSPACE_QUEUE_VISIBILITY:
      activation_queue_visibility (activation);
      break;
    case GR8_WORKSPACE_ANIMATE:
      {
        MetaWorkspace *presented = activation->scope->presented;

        if (activation->scope->submitting_animation)
          {
            defer_workspace_animation (activation);
            status |= GR8_WORKSPACE_DEFERRED;
            break;
          }

        if (presented != target && display->compositor &&
            activation_has_workspace (activation, presented))
          {
            activation->animation_from = g_object_ref (presented);
            activation->direction = meta_workspace_manager_get_switch_direction (
              manager, gr8_workspace_collection_index (&manager->state, presented),
              gr8_workspace_collection_index (&manager->state, target),
              clutter_get_text_direction () == CLUTTER_TEXT_DIRECTION_RTL);

            /* A compositor/plugin callback can request a new switch. Pair
             * each accepted animation with its actual on-screen source. */
            g_set_object (&activation->scope->presented, target);
            activation->scope->submitting_animation = TRUE;
            meta_compositor_switch_workspace (display->compositor,
                                              activation->animation_from,
                                              target, activation->direction);
            activation->scope->submitting_animation = FALSE;
          }
        else
          {
            g_set_object (&activation->scope->presented, target);
          }
        break;
      }
    case GR8_WORKSPACE_CHOOSE_FOCUS:
      if (activation->focus && !activation->focus->unmanaging)
        status |= GR8_WORKSPACE_EXPLICIT_FOCUS;
      if (activation_get_dragged_window (activation))
        status |= GR8_WORKSPACE_DRAGGED_WINDOW;
      if (activation->focus_generation != meta_display_get_focus_operation (display))
        {
          MetaWindow *focused = meta_display_get_focus_window (display);

          if (focused && !focused->unmanaging &&
              meta_window_located_on_workspace (focused, target))
            status |= GR8_WORKSPACE_NEWER_LOCAL_FOCUS;
        }
      break;
    case GR8_WORKSPACE_ACTIVATE_WINDOW:
      meta_window_activate (activation->focus, activation->timestamp);
      break;
    case GR8_WORKSPACE_REFRESH_FOCUS_APPEARANCE:
      update_workspace_default_focus (target, activation->focus);
      break;
    case GR8_WORKSPACE_RAISE_DRAGGED_WINDOW:
      {
        MetaWindow *window = activation_get_dragged_window (activation);
        if (window)
          {
            g_autoptr (MetaWindow) held_window = g_object_ref (window);
            meta_window_raise (held_window);
          }
        break;
      }
    case GR8_WORKSPACE_FOCUS_DEFAULT:
      meta_workspace_focus_default_window (target, NULL, activation->timestamp);
      break;
    case GR8_WORKSPACE_COMPLETE:
      if (activation_has_workspace (activation, activation->animation_from))
        meta_workspace_manager_workspace_switched (
          manager, gr8_workspace_collection_index (&manager->state, activation->animation_from),
          gr8_workspace_collection_index (&manager->state, target), activation->direction);
      break;
    case GR8_WORKSPACE_RECOVER:
      if (activation->closing == display->closing && activation->installed)
        {
          /* A superseded operation can already have made the old workspace
           * inactive. Reconcile showing and that property using live owners. */
          activation_queue_visibility (activation);
          if (!activation->previous_notified && previous != meta_workspace_manager_get_active_workspace (manager) &&
              activation_has_workspace (activation, previous))
            g_object_notify_by_pspec (G_OBJECT (previous), obj_props[PROP_ACTIVE]);
        }
      break;
    }

  if (activation_is_current (activation))
    status |= GR8_WORKSPACE_CURRENT;
  return status;
}

/**
 * meta_workspace_activate_with_focus:
 * @workspace: a #MetaWorkspace
 * @focus_this: the #MetaWindow to be focused, or %NULL
 * @timestamp: timestamp for @focus_this
 *
 * Switches to @workspace and possibly activates the window @focus_this.
 *
 * The window @focus_this is activated by calling meta_window_activate()
 * which will unminimize it and transient parents, raise it and give it
 * the focus.
 *
 * If a window is currently being moved by the user, it will be
 * moved to @workspace.
 *
 * The advantage of calling this function instead of meta_workspace_activate()
 * followed by meta_window_activate() is that it happens as a unit, so
 * no other window gets focused first before @focus_this.
 */
void
meta_workspace_activate_with_focus (MetaWorkspace *workspace,
                                    MetaWindow    *focus_this,
                                    guint32        timestamp)
{
  g_autoptr (MetaWorkspaceManager) manager = NULL;
  g_autoptr (GObject) hold_display = NULL;
  Gr8WorkspaceActivationScope scope = { 0 };
  Gr8WorkspaceActivation activation;
  gboolean owns_scope;

  g_return_if_fail (META_IS_WORKSPACE (workspace));

  manager = g_object_ref (workspace->manager);
  g_return_if_fail (meta_workspace_manager_has_workspace (manager, workspace));

  hold_display = g_object_ref (G_OBJECT (manager->display));
  owns_scope = !manager->activation_scope;
  if (owns_scope)
    {
      g_set_object (&scope.presented, meta_workspace_manager_get_active_workspace (manager));
      manager->activation_scope = &scope;
    }

  activation = (Gr8WorkspaceActivation) {
    .manager = manager,
    .scope = manager->activation_scope,
    .target = g_object_ref (workspace),
    .focus = focus_this ? g_object_ref (focus_this) : NULL,
    .timestamp = timestamp,
    .generation = meta_workspace_get_switch_generation (manager),
    .focus_generation = meta_display_get_focus_operation (manager->display),
    .closing = manager->display->closing,
  };
  g_set_object (&activation.previous, meta_workspace_manager_get_active_workspace (manager));
  meta_topic (META_DEBUG_WORKSPACES, "Activating workspace %d",
              gr8_workspace_collection_index (&manager->state, workspace));

  gr8_activate_workspace (&activation, apply_workspace_activation);

  if (owns_scope)
    {
      while (scope.deferred)
        {
          Gr8WorkspaceActivation *deferred = g_steal_pointer (&scope.deferred);

          if (activation_is_current (deferred))
            gr8_resume_workspace_switch (deferred, apply_workspace_activation);
          free_deferred_activation (deferred);
        }
      manager->activation_scope = NULL;
    }

  clear_workspace_activation (&activation);
  g_clear_object (&scope.presented);
}

void
meta_workspace_activate (MetaWorkspace *workspace,
                         guint32        timestamp)
{
  meta_workspace_activate_with_focus (workspace, NULL, timestamp);
}

int
meta_workspace_index (MetaWorkspace *workspace)
{
  int ret;

  g_return_val_if_fail (META_IS_WORKSPACE (workspace), -1);

  ret = gr8_workspace_collection_index (&workspace->manager->state, workspace);

  g_return_val_if_fail (ret >= 0, -1);

  return ret;
}

void
meta_workspace_index_changed (MetaWorkspace *workspace)
{
  g_autolist (GObject) windows = meta_workspace_ref_member_snapshot (workspace);

  for (GList *l = windows; l; l = l->next)
    {
      MetaWindow *win = l->data;
      if (meta_workspace_contains_window (workspace, win))
        meta_window_current_workspace_changed (win);
    }

  g_object_notify_by_pspec (G_OBJECT (workspace), obj_props[PROP_WORKSPACE_INDEX]);
}

/**
 * meta_workspace_list_windows:
 * @workspace: a #MetaWorkspace
 *
 * Gets windows contained on the workspace, including workspace->windows
 * and also sticky windows. Override-redirect windows are not included.
 *
 * Return value: (transfer container) (element-type MetaWindow): the list of windows.
 */
GList*
meta_workspace_list_windows (MetaWorkspace *workspace)
{
  GSList *display_windows, *l;
  GList *workspace_windows;

  display_windows = meta_display_list_windows (workspace->display,
                                               META_LIST_DEFAULT);

  workspace_windows = NULL;
  for (l = display_windows; l != NULL; l = l->next)
    {
      MetaWindow *window = l->data;

      if (meta_window_located_on_workspace (window, workspace))
        workspace_windows = g_list_prepend (workspace_windows,
                                            window);
    }

  g_slist_free (display_windows);

  return workspace_windows;
}

void
meta_workspace_invalidate_work_area (MetaWorkspace *workspace)
{
  MetaWindowDrag *window_drag;
  GList *windows, *l;
  g_autoptr (Gr8WorkAreaSnapshot) previous = NULL;
  g_autoptr (GObject) hold = NULL;
  g_autoptr (GObject) manager_ref = NULL;
  g_autoptr (GObject) display_ref = NULL;

  if (gr8_work_area_cache_retired (workspace->work_area_cache))
    return;
  /* Invalidate every build ticket, even if a published cache is absent. */
  gr8_workspace_manager_invalidate_work_area (&workspace->manager->state);
  previous = gr8_work_area_cache_invalidate (workspace->work_area_cache, FALSE);
  if (!previous)
    return;

  /* A debug-log handler can synchronously close the display or remove
   * this workspace. The earlier snapshot stays owned until effects end. */
  hold = g_object_ref (G_OBJECT (workspace));
  manager_ref = g_object_ref (G_OBJECT (workspace->manager));
  display_ref = g_object_ref (G_OBJECT (workspace->display));
  meta_topic (META_DEBUG_WORKAREA, "Invalidating work area for workspace %d",
              meta_workspace_index (workspace));
  if (gr8_work_area_cache_retired (workspace->work_area_cache) ||
      workspace->display->closing || !workspace->display->compositor)
    return;

  window_drag =
    meta_compositor_get_current_window_drag (workspace->display->compositor);

  /* A move or resize must rebuild its independently owned edge arrays. */
  if (window_drag &&
      workspace == meta_workspace_manager_get_active_workspace (workspace->manager))
    meta_window_drag_update_edges (window_drag);

  /* redo the size/position constraints on all windows */
  windows = meta_workspace_list_windows (workspace);

  for (l = windows; l != NULL; l = l->next)
    {
      MetaWindow *w = l->data;
      meta_window_queue (w, META_QUEUE_MOVE_RESIZE);
    }

  g_list_free (windows);

  meta_display_queue_workarea_recalc (workspace->display);
}

void
gr8_work_area_warning (guint kind,
                       int   size)
{
  switch (kind)
    {
    case 0:
      g_warning ("Region to merge was empty! Either you have some "
                 "pathological STRUT list or there's a bug somewhere!");
      break;
    case 1:
      g_warning ("No rect to clip to found!");
      break;
    case 2:
    case 3:
      g_warning ("struts occupy an unusually large percentage of the screen; "
                 "available remaining %s = %d < 100", kind == 2 ? "width" : "height", size);
      break;
    }
}

/* A logical layout can change without another hardware-state read. */
static gboolean
work_area_monitors_match (const GArray *captured,
                          GList        *live)
{
  for (guint i = 0; i < captured->len; i++, live = live->next)
    {
      const Gr8MonitorInput *input = &g_array_index (captured, Gr8MonitorInput, i);
      MetaLogicalMonitor *monitor;

      if (!live || live->data != input->object)
        return FALSE;
      monitor = live->data;
      if (!mtk_rectangle_equal (&monitor->rect, &input->bounds) ||
          monitor->scale != input->scale || monitor->transform != input->transform)
        return FALSE;
    }

  return live == NULL;
}

Gr8WorkAreaSnapshot *
meta_workspace_ref_work_area_snapshot (MetaWorkspace *workspace)
{
  Gr8WorkAreaCache *cache = workspace->work_area_cache;
  Gr8WorkAreaSnapshot *snapshot;
  guint64 ticket;

  snapshot = gr8_work_area_cache_current (cache);
  if (snapshot || gr8_work_area_cache_retired (cache) || workspace->display->closing)
    return snapshot;

  /* A warning can run a log handler that changes the layout or removes
   * this workspace. Keep native owners alive and capture inputs by value.
   * A nested invalidation may build and publish its own replacement. */
  g_autoptr (GObject) hold = g_object_ref (G_OBJECT (workspace));
  for (int attempt = 0; attempt < 2 && (ticket = gr8_work_area_cache_begin (cache)); attempt++)
    {
      MetaWorkspaceManager *manager = workspace->manager;
      g_autoptr (GObject) manager_ref = g_object_ref (G_OBJECT (manager));
      MetaDisplay *display = workspace->display;
      g_autoptr (GObject) display_ref = g_object_ref (G_OBJECT (display));
      MetaBackend *backend = meta_context_get_backend (meta_display_get_context (display));
      MetaMonitorManager *monitors = meta_backend_get_monitor_manager (backend);
      g_autoptr (GObject) monitors_ref = g_object_ref (G_OBJECT (monitors));
      Gr8WorkspaceGenerations before = gr8_workspace_manager_get_generations (&manager->state);
      guint serial = monitors->serial;
      g_autoptr (GArray) inputs = g_array_new (FALSE, FALSE, sizeof (Gr8MonitorInput));
      g_autoptr (GArray) struts = g_array_new (FALSE, FALSE, sizeof (MetaStrut));
      g_autoptr (GList) windows = meta_workspace_list_windows (workspace);
      MtkRectangle screen = { 0 };
      Gr8WorkspaceGenerations after;

      meta_display_get_size (display, &screen.width, &screen.height);
      for (GList *l = meta_monitor_manager_get_logical_monitors (monitors); l; l = l->next)
        {
          MetaLogicalMonitor *monitor = l->data;
          Gr8MonitorInput input = { monitor, monitor->rect, monitor->scale, monitor->transform };
          g_array_append_val (inputs, input);
        }
      for (GList *l = windows; l; l = l->next)
        {
          MetaStrut window_struts[META_WINDOW_MAX_STRUTS];
          gsize n_struts = meta_window_copy_struts (l->data, window_struts);

          g_array_append_vals (struts, window_struts, n_struts);
        }

      snapshot = gr8_work_area_build (cache, screen,
                                     (Gr8MonitorInput *) inputs->data, inputs->len,
                                     (MetaStrut *) struts->data, struts->len);
      after = gr8_workspace_manager_get_generations (&manager->state);
      gr8_work_area_cache_finish (cache, ticket, snapshot,
                                  !display->closing && before.activation == after.activation &&
                                  before.lifecycle == after.lifecycle &&
                                  before.work_area == after.work_area && serial == monitors->serial &&
                                  work_area_monitors_match (inputs,
                                    meta_monitor_manager_get_logical_monitors (monitors)));
      snapshot = gr8_work_area_cache_current (cache);
      if (snapshot)
        return snapshot;
    }
  return NULL;
}

/**
 * meta_workspace_set_builtin_struts:
 * @workspace: a #MetaWorkspace
 * @struts: (element-type Meta.Strut) (transfer none): list of #MetaStrut
 *
 * Sets a list of struts that will be used in addition to the struts
 * of the windows in the workspace when computing the work area of
 * the workspace.
 */
void
meta_workspace_set_builtin_struts (MetaWorkspace *workspace,
                                   GSList        *struts)
{
  if (gr8_work_area_cache_retired (workspace->work_area_cache))
    return;

  MetaContext *context = meta_display_get_context (workspace->display);
  MetaBackend *backend = meta_context_get_backend (context);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaDisplay *display = workspace->display;
  MtkRectangle display_rect = { 0 };
  GSList *l;

  meta_display_get_size (display, &display_rect.width, &display_rect.height);

  for (l = struts; l; l = l->next)
    {
      MetaStrut *strut = l->data;
      MetaLogicalMonitor *logical_monitor;

      logical_monitor =
        meta_monitor_manager_get_logical_monitor_from_rect (monitor_manager,
                                                            &strut->rect);

      if (logical_monitor &&
          meta_monitor_manager_get_logical_monitor_neighbor (monitor_manager, logical_monitor,
                 strut->side == META_SIDE_LEFT ? META_DISPLAY_LEFT :
                 strut->side == META_SIDE_RIGHT ? META_DISPLAY_RIGHT :
                 strut->side == META_SIDE_BOTTOM ? META_DISPLAY_DOWN : META_DISPLAY_UP))
        continue;

      gr8_work_area_extend_strut (strut, display_rect);
    }

  if (gr8_work_area_cache_set_builtin (workspace->work_area_cache, struts))
    meta_workspace_invalidate_work_area (workspace);
}

GSList *
meta_workspace_get_builtin_struts (MetaWorkspace *workspace)
{
  return gr8_work_area_cache_copy_builtin (workspace->work_area_cache);
}

static void
read_work_area (MetaWorkspace      *workspace,
                MetaLogicalMonitor *monitor,
                MtkRectangle       *area)
{
  g_autoptr (MetaLogicalMonitor) hold = NULL;
  g_autoptr (Gr8WorkAreaSnapshot) snapshot = NULL;

  if (gr8_work_area_cache_read_rect (workspace->work_area_cache, monitor, area))
    return;

  /* A warning callback during rebuild can remove or replace this monitor. */
  if (monitor)
    hold = g_object_ref (monitor);
  snapshot = meta_workspace_ref_work_area_snapshot (workspace);
  gr8_work_area_snapshot_rect (snapshot, hold, area);
}

void
meta_workspace_get_work_area_for_logical_monitor (MetaWorkspace      *workspace,
                                                  MetaLogicalMonitor *logical_monitor,
                                                  MtkRectangle       *area)
{
  read_work_area (workspace, logical_monitor, area);
}

/**
 * meta_workspace_get_work_area_for_monitor:
 * @workspace: a #MetaWorkspace
 * @which_monitor: a monitor index
 * @area: (out): location to store the work area
 *
 * Stores the work area for @which_monitor on @workspace
 * in @area.
 */
void
meta_workspace_get_work_area_for_monitor (MetaWorkspace *workspace,
                                          int            which_monitor,
                                          MtkRectangle  *area)
{
  if (gr8_work_area_cache_retired (workspace->work_area_cache))
    {
      *area = (MtkRectangle) { 0 };
      return;
    }

  MetaContext *context = meta_display_get_context (workspace->display);
  MetaBackend *backend = meta_context_get_backend (context);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *logical_monitor;

  logical_monitor =
    meta_monitor_manager_get_logical_monitor_from_number (monitor_manager,
                                                          which_monitor);
  g_return_if_fail (logical_monitor != NULL);

  meta_workspace_get_work_area_for_logical_monitor (workspace,
                                                    logical_monitor,
                                                    area);
}

/**
 * meta_workspace_get_work_area_all_monitors:
 * @workspace: a #MetaWorkspace
 * @area: (out): location to store the work area
 *
 * Stores the work area in @area.
 */
void
meta_workspace_get_work_area_all_monitors (MetaWorkspace *workspace,
                                           MtkRectangle  *area)
{
  read_work_area (workspace, NULL, area);
}

#ifdef WITH_VERBOSE_MODE
static const char *
meta_motion_direction_to_string (MetaMotionDirection direction)
{
  switch (direction)
    {
    case META_MOTION_UP:
      return "Up";
    case META_MOTION_DOWN:
      return "Down";
    case META_MOTION_LEFT:
      return "Left";
    case META_MOTION_RIGHT:
      return "Right";
    case META_MOTION_UP_RIGHT:
      return "Up-Right";
    case META_MOTION_DOWN_RIGHT:
      return "Down-Right";
    case META_MOTION_UP_LEFT:
      return "Up-Left";
    case META_MOTION_DOWN_LEFT:
      return "Down-Left";
    }

  return "Unknown";
}
#endif /* WITH_VERBOSE_MODE */

/**
 * meta_workspace_get_neighbor:
 * @workspace: a #MetaWorkspace
 * @direction: a #MetaMotionDirection, relative to @workspace
 *
 * Calculate and retrieve the workspace that is next to @workspace,
 * according to @direction and the current workspace layout, as set
 * by meta_screen_override_workspace_layout().
 *
 * Returns: (transfer none): the workspace next to @workspace, or
 *   @workspace itself if the neighbor would be outside the layout
 */
MetaWorkspace*
meta_workspace_get_neighbor (MetaWorkspace      *workspace,
                             MetaMotionDirection direction)
{
  int current_space = meta_workspace_index (workspace);
  int neighbor;

  meta_topic (META_DEBUG_WORKSPACES,
              "Getting neighbor of %d in direction %s",
              current_space, meta_motion_direction_to_string (direction));

  neighbor =
    meta_workspace_manager_get_neighbor_index (workspace->manager, current_space, direction,
                                                clutter_get_text_direction () == CLUTTER_TEXT_DIRECTION_LTR);
  return meta_workspace_manager_get_workspace_by_index (workspace->manager, neighbor);
}

static gboolean
workspace_has_focused_window (MetaWorkspace *workspace)
{
  g_autolist (GObject) windows = meta_workspace_ref_member_snapshot (workspace);

  for (GList *l = windows; l; l = l->next)
    {
      MetaWindow *win = l->data;

      if (meta_window_has_focus (win))
        return TRUE;
    }

  return FALSE;
}

static gboolean
is_focusable (MetaWindow    *window,
              MetaWorkspace *workspace)
{
  return !window->unmanaging &&
         !meta_window_frame_transition (window, META_WINDOW_FRAME_UNMAP_PENDING) &&
         window->type != META_WINDOW_DOCK &&
         meta_window_is_focusable (window) &&
         meta_window_should_be_showing_on_workspace (window, workspace);
}

typedef enum _MetaFocusCandidatePriority
{
  META_FOCUS_CANDIDATE_INVALID,
  META_FOCUS_CANDIDATE_PRIMARY,
  META_FOCUS_CANDIDATE_FALLBACK,
} MetaFocusCandidatePriority;

static MetaFocusCandidatePriority
get_focus_candidate_priority (MetaWindow    *window,
                              MetaWorkspace *workspace,
                              MetaWindow    *not_this_one)
{
  if (window == not_this_one ||
      !is_focusable (window, workspace))
    return META_FOCUS_CANDIDATE_INVALID;

  if (window->type == META_WINDOW_DESKTOP)
    return META_FOCUS_CANDIDATE_FALLBACK;

  return META_FOCUS_CANDIDATE_PRIMARY;
}

static gboolean
find_focusable_ancestor (MetaWindow *window,
                         gpointer    user_data)
{
  MetaWorkspaceFocusableAncestorData *data = user_data;

  if (is_focusable (window, data->workspace) && !window->hidden)
    {
      data->out_window = window;
      return FALSE;
    }

  return TRUE;
}

GList *
meta_workspace_get_default_focus_candidates (MetaWorkspace *workspace)
{
  g_autolist (GObject) mru = meta_workspace_ref_mru_snapshot (workspace);
  GList *fallback_candidates = NULL;
  GList *primary_candidates = NULL;

  for (GList *l = mru; l; l = l->next)
    {
      MetaWindow *window = l->data;
      MetaFocusCandidatePriority priority;

      g_assert (window);

      priority = get_focus_candidate_priority (window, workspace, NULL);
      if (priority == META_FOCUS_CANDIDATE_INVALID)
        continue;

      if (priority == META_FOCUS_CANDIDATE_FALLBACK)
        fallback_candidates = g_list_prepend (fallback_candidates, window);
      else
        primary_candidates = g_list_prepend (primary_candidates, window);
    }

  /* Keep fallback before primary: candidates are built in reverse order */
  return g_list_concat (fallback_candidates, primary_candidates);
}

typedef struct
{
  MetaWorkspace *workspace;
  MetaWindow *excluded;
} Gr8FocusSelection;

G_STATIC_ASSERT (sizeof (GList) == 3 * sizeof (gpointer));
G_STATIC_ASSERT (G_STRUCT_OFFSET (GList, data) == 0);
G_STATIC_ASSERT (G_STRUCT_OFFSET (GList, next) == sizeof (gpointer));
G_STATIC_ASSERT (G_ALIGNOF (GList) == G_ALIGNOF (gpointer));
G_STATIC_ASSERT (META_FOCUS_CANDIDATE_INVALID == 0);
G_STATIC_ASSERT (META_FOCUS_CANDIDATE_PRIMARY == 1);
G_STATIC_ASSERT (META_FOCUS_CANDIDATE_FALLBACK == 2);

__attribute__ ((visibility ("hidden")))
gpointer gr8_choose_focus (const GList *list,
                           int        (*classify) (gpointer, gpointer),
                           gpointer    context);

__attribute__ ((visibility ("hidden")))
gpointer gr8_choose_focus_at_point (const GList *list,
                                    int        (*classify) (gpointer, gpointer,
                                                            MtkRectangle *),
                                    gpointer    context,
                                    int         x,
                                    int         y);

static int
classify_focus_candidate (gpointer window,
                          gpointer data)
{
  Gr8FocusSelection *selection = data;

  g_assert (window);
  return get_focus_candidate_priority (window, selection->workspace,
                                       selection->excluded);
}

static int
classify_focus_candidate_at_point (gpointer      window,
                                   gpointer      data,
                                   MtkRectangle *frame)
{
  int priority = classify_focus_candidate (window, data);

  if (priority != META_FOCUS_CANDIDATE_INVALID)
    meta_window_get_frame_rect (window, frame);

  return priority;
}

MetaWindow *
meta_workspace_get_default_focus_window_at_point (MetaWorkspace *workspace,
                                                  MetaWindow    *not_this_one,
                                                  int            root_x,
                                                  int            root_y)
{
  Gr8FocusSelection selection = { .workspace = workspace, .excluded = not_this_one };
  g_autoptr (GList) sorted = NULL;
  MetaStack *stack;

  g_return_val_if_fail (META_IS_WORKSPACE (workspace), NULL);
  g_return_val_if_fail (!not_this_one || META_IS_WINDOW (not_this_one), NULL);

  stack = workspace->display->stack;

  g_return_val_if_fail (META_IS_STACK (stack), NULL);

  /* Find the topmost, focusable, mapped, window.
   * not_this_one is being unfocused or going away, so exclude it.
   */
  sorted = g_list_reverse (meta_stack_list_windows (stack, workspace));

  return gr8_choose_focus_at_point (sorted, classify_focus_candidate_at_point,
                                    &selection, root_x, root_y);
}

MetaWindow *
meta_workspace_get_default_focus_window (MetaWorkspace *workspace,
                                         MetaWindow    *not_this_one)
{
  Gr8FocusSelection selection = { .workspace = workspace, .excluded = not_this_one };
  g_autolist (GObject) mru = NULL;

  g_return_val_if_fail (META_IS_WORKSPACE (workspace), NULL);
  g_return_val_if_fail (!not_this_one || META_IS_WINDOW (not_this_one), NULL);

  mru = meta_workspace_ref_mru_snapshot (workspace);
  return gr8_choose_focus (mru, classify_focus_candidate, &selection);
}

static MetaWindow *
get_pointer_window (MetaWorkspace *workspace,
                    MetaWindow    *not_this_one)
{
  MetaContext *context = meta_display_get_context (workspace->display);
  MetaBackend *backend = meta_context_get_backend (context);
  MetaCursorTracker *cursor_tracker = meta_backend_get_cursor_tracker (backend);
  graphene_point_t point;

  if (not_this_one)
    meta_topic (META_DEBUG_FOCUS,
                "Focusing mouse window excluding %s", not_this_one->desc);

  meta_cursor_tracker_get_pointer (cursor_tracker, &point, NULL);

  return meta_workspace_get_default_focus_window_at_point (workspace,
                                                           not_this_one,
                                                           (int) point.x,
                                                           (int) point.y);
}

typedef enum
{
  GR8_FOCUS_POINTER,
  GR8_FOCUS_ANCESTOR,
  GR8_FOCUS_MRU,
} Gr8FocusSource;

typedef enum
{
  GR8_FOCUS_DEFER_POINTER,
  GR8_FOCUS_REJECTED,
  GR8_FOCUS_RAISE,
  GR8_FOCUS_QUEUE_AUTORAISE,
  GR8_FOCUS_CLEAR_POINTER,
  GR8_FOCUS_CLEAR_MRU,
} Gr8FocusEffect;

typedef struct
{
  int mode;
  gboolean mouse_mode;
  gboolean raise_on_click;
  gboolean auto_raise;
  gboolean is_autoraise_target;
} Gr8FocusPreferences;

typedef struct
{
  gboolean invalidated;
  gboolean candidate_unavailable;
  gboolean is_async;
  gboolean still_avoided;
} Gr8FocusObservation;

typedef struct
{
  Gr8FocusPreferences (*preferences) (gpointer context);
  int (*select) (gpointer context, Gr8FocusSource source);
  Gr8FocusObservation (*focus) (gpointer context, Gr8FocusSource source);
  void (*effect) (gpointer context, Gr8FocusEffect effect);
} Gr8WorkspaceFocusOps;

typedef struct
{
  MetaWorkspace *workspace;
  MetaWorkspace *active_workspace;
  MetaWindow *excluded;
  MetaWindow *candidate;
  guint32 timestamp;
} Gr8WorkspaceFocus;

G_STATIC_ASSERT (G_DESKTOP_FOCUS_MODE_CLICK == 0);
G_STATIC_ASSERT (G_DESKTOP_FOCUS_MODE_SLOPPY == 1);
G_STATIC_ASSERT (G_DESKTOP_FOCUS_MODE_MOUSE == 2);
G_STATIC_ASSERT (META_CURRENT_TIME == 0);

__attribute__ ((visibility ("hidden")))
void gr8_focus_workspace_default (const Gr8WorkspaceFocusOps *ops,
                                  gpointer                    context,
                                  gboolean                    workspace_has_focus,
                                  guint32                     timestamp);

static Gr8FocusPreferences
workspace_focus_preferences (gpointer data)
{
  Gr8WorkspaceFocus *focus = data;
  MetaDisplay *display = focus->workspace->display;

  return (Gr8FocusPreferences) {
    .mode = meta_prefs_get_focus_mode (),
    .mouse_mode = display->mouse_mode,
    .raise_on_click = meta_prefs_get_raise_on_click (),
    .auto_raise = meta_prefs_get_auto_raise (),
    .is_autoraise_target = meta_display_is_autoraise_target (display, focus->candidate),
  };
}

static int
workspace_focus_select (gpointer       data,
                        Gr8FocusSource source)
{
  Gr8WorkspaceFocus *focus = data;
  MetaWorkspace *workspace = focus->workspace;
  MetaWindow *excluded = focus->excluded;
  MetaWindow *candidate = NULL;

  switch (source)
    {
    case GR8_FOCUS_POINTER:
      candidate = get_pointer_window (workspace, excluded);
      break;
    case GR8_FOCUS_ANCESTOR:
      if (excluded)
        {
          MetaWorkspaceFocusableAncestorData ancestor = { .workspace = workspace };

          meta_topic (META_DEBUG_FOCUS,
                      "Focusing MRU window excluding %s", excluded->desc);
          meta_window_foreach_ancestor (excluded, find_focusable_ancestor, &ancestor);
          candidate = ancestor.out_window;
        }
      else
        {
          meta_topic (META_DEBUG_FOCUS, "Focusing MRU window");
        }
      break;
    case GR8_FOCUS_MRU:
      candidate = meta_workspace_get_default_focus_window (workspace, excluded);
      break;
    }

  g_set_object (&focus->candidate, candidate);

  if (!candidate || candidate->type == META_WINDOW_DOCK)
    return META_FOCUS_CANDIDATE_INVALID;

  return candidate->type == META_WINDOW_DESKTOP
         ? META_FOCUS_CANDIDATE_FALLBACK
         : META_FOCUS_CANDIDATE_PRIMARY;
}

static Gr8FocusObservation
workspace_focus_request (gpointer       data,
                         Gr8FocusSource source)
{
  Gr8WorkspaceFocus *focus = data;
  MetaWindow *window = focus->candidate;
  MetaWorkspaceManager *manager = focus->workspace->manager;
  MetaDisplay *display = focus->workspace->display;
  guint64 generation = meta_display_get_focus_operation (display);
  int closing = display->closing;
  MetaWindow *previous = meta_display_get_focus_window (display);
  gboolean previous_focus_unmanaging = previous && previous->unmanaging;
  gboolean still_avoided;

  switch (source)
    {
    case GR8_FOCUS_POINTER:
      meta_topic (META_DEBUG_FOCUS, "Focusing mouse window %s", window->desc);
      break;
    case GR8_FOCUS_ANCESTOR:
      meta_topic (META_DEBUG_FOCUS, "Focusing %s, ancestor of %s",
                  window->desc, focus->excluded->desc);
      break;
    case GR8_FOCUS_MRU:
      meta_topic (META_DEBUG_FOCUS, "Focusing workspace MRU window %s", window->desc);
      break;
    }

  meta_window_focus (window, focus->timestamp);

  if (display->closing != closing ||
      meta_workspace_manager_get_active_workspace (manager) != focus->active_workspace)
    return (Gr8FocusObservation) { .invalidated = TRUE };

  still_avoided = focus->excluded && meta_display_get_focus_window (display) == focus->excluded;

  /* The candidate may have been destroyed before any backend focus request.
   * Retry selection so the excluded (possibly closing) window loses focus.
   */
  if (window->unmanaging && still_avoided &&
      meta_display_get_focus_operation (display) == generation)
    return (Gr8FocusObservation) { .candidate_unavailable = TRUE };

  if (!meta_window_focus_request_is_current (window, generation,
                                             previous_focus_unmanaging))
    return (Gr8FocusObservation) { .invalidated = TRUE };

  if (source == GR8_FOCUS_POINTER)
    return (Gr8FocusObservation) { 0 };

  return (Gr8FocusObservation) {
    .is_async = meta_window_is_focus_async (window),
    .still_avoided = still_avoided,
  };
}

static void
workspace_focus_effect (gpointer       data,
                        Gr8FocusEffect effect)
{
  Gr8WorkspaceFocus *focus = data;
  MetaDisplay *display = focus->workspace->display;

  switch (effect)
    {
    case GR8_FOCUS_DEFER_POINTER:
      meta_topic (META_DEBUG_FOCUS,
                  "Not focusing mouse window %s because EnterNotify events should handle that",
                  focus->candidate->desc);
      break;
    case GR8_FOCUS_REJECTED:
      meta_topic (META_DEBUG_FOCUS, "Failed to focus window %s while avoiding %s",
                  focus->candidate->desc, focus->excluded->desc);
      break;
    case GR8_FOCUS_RAISE:
      meta_window_raise (focus->candidate);
      break;
    case GR8_FOCUS_QUEUE_AUTORAISE:
      meta_display_queue_autoraise_callback (display, focus->candidate);
      break;
    case GR8_FOCUS_CLEAR_POINTER:
      meta_topic (META_DEBUG_FOCUS,
                  "Setting focus to no_focus_window, since no valid "
                  "window to focus found.");
      meta_display_unset_input_focus (display, focus->timestamp);
      break;
    case GR8_FOCUS_CLEAR_MRU:
      meta_topic (META_DEBUG_FOCUS,
                  "No MRU window to focus found; focusing no_focus_window.");
      meta_display_unset_input_focus (display, focus->timestamp);
      break;
    }
}

void
meta_workspace_focus_default_window (MetaWorkspace *workspace,
                                     MetaWindow    *not_this_one,
                                     guint32        timestamp)
{
  static const Gr8WorkspaceFocusOps ops = {
    .preferences = workspace_focus_preferences,
    .select = workspace_focus_select,
    .focus = workspace_focus_request,
    .effect = workspace_focus_effect,
  };
  g_autoptr (GObject) hold_display = g_object_ref (G_OBJECT (workspace->display));
  Gr8WorkspaceFocus focus = {
    .workspace = g_object_ref (workspace),
    .active_workspace = meta_workspace_manager_get_active_workspace (workspace->manager),
    .excluded = not_this_one ? g_object_ref (not_this_one) : NULL,
    .timestamp = timestamp,
  };

  if (focus.active_workspace)
    g_object_ref (focus.active_workspace);

  if (timestamp == META_CURRENT_TIME)
    {
      meta_topic (META_DEBUG_FOCUS,
                  "META_CURRENT_TIME used to choose focus window; "
                  "focus window may not be correct.");
    }

  gr8_focus_workspace_default (&ops, &focus,
                               workspace_has_focused_window (workspace), timestamp);

  g_clear_object (&focus.candidate);
  g_clear_object (&focus.excluded);
  g_clear_object (&focus.active_workspace);
  g_clear_object (&focus.workspace);
}

/**
 * meta_workspace_get_display:
 * @workspace: a #MetaWorkspace
 *
 * Gets the #MetaDisplay that the workspace is part of.
 *
 * Return value: (transfer none): the #MetaDisplay for the workspace
 */
MetaDisplay *
meta_workspace_get_display (MetaWorkspace *workspace)
{
  return workspace->display;
}
