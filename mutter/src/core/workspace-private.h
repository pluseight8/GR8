/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/**
 * \file workspace.h    Workspaces
 *
 * A workspace is a set of windows which all live on the same
 * screen.  (You may also see the name "desktop" around the place,
 * which is the EWMH's name for the same thing.)  Only one workspace
 * of a screen may be active at once; all windows on all other workspaces
 * are unmapped.
 */

/*
 * Copyright (C) 2001 Havoc Pennington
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

#pragma once

#include "core/window-private.h"
#include "meta/workspace.h"

guint64 meta_workspace_get_switch_generation (MetaWorkspaceManager *manager);

typedef struct _Gr8WorkAreaCache Gr8WorkAreaCache;
typedef struct _Gr8WorkspaceMembers Gr8WorkspaceMembers;
typedef struct _Gr8WorkAreaSnapshot Gr8WorkAreaSnapshot;

struct _MetaWorkspace
{
  GObject parent_instance;
  MetaDisplay *display;
  MetaWorkspaceManager *manager;

  Gr8WorkspaceMembers *members;

  GList  *list_containing_self;

  Gr8WorkAreaCache *work_area_cache;

  guint showing_desktop : 1;
};

struct _MetaWorkspaceClass
{
  GObjectClass parent_class;
};

MetaWorkspace* meta_workspace_new           (MetaWorkspaceManager *workspace_manager);
void           meta_workspace_remove        (MetaWorkspace *workspace);
void           meta_workspace_populate_sticky (MetaWorkspace *workspace);

typedef enum
{
  GR8_MEMBERSHIP_INSTALL,
  GR8_MEMBERSHIP_UNLINK,
  GR8_MEMBERSHIP_PREPEND,
  GR8_MEMBERSHIP_INVALIDATE,
  GR8_MEMBERSHIP_UPDATE_FOCUS,
  GR8_MEMBERSHIP_REMOVED,
  GR8_MEMBERSHIP_ADDED,
  GR8_MEMBERSHIP_COUNT,
  GR8_MEMBERSHIP_APPEARANCE,
  GR8_MEMBERSHIP_QUEUE,
  GR8_MEMBERSHIP_BACKEND,
  GR8_MEMBERSHIP_STICKY_PROPERTY,
  GR8_MEMBERSHIP_CHANGED,
} Gr8MembershipEffect;

/* The caller owns the list and each reference. */
GList *meta_workspace_ref_member_snapshot (MetaWorkspace *workspace);
GList *meta_workspace_ref_mru_snapshot (MetaWorkspace *workspace);
gboolean meta_workspace_contains_window (MetaWorkspace *workspace,
                                         MetaWindow    *window);
void meta_workspace_mru_promote (MetaWorkspace *workspace,
                                 MetaWindow    *window,
                                 gboolean       on_target);
gboolean meta_workspace_mru_demote (MetaWorkspace *workspace,
                                    MetaWindow    *window);
void meta_workspace_mru_after (MetaWorkspace *workspace,
                               MetaWindow    *window,
                               MetaWindow    *anchor);

void meta_workspace_membership_effect (MetaWorkspace       *workspace,
                                       MetaWindow          *window,
                                       Gr8MembershipEffect  effect);

void           meta_workspace_relocate_windows (MetaWorkspace *workspace,
                                                MetaWorkspace *new_home);

void meta_workspace_get_work_area_for_logical_monitor (MetaWorkspace      *workspace,
                                                       MetaLogicalMonitor *logical_monitor,
                                                       MtkRectangle       *area);

void meta_workspace_invalidate_work_area (MetaWorkspace *workspace);

/* Each snapshot pins immutable values and monitor identities. All copies
 * transfer full ownership of the list and each GLib-allocated element. */
Gr8WorkAreaSnapshot * meta_workspace_ref_work_area_snapshot (MetaWorkspace *workspace);
void gr8_work_area_snapshot_unref (Gr8WorkAreaSnapshot *snapshot);
G_DEFINE_AUTOPTR_CLEANUP_FUNC (Gr8WorkAreaSnapshot, gr8_work_area_snapshot_unref)
gboolean gr8_work_area_snapshot_rect (const Gr8WorkAreaSnapshot *snapshot,
                                     MetaLogicalMonitor        *monitor,
                                     MtkRectangle              *out);
GList * gr8_work_area_snapshot_copy_region (const Gr8WorkAreaSnapshot *snapshot,
                                            MetaLogicalMonitor        *monitor);
GList * gr8_work_area_snapshot_copy_edges (const Gr8WorkAreaSnapshot *snapshot,
                                           gboolean                   monitor);
GSList * gr8_work_area_snapshot_copy_struts (const Gr8WorkAreaSnapshot *snapshot);

void meta_workspace_focus_default_window (MetaWorkspace *workspace,
                                          MetaWindow    *not_this_one,
                                          guint32        timestamp);
MetaWindow * meta_workspace_get_default_focus_window (MetaWorkspace *workspace,
                                                      MetaWindow    *not_this_one);
MetaWindow * meta_workspace_get_default_focus_window_at_point (MetaWorkspace *workspace,
                                                               MetaWindow    *not_this_one,
                                                               int            root_x,
                                                               int            root_y);
GList * meta_workspace_get_default_focus_candidates (MetaWorkspace *workspace);

void meta_workspace_index_changed (MetaWorkspace *workspace);

META_EXPORT_TEST
GSList * meta_workspace_get_builtin_struts (MetaWorkspace *workspace);
