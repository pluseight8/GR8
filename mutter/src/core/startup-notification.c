/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/*
 * Copyright (C) 2001, 2002 Havoc Pennington
 * Copyright (C) 2002, 2003 Red Hat Inc.
 * Some ICCCM manager selection code derived from fvwm2,
 * Copyright (C) 2001 Dominik Vogt, Matthias Clasen, and fvwm2 team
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

#include "config.h"

#include <glib-object.h>

#include "core/display-private.h"
#include "core/startup-notification-private.h"
#include "core/util-private.h"
#include "mtk/mtk.h"

enum
{
  PROP_0,
  PROP_DISPLAY,
  N_PROPS
};

enum
{
  PROP_SEQ_0,
  PROP_SEQ_DISPLAY,
  PROP_SEQ_ID,
  PROP_SEQ_TIMESTAMP,
  PROP_SEQ_ICON_NAME,
  PROP_SEQ_APPLICATION_ID,
  PROP_SEQ_WMCLASS,
  PROP_SEQ_WORKSPACE,
  PROP_SEQ_NAME,
  N_SEQ_PROPS
};

enum
{
  SEQ_COMPLETE,
  SEQ_TIMEOUT,
  N_SEQ_SIGNALS
};

enum
{
  CHANGED,
  N_SIGNALS
};

static guint sn_signals[N_SIGNALS];
static GParamSpec *sn_props[N_PROPS];
static guint seq_signals[N_SEQ_SIGNALS];
static GParamSpec *seq_props[N_SEQ_PROPS];

typedef struct _Gr8StartupSequences Gr8StartupSequences;

typedef struct
{
  const char * (*id) (MetaStartupSequence *sequence);
  const char * (*application_id) (MetaStartupSequence *sequence);
  gboolean (*completed) (MetaStartupSequence *sequence);
  uint64_t (*timestamp) (MetaStartupSequence *sequence);
  void (*connect) (MetaStartupNotification *sn, MetaStartupSequence *sequence);
  void (*disconnect) (MetaStartupNotification *sn, MetaStartupSequence *sequence);
  void (*changed) (MetaStartupNotification *sn, MetaStartupSequence *sequence);
  void (*checked) (MetaStartupSequence *sequence, gint64 elapsed, gint64 limit);
  void (*expired) (MetaStartupSequence *sequence);
  void (*timeout) (MetaStartupSequence *sequence);
  void (*complete) (MetaStartupSequence *sequence);
  guint (*start_timer) (MetaStartupNotification *sn);
  gboolean (*stop_timer) (guint source);
} Gr8StartupSequenceServices;

G_GNUC_INTERNAL Gr8StartupSequences * gr8_startup_sequences_new (MetaStartupNotification           *sn,
                                                               const Gr8StartupSequenceServices *services);
G_GNUC_INTERNAL void gr8_startup_sequences_free (Gr8StartupSequences *sequences);
G_GNUC_INTERNAL void gr8_startup_sequences_add (Gr8StartupSequences *sequences,
                                               MetaStartupSequence *sequence);
G_GNUC_INTERNAL void gr8_startup_sequences_remove (Gr8StartupSequences *sequences,
                                                  MetaStartupSequence *sequence);
G_GNUC_INTERNAL GSList * gr8_startup_sequences_list (Gr8StartupSequences *sequences);
G_GNUC_INTERNAL MetaStartupSequence * gr8_startup_sequences_lookup (Gr8StartupSequences *sequences,
                                                                   const char          *id);
G_GNUC_INTERNAL gboolean gr8_startup_sequences_has_pending (Gr8StartupSequences *sequences);
G_GNUC_INTERNAL gboolean gr8_startup_sequences_tick (Gr8StartupSequences *sequences,
                                                    gint64               now_ms);

struct _MetaStartupNotification
{
  GObject parent_instance;
  MetaDisplay *display;


  Gr8StartupSequences *startup_sequences;
};

typedef struct
{
  guint64 storage[7];
} Gr8StartupSequenceState;

enum
{
  GR8_STARTUP_SEQUENCE_ID,
  GR8_STARTUP_SEQUENCE_WMCLASS,
  GR8_STARTUP_SEQUENCE_NAME,
  GR8_STARTUP_SEQUENCE_APPLICATION_ID,
  GR8_STARTUP_SEQUENCE_ICON_NAME,
};

G_GNUC_INTERNAL void gr8_startup_sequence_state_init (Gr8StartupSequenceState *state);
G_GNUC_INTERNAL void gr8_startup_sequence_state_finalize (Gr8StartupSequenceState *state);
G_GNUC_INTERNAL const char * gr8_startup_sequence_state_get_text (const Gr8StartupSequenceState *state,
                                                                  guint                          field);
G_GNUC_INTERNAL void gr8_startup_sequence_state_set_text (const Gr8StartupSequenceState *state,
                                                          guint                          field,
                                                          const char                    *text);
G_GNUC_INTERNAL uint64_t gr8_startup_sequence_state_get_timestamp (const Gr8StartupSequenceState *state);
G_GNUC_INTERNAL void gr8_startup_sequence_state_set_timestamp (const Gr8StartupSequenceState *state,
                                                               uint64_t                       timestamp);
G_GNUC_INTERNAL int gr8_startup_sequence_state_get_workspace (const Gr8StartupSequenceState *state);
G_GNUC_INTERNAL void gr8_startup_sequence_state_set_workspace (const Gr8StartupSequenceState *state,
                                                               int                            workspace);
G_GNUC_INTERNAL gboolean gr8_startup_sequence_state_get_completed (const Gr8StartupSequenceState *state);
G_GNUC_INTERNAL gboolean gr8_startup_sequence_state_mark_completed (const Gr8StartupSequenceState *state);

typedef struct
{
  MetaDisplay *display;
  Gr8StartupSequenceState state;
} MetaStartupSequencePrivate;

G_DEFINE_TYPE (MetaStartupNotification,
               meta_startup_notification,
               G_TYPE_OBJECT)
G_DEFINE_TYPE_WITH_PRIVATE (MetaStartupSequence,
                            meta_startup_sequence,
                            G_TYPE_OBJECT)


gboolean
meta_startup_notification_has_pending_sequences (MetaStartupNotification *sn)
{
  return gr8_startup_sequences_has_pending (sn->startup_sequences);
}

static void
meta_startup_sequence_init (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv = meta_startup_sequence_get_instance_private (seq);

  gr8_startup_sequence_state_init (&priv->state);
}

static void
meta_startup_sequence_finalize (GObject *object)
{
  MetaStartupSequence *seq;
  MetaStartupSequencePrivate *priv;

  seq = META_STARTUP_SEQUENCE (object);
  priv = meta_startup_sequence_get_instance_private (seq);
  gr8_startup_sequence_state_finalize (&priv->state);

  G_OBJECT_CLASS (meta_startup_sequence_parent_class)->finalize (object);
}

static void
meta_startup_sequence_set_property (GObject      *object,
                                    guint         prop_id,
                                    const GValue *value,
                                    GParamSpec   *pspec)
{
  MetaStartupSequence *seq;
  MetaStartupSequencePrivate *priv;

  seq = META_STARTUP_SEQUENCE (object);
  priv = meta_startup_sequence_get_instance_private (seq);

  switch (prop_id)
    {
    case PROP_SEQ_DISPLAY:
      priv->display = g_value_get_object (value);
      break;
    case PROP_SEQ_ID:
      gr8_startup_sequence_state_set_text (&priv->state, GR8_STARTUP_SEQUENCE_ID,
                                           g_value_get_string (value));
      break;
    case PROP_SEQ_TIMESTAMP:
      gr8_startup_sequence_state_set_timestamp (&priv->state, g_value_get_uint64 (value));
      break;
    case PROP_SEQ_ICON_NAME:
      gr8_startup_sequence_state_set_text (&priv->state, GR8_STARTUP_SEQUENCE_ICON_NAME,
                                           g_value_get_string (value));
      break;
    case PROP_SEQ_APPLICATION_ID:
      gr8_startup_sequence_state_set_text (&priv->state, GR8_STARTUP_SEQUENCE_APPLICATION_ID,
                                           g_value_get_string (value));
      break;
    case PROP_SEQ_WMCLASS:
      gr8_startup_sequence_state_set_text (&priv->state, GR8_STARTUP_SEQUENCE_WMCLASS,
                                           g_value_get_string (value));
      break;
    case PROP_SEQ_WORKSPACE:
      gr8_startup_sequence_state_set_workspace (&priv->state, g_value_get_int (value));
      break;
    case PROP_SEQ_NAME:
      gr8_startup_sequence_state_set_text (&priv->state, GR8_STARTUP_SEQUENCE_NAME,
                                           g_value_get_string (value));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_startup_sequence_get_property (GObject    *object,
                                    guint       prop_id,
                                    GValue     *value,
                                    GParamSpec *pspec)
{
  MetaStartupSequence *seq;
  MetaStartupSequencePrivate *priv;

  seq = META_STARTUP_SEQUENCE (object);
  priv = meta_startup_sequence_get_instance_private (seq);

  switch (prop_id)
    {
    case PROP_SEQ_DISPLAY:
      g_value_set_object (value, priv->display);
      break;
    case PROP_SEQ_ID:
      g_value_set_string (value, gr8_startup_sequence_state_get_text (&priv->state,
                                                                      GR8_STARTUP_SEQUENCE_ID));
      break;
    case PROP_SEQ_TIMESTAMP:
      g_value_set_uint64 (value, gr8_startup_sequence_state_get_timestamp (&priv->state));
      break;
    case PROP_SEQ_ICON_NAME:
      g_value_set_string (value, gr8_startup_sequence_state_get_text (&priv->state,
                                                                      GR8_STARTUP_SEQUENCE_ICON_NAME));
      break;
    case PROP_SEQ_APPLICATION_ID:
      g_value_set_string (value, gr8_startup_sequence_state_get_text (&priv->state,
                                                                      GR8_STARTUP_SEQUENCE_APPLICATION_ID));
      break;
    case PROP_SEQ_WMCLASS:
      g_value_set_string (value, gr8_startup_sequence_state_get_text (&priv->state,
                                                                      GR8_STARTUP_SEQUENCE_WMCLASS));
      break;
    case PROP_SEQ_WORKSPACE:
      g_value_set_int (value, gr8_startup_sequence_state_get_workspace (&priv->state));
      break;
    case PROP_SEQ_NAME:
      g_value_set_string (value, gr8_startup_sequence_state_get_text (&priv->state,
                                                                      GR8_STARTUP_SEQUENCE_NAME));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_startup_sequence_class_init (MetaStartupSequenceClass *klass)
{
  GObjectClass *object_class;

  object_class = G_OBJECT_CLASS (klass);
  object_class->finalize = meta_startup_sequence_finalize;
  object_class->set_property = meta_startup_sequence_set_property;
  object_class->get_property = meta_startup_sequence_get_property;

  seq_signals[SEQ_COMPLETE] =
    g_signal_new ("complete",
                  META_TYPE_STARTUP_SEQUENCE,
                  G_SIGNAL_RUN_LAST,
                  G_STRUCT_OFFSET (MetaStartupSequenceClass, complete),
                  NULL, NULL, NULL,
                  G_TYPE_NONE, 0);
  seq_signals[SEQ_TIMEOUT] =
    g_signal_new ("timeout",
                  META_TYPE_STARTUP_SEQUENCE,
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 0);

  seq_props[PROP_SEQ_DISPLAY] =
    g_param_spec_object ("display", NULL, NULL,
                         META_TYPE_DISPLAY,
                         G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_NAME);
  seq_props[PROP_SEQ_ID] =
    g_param_spec_string ("id", NULL, NULL,
                         NULL,
                         G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_NAME);
  seq_props[PROP_SEQ_TIMESTAMP] =
    g_param_spec_uint64 ("timestamp", NULL, NULL,
                         0, G_MAXUINT64, 0,
                         G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_NAME);
  seq_props[PROP_SEQ_ICON_NAME] =
    g_param_spec_string ("icon-name", NULL, NULL,
                         NULL,
                         G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_NAME);
  seq_props[PROP_SEQ_APPLICATION_ID] =
    g_param_spec_string ("application-id", NULL, NULL,
                         NULL,
                         G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_NAME);
  seq_props[PROP_SEQ_WMCLASS] =
    g_param_spec_string ("wmclass", NULL, NULL,
                         NULL,
                         G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_NAME);
  seq_props[PROP_SEQ_WORKSPACE] =
    g_param_spec_int ("workspace", NULL, NULL,
                      G_MININT, G_MAXINT, -1,
                      G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_NAME);
  seq_props[PROP_SEQ_NAME] =
    g_param_spec_string ("name", NULL, NULL,
                         NULL,
                         G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_NAME);

  g_object_class_install_properties (object_class, N_SEQ_PROPS, seq_props);
}

const char *
meta_startup_sequence_get_id (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_val_if_fail (META_IS_STARTUP_SEQUENCE (seq), NULL);

  priv = meta_startup_sequence_get_instance_private (seq);
  return gr8_startup_sequence_state_get_text (&priv->state, GR8_STARTUP_SEQUENCE_ID);
}

uint64_t
meta_startup_sequence_get_timestamp (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_val_if_fail (META_IS_STARTUP_SEQUENCE (seq), 0);

  priv = meta_startup_sequence_get_instance_private (seq);
  return gr8_startup_sequence_state_get_timestamp (&priv->state);
}

void
meta_startup_sequence_complete (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_if_fail (META_IS_STARTUP_SEQUENCE (seq));

  priv = meta_startup_sequence_get_instance_private (seq);
  if (gr8_startup_sequence_state_mark_completed (&priv->state))
    g_signal_emit (seq, seq_signals[SEQ_COMPLETE], 0);
}

gboolean
meta_startup_sequence_get_completed (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_val_if_fail (META_IS_STARTUP_SEQUENCE (seq), FALSE);

  priv = meta_startup_sequence_get_instance_private (seq);
  return gr8_startup_sequence_state_get_completed (&priv->state);
}

const char *
meta_startup_sequence_get_name (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_val_if_fail (META_IS_STARTUP_SEQUENCE (seq), NULL);

  priv = meta_startup_sequence_get_instance_private (seq);
  return gr8_startup_sequence_state_get_text (&priv->state, GR8_STARTUP_SEQUENCE_NAME);
}

int
meta_startup_sequence_get_workspace (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_val_if_fail (META_IS_STARTUP_SEQUENCE (seq), 0);

  priv = meta_startup_sequence_get_instance_private (seq);
  return gr8_startup_sequence_state_get_workspace (&priv->state);
}

/**
 * meta_startup_sequence_get_icon_name:
 * @seq: a #MetaStartupSequence
 *
 * Get the icon name of the startup sequence.
 *
 * Returns: (nullable): the icon name or %NULL.
 **/
const char *
meta_startup_sequence_get_icon_name (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_val_if_fail (META_IS_STARTUP_SEQUENCE (seq), NULL);

  priv = meta_startup_sequence_get_instance_private (seq);
  return gr8_startup_sequence_state_get_text (&priv->state, GR8_STARTUP_SEQUENCE_ICON_NAME);
}

/**
 * meta_startup_sequence_get_application_id:
 * @seq: a #MetaStartupSequence
 *
 * Get the application id of the startup sequence.
 *
 * Returns: (nullable): the application id or %NULL.
 **/
const char *
meta_startup_sequence_get_application_id (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_val_if_fail (META_IS_STARTUP_SEQUENCE (seq), NULL);

  priv = meta_startup_sequence_get_instance_private (seq);
  return gr8_startup_sequence_state_get_text (&priv->state, GR8_STARTUP_SEQUENCE_APPLICATION_ID);
}

/**
 * meta_startup_sequence_get_wmclass:
 * @seq: a #MetaStartupSequence
 *
 * Get the wmclass of the startup sequence.
 *
 * Returns: (nullable): the wmclass or %NULL.
 **/
const char *
meta_startup_sequence_get_wmclass (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_val_if_fail (META_IS_STARTUP_SEQUENCE (seq), NULL);

  priv = meta_startup_sequence_get_instance_private (seq);
  return gr8_startup_sequence_state_get_text (&priv->state, GR8_STARTUP_SEQUENCE_WMCLASS);
}

MetaDisplay *
meta_startup_sequence_get_display (MetaStartupSequence *seq)
{
  MetaStartupSequencePrivate *priv;

  g_return_val_if_fail (META_IS_STARTUP_SEQUENCE (seq), NULL);

  priv = meta_startup_sequence_get_instance_private (seq);
  return priv->display;
}

static void
on_sequence_completed (MetaStartupSequence     *seq,
                       MetaStartupNotification *sn)
{
  g_signal_emit (sn, sn_signals[CHANGED], 0, seq);
}

static void
connect_sequence (MetaStartupNotification *sn,
                  MetaStartupSequence     *sequence)
{
  g_signal_connect (sequence, "complete", G_CALLBACK (on_sequence_completed), sn);
}

static void
disconnect_sequence (MetaStartupNotification *sn,
                     MetaStartupSequence     *sequence)
{
  g_signal_handlers_disconnect_by_func (sequence, on_sequence_completed, sn);
}

static void
emit_sequence_changed (MetaStartupNotification *sn,
                       MetaStartupSequence     *sequence)
{
  g_signal_emit (sn, sn_signals[CHANGED], 0, sequence);
}

static void
log_sequence_age (MetaStartupSequence *sequence,
                  gint64               elapsed,
                  gint64               limit)
{
  meta_topic (META_DEBUG_STARTUP,
              "Sequence used %" G_GINT64_FORMAT " ms vs. %" G_GINT64_FORMAT " max: %s",
              elapsed, limit, meta_startup_sequence_get_id (sequence));
}

static void
log_sequence_timeout (MetaStartupSequence *sequence)
{
  meta_topic (META_DEBUG_STARTUP, "Timed out sequence %s",
              meta_startup_sequence_get_id (sequence));
}

static void
emit_sequence_timeout (MetaStartupSequence *sequence)
{
  g_signal_emit (sequence, seq_signals[SEQ_TIMEOUT], 0, sequence);
}

static gboolean
startup_sequence_timeout (void *data)
{
  MetaStartupNotification *sn = data;

  return gr8_startup_sequences_tick (sn->startup_sequences,
                                     g_get_monotonic_time () / 1000);
}

static guint
start_sequence_timer (MetaStartupNotification *sn)
{
  guint source = mtk_timeout_add_seconds (1, startup_sequence_timeout, sn);

  mtk_source_set_name_by_id (source, "[mutter] startup_sequence_timeout");
  return source;
}

static const Gr8StartupSequenceServices startup_sequence_services = {
  .id = meta_startup_sequence_get_id,
  .application_id = meta_startup_sequence_get_application_id,
  .completed = meta_startup_sequence_get_completed,
  .timestamp = meta_startup_sequence_get_timestamp,
  .connect = connect_sequence,
  .disconnect = disconnect_sequence,
  .changed = emit_sequence_changed,
  .checked = log_sequence_age,
  .expired = log_sequence_timeout,
  .timeout = emit_sequence_timeout,
  .complete = meta_startup_sequence_complete,
  .start_timer = start_sequence_timer,
  .stop_timer = mtk_source_remove,
};

void
meta_startup_notification_add_sequence (MetaStartupNotification *sn,
                                        MetaStartupSequence     *seq)
{
  gr8_startup_sequences_add (sn->startup_sequences, seq);
}

void
meta_startup_notification_remove_sequence (MetaStartupNotification *sn,
                                           MetaStartupSequence     *seq)
{
  gr8_startup_sequences_remove (sn->startup_sequences, seq);
}

MetaStartupSequence *
meta_startup_notification_lookup_sequence (MetaStartupNotification *sn,
                                           const gchar             *id)
{
  return gr8_startup_sequences_lookup (sn->startup_sequences, id);
}

static void
meta_startup_notification_init (MetaStartupNotification *sn)
{
  sn->startup_sequences = gr8_startup_sequences_new (sn, &startup_sequence_services);
}

static void
meta_startup_notification_finalize (GObject *object)
{
  MetaStartupNotification *sn = META_STARTUP_NOTIFICATION (object);

  g_clear_pointer (&sn->startup_sequences, gr8_startup_sequences_free);

  G_OBJECT_CLASS (meta_startup_notification_parent_class)->finalize (object);
}

static void
meta_startup_notification_set_property (GObject      *object,
                                        guint         prop_id,
                                        const GValue *value,
                                        GParamSpec   *pspec)
{
  MetaStartupNotification *sn = META_STARTUP_NOTIFICATION (object);

  switch (prop_id)
    {
    case PROP_DISPLAY:
      sn->display = g_value_get_object (value);
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_startup_notification_get_property (GObject    *object,
                                        guint       prop_id,
                                        GValue     *value,
                                        GParamSpec *pspec)
{
  MetaStartupNotification *sn = META_STARTUP_NOTIFICATION (object);

  switch (prop_id)
    {
    case PROP_DISPLAY:
      g_value_set_object (value, sn->display);
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_startup_notification_class_init (MetaStartupNotificationClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);

  object_class->finalize = meta_startup_notification_finalize;
  object_class->set_property = meta_startup_notification_set_property;
  object_class->get_property = meta_startup_notification_get_property;

  sn_props[PROP_DISPLAY] =
    g_param_spec_object ("display", NULL, NULL,
                         META_TYPE_DISPLAY,
                         G_PARAM_READWRITE | G_PARAM_CONSTRUCT_ONLY |
                         G_PARAM_STATIC_STRINGS);

  sn_signals[CHANGED] =
    g_signal_new ("changed",
                  META_TYPE_STARTUP_NOTIFICATION,
                  G_SIGNAL_RUN_LAST,
                  0, NULL, NULL, NULL,
                  G_TYPE_NONE, 1, META_TYPE_STARTUP_SEQUENCE);

  g_object_class_install_properties (object_class, N_PROPS, sn_props);
}

MetaStartupNotification *
meta_startup_notification_new (MetaDisplay *display)
{
  return g_object_new (META_TYPE_STARTUP_NOTIFICATION,
                       "display", display,
                       NULL);
}

/**
 * meta_startup_notification_get_sequences:
 * @sn: a #MetaStartupNotification
 *
 * Get the list of startup sequences arrived in the startup notification object.
 *
 * Returns: (element-type MetaStartupSequence) (transfer none): a #GSList of
 * #MetaStartupSequence in the #MetaStartupNotification.
 **/
GSList *
meta_startup_notification_get_sequences (MetaStartupNotification *sn)
{
  return gr8_startup_sequences_list (sn->startup_sequences);
}

/**
 * meta_startup_notification_create_launcher:
 * @sn: a #MetaStartupNotification
 *
 * Creates an app launch context.
 *
 * Returns: (transfer full): a launch context.
 **/
MetaLaunchContext *
meta_startup_notification_create_launcher (MetaStartupNotification *sn)
{
  return g_object_new (META_TYPE_LAUNCH_CONTEXT,
                       "display", sn->display,
                       NULL);
}
