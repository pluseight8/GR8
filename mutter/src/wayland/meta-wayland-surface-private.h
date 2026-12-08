/*
 * Copyright (C) 2013 Red Hat, Inc.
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

#include <glib.h>
#include <wayland-server.h>
#include <xkbcommon/xkbcommon.h>

#include "backends/meta-monitor-manager-private.h"
#include "clutter/clutter.h"
#include "commit-timing-v1-server-protocol.h"
#include "compositor/meta-shaped-texture-private.h"
#include "compositor/meta-surface-actor.h"
#include "meta/meta-cursor-tracker.h"
#include "meta/meta-wayland-surface.h"
#include "wayland/meta-wayland-frame-callbacks-private.h"
#include "wayland/meta-wayland-pointer-constraints.h"
#include "wayland/meta-wayland-types.h"
#include "wayland/meta-wayland-linux-drm-syncobj.h"

typedef struct _Gr8SurfaceTransactions Gr8SurfaceTransactions;

#define META_TYPE_WAYLAND_SURFACE_ROLE (meta_wayland_surface_role_get_type ())
G_DECLARE_DERIVABLE_TYPE (MetaWaylandSurfaceRole, meta_wayland_surface_role,
                          META, WAYLAND_SURFACE_ROLE, GObject);

#define META_TYPE_WAYLAND_SURFACE_STATE (meta_wayland_surface_state_get_type ())
G_DECLARE_FINAL_TYPE (MetaWaylandSurfaceState,
                      meta_wayland_surface_state,
                      META, WAYLAND_SURFACE_STATE,
                      GObject)

struct _MetaWaylandSurfaceRoleClass
{
  GObjectClass parent_class;

  void (*assigned) (MetaWaylandSurfaceRole *surface_role);
  void (*commit_state) (MetaWaylandSurfaceRole  *surface_role,
                        MetaWaylandTransaction  *transaction,
                        MetaWaylandSurfaceState *pending);
  void (*pre_apply_state) (MetaWaylandSurfaceRole  *surface_role,
                           MetaWaylandSurfaceState *pending);
  void (*apply_state) (MetaWaylandSurfaceRole  *surface_role,
                       MetaWaylandSurfaceState *pending);
  void (*post_apply_state) (MetaWaylandSurfaceRole  *surface_role,
                            MetaWaylandSurfaceState *pending);
  gboolean (*is_on_logical_monitor) (MetaWaylandSurfaceRole *surface_role,
                                     MetaLogicalMonitor     *logical_monitor);
  MetaWaylandSurface * (*get_toplevel) (MetaWaylandSurfaceRole *surface_role);
  gboolean (*is_synchronized) (MetaWaylandSurfaceRole *surface_role);
  void (*notify_subsurface_state_changed) (MetaWaylandSurfaceRole *surface_role);
  void (*get_relative_coordinates) (MetaWaylandSurfaceRole *surface_role,
                                    float                   abs_x,
                                    float                   abs_y,
                                    float                  *out_sx,
                                    float                  *out_sy);
  MetaWindow * (*get_window) (MetaWaylandSurfaceRole *surface_role);
  MetaLogicalMonitor * (*get_preferred_scale_monitor) (MetaWaylandSurfaceRole *surface_role);
};

/* Rust pending popup reposition boundary. */
typedef struct
{
  uintptr_t storage[2];
} Gr8PendingPopupReposition;

#pragma GCC visibility push(hidden)
void gr8_pending_popup_reposition_init (Gr8PendingPopupReposition *state);
void gr8_pending_popup_reposition_clear (Gr8PendingPopupReposition *state);
void gr8_pending_popup_reposition_store (Gr8PendingPopupReposition *state,
                                         gpointer                   positioner,
                                         uint32_t                   token);
void gr8_pending_popup_reposition_merge (Gr8PendingPopupReposition *from,
                                         Gr8PendingPopupReposition *to);
gboolean gr8_pending_popup_reposition_get (const Gr8PendingPopupReposition *state,
                                           MetaWaylandXdgPositioner      **positioner,
                                           uint32_t                      *token);
#pragma GCC visibility pop

/* Rust pending xdg_toplevel size hints boundary. */
typedef struct
{
  int width;
  int height;
} Gr8XdgClientSize;

typedef struct
{
  int storage[6];
} Gr8PendingSizeHints;

typedef struct
{
  Gr8XdgClientSize minimum;
  Gr8XdgClientSize maximum;
  unsigned int present;
} Gr8PendingSizeHintsSnapshot;

#pragma GCC visibility push(hidden)
void gr8_pending_size_hints_reset (Gr8PendingSizeHints *state);
void gr8_pending_size_hints_set (Gr8PendingSizeHints *state,
                                 unsigned int         bound,
                                 Gr8XdgClientSize     size);
void gr8_pending_size_hints_merge (const Gr8PendingSizeHints *from,
                                   Gr8PendingSizeHints       *to);
Gr8PendingSizeHintsSnapshot gr8_pending_size_hints_snapshot (const Gr8PendingSizeHints *state);
#pragma GCC visibility pop

typedef struct
{
  uint32_t storage[2];
} Gr8PendingConfigureAck;

#pragma GCC visibility push(hidden)
void gr8_pending_configure_ack_reset (Gr8PendingConfigureAck *state);
void gr8_pending_configure_ack_store (Gr8PendingConfigureAck *state,
                                       uint32_t                serial);
void gr8_pending_configure_ack_merge (const Gr8PendingConfigureAck *from,
                                       Gr8PendingConfigureAck       *to);
gboolean gr8_pending_configure_ack_get (const Gr8PendingConfigureAck *state,
                                        uint32_t                     *serial);
#pragma GCC visibility pop

/* Rust pending XDG geometry boundary. */
typedef struct
{
  int storage[5];
} Gr8PendingXdgGeometry;

#pragma GCC visibility push(hidden)
void gr8_pending_xdg_geometry_init (Gr8PendingXdgGeometry *state);
void gr8_pending_xdg_geometry_clear (Gr8PendingXdgGeometry *state);
void gr8_pending_xdg_geometry_store (Gr8PendingXdgGeometry *state,
                                     MtkRectangle          rectangle);
void gr8_pending_xdg_geometry_merge (const Gr8PendingXdgGeometry *from,
                                     Gr8PendingXdgGeometry       *to);
gboolean gr8_pending_xdg_geometry_changed (const Gr8PendingXdgGeometry *state);
#pragma GCC visibility pop

/* Rust buffer scale and transform. */
typedef struct
{
  int storage[2];
} Gr8PendingBufferMapping;

typedef struct
{
  int storage[3];
} Gr8SurfaceBufferMapping;

typedef struct
{
  int scale;
  MtkMonitorTransform transform;
} Gr8SurfaceBufferSnapshot;

G_STATIC_ASSERT (MTK_MONITOR_TRANSFORM_NORMAL == 0);
G_STATIC_ASSERT (sizeof (MtkMonitorTransform) == sizeof (int));
G_STATIC_ASSERT (sizeof (Gr8SurfaceBufferSnapshot) == 2 * sizeof (int));
G_STATIC_ASSERT (G_STRUCT_OFFSET (Gr8SurfaceBufferSnapshot, transform) == sizeof (int));

#pragma GCC visibility push(hidden)
void gr8_pending_buffer_mapping_reset (Gr8PendingBufferMapping *pending);
void gr8_pending_buffer_mapping_set_scale (Gr8PendingBufferMapping *pending,
                                           int                      scale);
void gr8_pending_buffer_mapping_set_transform (Gr8PendingBufferMapping *pending,
                                               int                      transform);
void gr8_pending_buffer_mapping_merge (const Gr8PendingBufferMapping *from,
                                       Gr8PendingBufferMapping       *to);
void gr8_surface_buffer_mapping_init (Gr8SurfaceBufferMapping *state);
void gr8_surface_buffer_mapping_commit (Gr8SurfaceBufferMapping       *state,
                                         const Gr8PendingBufferMapping *pending);
int gr8_surface_buffer_mapping_committed_scale (const Gr8SurfaceBufferMapping *state);
void gr8_surface_buffer_mapping_apply_transform (Gr8SurfaceBufferMapping       *state,
                                                 const Gr8PendingBufferMapping *pending);
void gr8_surface_buffer_mapping_apply_client_scale (Gr8SurfaceBufferMapping       *state,
                                                    const Gr8PendingBufferMapping *pending);
void gr8_surface_buffer_mapping_refresh_xwayland_scale (Gr8SurfaceBufferMapping *state,
                                                         int                      scale);
Gr8SurfaceBufferSnapshot gr8_surface_buffer_mapping_snapshot (const Gr8SurfaceBufferMapping *state);
Gr8SurfaceBufferSnapshot meta_wayland_surface_get_buffer_mapping (const MetaWaylandSurface *surface);
#pragma GCC visibility pop

static inline int
meta_wayland_surface_get_buffer_scale (const MetaWaylandSurface *surface)
{
  return meta_wayland_surface_get_buffer_mapping (surface).scale;
}

static inline MtkMonitorTransform
meta_wayland_surface_get_buffer_transform (const MetaWaylandSurface *surface)
{
  return meta_wayland_surface_get_buffer_mapping (surface).transform;
}

/* Rust viewport geometry and its copied native view. */
typedef struct
{
  uint32_t storage[8];
} Gr8PendingViewport;

typedef struct
{
  uint32_t storage[8];
} Gr8AppliedViewport;

typedef struct
{
  gboolean has_src_rect;
  graphene_rect_t src_rect;
  gboolean has_dst_size;
  int dst_width;
  int dst_height;
} Gr8ViewportSnapshot;

G_STATIC_ASSERT (G_STRUCT_OFFSET (Gr8ViewportSnapshot, src_rect) == sizeof (gint));
G_STATIC_ASSERT (G_STRUCT_OFFSET (Gr8ViewportSnapshot, has_dst_size) == 5 * sizeof (gint));
G_STATIC_ASSERT (sizeof (Gr8ViewportSnapshot) == 8 * sizeof (gint));

#pragma GCC visibility push(hidden)
void gr8_pending_viewport_init (Gr8PendingViewport *state);
void gr8_pending_viewport_reset (Gr8PendingViewport *state);
void gr8_pending_viewport_unset (Gr8PendingViewport *state);
void gr8_pending_viewport_merge (const Gr8PendingViewport *from,
                                 Gr8PendingViewport       *to);
gboolean gr8_pending_viewport_has_updates (const Gr8PendingViewport *state);
void gr8_applied_viewport_init (Gr8AppliedViewport *state);
Gr8ViewportSnapshot gr8_applied_viewport_snapshot (const Gr8AppliedViewport *state);
gboolean gr8_viewport_normalize_xwayland (Gr8PendingViewport       *pending,
                                          const Gr8AppliedViewport *applied,
                                          int                       scale);
void gr8_viewport_apply (const Gr8PendingViewport *pending,
                          Gr8AppliedViewport       *applied);
Gr8ViewportSnapshot meta_wayland_surface_get_viewport (const MetaWaylandSurface *surface);
#pragma GCC visibility pop

typedef struct
{
  uint64_t storage[2];
} Gr8PendingSchedule;

enum
{
  GR8_PENDING_FIFO_BARRIER = 1,
  GR8_PENDING_FIFO_WAIT = 2,
};

enum
{
  GR8_PENDING_TARGET_ACCEPTED,
  GR8_PENDING_TARGET_EXISTS,
  GR8_PENDING_TARGET_INVALID,
};

#pragma GCC visibility push(hidden)
void gr8_pending_schedule_init (Gr8PendingSchedule *schedule);
void gr8_pending_schedule_reset (Gr8PendingSchedule *schedule);
void gr8_pending_schedule_merge (const Gr8PendingSchedule *from,
                                 Gr8PendingSchedule       *to);
void gr8_pending_schedule_update_fifo (Gr8PendingSchedule *schedule,
                                       unsigned int       set,
                                       unsigned int       clear);
unsigned int gr8_pending_schedule_fifo (const Gr8PendingSchedule *schedule);
gboolean gr8_pending_schedule_arm_barrier (const Gr8PendingSchedule *schedule,
                                           MetaWaylandSurface       *surface,
                                           gboolean (*has_frame_clock) (MetaWaylandSurface *));
int gr8_pending_schedule_set_target (Gr8PendingSchedule *schedule,
                                    uint32_t            seconds_hi,
                                    uint32_t            seconds_lo,
                                    uint32_t            nanoseconds);
gboolean gr8_pending_schedule_target (const Gr8PendingSchedule *schedule,
                                      int64_t                  *timestamp_us);
#pragma GCC visibility pop

typedef struct
{
  gpointer storage[2];
} Gr8PendingSyncPoints;

typedef struct
{
  MetaWaylandSyncPoint *acquire;
  MetaWaylandSyncPoint *release;
} Gr8SyncPointSnapshot;

#pragma GCC visibility push(hidden)
void gr8_pending_sync_points_init (Gr8PendingSyncPoints *owner);
Gr8SyncPointSnapshot gr8_pending_sync_points_snapshot (const Gr8PendingSyncPoints *owner);
MetaWaylandSyncPoint *gr8_pending_sync_points_ensure (Gr8PendingSyncPoints  *owner,
                                                     gboolean               release,
                                                     MetaWaylandSyncPoint *(*create) (void));
void gr8_pending_sync_points_clear (Gr8PendingSyncPoints *owner);
void gr8_pending_sync_points_merge (Gr8PendingSyncPoints *from,
                                    Gr8PendingSyncPoints *to);
#pragma GCC visibility pop

typedef struct
{
  uintptr_t storage[8];
} Gr8PendingSurfaceRegions;

typedef struct
{
  MtkRegion * (*create) (void);
  void (*unref) (MtkRegion *);
  MtkRegion * (*retain) (MtkRegion *);
  MtkRegion * (*copy) (const MtkRegion *);
  void (*merge) (MtkRegion *, const MtkRegion *);
  void (*union_rectangle) (MtkRegion *, const MtkRectangle *);
  gboolean (*is_empty) (const MtkRegion *);
  MtkRegion * (*downscale) (MtkRegion *, int);
} Gr8SurfaceRegionOps;

typedef enum
{
  GR8_SURFACE_REGION_INPUT,
  GR8_SURFACE_REGION_OPAQUE,
  GR8_SURFACE_REGION_BLUR,
} Gr8SurfaceRegionKind;

#pragma GCC visibility push(hidden)
void gr8_pending_surface_regions_init (Gr8PendingSurfaceRegions *state,
                                       const Gr8SurfaceRegionOps *ops);
void gr8_pending_surface_regions_clear (Gr8PendingSurfaceRegions *state);
void gr8_pending_surface_regions_merge (const Gr8PendingSurfaceRegions *from,
                                        Gr8PendingSurfaceRegions       *to);
void gr8_pending_surface_regions_set (Gr8PendingSurfaceRegions *state,
                                      unsigned int              kind,
                                      const MtkRegion          *region);
void gr8_pending_surface_regions_damage (Gr8PendingSurfaceRegions *state,
                                         gboolean                  buffer_coordinates,
                                         int                       x,
                                         int                       y,
                                         int                       width,
                                         int                       height);
gboolean gr8_pending_surface_regions_get_damage (const Gr8PendingSurfaceRegions *state,
                                                 MtkRegion                     **surface_damage,
                                                 MtkRegion                     **buffer_damage);
void gr8_pending_surface_regions_apply (const Gr8PendingSurfaceRegions *state,
                                        MtkRegion                     **opaque,
                                        MtkRegion                     **blur,
                                        MtkRegion                     **input,
                                        MetaWaylandSurface             *surface,
                                        int (*input_scale) (MetaWaylandSurface *));
void meta_wayland_surface_state_set_region_resource (MetaWaylandSurfaceState *state,
                                                     Gr8SurfaceRegionKind     kind,
                                                     struct wl_resource      *resource);
#pragma GCC visibility pop

typedef struct
{
  uintptr_t storage[6];
} Gr8PendingAttachment;

typedef struct
{
  int32_t dx;
  int32_t dy;
} Gr8PendingAttachmentOffset;

#pragma GCC visibility push(hidden)
void gr8_pending_attachment_reset (Gr8PendingAttachment *state);
gboolean gr8_pending_attachment_attached (const Gr8PendingAttachment *state);
MetaWaylandBuffer * gr8_pending_attachment_buffer (const Gr8PendingAttachment *state);
Gr8PendingAttachmentOffset gr8_pending_attachment_offset (const Gr8PendingAttachment *state);
void gr8_pending_attachment_set_offset (Gr8PendingAttachment *state,
                                        int32_t               dx,
                                        int32_t               dy);
void gr8_pending_attachment_unobserve (Gr8PendingAttachment *state);
void gr8_pending_attachment_clear_buffer (Gr8PendingAttachment *state);
void gr8_pending_attachment_attach (Gr8PendingAttachment *state,
                                    MetaWaylandBuffer     *buffer,
                                    gboolean               has_legacy_offset,
                                    int32_t                dx,
                                    int32_t                dy);
void gr8_pending_attachment_set_texture (Gr8PendingAttachment *state,
                                         MetaMultiTexture      *texture);
MetaMultiTexture * gr8_pending_attachment_take_texture (Gr8PendingAttachment *state);
void gr8_pending_attachment_merge (Gr8PendingAttachment *from,
                                   Gr8PendingAttachment *to,
                                   void (*release_buffer) (MetaWaylandBuffer *));
#pragma GCC visibility pop

typedef struct
{
  gpointer reference_storage;
  uint32_t flags_and_values[4];
} Gr8PendingColor;

enum
{
  GR8_COLOR_PREMULT,
  GR8_COLOR_COEFFICIENTS,
  GR8_COLOR_CHROMA,
};

G_STATIC_ASSERT (sizeof (MetaMultiTextureAlphaMode) == sizeof (unsigned int));
G_STATIC_ASSERT (sizeof (MetaMultiTextureCoefficients) == sizeof (unsigned int));
G_STATIC_ASSERT (sizeof (MetaMultiTextureChromaLoc) == sizeof (unsigned int));
G_STATIC_ASSERT (META_MULTI_TEXTURE_ALPHA_MODE_NONE == 0);
G_STATIC_ASSERT (META_MULTI_TEXTURE_COEFFICIENTS_NONE == 0);
G_STATIC_ASSERT (META_MULTI_TEXTURE_CHROMA_LOC_NONE == 0);

#pragma GCC visibility push(hidden)
void gr8_pending_color_init (Gr8PendingColor *state);
void gr8_pending_color_clear (Gr8PendingColor *state);
void gr8_pending_color_set_field (Gr8PendingColor *state,
                                  unsigned int     field,
                                  unsigned int     value);
void gr8_pending_color_unset_representation (Gr8PendingColor *state);
void gr8_pending_color_merge_representation (const Gr8PendingColor *from,
                                             Gr8PendingColor       *to);
void gr8_pending_color_apply_representation (const Gr8PendingColor        *state,
                                             MetaMultiTextureAlphaMode    *premult,
                                             MetaMultiTextureCoefficients *coefficients,
                                             MetaMultiTextureChromaLoc    *chroma);
void gr8_pending_color_set_description (Gr8PendingColor    *state,
                                        ClutterColorState *description);
void gr8_pending_color_merge_description (Gr8PendingColor *from,
                                           Gr8PendingColor *to);
void gr8_pending_color_apply_description (const Gr8PendingColor  *state,
                                           ClutterColorState    **applied);
#pragma GCC visibility pop

typedef struct
{
  uintptr_t storage[3];
} Gr8PendingSubsurfacePlacements;

struct _MetaWaylandSurfaceState
{
  GObject parent;

  /* Rust owns the live attachment; the inline storage has a stable address. */
  Gr8PendingAttachment attachment;

  Gr8PendingBufferMapping buffer_mapping;

  Gr8PendingSurfaceRegions regions;

  /* wl_surface.frame */
  Gr8WaylandFrameCallbacks frame_callback_list;

  Gr8PendingXdgGeometry xdg_geometry;
  Gr8PendingConfigureAck configure_ack;

  /* pending min/max size in window geometry coordinates */
  Gr8PendingSizeHints pending_size_hints;

  Gr8PendingViewport viewport;

  Gr8PendingSubsurfacePlacements subsurface_placement_ops;

  /* presentation-time */
  struct wl_list presentation_feedback_list;

  struct {
    gboolean surface_size_changed;
  } derived;

  /* xdg_popup */
  Gr8PendingPopupReposition popup_reposition;

  /* Explicit Synchronization */
  Gr8PendingSyncPoints sync_points;

  Gr8PendingColor color;
  Gr8PendingSchedule schedule;
};

struct _MetaWaylandDragDestFuncs
{
  void (* focus_in)  (MetaWaylandDataDevice *data_device,
                      MetaWaylandSurface    *surface,
                      MetaWaylandDataOffer  *offer);
  void (* focus_out) (MetaWaylandDataDevice *data_device,
                      MetaWaylandSurface    *surface);
  void (* motion)    (MetaWaylandDataDevice *data_device,
                      MetaWaylandSurface    *surface,
                      float                  x,
                      float                  y,
                      uint32_t               time_ms);
  void (* drop)      (MetaWaylandDataDevice *data_device,
                      MetaWaylandSurface    *surface);
  void (* update)    (MetaWaylandDataDevice *data_device,
                      MetaWaylandSurface    *surface);
};

typedef struct
{
  gpointer storage[2];
} Gr8SubsurfaceCommit;

#pragma GCC visibility push(hidden)
void gr8_subsurface_commit_init (Gr8SubsurfaceCommit *state);
gboolean gr8_subsurface_commit_set_sync (Gr8SubsurfaceCommit *state,
                                         gboolean             synchronized);
gboolean gr8_subsurface_commit_is_synchronized (const Gr8SubsurfaceCommit *state,
                                                 MetaWaylandSurface        *parent,
                                                 gboolean (*parent_is_synchronized) (MetaWaylandSurface *));
MetaWaylandTransaction *gr8_subsurface_commit_ensure (Gr8SubsurfaceCommit *state,
                                                     MetaWaylandCompositor *compositor,
                                                     MetaWaylandTransaction *(*create) (MetaWaylandCompositor *));
MetaWaylandTransaction *gr8_subsurface_commit_take (Gr8SubsurfaceCommit *state);
gboolean gr8_subsurface_commit_flush (Gr8SubsurfaceCommit *state,
                                      void (*commit) (MetaWaylandTransaction *));
#pragma GCC visibility pop

typedef struct
{
  gpointer storage;
} Gr8SurfacePending;

#pragma GCC visibility push(hidden)
void gr8_surface_pending_init (Gr8SurfacePending *owner,
                                MetaWaylandSurfaceState *state);
MetaWaylandSurfaceState *gr8_surface_pending_get (const Gr8SurfacePending *owner);
void gr8_surface_pending_clear (Gr8SurfacePending *owner);
#pragma GCC visibility pop

struct _MetaWaylandSurface
{
  GObject parent;

  /* Generic stuff */
  struct wl_resource *resource;
  MetaWaylandClient *client;
  MetaWaylandCompositor *compositor;
  MetaWaylandSurfaceRole *role;
  MtkRegion *input_region;
  MtkRegion *opaque_region;
  MtkRegion *background_blur_region;
  int32_t offset_x, offset_y;
  GHashTable *outputs;
  Gr8SurfaceBufferMapping buffer_mapping;

  int preferred_scale;
  MtkMonitorTransform preferred_transform;

  /* Buffer reference state. */
  MetaWaylandBuffer *buffer;

  /* Buffer renderer state. */
  gboolean buffer_held;

  /* Intermediate state for when no role has been assigned. */
  struct {
    Gr8WaylandFrameCallbacks pending_frame_callback_list;
    MetaWaylandBuffer *buffer;
  } unassigned;

  struct {
    const MetaWaylandDragDestFuncs *funcs;
  } dnd;

  /* All the pending state that wl_surface.commit will apply. */
  Gr8SurfacePending pending;

  struct MetaWaylandSurfaceSubState {
    MetaWaylandSurface *parent;
    GNode *subsurface_branch_node;
    GNode *subsurface_leaf_node;
    MetaMultiTexture *texture;
    gboolean is_valid;
    MetaMultiTextureAlphaMode premult;
    MetaMultiTextureCoefficients coeffs;
    MetaMultiTextureChromaLoc chroma_loc;
  } applied_state, committed_state;

  /* Extension resources. */
  struct wl_resource *wl_subsurface;

  /* wl_subsurface stuff. */
  struct {
    int x;
    int y;

    /* A cached commit can include synchronized descendants. */
    Gr8SubsurfaceCommit commit;
  } sub;

  /* wp_viewport */
  struct {
    gpointer binding[2];
    Gr8AppliedViewport geometry;
  } viewport;

  /* wp_fractional_scale */
  double fractional_scale[3];

  /* table of seats for which shortcuts are inhibited */
  GHashTable *shortcut_inhibited_seats;

  /* presentation-time */
  struct {
    struct wl_list feedback_list;
    uint64_t sequence[4];
  } presentation_time;

  /* dma-buf feedback */
  MetaCrtc *scanout_candidate;

  Gr8SurfaceTransactions *transaction_queue;

  MetaLogicalMonitor *main_monitor;

  /* color-management */
  ClutterColorState *color_state;

  gboolean fifo_barrier;

  gboolean flush_frame_callbacks;
};

void                meta_wayland_shell_init     (MetaWaylandCompositor *compositor);

MetaWaylandSurface *meta_wayland_surface_create (MetaWaylandCompositor *compositor,
                                                 struct wl_client      *client,
                                                 struct wl_resource    *compositor_resource,
                                                 guint32                id);

void                meta_wayland_surface_state_reset (MetaWaylandSurfaceState *state);

void                meta_wayland_surface_state_merge_into (MetaWaylandSurfaceState *from,
                                                           MetaWaylandSurfaceState *to);

void                meta_wayland_surface_apply_placement_ops (MetaWaylandSurface      *surface,
                                                              MetaWaylandSurfaceState *state);

void                meta_wayland_surface_apply_state (MetaWaylandSurface      *surface,
                                                      MetaWaylandSurfaceState *state);

MetaWaylandSurfaceState *
                    meta_wayland_surface_get_pending_state (MetaWaylandSurface *surface);

MetaWaylandTransaction *
                    meta_wayland_surface_ensure_transaction (MetaWaylandSurface *surface);

gboolean            meta_wayland_surface_assign_role (MetaWaylandSurface *surface,
                                                      GType               role_type,
                                                      const char         *first_property_name,
                                                      ...);

MetaWaylandBuffer  *meta_wayland_surface_get_buffer (MetaWaylandSurface *surface);

void                meta_wayland_surface_configure_notify (MetaWaylandSurface             *surface,
                                                           MetaWaylandWindowConfiguration *configuration);

void                meta_wayland_surface_ping (MetaWaylandSurface *surface,
                                               guint32             serial);
void                meta_wayland_surface_delete (MetaWaylandSurface *surface);

/* Drag dest functions */
void                meta_wayland_surface_drag_dest_focus_in  (MetaWaylandSurface   *surface,
                                                              MetaWaylandDataOffer *offer);
void                meta_wayland_surface_drag_dest_motion    (MetaWaylandSurface   *surface,
                                                              float                 x,
                                                              float                 y,
                                                              uint32_t              time_ms);
void                meta_wayland_surface_drag_dest_focus_out (MetaWaylandSurface   *surface);
void                meta_wayland_surface_drag_dest_drop      (MetaWaylandSurface   *surface);
void                meta_wayland_surface_drag_dest_update    (MetaWaylandSurface   *surface);

void                meta_wayland_surface_update_outputs (MetaWaylandSurface *surface);

MetaWaylandSurface *meta_wayland_surface_get_toplevel (MetaWaylandSurface *surface);

gboolean            meta_wayland_surface_is_synchronized (MetaWaylandSurface *surface);

MetaWindow *        meta_wayland_surface_get_toplevel_window (MetaWaylandSurface *surface);

void                meta_wayland_surface_get_relative_coordinates (MetaWaylandSurface *surface,
                                                                   float               abs_x,
                                                                   float               abs_y,
                                                                   float              *sx,
                                                                   float              *sy);

void                meta_wayland_surface_get_absolute_coordinates (MetaWaylandSurface *surface,
                                                                   float               sx,
                                                                   float               sy,
                                                                   float              *x,
                                                                   float              *y);

MetaWaylandSurface * meta_wayland_surface_role_get_surface (MetaWaylandSurfaceRole *role);

MtkRegion * meta_wayland_surface_calculate_input_region (MetaWaylandSurface *surface);


gboolean            meta_wayland_surface_begin_grab_op (MetaWaylandSurface   *surface,
                                                        MetaWaylandSeat      *seat,
                                                        MetaGrabOp            grab_op,
                                                        ClutterSprite        *sprite,
                                                        gfloat                x,
                                                        gfloat                y);

void                meta_wayland_surface_window_managed (MetaWaylandSurface *surface,
                                                         MetaWindow         *window);

void                meta_wayland_surface_inhibit_shortcuts (MetaWaylandSurface *surface,
                                                            MetaWaylandSeat    *seat);

void                meta_wayland_surface_restore_shortcuts (MetaWaylandSurface *surface,
                                                            MetaWaylandSeat    *seat);

gboolean            meta_wayland_surface_is_shortcuts_inhibited (MetaWaylandSurface *surface,
                                                                 MetaWaylandSeat    *seat);

MetaMultiTexture *  meta_wayland_surface_get_texture (MetaWaylandSurface *surface);

META_EXPORT_TEST
MetaSurfaceActor *  meta_wayland_surface_get_actor (MetaWaylandSurface *surface);

void                meta_wayland_surface_notify_geometry_changed (MetaWaylandSurface *surface);

void                meta_wayland_surface_notify_subsurface_state_changed (MetaWaylandSurface *surface);

void                meta_wayland_surface_notify_unmapped (MetaWaylandSurface *surface);

META_EXPORT_TEST
int                 meta_wayland_surface_get_width (MetaWaylandSurface *surface);

META_EXPORT_TEST
int                 meta_wayland_surface_get_height (MetaWaylandSurface *surface);

META_EXPORT_TEST
int                 meta_wayland_surface_get_buffer_width (MetaWaylandSurface *surface);

META_EXPORT_TEST
int                 meta_wayland_surface_get_buffer_height (MetaWaylandSurface *surface);

CoglScanout *       meta_wayland_surface_try_acquire_scanout (MetaWaylandSurface *surface,
                                                              CoglOnscreen       *onscreen,
                                                              ClutterStageView   *stage_view);

MetaCrtc * meta_wayland_surface_get_scanout_candidate (MetaWaylandSurface *surface);

void meta_wayland_surface_set_scanout_candidate (MetaWaylandSurface *surface,
                                                 MetaCrtc           *crtc);

int meta_wayland_surface_get_geometry_scale (MetaWaylandSurface *surface);

META_EXPORT_TEST
struct wl_resource * meta_wayland_surface_get_resource (MetaWaylandSurface *surface);

MetaWaylandCompositor * meta_wayland_surface_get_compositor (MetaWaylandSurface *surface);

void meta_wayland_surface_notify_preferred_scale_monitor (MetaWaylandSurface *surface);

void meta_wayland_surface_notify_actor_changed (MetaWaylandSurface *surface);

void meta_wayland_surface_set_main_monitor (MetaWaylandSurface *surface,
                                            MetaLogicalMonitor *logical_monitor);

MetaLogicalMonitor * meta_wayland_surface_get_main_monitor (MetaWaylandSurface *surface);

MetaLogicalMonitor * meta_wayland_surface_get_preferred_scale_monitor (MetaWaylandSurface *surface);

static inline MetaWaylandSurfaceState *
meta_wayland_surface_state_new (void)
{
  return g_object_new (META_TYPE_WAYLAND_SURFACE_STATE, NULL);
}
gboolean meta_wayland_surface_is_xwayland (MetaWaylandSurface *surface);

gboolean meta_wayland_surface_has_initial_commit (MetaWaylandSurface *surface);

MetaWaylandClient * meta_wayland_surface_get_client (MetaWaylandSurface *surface);

void meta_wayland_surface_queue_flush_frame_callbacks (MetaWaylandSurface *surface);

gboolean meta_wayland_surface_flush_frame_callbacks (MetaWaylandSurface *surface);

static inline GNode *
meta_get_next_subsurface_sibling (GNode *n)
{
  GNode *next;

  if (!n)
    return NULL;

  next = g_node_next_sibling (n);
  if (!next)
    return NULL;
  if (!G_NODE_IS_LEAF (next))
    return next;
  else
    return meta_get_next_subsurface_sibling (next);
}

static inline GNode *
meta_get_first_subsurface_node (struct MetaWaylandSurfaceSubState *sub)
{
  GNode *n;

  n = g_node_first_child (sub->subsurface_branch_node);
  if (!n)
    return NULL;
  else if (!G_NODE_IS_LEAF (n))
    return n;
  else
    return meta_get_next_subsurface_sibling (n);
}

#define META_WAYLAND_SURFACE_FOREACH_SUBSURFACE(state, subsurface) \
  for (GNode *G_PASTE(__n, __LINE__) = meta_get_first_subsurface_node (state), \
       *G_PASTE(__next, __LINE__) = meta_get_next_subsurface_sibling (G_PASTE (__n, __LINE__)); \
       (subsurface = (G_PASTE (__n, __LINE__) ? G_PASTE (__n, __LINE__)->data : NULL)); \
       G_PASTE (__n, __LINE__) = G_PASTE (__next, __LINE__), \
       G_PASTE (__next, __LINE__) = meta_get_next_subsurface_sibling (G_PASTE (__n, __LINE__)))
