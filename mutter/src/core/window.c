/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/*
 * Copyright (C) 2001 Havoc Pennington, Anders Carlsson
 * Copyright (C) 2002, 2003 Red Hat, Inc.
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

/**
 * MetaWindow:
 *
 * A display-agnostic abstraction for a window.
 *
 * #MetaWindow is the core abstraction in Mutter of a window. It has the
 * properties you'd expect, such as a title, whether it's fullscreen,
 * has decorations, etc.
 *
 * Since a lot of different kinds of windows exist, each window also a
 * [enum@Meta.WindowType] which denotes which kind of window we're exactly dealing
 * with. For example, one expects slightly different behaviour from a dialog
 * than a "normal" window. The type of a window can be queried with
 * [method@Meta.Window.get_window_type].
 *
 * Common API for windows include:
 *
 * - Minimizing: [method@Meta.Window.minimize] / [method@Meta.Window.unminimize]
 * - Maximizing: [method@Meta.Window.maximize] / [method@Meta.Window.unmaximize]
 * - Fullscreen: [method@Meta.Window.make_fullscreen] / [method@Meta.Window.unmake_fullscreen]
 *               / [method@Meta.Window.is_fullscreen]
 *
 * Each #MetaWindow is part of either one or all [class@Meta.Workspace]s of the
 * desktop. You can activate a window on a certain workspace using
 * [method@Meta.Window.activate_with_workspace], and query on which workspace it is
 * located using [method@Meta.Window.located_on_workspace]. The workspace it is part
 * of can be obtained using [method@Meta.Window.get_workspace].
 *
 * Each display protocol should make a subclass to be compatible with that
 * protocols' specifics, for example #MetaWindowX11 and #MetaWindowWayland.
 * This is independent of the protocol that the client uses, which is modeled
 * using the [enum@Meta.WindowClientType] enum.
 *
 * To integrate within the Clutter scene graph, which deals with the actual
 * rendering, each #MetaWindow will be part of a [class@Meta.WindowActor].
 */

#include "config.h"

#include "core/window-private.h"

#include <math.h>
#include <stdlib.h>
#include <string.h>

#include "backends/meta-backend-private.h"
#include "backends/meta-logical-monitor-private.h"
#include "cogl/cogl.h"
#include "compositor/compositor-private.h"
#include "core/boxes-private.h"
#include "core/constraints.h"
#include "core/keybindings-private.h"
#include "core/meta-window-config-private.h"
#include "core/meta-workspace-manager-private.h"
#include "core/place.h"
#include "core/stack.h"
#include "core/util-private.h"
#include "core/workspace-private.h"
#include "meta/meta-cursor-tracker.h"
#include "meta/meta-enum-types.h"
#include "meta/meta-external-constraint.h"
#include "meta/prefs.h"
#include "meta/meta-window-config.h"
#include "mtk/mtk.h"
#include "wayland/meta-wayland-private.h"
#include "wayland/meta-wayland-surface-private.h"
#include "wayland/meta-window-wayland.h"

#ifdef HAVE_XWAYLAND
#include "mtk/mtk-x11.h"
#include "x11/meta-x11-display-private.h"
#include "x11/meta-x11-frame.h"
#include "x11/meta-x11-group-private.h"
#include "x11/window-props.h"
#include "x11/window-x11-private.h"
#include "x11/window-x11.h"
#include "x11/xprops.h"
#include "x11/window-x11-private.h"
#include "wayland/meta-window-xwayland.h"
#endif

#include <systemd/sd-login.h>

#include "meta-private-enum-types.h"

#define SUSPEND_HIDDEN_TIMEOUT_S 3

typedef enum
{
  GR8_PRESENT_SHOW,
  GR8_PRESENT_HIDE,
  GR8_PRESENT_DESTROY,
} Gr8PresentationAction;

typedef enum
{
  GR8_FIRST_SHOW_ROUNDTRIP,
  GR8_FIRST_SHOW_TARGET_STATUS,
  GR8_FIRST_SHOW_FOCUS,
  GR8_FIRST_SHOW_QUEUE_FOCUS,
} Gr8FirstShowAction;

enum
{
  GR8_FIRST_SHOW_LIVE = 1,
  GR8_FIRST_SHOW_INTERACTABLE = 2,
};

__attribute__ ((visibility ("hidden")))
guint64 gr8_window_stamp_allocate (void);

static void     invalidate_work_areas     (MetaWindow     *window);
static void     set_wm_state              (MetaWindow     *window);
static void     set_net_wm_state          (MetaWindow     *window);
static void     meta_window_set_above     (MetaWindow     *window,
                                           gboolean        new_value);

static void     meta_window_constructed   (GObject *object);
static void     meta_window_show          (MetaWindow     *window);
static void     meta_window_hide          (MetaWindow     *window);
static void     window_publish_to_compositor (MetaWindow            *window,
                                               Gr8PresentationAction action);

static void     meta_window_save_rect         (MetaWindow    *window);

static void     ensure_mru_position_after (MetaWindow *window,
                                           MetaWindow *after_this_one);

static void meta_window_unqueue (MetaWindow    *window,
                                 MetaQueueType  queuebits);

static void assign_initial_workspace (MetaWindow           *window,
                                      MetaWorkspaceManager *workspace_manager);

static void meta_window_flush_calc_showing   (MetaWindow *window);

static gboolean queue_calc_showing_func (MetaWindow *window,
                                         void       *data);

static void meta_window_move_between_rects (MetaWindow          *window,
                                            MetaMoveResizeFlags  move_resize_flags,
                                            const MtkRectangle  *old_area,
                                            const MtkRectangle  *new_area);

static void unmaximize_window_before_freeing (MetaWindow        *window);
static void unminimize_window_and_all_transient_parents (MetaWindow *window);

static void reset_pending_auto_maximize (MetaWindow *window);

typedef enum
{
  GR8_CONFIG_REQUEST = 0,
  GR8_CONFIG_CONTINUE_FULLSCREEN = 1,
  GR8_CONFIG_CONTINUE_MAXIMIZE = 2,
} Gr8ConfigPhase;

typedef struct
{
  MetaWindow *window;
  MetaWindowConfig *config;
  Gr8ConfigPhase phase;
  guint64 serial;
} Gr8ConfigDispatch;

/* Private capacity and alignment are checked in window-dispatch.rs.
 * The initializer makes this opaque storage a Rust ConfigSlot. */
typedef struct
{
  guint64 storage[5];
} Gr8ConfigSlot;

typedef struct
{
  MetaWindowConfig *config;
  guint phase;
  gboolean current;
} Gr8TakenConfig;

__attribute__ ((visibility ("hidden")))
void gr8_init_window_config_slot (Gr8ConfigSlot *slot);

__attribute__ ((visibility ("hidden")))
void gr8_finalize_window_config_slot (Gr8ConfigSlot *slot);

__attribute__ ((visibility ("hidden")))
guint64 gr8_window_config_generation (const Gr8ConfigSlot *slot);

__attribute__ ((visibility ("hidden")))
guint64 gr8_next_window_config_generation (Gr8ConfigSlot *slot);

__attribute__ ((visibility ("hidden")))
gboolean gr8_queue_window_config (Gr8ConfigSlot     *slot,
                                  MetaWindowConfig *config,
                                  guint             phase,
                                  guint64           generation,
                                  gboolean          keep_current);

__attribute__ ((visibility ("hidden")))
Gr8TakenConfig gr8_take_window_config (Gr8ConfigSlot *slot);

static void apply_maximize_config (Gr8ConfigDispatch *dispatch);
static gboolean gr8_config_is_superseded (Gr8ConfigDispatch *dispatch);

static void meta_window_dispatch_config (MetaWindow       *window,
                                         MetaWindowConfig *config,
                                         Gr8ConfigPhase    phase);

static void meta_window_propagate_focus_appearance (MetaWindow *window,
                                                    gboolean    focused);
static gboolean set_workspace_state (MetaWindow    *window,
                                     gboolean       on_all_workspaces,
                                     MetaWorkspace *workspace);

static MetaWindow * meta_window_find_tile_match (MetaWindow   *window,
                                                 MetaTileMode  mode);
static void update_edge_constraints (MetaWindow *window);


static void initable_iface_init (GInitableIface *initable_iface);

/* Capacity and alignment are checked in window-geometry-state.rs. */
typedef struct
{
  guint64 storage[4];
} Gr8WindowGeometryState;

typedef struct
{
  guint64 geometry;
  guint64 commit;
  guint64 layout;
  guint64 monitor;
} Gr8WindowGeometryGenerations;

typedef struct
{
  gpointer storage[4];
} Gr8WindowIdentityMetadata;

typedef enum
{
  GR8_WINDOW_TITLE = 0,
  GR8_WINDOW_CLASS = 1,
  GR8_WINDOW_INSTANCE = 2,
  GR8_WINDOW_STARTUP_ID = 3,
} Gr8WindowIdentityField;

#pragma GCC visibility push(hidden)
void gr8_window_identity_metadata_init (Gr8WindowIdentityMetadata *state);
void gr8_window_identity_metadata_finalize (Gr8WindowIdentityMetadata *state);
const char *gr8_window_identity_metadata_get (const Gr8WindowIdentityMetadata *state,
                                              guint                            field);
gboolean gr8_window_identity_metadata_set_title (const Gr8WindowIdentityMetadata *state,
                                                  const char                     *title);
gboolean gr8_window_identity_metadata_set_wm_class (const Gr8WindowIdentityMetadata *state,
                                                     const char                     *wm_class,
                                                     const char                     *wm_instance);
void gr8_window_identity_metadata_set_startup_id (const Gr8WindowIdentityMetadata *state,
                                                   const char                     *id);
const char *gr8_window_identity_metadata_resolve_startup_id (const Gr8WindowIdentityMetadata *state,
                                                            MetaWindow                     *window,
                                                            const char *(* group_id) (MetaWindow *));
void gr8_window_geometry_init (Gr8WindowGeometryState *state);
void gr8_window_geometry_finalize (Gr8WindowGeometryState *state);
Gr8WindowGeometryGenerations gr8_window_geometry_generations (const Gr8WindowGeometryState *state);
Gr8WindowGeometryGenerations gr8_window_geometry_begin (Gr8WindowGeometryState *state,
                                                         gboolean                committing);
gboolean gr8_window_geometry_rebase (Gr8WindowGeometryState       *state,
                                     Gr8WindowGeometryGenerations *captured);
gboolean gr8_window_geometry_is_current (const Gr8WindowGeometryState       *state,
                                         const Gr8WindowGeometryGenerations *captured);
gboolean gr8_window_monitor_is_current (const Gr8WindowGeometryState *state,
                                        guint64                       layout,
                                        guint64                       monitor);
guint64 gr8_window_geometry_update_layout (Gr8WindowGeometryState *state);
guint64 gr8_window_geometry_select_monitor (Gr8WindowGeometryState *state);
#pragma GCC visibility pop

/* Rust initializes and drops the opaque state in this aligned storage. */
typedef struct
{
  int storage[5];
} Gr8WindowUnconstrained;

typedef struct
{
  int storage[8];
} Gr8WindowRestoreGeometry;

typedef struct
{
  int storage[4];
} Gr8WindowBufferGeometry;

typedef struct
{
  int storage[5];
} Gr8WindowIconGeometry;

typedef struct
{
  guint storage;
} Gr8MappedInhibition;

typedef struct
{
  gsize storage[2];
} Gr8AutoMaximize;

typedef struct
{
  gsize storage[3];
} Gr8WindowSuspend;

typedef struct
{
  guint storage;
} Gr8WindowQueue;

typedef struct
{
  guint64 storage[3];
} Gr8WindowPresentation;

typedef struct
{
  gpointer storage;
} Gr8ExternalConstraints;

typedef struct
{
  gpointer storage[5];
} Gr8WindowAnnotations;

typedef struct
{
  guint storage[3];
} Gr8WindowFirstShow;

typedef struct
{
  guintptr storage[META_WINDOW_GTK_N_FIELDS];
} Gr8WindowGtkIdentity;

typedef struct
{
  guintptr storage;
} Gr8SandboxedId;

typedef void (* Gr8ParseSnapLabel) (const Gr8SandboxedId *owner,
                                   char                 *label,
                                   gsize                 length);

typedef struct
{
  pid_t (* read_pid) (MetaWindow *window);
  gboolean (* read_flatpak) (uint32_t pid,
                             char   **id);
  void (* read_snap) (uint32_t              pid,
                      const Gr8SandboxedId *owner,
                      Gr8ParseSnapLabel     parse);
} Gr8SandboxedIdServices;

typedef struct
{
  guintptr storage[6];
} Gr8WindowCloseDialog;

typedef struct
{
  MetaCloseDialog * (* create) (MetaWindow *);
  gboolean (* can_focus) (MetaWindow *);
  guint (* retry_interval) (MetaWindow *);
  void (* kill) (MetaWindow *);
  void (* show) (MetaCloseDialog *);
  void (* hide) (MetaCloseDialog *);
  void (* focus) (MetaCloseDialog *);
  gboolean (* is_visible) (MetaCloseDialog *);
} Gr8CloseDialogServices;

typedef struct
{
  guint storage[3];
} Gr8WindowFrameTransitions;

typedef struct
{
  guint64 storage[3];
} Gr8WindowStruts;

typedef struct
{
  gpointer storage[2];
} Gr8WindowTransient;

typedef const Gr8WindowTransient * (* Gr8GetTransient) (MetaWindow *window);

typedef void (* Gr8QueueEffect) (MetaDisplay   *display,
                                  MetaWindow    *window,
                                  MetaQueueType  queue_types);

enum
{
  GR8_MAPPED_RELEASE_INVALID = -1,
  GR8_MAPPED_RELEASE_QUEUE = 1,
};

typedef struct
{
  int storage[4];
} Gr8WindowRequestedGeometry;

enum
{
  GR8_SUSPEND_INHIBITOR_INVALID = -1,
  GR8_SUSPEND_INHIBITOR_UPDATE = 1,
};

G_STATIC_ASSERT (META_WINDOW_SUSPEND_STATE_ACTIVE == 1);
G_STATIC_ASSERT (META_WINDOW_SUSPEND_STATE_HIDDEN == 2);
G_STATIC_ASSERT (META_WINDOW_SUSPEND_STATE_SUSPENDED == 3);
G_STATIC_ASSERT (GR8_PRESENT_SHOW == 0);
G_STATIC_ASSERT (GR8_PRESENT_HIDE == 1);
G_STATIC_ASSERT (GR8_PRESENT_DESTROY == 2);
G_STATIC_ASSERT (GR8_FIRST_SHOW_ROUNDTRIP == 0);
G_STATIC_ASSERT (GR8_FIRST_SHOW_TARGET_STATUS == 1);
G_STATIC_ASSERT (GR8_FIRST_SHOW_FOCUS == 2);
G_STATIC_ASSERT (GR8_FIRST_SHOW_QUEUE_FOCUS == 3);
G_STATIC_ASSERT (META_WINDOW_FRAME_EXPECT_UNMAP == 0);
G_STATIC_ASSERT (META_WINDOW_FRAME_REQUEST_REPARENT == 1);
G_STATIC_ASSERT (META_WINDOW_FRAME_REMEMBER_FOCUS == 2);
G_STATIC_ASSERT (META_WINDOW_FRAME_CLEAR_FOCUS == 3);
G_STATIC_ASSERT (META_WINDOW_FRAME_UNMAP_NOTIFY == 4);
G_STATIC_ASSERT (META_WINDOW_FRAME_REPARENT_NOTIFY == 5);
G_STATIC_ASSERT (META_WINDOW_FRAME_MAP_NOTIFY == 6);
G_STATIC_ASSERT (META_WINDOW_FRAME_UNMAP_PENDING == 7);
G_STATIC_ASSERT (META_WINDOW_FRAME_REPARENT_PENDING == 8);
G_STATIC_ASSERT (META_WINDOW_MAX_STRUTS == 4);
G_STATIC_ASSERT (sizeof (MetaStrut) == 20 && G_STRUCT_OFFSET (MetaStrut, side) == 16);
G_STATIC_ASSERT (G_ALIGNOF (MetaStrut) == G_ALIGNOF (guint32));
G_STATIC_ASSERT (META_COMP_EFFECT_CREATE == 0);
G_STATIC_ASSERT (META_COMP_EFFECT_UNMINIMIZE == 1);
G_STATIC_ASSERT (META_COMP_EFFECT_DESTROY == 2);
G_STATIC_ASSERT (META_COMP_EFFECT_MINIMIZE == 3);
G_STATIC_ASSERT (META_COMP_EFFECT_NONE == 4);
G_STATIC_ASSERT (sizeof (MetaQueueType) == sizeof (guint));
G_STATIC_ASSERT (META_QUEUE_CALC_SHOWING == 1);
G_STATIC_ASSERT (META_WINDOW_BUFFER_ORIGIN == 1);
G_STATIC_ASSERT (META_WINDOW_BUFFER_SIZE == 2);
G_STATIC_ASSERT (META_MAXIMIZE_HORIZONTAL == 1);
G_STATIC_ASSERT (META_MAXIMIZE_VERTICAL == 2);
G_STATIC_ASSERT (META_WINDOW_RESTORE_POSITION == 1);
G_STATIC_ASSERT (META_WINDOW_RESTORE_SIZE == 2);

typedef struct
{
  guint storage[4];
} Gr8WindowEdgeConstraints;

typedef struct
{
  int16_t storage[5];
} Gr8WindowFrameExtents;

typedef struct
{
  long alignment;
  int storage[17];
} Gr8WindowSizeHints;

G_STATIC_ASSERT (sizeof (Gr8WindowSizeHints) == sizeof (MetaSizeHints));
G_STATIC_ASSERT (G_ALIGNOF (Gr8WindowSizeHints) == G_ALIGNOF (MetaSizeHints));

typedef struct
{
  int storage[2];
} Gr8WindowInitialWorkspace;

G_STATIC_ASSERT (sizeof (Gr8WindowInitialWorkspace) == sizeof (MetaWindowInitialWorkspace));

typedef enum
{
  GR8_SIZE_HINT_BASE,
  GR8_SIZE_HINT_MIN,
  GR8_SIZE_HINT_MAX,
  GR8_SIZE_HINT_INCREMENT,
  GR8_SIZE_HINT_ASPECT,
  GR8_SIZE_HINT_GRAVITY,
  GR8_SIZE_HINT_DEFAULT_GRAVITY,
  GR8_SIZE_HINT_INVALID_LIMIT,
  GR8_SIZE_HINT_INVALID_INCREMENT,
  GR8_SIZE_HINT_ALIGN_LIMIT,
  GR8_SIZE_HINT_INVERTED_LIMITS,
  GR8_SIZE_HINT_INVERTED_ASPECT,
  GR8_SIZE_HINT_IMPOSSIBLE_MIN_ASPECT,
  GR8_SIZE_HINT_IMPOSSIBLE_MAX_ASPECT,
} Gr8SizeHintsTopic;

typedef struct _Gr8SizeHintsDiagnostic
{
  Gr8SizeHintsTopic topic;
  int axis;
  gboolean maximum;
  int values[4];
} Gr8SizeHintsDiagnostic;

typedef void (* Gr8DescribeSizeHints) (const char                   *description,
                                       const Gr8SizeHintsDiagnostic *diagnostic);

#pragma GCC visibility push(hidden)
MetaWindowInitialWorkspace gr8_workspace_initial_read (const Gr8WindowInitialWorkspace *state);
void gr8_workspace_initial_store (Gr8WindowInitialWorkspace *state,
                                  int                        index,
                                  gboolean                   present);
MetaSizeHints gr8_window_size_hints_read (const Gr8WindowSizeHints *state);
void gr8_window_size_hints_normalize (Gr8WindowSizeHints    *state,
                                      const MetaSizeHints   *input,
                                      const char            *description,
                                      Gr8DescribeSizeHints   describe_topic);
void gr8_window_size_hints_rescale (Gr8WindowSizeHints *state,
                                    float              factor);
void gr8_window_size_hints_set_wayland (Gr8WindowSizeHints *state,
                                       gboolean            maximum,
                                       int                 width,
                                       int                 height,
                                       float               scale,
                                       MetaFrameBorder     border);
void gr8_window_unconstrained_init (Gr8WindowUnconstrained *state);
void gr8_window_unconstrained_finalize (Gr8WindowUnconstrained *state);
gboolean gr8_window_unconstrained_read (const Gr8WindowUnconstrained *state,
                                        MtkRectangle                *rect);
void gr8_window_unconstrained_update (const Gr8WindowUnconstrained *state,
                                       MtkRectangle                 rect);
void gr8_window_unconstrained_publish (const Gr8WindowUnconstrained *state,
                                        MtkRectangle                 rect);
MtkRectangle gr8_window_unconstrained_relocate (const Gr8WindowUnconstrained *state,
                                                const MtkRectangle          *old_area,
                                                const MtkRectangle          *new_area);
void gr8_window_restore_geometry_init (Gr8WindowRestoreGeometry *state);
void gr8_window_restore_geometry_finalize (Gr8WindowRestoreGeometry *state);
MtkRectangle gr8_window_restore_geometry_read (const Gr8WindowRestoreGeometry *state,
                                                gboolean                        fullscreen);
void gr8_window_restore_geometry_store (const Gr8WindowRestoreGeometry *state,
                                         gboolean                        fullscreen,
                                         MtkRectangle                    rect);
void gr8_window_restore_geometry_update_maximize (const Gr8WindowRestoreGeometry *state,
                                                   MtkRectangle                    rect,
                                                   guint                           axes,
                                                   guint                           fields);
void gr8_window_restore_geometry_scale_maximize (const Gr8WindowRestoreGeometry *state,
                                                  float                           scale);
void gr8_window_buffer_geometry_init (Gr8WindowBufferGeometry *state);
void gr8_window_buffer_geometry_finalize (Gr8WindowBufferGeometry *state);
MtkRectangle gr8_window_buffer_geometry_read (const Gr8WindowBufferGeometry *state);
gboolean gr8_window_buffer_geometry_update (const Gr8WindowBufferGeometry *state,
                                             MtkRectangle                   rect,
                                             guint                          fields);
void gr8_window_icon_geometry_init (Gr8WindowIconGeometry *state);
void gr8_window_icon_geometry_finalize (Gr8WindowIconGeometry *state);
gboolean gr8_window_icon_geometry_get (const Gr8WindowIconGeometry *state,
                                       MtkRectangle                *rect);
void gr8_window_icon_geometry_set (Gr8WindowIconGeometry *state,
                                   const MtkRectangle    *rect);
void gr8_window_mapped_inhibition_init (Gr8MappedInhibition *state);
gboolean gr8_window_mapped_inhibition_acquire (const Gr8MappedInhibition *state);
int gr8_window_mapped_inhibition_release (const Gr8MappedInhibition *state);
gboolean gr8_window_mapped_inhibition_blocked (const Gr8MappedInhibition *state);
void gr8_window_requested_geometry_init (Gr8WindowRequestedGeometry *state);
void gr8_window_requested_geometry_finalize (Gr8WindowRequestedGeometry *state);
MtkRectangle gr8_window_requested_geometry_read (const Gr8WindowRequestedGeometry *state);
void gr8_window_requested_geometry_store (Gr8WindowRequestedGeometry *state,
                                           MtkRectangle                rect);
void gr8_window_auto_maximize_init (Gr8AutoMaximize *state);
void gr8_window_auto_maximize_reset (const Gr8AutoMaximize *state);
gboolean gr8_window_auto_maximize_postpones_showing (const Gr8AutoMaximize *state,
                                                     int                    reparents);
gboolean gr8_window_auto_maximize_waits_for_reparent (const Gr8AutoMaximize *state);
gboolean gr8_window_auto_maximize_begin_idle (const Gr8AutoMaximize *state);
void gr8_window_auto_maximize_request (const Gr8AutoMaximize *state,
                                       int                    reparents,
                                       GSourceFunc            callback,
                                       gpointer               window);
void gr8_window_suspend_init (Gr8WindowSuspend *state);
void gr8_window_suspend_cancel (const Gr8WindowSuspend *state);
int gr8_window_suspend_state (const Gr8WindowSuspend *state);
int gr8_window_suspend_change_inhibitor (const Gr8WindowSuspend *state,
                                         gboolean                acquire);
gboolean gr8_window_suspend_begin_timeout (const Gr8WindowSuspend *state);
void gr8_window_suspend_update (const Gr8WindowSuspend *state,
                                 guint                   timeout_seconds,
                                 GSourceFunc             dispatch,
                                 gboolean             (* showable) (MetaWindow *),
                                 void                 (* notify) (MetaWindow *),
                                 MetaWindow             *window);
void gr8_window_edge_constraints_init (Gr8WindowEdgeConstraints *state);
MetaWindowEdgeConstraints gr8_window_edge_constraints_read (const Gr8WindowEdgeConstraints *state);
void gr8_window_edge_constraints_update (Gr8WindowEdgeConstraints *state,
                                          guint                     tile_mode,
                                          guint                     maximize,
                                          gboolean                  has_match);
void gr8_window_frame_extents_init (Gr8WindowFrameExtents *state);
MetaFrameBorder gr8_window_frame_extents_read (const Gr8WindowFrameExtents *state);
gboolean gr8_window_frame_extents_has_x11 (const Gr8WindowFrameExtents *state);
gboolean gr8_window_frame_extents_update_x11 (Gr8WindowFrameExtents  *state,
                                              const MetaFrameBorder *extents);
void gr8_window_frame_extents_set_wayland (Gr8WindowFrameExtents *state,
                                          MetaFrameBorder        extents);
MetaFrameBorder gr8_window_frame_extents_scale_wayland (Gr8WindowFrameExtents *state,
                                                        float                  factor);
void gr8_window_frame_extents_convert (const Gr8WindowFrameExtents *state,
                                       const MtkRectangle          *source,
                                       int                          operation,
                                       MtkRectangle                *output);
void gr8_window_queue_init (Gr8WindowQueue *state);
void gr8_window_queue_enqueue (const Gr8WindowQueue *state,
                                MetaDisplay         *display,
                                MetaWindow          *window,
                                MetaQueueType        requested,
                                Gr8QueueEffect       enqueue);
void gr8_window_queue_remove (const Gr8WindowQueue *state,
                               MetaDisplay         *display,
                               MetaWindow          *window,
                               MetaQueueType        requested,
                               Gr8QueueEffect       remove);
void gr8_window_queue_flush_showing (const Gr8WindowQueue *state,
                                      MetaDisplay         *display,
                                      MetaWindow          *window,
                                      Gr8QueueEffect       flush);
void gr8_window_queue_complete_showing (const Gr8WindowQueue *state);
typedef enum
{
  GR8_ANNOTATION_ROLE,
  GR8_ANNOTATION_TAG,
  GR8_ANNOTATION_A11Y_BUS_NAME,
  GR8_ANNOTATION_A11Y_OBJECT_PATH,
  GR8_ANNOTATION_MUTTER_HINTS,
} Gr8Annotation;

void gr8_window_annotations_init (Gr8WindowAnnotations *state);
void gr8_window_annotations_retire (const Gr8WindowAnnotations *state);
const char *gr8_window_annotations_get (const Gr8WindowAnnotations *state,
                                        Gr8Annotation               field);
void gr8_window_annotations_set_role (const Gr8WindowAnnotations *state,
                                      const char                  *role);
gboolean gr8_window_annotations_set (const Gr8WindowAnnotations *state,
                                     Gr8Annotation               field,
                                     const char                 *value);
void gr8_window_annotations_set_a11y (const Gr8WindowAnnotations *state,
                                      MetaWindow                  *window,
                                      const char                  *bus_name,
                                      const char                  *object_path,
                                      void                       (* notify) (MetaWindow *, Gr8Annotation));
void gr8_external_constraints_init (Gr8ExternalConstraints *state);
void gr8_external_constraints_retire (const Gr8ExternalConstraints *state);
gboolean gr8_external_constraints_add (const Gr8ExternalConstraints *state,
                                      MetaExternalConstraint       *constraint);
void gr8_external_constraints_remove (const Gr8ExternalConstraints *state,
                                      MetaExternalConstraint       *constraint);
gboolean gr8_external_constraints_apply (const Gr8ExternalConstraints *state,
                                        gconstpointer                 context,
                                        gconstpointer                 operation,
                                        gboolean                   (* is_current) (gconstpointer),
                                        gpointer                   (* active_workspace) (gconstpointer),
                                        gboolean                   (* constrain) (gconstpointer, MetaExternalConstraint *));
typedef enum
{
  GR8_VISIBILITY_DESKTOP_STATE,
  GR8_VISIBILITY_NOTIFY_SHOW_DESKTOP,
  GR8_VISIBILITY_ANCESTOR_MINIMIZED,
  GR8_VISIBILITY_WAYLAND_BUFFER,
  GR8_VISIBILITY_X11_FRAME,
} Gr8VisibilityQuery;

enum
{
  GR8_VISIBILITY_SHOWING_DESKTOP = 1u << 0,
  GR8_VISIBILITY_DESKTOP_ROLE = 1u << 1,
};

typedef guint (* Gr8ObserveVisibility) (MetaWindow *, Gr8VisibilityQuery);

gboolean gr8_window_showing_on_workspace (MetaWindow           *window,
                                         gboolean              minimized,
                                         gboolean              inhibited,
                                         Gr8ObserveVisibility  observe);
gboolean gr8_window_can_show (MetaWindow           *window,
                              gboolean              postponed,
                              MetaWindowClientType  protocol,
                              gboolean              decorated,
                              Gr8ObserveVisibility  observe);
void gr8_window_presentation_init (Gr8WindowPresentation *state);
gboolean gr8_window_presentation_visible (const Gr8WindowPresentation *state);
gboolean gr8_window_presentation_registered (const Gr8WindowPresentation *state);
void gr8_window_presentation_set_registered (const Gr8WindowPresentation *state,
                                               gboolean                     registered);
int gr8_window_presentation_pending (const Gr8WindowPresentation *state);
void gr8_window_presentation_set_pending (const Gr8WindowPresentation *state,
                                            int                          effect);
void gr8_window_presentation_publish (const Gr8WindowPresentation *state,
                                       MetaWindow                  *window,
                                       guint                        action,
                                       gboolean                  (* has_buffer) (MetaWindow *),
                                       gboolean                  (* tied_to_drag) (MetaWindow *),
                                       void                      (* apply) (MetaWindow *, gboolean, int));
void gr8_window_first_show_init (Gr8WindowFirstShow *state);
void gr8_window_first_show_prepare (const Gr8WindowFirstShow *state,
                                     gboolean                  mapped);
gboolean gr8_window_first_show_pending (const Gr8WindowFirstShow *state);
MetaWindowStartupTime gr8_window_first_show_startup_time (const Gr8WindowFirstShow *state);
void gr8_window_first_show_set_startup (const Gr8WindowFirstShow *state,
                                         guint32                   timestamp);
void gr8_window_first_show_clear_startup (const Gr8WindowFirstShow *state);
void gr8_window_first_show_complete (const Gr8WindowFirstShow *state,
                                      MetaWindow               *window,
                                      gboolean                  request_focus,
                                      guint                    (* apply) (MetaWindow *, guint, guint32));
void gr8_window_close_dialog_init (Gr8WindowCloseDialog         *state,
                                   MetaWindow                   *window,
                                   const Gr8CloseDialogServices *services);
MetaCloseDialog *gr8_window_close_dialog_ref (const Gr8WindowCloseDialog *state);
gboolean gr8_window_close_dialog_matches (const Gr8WindowCloseDialog *state,
                                         MetaCloseDialog            *dialog);
void gr8_window_close_dialog_cancel_retry (const Gr8WindowCloseDialog *state);
void gr8_window_close_dialog_show (const Gr8WindowCloseDialog *state);
void gr8_window_close_dialog_dismiss (const Gr8WindowCloseDialog *state);
void gr8_window_close_dialog_retire (const Gr8WindowCloseDialog *state,
                                     gboolean                   hide);
void gr8_window_transient_init (Gr8WindowTransient *state);
void gr8_window_transient_finalize (const Gr8WindowTransient *state);
MetaWindow *gr8_window_transient_parent (const Gr8WindowTransient *state);
GPtrArray *gr8_window_transient_children (const Gr8WindowTransient *state);
gboolean gr8_window_transient_would_loop (MetaWindow     *child,
                                          MetaWindow     *parent,
                                          Gr8GetTransient get_transient);
void gr8_window_transient_replace (const Gr8WindowTransient *state,
                                   MetaWindow              *child,
                                   MetaWindow              *parent,
                                   Gr8GetTransient          get_transient);
void gr8_window_frame_transitions_init (Gr8WindowFrameTransitions *state);
int gr8_window_frame_transition (const Gr8WindowFrameTransitions *state,
                                 guint                            transition);
void gr8_window_struts_init (Gr8WindowStruts *owner);
void gr8_window_struts_finalize (Gr8WindowStruts *owner);
guint64 gr8_window_struts_begin (Gr8WindowStruts *owner);
gboolean gr8_window_struts_finish (Gr8WindowStruts *owner,
                                   guint64          ticket,
                                   const MetaStrut *struts,
                                   gsize            n_struts);
gboolean gr8_window_struts_has (const Gr8WindowStruts *owner);
gsize gr8_window_struts_copy (const Gr8WindowStruts *owner,
                              MetaStrut             output[META_WINDOW_MAX_STRUTS]);
gboolean gr8_window_struts_clear (Gr8WindowStruts *owner);
void gr8_window_gtk_identity_init (Gr8WindowGtkIdentity *owner);
const char *gr8_window_gtk_identity_get (const Gr8WindowGtkIdentity *owner,
                                         MetaWindowGtkIdentityField field);
void gr8_window_gtk_identity_replace (const Gr8WindowGtkIdentity *owner,
                                      MetaWindowGtkIdentityField field,
                                      const char                 *value);
void gr8_window_gtk_identity_update (const Gr8WindowGtkIdentity *owner,
                                     const char * const          values[META_WINDOW_GTK_N_FIELDS],
                                     MetaWindow                 *window,
                                     void                      (* notify) (MetaWindow *,
                                                                            MetaWindowGtkIdentityField));
void gr8_window_gtk_identity_clear (const Gr8WindowGtkIdentity *owner);
void gr8_window_sandboxed_id_init (Gr8SandboxedId *owner);
const char *gr8_window_sandboxed_id_get (const Gr8SandboxedId *owner);
void gr8_window_sandboxed_id_clear (const Gr8SandboxedId *owner);
void gr8_window_sandboxed_id_resolve (const Gr8SandboxedId         *owner,
                                      MetaWindow                  *window,
                                      const Gr8SandboxedIdServices *services);
#pragma GCC visibility pop

typedef struct _MetaWindowPrivate
{
  Gr8WindowQueue queue;
  Gr8WindowPresentation presentation;
  Gr8WindowFirstShow first_show;
  Gr8WindowGtkIdentity gtk_identity;
  Gr8SandboxedId sandboxed_id;
  Gr8WindowCloseDialog close_dialog;
  Gr8WindowFrameTransitions frame_transitions;
  Gr8WindowStruts struts;
  Gr8WindowSuspend suspend;
  Gr8WindowTransient transient;

  Gr8AutoMaximize pending_auto_maximize;
  Gr8MappedInhibition mapped_inhibition;

  Gr8ExternalConstraints external_constraints;
  Gr8WindowAnnotations annotations;

  Gr8ConfigSlot config_slot;
  Gr8WindowGeometryState geometry_state;
  guint64 membership_serial;

  gboolean is_ready;

  /* Requested geometry before constraints, in stage coordinates. */
  Gr8WindowUnconstrained unconstrained;
  Gr8WindowRestoreGeometry restore_geometry;
  Gr8WindowBufferGeometry buffer_geometry;
  Gr8WindowIconGeometry icon_geometry;
  Gr8WindowIdentityMetadata identity_metadata;
  Gr8WindowRequestedGeometry requested_geometry;
  Gr8WindowInitialWorkspace initial_workspace;
  Gr8WindowSizeHints size_hints;
  Gr8WindowEdgeConstraints edge_constraints;
  Gr8WindowFrameExtents frame_extents;
} MetaWindowPrivate;

static MetaCloseDialog *close_dialog_create (MetaWindow *window);
static gboolean close_dialog_can_focus (MetaWindow *window);
static guint close_dialog_retry_interval (MetaWindow *window);

static const Gr8CloseDialogServices close_dialog_services = {
  .create = close_dialog_create,
  .can_focus = close_dialog_can_focus,
  .retry_interval = close_dialog_retry_interval,
  .kill = meta_window_kill,
  .show = meta_close_dialog_show,
  .hide = meta_close_dialog_hide,
  .focus = meta_close_dialog_focus,
  .is_visible = meta_close_dialog_is_visible,
};

G_DEFINE_ABSTRACT_TYPE_WITH_CODE (MetaWindow, meta_window, G_TYPE_OBJECT,
                                  G_ADD_PRIVATE (MetaWindow)
                                  G_IMPLEMENT_INTERFACE (G_TYPE_INITABLE,
                                                         initable_iface_init))

enum
{
  PROP_0,

  PROP_TITLE,
  PROP_DECORATED,
  PROP_FULLSCREEN,
  PROP_MAXIMIZED_HORIZONTALLY,
  PROP_MAXIMIZED_VERTICALLY,
  PROP_MINIMIZED,
  PROP_WINDOW_TYPE,
  PROP_USER_TIME,
  PROP_DEMANDS_ATTENTION,
  PROP_URGENT,
  PROP_SKIP_TASKBAR,
  PROP_MUTTER_HINTS,
  PROP_APPEARS_FOCUSED,
  PROP_RESIZEABLE,
  PROP_ABOVE,
  PROP_WM_CLASS,
  PROP_GTK_APPLICATION_ID,
  PROP_GTK_UNIQUE_BUS_NAME,
  PROP_GTK_APPLICATION_OBJECT_PATH,
  PROP_GTK_WINDOW_OBJECT_PATH,
  PROP_GTK_APP_MENU_OBJECT_PATH,
  PROP_GTK_MENUBAR_OBJECT_PATH,
  PROP_ON_ALL_WORKSPACES,
  PROP_IS_ALIVE,
  PROP_DISPLAY,
  PROP_EFFECT,
  PROP_SUSPEND_STATE,
  PROP_MAPPED,
  PROP_MAIN_MONITOR,
  PROP_TAG,
  PROP_A11Y_DBUS_NAME,
  PROP_A11Y_OBJECT_PATH,

  PROP_LAST,
};

static GParamSpec *obj_props[PROP_LAST];

enum
{
  WORKSPACE_CHANGED,
  FOCUS,
  RAISED,
  UNMANAGING,
  UNMANAGED,
  SIZE_CHANGED,
  POSITION_CHANGED,
  SHOWN,
  HIGHEST_SCALE_MONITOR_CHANGED,
  CONFIGURE,

  LAST_SIGNAL
};

static guint window_signals[LAST_SIGNAL] = { 0 };

static MetaBackend *
backend_from_window (MetaWindow *window)
{
  MetaDisplay *display = meta_window_get_display (window);
  MetaContext *context = meta_display_get_context (display);

  return meta_context_get_backend (context);
}

static void
prefs_changed_callback (MetaPreference pref,
                        gpointer       data)
{
  MetaWindow *window = data;

  if (pref == META_PREF_WORKSPACES_ONLY_ON_PRIMARY)
    {
      meta_window_on_all_workspaces_changed (window);
    }
  else if (pref == META_PREF_ATTACH_MODAL_DIALOGS &&
           window->type == META_WINDOW_MODAL_DIALOG)
    {
      window->attached = meta_window_should_attach_to_parent (window);
      meta_window_recalc_features (window);
      meta_window_queue (window, META_QUEUE_MOVE_RESIZE);
    }
  else if (pref == META_PREF_FOCUS_MODE)
    {
      meta_window_update_appears_focused (window);
    }
}

static void
meta_window_real_grab_op_began (MetaWindow *window,
                                MetaGrabOp  op)
{
}

static void
meta_window_real_grab_op_ended (MetaWindow *window,
                                MetaGrabOp  op)
{
}

static void
meta_window_real_current_workspace_changed (MetaWindow *window)
{
}

static gboolean
meta_window_real_update_struts (MetaWindow *window)
{
  return FALSE;
}

static void
meta_window_real_get_default_skip_hints (MetaWindow *window,
                                         gboolean   *skip_taskbar_out,
                                         gboolean   *skip_pager_out)
{
  *skip_taskbar_out = FALSE;
  *skip_pager_out = FALSE;
}

static pid_t
meta_window_real_get_client_pid (MetaWindow *window)
{
  return 0;
}

static MetaGravity
meta_window_real_get_gravity (MetaWindow *window)
{
  MetaWindowDrag *window_drag = NULL;

  if (window->display && window->display->compositor)
    window_drag = meta_compositor_get_current_window_drag (window->display->compositor);

  if (window_drag &&
      meta_window_drag_get_window (window_drag) == window)
    {
      MetaGrabOp grab_op;

      grab_op = meta_window_drag_get_grab_op (window_drag);

      return meta_resize_gravity_from_grab_op (grab_op);
    }

  return META_GRAVITY_NONE;
}

static const Gr8WindowTransient *
get_window_transient_state (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return &priv->transient;
}

static void
window_replace_transient_parent (MetaWindow *window,
                                 MetaWindow *parent)
{
  gr8_window_transient_replace (get_window_transient_state (window),
                                 window, parent, get_window_transient_state);
}

GPtrArray *
meta_window_get_transient_children (MetaWindow *window)
{
  return gr8_window_transient_children (get_window_transient_state (window));
}

static const char *
window_annotation (MetaWindow   *window,
                   Gr8Annotation field)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_annotations_get (&priv->annotations, field);
}

static void
meta_window_finalize (GObject *object)
{
  MetaWindow *window = META_WINDOW (object);
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  GPtrArray *transient_children;

  gr8_window_auto_maximize_reset (&priv->pending_auto_maximize);
  gr8_window_suspend_cancel (&priv->suspend);
  gr8_window_close_dialog_retire (&priv->close_dialog, FALSE);
  window_replace_transient_parent (window, NULL);
  g_clear_object (&window->cgroup_path);
  g_clear_pointer (&window->preferred_logical_monitor,
                   meta_logical_monitor_id_free);
  g_clear_object (&window->monitor);
  g_clear_object (&window->target_monitor);
  g_clear_object (&window->highest_scale_monitor);
  g_clear_object (&window->config);
  gr8_finalize_window_config_slot (&priv->config_slot);
  gr8_window_geometry_finalize (&priv->geometry_state);
  gr8_window_unconstrained_finalize (&priv->unconstrained);
  gr8_window_restore_geometry_finalize (&priv->restore_geometry);
  gr8_window_buffer_geometry_finalize (&priv->buffer_geometry);
  gr8_window_icon_geometry_finalize (&priv->icon_geometry);
  gr8_window_requested_geometry_finalize (&priv->requested_geometry);
  gr8_window_struts_finalize (&priv->struts);

  transient_children = meta_window_get_transient_children (window);
  if (transient_children)
    g_warn_if_fail (transient_children->len == 0);
  gr8_window_transient_finalize (&priv->transient);

  gr8_window_identity_metadata_finalize (&priv->identity_metadata);
  g_free (window->desc);
  gr8_window_sandboxed_id_clear (&priv->sandboxed_id);
  gr8_window_gtk_identity_clear (&priv->gtk_identity);
  g_free (window->placement.rule);
  gr8_window_annotations_retire (&priv->annotations);

  gr8_external_constraints_retire (&priv->external_constraints);

  G_OBJECT_CLASS (meta_window_parent_class)->finalize (object);
}

static void
meta_window_get_property (GObject         *object,
                          guint            prop_id,
                          GValue          *value,
                          GParamSpec      *pspec)
{
  MetaWindow *window = META_WINDOW (object);
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  MetaWindowConfig *config = window->config;

  switch (prop_id)
    {
    case PROP_TITLE:
      g_value_set_string (value, meta_window_get_title (window));
      break;
    case PROP_DECORATED:
      g_value_set_boolean (value, window->decorated);
      break;
    case PROP_FULLSCREEN:
      g_value_set_boolean (value, meta_window_is_fullscreen (window));
      break;
    case PROP_MAXIMIZED_HORIZONTALLY:
      g_value_set_boolean (value,
                           meta_window_config_is_maximized_horizontally (config));
      break;
    case PROP_MAXIMIZED_VERTICALLY:
      g_value_set_boolean (value,
                           meta_window_config_is_maximized_vertically (config));
      break;
    case PROP_MINIMIZED:
      g_value_set_boolean (value, window->minimized);
      break;
    case PROP_WINDOW_TYPE:
      g_value_set_enum (value, window->type);
      break;
    case PROP_USER_TIME:
      g_value_set_uint (value, window->net_wm_user_time);
      break;
    case PROP_DEMANDS_ATTENTION:
      g_value_set_boolean (value, window->wm_state_demands_attention);
      break;
    case PROP_URGENT:
      g_value_set_boolean (value, window->urgent);
      break;
    case PROP_SKIP_TASKBAR:
      g_value_set_boolean (value, window->skip_taskbar);
      break;
    case PROP_MUTTER_HINTS:
      g_value_set_string (value, window_annotation (window, GR8_ANNOTATION_MUTTER_HINTS));
      break;
    case PROP_APPEARS_FOCUSED:
      g_value_set_boolean (value, window->appears_focused);
      break;
    case PROP_WM_CLASS:
      g_value_set_string (value, meta_window_get_wm_class (window));
      break;
    case PROP_RESIZEABLE:
      g_value_set_boolean (value, window->has_resize_func);
      break;
    case PROP_ABOVE:
      g_value_set_boolean (value, window->wm_state_above);
      break;
    case PROP_GTK_APPLICATION_ID:
      g_value_set_string (value, meta_window_get_gtk_application_id (window));
      break;
    case PROP_GTK_UNIQUE_BUS_NAME:
      g_value_set_string (value, meta_window_get_gtk_unique_bus_name (window));
      break;
    case PROP_GTK_APPLICATION_OBJECT_PATH:
      g_value_set_string (value, meta_window_get_gtk_application_object_path (window));
      break;
    case PROP_GTK_WINDOW_OBJECT_PATH:
      g_value_set_string (value, meta_window_get_gtk_window_object_path (window));
      break;
    case PROP_GTK_APP_MENU_OBJECT_PATH:
      g_value_set_string (value, meta_window_get_gtk_app_menu_object_path (window));
      break;
    case PROP_GTK_MENUBAR_OBJECT_PATH:
      g_value_set_string (value, meta_window_get_gtk_menubar_object_path (window));
      break;
    case PROP_ON_ALL_WORKSPACES:
      g_value_set_boolean (value, window->on_all_workspaces);
      break;
    case PROP_IS_ALIVE:
      g_value_set_boolean (value, window->is_alive);
      break;
    case PROP_DISPLAY:
      g_value_set_object (value, window->display);
      break;
    case PROP_EFFECT:
      g_value_set_int (value, gr8_window_presentation_pending (&priv->presentation));
      break;
    case PROP_SUSPEND_STATE:
      g_value_set_enum (value, gr8_window_suspend_state (&priv->suspend));
      break;
    case PROP_MAPPED:
      g_value_set_boolean (value, window->mapped);
      break;
    case PROP_MAIN_MONITOR:
      g_value_set_object (value, window->monitor);
      break;
    case PROP_TAG:
      g_value_set_string (value, window_annotation (window, GR8_ANNOTATION_TAG));
      break;
    case PROP_A11Y_DBUS_NAME:
      g_value_set_string (value, window_annotation (window, GR8_ANNOTATION_A11Y_BUS_NAME));
      break;
    case PROP_A11Y_OBJECT_PATH:
      g_value_set_string (value, window_annotation (window, GR8_ANNOTATION_A11Y_OBJECT_PATH));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_window_set_property (GObject         *object,
                          guint            prop_id,
                          const GValue    *value,
                          GParamSpec      *pspec)
{
  MetaWindow *window = META_WINDOW (object);
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  switch (prop_id)
    {
    case PROP_DISPLAY:
      window->display = g_value_get_object (value);
      break;
    case PROP_EFFECT:
      gr8_window_presentation_set_pending (&priv->presentation,
                                            g_value_get_int (value));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_window_class_init (MetaWindowClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);

  object_class->constructed = meta_window_constructed;
  object_class->finalize = meta_window_finalize;

  object_class->get_property = meta_window_get_property;
  object_class->set_property = meta_window_set_property;

  klass->grab_op_began = meta_window_real_grab_op_began;
  klass->grab_op_ended = meta_window_real_grab_op_ended;
  klass->current_workspace_changed = meta_window_real_current_workspace_changed;
  klass->update_struts = meta_window_real_update_struts;
  klass->get_default_skip_hints = meta_window_real_get_default_skip_hints;
  klass->get_client_pid = meta_window_real_get_client_pid;
  klass->get_gravity = meta_window_real_get_gravity;

  obj_props[PROP_TITLE] =
    g_param_spec_string ("title", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_DECORATED] =
    g_param_spec_boolean ("decorated", NULL, NULL,
                          TRUE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_FULLSCREEN] =
    g_param_spec_boolean ("fullscreen", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_MAXIMIZED_HORIZONTALLY] =
    g_param_spec_boolean ("maximized-horizontally", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_MAXIMIZED_VERTICALLY] =
    g_param_spec_boolean ("maximized-vertically", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_MINIMIZED] =
    g_param_spec_boolean ("minimized", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_WINDOW_TYPE] =
    g_param_spec_enum ("window-type", NULL, NULL,
                       META_TYPE_WINDOW_TYPE,
                       META_WINDOW_NORMAL,
                       G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_USER_TIME] =
    g_param_spec_uint ("user-time", NULL, NULL,
                       0,
                       G_MAXUINT,
                       0,
                       G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_DEMANDS_ATTENTION] =
    g_param_spec_boolean ("demands-attention", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_URGENT] =
    g_param_spec_boolean ("urgent", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_SKIP_TASKBAR] =
    g_param_spec_boolean ("skip-taskbar", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_MUTTER_HINTS] =
    g_param_spec_string ("mutter-hints", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_APPEARS_FOCUSED] =
    g_param_spec_boolean ("appears-focused", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_RESIZEABLE] =
    g_param_spec_boolean ("resizeable", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_ABOVE] =
    g_param_spec_boolean ("above", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_WM_CLASS] =
    g_param_spec_string ("wm-class", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_GTK_APPLICATION_ID] =
    g_param_spec_string ("gtk-application-id", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_GTK_UNIQUE_BUS_NAME] =
    g_param_spec_string ("gtk-unique-bus-name", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_GTK_APPLICATION_OBJECT_PATH] =
    g_param_spec_string ("gtk-application-object-path", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_GTK_WINDOW_OBJECT_PATH] =
    g_param_spec_string ("gtk-window-object-path", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_GTK_APP_MENU_OBJECT_PATH] =
    g_param_spec_string ("gtk-app-menu-object-path", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_GTK_MENUBAR_OBJECT_PATH] =
    g_param_spec_string ("gtk-menubar-object-path", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);
  obj_props[PROP_ON_ALL_WORKSPACES] =
    g_param_spec_boolean ("on-all-workspaces", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  obj_props[PROP_IS_ALIVE] =
    g_param_spec_boolean ("is-alive", NULL, NULL,
                          TRUE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  obj_props[PROP_DISPLAY] =
    g_param_spec_object ("display", NULL, NULL,
                         META_TYPE_DISPLAY,
                         G_PARAM_CONSTRUCT_ONLY | G_PARAM_READWRITE | G_PARAM_STATIC_NAME);

  obj_props[PROP_EFFECT] =
    g_param_spec_int ("effect", NULL, NULL,
                      META_COMP_EFFECT_CREATE,
                      META_COMP_EFFECT_NONE,
                      META_COMP_EFFECT_NONE,
                      G_PARAM_CONSTRUCT_ONLY | G_PARAM_READWRITE | G_PARAM_STATIC_NAME);

  obj_props[PROP_SUSPEND_STATE] =
    g_param_spec_enum ("suspend-state", NULL, NULL,
                       META_TYPE_WINDOW_SUSPEND_STATE,
                       META_WINDOW_SUSPEND_STATE_ACTIVE,
                       G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  obj_props[PROP_MAPPED] =
    g_param_spec_boolean ("mapped", NULL, NULL,
                          FALSE,
                          G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  obj_props[PROP_MAIN_MONITOR] =
    g_param_spec_object ("main-monitor", NULL, NULL,
                         META_TYPE_LOGICAL_MONITOR,
                         G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  obj_props[PROP_TAG] =
    g_param_spec_string ("tag", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_EXPLICIT_NOTIFY |
                         G_PARAM_STATIC_STRINGS);

  obj_props[PROP_A11Y_DBUS_NAME] =
    g_param_spec_string ("a11y-dbus-name", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_EXPLICIT_NOTIFY |
                         G_PARAM_STATIC_STRINGS);

  obj_props[PROP_A11Y_OBJECT_PATH] =
    g_param_spec_string ("a11y-object-path", NULL, NULL,
                         NULL,
                         G_PARAM_READABLE | G_PARAM_EXPLICIT_NOTIFY |
                         G_PARAM_STATIC_STRINGS);

  g_object_class_install_properties (object_class, PROP_LAST, obj_props);

  window_signals[WORKSPACE_CHANGED] =
    g_signal_new ("workspace-changed",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  window_signals[FOCUS] =
    g_signal_new ("focus",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  window_signals[RAISED] =
    g_signal_new ("raised",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  window_signals[UNMANAGING] =
    g_signal_new ("unmanaging",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  window_signals[UNMANAGED] =
    g_signal_new ("unmanaged",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  /**
   * MetaWindow::position-changed:
   * @window: a #MetaWindow
   *
   * This is emitted when the position of a window might
   * have changed.
   *
   * Specifically, this is emitted when the position of
   * the toplevel window has changed, or when the position
   * of the client window has changed.
   */
  window_signals[POSITION_CHANGED] =
    g_signal_new ("position-changed",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  /**
   * MetaWindow::shown:
   * @window: a #MetaWindow
   *
   * This is emitted after a window has been shown.
   */
  window_signals[SHOWN] =
    g_signal_new ("shown",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  /**
   * MetaWindow::size-changed:
   * @window: a #MetaWindow
   *
   * This is emitted when the size of a window might
   * have changed.
   *
   * Specifically, this is emitted when the size of
   * the toplevel window has changed, or when the
   * size of the client window has changed.
   */
  window_signals[SIZE_CHANGED] =
    g_signal_new ("size-changed",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  /**
   * MetaWindow::highest-scale-monitor-changed:
   * @window: a #MetaWindow
   *
   * This is emitted when the monitor with the highest scale
   * intersecting the window changes.
   */
  window_signals[HIGHEST_SCALE_MONITOR_CHANGED] =
    g_signal_new ("highest-scale-monitor-changed",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  /**
   * MetaWindow::configure:
   * @window: a #MetaWindow
   * @window_config: a #MetaWindowConfig
   */
  window_signals[CONFIGURE] =
    g_signal_new ("configure",
                  G_TYPE_FROM_CLASS (object_class),
                  G_SIGNAL_RUN_LAST,
                  0,
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 1,
                  META_TYPE_WINDOW_CONFIG);
}

static void
meta_window_init (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_init_window_config_slot (&priv->config_slot);
  gr8_window_geometry_init (&priv->geometry_state);
  gr8_window_unconstrained_init (&priv->unconstrained);
  gr8_window_restore_geometry_init (&priv->restore_geometry);
  gr8_window_buffer_geometry_init (&priv->buffer_geometry);
  gr8_window_icon_geometry_init (&priv->icon_geometry);
  gr8_window_mapped_inhibition_init (&priv->mapped_inhibition);
  gr8_window_requested_geometry_init (&priv->requested_geometry);
  gr8_window_auto_maximize_init (&priv->pending_auto_maximize);
  gr8_window_suspend_init (&priv->suspend);
  gr8_window_edge_constraints_init (&priv->edge_constraints);
  gr8_window_frame_extents_init (&priv->frame_extents);
  gr8_window_queue_init (&priv->queue);
  gr8_window_presentation_init (&priv->presentation);
  gr8_window_first_show_init (&priv->first_show);
  G_STATIC_ASSERT (META_WINDOW_GTK_N_FIELDS == 6);
  gr8_window_gtk_identity_init (&priv->gtk_identity);
  gr8_window_sandboxed_id_init (&priv->sandboxed_id);
  G_STATIC_ASSERT (META_CLOSE_DIALOG_RESPONSE_FORCE_CLOSE == 1);
  gr8_window_close_dialog_init (&priv->close_dialog, window,
                                &close_dialog_services);
  gr8_window_identity_metadata_init (&priv->identity_metadata);
  gr8_window_frame_transitions_init (&priv->frame_transitions);
  gr8_window_struts_init (&priv->struts);
  gr8_window_transient_init (&priv->transient);
  gr8_window_annotations_init (&priv->annotations);
  window->stamp = gr8_window_stamp_allocate ();
  meta_prefs_add_listener (prefs_changed_callback, window);
  window->is_alive = TRUE;
  gr8_external_constraints_init (&priv->external_constraints);
}

static gboolean
is_desktop_or_dock_foreach (MetaWindow *window,
                            void       *data)
{
  gboolean *result = data;

  *result =
    window->type == META_WINDOW_DESKTOP ||
    window->type == META_WINDOW_DOCK ||
    window->skip_from_window_list;
  if (*result)
    return FALSE; /* stop as soon as we find one */
  else
    return TRUE;
}

/* window is the window that's newly mapped provoking
 * the possible change
 */
static void
maybe_leave_show_desktop_mode (MetaWindow *window)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;
  gboolean is_desktop_or_dock;

  if (!meta_workspace_manager_get_active_workspace (workspace_manager)->showing_desktop)
    return;

  /* If the window is a transient for the dock or desktop, don't
   * leave show desktop mode when the window opens. That's
   * so you can e.g. hide all windows, manipulate a file on
   * the desktop via a dialog, then unshow windows again.
   */
  is_desktop_or_dock = FALSE;
  is_desktop_or_dock_foreach (window,
                              &is_desktop_or_dock);

  meta_window_foreach_ancestor (window, is_desktop_or_dock_foreach,
                                &is_desktop_or_dock);

  if (!is_desktop_or_dock)
    {
      meta_workspace_manager_minimize_all_on_active_workspace_except (workspace_manager,
                                                                      window);
      meta_workspace_manager_unshow_desktop (workspace_manager);
    }
}

gboolean
meta_window_should_attach_to_parent (MetaWindow *window)
{
  MetaWindow *parent;

  if (!meta_prefs_get_attach_modal_dialogs () ||
      window->type != META_WINDOW_MODAL_DIALOG)
    return FALSE;

  parent = meta_window_get_transient_for (window);
  if (!parent)
    return FALSE;

  switch (parent->type)
    {
    case META_WINDOW_NORMAL:
    case META_WINDOW_DIALOG:
    case META_WINDOW_MODAL_DIALOG:
      return TRUE;

    default:
      return FALSE;
    }
}

static gboolean
client_window_should_be_mapped (MetaWindow *window)
{
  if (window->client_type == META_WINDOW_CLIENT_TYPE_WAYLAND)
    {
      MetaWaylandSurface *surface = meta_window_get_wayland_surface (window);
      if (!meta_wayland_surface_get_buffer (surface))
        return FALSE;
    }

#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11 &&
      window->decorated && !meta_window_x11_is_ssd (window))
    return FALSE;
#endif

  return TRUE;
}

static void
sync_client_window_mapped (MetaWindow *window)
{
  gboolean should_be_mapped = client_window_should_be_mapped (window);

  g_return_if_fail (!window->override_redirect);

  if (window->mapped == should_be_mapped)
    return;

  window->mapped = should_be_mapped;
  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_MAPPED]);
}

static gboolean
read_flatpak_identity (uint32_t pid,
                       char   **id)
{
  g_autoptr (GKeyFile) key_file = NULL;
  g_autofree char *info_filename = NULL;

  key_file = g_key_file_new ();
  info_filename = g_strdup_printf ("/proc/%u/root/.flatpak-info", pid);

  if (!g_key_file_load_from_file (key_file, info_filename,
                                  G_KEY_FILE_NONE, NULL))
    return FALSE;

  *id = g_key_file_get_string (key_file, "Application", "name", NULL);

  return TRUE;
}

static void
read_snap_security_label (uint32_t              pid,
                          const Gr8SandboxedId *owner,
                          Gr8ParseSnapLabel     parse)
{
  g_autofree char *security_label_filename = NULL;
  g_autofree char *security_label_contents = NULL;
  gsize security_label_contents_size = 0;

  security_label_filename = g_strdup_printf ("/proc/%u/attr/current", pid);

  if (!g_file_get_contents (security_label_filename,
                            &security_label_contents,
                            &security_label_contents_size,
                            NULL))
    return;

  parse (owner, security_label_contents, security_label_contents_size);
}

static void
meta_window_update_sandboxed_app_id (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  static const Gr8SandboxedIdServices services = {
    .read_pid = meta_window_get_pid,
    .read_flatpak = read_flatpak_identity,
    .read_snap = read_snap_security_label,
  };

  gr8_window_sandboxed_id_resolve (&priv->sandboxed_id, window, &services);
}

static void
meta_window_update_desc (MetaWindow *window)
{
  const char *title = meta_window_get_title (window);

  g_clear_pointer (&window->desc, g_free);

#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    {
      window->desc = g_strdup_printf ("0x%lx (%s)",
                                      meta_window_x11_get_xwindow (window),
                                      title ? title : "[untitled]");
    }
  else
#endif
    {
      guint64 small_stamp = window->stamp - G_GUINT64_CONSTANT (0x100000000);

      window->desc = g_strdup_printf ("W%" G_GUINT64_FORMAT " (%s)", small_stamp,
                                      title ? title : "[untitled]");
    }
}

static void
meta_window_main_monitor_changed (MetaWindow               *window,
                                  const MetaLogicalMonitor *old)
{
  META_WINDOW_GET_CLASS (window)->main_monitor_changed (window, old);

  if (old)
    g_signal_emit_by_name (window->display, "window-left-monitor",
                           old->number, window);
  if (window->monitor)
    g_signal_emit_by_name (window->display, "window-entered-monitor",
                           window->monitor->number, window);

  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_MAIN_MONITOR]);
}

MetaLogicalMonitor *
meta_window_find_monitor_from_frame_rect (MetaWindow *window)
{
  MetaBackend *backend = backend_from_window (window);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MtkRectangle window_rect;

  meta_window_get_frame_rect (window, &window_rect);
  return meta_monitor_manager_get_logical_monitor_from_rect (monitor_manager,
                                                             &window_rect);
}

static MetaLogicalMonitor *
meta_window_find_highest_scale_monitor_from_frame_rect (MetaWindow *window)
{
  MetaBackend *backend = backend_from_window (window);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MtkRectangle window_rect;

  meta_window_get_frame_rect (window, &window_rect);
  return meta_monitor_manager_get_highest_scale_monitor_from_rect (monitor_manager,
                                                                   &window_rect);
}

static void
meta_window_manage (MetaWindow *window)
{
  COGL_TRACE_BEGIN_SCOPED (MetaWindowManage,
                           "Meta::Window::manage()");

  META_WINDOW_GET_CLASS (window)->manage (window);
}

typedef enum
{
  GR8_CONSTRUCT_IS_STACKABLE,
  GR8_CONSTRUCT_FACTS,
  GR8_CONSTRUCT_ADD_STACK,
  GR8_CONSTRUCT_OVERRIDE_LAYER,
  GR8_CONSTRUCT_PROTOCOL_STATE,
  GR8_CONSTRUCT_ADD_COMPOSITOR,
  GR8_CONSTRUCT_THAW_STACK,
  GR8_CONSTRUCT_QUEUE_STACK_SYNC,
  GR8_CONSTRUCT_LEAVE_SHOW_DESKTOP,
  GR8_CONSTRUCT_QUEUE_VISIBILITY,
  GR8_CONSTRUCT_UNMINIMIZE,
  GR8_CONSTRUCT_FINISH,
} Gr8ConstructionEffect;

enum
{
  GR8_CONSTRUCT_OVERRIDE = 1 << 0,
  GR8_CONSTRUCT_DISPLAY_OPENING = 1 << 1,
  GR8_CONSTRUCT_INITIALLY_ICONIC = 1 << 2,
};

typedef struct
{
  MetaWindow *window;
  MetaDisplay *display;
} Gr8Construction;

__attribute__ ((visibility ("hidden")))
void gr8_window_finish_construction (const Gr8WindowPresentation *presentation,
                                     Gr8Construction             *construction,
                                     guint (* apply) (Gr8Construction *,
                                                      Gr8ConstructionEffect));

static guint
apply_window_construction (Gr8Construction       *construction,
                           Gr8ConstructionEffect  effect)
{
  MetaWindow *window = construction->window;
  MetaDisplay *display = construction->display;

  switch (effect)
    {
    case GR8_CONSTRUCT_IS_STACKABLE:
      return meta_window_is_stackable (window);
    case GR8_CONSTRUCT_FACTS:
      return (window->override_redirect ? GR8_CONSTRUCT_OVERRIDE : 0) |
             (display->display_opening ? GR8_CONSTRUCT_DISPLAY_OPENING : 0) |
             (window->initially_iconic ? GR8_CONSTRUCT_INITIALLY_ICONIC : 0);
    case GR8_CONSTRUCT_ADD_STACK:
      meta_stack_add (display->stack, window);
      break;
    case GR8_CONSTRUCT_OVERRIDE_LAYER:
      window->layer = META_LAYER_OVERRIDE_REDIRECT;
      break;
    case GR8_CONSTRUCT_PROTOCOL_STATE:
      set_wm_state (window);
      set_net_wm_state (window);
      break;
    case GR8_CONSTRUCT_ADD_COMPOSITOR:
      meta_compositor_add_window (display->compositor, window);
      break;
    case GR8_CONSTRUCT_THAW_STACK:
      meta_stack_thaw (display->stack);
      break;
    case GR8_CONSTRUCT_QUEUE_STACK_SYNC:
      /* An undecorated window already in place may not have queued a sync. */
      meta_stack_tracker_queue_sync_stack (display->stack_tracker);
      break;
    case GR8_CONSTRUCT_LEAVE_SHOW_DESKTOP:
      maybe_leave_show_desktop_mode (window);
      break;
    case GR8_CONSTRUCT_QUEUE_VISIBILITY:
      meta_window_queue (window, META_QUEUE_CALC_SHOWING);
      /* A transient can already exist when its parent is managed. */
      meta_window_foreach_transient (window, queue_calc_showing_func, NULL);
      break;
    case GR8_CONSTRUCT_UNMINIMIZE:
      unminimize_window_and_all_transient_parents (window);
      break;
    case GR8_CONSTRUCT_FINISH:
      window->constructing = FALSE;
      break;
    }

  return 0;
}

static void
finish_window_construction (MetaWindow  *window,
                            MetaDisplay *display)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  g_autoptr (GObject) hold_display = g_object_ref (G_OBJECT (display));
  Gr8Construction construction = { window, META_DISPLAY (hold_display) };

  gr8_window_finish_construction (&priv->presentation, &construction,
                                   apply_window_construction);
}

static void
meta_window_constructed (GObject *object)
{
  MetaWindow *window = META_WINDOW (object);
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  MetaDisplay *display = window->display;
  MetaContext *context = meta_display_get_context (display);
  MetaBackend *backend = meta_context_get_backend (context);
  MetaWorkspaceManager *workspace_manager = display->workspace_manager;
  MtkRectangle frame_rect;
  MetaLogicalMonitor *main_monitor;
  MetaLogicalMonitor *highest_scale_monitor;

  G_OBJECT_CLASS (meta_window_parent_class)->constructed (object);

  COGL_TRACE_BEGIN_SCOPED (MetaWindowSharedInit,
                           "Meta::Window::constructed()");

  window->constructing = TRUE;

  meta_display_register_stamp (display, window->stamp, window);

  window->workspace = NULL;

  meta_window_update_sandboxed_app_id (window);
  meta_window_update_desc (window);

  /* avoid tons of stack updates */
  meta_stack_freeze (display->stack);

  /* initialize the remaining size_hints as if size_hints.flags were zero */
  meta_window_set_normal_hints (window, NULL);

  frame_rect = meta_window_config_get_rect (window->config);
  meta_window_update_unconstrained_rect (window, frame_rect);

  window->has_focus = FALSE;
  window->attached_focus_window = NULL;

  window->minimize_after_placement = FALSE;
  meta_window_config_set_is_fullscreen (window->config, FALSE);
  window->require_fully_onscreen = TRUE;
  window->require_on_single_monitor = TRUE;
  window->require_titlebar_visible = TRUE;
  window->on_all_workspaces = FALSE;
  window->on_all_workspaces_requested = FALSE;
  window->initially_iconic = FALSE;
  meta_window_set_minimized_state (window, FALSE);
  window->iconic = FALSE;
  /* if already mapped, no need to worry about focus-on-first-time-showing */
  gr8_window_first_show_prepare (&priv->first_show, window->mapped);
  /* if already mapped we don't want to do the placement thing;
   * override-redirect windows are placed by the app */
  window->placed = ((window->mapped && !window->hidden) || window->override_redirect);
  window->unmanaging = FALSE;
  window->withdrawn = FALSE;
  window->net_wm_user_time_set = FALSE;
  window->input = TRUE;


  window->mwm_decorated = TRUE;
  window->mwm_border_only = FALSE;
  window->mwm_has_close_func = TRUE;
  window->mwm_has_minimize_func = TRUE;
  window->mwm_has_maximize_func = TRUE;
  window->mwm_has_move_func = TRUE;
  window->mwm_has_resize_func = TRUE;

  window->has_close_func = TRUE;
  window->has_minimize_func = TRUE;
  window->has_maximize_func = TRUE;
  window->has_move_func = TRUE;
  window->has_resize_func = TRUE;

  window->has_fullscreen_func = TRUE;

  window->always_sticky = FALSE;

  window->skip_taskbar = FALSE;
  window->skip_pager = FALSE;
  window->skip_from_window_list = FALSE;
  window->wm_state_above = FALSE;
  window->wm_state_below = FALSE;
  window->wm_state_demands_attention = FALSE;

  window->client_pid = 0;

  window->has_valid_cgroup = TRUE;
  window->cgroup_path = NULL;

  window->type = META_WINDOW_NORMAL;

  window->layer = META_LAYER_LAST; /* invalid value */
  window->stack_position = -1;

  window->compositor_private = NULL;

  if (frame_rect.width > 0 && frame_rect.height > 0 &&
      (meta_window_get_normal_hints (window).flags & META_SIZE_HINTS_USER_POSITION))
    {
      main_monitor = meta_window_find_monitor_from_frame_rect (window);
      highest_scale_monitor =
        meta_window_find_highest_scale_monitor_from_frame_rect (window);
    }
  else
    {
      main_monitor = meta_backend_get_current_logical_monitor (backend);
      highest_scale_monitor = main_monitor;
    }
  g_set_object (&window->monitor, main_monitor);
  g_set_object (&window->target_monitor, main_monitor);
  g_set_object (&window->highest_scale_monitor, highest_scale_monitor);

  if (window->monitor)
    {
      window->preferred_logical_monitor =
        meta_logical_monitor_dup_id (window->monitor);
    }

  /* Assign this #MetaWindow a sequence number which can be used
   * for sorting.
   */
  window->stable_sequence = meta_display_allocate_window_sequence (display);

  window->opacity = 0xFF;

  if (window->override_redirect)
    {
      window->decorated = FALSE;
      window->always_sticky = TRUE;
      window->has_close_func = FALSE;
      window->has_move_func = FALSE;
      window->has_resize_func = FALSE;
    }

  window->id = meta_display_generate_window_id (display);

  meta_window_manage (window);

  if (window->initially_iconic)
    {
      /* WM_HINTS said minimized */
      meta_window_set_minimized_state (window, TRUE);
      meta_topic (META_DEBUG_WINDOW_STATE,
                  "Window %s asked to start out minimized", window->desc);
    }

  /* Apply any window attributes such as initial workspace
   * based on startup notification
   */
  meta_display_apply_startup_properties (display, window);

  /* Try to get a "launch timestamp" for the window.  If the window is
   * a transient, we'd like to be able to get a last-usage timestamp
   * from the parent window.  If the window has no parent, there isn't
   * much we can do...except record the current time so that any children
   * can use this time as a fallback.
   */
  if (!window->override_redirect && !window->net_wm_user_time_set)
    {
      MetaWindowStartupTime startup = meta_window_get_startup_time (window);
      MetaWindow *parent = meta_window_get_transient_for (window);

      /* First, maybe the app was launched with startup notification using an
       * obsolete version of the spec; use that timestamp if it exists.
       */
      if (startup.present)
        {
          /* NOTE: Do NOT toggle net_wm_user_time_set to true; this is just
           * being recorded as a fallback for potential transients
           */
          window->net_wm_user_time = startup.value;
        }
      else if (parent)
        {
          meta_window_set_user_time (window, parent->net_wm_user_time);
        }
      else
        {
          /* NOTE: Do NOT toggle net_wm_user_time_set to true; this is just
           * being recorded as a fallback for potential transients
           */
          window->net_wm_user_time =
            meta_display_get_current_time_roundtrip (display);
        }
    }

  window->attached = meta_window_should_attach_to_parent (window);
  if (window->attached)
    meta_window_recalc_features (window);

  assign_initial_workspace (window, workspace_manager);

  meta_window_main_monitor_changed (window, NULL);

  finish_window_construction (window, display);
}

static gboolean
meta_window_initable_init (GInitable     *initable,
                           GCancellable  *cancellable,
                           GError       **error)
{
  return TRUE;
}

static void
initable_iface_init (GInitableIface *initable_iface)
{
  initable_iface->init = meta_window_initable_init;
}

static gboolean
detach_foreach_func (MetaWindow *window,
                     void       *data)
{
  GList **children = data;
  MetaWindow *parent = meta_window_get_transient_for (window);

  if (window->attached && parent && parent->unmanaging)
    *children = g_list_prepend (*children, g_object_ref (window));

  return TRUE;
}

typedef enum
{
  GR8_UNMANAGE_CLAIM,
  GR8_UNMANAGE_ANNOUNCE,
  GR8_UNMANAGE_RETIRE_PRESENTATION,
  GR8_UNMANAGE_DETACH_DIALOGS,
  GR8_UNMANAGE_PREPARE_FOCUS,
  GR8_UNMANAGE_CLEAR_FOCUS_APPEARANCE,
  GR8_UNMANAGE_TRANSFER_FOCUS,
  GR8_UNMANAGE_REPORT_NO_FOCUS,
  GR8_UNMANAGE_RETIRE_PLACEMENT,
  GR8_UNMANAGE_RETIRE_BACKEND,
  GR8_UNMANAGE_COMPLETE,
  GR8_UNMANAGE_RELEASE,
} Gr8WindowUnmanageStep;

enum
{
  GR8_UNMANAGE_HAS_FOCUS = 1 << 0,
  GR8_UNMANAGE_APPEARS_FOCUSED = 1 << 1,
};

typedef struct
{
  MetaWindow *window;
  MetaDisplay *display;
  MetaWorkspaceManager *workspace_manager;
  guint32 timestamp;
} Gr8WindowUnmanage;

__attribute__ ((visibility ("hidden")))
void gr8_window_unmanage (Gr8WindowUnmanage *context,
                           guint (* apply) (Gr8WindowUnmanage *, Gr8WindowUnmanageStep));

static void
detach_attached_dialogs (MetaWindow *window,
                         guint32     timestamp)
{
  GList *children = NULL;

  /* A previous child's effects can close or reparent a later child. */
  meta_window_foreach_transient (window, detach_foreach_func, &children);
  while (children)
    {
      g_autoptr (MetaWindow) child = children->data;
      MetaWindow *parent = meta_window_get_transient_for (child);

      children = g_list_delete_link (children, children);
      if (!child->unmanaging && child->attached && parent && parent->unmanaging)
        meta_window_unmanage (child, timestamp);
    }
}

static guint
prepare_unmanage_focus (MetaWindow  *window,
                         MetaDisplay *display)
{
  /* Restore the requested workspace scope for a replacement window manager. */
  if (meta_prefs_get_workspaces_only_on_primary ())
    meta_window_on_all_workspaces_changed (window);

#ifdef HAVE_XWAYLAND
  if (meta_window_is_fullscreen (window))
    {
      /* A fullscreen window can raise the other members of its X11 group. */
      meta_stack_freeze (display->stack);
      if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
        {
          MetaGroup *group = meta_window_x11_get_group (window);
          if (group)
            meta_group_update_layers (group);
        }
      meta_stack_thaw (display->stack);
    }
#endif

  meta_display_remove_pending_pings_for_window (display, window);

#ifdef HAVE_XWAYLAND
  /* The unmanaging latch prevents the window from rejoining its group. */
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    meta_window_x11_shutdown_group (window);
#endif

  return (window->has_focus ? GR8_UNMANAGE_HAS_FOCUS : 0) |
         (window->appears_focused ? GR8_UNMANAGE_APPEARS_FOCUSED : 0);
}

static void
retire_window_placement (MetaWindow           *window,
                         MetaWorkspaceManager *workspace_manager)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  g_assert (meta_display_get_focus_window (window->display) != window);

  if (gr8_window_struts_clear (&priv->struts))
    {
      meta_topic (META_DEBUG_WORKAREA,
                  "Unmanaging window %s which has struts, so invalidating work areas",
                  window->desc);
      invalidate_work_areas (window);
    }

  if (meta_window_config_is_any_maximized (window->config))
    unmaximize_window_before_freeing (window);

  meta_window_unqueue (window, META_QUEUE_CALC_SHOWING | META_QUEUE_MOVE_RESIZE);
  set_workspace_state (window, FALSE, NULL);

  g_assert (window->workspace == NULL);

#ifndef G_DISABLE_ASSERT
  for (GList *l = meta_workspace_manager_get_workspaces (workspace_manager); l; l = l->next)
    g_assert (!meta_workspace_contains_window (l->data, window));
#endif

  if (window->monitor)
    {
      g_autoptr (MetaLogicalMonitor) old = g_steal_pointer (&window->monitor);

      meta_window_main_monitor_changed (window, old);
    }
}

static guint
apply_window_unmanage (Gr8WindowUnmanage     *context,
                        Gr8WindowUnmanageStep  step)
{
  MetaWindow *window = context->window;
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  MetaDisplay *display = context->display;

  switch (step)
    {
    case GR8_UNMANAGE_CLAIM:
      if (window->unmanaging)
        return FALSE;

      /* A diagnostic handler can reenter teardown before UNMANAGING. */
      window->unmanaging = TRUE;
      context->display = g_object_ref (window->display);
      context->workspace_manager = g_object_ref (context->display->workspace_manager);
      meta_topic (META_DEBUG_WINDOW_STATE, "Unmanaging %s", window->desc);
      reset_pending_auto_maximize (window);
      gr8_window_suspend_cancel (&priv->suspend);
      gr8_window_close_dialog_cancel_retry (&priv->close_dialog);
      return TRUE;

    case GR8_UNMANAGE_ANNOUNCE:
      g_signal_emit (window, window_signals[UNMANAGING], 0);
      gr8_window_close_dialog_retire (&priv->close_dialog, TRUE);
      break;

    case GR8_UNMANAGE_RETIRE_PRESENTATION:
      window_publish_to_compositor (window, GR8_PRESENT_DESTROY);
      meta_compositor_remove_window (display->compositor, window);
      gr8_window_presentation_set_registered (&priv->presentation, FALSE);
      meta_display_unregister_stamp (display, window->stamp);
      return meta_prefs_get_attach_modal_dialogs ();

    case GR8_UNMANAGE_DETACH_DIALOGS:
      detach_attached_dialogs (window, context->timestamp);
      break;

    case GR8_UNMANAGE_PREPARE_FOCUS:
      return prepare_unmanage_focus (window, display);

    case GR8_UNMANAGE_CLEAR_FOCUS_APPEARANCE:
      meta_window_propagate_focus_appearance (window, FALSE);
      return window->has_focus ? GR8_UNMANAGE_HAS_FOCUS : 0;

    case GR8_UNMANAGE_TRANSFER_FOCUS:
      /* Focus before backend unmap so a later EnterNotify has the final say. */
      meta_topic (META_DEBUG_FOCUS,
                  "Focusing default window since we're unmanaging %s",
                  window->desc);
      meta_workspace_focus_default_window (meta_workspace_manager_get_active_workspace (context->workspace_manager),
                                           window, context->timestamp);
      break;

    case GR8_UNMANAGE_REPORT_NO_FOCUS:
      meta_topic (META_DEBUG_FOCUS,
                  "Unmanaging window %s which doesn't currently have focus",
                  window->desc);
      break;

    case GR8_UNMANAGE_RETIRE_PLACEMENT:
      retire_window_placement (window, context->workspace_manager);
      break;

    case GR8_UNMANAGE_RETIRE_BACKEND:
      if (meta_window_is_in_stack (window))
        meta_stack_remove (display->stack, window);

      /* Withdrawal changes the compositor's stack even without an X restack. */
      meta_stack_tracker_queue_sync_stack (display->stack_tracker);
      if (meta_display_is_autoraise_target (display, window))
        meta_display_remove_autoraise_callback (display);

      META_WINDOW_GET_CLASS (window)->unmanage (window);
      break;

    case GR8_UNMANAGE_COMPLETE:
      meta_prefs_remove_listener (prefs_changed_callback, window);
      meta_display_queue_check_fullscreen (display);
      g_signal_emit (window, window_signals[UNMANAGED], 0);
      window_replace_transient_parent (window, NULL);
      break;

    case GR8_UNMANAGE_RELEASE:
      g_object_unref (window);
      break;
    }

  return 0;
}

void
meta_window_unmanage (MetaWindow *window,
                      guint32     timestamp)
{
  Gr8WindowUnmanage context = { .window = window, .timestamp = timestamp };

  gr8_window_unmanage (&context, apply_window_unmanage);
  g_clear_object (&context.workspace_manager);
  g_clear_object (&context.display);
}

static void
set_wm_state (MetaWindow *window)
{
#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    meta_window_x11_set_wm_state (window);
#endif
}

static void
set_net_wm_state (MetaWindow *window)
{
#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    meta_window_x11_set_net_wm_state (window);
#endif
}

static void
set_allowed_actions_hint (MetaWindow *window)
{
#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    meta_window_x11_set_allowed_actions_hint (window);
#endif
}

/**
 * meta_window_located_on_workspace:
 * @window: a #MetaWindow
 * @workspace: a #MetaWorkspace
 *
 * Returns: whether @window is displayed on @workspace, or whether it
 * will be displayed on all workspaces.
 */
gboolean
meta_window_located_on_workspace (MetaWindow    *window,
                                  MetaWorkspace *workspace)
{
  return (window->on_all_workspaces) || (window->workspace == workspace);
}

static gboolean
is_minimized_foreach (MetaWindow *window,
                      void       *data)
{
  gboolean *result = data;

  *result = window->minimized;
  if (*result)
    return FALSE; /* stop as soon as we find one */
  else
    return TRUE;
}

static gboolean
ancestor_is_minimized (MetaWindow *window)
{
  gboolean is_minimized;

  is_minimized = FALSE;

  meta_window_foreach_ancestor (window, is_minimized_foreach, &is_minimized);

  return is_minimized;
}

static gboolean window_has_buffer (MetaWindow *window);

static guint
window_observe_visibility (MetaWindow         *window,
                           Gr8VisibilityQuery  query)
{
  switch (query)
    {
    case GR8_VISIBILITY_DESKTOP_STATE:
      {
        MetaWorkspace *workspace;
        gboolean is_desktop_or_dock = FALSE;
        guint state = 0;

        is_desktop_or_dock_foreach (window, &is_desktop_or_dock);
        meta_window_foreach_ancestor (window, is_desktop_or_dock_foreach,
                                      &is_desktop_or_dock);
        workspace = meta_window_get_workspace (window);
        if (workspace && workspace->showing_desktop)
          state |= GR8_VISIBILITY_SHOWING_DESKTOP;
        if (is_desktop_or_dock)
          state |= GR8_VISIBILITY_DESKTOP_ROLE;
        return state;
      }
    case GR8_VISIBILITY_NOTIFY_SHOW_DESKTOP:
      meta_topic (META_DEBUG_WINDOW_STATE,
                  "We're showing the desktop on the workspace(s) that window "
                  "%s is on", window->desc);
      return 0;
    case GR8_VISIBILITY_ANCESTOR_MINIMIZED:
      return ancestor_is_minimized (window);
    case GR8_VISIBILITY_WAYLAND_BUFFER:
      return window_has_buffer (window);
    case GR8_VISIBILITY_X11_FRAME:
#ifdef HAVE_XWAYLAND
      return meta_window_x11_is_ssd (window);
#else
      return TRUE;
#endif
    }

  g_assert_not_reached ();
}

/**
 * meta_window_showing_on_its_workspace:
 * @window: A #MetaWindow
 *
 * Returns: %TRUE if window would be visible, if its workspace was current
 */
gboolean
meta_window_showing_on_its_workspace (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_showing_on_workspace (
    window, window->minimized,
    gr8_window_mapped_inhibition_blocked (&priv->mapped_inhibition),
    window_observe_visibility);
}

static gboolean
window_has_buffer (MetaWindow *window)
{
  MetaWaylandSurface *surface = meta_window_get_wayland_surface (window);
  if (!surface || !meta_wayland_surface_get_buffer (surface))
    return FALSE;

  return TRUE;
}

int
meta_window_frame_transition (MetaWindow                 *window,
                              MetaWindowFrameTransition  transition)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_frame_transition (&priv->frame_transitions, transition);
}

static gboolean
should_show_be_postponed (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_auto_maximize_postpones_showing (
    &priv->pending_auto_maximize,
    meta_window_frame_transition (window, META_WINDOW_FRAME_REPARENT_PENDING));
}

static gboolean
meta_window_is_showable (MetaWindow *window)
{
  G_STATIC_ASSERT (META_WINDOW_CLIENT_TYPE_WAYLAND == 0 &&
                   META_WINDOW_CLIENT_TYPE_X11 == 1);
  return gr8_window_can_show (window, should_show_be_postponed (window),
                              window->client_type, window->decorated,
                              window_observe_visibility);
}

/**
 * meta_window_should_show_on_workspace:
 *
 * Tells whether a window should be showing on the passed workspace, without
 * taking into account whether it can immediately be shown. Whether it can be
 * shown or not depends on what windowing system it was created from.
 *
 * Returns: %TRUE if the window should show.
 */
static gboolean
meta_window_should_show_on_workspace (MetaWindow    *window,
                                      MetaWorkspace *workspace)
{
  return (meta_window_located_on_workspace (window, workspace) &&
          meta_window_showing_on_its_workspace (window));
}

/**
 * meta_window_should_show:
 *
 * Tells whether a window should be showing on the current workspace, without
 * taking into account whether it can immediately be shown. Whether it can be
 * shown or not depends on what windowing system it was created from.
 *
 * Returns: %TRUE if the window should show.
 */
gboolean
meta_window_should_show (MetaWindow *window)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;
  MetaWorkspace *active_workspace = meta_workspace_manager_get_active_workspace (workspace_manager);

  return meta_window_should_show_on_workspace (window, active_workspace);
}

/**
 * meta_window_should_be_showing_on_workspace:
 *
 * Tells whether a window should be showing on the passed workspace, while
 * taking whether it can be immediately be shown. Whether it can be shown or
 * not depends on what windowing system it was created from.
 *
 * Returns: %TRUE if the window should and can be shown.
 */
gboolean
meta_window_should_be_showing_on_workspace (MetaWindow    *window,
                                            MetaWorkspace *workspace)
{
  if (!meta_window_is_showable (window))
    return FALSE;

  return meta_window_should_show_on_workspace (window, workspace);
}

/**
 * meta_window_should_be_showing:
 *
 * Tells whether a window should be showing on the current workspace, while
 * taking whether it can be immediately be shown. Whether it can be shown or
 * not depends on what windowing system it was created from.
 *
 * Returns: %TRUE if the window should and can be shown.
 */
gboolean
meta_window_should_be_showing (MetaWindow *window)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;
  MetaWorkspace *active_workspace = meta_workspace_manager_get_active_workspace (workspace_manager);

  return meta_window_should_be_showing_on_workspace (window, active_workspace);
}

void
meta_window_clear_queued (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_queue_complete_showing (&priv->queue);
}

static void
meta_window_unqueue (MetaWindow    *window,
                     MetaQueueType  queue_types)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_queue_remove (&priv->queue, window->display, window,
                            queue_types, meta_display_unqueue_window);
}

static void
meta_window_flush_calc_showing (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_queue_flush_showing (&priv->queue, window->display, window,
                                   meta_display_flush_queued_window);
}

void
meta_window_queue (MetaWindow   *window,
                   MetaQueueType queue_types)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  g_return_if_fail (!window->override_redirect ||
                    (queue_types & META_QUEUE_MOVE_RESIZE) == 0);

  if (window->unmanaging)
    return;

  gr8_window_queue_enqueue (&priv->queue, window->display, window,
                             queue_types, meta_display_queue_window);
}

static gboolean
intervening_user_event_occurred (MetaWindow *window)
{
  guint32 compare;
  MetaWindow *focus_window;
  MetaWindowStartupTime startup;

  focus_window = meta_display_get_focus_window (window->display);
  startup = meta_window_get_startup_time (window);

  meta_topic (META_DEBUG_STARTUP,
              "COMPARISON:\n"
              "  net_wm_user_time_set : %d\n"
              "  net_wm_user_time     : %u\n"
              "  initial_timestamp_set: %d\n"
              "  initial_timestamp    : %u",
              window->net_wm_user_time_set,
              window->net_wm_user_time,
              startup.present,
              startup.value);
  if (focus_window != NULL)
    {
      meta_topic (META_DEBUG_STARTUP,
                  "COMPARISON (continued):\n"
                  "  focus_window             : %s\n"
                  "  fw->net_wm_user_time_set : %d\n"
                  "  fw->net_wm_user_time     : %u",
                  focus_window->desc,
                  focus_window->net_wm_user_time_set,
                  focus_window->net_wm_user_time);
    }

  /* We expect the most common case for not focusing a new window
   * to be when a hint to not focus it has been set.  Since we can
   * deal with that case rapidly, we use special case it--this is
   * merely a preliminary optimization.  :)
   */
  startup = meta_window_get_startup_time (window);
  if ( ((window->net_wm_user_time_set == TRUE) &&
        (window->net_wm_user_time == 0))
       ||
       (startup.present && startup.value == 0))
    {
      meta_topic (META_DEBUG_STARTUP,
                  "window %s explicitly requested no focus",
                  window->desc);
      return TRUE;
    }

  if (!window->net_wm_user_time_set && !startup.present)
    {
      meta_topic (META_DEBUG_STARTUP,
                  "no information about window %s found",
                  window->desc);
      return FALSE;
    }

  if (focus_window != NULL &&
      !focus_window->net_wm_user_time_set)
    {
      meta_topic (META_DEBUG_STARTUP,
                  "focus window, %s, doesn't have a user time set yet!",
                  window->desc);
      return FALSE;
    }

  /* To determine the "launch" time of an application,
   * startup-notification can set the TIMESTAMP and the
   * application (usually via its toolkit such as gtk or qt) can
   * set the _NET_WM_USER_TIME.  If both are set, we need to be
   * using the newer of the two values.
   *
   * See http://bugzilla.gnome.org/show_bug.cgi?id=573922
   */
  compare = 0;
  if (window->net_wm_user_time_set &&
      startup.present)
    compare =
      XSERVER_TIME_IS_BEFORE (window->net_wm_user_time,
                              startup.value) ?
      startup.value : window->net_wm_user_time;
  else if (window->net_wm_user_time_set)
    compare = window->net_wm_user_time;
  else if (startup.present)
    compare = startup.value;

  if ((focus_window != NULL) &&
      XSERVER_TIME_IS_BEFORE (compare, focus_window->net_wm_user_time))
    {
      meta_topic (META_DEBUG_STARTUP,
                  "window %s focus prevented by other activity; %u < %u",
                  window->desc,
                  compare,
                  focus_window->net_wm_user_time);
      return TRUE;
    }
  else
    {
      meta_topic (META_DEBUG_STARTUP,
                  "new window %s with no intervening events",
                  window->desc);
      return FALSE;
    }
}

/* This function determines what state the window should have assuming that it
 * and the focus_window have no relation
 */
static void
window_state_on_map (MetaWindow *window,
                     gboolean   *takes_focus,
                     gboolean   *places_on_top)
{
  gboolean intervening_events;

  intervening_events = intervening_user_event_occurred (window);

  *takes_focus = !intervening_events;
  *places_on_top = *takes_focus;

  /* don't initially focus windows that are intended to not accept
   * focus
   */
  if (!meta_window_is_focusable (window))
    {
      *takes_focus = FALSE;
      return;
    }

  /* When strict focus mode is enabled, prevent new windows from taking
   * focus unless they are ancestors to the transient.
   */
  if (*takes_focus &&
      meta_prefs_get_focus_new_windows () == G_DESKTOP_FOCUS_NEW_WINDOWS_STRICT &&
      !meta_window_is_ancestor_of_transient (meta_display_get_focus_window (window->display),
                                             window))
    {
      meta_topic (META_DEBUG_FOCUS,
                  "new window is not an ancestor to transient; not taking focus.");
      *takes_focus = FALSE;
      *places_on_top = FALSE;
    }

  switch (window->type)
    {
    case META_WINDOW_UTILITY:
    case META_WINDOW_TOOLBAR:
      *takes_focus = FALSE;
      *places_on_top = FALSE;
      break;
    case META_WINDOW_DOCK:
    case META_WINDOW_DESKTOP:
    case META_WINDOW_SPLASHSCREEN:
    case META_WINDOW_MENU:
    /* override redirect types: */
    case META_WINDOW_DROPDOWN_MENU:
    case META_WINDOW_POPUP_MENU:
    case META_WINDOW_TOOLTIP:
    case META_WINDOW_NOTIFICATION:
    case META_WINDOW_COMBO:
    case META_WINDOW_DND:
    case META_WINDOW_OVERRIDE_OTHER:
      /* don't focus any of these; places_on_top may be irrelevant for some of
       * these (e.g. dock)--but you never know--the focus window might also be
       * of the same type in some weird situation...
       */
      *takes_focus = FALSE;
      break;
    case META_WINDOW_NORMAL:
    case META_WINDOW_DIALOG:
    case META_WINDOW_MODAL_DIALOG:
      /* The default is correct for these */
      break;
    }
}

static gboolean
windows_overlap (const MetaWindow *w1,
                 const MetaWindow *w2)
{
  MtkRectangle w1rect, w2rect;
  meta_window_get_frame_rect (w1, &w1rect);
  meta_window_get_frame_rect (w2, &w2rect);
  return mtk_rectangle_overlap (&w1rect, &w2rect);
}

static int
calculate_region_area (MtkRegion *region)
{
  MtkRegionIterator iter;
  int area = 0;

  for (mtk_region_iterator_init (&iter, region);
       !mtk_region_iterator_at_end (&iter);
       mtk_region_iterator_next (&iter))
    area += iter.rectangle.width * iter.rectangle.height;

  return area;
}

/* Returns whether a new window would be covered by any
 * existing window on the same workspace that is set
 * to be "above" ("always on top").  A window that is not
 * set "above" would be underneath the new window anyway.
 *
 * We take "covered" to mean even partially covered, but
 * some people might prefer entirely covered.  I think it
 * is more useful to behave this way if any part of the
 * window is covered, because a partial coverage could be
 * (say) ninety per cent and almost indistinguishable from total.
 */
static gboolean
window_would_mostly_be_covered_by_always_above_window (MetaWindow *window)
{
  MetaWorkspace *workspace = meta_window_get_workspace (window);
  g_autoptr (GList) windows = NULL;
  GList *l;
  g_autoptr (MtkRegion) region = NULL;
  int window_area, intersection_area, visible_area;
  MtkRectangle frame_rect;

  region = mtk_region_create ();
  windows = meta_workspace_list_windows (workspace);
  for (l = windows; l; l = l->next)
    {
      MetaWindow *other_window = l->data;

      frame_rect = meta_window_config_get_rect (other_window->config);
      if (other_window->wm_state_above && other_window != window)
        mtk_region_union_rectangle (region, &frame_rect);
    }

  frame_rect = meta_window_config_get_rect (window->config);
  window_area = frame_rect.width * frame_rect.height;

  mtk_region_intersect_rectangle (region, &frame_rect);
  intersection_area = calculate_region_area (region);
  visible_area = window_area - intersection_area;

#define REQUIRED_VISIBLE_AREA_PERCENT 40
  if ((100 * visible_area) / window_area > REQUIRED_VISIBLE_AREA_PERCENT)
    return FALSE;
  else
    return TRUE;
}

/* Apply implicit moves using the geometry requested before constraints. */
static gboolean
meta_window_read_unconstrained_rect (MetaWindow   *window,
                                     MtkRectangle *rect)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_unconstrained_read (&priv->unconstrained, rect);
}

MtkRectangle
meta_window_get_unconstrained_rect (MetaWindow *window)
{
  MtkRectangle rect;

  meta_window_read_unconstrained_rect (window, &rect);
  return rect;
}

void
meta_window_update_unconstrained_rect (MetaWindow   *window,
                                       MtkRectangle  rect)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_unconstrained_update (&priv->unconstrained, rect);
}

void
meta_window_force_placement (MetaWindow    *window,
                             MetaPlaceFlag  place_flags)
{
  g_autoptr (MetaWindow) held_window = NULL;
  MetaMoveResizeFlags flags;

  if (window->unmanaging || window->placed)
    return;

  /* We have to recalc the placement here since other windows may
   * have been mapped/placed since we last did constrain_position
   */

  flags = (META_MOVE_RESIZE_MOVE_ACTION |
           META_MOVE_RESIZE_RESIZE_ACTION |
           META_MOVE_RESIZE_CONSTRAIN);
  if (place_flags & META_PLACE_FLAG_FORCE_MOVE)
    flags |= META_MOVE_RESIZE_FORCE_MOVE;

  held_window = g_object_ref (window);
  if (!meta_window_move_resize_internal (window,
                                         flags,
                                         place_flags | META_PLACE_FLAG_CALCULATE,
                                         meta_window_get_unconstrained_rect (window),
                                         NULL))
    return;

  /* don't ever do the initial position constraint thing again.
   * This is toggled here so that initially-iconified windows
   * still get placed when they are ultimately shown.
   */
  window->placed = TRUE;
}

static void
notify_suspend_state (MetaWindow *window)
{
  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_SUSPEND_STATE]);
}

static gboolean
enter_suspend_state_cb (gpointer user_data)
{
  MetaWindow *window = META_WINDOW (user_data);
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  g_autoptr (MetaWindow) held_window = NULL;

  if (!gr8_window_suspend_begin_timeout (&priv->suspend))
    return G_SOURCE_REMOVE;

  held_window = g_object_ref (window);
  notify_suspend_state (held_window);
  return G_SOURCE_REMOVE;
}

static void
update_suspend_state (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  g_autoptr (MetaWindow) held_window = NULL;

  if (window->unmanaging)
    return;

  held_window = g_object_ref (window);
  gr8_window_suspend_update (&priv->suspend,
                             SUSPEND_HIDDEN_TIMEOUT_S, enter_suspend_state_cb,
                             meta_window_is_showable, notify_suspend_state,
                             held_window);
}

void
meta_window_inhibit_suspend_state (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  if (gr8_window_suspend_change_inhibitor (&priv->suspend, TRUE) ==
      GR8_SUSPEND_INHIBITOR_UPDATE)
    update_suspend_state (window);
}

void
meta_window_uninhibit_suspend_state (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  int change = gr8_window_suspend_change_inhibitor (&priv->suspend, FALSE);

  g_return_if_fail (change != GR8_SUSPEND_INHIBITOR_INVALID);

  if (change == GR8_SUSPEND_INHIBITOR_UPDATE)
    update_suspend_state (window);
}

gboolean
meta_window_is_suspended (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_suspend_state (&priv->suspend) == META_WINDOW_SUSPEND_STATE_SUSPENDED;
}

static void
implement_showing (MetaWindow *window,
                   gboolean    showing)
{
  /* Actually show/hide the window */
  meta_topic (META_DEBUG_WINDOW_STATE,
              "Implement showing = %d for window %s",
              showing, window->desc);

  /* Some windows are not stackable until being showed, so add those now. */
  if (meta_window_is_stackable (window) && !meta_window_is_in_stack (window))
    meta_stack_add (window->display->stack, window);

  if (!showing)
    {
      /* When we manage a new window, we normally delay placing it
       * until it is is first shown, but if we're previewing hidden
       * windows we might want to know where they are on the screen,
       * so we should place the window even if we're hiding it rather
       * than showing it.
       * Force placing windows only when they should be already mapped,
       * see #751887
       */
      if (!window->placed && window_has_buffer (window) &&
          meta_window_config_is_floating (window->config))
        meta_window_force_placement (window, META_PLACE_FLAG_NONE);

      meta_window_hide (window);

      if (!window->override_redirect)
        sync_client_window_mapped (window);
    }
  else
    {
      if (!window->override_redirect)
        sync_client_window_mapped (window);

      meta_window_show (window);
    }

  update_suspend_state (window);
}

void
meta_window_update_visibility (MetaWindow  *window)
{
  /* Focus publication can synchronously tear down the target. */
  g_autoptr (GObject) held_display = g_object_ref (G_OBJECT (window->display));
  g_autoptr (MetaWindow) held_window = g_object_ref (window);

  implement_showing (held_window, meta_window_should_be_showing (held_window));
}

static gboolean
meta_window_is_tied_to_drag (MetaWindow *window)
{
  MetaWindowActor *window_actor = meta_window_actor_from_window (window);
  return window_actor && meta_window_actor_is_tied_to_drag (window_actor);
}

gboolean
meta_window_is_visible_to_compositor (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_presentation_visible (&priv->presentation);
}

static void
window_apply_presentation (MetaWindow *window,
                            gboolean    visible,
                            int         effect)
{
  g_autoptr (MetaCompositor) compositor = g_object_ref (window->display->compositor);
  GObject *actor = meta_window_get_compositor_private (window);
  g_autoptr (GObject) held_actor = actor ? g_object_ref (actor) : NULL;

  if (visible)
    meta_compositor_show_window (compositor, window, effect);
  else
    meta_compositor_hide_window (compositor, window, effect);
}

static void
window_publish_to_compositor (MetaWindow            *window,
                              Gr8PresentationAction action)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  g_autoptr (MetaWindow) held_window = g_object_ref (window);

  gr8_window_presentation_publish (&priv->presentation, held_window, action,
                                    window_has_buffer, meta_window_is_tied_to_drag,
                                    window_apply_presentation);
}

gboolean
meta_window_is_showing_for_first_time (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_first_show_pending (&priv->first_show);
}

MetaWindowStartupTime
meta_window_get_startup_time (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_first_show_startup_time (&priv->first_show);
}

void
meta_window_set_startup_time (MetaWindow *window,
                              guint32     timestamp)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_first_show_set_startup (&priv->first_show, timestamp);
}

void
meta_window_clear_startup_time (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_first_show_clear_startup (&priv->first_show);
}

static guint
apply_first_show_focus (MetaWindow *window,
                        guint       action,
                        guint32     timestamp)
{
  MetaDisplay *display = window->display;

  switch ((Gr8FirstShowAction) action)
    {
    case GR8_FIRST_SHOW_ROUNDTRIP:
      return meta_display_get_current_time_roundtrip (display);
    case GR8_FIRST_SHOW_TARGET_STATUS:
      if (window->unmanaging || display->closing)
        return 0;
      return GR8_FIRST_SHOW_LIVE |
             (meta_display_windows_are_interactable (display)
              ? GR8_FIRST_SHOW_INTERACTABLE : 0);
    case GR8_FIRST_SHOW_FOCUS:
      meta_window_focus (window, timestamp);
      return 0;
    case GR8_FIRST_SHOW_QUEUE_FOCUS:
      meta_display_queue_focus (display, window);
      return 0;
    }

  g_assert_not_reached ();
}

static void
window_complete_first_show (MetaWindow *window,
                             gboolean    takes_focus)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_first_show_complete (&priv->first_show, window, takes_focus,
                                  apply_first_show_focus);
}

static void
meta_window_show (MetaWindow *window)
{
  gboolean did_show;
  gboolean takes_focus_on_map;
  gboolean place_on_top_on_map;
  gboolean needs_stacking_adjustment;
  MetaWindow *focus_window;
  gboolean notify_demands_attention = FALSE;
  MetaPlaceFlag place_flags = META_PLACE_FLAG_NONE;

  meta_topic (META_DEBUG_WINDOW_STATE,
              "Showing window %s, iconic: %d placed: %d",
              window->desc, window->iconic, window->placed);

  focus_window = meta_display_get_focus_window (window->display);  /* May be NULL! */
  did_show = FALSE;
  window_state_on_map (window, &takes_focus_on_map, &place_on_top_on_map);
  needs_stacking_adjustment = FALSE;

  meta_topic (META_DEBUG_WINDOW_STATE,
              "Window %s %s focus on map, and %s place on top on map.",
              window->desc,
              takes_focus_on_map ? "does" : "does not",
              place_on_top_on_map ? "does" : "does not");

  /* Now, in some rare cases we should *not* put a new window on top.
   * These cases include certain types of windows showing for the first
   * time, and any window which would be covered because of another window
   * being set "above" ("always on top").
   *
   * FIXME: Although "place_on_top_on_map" and "takes_focus_on_map" are
   * generally based on the window type, there is a special case when the
   * focus window is a terminal for them both to be false; this should
   * probably rather be a term in the "if" condition below.
   */

  if (focus_window &&
      meta_window_is_showing_for_first_time (window) &&
      !meta_window_is_ancestor_of_transient (focus_window, window) &&
      !place_on_top_on_map &&
      !takes_focus_on_map)
    {
      needs_stacking_adjustment = TRUE;
      if (!window->placed)
        place_flags |= META_PLACE_FLAG_DENIED_FOCUS_AND_NOT_TRANSIENT;
    }

  if (!window->placed &&
      meta_window_config_is_floating (window->config))
    meta_window_force_placement (window, place_flags);

  if (focus_window &&
      meta_window_is_showing_for_first_time (window) &&
      !meta_window_is_ancestor_of_transient (focus_window, window) &&
      window_would_mostly_be_covered_by_always_above_window (window))
    needs_stacking_adjustment = TRUE;

  if (needs_stacking_adjustment)
    {
      gboolean overlap;

      /* This window isn't getting focus on map.  We may need to do some
       * special handing with it in regards to
       *   - the stacking of the window
       *   - the MRU position of the window
       *   - the demands attention setting of the window
       *
       * Firstly, set the flag so we don't give the window focus anyway
       * and confuse people.
       */

      takes_focus_on_map = FALSE;

      overlap = windows_overlap (window, focus_window);

      /* We want alt tab to go to the denied-focus window */
      ensure_mru_position_after (window, focus_window);

      /* We don't want the denied-focus window to obscure the focus
       * window, and if we're in both click-to-focus mode and
       * raise-on-click mode then we want to maintain the invariant
       * that MRU order == stacking order.  The need for this if
       * comes from the fact that in sloppy/mouse focus the focus
       * window may not overlap other windows and also can be
       * considered "below" them; this combination means that
       * placing the denied-focus window "below" the focus window
       * in the stack when it doesn't overlap it confusingly places
       * that new window below a lot of other windows.
       */
      if (overlap ||
          (meta_prefs_get_focus_mode () == G_DESKTOP_FOCUS_MODE_CLICK &&
           meta_prefs_get_raise_on_click ()))
        meta_window_stack_just_below (window, focus_window);

      /* If the window will be obscured by the focus window, then the
       * user might not notice the window appearing so set the
       * demands attention hint.
       *
       * We set the hint ourselves rather than calling
       * meta_window_set_demands_attention() because that would cause
       * a recalculation of overlap, and a call to set_net_wm_state()
       * which we are going to call ourselves here a few lines down.
       */
      if (overlap)
        {
          if (!window->wm_state_demands_attention)
            {
              window->wm_state_demands_attention = TRUE;
              notify_demands_attention = TRUE;
            }
        }
    }

  if (window->hidden)
    {
      meta_stack_freeze (window->display->stack);
      window->hidden = FALSE;
      meta_stack_thaw (window->display->stack);
      did_show = TRUE;
    }

  if (window->iconic)
    {
      window->iconic = FALSE;
      set_wm_state (window);
    }

  window_publish_to_compositor (window, GR8_PRESENT_SHOW);
  if (window->unmanaging)
    return;

  /* We don't want to worry about all cases from inside
   * implement_showing(); we only want to worry about focus if this
   * window has not been shown before.
   */
  window_complete_first_show (window, takes_focus_on_map);
  if (window->unmanaging || window->display->closing)
    return;

  set_net_wm_state (window);

  if (did_show && meta_window_has_struts (window))
    {
      meta_topic (META_DEBUG_WORKAREA,
                  "Mapped window %s with struts, so invalidating work areas",
                  window->desc);
      invalidate_work_areas (window);
    }

  if (did_show)
    meta_display_queue_check_fullscreen (window->display);

  /*
   * Now that we have shown the window, we no longer want to consider the
   * initial timestamp in any subsequent deliberations whether to focus this
   * window or not, so clear the flag.
   *
   * See http://bugzilla.gnome.org/show_bug.cgi?id=573922
   */
  meta_window_clear_startup_time (window);

  if (notify_demands_attention)
    {
      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_DEMANDS_ATTENTION]);
      g_signal_emit_by_name (window->display, "window-demands-attention",
                             window);
    }

  update_suspend_state (window);

  if (did_show)
    g_signal_emit (window, window_signals[SHOWN], 0);
}

static void
meta_window_hide (MetaWindow *window)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;
  gboolean did_hide;

  meta_topic (META_DEBUG_WINDOW_STATE,
              "Hiding window %s", window->desc);

  window_publish_to_compositor (window, GR8_PRESENT_HIDE);
  if (window->unmanaging)
    return;

  did_hide = FALSE;

  if (!window->hidden)
    {
      meta_stack_freeze (window->display->stack);
      window->hidden = TRUE;
      meta_stack_thaw (window->display->stack);

      did_hide = TRUE;
    }

  if (!window->iconic)
    {
      window->iconic = TRUE;
      set_wm_state (window);
    }

  set_net_wm_state (window);

  if (did_hide && meta_window_has_struts (window))
    {
      meta_topic (META_DEBUG_WORKAREA,
                  "Unmapped window %s with struts, so invalidating work areas",
                  window->desc);
      invalidate_work_areas (window);
    }

  if (window->has_focus)
    {
      MetaWindow *not_this_one = NULL;
      MetaWorkspace *my_workspace = meta_window_get_workspace (window);
      guint32 timestamp = meta_display_get_current_time_roundtrip (window->display);

      /*
       * If this window is modal, passing the not_this_one window to
       * _focus_default_window() makes the focus to be given to this window's
       * ancestor. This can only be the case if the window is on the currently
       * active workspace; when it is not, we need to pass in NULL, so as to
       * focus the default window for the active workspace (this scenario
       * arises when we are switching workspaces).
       * We also pass in NULL if we are in the process of hiding all non-desktop
       * windows to avoid unexpected changes to the stacking order.
       */
      if (my_workspace == meta_workspace_manager_get_active_workspace (workspace_manager) &&
          !my_workspace->showing_desktop)
        not_this_one = window;

      meta_workspace_focus_default_window (meta_workspace_manager_get_active_workspace (workspace_manager),
                                           not_this_one,
                                           timestamp);
    }

  if (did_hide)
    meta_display_queue_check_fullscreen (window->display);

  update_suspend_state (window);
}

static gboolean
queue_calc_showing_func (MetaWindow *window,
                         void       *data)
{
  meta_window_queue (window, META_QUEUE_CALC_SHOWING);
  return TRUE;
}

G_STATIC_ASSERT (sizeof (guint) == 4);
G_STATIC_ASSERT (G_ALIGNOF (guint) == 4);

__attribute__ ((visibility ("hidden")))
gboolean gr8_window_set_minimized (guint    *slot,
                                    gboolean  minimized);

gboolean
meta_window_set_minimized_state (MetaWindow *window,
                                 gboolean    minimized)
{
  return gr8_window_set_minimized (&window->minimized, minimized);
}

void
meta_window_minimize (MetaWindow  *window)
{
  MetaWindowPrivate *priv;

  g_return_if_fail (META_IS_WINDOW (window));
  g_return_if_fail (!window->override_redirect);
  priv = meta_window_get_instance_private (window);

  if (!window->has_minimize_func)
    {
      g_warning ("Window %s cannot be minimized, but something tried "
                 "anyways. Not having it!", window->desc);
      return;
    }

  if (meta_window_set_minimized_state (window, TRUE))
    {
      gr8_window_presentation_set_pending (&priv->presentation,
                                            META_COMP_EFFECT_MINIMIZE);
      meta_window_queue (window, META_QUEUE_CALC_SHOWING);

      meta_window_foreach_transient (window,
                                     queue_calc_showing_func,
                                     NULL);

      if (window->has_focus)
        {
          meta_topic (META_DEBUG_FOCUS,
                      "Focusing default window due to minimization of focus window %s",
                      window->desc);
        }
      else
        {
          meta_topic (META_DEBUG_FOCUS,
                      "Minimizing window %s which doesn't have the focus",
                      window->desc);
        }

      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_MINIMIZED]);
    }
}

void
meta_window_unminimize (MetaWindow  *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  g_return_if_fail (!window->override_redirect);

  if (meta_window_set_minimized_state (window, FALSE))
    {
      gr8_window_presentation_set_pending (&priv->presentation,
                                            META_COMP_EFFECT_UNMINIMIZE);
      meta_window_queue (window, META_QUEUE_CALC_SHOWING);

      meta_window_foreach_transient (window,
                                     queue_calc_showing_func,
                                     NULL);

      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_MINIMIZED]);
    }
}

static void
ensure_size_hints_satisfied (MtkRectangle        *rect,
                             const MetaSizeHints *size_hints)
{
  int minw, minh, maxw, maxh;   /* min/max width/height                      */
  int basew, baseh, winc, hinc; /* base width/height, width/height increment */
  int extra_width, extra_height;

  minw  = size_hints->min_width;  minh  = size_hints->min_height;
  maxw  = size_hints->max_width;  maxh  = size_hints->max_height;
  basew = size_hints->base_width; baseh = size_hints->base_height;
  winc  = size_hints->width_inc;  hinc  = size_hints->height_inc;

  /* First, enforce min/max size constraints */
  rect->width  = CLAMP (rect->width,  minw, maxw);
  rect->height = CLAMP (rect->height, minh, maxh);

  /* Now, verify size increment constraints are satisfied, or make them be */
  extra_width  = (rect->width  - basew) % winc;
  extra_height = (rect->height - baseh) % hinc;

  rect->width  -= extra_width;
  rect->height -= extra_height;

  /* Adjusting width/height down, as done above, may violate minimum size
   * constraints, so one last fix.
   */
  if (rect->width  < minw)
    rect->width  += ((minw - rect->width)  / winc + 1) * winc;
  if (rect->height < minh)
    rect->height += ((minh - rect->height) / hinc + 1) * hinc;
}

G_STATIC_ASSERT (META_MAXIMIZE_HORIZONTAL == 1);
G_STATIC_ASSERT (META_MAXIMIZE_VERTICAL == 2);
G_STATIC_ASSERT (META_MAXIMIZE_BOTH == 3);
G_STATIC_ASSERT (META_TILE_NONE == 0);
G_STATIC_ASSERT (META_TILE_LEFT == 1);
G_STATIC_ASSERT (META_TILE_RIGHT == 2);
G_STATIC_ASSERT (META_TILE_MAXIMIZED == 3);
G_STATIC_ASSERT (META_EDGE_CONSTRAINT_NONE == 0);
G_STATIC_ASSERT (META_EDGE_CONSTRAINT_WINDOW == 1);
G_STATIC_ASSERT (META_EDGE_CONSTRAINT_MONITOR == 2);
G_STATIC_ASSERT (sizeof (MetaEdgeConstraint) == sizeof (guint));
G_STATIC_ASSERT (G_ALIGNOF (MetaEdgeConstraint) == G_ALIGNOF (guint));
G_STATIC_ASSERT (sizeof (MetaWindowEdgeConstraints) == sizeof (Gr8WindowEdgeConstraints));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaWindowEdgeConstraints, right) == sizeof (guint));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaWindowEdgeConstraints, bottom) == 2 * sizeof (guint));
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaWindowEdgeConstraints, left) == 3 * sizeof (guint));

typedef struct
{
  MtkRectangle frame;
  MtkRectangle saved;
  MtkRectangle work_area;
  MtkRectangle unconstrained;
  int min_width;
  int min_height;
  guint axes;
  gboolean placed;
  gboolean unconstrained_valid;
  gboolean restore_fullscreen;
} Gr8RestoreGeometry;

enum
{
  GR8_RESTORE_PLACE = 1,
  GR8_RESTORE_RECT_INVALID = 2,
  GR8_RESTORE_HAS_SIZE = 4,
};

__attribute__ ((visibility ("hidden")))
guint gr8_plan_restore_geometry (const Gr8RestoreGeometry *input,
                                  MtkRectangle             *target);

static gboolean
prepare_restore_geometry (const Gr8RestoreGeometry *input,
                          MtkRectangle             *target,
                          MetaPlaceFlag            *place_flags,
                          MetaMoveResizeFlags      *move_flags)
{
  guint plan = gr8_plan_restore_geometry (input, target);

  if (plan & GR8_RESTORE_PLACE)
    {
      *place_flags |= META_PLACE_FLAG_CALCULATE;
      *move_flags |= META_MOVE_RESIZE_CONSTRAIN;
    }
  if (plan & GR8_RESTORE_RECT_INVALID)
    *move_flags |= META_MOVE_RESIZE_RECT_INVALID;
  return (plan & GR8_RESTORE_HAS_SIZE) != 0;
}

static void
restore_window_geometry (MetaWindow          *window,
                         MetaMoveResizeFlags  flags,
                         MetaPlaceFlag        place_flags,
                         MtkRectangle         target,
                         gboolean             has_target_size)
{
  MetaMonitorManager *manager =
    meta_backend_get_monitor_manager (backend_from_window (window));

  /* A saved floating position can outlive the output it was on. Use the
   * constraint solver when no live output intersects the restore target. */
  if (has_target_size &&
      !meta_monitor_manager_get_highest_scale_monitor_from_rect (manager, &target))
    flags |= META_MOVE_RESIZE_CONSTRAIN;

  meta_window_move_resize_internal (window, flags, place_flags, target, NULL);
}

__attribute__ ((visibility ("hidden")))
void gr8_tile_window_area (const MtkRectangle *work_area,
                           double              fraction,
                           guint               mode,
                           MtkRectangle       *tile_area);

__attribute__ ((visibility ("hidden")))
double gr8_tile_fraction (guint    mode,
                          guint    old_mode,
                          double   fraction,
                          gboolean has_match,
                          double   match_fraction,
                          gboolean was_tiled);

static MtkRectangle
read_restore_geometry (MetaWindow *window,
                       gboolean    fullscreen)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_restore_geometry_read (&priv->restore_geometry, fullscreen);
}

static void
store_restore_geometry (MetaWindow   *window,
                        gboolean      fullscreen,
                        MtkRectangle  rect)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_restore_geometry_store (&priv->restore_geometry, fullscreen, rect);
}

MtkRectangle
meta_window_get_maximize_restore_rect (MetaWindow *window)
{
  return read_restore_geometry (window, FALSE);
}

void
meta_window_update_maximize_restore_rect (MetaWindow              *window,
                                           MtkRectangle             rect,
                                           MetaMaximizeFlags        axes,
                                           MetaWindowRestoreFields  fields)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_restore_geometry_update_maximize (&priv->restore_geometry,
                                               rect, axes, fields);
}

void
meta_window_scale_maximize_restore_size (MetaWindow *window,
                                         float       scale)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_restore_geometry_scale_maximize (&priv->restore_geometry, scale);
}

static void
meta_window_save_rect (MetaWindow *window)
{
  META_WINDOW_GET_CLASS (window)->save_rect (window);
}

static void
notify_maximize_axes (MetaWindow *window)
{
  g_object_freeze_notify (G_OBJECT (window));
  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_MAXIMIZED_HORIZONTALLY]);
  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_MAXIMIZED_VERTICALLY]);
  g_object_thaw_notify (G_OBJECT (window));
}

static void
set_maximize_state (MetaWindow         *window,
                    MetaMaximizeFlags   directions,
                    const MtkRectangle *saved_rect,
                    gboolean            preserve_saved_rect)
{
  /* At least one of the two directions ought to be set */
  gboolean maximize_horizontally, maximize_vertically;
  gboolean was_maximized_horizontally, was_maximized_vertically;

  reset_pending_auto_maximize (window);

  maximize_horizontally = directions & META_MAXIMIZE_HORIZONTAL;
  maximize_vertically = directions & META_MAXIMIZE_VERTICAL;

  g_assert (maximize_horizontally || maximize_vertically);

  meta_topic (META_DEBUG_WINDOW_OPS,
              "Maximizing %s%s",
              window->desc,
              maximize_horizontally && maximize_vertically ? "" :
                maximize_horizontally ? " horizontally" :
                  maximize_vertically ? " vertically" : "BUGGGGG");

  was_maximized_horizontally =
    meta_window_config_is_maximized_horizontally (window->config);
  was_maximized_vertically =
    meta_window_config_is_maximized_vertically (window->config);

  if (saved_rect)
    store_restore_geometry (window, FALSE, *saved_rect);
  else if (!preserve_saved_rect)
    meta_window_save_rect (window);

  if (maximize_horizontally && maximize_vertically)
    window->saved_maximize = TRUE;

  meta_window_config_set_maximized_directions (
    window->config,
    was_maximized_horizontally || maximize_horizontally,
    was_maximized_vertically || maximize_vertically);

  /* Update the edge constraints */
  update_edge_constraints (window);

  meta_window_recalc_features (window);
  set_net_wm_state (window);

  if (window->monitor && window->monitor->in_fullscreen)
    meta_display_queue_check_fullscreen (window->display);

  notify_maximize_axes (window);
}

static void
prepare_maximize_window (MetaWindow       *window,
                         MetaWindowConfig *config)
{
  MetaMaximizeFlags directions = meta_window_config_get_maximize_flags (config);
  gboolean preserve_saved_rect = FALSE;
  gboolean maximize_horizontally, maximize_vertically;
  gboolean was_maximized_horizontally, was_maximized_vertically;

  g_return_if_fail (META_IS_WINDOW (window));
  g_return_if_fail (!window->override_redirect);

  /* At least one of the two directions ought to be set */
  maximize_horizontally = directions & META_MAXIMIZE_HORIZONTAL;
  maximize_vertically   = directions & META_MAXIMIZE_VERTICAL;
  g_assert (maximize_horizontally || maximize_vertically);

  was_maximized_horizontally =
    meta_window_config_is_maximized_horizontally (window->config);
  was_maximized_vertically =
    meta_window_config_is_maximized_vertically (window->config);

  /* Only do something if the window isn't already maximized in the
   * given direction(s).
   */
  if ((maximize_horizontally && !was_maximized_horizontally) ||
      (maximize_vertically   && !was_maximized_vertically))
    {
      if (meta_window_config_get_tile_mode (window->config) != META_TILE_NONE)
        {
          /* Keep the live restore geometry across configuration notifications. */
          preserve_saved_rect = TRUE;

          meta_window_config_set_maximized_directions (window->config,
                                                       was_maximized_horizontally,
                                                       FALSE);
          meta_window_config_set_tile_mode (window->config, META_TILE_NONE);
        }

      set_maximize_state (window, directions, NULL, preserve_saved_rect);
    }
}

static void
animate_maximize_window (MetaWindow *window)
{
  MtkRectangle old_frame_rect, old_buffer_rect;

  meta_window_get_frame_rect (window, &old_frame_rect);
  meta_window_get_buffer_rect (window, &old_buffer_rect);
  meta_compositor_size_change_window (window->display->compositor, window,
                                      META_SIZE_CHANGE_MAXIMIZE,
                                      &old_frame_rect, &old_buffer_rect);
}

void
meta_window_set_maximize_flags (MetaWindow        *window,
                                MetaMaximizeFlags  flags)
{
  g_autoptr (MetaWindowConfig) config = NULL;

  g_return_if_fail (META_IS_WINDOW (window));

  config = meta_window_config_new_from (window->config);
  meta_window_config_set_maximize_flags (config, flags);

  meta_window_process_config (window, config);
}

void
meta_window_maximize (MetaWindow *window)
{
  g_return_if_fail (META_IS_WINDOW (window));
  g_return_if_fail (!window->override_redirect);
  g_return_if_fail (!window->unmanaging);

  meta_window_set_maximize_flags (window, META_MAXIMIZE_BOTH);
}

static void
reset_pending_auto_maximize (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_auto_maximize_reset (&priv->pending_auto_maximize);
}

static gboolean
idle_auto_maximize_cb (gpointer data)
{
  MetaWindow *window = META_WINDOW (data);
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  g_autoptr (MetaWindow) held_window = NULL;

  if (!gr8_window_auto_maximize_begin_idle (&priv->pending_auto_maximize))
    return G_SOURCE_REMOVE;

  held_window = g_object_ref (window);
  meta_window_maximize (held_window);
  meta_window_queue (held_window, META_QUEUE_CALC_SHOWING);
  return G_SOURCE_REMOVE;
}

void
meta_window_queue_auto_maximize (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  g_return_if_fail (meta_window_is_showing_for_first_time (window));

  gr8_window_auto_maximize_request (&priv->pending_auto_maximize,
                                    meta_window_frame_transition (window, META_WINDOW_FRAME_REPARENT_PENDING),
                                    idle_auto_maximize_cb, window);
}

/**
 * meta_window_get_maximize_flags:
 * @window: a #MetaWindow
 *
 * Gets the current maximization state of the window, as combination
 * of the %META_MAXIMIZE_HORIZONTAL and %META_MAXIMIZE_VERTICAL flags;
 *
 * Return value: current maximization state
 */
MetaMaximizeFlags
meta_window_get_maximize_flags (MetaWindow *window)
{
  MetaMaximizeFlags flags = 0;

  if (meta_window_config_is_maximized_horizontally (window->config))
    flags |= META_MAXIMIZE_HORIZONTAL;
  if (meta_window_config_is_maximized_vertically (window->config))
    flags |= META_MAXIMIZE_VERTICAL;

  return flags;
}

/**
 * meta_window_is_maximized:
 * @window: a #MetaWindow
 *
 * Return value: %TRUE if the window is maximized vertically and horizontally.
 */
gboolean
meta_window_is_maximized (MetaWindow *window)
{
  return meta_window_config_is_maximized (window->config);
}

/**
 * meta_window_is_fullscreen:
 * @window: a #MetaWindow
 *
 * Return value: %TRUE if the window is currently fullscreen
 */
gboolean
meta_window_is_fullscreen (MetaWindow *window)
{
  return meta_window_config_get_is_fullscreen (window->config);
}

/**
 * meta_window_is_screen_sized:
 * @window: A #MetaWindow
 *
 * Return value: %TRUE if the window is occupies the
 *               the whole screen (all monitors).
 */
gboolean
meta_window_is_screen_sized (MetaWindow *window)
{
  MtkRectangle window_rect;
  int screen_width, screen_height;

  meta_display_get_size (window->display, &screen_width, &screen_height);
  meta_window_get_frame_rect (window, &window_rect);

  if (window_rect.x == 0 && window_rect.y == 0 &&
      window_rect.width == screen_width && window_rect.height == screen_height)
    return TRUE;

  return FALSE;
}

/**
 * meta_window_is_monitor_sized:
 * @window: a #MetaWindow
 *
 * Return value: %TRUE if the window is occupies an entire monitor or
 *               the whole screen.
 */
gboolean
meta_window_is_monitor_sized (MetaWindow *window)
{
  if (!window->monitor)
    return FALSE;

  if (meta_window_is_fullscreen (window))
    return TRUE;

  if (meta_window_is_screen_sized (window))
    return TRUE;

  if (window->override_redirect)
    {
      MtkRectangle window_rect, monitor_rect;

      meta_window_get_frame_rect (window, &window_rect);
      meta_display_get_monitor_geometry (window->display, window->monitor->number,
                                         &monitor_rect);

      if (mtk_rectangle_equal (&window_rect, &monitor_rect))
        return TRUE;
    }

  return FALSE;
}

/**
 * meta_window_is_on_primary_monitor:
 * @window: a #MetaWindow
 *
 * Return value: %TRUE if the window is on the primary monitor
 */
gboolean
meta_window_is_on_primary_monitor (MetaWindow *window)
{
  g_return_val_if_fail (window->monitor, FALSE);

  return window->monitor->is_primary;
}

static void
meta_window_get_tile_fraction_with_mode (MetaWindow       *window,
                                         MetaWindowConfig *config,
                                         MetaTileMode      tile_mode,
                                         double           *fraction)
{
  double tile_hfraction =
    meta_window_config_get_tile_hfraction (config);
  MetaWindow *tile_match;

  /* Make sure the tile match is up-to-date and matches the
   * passed in mode rather than the current state
   */
  tile_match = meta_window_find_tile_match (window, tile_mode);
  *fraction = gr8_tile_fraction (tile_mode,
                                  meta_window_config_get_tile_mode (window->config),
                                  tile_hfraction, tile_match != NULL,
                                  tile_match ? meta_window_config_get_tile_hfraction (tile_match->config) : 0.0,
                                  meta_window_is_tiled_side_by_side (window));
}

static void
meta_window_get_tile_fraction (MetaWindow       *window,
                               MetaWindowConfig *config,
                               double           *fraction)
{
  MetaTileMode tile_mode = meta_window_config_get_tile_mode (config);

  meta_window_get_tile_fraction_with_mode (window, config, tile_mode, fraction);
}

void
meta_window_update_tile_fraction (MetaWindow *window,
                                  int         new_w,
                                  int         new_h)
{
  MetaWindow *tile_match;
  int tile_monitor_number;
  MtkRectangle work_area;
  MetaWindowDrag *window_drag;

  if (!meta_window_is_tiled_side_by_side (window))
    return;

  tile_monitor_number =
    meta_window_config_get_tile_monitor_number (window->config);
  meta_window_get_work_area_for_monitor (window,
                                         tile_monitor_number,
                                         &work_area);
  meta_window_config_set_tile_hfraction (window->config,
                                         (double) new_w / work_area.width);

  window_drag =
    meta_compositor_get_current_window_drag (window->display->compositor);

  tile_match = meta_window_config_get_tile_match (window->config);
  if (tile_match &&
      window_drag &&
      meta_window_drag_get_window (window_drag) == window)
    {
      g_autoptr (MetaWindowConfig) tile_match_config = NULL;

      tile_match_config = meta_window_config_new_from (tile_match->config);
      meta_window_process_config (tile_match, tile_match_config);
    }
}

static void
update_edge_constraints (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  MetaWindowConfig *config = window->config;

  gr8_window_edge_constraints_update (&priv->edge_constraints,
                                       meta_window_config_get_tile_mode (config),
                                       meta_window_config_get_maximize_flags (config),
                                       meta_window_config_get_tile_match (config) != NULL);
}

MetaWindowEdgeConstraints
meta_window_get_edge_constraints (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_edge_constraints_read (&priv->edge_constraints);
}

gboolean
meta_window_is_tiled_side_by_side (MetaWindow *window)
{
  return meta_window_config_is_tiled_side_by_side (window->config);
}

gboolean
meta_window_is_tiled_left (MetaWindow *window)
{
  return meta_window_config_get_tile_mode (window->config) == META_TILE_LEFT &&
         meta_window_is_tiled_side_by_side (window);
}

gboolean
meta_window_is_tiled_right (MetaWindow *window)
{
  return meta_window_config_get_tile_mode (window->config) == META_TILE_RIGHT &&
         meta_window_is_tiled_side_by_side (window);
}

static gboolean
prepare_tile_window (MetaWindow       *window,
                     MetaWindowConfig *config)
{
  MetaTileMode tile_mode = meta_window_config_get_tile_mode (config);
  const MtkRectangle *saved_rect = meta_window_config_get_saved_rect (config);
  MetaMaximizeFlags directions;
  double old_tile_hfraction;
  double new_tile_hfraction;

  g_return_val_if_fail (META_IS_WINDOW (window), FALSE);

  meta_window_get_tile_fraction (window, config, &new_tile_hfraction);
  old_tile_hfraction = meta_window_config_get_tile_hfraction (window->config);
  meta_window_config_set_tile_hfraction (window->config, new_tile_hfraction);

  if (tile_mode == meta_window_config_get_tile_mode (window->config) &&
      meta_window_config_get_tile_monitor_number (window->config) >= 0 &&
      meta_window_config_get_tile_monitor_number (config) ==
      meta_window_config_get_tile_monitor_number (window->config) &&
      old_tile_hfraction == new_tile_hfraction)
    return FALSE;

  meta_window_config_set_tile_mode (window->config, tile_mode);

  if (meta_window_config_get_tile_monitor_number (config) < 0)
    {
      meta_window_config_set_tile_monitor_number (window->config,
                                                  window->target_monitor->number);
    }
  else
    {
      int number;

      number = meta_window_config_get_tile_monitor_number (window->config);
      meta_window_set_target_monitor_from_number (window, number);
    }

  if (tile_mode == META_TILE_MAXIMIZED)
    directions = META_MAXIMIZE_BOTH;
  else
    directions = META_MAXIMIZE_VERTICAL;

  set_maximize_state (window, directions, saved_rect, FALSE);

  return TRUE;
}

static void
animate_tile_window (MetaWindow *window)
{
  MetaWindowDrag *window_drag;
  MetaWindow *tile_match;

  window_drag =
    meta_compositor_get_current_window_drag (window->display->compositor);

  tile_match = meta_window_config_get_tile_match (window->config);
  if (!tile_match ||
      !window_drag ||
      tile_match != meta_window_drag_get_window (window_drag))
    {
      animate_maximize_window (window);
    }
}

static void
untile_window (MetaWindow *window)
{
  meta_window_config_set_tile_monitor_number (window->config, -1);
  meta_window_config_set_tile_mode (window->config, META_TILE_NONE);
}

void
meta_window_tile (MetaWindow   *window,
                  MetaTileMode  tile_mode)
{
  g_autoptr (MetaWindowConfig) config = NULL;

  g_return_if_fail (META_IS_WINDOW (window));

  config = meta_window_config_new_from (window->config);
  meta_window_config_set_tile_mode (config, tile_mode);

  meta_window_process_config (window, config);
}

void
meta_window_untile (MetaWindow *window)
{
  g_autoptr (MetaWindowConfig) config = NULL;
  MetaTileMode tile_mode;

  g_return_if_fail (META_IS_WINDOW (window));

  config = meta_window_config_new_from (window->config);
  tile_mode =
    window->saved_maximize ? META_TILE_MAXIMIZED
                           : META_TILE_NONE;
  meta_window_config_set_tile_mode (config, tile_mode);

  if (window->saved_maximize)
    meta_window_config_set_maximize_flags (config, META_MAXIMIZE_BOTH);
  else
    meta_window_config_unset_maximize_flags (config, META_MAXIMIZE_BOTH);

  meta_window_process_config (window, config);
}

void
meta_window_restore_tile (MetaWindow   *window,
                          MetaTileMode  mode,
                          int           width,
                          int           height)
{
  meta_window_update_tile_fraction (window, width, height);
  meta_window_tile (window, mode);
}

static gboolean
meta_window_can_tile_maximized (MetaWindow *window)
{
  return window->has_maximize_func;
}

gboolean
meta_window_can_tile_side_by_side (MetaWindow *window,
                                   int         monitor_number)
{
  MtkRectangle tile_area;
  MtkRectangle client_rect;

  if (!meta_window_can_tile_maximized (window))
    return FALSE;

  meta_window_get_work_area_for_monitor (window, monitor_number, &tile_area);

  /* Do not allow tiling in portrait orientation */
  if (tile_area.height > tile_area.width)
    return FALSE;

  tile_area.width /= 2;

  meta_window_frame_rect_to_client_rect (window, &tile_area, &client_rect);

  MetaSizeHints hints = meta_window_get_normal_hints (window);

  return client_rect.width >= hints.min_width &&
         client_rect.height >= hints.min_height;
}

static void
unmaximize_window_before_freeing (MetaWindow        *window)
{
  meta_topic (META_DEBUG_WINDOW_OPS,
              "Unmaximizing %s just before freeing",
              window->desc);

  meta_window_config_set_maximized_directions (window->config, FALSE, FALSE);

  if (window->withdrawn)                /* See bug #137185 */
    {
      meta_window_config_update_rect (window->config,
                                      meta_window_get_maximize_restore_rect (window));
      set_net_wm_state (window);
    }
}

void
meta_window_maybe_apply_size_hints (MetaWindow   *window,
                                    MtkRectangle *target_rect)
{
  meta_window_frame_rect_to_client_rect (window, target_rect, target_rect);
  MetaSizeHints hints = meta_window_get_normal_hints (window);

  ensure_size_hints_satisfied (target_rect, &hints);
  meta_window_client_rect_to_frame_rect (window, target_rect, target_rect);
}

static void
unmaximize_window (Gr8ConfigDispatch *dispatch)
{
  MetaWindow *window = dispatch->window;
  MetaMaximizeFlags new_flags =
    meta_window_config_get_maximize_flags (dispatch->config);
  MetaMaximizeFlags directions = META_MAXIMIZE_NONE;
  gboolean unmaximize_horizontally, unmaximize_vertically;
  gboolean was_maximized_horizontally, was_maximized_vertically;

  g_return_if_fail (META_IS_WINDOW (window));
  g_return_if_fail (!window->override_redirect);

  directions = ~new_flags & META_MAXIMIZE_BOTH;

  /* At least one of the two directions ought to be set */
  unmaximize_horizontally = directions & META_MAXIMIZE_HORIZONTAL;
  unmaximize_vertically   = directions & META_MAXIMIZE_VERTICAL;
  g_assert (unmaximize_horizontally || unmaximize_vertically);

  if (unmaximize_horizontally && unmaximize_vertically)
    window->saved_maximize = FALSE;

  was_maximized_horizontally =
    meta_window_config_is_maximized_horizontally (window->config);
  was_maximized_vertically =
    meta_window_config_is_maximized_vertically (window->config);

  /* Only do something if the window isn't already maximized in the
   * given direction(s).
   */
  if ((unmaximize_horizontally && was_maximized_horizontally) ||
      (unmaximize_vertically && was_maximized_vertically))
    {
      MtkRectangle target_rect;
      MtkRectangle work_area;
      MtkRectangle old_frame_rect, old_buffer_rect;
      gboolean has_target_size;
      MetaPlaceFlag place_flags = META_PLACE_FLAG_NONE;
      MetaMoveResizeFlags flags = (META_MOVE_RESIZE_RESIZE_ACTION |
                                   META_MOVE_RESIZE_STATE_CHANGED |
                                   META_MOVE_RESIZE_UNMAXIMIZE);

      reset_pending_auto_maximize (window);

      meta_window_get_work_area_current_monitor (window, &work_area);
      meta_window_get_frame_rect (window, &old_frame_rect);
      meta_window_get_buffer_rect (window, &old_buffer_rect);

      if (unmaximize_vertically)
        meta_window_config_set_tile_mode (window->config, META_TILE_NONE);

      meta_topic (META_DEBUG_WINDOW_OPS,
                  "Unmaximizing %s%s",
                  window->desc,
                  unmaximize_horizontally && unmaximize_vertically ? "" :
                    unmaximize_horizontally ? " horizontally" :
                      unmaximize_vertically ? " vertically" : "BUGGGGG");

      meta_window_config_set_maximized_directions (
        window->config,
        was_maximized_horizontally && !unmaximize_horizontally,
        was_maximized_vertically && !unmaximize_vertically);

      /* Update the edge constraints */
      update_edge_constraints (window);

      /* recalc_features() will eventually clear the cached frame
       * extents, but we need the correct frame extents in the code below,
       * so invalidate the old frame extents manually up front.
       */
      meta_window_frame_size_changed (window);

      MetaSizeHints hints = meta_window_get_normal_hints (window);

      Gr8RestoreGeometry restore = {
        .frame = old_frame_rect,
        .saved = meta_window_get_maximize_restore_rect (window),
        .work_area = work_area,
        .min_width = hints.min_width,
        .min_height = hints.min_height,
        .axes = directions,
        .placed = window->placed,
      };

      restore.unconstrained_valid =
        meta_window_read_unconstrained_rect (window, &restore.unconstrained);

      /* Window's size hints may have changed while maximized, making
       * saved_rect invalid.  #329152
       * Do not enforce limits, if no previous 'saved_rect' has been stored.
       */
      has_target_size = prepare_restore_geometry (&restore, &target_rect,
                                                   &place_flags, &flags);
      if (has_target_size)
        {
          meta_window_maybe_apply_size_hints (window, &target_rect);
          flags |= META_MOVE_RESIZE_MOVE_ACTION;
        }

      /* Unmaximizing a fullscreen window should keep the size fullscreen */
      if (meta_window_is_fullscreen (window))
        {
          flags |= META_MOVE_RESIZE_CONSTRAIN;

          /* When the fullscreen window gets restored, use the target_rect
           * instead of the rect after maximization */
          if (has_target_size)
            store_restore_geometry (window, TRUE, target_rect);
        }

      meta_compositor_size_change_window (window->display->compositor, window,
                                          META_SIZE_CHANGE_UNMAXIMIZE,
                                          &old_frame_rect, &old_buffer_rect);

      if (window->unmanaging || gr8_config_is_superseded (dispatch))
        return;

      restore_window_geometry (window, flags, place_flags, target_rect,
                               has_target_size);

      if (window->unmanaging || gr8_config_is_superseded (dispatch))
        return;

      meta_window_recalc_features (window);
      if (window->unmanaging || gr8_config_is_superseded (dispatch))
        return;
      set_net_wm_state (window);
      if (window->monitor && !window->monitor->in_fullscreen)
        meta_display_queue_check_fullscreen (window->display);
    }
}

void
meta_window_set_unmaximize_flags (MetaWindow        *window,
                                  MetaMaximizeFlags  flags)
{
  g_autoptr (MetaWindowConfig) config = NULL;

  g_return_if_fail (META_IS_WINDOW (window));

  config = meta_window_config_new_from (window->config);
  meta_window_config_unset_maximize_flags (config, flags);

  meta_window_process_config (window, config);
}

void
meta_window_unmaximize (MetaWindow *window)
{
  g_return_if_fail (META_IS_WINDOW (window));
  g_return_if_fail (!window->override_redirect);

  meta_window_set_unmaximize_flags (window, META_MAXIMIZE_BOTH);
}

void
meta_window_make_above (MetaWindow  *window)
{
  g_return_if_fail (!window->override_redirect);

  meta_window_set_above (window, TRUE);
  meta_window_raise (window);
}

void
meta_window_unmake_above (MetaWindow  *window)
{
  g_return_if_fail (!window->override_redirect);

  meta_window_set_above (window, FALSE);
  meta_window_raise (window);
}

static void
meta_window_set_above (MetaWindow *window,
                       gboolean    new_value)
{
  new_value = new_value != FALSE;
  if (new_value == window->wm_state_above)
    return;

  window->wm_state_above = new_value;
  meta_window_update_layer (window);
  set_net_wm_state (window);
  meta_window_frame_size_changed (window);
  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_ABOVE]);
}

static void
set_fullscreen_state (MetaWindow  *window)
{
  meta_topic (META_DEBUG_WINDOW_OPS,
              "Fullscreening %s", window->desc);

  store_restore_geometry (window, TRUE,
                          meta_window_config_get_rect (window->config));
  meta_window_config_set_is_fullscreen (window->config, TRUE);
}

static void
raise_fullscreen_window (MetaWindow *window)
{
  meta_stack_freeze (window->display->stack);
  meta_window_raise (window);
  meta_stack_thaw (window->display->stack);
}

static void
publish_fullscreen_window (Gr8ConfigDispatch *dispatch)
{
  MetaWindow *window = dispatch->window;

  meta_window_recalc_features (window);
  if (window->unmanaging || gr8_config_is_superseded (dispatch))
    return;

  set_net_wm_state (window);

  /* For the auto-minimize feature, if we fail to get focus */
  meta_display_queue_check_fullscreen (window->display);

  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_FULLSCREEN]);
}

static void
animate_fullscreen_window (MetaWindow *window)
{
  MtkRectangle old_frame_rect, old_buffer_rect;

  meta_window_get_frame_rect (window, &old_frame_rect);
  meta_window_get_buffer_rect (window, &old_buffer_rect);

  meta_compositor_size_change_window (window->display->compositor,
                                      window, META_SIZE_CHANGE_FULLSCREEN,
                                      &old_frame_rect, &old_buffer_rect);
}

static void
unfullscreen_window (Gr8ConfigDispatch *dispatch)
{
  MetaWindow *window = dispatch->window;

  g_return_if_fail (!meta_window_config_get_is_fullscreen (dispatch->config));
  g_return_if_fail (META_IS_WINDOW (window));
  g_return_if_fail (!window->override_redirect);

  if (meta_window_is_fullscreen (window))
    {
      MtkRectangle old_frame_rect, old_buffer_rect, target_rect;
      gboolean has_target_size;
      MetaPlaceFlag place_flags = META_PLACE_FLAG_NONE;
      MetaMoveResizeFlags flags = (META_MOVE_RESIZE_RESIZE_ACTION |
                                   META_MOVE_RESIZE_STATE_CHANGED |
                                   META_MOVE_RESIZE_UNFULLSCREEN);

      meta_topic (META_DEBUG_WINDOW_OPS,
                  "Unfullscreening %s", window->desc);

      meta_window_config_set_is_fullscreen (window->config, FALSE);

      Gr8RestoreGeometry restore = {
        .saved = read_restore_geometry (window, TRUE),
        .placed = window->placed,
        .restore_fullscreen = TRUE,
      };
      restore.unconstrained_valid =
        meta_window_read_unconstrained_rect (window, &restore.unconstrained);
      has_target_size = prepare_restore_geometry (&restore, &target_rect,
                                                   &place_flags, &flags);

      meta_window_frame_size_changed (window);
      meta_window_get_frame_rect (window, &old_frame_rect);
      meta_window_get_buffer_rect (window, &old_buffer_rect);

      /* Window's size hints may have changed while maximized, making
       * saved_rect invalid.  #329152
       * Do not enforce limits, if no previous 'saved_rect' has been stored.
       */
      if (has_target_size)
        {
          meta_window_maybe_apply_size_hints (window, &target_rect);
          flags |= META_MOVE_RESIZE_MOVE_ACTION;
        }

      /* Need to update window->has_resize_func before we move_resize()
       */
      meta_window_recalc_features (window);
      if (window->unmanaging || gr8_config_is_superseded (dispatch))
        return;
      set_net_wm_state (window);

      meta_compositor_size_change_window (window->display->compositor,
                                          window, META_SIZE_CHANGE_UNFULLSCREEN,
                                          &old_frame_rect, &old_buffer_rect);

      if (window->unmanaging || gr8_config_is_superseded (dispatch))
        return;

      restore_window_geometry (window, flags, place_flags, target_rect,
                               has_target_size);
    }
}

static void
meta_window_clear_fullscreen_monitors (MetaWindow *window)
{
  window->fullscreen_monitors.top = NULL;
  window->fullscreen_monitors.bottom = NULL;
  window->fullscreen_monitors.left = NULL;
  window->fullscreen_monitors.right = NULL;
}

void
meta_window_update_fullscreen_monitors (MetaWindow         *window,
                                        MetaLogicalMonitor *top,
                                        MetaLogicalMonitor *bottom,
                                        MetaLogicalMonitor *left,
                                        MetaLogicalMonitor *right)
{
  if (top && bottom && left && right)
    {
      window->fullscreen_monitors.top = top;
      window->fullscreen_monitors.bottom = bottom;
      window->fullscreen_monitors.left = left;
      window->fullscreen_monitors.right = right;
    }
  else
    {
      meta_window_clear_fullscreen_monitors (window);
    }

  if (meta_window_is_fullscreen (window))
    {
      meta_window_queue (window, META_QUEUE_MOVE_RESIZE);
    }
}

gboolean
meta_window_has_fullscreen_monitors (MetaWindow *window)
{
  return window->fullscreen_monitors.top != NULL;
}

void
meta_window_adjust_fullscreen_monitor_rect (MetaWindow   *window,
                                            MtkRectangle *monitor_rect)
{
  MetaWindowClass *window_class = META_WINDOW_GET_CLASS (window);

  if (window_class->adjust_fullscreen_monitor_rect)
    window_class->adjust_fullscreen_monitor_rect (window, monitor_rect);
}

static gboolean
unminimize_func (MetaWindow *window,
                 void       *data)
{
  meta_window_unminimize (window);
  return TRUE;
}

static void
unminimize_window_and_all_transient_parents (MetaWindow *window)
{
  meta_window_unminimize (window);
  meta_window_foreach_ancestor (window, unminimize_func, NULL);
}

enum
{
  GR8_ACTIVATION_TIMESTAMP_ALLOW_SWITCH,
  GR8_ACTIVATION_TIMESTAMP_ROUNDTRIP,
  GR8_ACTIVATION_TIMESTAMP_DEMAND_ATTENTION,
};

enum
{
  GR8_ACTIVATION_WORKSPACE_KEEP,
  GR8_ACTIVATION_WORKSPACE_MOVE_TRANSIENT,
  GR8_ACTIVATION_WORKSPACE_DEMAND_ATTENTION,
};

__attribute__ ((visibility ("hidden")))
guint gr8_activation_timestamp_policy (guint32 timestamp,
                                       guint32 last_user_time);

__attribute__ ((visibility ("hidden")))
guint gr8_activation_workspace_policy (gboolean allow_workspace_switch,
                                       gboolean is_transient,
                                       gboolean on_all_workspaces,
                                       gboolean on_requested_workspace);

__attribute__ ((visibility ("hidden")))
gboolean gr8_activation_should_raise (gboolean raise_on_click,
                                      gboolean source_is_pager);

void
meta_window_activate_full (MetaWindow     *window,
                           guint32         timestamp,
                           MetaClientType  source_indication,
                           MetaWorkspace  *workspace)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;
  gboolean allow_workspace_switch;

  if (window->unmanaging)
    {
      g_warning ("Trying to activate unmanaged window '%s'", window->desc);
      return;
    }

  meta_topic (META_DEBUG_FOCUS,
              "_NET_ACTIVE_WINDOW message sent for %s at time %u "
              "by client type %u.",
              window->desc, timestamp, source_indication);

  switch (gr8_activation_timestamp_policy (timestamp,
                                           meta_display_get_last_user_time (window->display)))
    {
    case GR8_ACTIVATION_TIMESTAMP_ALLOW_SWITCH:
      allow_workspace_switch = TRUE;
      break;
    case GR8_ACTIVATION_TIMESTAMP_ROUNDTRIP:
      allow_workspace_switch = FALSE;
      timestamp = meta_display_get_current_time_roundtrip (window->display);
      break;
    case GR8_ACTIVATION_TIMESTAMP_DEMAND_ATTENTION:
      meta_topic (META_DEBUG_FOCUS,
                  "last_user_time (%u) is more recent; ignoring "
                  " _NET_ACTIVE_WINDOW message.",
                  meta_display_get_last_user_time (window->display));
      meta_window_set_demands_attention (window);
      return;
    default:
      g_assert_not_reached ();
    }

  meta_window_set_user_time (window, timestamp);

  /* disable show desktop mode unless we're a desktop component */
  maybe_leave_show_desktop_mode (window);

  /* Get window on current or given workspace */
  if (workspace == NULL)
    workspace = meta_workspace_manager_get_active_workspace (workspace_manager);

  switch (gr8_activation_workspace_policy (allow_workspace_switch,
                                           meta_window_get_transient_for (window) != NULL,
                                           window->on_all_workspaces,
                                           meta_window_located_on_workspace (window, workspace)))
    {
    case GR8_ACTIVATION_WORKSPACE_KEEP:
      break;
    case GR8_ACTIVATION_WORKSPACE_MOVE_TRANSIENT:
      meta_window_change_workspace (window, workspace);
      break;
    case GR8_ACTIVATION_WORKSPACE_DEMAND_ATTENTION:
      meta_window_set_demands_attention (window);
      return;
    default:
      g_assert_not_reached ();
    }

  unminimize_window_and_all_transient_parents (window);

  if (gr8_activation_should_raise (meta_prefs_get_raise_on_click (),
                                   source_indication == META_CLIENT_TYPE_PAGER))
    meta_window_raise (window);

  meta_topic (META_DEBUG_FOCUS,
              "Focusing window %s due to activation",
              window->desc);

  if (meta_window_located_on_workspace (window, workspace))
    meta_window_focus (window, timestamp);
  else
    meta_workspace_activate_with_focus (window->workspace, window, timestamp);

  meta_display_maybe_update_sticky_mouse_focus (window->display);

  meta_window_check_alive (window, timestamp);
}

/* This function exists since most of the functionality in window_activate
 * is useful for Mutter, but Mutter shouldn't need to specify a client
 * type for itself.  ;-)
 */
void
meta_window_activate (MetaWindow     *window,
                      guint32         timestamp)
{
  g_return_if_fail (!window->override_redirect);

  /* We're not really a pager, but the behavior we want is the same as if
   * we were such.  If we change the pager behavior later, we could revisit
   * this and just add extra flags to window_activate.
   */
  meta_window_activate_full (window, timestamp, META_CLIENT_TYPE_PAGER, NULL);
}

void
meta_window_activate_with_workspace (MetaWindow     *window,
                                     guint32         timestamp,
                                     MetaWorkspace  *workspace)
{
  g_return_if_fail (!window->override_redirect);

  meta_window_activate_full (window, timestamp, META_CLIENT_TYPE_APPLICATION,
                             workspace);
}

/**
 * meta_window_updates_are_frozen:
 * @window: a #MetaWindow
 *
 * Gets whether the compositor should be updating the window contents;
 * window content updates may be frozen at client request by setting
 * an odd value in the extended _NET_WM_SYNC_REQUEST_COUNTER counter
 * by the window manager during a resize operation while waiting for
 * the client to redraw.
 *
 * Return value: %TRUE if updates are currently frozen
 */
gboolean
meta_window_updates_are_frozen (MetaWindow *window)
{
  return META_WINDOW_GET_CLASS (window)->are_updates_frozen (window);
}

static void
meta_window_reposition (MetaWindow *window)
{
  MtkRectangle frame_rect;

  frame_rect = meta_window_config_get_rect (window->config);
  meta_window_move_resize (window,
                           (META_MOVE_RESIZE_MOVE_ACTION |
                            META_MOVE_RESIZE_RESIZE_ACTION |
                            META_MOVE_RESIZE_CONSTRAIN),
                           frame_rect);
}

/**
 * meta_window_get_monitor:
 * @window: a #MetaWindow
 *
 * Gets index of the monitor that this window is on.
 *
 * Return Value: The index of the monitor in the screens monitor list, or -1
 * if the window has been recently unmanaged and does not have a monitor.
 */
int
meta_window_get_monitor (MetaWindow *window)
{
  if (!window->monitor)
    return -1;

  return window->monitor->number;
}

MetaLogicalMonitor *
meta_window_get_main_logical_monitor (MetaWindow *window)
{
  return window->monitor;
}

MetaLogicalMonitor *
meta_window_get_highest_scale_monitor (MetaWindow *window)
{
  return window->highest_scale_monitor;
}

static MetaLogicalMonitor *
find_monitor_by_id (MetaWindow                 *window,
                    const MetaLogicalMonitorId *id)
{
  MetaBackend *backend = backend_from_window (window);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  GList *logical_monitors, *l;

  if (!id)
    return NULL;

  logical_monitors =
    meta_monitor_manager_get_logical_monitors (monitor_manager);

  for (l = logical_monitors; l; l = l->next)
    {
      MetaLogicalMonitor *logical_monitor = l->data;
      const MetaLogicalMonitorId *other_id =
        meta_logical_monitor_get_id (logical_monitor);

      if (meta_logical_monitor_id_equal (id, other_id))
        return logical_monitor;
    }

  return NULL;
}

MetaLogicalMonitor *
meta_window_find_monitor_from_id (MetaWindow *window)
{
  MetaContext *context = meta_display_get_context (window->display);
  MetaBackend *backend = meta_context_get_backend (context);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *old_monitor = window->monitor;
  MetaLogicalMonitor *new_monitor;

  new_monitor = find_monitor_by_id (window, window->preferred_logical_monitor);

  if (old_monitor && !new_monitor)
    {
      new_monitor = find_monitor_by_id (window,
                                        meta_logical_monitor_get_id (old_monitor));
    }

  if (!new_monitor)
    {
      new_monitor =
        meta_monitor_manager_get_primary_logical_monitor (monitor_manager);
    }

  return new_monitor;
}

/* This is called when the monitor setup has changed. The window->monitor
 * reference is still "valid", but refer to the previous monitor setup */
void
meta_window_update_for_monitors_changed (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
#ifndef G_DISABLE_ASSERT
  MetaContext *context = meta_display_get_context (window->display);
  MetaBackend *backend = meta_context_get_backend (context);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
#endif
  g_autoptr (MetaWindow) held_window = NULL;
  MetaLogicalMonitor *old, *new;
  guint64 layout_serial;

  if (window->unmanaging)
    return;

  held_window = g_object_ref (window);
  layout_serial = gr8_window_geometry_update_layout (&priv->geometry_state);

  if (meta_window_has_fullscreen_monitors (window))
    meta_window_clear_fullscreen_monitors (window);

  if (window->override_redirect || window->type == META_WINDOW_DESKTOP)
    {
      meta_window_update_monitor (window,
                                  META_WINDOW_UPDATE_MONITOR_FLAGS_FORCE);
      if (!window->unmanaging &&
          layout_serial == gr8_window_geometry_generations (&priv->geometry_state).layout)
        g_set_object (&window->target_monitor, window->monitor);
      goto out;
    }

  old = window->monitor;
  new = meta_window_find_monitor_from_id (window);

  if (meta_window_config_get_tile_mode (window->config) != META_TILE_NONE)
    {
      int new_monitor_number;

      if (new)
        new_monitor_number = new->number;
      else
        new_monitor_number = -1;

      meta_window_config_set_tile_monitor_number (window->config,
                                                  new_monitor_number);
    }

  g_set_object (&window->target_monitor, new);

  if (new && old)
    {
      /* This will eventually reach meta_window_update_monitor that
       * will send leave/enter-monitor events. The old != new monitor
       * check will always fail (due to the new logical_monitors set) so
       * we will always send the events, even if the new and old monitor
       * index is the same. That is right, since the enumeration of the
       * monitors changed and the same index could be refereing
       * to a different monitor. */
      meta_window_move_between_rects (window,
                                      META_MOVE_RESIZE_FORCE_UPDATE_MONITOR,
                                      &old->rect,
                                      &new->rect);
    }
  else
    {
      meta_window_update_monitor (window,
                                  META_WINDOW_UPDATE_MONITOR_FLAGS_FORCE);
    }

out:
  if (window->unmanaging ||
      layout_serial != gr8_window_geometry_generations (&priv->geometry_state).layout)
    return;

  g_assert (!window->monitor ||
            g_list_find (meta_monitor_manager_get_logical_monitors (monitor_manager),
                         window->monitor));

  /* Logical monitor objects are reused across configuration changes, so
   * window->monitor may still point at the same object even though its
   * "is primary" state changed. With workspaces-only-on-primary the sticky
   * state derives from that state, and it is otherwise only re-derived when
   * window->monitor changes identity, so re-evaluate it unconditionally
   * here, once the new configuration is fully in place. This is a no-op if
   * the derived state didn't actually change.
   */
  meta_window_on_all_workspaces_changed (window);
}

typedef struct
{
  MetaWindow *window;
  MetaLogicalMonitor *old;
  MetaLogicalMonitor *selected;
  MetaWindowUpdateMonitorFlags flags;
  guint64 layout_serial;
  guint64 transition_serial;
} Gr8MonitorTransition;

enum
{
  GR8_MONITOR_SELECT_MAIN,
  GR8_MONITOR_UPDATE_STICKY,
  GR8_MONITOR_JOIN_ACTIVE_WORKSPACE,
  GR8_MONITOR_UPDATE_BACKEND_SCALE,
  GR8_MONITOR_LEAVE_OLD,
  GR8_MONITOR_ENTER_NEW,
  GR8_MONITOR_NOTIFY_MAIN,
  GR8_MONITOR_RECALCULATE_FEATURES,
  GR8_MONITOR_CHECK_FULLSCREEN,
  GR8_MONITOR_SELECT_HIGHEST_SCALE,
  GR8_MONITOR_NOTIFY_HIGHEST_SCALE,
};

enum
{
  GR8_MONITOR_CURRENT = 1 << 0,
  GR8_MONITOR_MAIN_CHANGED = 1 << 1,
  GR8_MONITOR_HAS_OLD = 1 << 2,
  GR8_MONITOR_HAS_NEW = 1 << 3,
  GR8_MONITOR_ACTIVE_WORKSPACE_REQUIRED = 1 << 4,
  GR8_MONITOR_HIGHEST_SCALE_CHANGED = 1 << 5,
};

__attribute__ ((visibility ("hidden")))
void gr8_update_window_monitor (gpointer  context,
                                guint     flags,
                                guint   (*apply) (gpointer, guint));

static gboolean
gr8_monitor_transition_is_current (const Gr8MonitorTransition *transition)
{
  MetaWindow *window = transition->window;
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return !window->unmanaging &&
         gr8_window_monitor_is_current (&priv->geometry_state,
                                        transition->layout_serial,
                                        transition->transition_serial);
}

static guint
gr8_apply_monitor_effect (gpointer context,
                          guint    effect)
{
  Gr8MonitorTransition *transition = context;
  MetaWindow *window = transition->window;
  guint status = 0;

  switch (effect)
    {
    case GR8_MONITOR_SELECT_MAIN:
      {
        MetaWindowPrivate *priv = meta_window_get_instance_private (window);

        META_WINDOW_GET_CLASS (window)->update_main_monitor (window, transition->flags);
        if (!gr8_monitor_transition_is_current (transition))
          return 0;

        g_set_object (&transition->selected, window->monitor);
        if (transition->old != transition->selected)
          {
            transition->transition_serial =
              gr8_window_geometry_select_monitor (&priv->geometry_state);
            status |= GR8_MONITOR_MAIN_CHANGED;
          }
        if (transition->old)
          status |= GR8_MONITOR_HAS_OLD;
        if (transition->selected)
          status |= GR8_MONITOR_HAS_NEW;
      }
      break;
    case GR8_MONITOR_UPDATE_STICKY:
      {
        MetaWorkspaceManager *manager;

        meta_window_on_all_workspaces_changed (window);
        if (!gr8_monitor_transition_is_current (transition))
          return 0;

        manager = window->display->workspace_manager;
        if (meta_prefs_get_workspaces_only_on_primary () &&
            window->monitor && meta_window_is_on_primary_monitor (window) &&
            meta_workspace_manager_get_active_workspace (manager) && meta_workspace_manager_get_active_workspace (manager) != window->workspace)
          status |= GR8_MONITOR_ACTIVE_WORKSPACE_REQUIRED;
      }
      break;
    case GR8_MONITOR_JOIN_ACTIVE_WORKSPACE:
      {
        /* Keep a visible user-moved window on the active workspace when it
         * returns to the primary monitor. Hold the workspace during signals. */
        MetaWorkspace *workspace = g_object_ref (meta_workspace_manager_get_active_workspace (window->display->workspace_manager));

        meta_window_change_workspace (window, workspace);
        g_object_unref (workspace);
      }
      break;
    case GR8_MONITOR_UPDATE_BACKEND_SCALE:
      META_WINDOW_GET_CLASS (window)->main_monitor_changed (window, transition->old);
      break;
    case GR8_MONITOR_LEAVE_OLD:
      g_signal_emit_by_name (window->display, "window-left-monitor",
                             transition->old->number, window);
      break;
    case GR8_MONITOR_ENTER_NEW:
      g_signal_emit_by_name (window->display, "window-entered-monitor",
                             transition->selected->number, window);
      break;
    case GR8_MONITOR_NOTIFY_MAIN:
      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_MAIN_MONITOR]);
      break;
    case GR8_MONITOR_RECALCULATE_FEATURES:
      /* The work area changes the maximize capability. */
      meta_window_recalc_features (window);
      break;
    case GR8_MONITOR_CHECK_FULLSCREEN:
      meta_display_queue_check_fullscreen (window->display);
      break;
    case GR8_MONITOR_SELECT_HIGHEST_SCALE:
      {
        MetaLogicalMonitor *monitor;
        int width, height;

        meta_window_config_get_size (window->config, &width, &height);
        monitor = width > 0 && height > 0
          ? meta_window_find_highest_scale_monitor_from_frame_rect (window)
          : window->monitor;
        if (g_set_object (&window->highest_scale_monitor, monitor))
          status |= GR8_MONITOR_HIGHEST_SCALE_CHANGED;
      }
      break;
    case GR8_MONITOR_NOTIFY_HIGHEST_SCALE:
      g_signal_emit (window, window_signals[HIGHEST_SCALE_MONITOR_CHANGED], 0);
      break;
    default:
      g_assert_not_reached ();
    }

  if (!gr8_monitor_transition_is_current (transition) ||
      transition->selected != window->monitor)
    return 0;

  return GR8_MONITOR_CURRENT | status;
}

void
meta_window_update_monitor (MetaWindow                   *window,
                            MetaWindowUpdateMonitorFlags  flags)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  g_autoptr (MetaWindow) held_window = NULL;
  Gr8WindowGeometryGenerations current =
    gr8_window_geometry_generations (&priv->geometry_state);
  Gr8MonitorTransition transition = {
    .window = window,
    .flags = flags,
    .layout_serial = current.layout,
    .transition_serial = current.monitor,
  };

  if (window->unmanaging)
    return;

  held_window = g_object_ref (window);
  g_set_object (&transition.old, window->monitor);
  gr8_update_window_monitor (&transition, flags, gr8_apply_monitor_effect);
  g_clear_object (&transition.selected);
  g_clear_object (&transition.old);
}

typedef struct
{
  MetaWindow *window;
  MetaMoveResizeFlags flags;
  MetaPlaceFlag place_flags;
  Gr8WindowGeometryGenerations generations;
  guint64 config_serial;
} Gr8GeometryOperation;

static gboolean
gr8_geometry_is_current (gconstpointer context)
{
  const Gr8GeometryOperation *operation = context;
  MetaWindow *window = operation->window;
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return !window->unmanaging &&
         gr8_window_geometry_is_current (&priv->geometry_state, &operation->generations) &&
         operation->config_serial == gr8_window_config_generation (&priv->config_slot);
}

typedef struct
{
  MtkRectangle unconstrained;
  MtkRectangle constrained;
  MtkRectangle temporary;
  MtkRectangle origin_area;
  MtkRectangle target_area;
  MetaGravity gravity;
  int wayland_scale;
  int rel_x, rel_y;
  MetaMoveResizeResultFlags result;
  MetaWindowUpdateMonitorFlags monitor_flags;
  gboolean remember_monitor;
  gboolean did_placement;
} Gr8Geometry;

enum
{
  GR8_GEOMETRY_NOTIFY_POSITION,
  GR8_GEOMETRY_NOTIFY_SIZE,
  GR8_GEOMETRY_SAVE_UNCONSTRAINED,
  GR8_GEOMETRY_SYNC_COMPOSITOR,
  GR8_GEOMETRY_REFRESH_MONITOR,
  GR8_GEOMETRY_MOVE_ATTACHED,
  GR8_GEOMETRY_UPDATE_TILE_MATCHES,
  GR8_GEOMETRY_SNAPSHOT,
  GR8_GEOMETRY_UNQUEUE,
  GR8_GEOMETRY_CONSTRAIN,
  GR8_GEOMETRY_RESOLVE_PLACEMENT,
  GR8_GEOMETRY_APPLY_BACKEND,
  GR8_GEOMETRY_REBASE_PROTOCOL,
};

enum
{
  GR8_GEOMETRY_CURRENT = 1 << 0,
  GR8_GEOMETRY_LIVE = 1 << 1,
  GR8_GEOMETRY_PLACED = 1 << 2,
  GR8_GEOMETRY_HAS_MONITOR = 1 << 3,
  GR8_GEOMETRY_TIED_TO_DRAG = 1 << 4,
  GR8_GEOMETRY_FLOATING = 1 << 5,
  GR8_GEOMETRY_HAS_ORIGIN_AREA = 1 << 6,
  GR8_GEOMETRY_HAS_TARGET_AREA = 1 << 7,
};

G_STATIC_ASSERT (META_MOVE_RESIZE_RESULT_MOVED == 1 << 0);
G_STATIC_ASSERT (META_MOVE_RESIZE_RESULT_RESIZED == 1 << 1);
G_STATIC_ASSERT (META_MOVE_RESIZE_RESULT_STATE_CHANGED == 1 << 3);
G_STATIC_ASSERT (META_MOVE_RESIZE_RESULT_UPDATE_UNCONSTRAINED == 1 << 4);
G_STATIC_ASSERT (META_MOVE_RESIZE_CONFIGURE_REQUEST == 1 << 0);
G_STATIC_ASSERT (META_MOVE_RESIZE_USER_ACTION == 1 << 1);
G_STATIC_ASSERT (META_MOVE_RESIZE_MOVE_ACTION == 1 << 2);
G_STATIC_ASSERT (META_MOVE_RESIZE_RESIZE_ACTION == 1 << 3);
G_STATIC_ASSERT (META_MOVE_RESIZE_WAYLAND_FINISH_MOVE_RESIZE == 1 << 4);
G_STATIC_ASSERT (META_MOVE_RESIZE_FORCE_UPDATE_MONITOR == 1 << 10);
G_STATIC_ASSERT (META_MOVE_RESIZE_CONSTRAIN == 1 << 13);
G_STATIC_ASSERT (META_MOVE_RESIZE_WAYLAND_FORCE_CONFIGURE == 1 << 15);
G_STATIC_ASSERT (META_PLACE_FLAG_CALCULATE == 1 << 2);
G_STATIC_ASSERT (META_WINDOW_UPDATE_MONITOR_FLAGS_USER_OP == 1 << 0);
G_STATIC_ASSERT (META_WINDOW_UPDATE_MONITOR_FLAGS_FORCE == 1 << 1);
G_STATIC_ASSERT (sizeof (MetaGravity) == sizeof (guint));
G_STATIC_ASSERT (sizeof (MetaMoveResizeResultFlags) == sizeof (guint));
G_STATIC_ASSERT (sizeof (MetaWindowUpdateMonitorFlags) == sizeof (guint));

__attribute__ ((visibility ("hidden")))
gboolean gr8_move_resize_window (gpointer      context,
                                 MtkRectangle  requested,
                                 guint         flags,
                                 guint         place_flags,
                                 MtkRectangle *output,
                                 guint       (*apply) (gpointer, guint, Gr8Geometry *));

static void
gr8_notify_geometry (MetaWindow *window,
                     gboolean    resized)
{
  if (meta_is_topic_enabled (META_DEBUG_WINDOW_STATE))
    {
      MtkRectangle rect = meta_window_config_get_rect (window->config);
      MtkRectangle buffer_rect;

      meta_window_get_buffer_rect (window, &buffer_rect);
      if (resized)
        meta_topic (META_DEBUG_WINDOW_STATE,
                    "Moved window %s resized: frame size=%dx%d, buffer size=%dx%d",
                    window->desc, rect.width, rect.height,
                    buffer_rect.width, buffer_rect.height);
      else
        meta_topic (META_DEBUG_WINDOW_STATE,
                    "Moved window %s moved: frame position=%d, %d, buffer position=%d, %d",
                    window->desc, rect.x, rect.y, buffer_rect.x, buffer_rect.y);
    }

  g_signal_emit (window, window_signals[resized ? SIZE_CHANGED : POSITION_CHANGED], 0);
}

static void
gr8_refresh_geometry_monitor (Gr8GeometryOperation        *operation,
                              MetaWindowUpdateMonitorFlags flags,
                              gboolean                     remember_monitor)
{
  MetaWindow *window = operation->window;
  g_autoptr (MetaLogicalMonitor) old = NULL;
  g_autoptr (MetaLogicalMonitorId) old_id = NULL;

  g_set_object (&old, window->monitor);
  if (old && remember_monitor)
    old_id = meta_logical_monitor_dup_id (old);

  meta_window_update_monitor (window, flags);
  if (!gr8_geometry_is_current (operation))
    return;

  if (old_id && window->monitor)
    {
      const MetaLogicalMonitorId *new_id = meta_logical_monitor_get_id (window->monitor);

      if (new_id && !meta_logical_monitor_id_equal (old_id, new_id))
        {
          g_clear_pointer (&window->preferred_logical_monitor,
                           meta_logical_monitor_id_free);
          window->preferred_logical_monitor = meta_logical_monitor_id_dup (new_id);
        }
    }

  if (old != window->monitor)
    g_set_object (&window->target_monitor, window->monitor);
}

static void
gr8_read_geometry (const Gr8GeometryOperation *operation,
                   Gr8Geometry                *geometry)
{
  MetaWindow *window = operation->window;

  geometry->temporary = meta_window_config_get_rect (window->config);
  geometry->gravity = meta_window_get_gravity (window);
  geometry->wayland_scale = 1;
  if (operation->flags & META_MOVE_RESIZE_WAYLAND_FINISH_MOVE_RESIZE)
    geometry->wayland_scale = meta_window_wayland_get_geometry_scale (window);
  geometry->rel_x = window->placement.rule ? window->placement.pending.rel_x : 0;
  geometry->rel_y = window->placement.rule ? window->placement.pending.rel_y : 0;
}

static guint
gr8_geometry_state (MetaWindow *window)
{
  guint status = 0;

  if (window->placed)
    status |= GR8_GEOMETRY_PLACED;
  if (window->monitor)
    status |= GR8_GEOMETRY_HAS_MONITOR;
  if (meta_window_is_tied_to_drag (window))
    status |= GR8_GEOMETRY_TIED_TO_DRAG;
  if (meta_window_config_is_floating (window->config))
    status |= GR8_GEOMETRY_FLOATING;

  return status;
}

static gboolean
gr8_move_attached_window (MetaWindow *window,
                          gpointer    context)
{
  if (!gr8_geometry_is_current (context))
    return G_SOURCE_REMOVE;

  if (!window->hidden &&
      (meta_window_is_attached_dialog (window) ||
       meta_window_get_placement_rule (window)))
    meta_window_reposition (window);

  return gr8_geometry_is_current (context);
}

static guint
gr8_apply_geometry_effect (gpointer     context,
                           guint        effect,
                           Gr8Geometry *geometry)
{
  Gr8GeometryOperation *operation = context;
  MetaWindow *window = operation->window;
  guint status = 0;

  switch (effect)
    {
    case GR8_GEOMETRY_SNAPSHOT:
      gr8_read_geometry (operation, geometry);
      status = gr8_geometry_state (window);
      break;
    case GR8_GEOMETRY_UNQUEUE:
      meta_window_unqueue (window, META_QUEUE_MOVE_RESIZE);
      break;
    case GR8_GEOMETRY_CONSTRAIN:
      {
        MtkRectangle old_rect;

        geometry->rel_x = 0;
        geometry->rel_y = 0;
        meta_window_get_frame_rect (window, &old_rect);
        if (!meta_window_constrain (window, operation->flags, operation->place_flags,
                                    geometry->gravity, &old_rect, &geometry->constrained,
                                    &geometry->temporary, &geometry->rel_x, &geometry->rel_y,
                                    gr8_geometry_is_current, operation))
          return window->unmanaging ? 0 : GR8_GEOMETRY_LIVE;
        if (gr8_geometry_is_current (operation))
          status = gr8_geometry_state (window);
      }
      break;
    case GR8_GEOMETRY_RESOLVE_PLACEMENT:
      {
        MetaMonitorManager *manager =
          meta_backend_get_monitor_manager (backend_from_window (window));
        MetaLogicalMonitor *from =
          meta_monitor_manager_get_logical_monitor_from_rect (manager, &geometry->unconstrained);
        MetaLogicalMonitor *to =
          meta_monitor_manager_get_logical_monitor_from_rect (manager, &geometry->constrained);

        if (to && from != to)
          {
            geometry->target_area = to->rect;
            status |= GR8_GEOMETRY_HAS_TARGET_AREA;
            if (from)
              {
                geometry->origin_area = from->rect;
                status |= GR8_GEOMETRY_HAS_ORIGIN_AREA;
              }
          }
      }
      break;
    case GR8_GEOMETRY_REBASE_PROTOCOL:
      {
        MetaWindowPrivate *priv = meta_window_get_instance_private (window);

        if (window->unmanaging ||
            !gr8_window_geometry_rebase (&priv->geometry_state, &operation->generations))
          return 0;

        operation->config_serial = gr8_window_config_generation (&priv->config_slot);
        gr8_read_geometry (operation, geometry);
        if (window->placement.rule &&
            window->placement.state == META_PLACEMENT_STATE_CONSTRAINED_FINISHED)
          {
            geometry->rel_x = window->placement.current.rel_x;
            geometry->rel_y = window->placement.current.rel_y;
          }
      }
      break;
    case GR8_GEOMETRY_APPLY_BACKEND:
      META_WINDOW_GET_CLASS (window)->move_resize_internal (window,
                                                            geometry->unconstrained,
                                                            geometry->constrained,
                                                            geometry->temporary,
                                                            geometry->rel_x,
                                                            geometry->rel_y,
                                                            operation->flags,
                                                            &geometry->result);
      break;
    case GR8_GEOMETRY_NOTIFY_POSITION:
      gr8_notify_geometry (window, FALSE);
      break;
    case GR8_GEOMETRY_NOTIFY_SIZE:
      gr8_notify_geometry (window, TRUE);
      break;
    case GR8_GEOMETRY_SAVE_UNCONSTRAINED:
      {
        MetaWindowPrivate *priv = meta_window_get_instance_private (window);

        gr8_window_unconstrained_publish (&priv->unconstrained,
                                         geometry->unconstrained);
        break;
      }
    case GR8_GEOMETRY_SYNC_COMPOSITOR:
      {
        MetaWindowPrivate *priv = meta_window_get_instance_private (window);

        if (gr8_window_presentation_registered (&priv->presentation))
          meta_compositor_sync_window_geometry (window->display->compositor,
                                                window, geometry->did_placement);
      }
      break;
    case GR8_GEOMETRY_REFRESH_MONITOR:
      gr8_refresh_geometry_monitor (operation, geometry->monitor_flags,
                                   geometry->remember_monitor);
      break;
    case GR8_GEOMETRY_MOVE_ATTACHED:
      meta_window_foreach_transient (window, gr8_move_attached_window, operation);
      break;
    case GR8_GEOMETRY_UPDATE_TILE_MATCHES:
      meta_stack_update_window_tile_matches (window->display->stack,
                                             meta_workspace_manager_get_active_workspace (window->display->workspace_manager));
      break;
    default:
      g_assert_not_reached ();
    }

  if (window->unmanaging)
    return 0;
  if (!gr8_geometry_is_current (operation))
    return GR8_GEOMETRY_LIVE;

  return GR8_GEOMETRY_CURRENT | GR8_GEOMETRY_LIVE | status;
}

gboolean
meta_window_move_resize_internal (MetaWindow          *window,
                                  MetaMoveResizeFlags  flags,
                                  MetaPlaceFlag        place_flags,
                                  MtkRectangle         frame_rect,
                                  MtkRectangle        *result_rect)
{
  /* Backend virtual methods take frame coordinates. The X11 implementation
   * accounts for frame and client extents when sending the request. */
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  g_autoptr (MetaWindow) held_window = NULL;
  Gr8GeometryOperation operation;

  g_return_val_if_fail (!window->override_redirect, FALSE);
  g_warn_if_fail (priv->is_ready);
  g_assert (flags & (META_MOVE_RESIZE_MOVE_ACTION |
                     META_MOVE_RESIZE_RESIZE_ACTION |
                     META_MOVE_RESIZE_WAYLAND_FINISH_MOVE_RESIZE));

  if (window->unmanaging)
    return FALSE;

  held_window = g_object_ref (window);
  operation = (Gr8GeometryOperation) {
    .window = window,
    .flags = flags,
    .place_flags = place_flags,
    .generations = gr8_window_geometry_begin (&priv->geometry_state,
                                             flags & META_MOVE_RESIZE_WAYLAND_FINISH_MOVE_RESIZE),
    .config_serial = gr8_window_config_generation (&priv->config_slot),
  };

  return gr8_move_resize_window (&operation, frame_rect, flags, place_flags,
                                 result_rect, gr8_apply_geometry_effect);
}

void
meta_window_move_resize (MetaWindow          *window,
                         MetaMoveResizeFlags  flags,
                         MtkRectangle         rect)
{
  meta_window_move_resize_internal (window,
                                    flags,
                                    META_PLACE_FLAG_NONE,
                                    rect,
                                    NULL);
}

/**
 * meta_window_move_frame:
 * @window: a #MetaWindow
 * @user_op: bool to indicate whether or not this is a user operation
 * @root_x_nw: desired x pos
 * @root_y_nw: desired y pos
 *
 * Moves the window to the desired location on window's assigned
 * workspace, using the northwest edge of the frame as the reference,
 * instead of the actual window's origin, but only if a frame is present.
 *
 * Otherwise, acts identically to meta_window_move().
 */
void
meta_window_move_frame (MetaWindow *window,
                        gboolean    user_op,
                        int         root_x_nw,
                        int         root_y_nw)
{
  MetaMoveResizeFlags flags;
  MtkRectangle rect = { root_x_nw, root_y_nw, 0, 0 };

  g_return_if_fail (!window->override_redirect);

  flags = ((user_op ? META_MOVE_RESIZE_USER_ACTION : 0) |
           META_MOVE_RESIZE_MOVE_ACTION |
           META_MOVE_RESIZE_CONSTRAIN);
  meta_window_move_resize (window, flags, rect);
}

static void
meta_window_move_between_rects (MetaWindow          *window,
                                MetaMoveResizeFlags  move_resize_flags,
                                const MtkRectangle  *old_area,
                                const MtkRectangle  *new_area)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  MtkRectangle unconstrained_rect =
    gr8_window_unconstrained_relocate (&priv->unconstrained, old_area, new_area);

  meta_window_move_resize (window,
                           (move_resize_flags |
                            META_MOVE_RESIZE_MOVE_ACTION |
                            META_MOVE_RESIZE_RESIZE_ACTION |
                            META_MOVE_RESIZE_CONSTRAIN),
                           unconstrained_rect);
}

/**
 * meta_window_move_resize_frame:
 * @window: a #MetaWindow
 * @user_op: bool to indicate whether or not this is a user operation
 * @root_x_nw: new x
 * @root_y_nw: new y
 * @w: desired width
 * @h: desired height
 *
 * Resizes the window so that its outer bounds (including frame)
 * fit within the given rect
 */
void
meta_window_move_resize_frame (MetaWindow  *window,
                               gboolean     user_op,
                               int          root_x_nw,
                               int          root_y_nw,
                               int          w,
                               int          h)
{
  MetaMoveResizeFlags flags;
  MtkRectangle rect = { root_x_nw, root_y_nw, w, h };

  g_return_if_fail (!window->override_redirect);

  flags = ((user_op ? META_MOVE_RESIZE_USER_ACTION : 0) |
           META_MOVE_RESIZE_MOVE_ACTION |
           META_MOVE_RESIZE_RESIZE_ACTION |
           META_MOVE_RESIZE_CONSTRAIN);

  meta_window_move_resize (window, flags, rect);
}

void
meta_window_move_to_monitor_internal (MetaWindow          *window,
                                      MetaMoveResizeFlags  flags,
                                      int                  monitor)
{
  MtkRectangle old_area, new_area;

  meta_window_set_target_monitor_from_number (window, monitor);

  if (meta_window_config_get_tile_mode (window->config) != META_TILE_NONE)
    meta_window_config_set_tile_monitor_number (window->config, monitor);

  meta_window_get_work_area_for_monitor (window,
                                         window->monitor->number,
                                         &old_area);
  meta_window_get_work_area_for_monitor (window,
                                         monitor,
                                         &new_area);

  if (meta_window_is_hidden (window))
    {
      meta_window_move_between_rects (window, flags, NULL, &new_area);
    }
  else
    {
      MtkRectangle old_frame_rect, old_buffer_rect;

      if (monitor == window->monitor->number)
        return;

      meta_window_get_frame_rect (window, &old_frame_rect);
      meta_window_get_buffer_rect (window, &old_buffer_rect);

      meta_compositor_size_change_window (window->display->compositor, window,
                                          META_SIZE_CHANGE_MONITOR_MOVE,
                                          &old_frame_rect, &old_buffer_rect);

      meta_window_move_between_rects (window, flags, &old_area, &new_area);
    }

  g_clear_pointer (&window->preferred_logical_monitor,
                   meta_logical_monitor_id_free);
  window->preferred_logical_monitor =
    meta_logical_monitor_dup_id (window->monitor);

  if (meta_window_is_fullscreen (window) || window->override_redirect)
    meta_display_queue_check_fullscreen (window->display);
}

/**
 * meta_window_move_to_monitor:
 * @window: a #MetaWindow
 * @monitor: desired monitor index
 *
 * Moves the window to the monitor with index @monitor, keeping
 * the relative position of the window's top left corner.
 */
void
meta_window_move_to_monitor (MetaWindow  *window,
                             int          monitor)
{
  meta_window_move_to_monitor_internal (window, 0, monitor);
}

void
meta_window_idle_move_resize (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  MetaBackend *backend = backend_from_window (window);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  g_autoptr (MetaWindowConfig) pending = NULL;
  Gr8TakenConfig taken;
  MetaMoveResizeFlags flags;
  MtkRectangle unconstrained_rect;

  meta_window_unqueue (window, META_QUEUE_MOVE_RESIZE);

  if (meta_monitor_manager_is_headless (monitor_manager))
    return;

  if (!meta_window_is_ready (window))
    return;

  taken = gr8_take_window_config (&priv->config_slot);
  pending = taken.config;
  if (taken.current)
    {
      meta_window_dispatch_config (window, pending, taken.phase);
      return;
    }

  if (!meta_window_is_showable (window))
    return;

  if (gr8_window_auto_maximize_waits_for_reparent (&priv->pending_auto_maximize))
    {
      meta_window_maximize (window);
      return;
    }

  flags = (META_MOVE_RESIZE_MOVE_ACTION |
           META_MOVE_RESIZE_RESIZE_ACTION |
           META_MOVE_RESIZE_CONSTRAIN);
  if (!meta_window_read_unconstrained_rect (window, &unconstrained_rect) ||
      !meta_window_config_is_floating (window->config))
    flags |= META_MOVE_RESIZE_RECT_INVALID;
  meta_window_move_resize (window, flags, unconstrained_rect);
}

/**
 * meta_window_get_buffer_rect:
 * @window: a #MetaWindow
 * @rect: (out): pointer to an allocated #MtkRectangle
 *
 * Gets the rectangle that the pixmap or buffer of @window occupies.
 *
 * For X11 windows, this is the server-side geometry of the toplevel
 * window.
 *
 * For Wayland windows, this is the bounding rectangle of the attached
 * buffer.
 */
void
meta_window_get_buffer_rect (const MetaWindow *window,
                             MtkRectangle     *rect)
{
  const MetaWindowPrivate *priv =
    meta_window_get_instance_private ((MetaWindow *) window);

  *rect = gr8_window_buffer_geometry_read (&priv->buffer_geometry);
}

gboolean
meta_window_update_buffer_rect (MetaWindow             *window,
                                 MtkRectangle            rect,
                                 MetaWindowBufferFields  fields)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_buffer_geometry_update (&priv->buffer_geometry, rect, fields);
}

G_STATIC_ASSERT (sizeof (MetaFrameBorder) == 8);
G_STATIC_ASSERT (G_ALIGNOF (MetaFrameBorder) == 2);
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaFrameBorder, left) == 0);
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaFrameBorder, right) == 2);
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaFrameBorder, top) == 4);
G_STATIC_ASSERT (G_STRUCT_OFFSET (MetaFrameBorder, bottom) == 6);

MetaFrameBorder
meta_window_get_custom_frame_extents (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_frame_extents_read (&priv->frame_extents);
}

gboolean
meta_window_has_x11_custom_frame_extents (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_frame_extents_has_x11 (&priv->frame_extents);
}

gboolean
meta_window_update_x11_custom_frame_extents (MetaWindow            *window,
                                             const MetaFrameBorder *extents)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_frame_extents_update_x11 (&priv->frame_extents, extents);
}

void
meta_window_set_wayland_custom_frame_extents (MetaWindow      *window,
                                              MetaFrameBorder  extents)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_frame_extents_set_wayland (&priv->frame_extents, extents);
}

MetaFrameBorder
meta_window_scale_wayland_custom_frame_extents (MetaWindow *window,
                                                float       factor)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_frame_extents_scale_wayland (&priv->frame_extents, factor);
}

void
meta_window_convert_custom_frame_geometry (MetaWindow                 *window,
                                            const MtkRectangle         *source,
                                            Gr8FrameGeometryConversion  operation,
                                            MtkRectangle               *output)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_frame_extents_convert (&priv->frame_extents, source, operation, output);
}

static void
convert_frame_client_geometry (MetaWindow                  *window,
                               const MtkRectangle           *source,
                               Gr8FrameGeometryConversion   operation,
                               MtkRectangle                 *output)
{
#ifdef HAVE_XWAYLAND
  MetaFrameBorders borders;
#endif

  if (!output)
    return;

  *output = *source;

#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11 &&
      meta_window_x11_get_frame_borders (window, &borders))
    {
      gr8_convert_frame_geometry (output, &borders.visible, operation, TRUE, output);
      return;
    }
#endif

  meta_window_convert_custom_frame_geometry (window, output, operation, output);
}

/**
 * meta_window_client_rect_to_frame_rect:
 * @window: a #MetaWindow
 * @client_rect: client rectangle in root coordinates
 * @frame_rect: (out): location to store the computed corresponding frame bounds.
 *
 * Converts a desired bounds of the client window into the corresponding bounds
 * of the window frame (excluding invisible borders and client side shadows.)
 */
void
meta_window_client_rect_to_frame_rect (MetaWindow   *window,
                                       MtkRectangle *client_rect,
                                       MtkRectangle *frame_rect)
{
  convert_frame_client_geometry (window, client_rect, GR8_CLIENT_TO_FRAME, frame_rect);
}

/**
 * meta_window_frame_rect_to_client_rect:
 * @window: a #MetaWindow
 * @frame_rect: desired frame bounds for the window
 * @client_rect: (out): location to store the computed corresponding client rectangle.
 *
 * Converts a desired frame bounds for a window into the bounds of the client
 * window.
 */
void
meta_window_frame_rect_to_client_rect (MetaWindow   *window,
                                       MtkRectangle *frame_rect,
                                       MtkRectangle *client_rect)
{
  convert_frame_client_geometry (window, frame_rect, GR8_FRAME_TO_CLIENT, client_rect);
}

/**
 * meta_window_get_frame_rect:
 * @window: a #MetaWindow
 * @rect: (out): pointer to an allocated #MtkRectangle
 *
 * Gets the rectangle that bounds @window that is what the user thinks of
 * as the edge of the window.
 *
 * This doesn't include any extra reactive area that we or the client
 * adds to the window, or any area that the client adds to draw a client-side shadow.
 */
void
meta_window_get_frame_rect (const MetaWindow *window,
                            MtkRectangle     *rect)
{
  *rect = meta_window_config_get_rect (window->config);
}

/**
 * meta_window_get_client_area_rect:
 * @window: a #MetaWindow
 * @rect: (out): pointer to a rectangle
 *
 * Gets the rectangle for the boundaries of the client area, relative
 * to the buffer rect.
 */
void
meta_window_get_client_area_rect (MetaWindow   *window,
                                  MtkRectangle *rect)
{
  MetaFrameBorders borders = { 0, };
  MtkRectangle buffer_rect;
#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    meta_window_x11_get_frame_borders (window, &borders);
#endif

  meta_window_get_buffer_rect (window, &buffer_rect);
  gr8_convert_frame_geometry (&buffer_rect, &borders.total,
                              GR8_BUFFER_TO_CLIENT_AREA, FALSE, rect);
}

const char *
meta_window_get_stored_startup_id (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_identity_metadata_get (&priv->identity_metadata, GR8_WINDOW_STARTUP_ID);
}

void
meta_window_set_startup_id (MetaWindow  *window,
                            const char  *id)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_identity_metadata_set_startup_id (&priv->identity_metadata, id);
}

#ifdef HAVE_XWAYLAND
static const char *
window_get_group_startup_id (MetaWindow *window)
{
  MetaGroup *group = meta_window_x11_get_group (window);

  return group ? meta_group_get_startup_id (group) : NULL;
}
#endif

/**
 * meta_window_get_startup_id:
 * @window: a #MetaWindow
 *
 * Gets the startup id of the given #MetaWindow
 *
 * Returns: (nullable): the startup id
 */
const char*
meta_window_get_startup_id (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  const char *(*group_id) (MetaWindow *) = NULL;

#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    group_id = window_get_group_startup_id;
#endif

  return gr8_window_identity_metadata_resolve_startup_id (&priv->identity_metadata,
                                                          window, group_id);
}

G_STATIC_ASSERT (sizeof (GSList) == 2 * sizeof (gpointer));
G_STATIC_ASSERT (G_STRUCT_OFFSET (GSList, data) == 0);
G_STATIC_ASSERT (G_STRUCT_OFFSET (GSList, next) == sizeof (gpointer));
G_STATIC_ASSERT (G_ALIGNOF (GSList) == G_ALIGNOF (gpointer));

__attribute__ ((visibility ("hidden")))
gpointer gr8_modal_transient (gpointer      window,
                             const GSList *windows,
                             gpointer     (*modal_parent) (gpointer));

static gpointer
read_modal_parent (gpointer data)
{
  MetaWindow *window = data;

  return window->type == META_WINDOW_MODAL_DIALOG
    ? meta_window_get_transient_for (window) : NULL;
}

static MetaWindow *
get_modal_transient (MetaWindow *window)
{
  g_autoptr (GSList) windows =
    meta_display_list_windows (window->display, META_LIST_DEFAULT);

  return gr8_modal_transient (window, windows, read_modal_parent);
}

static gboolean
meta_window_transient_can_focus (MetaWindow *window)
{
  if (window->client_type == META_WINDOW_CLIENT_TYPE_WAYLAND)
    {
      MetaWaylandSurface *surface = meta_window_get_wayland_surface (window);
      return surface && meta_wayland_surface_get_buffer (surface) != NULL;
    }

  return TRUE;
}

static void
meta_window_make_most_recent (MetaWindow    *window,
                              MetaWorkspace *target_workspace)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;

  /* A sticky window becomes the most recently used among sticky windows on
   * the other workspaces without overriding their other MRU entries. */
  for (GList *l = meta_workspace_manager_get_workspaces (workspace_manager); l; l = l->next)
    {
      MetaWorkspace *workspace = l->data;

      meta_workspace_mru_promote (workspace, window, workspace == target_workspace);
    }
}

typedef enum
{
  GR8_WINDOW_FOCUS_BEGIN,
  GR8_WINDOW_FOCUS_RESOLVE_MODAL,
  GR8_WINDOW_FOCUS_USE_MODAL,
  GR8_WINDOW_FOCUS_FLUSH_SHOWING,
  GR8_WINDOW_FOCUS_BACKEND,
  GR8_WINDOW_FOCUS_UPDATE_MRU,
  GR8_WINDOW_FOCUS_CLEAR_STAGE,
  GR8_WINDOW_FOCUS_CLOSE_DIALOG,
  GR8_WINDOW_FOCUS_CLEAR_ATTENTION,
} Gr8WindowFocusEffect;

enum
{
  GR8_WINDOW_FOCUS_CURRENT = 1 << 0,
  GR8_WINDOW_FOCUS_CHANGING_WORKSPACE = 1 << 1,
  GR8_WINDOW_FOCUS_OTHER_WINDOW_HAS_DRAG = 1 << 2,
  GR8_WINDOW_FOCUS_HAS_MODAL = 1 << 3,
  GR8_WINDOW_FOCUS_SHOWING = 1 << 4,
};

typedef struct
{
  MetaWindow *window;
  MetaWindow *modal;
  MetaDisplay *display;
  guint32 timestamp;
  guint64 generation;
  int closing;
} Gr8WindowFocus;

__attribute__ ((visibility ("hidden")))
void gr8_apply_window_focus (gpointer context,
                             guint (* effect) (gpointer, Gr8WindowFocusEffect));

static guint
apply_window_focus_effect (gpointer             data,
                           Gr8WindowFocusEffect effect)
{
  Gr8WindowFocus *focus = data;
  MetaDisplay *display = focus->display;
  MetaWindow *window = focus->window;
  guint status = 0;

  switch (effect)
    {
    case GR8_WINDOW_FOCUS_BEGIN:
      {
        MetaWindowDrag *drag;
        MetaWindow *grab_window;

        meta_window_frame_transition (window, META_WINDOW_FRAME_CLEAR_FOCUS);
        if (window->unmanaging)
          return 0;

        meta_topic (META_DEBUG_FOCUS,
                    "Setting input focus to window %s, input: %d focusable: %d",
                    window->desc, window->input, meta_window_is_focusable (window));
        if (window->in_workspace_change)
          status |= GR8_WINDOW_FOCUS_CHANGING_WORKSPACE;

        drag = meta_compositor_get_current_window_drag (display->compositor);
        grab_window = drag ? meta_window_drag_get_window (drag) : NULL;
        if (grab_window && grab_window != window && !grab_window->unmanaging)
          status |= GR8_WINDOW_FOCUS_OTHER_WINDOW_HAS_DRAG;
        break;
      }
    case GR8_WINDOW_FOCUS_RESOLVE_MODAL:
      {
        MetaWindow *modal = get_modal_transient (window);

        if (modal && !modal->unmanaging && meta_window_transient_can_focus (modal))
          {
            focus->modal = g_object_ref (modal);
            status |= GR8_WINDOW_FOCUS_HAS_MODAL;
          }
        break;
      }
    case GR8_WINDOW_FOCUS_USE_MODAL:
      {
        MetaWorkspace *workspace = meta_workspace_manager_get_active_workspace (display->workspace_manager);

        window = focus->window = focus->modal;
        if (workspace && !meta_window_located_on_workspace (window, workspace))
          meta_window_change_workspace (window, workspace);
        break;
      }
    case GR8_WINDOW_FOCUS_FLUSH_SHOWING:
      meta_window_flush_calc_showing (window);
      break;
    case GR8_WINDOW_FOCUS_BACKEND:
      {
        MetaWindow *focused = meta_display_get_focus_window (display);
        gboolean expects_async_clear =
          focused && focused->unmanaging &&
          meta_window_is_focus_async (window);
        guint64 generation;

        META_WINDOW_GET_CLASS (window)->focus (window, focus->timestamp);
        generation = meta_display_get_focus_operation (display);
        focused = meta_display_get_focus_window (display);
        /* X11 can clear an unmanaging window while it waits for an
         * asynchronous WM_TAKE_FOCUS reply. */
        if (gr8_focus_request_owns_effects (focus->generation, generation,
                                            focused == window ||
                                            (expects_async_clear && !focused)))
          focus->generation = generation;
        break;
      }
    case GR8_WINDOW_FOCUS_UPDATE_MRU:
      {
        MetaWorkspace *workspace = meta_workspace_manager_get_active_workspace (display->workspace_manager);

        if (workspace && meta_window_located_on_workspace (window, workspace))
          meta_window_make_most_recent (window, workspace);
        break;
      }
    case GR8_WINDOW_FOCUS_CLEAR_STAGE:
      {
        MetaBackend *backend = backend_from_window (window);
        ClutterStage *stage = CLUTTER_STAGE (meta_backend_get_stage (backend));

        if (!clutter_stage_get_grab_actor (stage))
          clutter_stage_set_key_focus (stage, NULL);
        break;
      }
    case GR8_WINDOW_FOCUS_CLOSE_DIALOG:
      {
        MetaWindowPrivate *priv = meta_window_get_instance_private (window);
        g_autoptr (MetaCloseDialog) dialog =
          gr8_window_close_dialog_ref (&priv->close_dialog);

        if (dialog && meta_close_dialog_is_visible (dialog) &&
            !window->unmanaging && display->closing == focus->closing &&
            focus->generation == meta_display_get_focus_operation (display) &&
            gr8_window_close_dialog_matches (&priv->close_dialog, dialog))
          meta_close_dialog_focus (dialog);
        break;
      }
    case GR8_WINDOW_FOCUS_CLEAR_ATTENTION:
      if (window->wm_state_demands_attention)
        meta_window_unset_demands_attention (window);
      break;
    }

  if (!window->unmanaging && display->closing == focus->closing &&
      focus->generation == meta_display_get_focus_operation (display))
    status |= GR8_WINDOW_FOCUS_CURRENT;
  if (window->mapped && !window->hidden)
    status |= GR8_WINDOW_FOCUS_SHOWING;
  else if (effect >= GR8_WINDOW_FOCUS_BACKEND)
    status &= ~GR8_WINDOW_FOCUS_CURRENT;
  return status;
}

void
meta_window_focus (MetaWindow *window,
                   guint32     timestamp)
{
  g_autoptr (MetaWindow) hold_window = NULL;
  g_autoptr (GObject) hold_display = NULL;
  Gr8WindowFocus focus;

  g_return_if_fail (!window->override_redirect);

  hold_window = g_object_ref (window);
  hold_display = g_object_ref (G_OBJECT (window->display));
  focus = (Gr8WindowFocus) {
    .window = hold_window,
    .display = META_DISPLAY (hold_display),
    .timestamp = timestamp,
    .generation = meta_display_get_focus_operation (window->display),
    .closing = window->display->closing,
  };
  gr8_apply_window_focus (&focus, apply_window_focus_effect);
  g_clear_object (&focus.modal);
}

/* Workspace management. Invariants:
 *
 *  - window->workspace describes the workspace the window is on.
 *
 *  - Workspace membership tracks the windows located on
 *    that workspace.
 *
 *  - If the window is on_all_workspaces, then
 *    window->workspace == NULL, but every workspace contains
 *    the window.
 */

typedef struct
{
  MetaWorkspace *workspace;
  gboolean present;
} Gr8MembershipEntry;

typedef struct
{
  MetaWindow *window;
  MetaWorkspace *target;
  gboolean all;
  guint64 serial;
  int closing;
} Gr8Membership;

__attribute__ ((visibility ("hidden")))
gboolean gr8_workspace_transfer (Gr8Membership      *context,
                                 Gr8MembershipEntry *entries,
                                 guint               len,
                                 MetaWorkspace      *target,
                                 gboolean            all,
                                 gboolean (*apply) (Gr8Membership *,
                                                    Gr8MembershipEffect,
                                                    MetaWorkspace *));

guint64
meta_window_get_workspace_membership_serial (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return priv->membership_serial;
}

static gboolean
apply_membership (Gr8Membership       *change,
                  Gr8MembershipEffect  effect,
                  MetaWorkspace       *workspace)
{
  MetaWindow *window = change->window;
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  MetaWorkspaceManager *manager = window->display->workspace_manager;

  if (!manager || window->display->closing != change->closing)
    return FALSE;
  if (priv->membership_serial != change->serial &&
      effect != GR8_MEMBERSHIP_COUNT)
    return FALSE;

  switch (effect)
    {
    case GR8_MEMBERSHIP_INSTALL:
      change->serial = ++priv->membership_serial;
      window->in_workspace_change = TRUE;
      window->on_all_workspaces = change->all;
      window->workspace = change->target;
      break;
    case GR8_MEMBERSHIP_APPEARANCE:
      window->in_workspace_change = FALSE;
      if (!window->constructing)
        meta_window_update_appears_focused (window);
      break;
    case GR8_MEMBERSHIP_QUEUE:
      if (!window->override_redirect)
        meta_window_queue (window, META_QUEUE_MOVE_RESIZE);
      meta_window_queue (window, META_QUEUE_CALC_SHOWING);
      break;
    case GR8_MEMBERSHIP_BACKEND:
      meta_window_current_workspace_changed (window);
      break;
    case GR8_MEMBERSHIP_STICKY_PROPERTY:
      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_ON_ALL_WORKSPACES]);
      break;
    case GR8_MEMBERSHIP_CHANGED:
      g_signal_emit (window, window_signals[WORKSPACE_CHANGED], 0);
      break;
    default:
      /* List edits cannot reenter. Once notifications begin, the held
       * workspace may have been removed from the manager. */
      if (effect <= GR8_MEMBERSHIP_PREPEND ||
          meta_workspace_manager_has_workspace (manager, workspace))
        meta_workspace_membership_effect (workspace, window, effect);
      break;
    }
  return priv->membership_serial == change->serial &&
         window->display->closing == change->closing &&
         window->display->workspace_manager == manager;
}

static void
clear_membership_entry (gpointer data)
{
  Gr8MembershipEntry *entry = data;

  g_object_unref (entry->workspace);
}

static gboolean
set_workspace_state (MetaWindow    *window,
                     gboolean       on_all_workspaces,
                     MetaWorkspace *workspace)
{
  g_autoptr (MetaWindow) hold = g_object_ref (window);
  g_autoptr (GObject) display_ref = g_object_ref (G_OBJECT (window->display));
  MetaWorkspaceManager *manager = window->display->workspace_manager;
  g_autoptr (GObject) manager_ref = g_object_ref (G_OBJECT (manager));
  g_autoptr (GArray) entries = NULL;
  Gr8Membership change = { window, workspace, on_all_workspaces,
                           meta_window_get_workspace_membership_serial (window),
                           window->display->closing };

  g_assert (on_all_workspaces ? !workspace : window->unmanaging || workspace);
  if (window->override_redirect)
    g_return_val_if_fail ((window->constructing && on_all_workspaces)
                          || window->unmanaging, FALSE);

  if (on_all_workspaces == window->on_all_workspaces &&
      workspace == window->workspace && !window->constructing)
    return TRUE;
  if (workspace && !meta_workspace_manager_has_workspace (manager, workspace))
    return FALSE;

  entries = g_array_new (FALSE, FALSE, sizeof (Gr8MembershipEntry));
  g_array_set_clear_func (entries, clear_membership_entry);
  for (GList *l = meta_workspace_manager_get_workspaces (manager); l; l = l->next)
    {
      MetaWorkspace *ws = l->data;
      Gr8MembershipEntry entry;

      if (!on_all_workspaces && !window->on_all_workspaces &&
          ws != workspace && ws != window->workspace)
        continue;
      entry.workspace = g_object_ref (ws);
      entry.present = meta_workspace_contains_window (ws, window);
      g_array_append_val (entries, entry);
    }
  return gr8_workspace_transfer (&change, (Gr8MembershipEntry *) entries->data,
                                 entries->len, workspace, on_all_workspaces,
                                 apply_membership);
}

__attribute__ ((visibility ("hidden")))
void gr8_workspace_populate (GArray *snapshot,
                             guint   len,
                             gboolean (*apply) (GArray *, Gr8MembershipEffect, guint));

static gboolean
apply_initial_membership (GArray              *snapshot,
                          Gr8MembershipEffect  effect,
                          guint                index)
{
  Gr8Membership *change = &g_array_index (snapshot, Gr8Membership, index);

  return apply_membership (change, effect, change->target);
}

/* Populate a newly created workspace without changing the sticky windows. */
void
meta_workspace_populate_sticky (MetaWorkspace *workspace)
{
  g_autoptr (GArray) snapshot = g_array_new (FALSE, FALSE, sizeof (Gr8Membership));
  g_autoptr (GSList) windows = NULL;

  windows = meta_display_list_windows (workspace->display, META_LIST_SORTED);
  for (GSList *l = windows; l; l = l->next)
    {
      MetaWindow *window = l->data;
      Gr8Membership change;

      if (window->unmanaging || !meta_window_located_on_workspace (window, workspace))
        continue;
      change = (Gr8Membership) { g_object_ref (window), workspace,
                                 TRUE, meta_window_get_workspace_membership_serial (window),
                                 window->display->closing };
      g_array_append_val (snapshot, change);
    }
  gr8_workspace_populate (snapshot, snapshot->len, apply_initial_membership);
  for (guint i = 0; i < snapshot->len; i++)
    g_object_unref (g_array_index (snapshot, Gr8Membership, i).window);
}

typedef enum
{
  GR8_STICKY_SINGLE,
  GR8_STICKY_ALL,
  GR8_STICKY_MONITOR,
} Gr8Sticky;

__attribute__ ((visibility ("hidden")))
Gr8Sticky gr8_workspace_sticky (gboolean always,
                                gboolean requested,
                                gboolean override_redirect,
                                gboolean primary_only,
                                gboolean secondary,
                                gboolean unmanaging);

static Gr8Sticky
window_sticky_policy (MetaWindow *window)
{
  return gr8_workspace_sticky (window->always_sticky,
                               window->on_all_workspaces_requested,
                               window->override_redirect,
                               meta_prefs_get_workspaces_only_on_primary (),
                               window->monitor && !meta_window_is_on_primary_monitor (window),
                               window->unmanaging);
}

MetaWindowInitialWorkspace
meta_window_get_initial_workspace (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_workspace_initial_read (&priv->initial_workspace);
}

void
meta_window_set_initial_workspace (MetaWindow *window,
                                   int         index)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_workspace_initial_store (&priv->initial_workspace, index, TRUE);
}

void
meta_window_clear_initial_workspace (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_workspace_initial_store (&priv->initial_workspace, 0, FALSE);
}

typedef enum
{
  GR8_INITIAL_PREPARE,
  GR8_INITIAL_HINT_ALL,
  GR8_INITIAL_HINT_INDEX,
  GR8_INITIAL_INHERIT,
  GR8_INITIAL_PLACE_ALL,
  GR8_INITIAL_PLACE_ACTIVE,
  GR8_INITIAL_UPDATE_STRUTS,
} Gr8InitialWorkspaceEffect;

enum
{
  GR8_INITIAL_STICKY = 1 << 0,
  GR8_INITIAL_FALLBACK = 1 << 1,
  GR8_INITIAL_INHERITED = 1 << 2,
};

typedef struct
{
  MetaWindowInitialWorkspace hint;
  guint flags;
} Gr8InitialWorkspaceState;

typedef struct
{
  MetaWindow *window;
  MetaWorkspaceManager *manager;
} Gr8InitialWorkspacePlacement;

__attribute__ ((visibility ("hidden")))
void gr8_workspace_assign_initial (Gr8InitialWorkspacePlacement *placement,
                                   gboolean                      default_sticky,
                                   Gr8InitialWorkspaceState    (* apply) (Gr8InitialWorkspacePlacement *,
                                                                         Gr8InitialWorkspaceEffect,
                                                                         int));

static Gr8InitialWorkspaceState
apply_initial_workspace (Gr8InitialWorkspacePlacement *placement,
                         Gr8InitialWorkspaceEffect     effect,
                         int                            value)
{
  MetaWindow *window = placement->window;
  guint flags = 0;

  switch (effect)
    {
    case GR8_INITIAL_PREPARE:
      if (value)
        window->on_all_workspaces_requested = TRUE;
      window->on_all_workspaces = window_sticky_policy (window) != GR8_STICKY_SINGLE;
      break;
    case GR8_INITIAL_HINT_ALL:
      meta_topic (META_DEBUG_PLACEMENT,
                  "Window %s is initially on all spaces", window->desc);
      window->on_all_workspaces_requested = TRUE;
      set_workspace_state (window, TRUE, NULL);
      break;
    case GR8_INITIAL_HINT_INDEX:
      {
        MetaWorkspace *workspace;
        int index;

        meta_topic (META_DEBUG_PLACEMENT,
                    "Window %s is initially on space %d", window->desc, value);
        index = meta_window_get_initial_workspace (window).index;
        workspace = meta_workspace_manager_get_workspace_by_index (placement->manager,
                                                                    index);
        if (workspace)
          set_workspace_state (window, FALSE, workspace);
        break;
      }
    case GR8_INITIAL_INHERIT:
      {
        MetaWindow *parent = meta_window_get_transient_for (window);

        if (parent)
          {
            meta_topic (META_DEBUG_PLACEMENT,
                        "Putting window %s on same workspace as parent %s",
                        window->desc, parent->desc);
            parent = meta_window_get_transient_for (window);
            if (parent)
              g_warn_if_fail (!parent->override_redirect);
            parent = meta_window_get_transient_for (window);
          }
        if (parent)
          {
            set_workspace_state (window, parent->on_all_workspaces, parent->workspace);
            flags |= GR8_INITIAL_INHERITED;
          }
        break;
      }
    case GR8_INITIAL_PLACE_ALL:
      if (value)
        meta_topic (META_DEBUG_PLACEMENT,
                    "Putting window %s on all workspaces", window->desc);
      set_workspace_state (window, TRUE, NULL);
      break;
    case GR8_INITIAL_PLACE_ACTIVE:
      meta_topic (META_DEBUG_PLACEMENT,
                  "Putting window %s on active workspace", window->desc);
      set_workspace_state (window, FALSE,
                           meta_workspace_manager_get_active_workspace (placement->manager));
      break;
    case GR8_INITIAL_UPDATE_STRUTS:
      meta_window_update_struts (window);
      break;
    }

  if (window->on_all_workspaces)
    flags |= GR8_INITIAL_STICKY;
  if (!window->override_redirect && window->workspace == NULL)
    flags |= GR8_INITIAL_FALLBACK;
  return (Gr8InitialWorkspaceState) { meta_window_get_initial_workspace (window), flags };
}

static void
assign_initial_workspace (MetaWindow           *window,
                          MetaWorkspaceManager *workspace_manager)
{
  g_autoptr (MetaWorkspaceManager) manager = g_object_ref (workspace_manager);
  Gr8InitialWorkspacePlacement placement = { window, manager };

  /* Desktop and dock windows start sticky, but the user may unstick them. */
  gr8_workspace_assign_initial (&placement,
                                window->type == META_WINDOW_DESKTOP ||
                                window->type == META_WINDOW_DOCK,
                                apply_initial_workspace);
}

static gboolean
update_window_sticky (MetaWindow *window)
{
  MetaWorkspaceManager *manager = window->display->workspace_manager;
  Gr8Sticky policy = window_sticky_policy (window);
  gboolean all = policy != GR8_STICKY_SINGLE;

  if (window->on_all_workspaces == all)
    return TRUE;
  if (!set_workspace_state (window, all, all ? NULL : meta_workspace_manager_get_active_workspace (manager)))
    return FALSE;
  if (policy == GR8_STICKY_MONITOR)
    meta_window_make_most_recent (window, meta_workspace_manager_get_active_workspace (manager));
  return TRUE;
}

void
meta_window_on_all_workspaces_changed (MetaWindow *window)
{
  update_window_sticky (window);
}

typedef enum
{
  GR8_FAMILY_MOVE,
  GR8_FAMILY_STICK,
  GR8_FAMILY_UNSTICK,
  GR8_FAMILY_INSPECT,
  GR8_FAMILY_UNSTICK_FAMILY,
} Gr8FamilyAction;

enum
{
  GR8_FAMILY_LIVE = 1 << 0,
  GR8_FAMILY_RELATED = 1 << 1,
  GR8_FAMILY_MODAL = 1 << 2,
  GR8_FAMILY_REQUESTED = 1 << 3,
  GR8_FAMILY_STICKY = 1 << 4,
  GR8_FAMILY_AT_TARGET = 1 << 5,
};

typedef struct
{
  MetaWindow *root;
  MetaWorkspace *target;
  GPtrArray *windows;
  guint ancestors;
  guint64 serial;
} Gr8Family;

__attribute__ ((visibility ("hidden")))
gboolean gr8_workspace_family (Gr8Family       *context,
                               Gr8FamilyAction  action,
                               guint            ancestors,
                               guint            len,
                               guint (*visit) (Gr8Family *, Gr8FamilyAction, guint));

static gboolean dispatch_family (MetaWindow      *root,
                                 MetaWorkspace   *target,
                                 Gr8FamilyAction  action);

static guint
visit_family (Gr8Family       *family,
              Gr8FamilyAction  action,
              guint            index)
{
  MetaWindow *root = family->root;
  MetaWindow *window = g_ptr_array_index (family->windows, index);
  MetaWorkspace *target = family->target;
  gboolean current = TRUE;
  guint state = GR8_FAMILY_LIVE;

  switch (action)
    {
    case GR8_FAMILY_INSPECT:
      break;
    case GR8_FAMILY_MOVE:
      current = set_workspace_state (window, FALSE, target);
      break;
    case GR8_FAMILY_STICK:
    case GR8_FAMILY_UNSTICK:
      window->on_all_workspaces_requested = action == GR8_FAMILY_STICK;
      current = update_window_sticky (window);
      break;
    case GR8_FAMILY_UNSTICK_FAMILY:
      current = dispatch_family (window, NULL, GR8_FAMILY_UNSTICK);
      break;
    }
  if (!current || root->unmanaging || root->display->closing ||
      !root->display->workspace_manager ||
      (target && !meta_workspace_manager_has_workspace (root->display->workspace_manager, target)))
    return 0;
  if (window == root && action != GR8_FAMILY_INSPECT)
    family->serial = meta_window_get_workspace_membership_serial (root);
  if (family->serial != meta_window_get_workspace_membership_serial (root))
    return 0;

  if (!window->unmanaging && !window->override_redirect &&
      (window == root ||
       (index < family->ancestors
          ? meta_window_is_ancestor_of_transient (root, window)
          : meta_window_is_ancestor_of_transient (window, root))))
    state |= GR8_FAMILY_RELATED;
  if (window->type == META_WINDOW_MODAL_DIALOG)
    state |= GR8_FAMILY_MODAL;
  if (window->on_all_workspaces_requested)
    state |= GR8_FAMILY_REQUESTED;
  if (window->on_all_workspaces)
    state |= GR8_FAMILY_STICKY;
  if (window->workspace == target)
    state |= GR8_FAMILY_AT_TARGET;
  return state;
}

static gboolean
hold_family_member (MetaWindow *window,
                    gpointer    data)
{
  g_ptr_array_add (data, g_object_ref (window));
  return TRUE;
}

static gboolean
dispatch_family (MetaWindow      *root,
                 MetaWorkspace   *target,
                 Gr8FamilyAction  action)
{
  g_autoptr (GObject) hold = target ? g_object_ref (G_OBJECT (target)) : NULL;
  g_autoptr (GObject) display_ref = g_object_ref (G_OBJECT (root->display));
  g_autoptr (GPtrArray) windows = g_ptr_array_new_with_free_func (g_object_unref);
  Gr8Family family = { root, target, windows, 0,
                       meta_window_get_workspace_membership_serial (root) };

  g_return_val_if_fail (!root->override_redirect, FALSE);
  if (root->unmanaging)
    return FALSE;

  hold_family_member (root, windows);
  meta_window_foreach_transient (root, hold_family_member, windows);
  family.ancestors = windows->len;
  meta_window_foreach_ancestor (root, hold_family_member, windows);
  return gr8_workspace_family (&family, action, family.ancestors, windows->len,
                               visit_family);
}

void
meta_window_change_workspace (MetaWindow    *window,
                              MetaWorkspace *workspace)
{
  g_return_if_fail (workspace != NULL);

  dispatch_family (window, workspace, GR8_FAMILY_MOVE);
}

void
meta_window_stick (MetaWindow *window)
{
  dispatch_family (window, NULL, GR8_FAMILY_STICK);
}

void
meta_window_unstick (MetaWindow *window)
{
  dispatch_family (window, NULL, GR8_FAMILY_UNSTICK);
}

void
meta_window_current_workspace_changed (MetaWindow *window)
{
  META_WINDOW_GET_CLASS (window)->current_workspace_changed (window);
}

static gboolean
find_root_ancestor (MetaWindow *window,
                    void       *data)
{
  MetaWindow **ancestor = data;

  /* Overwrite the previously "most-root" ancestor with the new one found */
  if (!window->unmanaging)
    *ancestor = window;

  /* We want this to continue until meta_window_foreach_ancestor quits because
   * there are no more valid ancestors.
   */
  return TRUE;
}

/**
 * meta_window_find_root_ancestor:
 * @window: a #MetaWindow
 *
 * Follow the chain of parents of @window, skipping transient windows,
 * and return the "root" window which has no non-transient parent.
 *
 * Returns: (transfer none): The root ancestor window
 */
MetaWindow *
meta_window_find_root_ancestor (MetaWindow *window)
{
  MetaWindow *ancestor;
  ancestor = window;
  meta_window_foreach_ancestor (window, find_root_ancestor, &ancestor);
  return ancestor;
}

void
meta_window_raise (MetaWindow  *window)
{
  g_autoptr (MetaWindow) held_window = NULL;
  MetaWindow *ancestor;

  g_return_if_fail (!window->override_redirect);
  held_window = g_object_ref (window);

  /* Flush pending visible state now.
   * It is important that this runs before meta_stack_raise() because
   * showing a window may overwrite its stacking order based on the
   * stacking rules for newly shown windows.
   */
  meta_window_flush_calc_showing (held_window);
  if (held_window->unmanaging)
    return;

  ancestor = meta_window_find_root_ancestor (window);

  meta_topic (META_DEBUG_WINDOW_OPS,
              "Raising window %s, ancestor of %s",
              ancestor->desc, window->desc);

  /* Raise the ancestor of the window (if the window has no ancestor,
   * then ancestor will be set to the window itself); do this because
   * it's weird to see windows from other apps stacked between a child
   * and parent window of the currently active app.  The stacking
   * constraints in stack.c then magically take care of raising all
   * the child windows appropriately.
   */
  meta_stack_raise (window->display->stack, ancestor);

  /* Okay, so stacking constraints misses one case: If a window has
   * two children and we want to raise one of those children, then
   * raising the ancestor isn't enough; we need to also raise the
   * correct child.  See bug 307875.
   */
  if (window != ancestor)
    meta_stack_raise (window->display->stack, window);

  g_signal_emit (window, window_signals[RAISED], 0);
}

/**
 * meta_window_raise_and_make_recent_on_workspace:
 * @window: a #MetaWindow
 * @workspace: the #MetaWorkspace to raise and make it most recent on
 *
 * Raises a window and marks it as the most recently used window on the
 * workspace @target_workspace. If the window exists on all workspaces, it will
 * become the most recently used sticky window on all other workspaces. This
 * ensures proper tracking among windows on all workspaces while not overriding
 * MRU for other windows.
 */
void
meta_window_raise_and_make_recent_on_workspace (MetaWindow    *window,
                                                MetaWorkspace *workspace)
{
  g_return_if_fail (META_IS_WINDOW (window));
  g_return_if_fail (META_IS_WORKSPACE (workspace));

  meta_window_raise (window);
  meta_window_make_most_recent (window, workspace);
}

void
meta_window_lower (MetaWindow  *window)
{
  g_return_if_fail (!window->override_redirect);

  meta_topic (META_DEBUG_WINDOW_OPS,
              "Lowering window %s", window->desc);

  meta_stack_lower (window->display->stack, window);
}

static gboolean
lower_window_and_transients (MetaWindow *window,
                             gpointer    user_data)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;

  meta_window_lower (window);

  meta_window_foreach_transient (window, lower_window_and_transients, NULL);

  if (meta_prefs_get_raise_on_click ())
    {
      /* Move window to the back of the focusing workspace's MRU list.
       * Do extra sanity checks to avoid possible race conditions.
       * (Borrowed from window.c.)
       */
      if (meta_workspace_manager_get_active_workspace (workspace_manager) &&
          meta_window_located_on_workspace (window,
                                            meta_workspace_manager_get_active_workspace (workspace_manager)))
        {
          if (!meta_workspace_mru_demote (meta_workspace_manager_get_active_workspace (workspace_manager), window))
            g_assert_not_reached ();
        }
    }

  return FALSE;
}

void
meta_window_lower_with_transients (MetaWindow *window,
                                   uint32_t    timestamp)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;

  lower_window_and_transients (window, NULL);

  /* Rather than try to figure that out whether we just lowered
   * the focus window, assume that's always the case. (Typically,
   * this will be invoked via keyboard action or by a mouse action;
   * in either case the window or a modal child will have been focused.) */
  meta_workspace_focus_default_window (meta_workspace_manager_get_active_workspace (workspace_manager),
                                       NULL,
                                       timestamp);
}

/*
 * Move window to the requested workspace; append controls whether new WS
 * should be created if one does not exist.
 */
void
meta_window_change_workspace_by_index (MetaWindow *window,
                                       gint        space_index,
                                       gboolean    append)
{
  MetaWorkspaceManager *workspace_manager;
  MetaWorkspace *workspace;
  MetaDisplay   *display;

  g_return_if_fail (!window->override_redirect);

  if (space_index == -1)
    {
      meta_window_stick (window);
      return;
    }

  display = window->display;
  workspace_manager = display->workspace_manager;

  workspace =
    meta_workspace_manager_get_workspace_by_index (workspace_manager, space_index);

  if (!workspace && append)
    workspace = meta_workspace_manager_append_new_workspace (workspace_manager,
                                                             FALSE, META_CURRENT_TIME);

  if (workspace)
    meta_window_change_workspace (window, workspace);
}

void
meta_window_update_appears_focused (MetaWindow *window)
{
  MetaWorkspaceManager *workspace_manager;
  MetaWorkspace *workspace;
  gboolean appears_focused;

  workspace_manager = window->display->workspace_manager;
  workspace = meta_window_get_workspace (window);

  if (workspace && workspace != meta_workspace_manager_get_active_workspace (workspace_manager))
    {
      appears_focused =
        window == meta_workspace_get_default_focus_window (workspace, NULL) &&
        meta_prefs_get_focus_mode () == G_DESKTOP_FOCUS_MODE_CLICK;
    }
  else
    {
      appears_focused = window->has_focus || window->attached_focus_window;
    }

  if (window->appears_focused == appears_focused)
    return;

  window->appears_focused = appears_focused;

  set_net_wm_state (window);
  meta_window_frame_size_changed (window);

  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_APPEARS_FOCUSED]);
}

static gboolean
should_propagate_focus_appearance (MetaWindow *window)
{
  /* Parents of attached modal dialogs should appear focused. */
  if (meta_window_is_attached_dialog (window))
    return TRUE;

  /* Parents of these sorts of override-redirect windows should
   * appear focused. */
  switch (window->type)
    {
    case META_WINDOW_DROPDOWN_MENU:
    case META_WINDOW_POPUP_MENU:
    case META_WINDOW_COMBO:
    case META_WINDOW_TOOLTIP:
    case META_WINDOW_NOTIFICATION:
    case META_WINDOW_DND:
    case META_WINDOW_OVERRIDE_OTHER:
      return TRUE;
    default:
      break;
    }

  return FALSE;
}

/**
 * meta_window_propagate_focus_appearance:
 * @window: the window to start propagating from
 * @focused: %TRUE if @window's ancestors should appear focused,
 *   %FALSE if they should not.
 *
 * Adjusts the value of #MetaWindow:appears-focused on @window's
 * ancestors (but not @window itself). If @focused is %TRUE, each of
 * @window's ancestors will have its %attached_focus_window field set
 * to the current %focus_window. If @focused if %FALSE, each of
 * @window's ancestors will have its %attached_focus_window field
 * cleared if it is currently %focus_window.
 */
static void
meta_window_propagate_focus_appearance (MetaWindow *window,
                                        gboolean    focused)
{
  MetaDisplay *display = window->display;
  g_autoptr (GObject) hold_display = g_object_ref (G_OBJECT (display));
  g_autoptr (MetaWindow) child = g_object_ref (window);
  MetaWindow *focus_window = meta_display_get_focus_window (display);
  guint64 generation = meta_display_get_focus_operation (display);
  int closing = display->closing;
  MetaWindow *parent;

  parent = meta_window_get_transient_for (child);
  while (parent && (!focused || should_propagate_focus_appearance (child)))
    {
      gboolean child_focus_state_changed = FALSE;

      if (focused && parent->attached_focus_window != focus_window)
        {
          child_focus_state_changed = (parent->attached_focus_window == NULL);
          parent->attached_focus_window = focus_window;
        }
      else if (parent->attached_focus_window == focus_window)
        {
          child_focus_state_changed = (parent->attached_focus_window != NULL);
          parent->attached_focus_window = NULL;
        }

      if (child_focus_state_changed && !parent->has_focus)
        {
          g_autoptr (MetaWindow) held_parent = g_object_ref (parent);
          MetaWindow *ancestor = meta_window_get_transient_for (parent);
          g_autoptr (MetaWindow) held_ancestor = ancestor ? g_object_ref (ancestor) : NULL;
          gboolean child_unmanaging = child->unmanaging;
          gboolean parent_unmanaging = parent->unmanaging;

          meta_window_update_appears_focused (parent);

          if (display->closing != closing ||
              generation != meta_display_get_focus_operation (display) ||
              child->unmanaging != child_unmanaging ||
              held_parent->unmanaging != parent_unmanaging ||
              meta_window_get_transient_for (child) != held_parent ||
              meta_window_get_transient_for (held_parent) != held_ancestor)
            return;
        }

      g_set_object (&child, parent);
      parent = meta_window_get_transient_for (child);
    }
}

void
meta_window_set_focused_internal (MetaWindow *window,
                                  gboolean    focused)
{
  if (focused)
    {
      window->has_focus = TRUE;
      if (window->override_redirect)
        return;

      g_signal_emit (window, window_signals[FOCUS], 0);

      if (window->unmanaging || meta_display_get_focus_window (window->display) != window)
        return;

      if (!window->attached_focus_window)
        meta_window_update_appears_focused (window);

      if (!window->unmanaging && meta_display_get_focus_window (window->display) == window)
        meta_window_propagate_focus_appearance (window, TRUE);
    }
  else
    {
      window->has_focus = FALSE;
      if (window->override_redirect)
        return;

      meta_window_propagate_focus_appearance (window, FALSE);

      if (!window->has_focus && !window->attached_focus_window)
        meta_window_update_appears_focused (window);
    }
}

/**
 * meta_window_get_icon_geometry:
 * @window: a #MetaWindow
 * @rect: (out): rectangle into which to store the returned geometry.
 *
 * Gets the location of the icon corresponding to the window.
 *
 * The location will be provided set by the task bar or other user interface
 * element displaying the icon, and is relative to the root window.
 *
 * Return value: %TRUE if the icon geometry was successfully retrieved.
 */
gboolean
meta_window_get_icon_geometry (MetaWindow   *window,
                               MtkRectangle *rect)
{
  MetaWindowPrivate *priv;

  g_return_val_if_fail (!window->override_redirect, FALSE);

  priv = meta_window_get_instance_private (window);
  return gr8_window_icon_geometry_get (&priv->icon_geometry, rect);
}

/**
 * meta_window_set_icon_geometry:
 * @window: a #MetaWindow
 * @rect: (nullable): rectangle with the desired geometry or %NULL.
 *
 * Sets or unsets the location of the icon corresponding to the window.
 *
 * If set, the location should correspond to a dock, task bar or other user
 * interface element displaying the icon, and is relative to the root window.
 */
void
meta_window_set_icon_geometry (MetaWindow   *window,
                               MtkRectangle *rect)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_icon_geometry_set (&priv->icon_geometry, rect);
}

static GList *
meta_window_ref_workspace_snapshot (MetaWindow *window)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;

  if (window->on_all_workspaces)
    return meta_workspace_manager_ref_snapshot (workspace_manager);
  else if (window->workspace != NULL)
    return g_list_prepend (NULL, g_object_ref (window->workspace));
  else if (window->constructing)
    return NULL;
  else
    g_assert_not_reached ();
  return NULL;
}

static void
invalidate_work_areas (MetaWindow *window)
{
  MetaWorkspaceManager *manager = window->display->workspace_manager;
  g_autoptr (MetaWorkspaceManager) hold_manager = g_object_ref (manager);
  g_autolist (GObject) workspaces = meta_window_ref_workspace_snapshot (window);

  for (GList *l = workspaces; l; l = l->next)
    {
      if (meta_workspace_manager_has_workspace (hold_manager, l->data))
        meta_workspace_invalidate_work_area (l->data);
    }
}

void
meta_window_update_struts (MetaWindow *window)
{
  g_autoptr (GObject) held_display = g_object_ref (G_OBJECT (window->display));
  g_autoptr (MetaWindow) held_window = g_object_ref (window);

  if (!window->unmanaging && !window->display->closing &&
      META_WINDOW_GET_CLASS (window)->update_struts (held_window))
    invalidate_work_areas (window);
}

gboolean
meta_window_has_struts (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_struts_has (&priv->struts);
}

gsize
meta_window_copy_struts (MetaWindow *window,
                         MetaStrut   output[META_WINDOW_MAX_STRUTS])
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_struts_copy (&priv->struts, output);
}

guint64
meta_window_begin_struts (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_struts_begin (&priv->struts);
}

gboolean
meta_window_finish_struts (MetaWindow      *window,
                           guint64          ticket,
                           const MetaStrut *struts,
                           gsize            n_struts)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  if (window->unmanaging || window->display->closing)
    return FALSE;

  return gr8_window_struts_finish (&priv->struts, ticket, struts, n_struts);
}

static void
meta_window_type_changed (MetaWindow *window)
{
  gboolean old_decorated = window->decorated;
  gboolean had_focus = meta_window_has_focus (window);
  GObject  *object = G_OBJECT (window);

  window->attached = meta_window_should_attach_to_parent (window);
  meta_window_recalc_features (window);

  if (!window->override_redirect)
    set_net_wm_state (window);

#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    {
      /* Update frame */
      if (window->decorated)
        meta_window_ensure_frame (window);
      else
        meta_window_destroy_frame (window);
    }
#endif

  /* update stacking constraints */
  meta_window_update_layer (window);

  if (had_focus)
    {
      MetaWorkspace *workspace = meta_window_get_workspace (window);
      guint32 timestamp = meta_display_get_current_time_roundtrip (window->display);

      meta_window_frame_transition (window, META_WINDOW_FRAME_CLEAR_FOCUS);
      meta_workspace_focus_default_window (workspace, window, timestamp);
    }

  g_object_freeze_notify (object);

  if (old_decorated != window->decorated)
    g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_DECORATED]);

  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_WINDOW_TYPE]);

  g_object_thaw_notify (object);
}

/**
 * meta_window_set_type:
 * @window: A #MetaWindow
 * @type: The #MetaWindowType
 *
 * Set the window type
 */
void
meta_window_set_type (MetaWindow     *window,
                      MetaWindowType  type)
{
  g_return_if_fail (META_IS_WINDOW (window));

  if (window->type == type)
    return;

  window->type = type;
  meta_window_type_changed (window);
}

void
meta_window_frame_size_changed (MetaWindow *window)
{
#ifdef HAVE_XWAYLAND
  MetaFrame *frame;

  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    {
      frame = meta_window_x11_get_frame (window);
      if (frame)
        meta_frame_clear_cached_borders (frame);
    }
#endif
}

static void
meta_window_get_default_skip_hints (MetaWindow *window,
                                    gboolean   *skip_taskbar_out,
                                    gboolean   *skip_pager_out)
{
  META_WINDOW_GET_CLASS (window)->get_default_skip_hints (window, skip_taskbar_out, skip_pager_out);
}

typedef enum
{
  GR8_FEATURE_DECORATED = 1 << 0,
  GR8_FEATURE_BORDER_ONLY = 1 << 1,
  GR8_FEATURE_CLOSE = 1 << 2,
  GR8_FEATURE_MINIMIZE = 1 << 3,
  GR8_FEATURE_MAXIMIZE = 1 << 4,
  GR8_FEATURE_MOVE = 1 << 5,
  GR8_FEATURE_RESIZE = 1 << 6,
  GR8_FEATURE_FULLSCREEN = 1 << 7,
  GR8_FEATURE_ALWAYS_STICKY = 1 << 8,
  GR8_FEATURE_SKIP_TASKBAR = 1 << 9,
  GR8_FEATURE_SKIP_PAGER = 1 << 10,
} Gr8WindowFeature;

typedef enum
{
  GR8_FEATURE_INPUT_X11 = 1 << 0,
  GR8_FEATURE_INPUT_OVERRIDE_REDIRECT = 1 << 1,
  GR8_FEATURE_INPUT_FRAMELESS = 1 << 2,
  GR8_FEATURE_INPUT_FULLSCREEN = 1 << 3,
  GR8_FEATURE_INPUT_MONITOR = 1 << 4,
  GR8_FEATURE_INPUT_TRANSIENT = 1 << 5,
  GR8_FEATURE_INPUT_HIDDEN_FROM_LIST = 1 << 6,
  GR8_FEATURE_INPUT_CONSTRUCTING = 1 << 7,
  GR8_FEATURE_INPUT_UNMANAGING = 1 << 8,
} Gr8WindowFeatureInput;

typedef enum
{
  GR8_FEATURE_READ,
  GR8_FEATURE_REPORT_RESIZE_HINT,
  GR8_FEATURE_QUERY_SCREEN,
  GR8_FEATURE_QUERY_WORK_AREA,
  GR8_FEATURE_READ_SKIP_INPUTS,
  GR8_FEATURE_READ_BACKEND_SKIP_HINTS,
  GR8_FEATURE_PUBLISH,
  GR8_FEATURE_NOTIFY_SKIP_TASKBAR,
  GR8_FEATURE_UPDATE_STICKY,
  GR8_FEATURE_SET_ALLOWED_ACTIONS,
  GR8_FEATURE_NOTIFY_RESIZABLE,
  GR8_FEATURE_INVALIDATE_FRAME,
} Gr8WindowFeatureStep;

typedef struct
{
  guint flags;
  guint motif;
  guint input;
  int kind;
  int min[2];
  int max[2];
  int available[2];
  guint skip_hints;
} Gr8WindowFeatureFacts;

__attribute__ ((visibility ("hidden")))
void gr8_window_recalculate_features (MetaWindow             *window,
                                       Gr8WindowFeatureFacts  (* apply) (MetaWindow *,
                                                                         Gr8WindowFeatureStep,
                                                                         guint));

static void
publish_window_features (MetaWindow *window,
                         guint       flags)
{
  window->decorated = !!(flags & GR8_FEATURE_DECORATED);
  window->border_only = !!(flags & GR8_FEATURE_BORDER_ONLY);
  window->has_close_func = !!(flags & GR8_FEATURE_CLOSE);
  window->has_minimize_func = !!(flags & GR8_FEATURE_MINIMIZE);
  window->has_maximize_func = !!(flags & GR8_FEATURE_MAXIMIZE);
  window->has_move_func = !!(flags & GR8_FEATURE_MOVE);
  window->has_resize_func = !!(flags & GR8_FEATURE_RESIZE);
  window->has_fullscreen_func = !!(flags & GR8_FEATURE_FULLSCREEN);
  window->always_sticky = !!(flags & GR8_FEATURE_ALWAYS_STICKY);
  window->skip_taskbar = !!(flags & GR8_FEATURE_SKIP_TASKBAR);
  window->skip_pager = !!(flags & GR8_FEATURE_SKIP_PAGER);
}

static Gr8WindowFeatureFacts
apply_window_feature_step (MetaWindow           *window,
                           Gr8WindowFeatureStep  step,
                           guint                 flags)
{
  Gr8WindowFeatureFacts facts = { 0 };
  MetaSizeHints hints;

  switch (step)
    {
    case GR8_FEATURE_READ:
      break;
    case GR8_FEATURE_REPORT_RESIZE_HINT:
      publish_window_features (window, flags);
      hints = meta_window_get_normal_hints (window);
      meta_topic (META_DEBUG_X11,
                  "Window %s sets an MWM hint indicating it isn't resizable, "
                  "but sets min size %d x %d and max size %d x %d; "
                  "this doesn't make much sense.",
                  window->desc, hints.min_width, hints.min_height,
                  hints.max_width, hints.max_height);
      break;
    case GR8_FEATURE_QUERY_SCREEN:
      publish_window_features (window, flags);
      meta_display_get_size (window->display,
                             &facts.available[0], &facts.available[1]);
      break;
    case GR8_FEATURE_QUERY_WORK_AREA:
      {
        MtkRectangle work_area, client_rect;

        publish_window_features (window, flags);
        meta_window_get_work_area_current_monitor (window, &work_area);
        if (!window->unmanaging)
          {
            meta_window_frame_rect_to_client_rect (window, &work_area, &client_rect);
            facts.available[0] = client_rect.width;
            facts.available[1] = client_rect.height;
          }
        break;
      }
    case GR8_FEATURE_READ_SKIP_INPUTS:
      publish_window_features (window, flags);
      hints = meta_window_get_normal_hints (window);
      meta_topic (META_DEBUG_WINDOW_OPS,
                  "Window %s fullscreen = %d not resizable, maximizable = %d fullscreenable = %d min size %dx%d max size %dx%d",
                  window->desc, meta_window_is_fullscreen (window),
                  window->has_maximize_func, window->has_fullscreen_func,
                  hints.min_width, hints.min_height, hints.max_width, hints.max_height);
      break;
    case GR8_FEATURE_READ_BACKEND_SKIP_HINTS:
      {
        gboolean skip_taskbar_hint, skip_pager_hint;

        meta_window_get_default_skip_hints (window, &skip_taskbar_hint, &skip_pager_hint);
        facts.skip_hints = (skip_taskbar_hint ? GR8_FEATURE_SKIP_TASKBAR : 0) |
                           (skip_pager_hint ? GR8_FEATURE_SKIP_PAGER : 0);
        break;
      }
    case GR8_FEATURE_PUBLISH:
      publish_window_features (window, flags);
      meta_topic (META_DEBUG_WINDOW_OPS,
                  "Window %s decorated = %d border_only = %d has_close = %d has_minimize = %d has_maximize = %d has_move = %d skip_taskbar = %d skip_pager = %d",
                  window->desc, window->decorated, window->border_only,
                  window->has_close_func, window->has_minimize_func,
                  window->has_maximize_func, window->has_move_func,
                  window->skip_taskbar, window->skip_pager);
      break;
    case GR8_FEATURE_NOTIFY_SKIP_TASKBAR:
      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_SKIP_TASKBAR]);
      break;
    case GR8_FEATURE_UPDATE_STICKY:
      meta_window_on_all_workspaces_changed (window);
      break;
    case GR8_FEATURE_SET_ALLOWED_ACTIONS:
      set_allowed_actions_hint (window);
      break;
    case GR8_FEATURE_NOTIFY_RESIZABLE:
      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_RESIZEABLE]);
      break;
    case GR8_FEATURE_INVALIDATE_FRAME:
      meta_window_frame_size_changed (window);
      break;
    }

  facts.flags =
    (window->decorated           ? GR8_FEATURE_DECORATED : 0) |
    (window->border_only         ? GR8_FEATURE_BORDER_ONLY : 0) |
    (window->has_close_func      ? GR8_FEATURE_CLOSE : 0) |
    (window->has_minimize_func   ? GR8_FEATURE_MINIMIZE : 0) |
    (window->has_maximize_func   ? GR8_FEATURE_MAXIMIZE : 0) |
    (window->has_move_func       ? GR8_FEATURE_MOVE : 0) |
    (window->has_resize_func     ? GR8_FEATURE_RESIZE : 0) |
    (window->has_fullscreen_func ? GR8_FEATURE_FULLSCREEN : 0) |
    (window->always_sticky       ? GR8_FEATURE_ALWAYS_STICKY : 0) |
    (window->skip_taskbar         ? GR8_FEATURE_SKIP_TASKBAR : 0) |
    (window->skip_pager           ? GR8_FEATURE_SKIP_PAGER : 0);
  facts.kind = window->type;
  facts.input =
    (window->unmanaging ? GR8_FEATURE_INPUT_UNMANAGING : 0) |
    (window->constructing ? GR8_FEATURE_INPUT_CONSTRUCTING : 0) |
    (window->skip_from_window_list ? GR8_FEATURE_INPUT_HIDDEN_FROM_LIST : 0) |
    (window->monitor ? GR8_FEATURE_INPUT_MONITOR : 0) |
    (meta_window_is_fullscreen (window) ? GR8_FEATURE_INPUT_FULLSCREEN : 0) |
    (window->override_redirect ? GR8_FEATURE_INPUT_OVERRIDE_REDIRECT : 0);
  if (step == GR8_FEATURE_READ || step == GR8_FEATURE_REPORT_RESIZE_HINT)
    {
      if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
        facts.input |= GR8_FEATURE_INPUT_X11;
      /* The border-only override cannot turn a frameless type into a frame. */
      if (meta_window_get_frame_type (window) == META_FRAME_TYPE_LAST)
        facts.input |= GR8_FEATURE_INPUT_FRAMELESS;
      facts.motif =
        (window->mwm_decorated         ? GR8_FEATURE_DECORATED : 0) |
        (window->mwm_border_only       ? GR8_FEATURE_BORDER_ONLY : 0) |
        (window->mwm_has_close_func    ? GR8_FEATURE_CLOSE : 0) |
        (window->mwm_has_minimize_func ? GR8_FEATURE_MINIMIZE : 0) |
        (window->mwm_has_maximize_func ? GR8_FEATURE_MAXIMIZE : 0) |
        (window->mwm_has_move_func     ? GR8_FEATURE_MOVE : 0) |
        (window->mwm_has_resize_func   ? GR8_FEATURE_RESIZE : 0);
    }
  if (step == GR8_FEATURE_READ_SKIP_INPUTS && meta_window_get_transient_for (window))
    facts.input |= GR8_FEATURE_INPUT_TRANSIENT;
  if (step == GR8_FEATURE_READ || step == GR8_FEATURE_QUERY_SCREEN ||
      step == GR8_FEATURE_QUERY_WORK_AREA)
    {
      hints = meta_window_get_normal_hints (window);
      facts.min[0] = hints.min_width;
      facts.min[1] = hints.min_height;
      facts.max[0] = hints.max_width;
      facts.max[1] = hints.max_height;
    }

  return facts;
}

void
meta_window_recalc_features (MetaWindow *window)
{
  g_autoptr (MetaWindow) held_window = g_object_ref (window);

  G_STATIC_ASSERT (META_WINDOW_NORMAL == 0 && META_WINDOW_DESKTOP == 1 &&
                   META_WINDOW_DOCK == 2 && META_WINDOW_DIALOG == 3 &&
                   META_WINDOW_MODAL_DIALOG == 4 && META_WINDOW_TOOLBAR == 5 &&
                   META_WINDOW_OVERRIDE_OTHER == 15);

  gr8_window_recalculate_features (held_window, apply_window_feature_step);
}

void
meta_window_show_menu (MetaWindow         *window,
                       MetaWindowMenuType  menu,
                       int                 x,
                       int                 y)
{
  g_return_if_fail (!window->override_redirect);
  meta_compositor_show_window_menu (window->display->compositor, window, menu, x, y);
}

void
meta_window_get_work_area_for_logical_monitor (MetaWindow         *window,
                                               MetaLogicalMonitor *logical_monitor,
                                               MtkRectangle       *area)
{
  g_autoptr (MetaWindow) held_window = g_object_ref (window);
  g_autoptr (MetaLogicalMonitor) held_monitor = NULL;
  g_autolist (GObject) workspaces = NULL;
  GList *tmp;

  g_assert (logical_monitor);
  held_monitor = g_object_ref (logical_monitor);

  /* Initialize to the whole monitor */
  *area = logical_monitor->rect;

  /* Building a cache can reenter through diagnostic handlers. The
   * workspace manager's list can change while we visit its work areas. */
  workspaces = meta_window_ref_workspace_snapshot (window);
  for (tmp = workspaces; tmp; tmp = tmp->next)
    {
      MtkRectangle workspace_work_area;
      meta_workspace_get_work_area_for_logical_monitor (tmp->data,
                                                        logical_monitor,
                                                        &workspace_work_area);
      mtk_rectangle_intersect (area,
                               &workspace_work_area,
                               area);
    }

  meta_topic (META_DEBUG_WORKAREA,
              "Window %s monitor %d has work area %d,%d %d x %d",
              window->desc, logical_monitor->number,
              area->x, area->y, area->width, area->height);
}

__attribute__ ((visibility ("hidden")))
MetaLogicalMonitor *gr8_choose_work_area_monitor (const GList        *monitors,
                                                  MetaLogicalMonitor *current,
                                                  MetaLogicalMonitor *target);

static MetaLogicalMonitor *
get_work_area_monitor (MetaWindow *window)
{
  MetaMonitorManager *manager =
    meta_backend_get_monitor_manager (backend_from_window (window));
  MetaLogicalMonitor *monitor;

  /* The backend can calculate configure bounds before move/resize publishes
   * the new window monitor. The old object is kept for leave/enter effects,
   * but its index now belongs to a different display configuration. */
  monitor = gr8_choose_work_area_monitor (
    meta_monitor_manager_get_logical_monitors (manager),
    window->monitor, window->target_monitor);
  if (!monitor && !window->unmanaging)
    monitor = meta_window_find_monitor_from_id (window);

  return monitor;
}

/**
 * meta_window_get_work_area_current_monitor:
 * @window: a #MetaWindow
 * @area: (out): a location to store the work area
 *
 * Get the work area for the monitor @window is currently on.
 */
void
meta_window_get_work_area_current_monitor (MetaWindow   *window,
                                           MtkRectangle *area)
{
  MetaLogicalMonitor *monitor = get_work_area_monitor (window);

  if (monitor)
    meta_window_get_work_area_for_logical_monitor (window, monitor, area);
  else
    *area = (MtkRectangle) { 0 };
}

/**
 * meta_window_get_work_area_for_monitor:
 * @window: a #MetaWindow
 * @which_monitor: a moniotr to get the work area for
 * @area: (out): a location to store the work area
 *
 * Get the work area for @window, given the monitor index
 * @which_monitor.
 */
void
meta_window_get_work_area_for_monitor (MetaWindow   *window,
                                       int           which_monitor,
                                       MtkRectangle *area)
{
  MetaBackend *backend = backend_from_window (window);
  MetaMonitorManager *monitor_manager = meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *logical_monitor;

  g_return_if_fail (which_monitor >= 0);

  logical_monitor =
    meta_monitor_manager_get_logical_monitor_from_number (monitor_manager,
                                                          which_monitor);

  meta_window_get_work_area_for_logical_monitor (window, logical_monitor, area);
}

/**
 * meta_window_get_work_area_all_monitors:
 * @window: a #MetaWindow
 * @area: (out): a location to store the work area
 *
 * Get the work area for all monitors for @window.
 */
void
meta_window_get_work_area_all_monitors (MetaWindow   *window,
                                        MtkRectangle *area)
{
  g_autoptr (MetaWindow) held_window = g_object_ref (window);
  g_autolist (GObject) workspaces = NULL;
  GList *tmp;
  MtkRectangle display_rect = { 0 };

  meta_display_get_size (window->display,
                         &display_rect.width,
                         &display_rect.height);

  /* Initialize to the whole display */
  *area = display_rect;

  workspaces = meta_window_ref_workspace_snapshot (window);
  for (tmp = workspaces; tmp; tmp = tmp->next)
    {
      MtkRectangle workspace_work_area;
      meta_workspace_get_work_area_all_monitors (tmp->data,
                                                 &workspace_work_area);
      mtk_rectangle_intersect (area,
                               &workspace_work_area,
                               area);
    }

  meta_topic (META_DEBUG_WORKAREA,
              "Window %s has whole-screen work area %d,%d %d x %d",
              window->desc, area->x, area->y, area->width, area->height);
}

int
meta_window_get_current_tile_monitor_number (MetaWindow *window)
{
  int tile_monitor_number =
    meta_window_config_get_tile_monitor_number (window->config);

  if (tile_monitor_number < 0)
    {
      g_warning ("%s called with an invalid monitor number; "
                 "using 0 instead", G_STRFUNC);
      tile_monitor_number = 0;
    }

  return tile_monitor_number;
}

void
meta_window_get_tile_area (MetaWindow   *window,
                           MetaTileMode  tile_mode,
                           MtkRectangle *tile_area)
{
  MtkRectangle work_area;
  int tile_monitor_number;
  double fraction;

  g_return_if_fail (tile_mode != META_TILE_NONE);

  tile_monitor_number = meta_window_get_current_tile_monitor_number (window);

  meta_window_get_work_area_for_monitor (window, tile_monitor_number, &work_area);
  meta_window_get_tile_fraction_with_mode (window,
                                           window->config,
                                           tile_mode,
                                           &fraction);

  gr8_tile_window_area (&work_area, fraction, tile_mode, tile_area);
}

/**
 * meta_window_foreach_transient:
 * @window: a #MetaWindow
 * @func: (scope call) (closure user_data): Called for each window which is a transient of @window (transitively)
 * @user_data: User data
 *
 * Call @func for every window which is either transient for @window, or is
 * a transient of a window which is in turn transient for @window.
 * The order of window enumeration is not defined.
 *
 * Iteration will stop if @func at any point returns %FALSE.
 */
void
meta_window_foreach_transient (MetaWindow            *window,
                               MetaWindowForeachFunc  func,
                               void                  *user_data)
{
  g_autoptr (MetaWindow) held_window = g_object_ref (window);
  GSList *windows;
  GSList *tmp;

  windows = meta_display_list_windows (window->display, META_LIST_DEFAULT);
  for (GSList *l = windows; l; l = l->next)
    g_object_ref (l->data);

  tmp = windows;
  while (tmp != NULL)
    {
      MetaWindow *transient = tmp->data;

      if (!transient->unmanaging &&
          meta_window_is_ancestor_of_transient (window, transient))
        {
          if (!(*func) (transient, user_data))
            break;
        }

      tmp = tmp->next;
    }

  g_slist_free_full (windows, g_object_unref);
}

/**
 * meta_window_foreach_ancestor:
 * @window: a #MetaWindow
 * @func: (scope call) (closure user_data): Called for each window which is a transient parent of @window
 * @user_data: User data
 *
 * If @window is transient, call @func with the window for which it's transient,
 * repeatedly until either we find a non-transient window, or @func returns %FALSE.
 */
void
meta_window_foreach_ancestor (MetaWindow            *window,
                              MetaWindowForeachFunc  func,
                              void                  *user_data)
{
  MetaWindow *w;

  w = window;
  do
    {
      w = meta_window_get_transient_for (w);
    }
  while (w && (*func) (w, user_data));
}

typedef struct
{
  MetaWindow *ancestor;
  gboolean found;
} FindAncestorData;

static gboolean
find_ancestor_func (MetaWindow *window,
                    void       *data)
{
  FindAncestorData *d = data;

  if (window == d->ancestor)
    {
      d->found = TRUE;
      return FALSE;
    }

  return TRUE;
}

/**
 * meta_window_is_ancestor_of_transient:
 * @window: a #MetaWindow
 * @transient: a #MetaWindow
 *
 * The function determines whether @window is an ancestor of @transient; it does
 * so by traversing the @transient's ancestors until it either locates @window
 * or reaches an ancestor that is not transient.
 *
 * Return Value: %TRUE if window is an ancestor of transient.
 */
gboolean
meta_window_is_ancestor_of_transient (MetaWindow *window,
                                      MetaWindow *transient)
{
  FindAncestorData d;

  d.ancestor = window;
  d.found = FALSE;

  meta_window_foreach_ancestor (transient, find_ancestor_func, &d);

  return d.found;
}

/**
 * meta_window_begin_grab_op:
 * @window:
 * @op:
 * @sprite: (nullable):
 * @timestamp:
 * @pos_hint: (nullable):
 **/
gboolean
meta_window_begin_grab_op (MetaWindow       *window,
                           MetaGrabOp        op,
                           ClutterSprite    *sprite,
                           guint32           timestamp,
                           graphene_point_t *pos_hint)
{
  return meta_compositor_drag_window (window->display->compositor,
                                      window, op,
                                      META_DRAG_WINDOW_FLAG_NONE,
                                      sprite,
                                      timestamp,
                                      pos_hint);
}

MetaStackLayer
meta_window_get_default_layer (MetaWindow *window)
{
  if (window->wm_state_below)
    return META_LAYER_BOTTOM;
  else if (window->wm_state_above && !meta_window_is_maximized (window))
    return META_LAYER_TOP;
  else if (window->type == META_WINDOW_DESKTOP)
    return META_LAYER_DESKTOP;
  else if (window->type == META_WINDOW_DOCK)
    {
      if (window->monitor && window->monitor->in_fullscreen)
        return META_LAYER_BOTTOM;
      else
        return META_LAYER_DOCK;
    }
  else
    return META_LAYER_NORMAL;
}

void
meta_window_update_layer (MetaWindow *window)
{
#ifdef HAVE_XWAYLAND
  MetaGroup *group = NULL;

  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11)
    group = meta_window_x11_get_group (window);

  meta_stack_freeze (window->display->stack);
  if (group)
    meta_group_update_layers (group);
  else
    meta_stack_update_layer (window->display->stack);
  meta_stack_thaw (window->display->stack);
#else
  meta_stack_freeze (window->display->stack);
  meta_stack_update_layer (window->display->stack);
  meta_stack_thaw (window->display->stack);
#endif
}

/* ensure_mru_position_after ensures that window appears after
 * below_this_one in the active_workspace's mru_list (i.e. it treats
 * window as having been less recently used than below_this_one)
 */
static void
ensure_mru_position_after (MetaWindow *window,
                           MetaWindow *after_this_one)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;

  meta_workspace_mru_after (meta_workspace_manager_get_active_workspace (workspace_manager), window, after_this_one);
}

gboolean
meta_window_is_in_stack (MetaWindow *window)
{
  return window->stack_position >= 0;
}

void
meta_window_stack_just_below (MetaWindow *window,
                              MetaWindow *below_this_one)
{
  g_return_if_fail (window         != NULL);
  g_return_if_fail (below_this_one != NULL);

  if (window->stack_position > below_this_one->stack_position)
    {
      meta_topic (META_DEBUG_STACK,
                  "Setting stack position of window %s to %d (making it below window %s).",
                  window->desc,
                  below_this_one->stack_position,
                  below_this_one->desc);
      meta_window_set_stack_position (window, below_this_one->stack_position);
    }
  else
    {
      meta_topic (META_DEBUG_STACK,
                  "Window %s  was already below window %s.",
                  window->desc, below_this_one->desc);
    }
}

void
meta_window_stack_just_above (MetaWindow *window,
                              MetaWindow *above_this_one)
{
  g_return_if_fail (window         != NULL);
  g_return_if_fail (above_this_one != NULL);

  if (window->stack_position < above_this_one->stack_position)
    {
      meta_topic (META_DEBUG_STACK,
                  "Setting stack position of window %s to %d (making it above window %s).",
                  window->desc,
                  above_this_one->stack_position,
                  above_this_one->desc);
      meta_window_set_stack_position (window, above_this_one->stack_position);
    }
  else
    {
      meta_topic (META_DEBUG_STACK,
                  "Window %s  was already above window %s.",
                  window->desc, above_this_one->desc);
    }
}

/**
 * meta_window_get_user_time:
 * @window: a #MetaWindow
 *
 * The user time represents a timestamp for the last time the user
 * interacted with this window.
 *
 * Note this property is only available for non-override-redirect windows.
 *
 * The property is set by Mutter initially upon window creation,
 * and updated thereafter on input events (key and button presses) seen by Mutter,
 * client updates to the _NET_WM_USER_TIME property (if later than the current time)
 * and when focusing the window.
 *
 * Returns: The last time the user interacted with this window.
 */
guint32
meta_window_get_user_time (MetaWindow *window)
{
  return window->net_wm_user_time;
}

void
meta_window_set_user_time (MetaWindow *window,
                           guint32     timestamp)
{
  /* FIXME: If Soeren's suggestion in bug 151984 is implemented, it will allow
   * us to sanity check the timestamp here and ensure it doesn't correspond to
   * a future time.
   */

  g_return_if_fail (!window->override_redirect);

  /* Only update the time if this timestamp is newer... */
  if (window->net_wm_user_time_set &&
      XSERVER_TIME_IS_BEFORE (timestamp, window->net_wm_user_time))
    {
      meta_topic (META_DEBUG_STARTUP,
                  "Window %s _NET_WM_USER_TIME not updated to %u, because it "
                  "is less than %u",
                  window->desc, timestamp, window->net_wm_user_time);
    }
  else
    {
      meta_topic (META_DEBUG_STARTUP,
                  "Window %s has _NET_WM_USER_TIME of %u",
                  window->desc, timestamp);
      window->net_wm_user_time_set = TRUE;
      window->net_wm_user_time = timestamp;
      meta_display_note_user_time (window->display, timestamp);

      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_USER_TIME]);
    }
}

/**
 * meta_window_get_stable_sequence:
 * @window: A #MetaWindow
 *
 * The stable sequence number is a monotonicially increasing
 * unique integer assigned to each #MetaWindow upon creation.
 *
 * This number can be useful for sorting windows in a stable
 * fashion.
 *
 * Returns: Internal sequence number for this window
 */
guint32
meta_window_get_stable_sequence (MetaWindow *window)
{
  g_return_val_if_fail (META_IS_WINDOW (window), 0);

  return window->stable_sequence;
}

/* Sets the demands_attention hint on a window, but only
 * if it's at least partially obscured (see #305882).
 */
void
meta_window_set_demands_attention (MetaWindow *window)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;
  MtkRectangle candidate_rect, other_rect;
  GList *stack = window->display->stack->sorted;
  MetaWindow *other_window;
  gboolean obscured = FALSE;

  MetaWorkspace *workspace = meta_workspace_manager_get_active_workspace (workspace_manager);

  if (window->wm_state_demands_attention)
    return;

  if (!meta_window_located_on_workspace (window, workspace))
    {
      /* windows on other workspaces are necessarily obscured */
      obscured = TRUE;
    }
  else if (window->minimized)
    {
      obscured = TRUE;
    }
  else
    {
      meta_window_get_frame_rect (window, &candidate_rect);

      /* The stack is sorted with the top windows first. */

      while (stack != NULL && stack->data != window)
        {
          other_window = stack->data;
          stack = stack->next;

          if (meta_window_located_on_workspace (other_window, workspace))
            {
              meta_window_get_frame_rect (other_window, &other_rect);

              if (mtk_rectangle_overlap (&candidate_rect, &other_rect))
                {
                  obscured = TRUE;
                  break;
                }
            }
        }
    }

  if (obscured)
    {
      meta_topic (META_DEBUG_WINDOW_OPS,
                  "Marking %s as needing attention",
                  window->desc);

      window->wm_state_demands_attention = TRUE;
      set_net_wm_state (window);
      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_DEMANDS_ATTENTION]);
      g_signal_emit_by_name (window->display, "window-demands-attention",
                             window);
    }
  else
    {
      /* If the window's in full view, there's no point setting the flag. */

      meta_topic (META_DEBUG_WINDOW_OPS,
                  "Not marking %s as needing attention because "
                  "it's in full view",
                  window->desc);
    }
}

void
meta_window_unset_demands_attention (MetaWindow *window)
{
  meta_topic (META_DEBUG_WINDOW_OPS,
              "Marking %s as not needing attention", window->desc);

  if (window->wm_state_demands_attention)
    {
      window->wm_state_demands_attention = FALSE;
      set_net_wm_state (window);
      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_DEMANDS_ATTENTION]);
    }
}

/**
 * meta_window_appears_focused:
 * @window: a #MetaWindow
 *
 * Determines if the window should be drawn with a focused appearance.
 *
 * This is true for focused windows but also true for windows with a focused modal
 * dialog attached.
 *
 * Return value: %TRUE if the window should be drawn with a focused frame
 */
gboolean
meta_window_appears_focused (MetaWindow *window)
{
  return window->appears_focused;
}

gboolean
meta_window_has_focus (MetaWindow *window)
{
  return window->has_focus;
}

/**
 * meta_window_is_override_redirect:
 * @window: A #MetaWindow
 *
 * Returns: %TRUE if this window isn't managed by mutter; it will
 * control its own positioning and mutter won't draw decorations
 * among other things.  In X terminology this is "override redirect".
 */
gboolean
meta_window_is_override_redirect (MetaWindow *window)
{
  return window->override_redirect;
}

/**
 * meta_window_is_skip_taskbar:
 * @window: A #MetaWindow
 *
 * Gets whether this window should be ignored by task lists.
 *
 * Return value: %TRUE if the skip bar hint is set.
 */
gboolean
meta_window_is_skip_taskbar (MetaWindow *window)
{
  g_return_val_if_fail (META_IS_WINDOW (window), FALSE);

  return window->skip_taskbar;
}

/**
 * meta_window_get_display:
 * @window: A #MetaWindow
 *
 * Returns: (transfer none): The display for @window
 */
MetaDisplay *
meta_window_get_display (MetaWindow *window)
{
  return window->display;
}

MetaWindowType
meta_window_get_window_type (MetaWindow *window)
{
  return window->type;
}

/**
 * meta_window_get_workspace:
 * @window: a #MetaWindow
 *
 * Gets the [class@Meta.Workspace] that the window is currently displayed on.
 *
 * If the window is on all workspaces, returns the currently active
 * workspace.
 *
 * Return value: (transfer none): the #MetaWorkspace for the window
 */
MetaWorkspace *
meta_window_get_workspace (MetaWindow *window)
{
  MetaWorkspaceManager *workspace_manager = window->display->workspace_manager;

  if (window->on_all_workspaces)
    return meta_workspace_manager_get_active_workspace (workspace_manager);
  else
    return window->workspace;
}

gboolean
meta_window_is_on_all_workspaces (MetaWindow *window)
{
  return window->on_all_workspaces;
}

gboolean
meta_window_is_hidden (MetaWindow *window)
{
  return window->hidden;
}

const char *
meta_window_get_description (MetaWindow *window)
{
  if (!window)
    return NULL;

  return window->desc;
}

/**
 * meta_window_get_wm_class:
 * @window: a #MetaWindow
 *
 * Return the current value of the name part of `WM_CLASS` X property.
 *
 * Returns: (nullable): the current value of the name part of `WM_CLASS` X
 * property
 */
const char *
meta_window_get_wm_class (MetaWindow *window)
{
  MetaWindowPrivate *priv;

  if (!window)
    return NULL;

  priv = meta_window_get_instance_private (window);
  return gr8_window_identity_metadata_get (&priv->identity_metadata, GR8_WINDOW_CLASS);
}

/**
 * meta_window_get_wm_class_instance:
 * @window: a #MetaWindow
 *
 * Return the current value of the instance part of `WM_CLASS` X property.
 *
 * Returns: (nullable): the current value of the instance part of `WM_CLASS` X
 * property.
 */
const char *
meta_window_get_wm_class_instance (MetaWindow *window)
{
  MetaWindowPrivate *priv;

  if (!window)
    return NULL;

  priv = meta_window_get_instance_private (window);
  return gr8_window_identity_metadata_get (&priv->identity_metadata, GR8_WINDOW_INSTANCE);
}

/**
 * meta_window_get_sandboxed_app_id:
 * @window: a #MetaWindow
 *
 * Gets an unique id for a sandboxed app (currently flatpaks and snaps are
 * supported).
 *
 * Returns: (transfer none) (nullable): the sandboxed application ID or %NULL
 **/
const char *
meta_window_get_sandboxed_app_id (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  /* We're abusing this API here not to break the gnome shell assumptions
   * or adding a new function, to be renamed to generic names in new versions */
  return gr8_window_sandboxed_id_get (&priv->sandboxed_id);
}

static const char *
get_gtk_identity (MetaWindow                 *window,
                   MetaWindowGtkIdentityField field)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_gtk_identity_get (&priv->gtk_identity, field);
}

/**
 * meta_window_get_gtk_application_id:
 * @window: a #MetaWindow
 *
 * Returns: (transfer none) (nullable): the application ID
 **/
const char *
meta_window_get_gtk_application_id (MetaWindow *window)
{
  return get_gtk_identity (window, META_WINDOW_GTK_APPLICATION_ID);
}

/**
 * meta_window_get_gtk_unique_bus_name:
 * @window: a #MetaWindow
 *
 * Returns: (transfer none) (nullable): the unique name
 **/
const char *
meta_window_get_gtk_unique_bus_name (MetaWindow *window)
{
  return get_gtk_identity (window, META_WINDOW_GTK_UNIQUE_BUS_NAME);
}

/**
 * meta_window_get_gtk_application_object_path:
 * @window: a #MetaWindow
 *
 * Returns: (transfer none) (nullable): the object path
 **/
const char *
meta_window_get_gtk_application_object_path (MetaWindow *window)
{
  return get_gtk_identity (window, META_WINDOW_GTK_APPLICATION_OBJECT_PATH);
}

/**
 * meta_window_get_gtk_window_object_path:
 * @window: a #MetaWindow
 *
 * Returns: (transfer none) (nullable): the object path
 **/
const char *
meta_window_get_gtk_window_object_path (MetaWindow *window)
{
  return get_gtk_identity (window, META_WINDOW_GTK_WINDOW_OBJECT_PATH);
}

/**
 * meta_window_get_gtk_app_menu_object_path:
 * @window: a #MetaWindow
 *
 * Returns: (transfer none) (nullable): the object path
 **/
const char *
meta_window_get_gtk_app_menu_object_path (MetaWindow *window)
{
  return get_gtk_identity (window, META_WINDOW_GTK_APP_MENU_PATH);
}

/**
 * meta_window_get_gtk_menubar_object_path:
 * @window: a #MetaWindow
 *
 * Returns: (transfer none) (nullable): the object path
 **/
const char *
meta_window_get_gtk_menubar_object_path (MetaWindow *window)
{
  return get_gtk_identity (window, META_WINDOW_GTK_MENUBAR_PATH);
}

/**
 * meta_window_get_compositor_private:
 * @window: a #MetaWindow
 *
 * Gets the compositor's wrapper object for @window.
 *
 * Return value: (transfer none): the wrapper object.
 **/
GObject *
meta_window_get_compositor_private (MetaWindow *window)
{
  if (!window)
    return NULL;
  return window->compositor_private;
}

void
meta_window_set_compositor_private (MetaWindow *window,
                                    GObject    *priv)
{
  if (!window)
    return;
  window->compositor_private = priv;
}

const char *
meta_window_get_role (MetaWindow *window)
{
  if (!window)
    return NULL;

  return window_annotation (window, GR8_ANNOTATION_ROLE);
}

void
meta_window_set_role (MetaWindow *window,
                      const char *role)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_annotations_set_role (&priv->annotations, role);
}

/**
 * meta_window_get_title:
 * @window: a #MetaWindow
 *
 * Returns: the current title of the window.
 */
const char *
meta_window_get_title (MetaWindow *window)
{
  MetaWindowPrivate *priv;

  g_return_val_if_fail (META_IS_WINDOW (window), NULL);

  priv = meta_window_get_instance_private (window);
  return gr8_window_identity_metadata_get (&priv->identity_metadata, GR8_WINDOW_TITLE);
}

MetaStackLayer
meta_window_get_layer (MetaWindow *window)
{
  return window->layer;
}

/**
 * meta_window_stack_position_compare:
 * @window_a: A #MetaWindow
 * @window_b: Another #MetaWindow
 *
 * Comparison function for windows within a stack.
 *
 * Returns: -1 if window_a is below window_b, honouring layers; 1 if it's
 * above it; 0 if you passed in the same window twice!
 */
int
meta_window_stack_position_compare (gconstpointer window_a,
                                    gconstpointer window_b)
{
  const MetaWindow *meta_window_a = window_a;
  const MetaWindow *meta_window_b = window_b;
  MetaStack *stack = meta_window_a->display->stack;

  meta_stack_ensure_sorted (stack); /* update constraints, layers */

  /* Go by layer, then stack_position */
  if (meta_window_a->layer < meta_window_b->layer)
    return -1; /* move meta_window_a later in list */
  else if (meta_window_a->layer > meta_window_b->layer)
    return 1;
  else if (meta_window_a->stack_position < meta_window_b->stack_position)
    return -1; /* move meta_window_a later in list */
  else if (meta_window_a->stack_position > meta_window_b->stack_position)
    return 1;
  else
    return 0; /* not reached */
}

/**
 * meta_window_get_transient_for:
 * @window: a #MetaWindow
 *
 * Returns the #MetaWindow for the window that is pointed to by the
 * WM_TRANSIENT_FOR hint on this window (see XGetTransientForHint()
 * or XSetTransientForHint()). Mutter keeps transient windows above their
 * parents. A typical usage of this hint is for a dialog that wants to stay
 * above its associated window.
 *
 * Returns: (transfer none) (nullable): the window this window is transient for,
 * or %NULL if the WM_TRANSIENT_FOR hint is unset or does not point to a
 * toplevel window that Mutter knows about.
 */
MetaWindow *
meta_window_get_transient_for (MetaWindow *window)
{
  g_return_val_if_fail (META_IS_WINDOW (window), NULL);

  return gr8_window_transient_parent (get_window_transient_state (window));
}

/**
 * meta_window_get_pid:
 * @window: a #MetaWindow
 *
 * Returns the pid of the process that created this window, if available
 * to the windowing system.
 *
 * Note that the value returned by this is vulnerable to spoofing attacks
 * by the client.
 *
 * Return value: the pid, or 0 if not known.
 */
pid_t
meta_window_get_pid (MetaWindow *window)
{
  g_return_val_if_fail (META_IS_WINDOW (window), 0);

  if (window->client_pid == 0)
    window->client_pid = META_WINDOW_GET_CLASS (window)->get_client_pid (window);

  return window->client_pid;
}

/**
 * meta_window_get_unit_cgroup:
 * @window: a #MetaWindow
 *
 * Returns: (nullable): a #GFile for the cgroup path, or %NULL.
 */
GFile *
meta_window_get_unit_cgroup (MetaWindow *window)
{
  g_autofree char *contents = NULL;
  g_autofree char *complete_path = NULL;
  g_autofree char *unit_name = NULL;
  char *unit_end;
  pid_t pid;

  if (!window->has_valid_cgroup)
    return NULL;

  if (window->cgroup_path)
    return window->cgroup_path;

  pid = meta_window_get_pid (window);
  if (pid < 1)
    return NULL;

  if (sd_pid_get_cgroup (pid, &contents) < 0)
    {
      window->has_valid_cgroup = FALSE;
      return NULL;
    }
  g_strstrip (contents);

  complete_path = g_strdup_printf ("%s%s", "/sys/fs/cgroup", contents);

  if (sd_pid_get_user_unit (pid, &unit_name) < 0)
    {
      window->has_valid_cgroup = FALSE;
      return NULL;
    }
  g_strstrip (unit_name);

  unit_end = strstr (complete_path, unit_name) + strlen (unit_name);
  *unit_end = '\0';

  window->cgroup_path = g_file_new_for_path (complete_path);

  return window->cgroup_path;
}

gboolean
meta_window_unit_cgroup_equal (MetaWindow *window1,
                               MetaWindow *window2)
{
  GFile *window1_file, *window2_file;

  window1_file = meta_window_get_unit_cgroup (window1);
  window2_file = meta_window_get_unit_cgroup (window2);

  if (!window1_file || !window2_file)
    return FALSE;

  return g_file_equal (window1_file, window2_file);
}

/**
 * meta_window_is_remote:
 * @window: a #MetaWindow
 *
 * Returns: %TRUE if this window originates from a host
 * different from the one running mutter.
 */
gboolean
meta_window_is_remote (MetaWindow *window)
{
#ifdef HAVE_XWAYLAND
  if (META_IS_WINDOW_X11 (window))
    {
      MetaWindowX11Private *priv =
        meta_window_x11_get_private (META_WINDOW_X11 (window));

      return gr8_x11_client_machine_remote (&priv->client_machine);
    }
#endif

  return FALSE;
}

/**
 * meta_window_get_mutter_hints:
 * @window: a #MetaWindow
 *
 * Gets the current value of the _MUTTER_HINTS property.
 *
 * The purpose of the hints is to allow fine-tuning of the Window Manager and
 * Compositor behaviour on per-window basis, and is intended primarily for
 * hints that are plugin-specific.
 *
 * The property is a list of colon-separated key=value pairs. The key names for
 * any plugin-specific hints must be suitably namespaced to allow for shared
 * use; 'mutter-' key prefix is reserved for internal use, and must not be used
 * by plugins.
 *
 * Returns: (transfer none) (nullable): the _MUTTER_HINTS string, or %NULL if no
 * hints are set.
 */
const char *
meta_window_get_mutter_hints (MetaWindow *window)
{
  g_return_val_if_fail (META_IS_WINDOW (window), NULL);

  return window_annotation (window, GR8_ANNOTATION_MUTTER_HINTS);
}

void
meta_window_set_mutter_hints (MetaWindow *window,
                             const char *hints)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  if (gr8_window_annotations_set (&priv->annotations, GR8_ANNOTATION_MUTTER_HINTS, hints))
    g_object_notify (G_OBJECT (window), "mutter-hints");
}

/**
 * meta_window_get_frame_type:
 * @window: a #MetaWindow
 *
 * Gets the type of window decorations that should be used for this window.
 *
 * Return value: the frame type
 */
MetaFrameType
meta_window_get_frame_type (MetaWindow *window)
{
  MetaFrameType base_type = META_FRAME_TYPE_LAST;

  switch (window->type)
    {
    case META_WINDOW_NORMAL:
      base_type = META_FRAME_TYPE_NORMAL;
      break;

    case META_WINDOW_DIALOG:
      base_type = META_FRAME_TYPE_DIALOG;
      break;

    case META_WINDOW_MODAL_DIALOG:
      if (meta_window_is_attached_dialog (window))
        base_type = META_FRAME_TYPE_ATTACHED;
      else
        base_type = META_FRAME_TYPE_MODAL_DIALOG;
      break;

    case META_WINDOW_MENU:
      base_type = META_FRAME_TYPE_MENU;
      break;

    case META_WINDOW_UTILITY:
      base_type = META_FRAME_TYPE_UTILITY;
      break;

    case META_WINDOW_DESKTOP:
    case META_WINDOW_DOCK:
    case META_WINDOW_TOOLBAR:
    case META_WINDOW_SPLASHSCREEN:
    case META_WINDOW_DROPDOWN_MENU:
    case META_WINDOW_POPUP_MENU:
    case META_WINDOW_TOOLTIP:
    case META_WINDOW_NOTIFICATION:
    case META_WINDOW_COMBO:
    case META_WINDOW_DND:
    case META_WINDOW_OVERRIDE_OTHER:
      /* No frame */
      base_type = META_FRAME_TYPE_LAST;
      break;
    }

  if (base_type == META_FRAME_TYPE_LAST)
    {
      /* can't add border if undecorated */
      return META_FRAME_TYPE_LAST;
    }
  else if (window->border_only)
    {
      /* override base frame type */
      return META_FRAME_TYPE_BORDER;
    }
  else
    {
      return base_type;
    }
}

/**
 * meta_window_is_attached_dialog:
 * @window: a #MetaWindow
 *
 * Tests if @window should be attached to its parent window.
 *
 * If the `attach_modal_dialogs` option is not enabled, this will
 * always return %FALSE.
 *
 * Return value: whether @window should be attached to its parent
 */
gboolean
meta_window_is_attached_dialog (MetaWindow *window)
{
  return window->attached;
}

static gboolean
has_attached_foreach_func (MetaWindow *window,
                           void       *data)
{
  gboolean *is_attached = data;

  *is_attached = window->attached && !window->unmanaging;

  if (*is_attached)
    return FALSE;

  return TRUE;
}


/**
 * meta_window_has_attached_dialogs:
 * @window: a #MetaWindow
 *
 * Tests if @window has any transients attached to it.
 *
 * If the `attach_modal_dialogs` option is not enabled, this will
 * always return %FALSE.
 *
 * Return value: whether @window has attached transients
 */
gboolean
meta_window_has_attached_dialogs (MetaWindow *window)
{
  gboolean has_attached = FALSE;

  meta_window_foreach_transient (window,
                                 has_attached_foreach_func,
                                 &has_attached);
  return has_attached;
}

static gboolean
has_modals_foreach_func (MetaWindow *window,
                         void       *data)
{
  gboolean *is_modal = data;

  *is_modal = window->type == META_WINDOW_MODAL_DIALOG && !window->unmanaging;

  if (*is_modal)
    return FALSE;

  return TRUE;
}

/**
 * meta_window_has_modals:
 * @window: a #MetaWindow
 *
 * Return value: whether @window has any modal transients
 */
gboolean
meta_window_has_modals (MetaWindow *window)
{
  gboolean has_modals = FALSE;

  meta_window_foreach_transient (window, has_modals_foreach_func, &has_modals);
  return has_modals;
}

/**
 * meta_window_get_tile_match:
 * @window: a #MetaWindow
 *
 * Returns the matching tiled window on the same monitor as @window. This is
 * the topmost tiled window in a complementary tile mode that is:
 *
 *  - on the same monitor;
 *  - on the same workspace;
 *  - spanning the remaining monitor width;
 *  - there is no 3rd window stacked between both tiled windows that's
 *    partially visible in the common edge.
 *
 * Return value: (transfer none) (nullable): the matching tiled window or
 * %NULL if it doesn't exist.
 */
MetaWindow *
meta_window_get_tile_match (MetaWindow *window)
{
  return meta_window_config_get_tile_match (window->config);
}

void
meta_window_compute_tile_match (MetaWindow *window)
{
  MetaTileMode tile_mode = meta_window_config_get_tile_mode (window->config);
  MetaWindow *tile_match;

  tile_match = meta_window_find_tile_match (window, tile_mode);
  meta_window_config_set_tile_match (window->config, tile_match);
}

static MetaWindow *
meta_window_find_tile_match (MetaWindow   *window,
                             MetaTileMode  current_mode)
{
  int tile_monitor_number;
  MetaWindow *other_window;
  MetaWindow *match = NULL;
  MetaStack *stack;
  MetaTileMode match_tile_mode = META_TILE_NONE;

  if (window->minimized)
    return NULL;

  if (current_mode == META_TILE_LEFT)
    match_tile_mode = META_TILE_RIGHT;
  else if (current_mode == META_TILE_RIGHT)
    match_tile_mode = META_TILE_LEFT;
  else
    return NULL;

  stack = window->display->stack;

  tile_monitor_number =
    meta_window_config_get_tile_monitor_number (window->config);

  for (other_window = meta_stack_get_top (stack);
       other_window;
       other_window = meta_stack_get_below (stack, other_window, FALSE))
    {
      MetaTileMode other_tile_mode;
      int other_tile_monitor_number;

      if (other_window->minimized)
        continue;

      other_tile_mode = meta_window_config_get_tile_mode (other_window->config);
      if (other_tile_mode != match_tile_mode)
        continue;

      other_tile_monitor_number =
        meta_window_config_get_tile_monitor_number (other_window->config);

      if (other_tile_monitor_number != tile_monitor_number)
        continue;

      if (meta_window_get_workspace (other_window) == meta_window_get_workspace (window))
        {
          match = other_window;
          break;
        }
    }

  if (match)
    {
      MetaWindow *above, *bottommost, *topmost;
      MtkRectangle above_rect, bottommost_rect, topmost_rect;
      MetaWindowDrag *window_drag;

      if (meta_window_stack_position_compare (match, window) > 0)
        {
          topmost = match;
          bottommost = window;
        }
      else
        {
          topmost = window;
          bottommost = match;
        }

      meta_window_get_frame_rect (bottommost, &bottommost_rect);
      meta_window_get_frame_rect (topmost, &topmost_rect);

      window_drag =
        meta_compositor_get_current_window_drag (window->display->compositor);

      /*
       * If we are looking for a tile match while actually being tiled,
       * rather than a match for a potential tile mode, then discard
       * windows with too much gap or overlap
       */
      if (meta_window_config_get_tile_mode (window->config) == current_mode &&
          !(window_drag &&
            meta_grab_op_is_resizing (meta_window_drag_get_grab_op (window_drag)) &&
            meta_window_drag_get_window (window_drag) == window &&
            meta_window_config_get_tile_match (window->config)))
        {
          int threshold = meta_prefs_get_drag_threshold ();
          if (ABS (topmost_rect.x - bottommost_rect.x - bottommost_rect.width) > threshold &&
              ABS (bottommost_rect.x - topmost_rect.x - topmost_rect.width) > threshold)
            return NULL;
        }

      /*
       * If there's a window stacked in between which is partially visible
       * behind the topmost tile we don't consider the tiles to match.
       */
      for (above = meta_stack_get_above (stack, bottommost, FALSE);
           above && above != topmost;
           above = meta_stack_get_above (stack, above, FALSE))
        {
          if (above->minimized ||
              above->monitor != window->monitor ||
              meta_window_get_workspace (above) != meta_window_get_workspace (window))
            continue;

          meta_window_get_frame_rect (above, &above_rect);

          if (mtk_rectangle_overlap (&above_rect, &bottommost_rect) &&
              mtk_rectangle_overlap (&above_rect, &topmost_rect))
            return NULL;
        }
    }

  return match;
}

void
meta_window_set_title (MetaWindow *window,
                       const char *title)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  if (gr8_window_identity_metadata_set_title (&priv->identity_metadata, title))
    {
      meta_window_update_desc (window);

      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_TITLE]);
    }
}

void
meta_window_set_wm_class (MetaWindow *window,
                          const char *wm_class,
                          const char *wm_instance)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  if (gr8_window_identity_metadata_set_wm_class (&priv->identity_metadata, wm_class, wm_instance))
    g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_WM_CLASS]);
}

void
meta_window_replace_gtk_identity (MetaWindow                 *window,
                                  MetaWindowGtkIdentityField field,
                                  const char                 *value)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_gtk_identity_replace (&priv->gtk_identity, field, value);
}

static void
notify_gtk_identity (MetaWindow                 *window,
                      MetaWindowGtkIdentityField field)
{
  static const guint property[] = {
    [META_WINDOW_GTK_APPLICATION_ID] = PROP_GTK_APPLICATION_ID,
    [META_WINDOW_GTK_UNIQUE_BUS_NAME] = PROP_GTK_UNIQUE_BUS_NAME,
    [META_WINDOW_GTK_APP_MENU_PATH] = PROP_GTK_APP_MENU_OBJECT_PATH,
    [META_WINDOW_GTK_MENUBAR_PATH] = PROP_GTK_MENUBAR_OBJECT_PATH,
    [META_WINDOW_GTK_APPLICATION_OBJECT_PATH] = PROP_GTK_APPLICATION_OBJECT_PATH,
    [META_WINDOW_GTK_WINDOW_OBJECT_PATH] = PROP_GTK_WINDOW_OBJECT_PATH,
  };

  g_object_notify_by_pspec (G_OBJECT (window), obj_props[property[field]]);
}

void
meta_window_set_gtk_dbus_properties (MetaWindow *window,
                                     const char *application_id,
                                     const char *unique_bus_name,
                                     const char *appmenu_path,
                                     const char *menubar_path,
                                     const char *application_object_path,
                                     const char *window_object_path)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  const char *values[META_WINDOW_GTK_N_FIELDS] = {
    [META_WINDOW_GTK_APPLICATION_ID] = application_id,
    [META_WINDOW_GTK_UNIQUE_BUS_NAME] = unique_bus_name,
    [META_WINDOW_GTK_APP_MENU_PATH] = appmenu_path,
    [META_WINDOW_GTK_MENUBAR_PATH] = menubar_path,
    [META_WINDOW_GTK_APPLICATION_OBJECT_PATH] = application_object_path,
    [META_WINDOW_GTK_WINDOW_OBJECT_PATH] = window_object_path,
  };

  g_object_freeze_notify (G_OBJECT (window));
  gr8_window_gtk_identity_update (&priv->gtk_identity, values, window,
                                  notify_gtk_identity);
  g_object_thaw_notify (G_OBJECT (window));
}

static gboolean
check_transient_for_loop (MetaWindow *window,
                          MetaWindow *parent)
{
  if (!gr8_window_transient_would_loop (window, parent,
                                       get_window_transient_state))
    return FALSE;

  g_warning ("Setting %s transient for %s would create a loop.",
             window->desc, parent->desc);
  return TRUE;
}

gboolean
meta_window_has_transient_type (MetaWindow *window)
{
  return (window->type == META_WINDOW_DIALOG ||
          window->type == META_WINDOW_MODAL_DIALOG ||
          window->type == META_WINDOW_TOOLBAR ||
          window->type == META_WINDOW_MENU ||
          window->type == META_WINDOW_UTILITY);
}

void
meta_window_set_transient_for (MetaWindow *window,
                               MetaWindow *parent)
{
  g_autoptr (MetaWindow) held_window = g_object_ref (window);
  g_autoptr (MetaWindow) held_parent = parent ? g_object_ref (parent) : NULL;
  MetaWindowClass *klass = META_WINDOW_GET_CLASS (window);

  if (check_transient_for_loop (window, parent))
    return;

  if (window->appears_focused && meta_window_get_transient_for (window))
    meta_window_propagate_focus_appearance (window, FALSE);

  if (window->unmanaging)
    return;

  if (!klass->set_transient_for (window, parent) || window->unmanaging)
    return;

  if (window->attached && parent == NULL)
    {
      guint32 timestamp;

      timestamp =
        meta_display_get_current_time_roundtrip (window->display);
      meta_window_delete (window, timestamp);
      return;
    }

  if (check_transient_for_loop (window, parent))
    return;

  window_replace_transient_parent (window, held_parent);
  if (window->unmanaging || meta_window_get_transient_for (window) != held_parent)
    return;

  /* update stacking constraints */
  if (!window->override_redirect)
    meta_stack_update_transient (window->display->stack);

  if (!window->constructing && !window->override_redirect)
    meta_window_queue (window, META_QUEUE_MOVE_RESIZE | META_QUEUE_CALC_SHOWING);

  if (window->appears_focused && meta_window_get_transient_for (window))
    meta_window_propagate_focus_appearance (window, TRUE);

  parent = meta_window_get_transient_for (window);
  if (!window->unmanaging && parent && parent->on_all_workspaces)
    meta_window_stick (window);
}

void
meta_window_set_opacity (MetaWindow *window,
                         guint8      opacity)
{
  window->opacity = opacity;

  meta_compositor_window_opacity_changed (window->display->compositor, window);
}

static gboolean
window_has_pointer_wayland (MetaWindow *window)
{
  ClutterBackend *clutter_backend;
  ClutterStage *stage;
  ClutterActor *pointer_actor, *window_actor;
  ClutterContext *context;
  ClutterSprite *sprite;

  stage = CLUTTER_STAGE (meta_backend_get_stage (backend_from_window (window)));
  context = clutter_actor_get_context (CLUTTER_ACTOR (stage));
  clutter_backend = clutter_context_get_backend (context);
  sprite = clutter_backend_get_pointer_sprite (clutter_backend, stage);
  pointer_actor = clutter_focus_get_current_actor (CLUTTER_FOCUS (sprite));
  window_actor = CLUTTER_ACTOR (meta_window_get_compositor_private (window));

  return pointer_actor && clutter_actor_contains (window_actor, pointer_actor);
}

gboolean
meta_window_has_pointer (MetaWindow *window)
{
  if (meta_window_get_client_type (window) == META_WINDOW_CLIENT_TYPE_WAYLAND)
    return window_has_pointer_wayland (window);
#ifdef HAVE_XWAYLAND
  else
    return meta_window_x11_has_pointer (window);
#else
  g_assert_not_reached ();
#endif
}

gboolean
meta_window_focus_request_is_current (MetaWindow *window,
                                      guint64     previous_operation,
                                      gboolean    previous_focus_unmanaging)
{
  MetaDisplay *display = window->display;
  guint64 current = meta_display_get_focus_operation (display);
  gboolean committed_expected_target = FALSE;

  if (window->unmanaging)
    return FALSE;

  if (current == previous_operation + 1)
    {
      MetaWindow *target = meta_display_get_focus_window (display);

      if (target)
        committed_expected_target =
          target == window || target == get_modal_transient (window);
      else if (previous_focus_unmanaging)
        {
          MetaWindow *modal = get_modal_transient (window);
          MetaWindow *candidate = modal && !modal->unmanaging &&
                                  meta_window_transient_can_focus (modal) ? modal : window;

          /* X11 can clear a closing target before WM_TAKE_FOCUS. */
          committed_expected_target = meta_window_is_focus_async (candidate);
        }
    }

  return gr8_focus_request_owns_effects (previous_operation, current,
                                        committed_expected_target);
}

typedef enum
{
  GR8_CLICK_FOCUS_PROPAGATE,
  GR8_CLICK_FOCUS_REQUEST,
  GR8_CLICK_FOCUS_KEEP,
} Gr8ClickFocus;

typedef enum
{
  GR8_CLICK_NONE,
  GR8_CLICK_RAISE,
  GR8_CLICK_KEEP_ORDER,
  GR8_CLICK_RESIZE,
  GR8_CLICK_MENU,
  GR8_CLICK_MENU_AND_RAISE,
  GR8_CLICK_MOVE,
} Gr8ClickAction;

typedef struct
{
  guint button;
  int resize_button;
  int menu_button;
  guint event_modifiers;
  guint grab_modifiers;
  gboolean grab_allowed;
  gboolean raise_on_click;
} Gr8ClickBinding;

G_STATIC_ASSERT (CLUTTER_BUTTON_PRIMARY == 1);

__attribute__ ((visibility ("hidden")))
Gr8ClickFocus gr8_click_focus (gboolean supported_press,
                              gboolean override_redirect,
                              gboolean dock);

__attribute__ ((visibility ("hidden")))
Gr8ClickAction gr8_click_action (Gr8ClickBinding binding);

gboolean
meta_window_handle_ungrabbed_event (MetaWindow         *window,
                                    const ClutterEvent *event)
{
  MetaDisplay *display = window->display;
  MetaContext *context = meta_display_get_context (display);
  MetaBackend *backend = meta_context_get_backend (context);
  ClutterStage *stage = CLUTTER_STAGE (meta_backend_get_stage (backend));
  ClutterBackend *clutter_backend = meta_backend_get_clutter_backend (backend);
  ClutterSprite *sprite;
  ClutterInputDevice *source;
  ClutterEventType event_type;
  Gr8ClickFocus focus_action;
  Gr8ClickBinding binding;
  guint64 generation;
  Gr8ClickAction click_action;
  g_autoptr (MetaWindow) held_window = NULL;
  g_autoptr (GObject) held_display = NULL;
  uint32_t time_ms;
  gfloat x, y;
  guint button;

  if (window->unmanaging)
    return CLUTTER_EVENT_PROPAGATE;

  event_type = clutter_event_type (event);
  time_ms = clutter_event_get_time (event);

  focus_action = gr8_click_focus (event_type == CLUTTER_BUTTON_PRESS ||
                                  event_type == CLUTTER_TOUCH_BEGIN,
                                  window->override_redirect,
                                  window->type == META_WINDOW_DOCK);
  if (focus_action == GR8_CLICK_FOCUS_PROPAGATE)
    return CLUTTER_EVENT_PROPAGATE;

  held_window = g_object_ref (window);
  held_display = g_object_ref (G_OBJECT (display));
  if (event_type == CLUTTER_TOUCH_BEGIN)
    button = CLUTTER_BUTTON_PRIMARY;
  else
    button = clutter_event_get_button (event);

  generation = meta_display_get_focus_operation (display);
  if (focus_action == GR8_CLICK_FOCUS_REQUEST)
    {
      MetaWindow *previous = meta_display_get_focus_window (display);
      gboolean previous_focus_unmanaging = previous && previous->unmanaging;
      guint64 after_focus;

      meta_topic (META_DEBUG_FOCUS,
                  "Focusing %s due to button %u press (display.c)",
                  window->desc, button);
      meta_window_focus (window, time_ms);
      if (window->unmanaging || display->closing)
        return CLUTTER_EVENT_PROPAGATE;

      after_focus = meta_display_get_focus_operation (display);
      meta_window_check_alive (window, time_ms);

      /* Wayland may immediately commit focus to the target or its modal.
       * Asynchronous X11 focus can leave the generation unchanged.
       */
      if (after_focus != meta_display_get_focus_operation (display) ||
          !meta_window_focus_request_is_current (window, generation,
                                                 previous_focus_unmanaging))
        return CLUTTER_EVENT_PROPAGATE;

      generation = after_focus;
    }

  /* We have three passive button grabs:
   * - on any button, without modifiers => focuses and maybe raises the window
   * - on resize button, with modifiers => start an interactive resizing
   *   (normally <Super>middle)
   * - on move button, with modifiers => start an interactive move
   *   (normally <Super>left)
   * - on menu button, with modifiers => show the window menu
   *   (normally <Super>right)
   *
   * We may get here because we actually have a button
   * grab on the window, or because we're a wayland
   * compositor and thus we see all the events, so we
   * need to check if the event is interesting.
   * We want an event that is not modified for a window.
   *
   * We may have other events on the window, for example
   * a click on a frame button, but that's not for us to
   * care about. Just let the event through.
   */

  source = clutter_event_get_source_device (event);
  binding = (Gr8ClickBinding) {
    .button = button,
    .resize_button = meta_prefs_get_mouse_button_resize (),
    .menu_button = meta_prefs_get_mouse_button_menu (),
    .event_modifiers = clutter_event_get_state (event),
    .grab_modifiers = meta_display_get_compositor_modifiers (display),
    .grab_allowed = !meta_display_get_focus_window (display) ||
                    !meta_window_shortcuts_inhibited (meta_display_get_focus_window (display), source),
    .raise_on_click = meta_prefs_get_raise_on_click (),
  };
  click_action = gr8_click_action (binding);

  clutter_event_get_coords (event, &x, &y);

  sprite = clutter_backend_get_sprite (clutter_backend, stage, event);

  switch (click_action)
    {
    case GR8_CLICK_NONE:
      break;
    case GR8_CLICK_RAISE:
      meta_window_raise (window);
      break;
    case GR8_CLICK_KEEP_ORDER:
      meta_topic (META_DEBUG_FOCUS,
                  "Not raising window on click due to don't-raise-on-click option");
      break;
    case GR8_CLICK_RESIZE:
      if (window->has_resize_func)
        {
          gboolean north, south;
          gboolean west, east;
          MtkRectangle frame_rect;
          MetaGrabOp op = META_GRAB_OP_WINDOW_BASE;

          meta_window_get_frame_rect (window, &frame_rect);

          west = x < (frame_rect.x + 1 * frame_rect.width / 3);
          east = x > (frame_rect.x + 2 * frame_rect.width / 3);
          north = y < (frame_rect.y + 1 * frame_rect.height / 3);
          south = y > (frame_rect.y + 2 * frame_rect.height / 3);

          if (west)
            op |= META_GRAB_OP_WINDOW_DIR_WEST;
          if (east)
            op |= META_GRAB_OP_WINDOW_DIR_EAST;
          if (north)
            op |= META_GRAB_OP_WINDOW_DIR_NORTH;
          if (south)
            op |= META_GRAB_OP_WINDOW_DIR_SOUTH;

          if (op != META_GRAB_OP_WINDOW_BASE)
            {
              op |= META_GRAB_OP_WINDOW_FLAG_UNCONSTRAINED;
              if (meta_window_begin_grab_op (window,
                                             op,
                                             sprite,
                                             time_ms,
                                             NULL))
                return CLUTTER_EVENT_STOP;
            }
        }
      break;
    case GR8_CLICK_MENU_AND_RAISE:
      meta_window_raise (window);
      if (window->unmanaging || display->closing ||
          generation != meta_display_get_focus_operation (display))
        return CLUTTER_EVENT_STOP;
      G_GNUC_FALLTHROUGH;
    case GR8_CLICK_MENU:
      meta_window_show_menu (window,
                             META_WINDOW_MENU_WM,
                             (int) x, (int) y);

      return CLUTTER_EVENT_STOP;
    case GR8_CLICK_MOVE:
      if (window->has_move_func)
        {
          if (meta_window_begin_grab_op (window,
                                         META_GRAB_OP_MOVING |
                                         META_GRAB_OP_WINDOW_FLAG_UNCONSTRAINED,
                                         sprite,
                                         time_ms,
                                         NULL))
            return CLUTTER_EVENT_STOP;
        }
      break;
    }

  return CLUTTER_EVENT_PROPAGATE;
}

gboolean
meta_window_can_maximize (MetaWindow *window)
{
  return window->has_maximize_func;
}

gboolean
meta_window_can_minimize (MetaWindow *window)
{
  return window->has_minimize_func;
}

gboolean
meta_window_can_close (MetaWindow *window)
{
  return window->has_close_func;
}

gboolean
meta_window_is_always_on_all_workspaces (MetaWindow *window)
{
  return window->always_sticky;
}

gboolean
meta_window_is_above (MetaWindow *window)
{
  return window->wm_state_above;
}

gboolean
meta_window_allows_move (MetaWindow *window)
{
  return window->has_move_func && !meta_window_is_fullscreen (window);
}

gboolean
meta_window_allows_resize (MetaWindow *window)
{
  gboolean allows_resize_except_hints, allows_resize;

  allows_resize_except_hints = window->has_resize_func &&
                               !meta_window_is_maximized (window) &&
                               !meta_window_is_fullscreen (window);
  MetaSizeHints hints = meta_window_get_normal_hints (window);

  allows_resize = allows_resize_except_hints &&
                  (hints.min_width < hints.max_width ||
                   hints.min_height < hints.max_height);

  return allows_resize;
}

void
meta_window_set_urgent (MetaWindow *window,
                        gboolean    urgent)
{
  if (window->urgent == urgent)
    return;

  window->urgent = urgent;
  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_URGENT]);

  if (urgent)
    g_signal_emit_by_name (window->display, "window-marked-urgent", window);
}

void
meta_window_grab_op_began (MetaWindow *window,
                           MetaGrabOp  op)
{
  META_WINDOW_GET_CLASS (window)->grab_op_began (window, op);
}

void
meta_window_grab_op_ended (MetaWindow *window,
                           MetaGrabOp  op)
{
  META_WINDOW_GET_CLASS (window)->grab_op_ended (window, op);
}

void
meta_window_emit_size_changed (MetaWindow *window)
{
  g_signal_emit (window, window_signals[SIZE_CHANGED], 0);
}

MetaPlacementRule *
meta_window_get_placement_rule (MetaWindow *window)
{
  return window->placement.rule;
}

void
meta_window_emit_configure (MetaWindow       *window,
                            MetaWindowConfig *window_config)
{
  g_signal_emit (window, window_signals[CONFIGURE], 0, window_config);
}

void
meta_window_force_restore_shortcuts (MetaWindow         *window,
                                     ClutterInputDevice *source)
{
  META_WINDOW_GET_CLASS (window)->force_restore_shortcuts (window, source);
}

gboolean
meta_window_shortcuts_inhibited (MetaWindow         *window,
                                 ClutterInputDevice *source)
{
  return META_WINDOW_GET_CLASS (window)->shortcuts_inhibited (window, source);
}

gboolean
meta_window_is_focusable (MetaWindow *window)
{
  g_return_val_if_fail (!window->unmanaging, FALSE);

  return META_WINDOW_GET_CLASS (window)->is_focusable (window);
}

gboolean
meta_window_can_ping (MetaWindow *window)
{
  g_return_val_if_fail (!window->unmanaging, FALSE);

  return META_WINDOW_GET_CLASS (window)->can_ping (window);
}

gboolean
meta_window_is_stackable (MetaWindow *window)
{
  return META_WINDOW_GET_CLASS (window)->is_stackable (window);
}

gboolean
meta_window_is_focus_async (MetaWindow *window)
{
  return META_WINDOW_GET_CLASS (window)->is_focus_async (window);
}

MetaStackLayer
meta_window_calculate_layer (MetaWindow *window)
{
  return META_WINDOW_GET_CLASS (window)->calculate_layer (window);
}

MetaWaylandSurface *
meta_window_get_wayland_surface (MetaWindow *window)
{
  MetaWindowClass *klass = META_WINDOW_GET_CLASS (window);
  g_return_val_if_fail (klass->get_wayland_surface != NULL, NULL);

  return klass->get_wayland_surface (window);
}

/**
 * meta_window_get_id:
 * @window: a #MetaWindow
 *
 * Returns the window id associated with window.
 *
 * Returns: The window id
 */
uint64_t
meta_window_get_id (MetaWindow *window)
{
  return window->id;
}

/**
 * meta_window_get_client_type:
 * @window: a #MetaWindow
 *
 * Returns the #MetaWindowClientType of the window.
 *
 * Returns: The root ancestor window
 */
MetaWindowClientType
meta_window_get_client_type (MetaWindow *window)
{
  return window->client_type;
}

static MetaCloseDialog *
close_dialog_create (MetaWindow *window)
{
  if (window->unmanaging || window->display->closing)
    return NULL;

  return meta_compositor_create_close_dialog (window->display->compositor,
                                              window);
}

static gboolean
close_dialog_can_focus (MetaWindow *window)
{
  return !window->unmanaging && window->display && !window->display->closing &&
         !meta_compositor_get_current_window_drag (window->display->compositor) &&
         window == meta_display_get_focus_window (window->display);
}

static guint
close_dialog_retry_interval (MetaWindow *window)
{
  if (window->is_alive || window->unmanaging)
    return 0;

  return meta_prefs_get_check_alive_timeout ();
}

void
meta_window_show_close_dialog (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  if (!window->unmanaging && !window->display->closing)
    gr8_window_close_dialog_show (&priv->close_dialog);
}

gboolean
meta_window_is_close_dialog_visible (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  g_autoptr (MetaCloseDialog) dialog =
    gr8_window_close_dialog_ref (&priv->close_dialog);

  return dialog && meta_close_dialog_is_visible (dialog);
}

void
meta_window_set_alive (MetaWindow *window,
                       gboolean    is_alive)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  g_autoptr (MetaWindow) held_window = NULL;

  if (window->is_alive == is_alive)
    return;

  held_window = g_object_ref (window);
  window->is_alive = is_alive;
  g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_IS_ALIVE]);

  if (is_alive && window->is_alive && !window->unmanaging)
    gr8_window_close_dialog_dismiss (&priv->close_dialog);
}

gboolean
meta_window_get_alive (MetaWindow *window)
{
  return window->is_alive;
}

gboolean
meta_window_calculate_bounds (MetaWindow *window,
                              int        *bounds_width,
                              int        *bounds_height)
{
  MetaLogicalMonitor *main_monitor;

  main_monitor = get_work_area_monitor (window);
  if (main_monitor)
    {
      MtkRectangle work_area;

      meta_window_get_work_area_for_logical_monitor (window,
                                                     main_monitor,
                                                     &work_area);

      *bounds_width = work_area.width;
      *bounds_height = work_area.height;
      return TRUE;
    }
  else
    {
      return FALSE;
    }
}

int
meta_get_window_suspend_timeout_s (void)
{
  return SUSPEND_HIDDEN_TIMEOUT_S;
}

MtkRectangle
meta_window_get_requested_geometry (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_requested_geometry_read (&priv->requested_geometry);
}

void
meta_window_set_requested_geometry (MetaWindow   *window,
                                     MtkRectangle  rect)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_requested_geometry_store (&priv->requested_geometry, rect);
}

MetaSizeHints
meta_window_get_normal_hints (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_size_hints_read (&priv->size_hints);
}

#ifdef WITH_VERBOSE_MODE
static void
log_normal_hint (const char                   *description,
                 const Gr8SizeHintsDiagnostic *diagnostic)
{
  const char *dimension = diagnostic->axis ? "height" : "width";
  const char *bound = diagnostic->maximum ? "max" : "min";
  const int *values = diagnostic->values;

  switch (diagnostic->topic)
    {
    case GR8_SIZE_HINT_BASE:
      meta_topic (META_DEBUG_GEOMETRY, "Window %s sets base size %d x %d",
                  description, values[0], values[1]);
      break;
    case GR8_SIZE_HINT_MIN:
      meta_topic (META_DEBUG_GEOMETRY, "Window %s sets min size %d x %d",
                  description, values[0], values[1]);
      break;
    case GR8_SIZE_HINT_MAX:
      meta_topic (META_DEBUG_GEOMETRY, "Window %s sets max size %d x %d",
                  description, values[0], values[1]);
      break;
    case GR8_SIZE_HINT_INCREMENT:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Window %s sets resize width inc: %d height inc: %d",
                  description, values[0], values[1]);
      break;
    case GR8_SIZE_HINT_ASPECT:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Window %s sets min_aspect: %d/%d max_aspect: %d/%d",
                  description, values[0], values[1], values[2], values[3]);
      break;
    case GR8_SIZE_HINT_GRAVITY:
      meta_topic (META_DEBUG_GEOMETRY, "Window %s sets gravity %d",
                  description, values[0]);
      break;
    case GR8_SIZE_HINT_DEFAULT_GRAVITY:
      meta_topic (META_DEBUG_GEOMETRY, "Window %s doesn't set gravity, using NW",
                  description);
      break;
    case GR8_SIZE_HINT_INVALID_LIMIT:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Window %s sets %s %s to 0, which makes no sense",
                  description, bound, dimension);
      break;
    case GR8_SIZE_HINT_INVALID_INCREMENT:
      meta_topic (META_DEBUG_GEOMETRY, "Corrected 0 %s_inc to 1", dimension);
      break;
    case GR8_SIZE_HINT_ALIGN_LIMIT:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Window %s has %s_inc (%d) that does not evenly divide "
                  "%s_%s - base_%s (%d - %d); thus effective %s_%s is really %d",
                  description, dimension, values[0], bound, dimension, dimension,
                  values[1], values[2], bound, dimension, values[3]);
      break;
    case GR8_SIZE_HINT_INVERTED_LIMITS:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Window %s sets max %s %d less than min %s %d, disabling resize",
                  description, dimension, values[0], dimension, values[1]);
      break;
    case GR8_SIZE_HINT_INVERTED_ASPECT:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Window %s sets min aspect ratio larger than max aspect "
                  "ratio; disabling aspect ratio constraints.",
                  description);
      break;
    case GR8_SIZE_HINT_IMPOSSIBLE_MIN_ASPECT:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Window %s sets min aspect ratio larger than largest "
                  "aspect ratio possible given min/max size constraints; "
                  "disabling min aspect ratio constraint.",
                  description);
      break;
    case GR8_SIZE_HINT_IMPOSSIBLE_MAX_ASPECT:
      meta_topic (META_DEBUG_GEOMETRY,
                  "Window %s sets max aspect ratio smaller than smallest "
                  "aspect ratio possible given min/max size constraints; "
                  "disabling max aspect ratio constraint.",
                  description);
      break;
    }
}
#endif

void
meta_window_set_normal_hints (MetaWindow          *window,
                              const MetaSizeHints *hints)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
#ifdef WITH_VERBOSE_MODE
  gboolean log = meta_is_topic_enabled (META_DEBUG_GEOMETRY);
  g_autofree char *description = log ? g_strdup (window->desc) : NULL;

  gr8_window_size_hints_normalize (&priv->size_hints, hints, description,
                                   log ? log_normal_hint : NULL);
#else
  gr8_window_size_hints_normalize (&priv->size_hints, hints, NULL, NULL);
#endif
}

void
meta_window_rescale_size_hints (MetaWindow *window,
                                float       factor)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_size_hints_rescale (&priv->size_hints, factor);
}

void
meta_window_update_wayland_size_hint (MetaWindow     *window,
                                      gboolean        maximum,
                                      int             width,
                                      int             height,
                                      float           scale,
                                      MetaFrameBorder border)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  gr8_window_size_hints_set_wayland (&priv->size_hints, maximum,
                                    width, height, scale, border);
}

/**
 * meta_window_stage_to_protocol_rect:
 * @window: A #MetaWindow
 * @stage_rect: x #MtkRectangle in stage coordinate space
 * @protocol_rect: (out): x #MtkRectangle in protocol coordinate space
 *
 * Transform the coordinates from stage coordinates to protocol coordinates
 */
void
meta_window_stage_to_protocol_rect (MetaWindow         *window,
                                    const MtkRectangle *stage_rect,
                                    MtkRectangle       *protocol_rect)
{
  MetaWindowClass *klass = META_WINDOW_GET_CLASS (window);

  klass->stage_to_protocol (window,
                            stage_rect->x, stage_rect->y,
                            &protocol_rect->x, &protocol_rect->y,
                            MTK_ROUNDING_STRATEGY_SHRINK);
  klass->stage_to_protocol_size (window,
                                 stage_rect->width, stage_rect->height,
                                 &protocol_rect->width, &protocol_rect->height);
}

/**
 * meta_window_stage_to_protocol_point:
 * @window: A #MetaWindow
 * @stage_x: x cordinate in stage coordinate space
 * @stage_y: y cordinate in stage coordinate space
 * @protocol_x: (out): x cordinate in protocol coordinate space
 * @protocol_y: (out): y cordinate in protocol coordinate space
 *
 * Transform the coordinates from stage coordinates to protocol coordinates
 */
void
meta_window_stage_to_protocol_point (MetaWindow *window,
                                     int         stage_x,
                                     int         stage_y,
                                     int        *protocol_x,
                                     int        *protocol_y)
{
  MetaWindowClass *klass = META_WINDOW_GET_CLASS (window);

  klass->stage_to_protocol (window,
                            stage_x, stage_y,
                            protocol_x, protocol_y,
                            MTK_ROUNDING_STRATEGY_SHRINK);
}

/**
 * meta_window_stage_to_protocol_size:
 * @window: A #MetaWindow
 * @stage_w: width in stage coordinate space
 * @stage_h: height in stage coordinate space
 * @protocol_w: (out): width in protocol coordinate space
 * @protocol_h: (out): height in protocol coordinate space
 *
 * Transform the size from stage coordinates to protocol coordinates
 */
void
meta_window_stage_to_protocol_size (MetaWindow *window,
                                    int         stage_w,
                                    int         stage_h,
                                    int        *protocol_w,
                                    int        *protocol_h)
{
  MetaWindowClass *klass = META_WINDOW_GET_CLASS (window);

  klass->stage_to_protocol_size (window,
                                 stage_w, stage_h,
                                 protocol_w, protocol_h);
}

/**
 * meta_window_protocol_to_stage_rect:
 * @window: A #MetaWindow
 * @protocol_rect: rectangle in protocol coordinate space
 * @stage_rect: (out): rect in stage coordinate space
 *
 * Transform the coordinates from protocol coordinates to coordinates expected
 * by the stage and internal window management logic.
 */
void
meta_window_protocol_to_stage_rect (MetaWindow         *window,
                                    const MtkRectangle *protocol_rect,
                                    MtkRectangle       *stage_rect)
{
  MetaWindowClass *klass = META_WINDOW_GET_CLASS (window);

  klass->protocol_to_stage (window,
                            protocol_rect->x, protocol_rect->y,
                            &stage_rect->x, &stage_rect->y,
                            MTK_ROUNDING_STRATEGY_SHRINK);
  klass->protocol_to_stage_size (window,
                                 protocol_rect->width, protocol_rect->height,
                                 &stage_rect->width, &stage_rect->height);
}

/**
 * meta_window_protocol_to_stage_point:
 * @window: A #MetaWindow
 * @protocol_x: x cordinate in protocol coordinate space
 * @protocol_y: y cordinate in protocol coordinate space
 * @stage_x: (out): x cordinate in stage coordinate space
 * @stage_y: (out): y cordinate in stage coordinate space
 *
 * Transform the coordinates from protocol coordinates to coordinates expected
 * by the stage and internal window management logic.
 */
void
meta_window_protocol_to_stage_point (MetaWindow          *window,
                                     int                  protocol_x,
                                     int                  protocol_y,
                                     int                 *stage_x,
                                     int                 *stage_y,
                                     MtkRoundingStrategy  rounding_strategy)
{
  MetaWindowClass *klass = META_WINDOW_GET_CLASS (window);

  klass->protocol_to_stage (window,
                            protocol_x, protocol_y,
                            stage_x, stage_y,
                            rounding_strategy);
}

/**
 * meta_window_protocol_to_stage_size:
 * @window: A #MetaWindow
 * @protocol_w: width in protocol coordinate space
 * @protocol_h: height in protocol coordinate space
 * @stage_w: (out): width in stage coordinate space
 * @stage_h: (out): height in stage coordinate space
 *
 * Transform the size from protocol coordinates to coordinates expected
 * by the stage and internal window management logic.
 */
void
meta_window_protocol_to_stage_size (MetaWindow *window,
                                    int         protocol_w,
                                    int         protocol_h,
                                    int        *stage_w,
                                    int        *stage_h)
{
  MetaWindowClass *klass = META_WINDOW_GET_CLASS (window);

  klass->protocol_to_stage_size (window,
                                 protocol_w, protocol_h,
                                 stage_w, stage_h);
}

/**
 * meta_window_get_client_content_rect:
 * @window: A #MetaWindow
 * @rect: (out): pointer to an allocated #MtkRectangle
 *
 * Gets the client rectangle that ATSPI window coordinates
 * are relative to.
 */
void
meta_window_get_client_content_rect (MetaWindow   *window,
                                     MtkRectangle *rect)
{
  meta_window_get_frame_rect (window, rect);

#ifdef HAVE_XWAYLAND
  if (window->client_type == META_WINDOW_CLIENT_TYPE_X11 &&
      meta_window_x11_is_ssd (window))
    meta_window_frame_rect_to_client_rect (window, rect, rect);
#endif
}

void
meta_window_apply_config (MetaWindow           *window,
                          MetaWindowConfig     *config,
                          MetaWindowApplyFlags  flags)
{
  if (meta_window_config_get_is_fullscreen (config))
    {
      meta_window_make_fullscreen (window);
    }
  else if (meta_window_config_get_tile_mode (config) != META_TILE_NONE)
    {
      MetaTileMode tile_mode = meta_window_config_get_tile_mode (config);

      meta_window_tile (window, tile_mode);
    }
  else if (meta_window_config_is_any_maximized (config))
    {
      MetaMaximizeFlags maximize_flags = 0;

      if (meta_window_config_is_maximized_horizontally (config))
        maximize_flags |= META_MAXIMIZE_HORIZONTAL;
      if (meta_window_config_is_maximized_vertically (config))
        maximize_flags |= META_MAXIMIZE_VERTICAL;

      meta_window_set_maximize_flags (window, maximize_flags);
    }
  else if (meta_window_config_has_position (config))
    {
      MtkRectangle rect = meta_window_config_get_rect (config);

      if (meta_window_config_is_floating (config))
        window->placed = TRUE;

      meta_window_move_resize (window,
                               (META_MOVE_RESIZE_MOVE_ACTION |
                                META_MOVE_RESIZE_RESIZE_ACTION |
                                META_MOVE_RESIZE_CONSTRAIN),
                               rect);
    }
  else if (flags & META_WINDOW_APPLY_FLAG_ALWAYS_MOVE_RESIZE)
    {
      MtkRectangle rect = meta_window_config_get_rect (config);

      meta_window_move_resize (window,
                               (META_MOVE_RESIZE_RESIZE_ACTION |
                                META_MOVE_RESIZE_CONSTRAIN),
                               rect);
    }
}

void
meta_window_make_fullscreen (MetaWindow *window)
{
  g_autoptr (MetaWindowConfig) config = NULL;

  config = meta_window_config_new_from (window->config);
  meta_window_config_set_is_fullscreen (config, TRUE);

  meta_window_process_config (window, config);
}

void
meta_window_unmake_fullscreen (MetaWindow *window)
{
  g_autoptr (MetaWindowConfig) config = NULL;

  config = meta_window_config_new_from (window->config);
  meta_window_config_set_is_fullscreen (config, FALSE);

  meta_window_process_config (window, config);
}

static gboolean
tile_config_changed (MetaWindow       *window,
                     MetaWindowConfig *config)
{
  double tile_hfraction;

  if (meta_window_config_get_tile_mode (config) !=
      meta_window_config_get_tile_mode (window->config))
    return TRUE;

  if (meta_window_config_get_tile_hfraction (config) !=
      meta_window_config_get_tile_hfraction (window->config))
    return TRUE;

  meta_window_get_tile_fraction (window, config, &tile_hfraction);
  if (tile_hfraction != meta_window_config_get_tile_hfraction (window->config))
    return TRUE;

  return FALSE;
}

static void
meta_window_queue_config (Gr8ConfigDispatch *dispatch,
                          Gr8ConfigPhase     phase,
                          gboolean          keep_current)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (dispatch->window);

  gr8_queue_window_config (&priv->config_slot, dispatch->config,
                           phase, dispatch->serial, keep_current);
}

MetaWindowConfig *
meta_window_take_pending_config (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_take_window_config (&priv->config_slot).config;
}

static gboolean
gr8_config_is_superseded (Gr8ConfigDispatch *dispatch)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (dispatch->window);

  return dispatch->serial != gr8_window_config_generation (&priv->config_slot);
}

static gboolean
gr8_config_should_defer (MetaWindow *window)
{
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend_from_window (window));

  return meta_monitor_manager_is_headless (monitor_manager) ||
         !meta_window_is_ready (window);
}

typedef struct
{
  guint current;
  guint requested;
  gboolean blocked;
  gboolean defer;
} Gr8MaximizeTransition;

enum
{
  GR8_REMOVE_MAXIMIZE_AXES = 0,
  GR8_ADD_MAXIMIZE_AXES = 1,
  GR8_DEFER_MAXIMIZE = 2,
  GR8_ANIMATE_MAXIMIZE = 3,
  GR8_RESIZE_MAXIMIZE = 4,
  GR8_NOTIFY_UNMAXIMIZE = 5,
};

__attribute__ ((visibility ("hidden")))
void gr8_apply_maximize_transition (gpointer               context,
                                     Gr8MaximizeTransition (*read) (gpointer context),
                                     void                  (*apply) (gpointer context, guint action));

static Gr8MaximizeTransition
gr8_maximize_read (gpointer context)
{
  Gr8ConfigDispatch *dispatch = context;
  MetaWindow *window = dispatch->window;

  if (window->unmanaging || gr8_config_is_superseded (dispatch))
    return (Gr8MaximizeTransition) { .blocked = TRUE };

  return (Gr8MaximizeTransition) {
    .current = meta_window_config_get_maximize_flags (window->config),
    .requested = meta_window_config_get_maximize_flags (dispatch->config),
    .defer = gr8_config_should_defer (window),
  };
}

static void
gr8_maximize_apply (gpointer context,
                    guint    action)
{
  Gr8ConfigDispatch *dispatch = context;

  switch (action)
    {
    case GR8_REMOVE_MAXIMIZE_AXES:
      unmaximize_window (dispatch);
      return;
    case GR8_ADD_MAXIMIZE_AXES:
      prepare_maximize_window (dispatch->window, dispatch->config);
      return;
    case GR8_DEFER_MAXIMIZE:
      meta_window_queue_config (dispatch, GR8_CONFIG_CONTINUE_MAXIMIZE, FALSE);
      return;
    case GR8_ANIMATE_MAXIMIZE:
      animate_maximize_window (dispatch->window);
      return;
    case GR8_RESIZE_MAXIMIZE:
      meta_window_move_resize (dispatch->window,
                               (META_MOVE_RESIZE_MOVE_ACTION |
                                META_MOVE_RESIZE_RESIZE_ACTION |
                                META_MOVE_RESIZE_STATE_CHANGED |
                                META_MOVE_RESIZE_CONSTRAIN |
                                META_MOVE_RESIZE_RECT_INVALID),
                               meta_window_get_unconstrained_rect (dispatch->window));
      return;
    case GR8_NOTIFY_UNMAXIMIZE:
      notify_maximize_axes (dispatch->window);
      return;
    }

  g_assert_not_reached ();
}

static void
apply_maximize_config (Gr8ConfigDispatch *dispatch)
{
  gr8_apply_maximize_transition (dispatch, gr8_maximize_read, gr8_maximize_apply);
}

enum
{
  GR8_MODE_CURRENT = 1 << 0,
  GR8_MODE_HAS_OUTPUT = 1 << 1,
};

typedef struct
{
  const Gr8ConfigSlot *slot;
  guint64 generation;
  const Gr8Config *current;
  const Gr8Config *requested;
} Gr8ConfigView;

enum
{
  GR8_MODE_CLEAR_TILE = 0,
  GR8_MODE_APPLY_MAXIMIZE = 1,
  GR8_MODE_PREPARE_TILE = 2,
  GR8_MODE_ANIMATE_TILE = 3,
  GR8_MODE_RESIZE_TILE = 4,
  GR8_MODE_ANIMATE_FULLSCREEN = 5,
  GR8_MODE_SET_FULLSCREEN = 6,
  GR8_MODE_RAISE_FULLSCREEN = 7,
  GR8_MODE_PUBLISH_FULLSCREEN = 8,
  GR8_MODE_RESIZE_FULLSCREEN = 9,
  GR8_MODE_RESTORE_FULLSCREEN = 10,
  GR8_MODE_NOTIFY_UNFULLSCREEN = 11,
  GR8_MODE_DEFER_FULLSCREEN = 12,
};

__attribute__ ((visibility ("hidden")))
void gr8_apply_window_mode_transition (gpointer             context,
                                       gboolean             fullscreen,
                                       const Gr8ConfigView *view,
                                       guint              (*read_backend) (gpointer context),
                                       gboolean           (*apply) (gpointer context, guint effect));

static guint
gr8_mode_read_backend (gpointer context)
{
  Gr8ConfigDispatch *dispatch = context;
  MetaWindow *window = dispatch->window;

  if (window->unmanaging)
    return 0;

  return GR8_MODE_CURRENT |
         (gr8_config_should_defer (window) ? 0 : GR8_MODE_HAS_OUTPUT);
}

static gboolean
gr8_mode_apply (gpointer context,
                 guint    effect)
{
  Gr8ConfigDispatch *dispatch = context;
  MetaWindow *window = dispatch->window;
  MetaMoveResizeFlags flags = (META_MOVE_RESIZE_MOVE_ACTION |
                               META_MOVE_RESIZE_RESIZE_ACTION |
                               META_MOVE_RESIZE_STATE_CHANGED |
                               META_MOVE_RESIZE_CONSTRAIN);

  switch (effect)
    {
    case GR8_MODE_CLEAR_TILE:
      untile_window (window);
      break;
    case GR8_MODE_APPLY_MAXIMIZE:
      apply_maximize_config (dispatch);
      break;
    case GR8_MODE_PREPARE_TILE:
      return prepare_tile_window (window, dispatch->config);
    case GR8_MODE_ANIMATE_TILE:
      animate_tile_window (window);
      break;
    case GR8_MODE_RESIZE_FULLSCREEN:
      flags |= META_MOVE_RESIZE_RECT_INVALID;
      G_GNUC_FALLTHROUGH;
    case GR8_MODE_RESIZE_TILE:
      meta_window_move_resize (window, flags,
                               meta_window_get_unconstrained_rect (window));
      break;
    case GR8_MODE_ANIMATE_FULLSCREEN:
      animate_fullscreen_window (window);
      break;
    case GR8_MODE_SET_FULLSCREEN:
      set_fullscreen_state (window);
      break;
    case GR8_MODE_RAISE_FULLSCREEN:
      raise_fullscreen_window (window);
      break;
    case GR8_MODE_PUBLISH_FULLSCREEN:
      publish_fullscreen_window (dispatch);
      break;
    case GR8_MODE_RESTORE_FULLSCREEN:
      unfullscreen_window (dispatch);
      break;
    case GR8_MODE_NOTIFY_UNFULLSCREEN:
      meta_display_queue_check_fullscreen (window->display);
      g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_FULLSCREEN]);
      break;
    case GR8_MODE_DEFER_FULLSCREEN:
      meta_window_queue_config (dispatch, GR8_CONFIG_CONTINUE_FULLSCREEN, FALSE);
      break;
    default:
      g_assert_not_reached ();
    }

  return TRUE;
}

static void
apply_mode_config (Gr8ConfigDispatch *dispatch,
                   gboolean           fullscreen)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (dispatch->window);
  Gr8ConfigView view = {
    .slot = &priv->config_slot,
    .generation = dispatch->serial,
    .current = meta_window_config_peek_state (dispatch->window->config),
    .requested = meta_window_config_peek_state (dispatch->config),
  };

  /* The dispatch holds both GObjects. The current config is installed
   * once by the native window subclass and remains until finalize. */
  gr8_apply_window_mode_transition (dispatch, fullscreen, &view,
                                    gr8_mode_read_backend, gr8_mode_apply);
}

static void
apply_tile_config (Gr8ConfigDispatch *dispatch)
{
  apply_mode_config (dispatch, FALSE);
}

static void
apply_fullscreen_config (Gr8ConfigDispatch *dispatch)
{
  g_return_if_fail (!dispatch->window->override_redirect);

  apply_mode_config (dispatch, TRUE);
}

/* Shared with window-dispatch.rs. The callbacks observe and apply the live
 * GObject state on the compositor thread. */
typedef enum
{
  GR8_CONFIG_UNMANAGING = 0,
  GR8_CONFIG_DEFER = 1,
  GR8_CONFIG_TILE_CHANGED = 2,
  GR8_CONFIG_MAXIMIZE_CHANGED = 3,
  GR8_CONFIG_FULLSCREEN_CHANGED = 4,
  GR8_CONFIG_FLOATING_GEOMETRY = 5,
  GR8_CONFIG_HAS_POSITION = 6,
} Gr8ConfigQuery;

typedef enum
{
  GR8_CONFIG_QUEUE = 0,
  GR8_CONFIG_TILE = 1,
  GR8_CONFIG_MAXIMIZE = 2,
  GR8_CONFIG_FULLSCREEN = 3,
  GR8_CONFIG_MOVE_RESIZE = 4,
  GR8_CONFIG_RESIZE = 5,
  GR8_CONFIG_QUEUE_FULLSCREEN_IF_EMPTY = 6,
} Gr8ConfigAction;

__attribute__ ((visibility ("hidden")))
void gr8_process_window_config (gpointer             context,
                                guint                phase,
                                const Gr8ConfigSlot *slot,
                                guint64              generation,
                                gboolean           (*probe) (gpointer context, guint query),
                                void               (*apply) (gpointer context, guint action));

static gboolean
gr8_config_probe (gpointer context,
                  guint    query)
{
  Gr8ConfigDispatch *dispatch = context;
  MetaWindow *window = dispatch->window;
  MetaWindowConfig *config = dispatch->config;

  switch ((Gr8ConfigQuery) query)
    {
    case GR8_CONFIG_UNMANAGING:
      return window->unmanaging;
    case GR8_CONFIG_DEFER:
      return gr8_config_should_defer (window);
    case GR8_CONFIG_TILE_CHANGED:
      return tile_config_changed (window, config);
    case GR8_CONFIG_MAXIMIZE_CHANGED:
      return meta_window_config_get_maximize_flags (config) !=
             meta_window_config_get_maximize_flags (window->config);
    case GR8_CONFIG_FULLSCREEN_CHANGED:
      return meta_window_config_get_is_fullscreen (config) !=
             meta_window_config_get_is_fullscreen (window->config);
    case GR8_CONFIG_FLOATING_GEOMETRY:
      return meta_window_config_is_floating (config) && !window->override_redirect;
    case GR8_CONFIG_HAS_POSITION:
      return meta_window_config_has_position (config);
    }

  g_assert_not_reached ();
}

static void
gr8_config_apply (gpointer context,
                  guint    action)
{
  Gr8ConfigDispatch *dispatch = context;
  MetaWindow *window = dispatch->window;
  MetaWindowConfig *config = dispatch->config;
  MetaMoveResizeFlags flags = (META_MOVE_RESIZE_RESIZE_ACTION |
                               META_MOVE_RESIZE_CONSTRAIN);

  switch ((Gr8ConfigAction) action)
    {
    case GR8_CONFIG_QUEUE_FULLSCREEN_IF_EMPTY:
      /* A nested request may have already filled the pending slot. */
      meta_window_queue_config (dispatch, GR8_CONFIG_CONTINUE_FULLSCREEN, TRUE);
      return;
    case GR8_CONFIG_QUEUE:
      meta_window_queue_config (dispatch, dispatch->phase, FALSE);
      return;
    case GR8_CONFIG_TILE:
      apply_tile_config (dispatch);
      return;
    case GR8_CONFIG_MAXIMIZE:
      apply_maximize_config (dispatch);
      return;
    case GR8_CONFIG_FULLSCREEN:
      apply_fullscreen_config (dispatch);
      return;
    case GR8_CONFIG_MOVE_RESIZE:
      window->placed = TRUE;
      flags |= META_MOVE_RESIZE_MOVE_ACTION;
      G_GNUC_FALLTHROUGH;
    case GR8_CONFIG_RESIZE:
      meta_window_move_resize (window, flags, meta_window_config_get_rect (config));
      return;
    }

  g_assert_not_reached ();
}

static void
meta_window_dispatch_config (MetaWindow       *window,
                             MetaWindowConfig *config,
                             Gr8ConfigPhase    phase)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  guint64 serial = gr8_next_window_config_generation (&priv->config_slot);
  g_autoptr (MetaWindow) held_window = g_object_ref (window);
  g_autoptr (MetaWindowConfig) held_config = g_object_ref (config);
  Gr8ConfigDispatch dispatch = { held_window, held_config, phase, serial };

  gr8_process_window_config (&dispatch, phase, &priv->config_slot, serial,
                             gr8_config_probe, gr8_config_apply);
}

void
meta_window_process_config (MetaWindow       *window,
                            MetaWindowConfig *config)
{
  meta_window_dispatch_config (window, config, GR8_CONFIG_REQUEST);
}

MetaGravity
meta_window_get_gravity (MetaWindow *window)
{
  MetaGravity gravity;

  gravity = META_WINDOW_GET_CLASS (window)->get_gravity (window);

  if (gravity == META_GRAVITY_NONE)
    gravity = META_GRAVITY_NORTH_WEST;

  return gravity;
}

void
meta_window_set_tag (MetaWindow *window,
                     const char *tag)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  if (gr8_window_annotations_set (&priv->annotations, GR8_ANNOTATION_TAG, tag))
    g_object_notify_by_pspec (G_OBJECT (window), obj_props[PROP_TAG]);
}

/**
 * meta_window_get_tag:
 * @window: A #MetaWindow
 *
 * Get a tag associated to the window.
 * Under wayland the tag can be set using the toplevel tag protocol,
 * and under x11 it falls back to using `NET_WM_WINDOW_TAG` atom.
 *
 * Returns: (nullable): An associated toplevel tag
 */
const char *
meta_window_get_tag (MetaWindow *window)
{
  g_return_val_if_fail (META_IS_WINDOW (window), NULL);

  return window_annotation (window, GR8_ANNOTATION_TAG);
}

/**
 * meta_window_hide_from_window_list
 * @window: A #MetaWindow
 *
 * Hides this window from any window list, like taskbars, pagers...
 */
void
meta_window_hide_from_window_list (MetaWindow *window)
{
  g_return_if_fail (META_IS_WINDOW (window));

  if (window->skip_from_window_list)
    return;

  window->skip_from_window_list = TRUE;
  meta_window_recalc_features (window);
}

/**
 * meta_window_show_in_window_list
 * @window: A #MetaWindow
 *
 * Shows again this window in window lists, like taskbars, pagers...
 */
void
meta_window_show_in_window_list (MetaWindow *window)
{
  g_return_if_fail (META_IS_WINDOW (window));

  if (!window->skip_from_window_list)
    return;

  window->skip_from_window_list = FALSE;
  meta_window_recalc_features (window);
}

/**
 * meta_window_inhibit_mapped
 * @window: A #MetaWindow
 *
 * Inhibits the mapped state of the window.
 */
void
meta_window_inhibit_mapped (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  if (gr8_window_mapped_inhibition_acquire (&priv->mapped_inhibition))
    meta_window_queue (window, META_QUEUE_CALC_SHOWING);
}

/**
 * meta_window_uninhibit_mapped
 * @window: A #MetaWindow
 *
 * Uninhibits the mapped state of the window.
 */
void
meta_window_uninhibit_mapped (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);
  int release = gr8_window_mapped_inhibition_release (&priv->mapped_inhibition);

  g_return_if_fail (release != GR8_MAPPED_RELEASE_INVALID);

  if (release == GR8_MAPPED_RELEASE_QUEUE)
    meta_window_queue (window, META_QUEUE_CALC_SHOWING);
}

/**
 * meta_window_is_mapped_inhibited
 * @window: A #MetaWindow
 *
 * Returns whether the mapped state of the window is inhibited.
 */
gboolean
meta_window_is_mapped_inhibited (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return gr8_window_mapped_inhibition_blocked (&priv->mapped_inhibition);
}

/**
 * meta_window_add_external_constraint:
 * @window: a #MetaWindow
 * @constraint: a #MetaExternalConstraint
 *
 * Adds an external constraint to the window.
 *
 * The constraint object is referenced by the window, so the caller should
 * release its own reference when no longer needed.
 */
void
meta_window_add_external_constraint (MetaWindow             *window,
                                     MetaExternalConstraint *constraint)
{
  g_autoptr (MetaWindow) held_window = NULL;
  MetaWindowPrivate *priv;

  g_return_if_fail (META_IS_WINDOW (window));
  g_return_if_fail (META_IS_EXTERNAL_CONSTRAINT (constraint));

  held_window = g_object_ref (window);
  priv = meta_window_get_instance_private (held_window);
  if (!gr8_external_constraints_add (&priv->external_constraints, constraint))
    g_warning ("Not adding external window constraint, already present");
}

/**
 * meta_window_remove_external_constraint:
 * @window: a #MetaWindow
 * @constraint: a #MetaExternalConstraint
 *
 * Removes a previously added external constraint from the window.
 */
void
meta_window_remove_external_constraint (MetaWindow             *window,
                                        MetaExternalConstraint *constraint)
{
  g_autoptr (MetaWindow) held_window = NULL;
  MetaWindowPrivate *priv;

  g_return_if_fail (META_IS_WINDOW (window));
  g_return_if_fail (META_IS_EXTERNAL_CONSTRAINT (constraint));

  held_window = g_object_ref (window);
  priv = meta_window_get_instance_private (held_window);
  gr8_external_constraints_remove (&priv->external_constraints, constraint);
}

typedef struct
{
  MetaWindow *window;
  MtkRectangle *rectangle;
  MetaGravity gravity;
  MetaExternalConstraintFlags flags;
} Gr8ExternalConstraintContext;

static gpointer
external_constraint_workspace (gconstpointer data)
{
  const Gr8ExternalConstraintContext *context = data;
  MetaWorkspaceManager *manager = context->window->display->workspace_manager;

  return meta_workspace_manager_get_active_workspace (manager);
}

static gboolean
constrain_external_window (gconstpointer           data,
                            MetaExternalConstraint *constraint)
{
  const Gr8ExternalConstraintContext *context = data;
  MetaExternalConstraintInfo info = {
    .new_rect = context->rectangle,
    .flags = context->flags,
    .resize_gravity = context->gravity,
  };

  return meta_external_constraint_constrain (constraint, context->window, &info);
}

gboolean
meta_window_apply_external_constraints (MetaWindow                  *window,
                                        MetaGravity                  resize_gravity,
                                        MtkRectangle                *constrained_rect,
                                        MetaExternalConstraintFlags  constraint_flags,
                                        gboolean                   (*is_current) (gconstpointer),
                                        gconstpointer                operation)
{
  g_autoptr (MetaWindow) held_window = NULL;
  MetaWindowPrivate *priv;
  Gr8ExternalConstraintContext context = {
    .window = window,
    .rectangle = constrained_rect,
    .gravity = resize_gravity,
    .flags = constraint_flags,
  };

  g_return_val_if_fail (META_IS_WINDOW (window), TRUE);

  held_window = g_object_ref (window);
  priv = meta_window_get_instance_private (held_window);
  return gr8_external_constraints_apply (&priv->external_constraints,
                                         &context, operation, is_current,
                                         external_constraint_workspace,
                                         constrain_external_window);
}

static void
notify_a11y_annotation (MetaWindow   *window,
                        Gr8Annotation field)
{
  g_object_notify_by_pspec (
    G_OBJECT (window),
    obj_props[field == GR8_ANNOTATION_A11Y_BUS_NAME ?
              PROP_A11Y_DBUS_NAME : PROP_A11Y_OBJECT_PATH]);
}

void
meta_window_set_a11y_properties (MetaWindow *window,
                                 const char *a11y_dbus_name,
                                 const char *toplevel_object_path)
{
  g_autoptr (MetaWindow) held_window = g_object_ref (window);
  MetaWindowPrivate *priv = meta_window_get_instance_private (held_window);

  gr8_window_annotations_set_a11y (&priv->annotations, held_window,
                                  a11y_dbus_name, toplevel_object_path,
                                  notify_a11y_annotation);
}

gboolean
meta_window_get_a11y_properties (MetaWindow  *window,
                                 const char **a11y_dbus_name,
                                 const char **toplevel_object_path)
{
  const char *bus_name = window_annotation (window, GR8_ANNOTATION_A11Y_BUS_NAME);
  const char *object_path = window_annotation (window, GR8_ANNOTATION_A11Y_OBJECT_PATH);

  if (a11y_dbus_name)
    *a11y_dbus_name = bus_name;
  if (toplevel_object_path)
    *toplevel_object_path = object_path;

  return bus_name && object_path;
}

/**
 * meta_window_get_min_size:
 * @window: a #MetaWindow
 * @width: (out) (optional): location to store the minimum width
 * @height: (out) (optional): location to store the minimum height
 *
 * Gets the minimum size allowed for this window, if set by the client
 * application, or to 0 if not.
 *
 * Returns %TRUE if the minimum size is known.
 */
gboolean
meta_window_get_min_size (MetaWindow *window,
                          int        *width,
                          int        *height)
{
  g_return_val_if_fail (META_IS_WINDOW (window), FALSE);

  MetaSizeHints hints = meta_window_get_normal_hints (window);

  if (hints.flags & META_SIZE_HINTS_PROGRAM_MIN_SIZE)
    {
      if (width)
        *width = hints.min_width;
      if (height)
        *height = hints.min_height;

      return TRUE;
    }
  else
    {
      if (width)
        *width = 0;
      if (height)
        *height = 0;

      return FALSE;
    }
}

/**
 * meta_window_get_max_size:
 * @window: a #MetaWindow
 * @width: (out) (optional): location to store the maximum width
 * @height: (out) (optional): location to store the maximum height
 *
 * Gets the maximum size allowed for this window, if set by the client
 * application, or to 0 if not.
 *
 * Returns %TRUE if the maximum size is known.
 */
gboolean
meta_window_get_max_size (MetaWindow *window,
                          int        *width,
                          int        *height)
{
  g_return_val_if_fail (META_IS_WINDOW (window), FALSE);

  MetaSizeHints hints = meta_window_get_normal_hints (window);

  if (hints.flags & META_SIZE_HINTS_PROGRAM_MAX_SIZE)
    {
      if (width)
        *width = hints.max_width;
      if (height)
        *height = hints.max_height;

      return TRUE;
    }
  else
    {
      if (width)
        *width = 0;
      if (height)
        *height = 0;

      return FALSE;
    }
}

void
meta_window_set_target_monitor (MetaWindow         *window,
                                MetaLogicalMonitor *logical_monitor)
{
  g_return_if_fail (logical_monitor);
  g_set_object (&window->target_monitor, logical_monitor);
}

void
meta_window_set_target_monitor_from_number (MetaWindow *window,
                                            int         number)
{
  MetaBackend *backend = backend_from_window (window);
  MetaMonitorManager *monitor_manager =
    meta_backend_get_monitor_manager (backend);
  MetaLogicalMonitor *logical_monitor;

  logical_monitor =
    meta_monitor_manager_get_logical_monitor_from_number (monitor_manager,
                                                          number);
  meta_window_set_target_monitor (window, logical_monitor);
}

void
meta_window_notify_ready (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  priv->is_ready = TRUE;
}

gboolean
meta_window_is_ready (MetaWindow *window)
{
  MetaWindowPrivate *priv = meta_window_get_instance_private (window);

  return priv->is_ready;
}
