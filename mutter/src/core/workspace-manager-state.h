/* SPDX-License-Identifier: GPL-2.0-or-later */

#pragma once

#include <glib.h>

/* Rust initializes and drops the opaque state in this aligned storage. */
typedef struct
{
  guint64 storage[5];
} Gr8WorkspaceManagerState;

typedef struct
{
  int rows;
  int columns;
  guint corner;
  gboolean vertical;
} Gr8WorkspaceLayoutParameters;

typedef struct
{
  guint64 activation;
  guint64 lifecycle;
  guint64 work_area;
} Gr8WorkspaceGenerations;

#pragma GCC visibility push(hidden)
void gr8_workspace_manager_state_init (Gr8WorkspaceManagerState *state);
void gr8_workspace_manager_state_finalize (Gr8WorkspaceManagerState *state);
Gr8WorkspaceLayoutParameters gr8_workspace_manager_get_layout (const Gr8WorkspaceManagerState *state);
gboolean gr8_workspace_manager_update_layout (const Gr8WorkspaceManagerState *state,
                                              Gr8WorkspaceLayoutParameters    update);
gboolean gr8_workspace_manager_layout_overridden (const Gr8WorkspaceManagerState *state);
void gr8_workspace_manager_set_layout_overridden (const Gr8WorkspaceManagerState *state,
                                                  gboolean                        overridden);
Gr8WorkspaceGenerations gr8_workspace_manager_get_generations (const Gr8WorkspaceManagerState *state);
guint64 gr8_workspace_manager_advance_activation (const Gr8WorkspaceManagerState *state);
guint64 gr8_workspace_manager_advance_lifecycle (const Gr8WorkspaceManagerState *state);
void gr8_workspace_manager_invalidate_work_area (const Gr8WorkspaceManagerState *state);
#pragma GCC visibility pop
