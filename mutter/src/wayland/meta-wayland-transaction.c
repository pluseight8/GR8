/*
 * Wayland Transaction Support
 *
 * Copyright (C) 2021 Red Hat, Inc.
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

#include "wayland/meta-wayland-transaction.h"

#include <glib-unix.h>

#include "wayland/meta-wayland.h"
#include "wayland/meta-wayland-buffer.h"
#include "wayland/meta-wayland-dma-buf.h"
#include "wayland/meta-wayland-linux-drm-syncobj.h"

typedef struct _Gr8TransactionCandidates Gr8TransactionCandidates;

#pragma GCC visibility push(hidden)
gboolean gr8_surface_transactions_append (Gr8SurfaceTransactions **slot,
                                           MetaWaylandTransaction  *transaction);
MetaWaylandTransaction * gr8_surface_transactions_front (const Gr8SurfaceTransactions *owner);
MetaWaylandTransaction * gr8_surface_transactions_advance (Gr8SurfaceTransactions *owner,
                                                            MetaWaylandTransaction *expected);
void gr8_surface_transactions_withdraw (Gr8SurfaceTransactions *owner,
                                        MetaWaylandTransaction *transaction);
void gr8_committed_transactions_add (Gr8CommittedTransactions *owner,
                                     MetaWaylandTransaction   *transaction);
gboolean gr8_committed_transactions_remove (Gr8CommittedTransactions *owner,
                                            MetaWaylandTransaction   *transaction);
void gr8_committed_transactions_drain (Gr8CommittedTransactions *owner,
                                       void (* retire) (MetaWaylandTransaction *));
gboolean gr8_committed_transactions_can_dispatch (const Gr8CommittedTransactions *owner);
void gr8_committed_transactions_dispatch (Gr8CommittedTransactions *owner,
                                           MetaWaylandTransaction *transaction,
                                           gboolean (* blocked) (MetaWaylandTransaction *),
                                           void (* apply) (MetaWaylandTransaction *, Gr8TransactionCandidates *));
void gr8_committed_transactions_add_successor (Gr8TransactionCandidates *candidates,
                                                MetaWaylandTransaction *transaction);
typedef struct
{
  MetaWaylandSurface *(*parent) (MetaWaylandSurface *);
  MetaWaylandSurface *(*toplevel) (MetaWaylandSurface *);
} Gr8TransactionSurfaceTree;

void gr8_wayland_transaction_apply (MetaWaylandTransaction   *transaction,
                                      Gr8TransactionCandidates *candidates,
                                      MetaWaylandSurface      **surfaces,
                                      unsigned int              count,
                                      const Gr8TransactionSurfaceTree *tree,
                                      void (* prepare) (MetaWaylandTransaction *, MetaWaylandSurface *),
                                      gboolean (* apply) (MetaWaylandTransaction *, Gr8TransactionCandidates *, MetaWaylandSurface *),
                                      void (* synchronize) (MetaWaylandSurface *));
MetaWaylandTransactionEntry * gr8_transaction_entry_new (void);
void gr8_transaction_entry_free (MetaWaylandTransactionEntry *entry,
                                  void (* release_buffer) (MetaWaylandSurfaceState *));
MetaWaylandSurfaceState * gr8_transaction_entry_get_state (const MetaWaylandTransactionEntry *entry);
MetaWaylandSurfaceState * gr8_transaction_entry_ensure_state (MetaWaylandTransactionEntry *entry,
                                                               MetaWaylandSurfaceState * (* create) (void));
void gr8_transaction_entry_set_position (MetaWaylandTransactionEntry *entry,
                                          int x,
                                          int y);
void gr8_transaction_entry_apply_position (const MetaWaylandTransactionEntry *entry,
                                            int *x,
                                            int *y);
void gr8_transaction_entry_merge (MetaWaylandTransactionEntry *from,
                                   MetaWaylandTransactionEntry *to,
                                   void (* merge) (MetaWaylandSurfaceState *, MetaWaylandSurfaceState *));
void gr8_transaction_entry_merge_pending (MetaWaylandTransactionEntry *entry,
                                           MetaWaylandSurfaceState **pending,
                                           MetaWaylandSurfaceState * (* create) (void),
                                           void (* merge) (MetaWaylandSurfaceState *, MetaWaylandSurfaceState *),
                                           void (* reset) (MetaWaylandSurfaceState *));
#pragma GCC visibility pop

static void free_transaction (MetaWaylandTransaction *transaction,
                              gboolean                withdraw_surface_links);

typedef struct _Gr8TransactionEntries Gr8TransactionEntries;

#pragma GCC visibility push(hidden)
Gr8TransactionEntries *gr8_transaction_entries_new (void (*retire) (MetaWaylandTransactionEntry *));
MetaWaylandTransactionEntry *gr8_transaction_entries_lookup (Gr8TransactionEntries *entries,
                                                              MetaWaylandSurface    *surface);
MetaWaylandTransactionEntry *gr8_transaction_entries_ensure (Gr8TransactionEntries *entries,
                                                              MetaWaylandSurface    *surface,
                                                              MetaWaylandTransactionEntry *(*create) (void));
MetaWaylandSurface **gr8_transaction_entries_keys (Gr8TransactionEntries *entries,
                                                    unsigned int          *length);
void gr8_transaction_entries_iter (Gr8TransactionEntries *entries,
                                    GHashTableIter        *iter);
void gr8_transaction_entries_merge (Gr8TransactionEntries *from,
                                     Gr8TransactionEntries *to,
                                     void (*merge) (MetaWaylandTransactionEntry *, MetaWaylandTransactionEntry *),
                                     void (*retire) (MetaWaylandTransactionEntry *));
void gr8_transaction_entries_free (Gr8TransactionEntries *entries);
#pragma GCC visibility pop

typedef struct _Gr8BufferSources Gr8BufferSources;

typedef struct
{
  MetaWaylandSyncobjTimeline *timeline;
  uint64_t point;
} Gr8AcquireFence;

typedef struct
{
  GSource * (* explicit) (MetaWaylandBuffer *,
                          MetaWaylandSyncobjTimeline *,
                          uint64_t,
                          MetaWaylandDmaBufSourceDispatch,
                          gpointer);
  GSource * (* implicit) (MetaWaylandBuffer *,
                          MetaWaylandDmaBufSourceDispatch,
                          gpointer);
  MetaWaylandDmaBufSourceDispatch dispatch;
} Gr8BufferSourceOps;

G_GNUC_INTERNAL
gboolean gr8_transaction_buffer_sources_contains (const Gr8BufferSources *sources,
                                                  MetaWaylandBuffer     *buffer);
G_GNUC_INTERNAL
gboolean gr8_transaction_buffer_sources_admit (Gr8BufferSources        **sources,
                                               MetaWaylandBuffer        *buffer,
                                               const Gr8AcquireFence    *acquire,
                                               MetaWaylandTransaction   *transaction,
                                               const Gr8BufferSourceOps *ops);
G_GNUC_INTERNAL
void gr8_transaction_buffer_sources_dispatch (Gr8BufferSources        *sources,
                                               MetaWaylandBuffer        *buffer,
                                               MetaWaylandTransaction   *transaction,
                                               void (* reconsider) (MetaWaylandTransaction *));
G_GNUC_INTERNAL
gboolean gr8_transaction_buffer_sources_pending (const Gr8BufferSources *sources);
G_GNUC_INTERNAL
void gr8_transaction_buffer_sources_free (Gr8BufferSources *sources);

struct _MetaWaylandTransaction
{
  MetaWaylandCompositor *compositor;
  Gr8CommittedTransactions *committed_owner;

  /*
   * Keys:   All surfaces referenced in the transaction
   * Values: Pointer to MetaWaylandTransactionEntry for the surface
   */
  Gr8TransactionEntries *entries;

  /* Sources for buffers which are not ready yet */
  Gr8BufferSources *buf_sources;
};

static MetaWaylandTransactionEntry *
meta_wayland_transaction_get_entry (MetaWaylandTransaction *transaction,
                                    MetaWaylandSurface     *surface)
{
  return gr8_transaction_entries_lookup (transaction->entries, surface);
}

static void
meta_wayland_transaction_sync_child_states (MetaWaylandSurface *surface)
{
  MetaWaylandSurface *subsurface_surface;
  MetaWaylandSubsurface *subsurface;
  MetaWaylandActorSurface *actor_surface;

  META_WAYLAND_SURFACE_FOREACH_SUBSURFACE (&surface->applied_state, subsurface_surface)
    {
      subsurface = META_WAYLAND_SUBSURFACE (subsurface_surface->role);
      actor_surface = META_WAYLAND_ACTOR_SURFACE (subsurface);
      meta_wayland_actor_surface_sync_actor_state (actor_surface);
    }

  if (!surface->applied_state.parent &&
      surface->role && META_IS_WAYLAND_SUBSURFACE (surface->role))
    {
      /* Unmapped sub-surface */
      subsurface = META_WAYLAND_SUBSURFACE (surface->role);
      actor_surface = META_WAYLAND_ACTOR_SURFACE (subsurface);
      meta_wayland_actor_surface_sync_actor_state (actor_surface);
    }
}

static void
meta_wayland_transaction_apply_subsurface_position (MetaWaylandSurface          *surface,
                                                    MetaWaylandTransactionEntry *entry)
{
  gr8_transaction_entry_apply_position (entry, &surface->sub.x, &surface->sub.y);
}

static MetaWaylandSurface *
transaction_surface_parent (MetaWaylandSurface *surface)
{
  return surface->applied_state.parent;
}

static void
prepare_transaction_surface (MetaWaylandTransaction *transaction,
                             MetaWaylandSurface     *surface)
{
  MetaWaylandTransactionEntry *entry =
    meta_wayland_transaction_get_entry (transaction, surface);
  MetaWaylandSurfaceState *state = gr8_transaction_entry_get_state (entry);

  meta_wayland_transaction_apply_subsurface_position (surface, entry);
  if (state)
    meta_wayland_surface_apply_placement_ops (surface, state);
}

static gboolean
apply_transaction_surface (MetaWaylandTransaction   *transaction,
                           Gr8TransactionCandidates *candidates,
                           MetaWaylandSurface       *surface)
{
  MetaWaylandTransactionEntry *entry =
    meta_wayland_transaction_get_entry (transaction, surface);
  MetaWaylandSurfaceState *state = gr8_transaction_entry_get_state (entry);
  MetaWaylandTransaction *next_transaction;

  if (state)
    meta_wayland_surface_apply_state (surface, state);

  next_transaction =
    gr8_surface_transactions_advance (surface->transaction_queue, transaction);
  if (next_transaction)
    gr8_committed_transactions_add_successor (candidates, next_transaction);

  return state != NULL;
}

static void
meta_wayland_transaction_apply (MetaWaylandTransaction   *transaction,
                                Gr8TransactionCandidates *candidates)
{
  const Gr8TransactionSurfaceTree tree = {
    .parent = transaction_surface_parent,
    .toplevel = meta_wayland_surface_get_toplevel,
  };
  g_autofree MetaWaylandSurface **surfaces = NULL;
  unsigned int num_surfaces;

  surfaces = gr8_transaction_entries_keys (transaction->entries, &num_surfaces);
  if (num_surfaces > 0)
    gr8_wayland_transaction_apply (transaction, candidates, surfaces,
                                    num_surfaces, &tree, prepare_transaction_surface,
                                    apply_transaction_surface,
                                    meta_wayland_transaction_sync_child_states);

  free_transaction (transaction, FALSE);
}

typedef struct
{
  Gr8SurfaceTransactions *(*queue) (MetaWaylandSurface *);
  MetaSurfaceActor *(*actor) (MetaWaylandSurface *);
  gboolean (*obscured) (MetaSurfaceActor *);
  gboolean (*mapped) (MetaSurfaceActor *);
  gboolean (*waits_for_fifo) (MetaWaylandSurfaceState *);
  gboolean (*has_fifo_barrier) (MetaWaylandSurface *);
} Gr8TransactionReadinessQueries;

G_GNUC_INTERNAL
gboolean gr8_transaction_has_dependencies (MetaWaylandTransaction               *transaction,
                                            Gr8TransactionEntries                *entries,
                                            const Gr8BufferSources               *sources,
                                            gboolean                              timed,
                                            const Gr8TransactionReadinessQueries *queries);

static Gr8SurfaceTransactions *
transaction_surface_queue (MetaWaylandSurface *surface)
{
  return surface->transaction_queue;
}

static gboolean
transaction_actor_is_mapped (MetaSurfaceActor *actor)
{
  return clutter_actor_is_mapped (CLUTTER_ACTOR (actor));
}

static gboolean
transaction_state_waits_for_fifo (MetaWaylandSurfaceState *state)
{
  return (gr8_pending_schedule_fifo (&state->schedule) & GR8_PENDING_FIFO_WAIT) != 0;
}

static gboolean
transaction_surface_has_fifo_barrier (MetaWaylandSurface *surface)
{
  return surface->fifo_barrier;
}

static gboolean
has_dependencies (MetaWaylandTransaction *transaction)
{
  static const Gr8TransactionReadinessQueries queries = {
    .queue = transaction_surface_queue,
    .actor = meta_wayland_surface_get_actor,
    .obscured = meta_surface_actor_is_effectively_obscured,
    .mapped = transaction_actor_is_mapped,
    .waits_for_fifo = transaction_state_waits_for_fifo,
    .has_fifo_barrier = transaction_surface_has_fifo_barrier,
  };
  gboolean timed =
    meta_wayland_compositor_has_timed_transaction (transaction->compositor,
                                                   transaction);

  return gr8_transaction_has_dependencies (transaction, transaction->entries,
                                           transaction->buf_sources, timed, &queries);
}

static void
meta_wayland_transaction_maybe_apply (MetaWaylandTransaction *transaction)
{
  g_autoptr (MetaWaylandCompositor) held_compositor = NULL;
  Gr8CommittedTransactions *owner = transaction->committed_owner;

  if (!owner || !gr8_committed_transactions_can_dispatch (owner))
    return;

  held_compositor = g_object_ref (transaction->compositor);
  gr8_committed_transactions_dispatch (owner, transaction, has_dependencies,
                                        meta_wayland_transaction_apply);
}

void
meta_wayland_transaction_unblock_timed (MetaWaylandTransaction *transaction)
{
  meta_wayland_transaction_maybe_apply (transaction);
}

void
meta_wayland_transaction_consider_surface (MetaWaylandSurface *surface)
{
  MetaWaylandTransaction *transaction;

  transaction = gr8_surface_transactions_front (surface->transaction_queue);
  if (transaction)
    meta_wayland_transaction_maybe_apply (transaction);
}

void
meta_wayland_transaction_unblock_surface (MetaWaylandSurface *surface)
{
  if (!surface->fifo_barrier)
    {
      g_warning ("Attempting to unblock a surface with no fifo_barrier");
      return;
    }

  surface->fifo_barrier = FALSE;

  meta_wayland_transaction_consider_surface (surface);
}

static void
meta_wayland_transaction_dma_buf_dispatch (MetaWaylandBuffer *buffer,
                                           gpointer           user_data)
{
  MetaWaylandTransaction *transaction = user_data;

  gr8_transaction_buffer_sources_dispatch (transaction->buf_sources, buffer,
                                           transaction,
                                           meta_wayland_transaction_maybe_apply);
}

static gboolean
meta_wayland_transaction_admit_buffer_source (MetaWaylandTransaction *transaction,
                                              MetaWaylandBuffer      *buffer,
                                              MetaWaylandSyncPoint   *acquire)
{
  static const Gr8BufferSourceOps ops = {
    .explicit = meta_wayland_drm_syncobj_create_source,
    .implicit = meta_wayland_dma_buf_create_source,
    .dispatch = meta_wayland_transaction_dma_buf_dispatch,
  };
  Gr8AcquireFence fence;

  if (acquire)
    fence = (Gr8AcquireFence) { acquire->timeline, acquire->sync_point };

  return gr8_transaction_buffer_sources_admit (&transaction->buf_sources,
                                               buffer, acquire ? &fence : NULL,
                                               transaction, &ops);
}

static void
ensure_placement_surfaces (gpointer                                 context,
                           const MetaWaylandSubsurfacePlacementOp *op)
{
  MetaWaylandTransaction *transaction = context;

  meta_wayland_transaction_ensure_entry (transaction, op->surface);

  if (op->sibling)
    meta_wayland_transaction_ensure_entry (transaction, op->sibling);
}

static void
meta_wayland_transaction_add_placement_surfaces (MetaWaylandTransaction  *transaction,
                                                 MetaWaylandSurfaceState *state)
{
  gr8_pending_subsurface_placements_visit (&state->subsurface_placement_ops,
                                          transaction, ensure_placement_surfaces);
}

typedef struct
{
  MetaWaylandSurfaceState *placement_state;
  int64_t target_time_us;
  gboolean buffer_source_pending;
} Gr8TransactionCommitEntry;

typedef struct
{
  Gr8TransactionCommitEntry (*inspect) (MetaWaylandTransaction *, MetaWaylandSurface *);
  void (*add_placement_surfaces) (MetaWaylandTransaction *, MetaWaylandSurfaceState *);
  gint64 (*now) (void);
  ClutterFrameClock *(*frame_clock) (MetaWaylandSurface *);
  void (*publish) (MetaWaylandTransaction *);
  gboolean (*link) (MetaWaylandTransaction *, MetaWaylandSurface *);
  void (*add_timed) (MetaWaylandTransaction *, int64_t);
  void (*schedule_frame_clock) (ClutterFrameClock *, int64_t);
  void (*maybe_apply) (MetaWaylandTransaction *);
} Gr8TransactionCommitOps;

G_GNUC_INTERNAL
void gr8_wayland_transaction_commit (MetaWaylandTransaction     *transaction,
                                      Gr8TransactionEntries      *entries,
                                      const Gr8TransactionCommitOps *ops);

static Gr8TransactionCommitEntry
inspect_commit_entry (MetaWaylandTransaction *transaction,
                      MetaWaylandSurface     *surface)
{
  MetaWaylandTransactionEntry *entry =
    meta_wayland_transaction_get_entry (transaction, surface);
  MetaWaylandSurfaceState *state = gr8_transaction_entry_get_state (entry);
  Gr8TransactionCommitEntry result = { 0 };
  MetaWaylandBuffer *buffer;
  MetaWaylandSyncPoint *acquire_point;

  if (!state)
    return result;

  buffer = gr8_pending_attachment_buffer (&state->attachment);
  acquire_point = gr8_pending_sync_points_snapshot (&state->sync_points).acquire;
  result.buffer_source_pending =
    meta_wayland_transaction_admit_buffer_source (transaction, buffer, acquire_point);

  if (gr8_pending_subsurface_placements_has_pending (&state->subsurface_placement_ops))
    result.placement_state = state;
  gr8_pending_schedule_target (&state->schedule, &result.target_time_us);
  return result;
}

static ClutterFrameClock *
get_commit_frame_clock (MetaWaylandSurface *surface)
{
  MetaSurfaceActor *actor = meta_wayland_surface_get_actor (surface);

  return actor ? clutter_actor_pick_frame_clock (CLUTTER_ACTOR (actor), NULL) : NULL;
}

static void
publish_committed_transaction (MetaWaylandTransaction *transaction)
{
  transaction->committed_owner =
    meta_wayland_compositor_get_committed_transactions (transaction->compositor);
  gr8_committed_transactions_add (transaction->committed_owner, transaction);
}

static gboolean
link_committed_transaction (MetaWaylandTransaction *transaction,
                            MetaWaylandSurface     *surface)
{
  return gr8_surface_transactions_append (&surface->transaction_queue, transaction);
}

static void
add_timed_commit (MetaWaylandTransaction *transaction,
                  int64_t                 target_time_us)
{
  meta_wayland_compositor_add_timed_transaction (transaction->compositor,
                                                 transaction, target_time_us);
}

void
meta_wayland_transaction_commit (MetaWaylandTransaction *transaction)
{
  static const Gr8TransactionCommitOps ops = {
    .inspect = inspect_commit_entry,
    .add_placement_surfaces = meta_wayland_transaction_add_placement_surfaces,
    .now = g_get_monotonic_time,
    .frame_clock = get_commit_frame_clock,
    .publish = publish_committed_transaction,
    .link = link_committed_transaction,
    .add_timed = add_timed_commit,
    .schedule_frame_clock = clutter_frame_clock_add_future_time,
    .maybe_apply = meta_wayland_transaction_maybe_apply,
  };

  gr8_wayland_transaction_commit (transaction, transaction->entries, &ops);
}

MetaWaylandTransactionEntry *
meta_wayland_transaction_ensure_entry (MetaWaylandTransaction *transaction,
                                       MetaWaylandSurface     *surface)
{
  g_return_val_if_fail (surface, NULL);
  return gr8_transaction_entries_ensure (transaction->entries, surface,
                                          gr8_transaction_entry_new);
}

static void
release_entry_buffer (MetaWaylandSurfaceState *state)
{
  MetaWaylandBuffer *buffer = gr8_pending_attachment_buffer (&state->attachment);

  if (buffer)
    meta_wayland_buffer_dec_use_count (buffer);
}

static void
meta_wayland_transaction_entry_free (MetaWaylandTransactionEntry *entry)
{
  gr8_transaction_entry_free (entry, release_entry_buffer);
}

void
meta_wayland_transaction_add_placement_op (MetaWaylandTransaction           *transaction,
                                           MetaWaylandSurface               *surface,
                                           MetaWaylandSubsurfacePlacementOp *op)
{
  MetaWaylandTransactionEntry *entry;
  MetaWaylandSurfaceState *state;

  entry = meta_wayland_transaction_ensure_entry (transaction, surface);

  state = gr8_transaction_entry_ensure_state (entry, meta_wayland_surface_state_new);
  gr8_pending_subsurface_placements_push (&state->subsurface_placement_ops, *op);
}

void
meta_wayland_transaction_add_subsurface_position (MetaWaylandTransaction *transaction,
                                                  MetaWaylandSurface     *surface,
                                                  int                     x,
                                                  int                     y)
{
  MetaWaylandTransactionEntry *entry;

  entry = meta_wayland_transaction_ensure_entry (transaction, surface);
  gr8_transaction_entry_set_position (entry, x, y);
}

void
meta_wayland_transaction_add_xdg_popup_reposition (MetaWaylandTransaction *transaction,
                                                   MetaWaylandSurface     *surface,
                                                   void                   *xdg_positioner,
                                                   uint32_t               token)
{
  MetaWaylandTransactionEntry *entry;
  MetaWaylandSurfaceState *state;

  entry = meta_wayland_transaction_ensure_entry (transaction, surface);

  state = gr8_transaction_entry_ensure_state (entry, meta_wayland_surface_state_new);
  gr8_pending_popup_reposition_store (&state->popup_reposition,
                                      xdg_positioner, token);
}

static void
meta_wayland_transaction_entry_merge_into (MetaWaylandTransactionEntry *from,
                                           MetaWaylandTransactionEntry *to)
{
  gr8_transaction_entry_merge (from, to, meta_wayland_surface_state_merge_into);
}

void
meta_wayland_transaction_merge_into (MetaWaylandTransaction *from,
                                     MetaWaylandTransaction *to)
{
  gr8_transaction_entries_merge (from->entries, to->entries,
                                  meta_wayland_transaction_entry_merge_into,
                                  meta_wayland_transaction_entry_free);
  meta_wayland_transaction_free (from);
}

void
meta_wayland_transaction_merge_pending_state (MetaWaylandTransaction *transaction,
                                              MetaWaylandSurface     *surface)
{
  MetaWaylandTransactionEntry *entry;

  entry = meta_wayland_transaction_ensure_entry (transaction, surface);
  gr8_transaction_entry_merge_pending (entry, &surface->pending_state,
                                         meta_wayland_surface_state_new,
                                         meta_wayland_surface_state_merge_into,
                                         meta_wayland_surface_state_reset);
}

MetaWaylandTransaction *
meta_wayland_transaction_new (MetaWaylandCompositor *compositor)
{
  MetaWaylandTransaction *transaction;

  transaction = g_new0 (MetaWaylandTransaction, 1);

  transaction->compositor = compositor;
  transaction->entries = gr8_transaction_entries_new (meta_wayland_transaction_entry_free);

  return transaction;
}

static void
free_transaction_storage (MetaWaylandTransaction *transaction)
{
  g_clear_pointer (&transaction->buf_sources, gr8_transaction_buffer_sources_free);
  g_clear_pointer (&transaction->entries, gr8_transaction_entries_free);
  g_free (transaction);
}

static void
free_detached_committed_transaction (MetaWaylandTransaction *transaction,
                                     gboolean                withdraw_surface_links)
{
  transaction->committed_owner = NULL;
  if (withdraw_surface_links)
    {
      GHashTableIter iter;
      MetaWaylandSurface *surface;

      gr8_transaction_entries_iter (transaction->entries, &iter);
      while (g_hash_table_iter_next (&iter, (gpointer *) &surface, NULL))
        gr8_surface_transactions_withdraw (surface->transaction_queue, transaction);
    }

  meta_wayland_compositor_remove_timed_transaction (transaction->compositor,
                                                    transaction);
  free_transaction_storage (transaction);
}

static void
free_transaction (MetaWaylandTransaction *transaction,
                  gboolean                withdraw_surface_links)
{
  if (transaction->committed_owner)
    {
      gr8_committed_transactions_remove (transaction->committed_owner,
                                          transaction);
      free_detached_committed_transaction (transaction, withdraw_surface_links);
    }
  else
    {
      free_transaction_storage (transaction);
    }
}

void
meta_wayland_transaction_free (MetaWaylandTransaction *transaction)
{
  free_transaction (transaction, TRUE);
}

static void
retire_drained_transaction (MetaWaylandTransaction *transaction)
{
  free_detached_committed_transaction (transaction, TRUE);
}

void
meta_wayland_transaction_finalize (MetaWaylandCompositor *compositor)
{
  gr8_committed_transactions_drain (
    meta_wayland_compositor_get_committed_transactions (compositor),
    retire_drained_transaction);
}
