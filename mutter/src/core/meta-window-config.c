/*
 * Copyright (C) 2024 Red Hat Inc.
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
 *
 */

#include "config.h"

#include "core/meta-window-config-private.h"

#include "core/window-private.h"

/* Rust owns the allocation and its lifetime through GObject finalize. */
typedef struct _Gr8Config Gr8Config;

G_STATIC_ASSERT (sizeof (GWeakRef) == sizeof (gpointer));
G_STATIC_ASSERT (G_ALIGNOF (GWeakRef) == G_ALIGNOF (gpointer));
G_STATIC_ASSERT (META_MAXIMIZE_HORIZONTAL == 1);
G_STATIC_ASSERT (META_MAXIMIZE_VERTICAL == 2);
G_STATIC_ASSERT (META_TILE_NONE == 0);

enum
{
  GR8_WINDOW_MODE_MAXIMIZED = 1,
  GR8_WINDOW_MODE_FLOATING = 2,
  GR8_WINDOW_MODE_TILED_SIDE_BY_SIDE = 4,
};

#pragma GCC visibility push(hidden)
Gr8Config * gr8_config_new (void);
void gr8_config_free (Gr8Config *config);
void gr8_config_copy (Gr8Config *config, const Gr8Config *source);
gboolean gr8_config_equivalent (const Gr8Config *a, const Gr8Config *b);
MetaWindow * gr8_config_ref_partner (const Gr8Config *config);
void gr8_config_set_partner (Gr8Config *config, MetaWindow *partner);
MtkRectangle gr8_config_rect (const Gr8Config *config);
void gr8_config_set_rect (Gr8Config *config, MtkRectangle rect, gboolean position);
void gr8_config_set_position (Gr8Config *config, int x, int y);
void gr8_config_set_size (Gr8Config *config, int width, int height);
const MtkRectangle * gr8_config_saved_rect (const Gr8Config *config);
void gr8_config_save_rect (Gr8Config *config, MtkRectangle rect);
gboolean gr8_config_initial (const Gr8Config *config);
void gr8_config_set_initial (Gr8Config *config);
gboolean gr8_config_positioned (const Gr8Config *config);
void gr8_config_set_positioned (Gr8Config *config);
gboolean gr8_config_fullscreen (const Gr8Config *config);
void gr8_config_set_fullscreen (Gr8Config *config, gboolean fullscreen);
guint gr8_config_axes (const Gr8Config *config);
void gr8_config_update_axes (Gr8Config *config, guint set, guint clear);
guint gr8_config_status (const Gr8Config *config);
guint gr8_config_tile (const Gr8Config *config);
void gr8_config_set_tile (Gr8Config *config, guint tile);
int gr8_config_monitor (const Gr8Config *config);
void gr8_config_set_monitor (Gr8Config *config, int monitor);
double gr8_config_fraction (const Gr8Config *config);
void gr8_config_set_fraction (Gr8Config *config, double fraction);
#pragma GCC visibility pop

/**
 * MetaWindowConfig:
 *
 * An object representing the configuration of a top-level window
 *
 */
struct _MetaWindowConfig
{
  GObject parent;

  Gr8Config *state;
};

G_DEFINE_FINAL_TYPE (MetaWindowConfig, meta_window_config, G_TYPE_OBJECT)

enum
{
  PROP_0,

  PROP_RECT,
  PROP_IS_FULLSCREEN,

  PROP_LAST,
};

static GParamSpec *obj_props[PROP_LAST];

static void
meta_window_config_get_property (GObject    *object,
                                 guint       prop_id,
                                 GValue     *value,
                                 GParamSpec *pspec)
{
  MetaWindowConfig *window_config = META_WINDOW_CONFIG (object);

  switch (prop_id)
    {
    case PROP_RECT:
      {
        MtkRectangle rect = gr8_config_rect (window_config->state);

        g_value_set_boxed (value, &rect);
      }
      break;
    case PROP_IS_FULLSCREEN:
      g_value_set_boolean (value, gr8_config_fullscreen (window_config->state));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_window_config_set_property (GObject      *object,
                                 guint         prop_id,
                                 const GValue *value,
                                 GParamSpec   *pspec)
{
  MetaWindowConfig *window_config = META_WINDOW_CONFIG (object);
  MtkRectangle *rect;

  switch (prop_id)
    {
    case PROP_RECT:
      rect = g_value_get_boxed (value);
      gr8_config_set_rect (window_config->state, *rect, FALSE);
      break;
    case PROP_IS_FULLSCREEN:
      gr8_config_set_fullscreen (window_config->state,
                                 g_value_get_boolean (value));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
    }
}

static void
meta_window_config_finalize (GObject *object)
{
  MetaWindowConfig *config = META_WINDOW_CONFIG (object);

  gr8_config_free (config->state);
  G_OBJECT_CLASS (meta_window_config_parent_class)->finalize (object);
}

static void
meta_window_config_class_init (MetaWindowConfigClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);

  object_class->finalize = meta_window_config_finalize;
  object_class->get_property = meta_window_config_get_property;
  object_class->set_property = meta_window_config_set_property;

  obj_props[PROP_RECT] =
    g_param_spec_boxed ("rect", NULL, NULL,
                        MTK_TYPE_RECTANGLE,
                        G_PARAM_READWRITE |
                        G_PARAM_STATIC_STRINGS);

  obj_props[PROP_IS_FULLSCREEN] =
    g_param_spec_boolean ("is-fullscreen", NULL, NULL,
                          FALSE,
                          G_PARAM_READWRITE |
                          G_PARAM_STATIC_STRINGS);

  g_object_class_install_properties (object_class, PROP_LAST, obj_props);
}

static void
meta_window_config_init (MetaWindowConfig *window_config)
{
  window_config->state = gr8_config_new ();
}

gboolean
meta_window_config_get_is_initial (MetaWindowConfig *window_config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (window_config), FALSE);

  return gr8_config_initial (window_config->state);
}

void
meta_window_config_set_rect (MetaWindowConfig *window_config,
                             MtkRectangle      rect)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (window_config));

  gr8_config_set_rect (window_config->state, rect, TRUE);
}

void
meta_window_config_update_rect (MetaWindowConfig *window_config,
                                MtkRectangle      rect)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (window_config));

  gr8_config_set_rect (window_config->state, rect, FALSE);
}

void
meta_window_config_set_has_position (MetaWindowConfig *window_config)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (window_config));

  gr8_config_set_positioned (window_config->state);
}

MtkRectangle
meta_window_config_get_rect (MetaWindowConfig *window_config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (window_config),
                        MTK_RECTANGLE_INIT (0,0,0,0));

  return gr8_config_rect (window_config->state);
}

void
meta_window_config_set_is_fullscreen (MetaWindowConfig *window_config,
                                      gboolean          is_fullscreen)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (window_config));

  gr8_config_set_fullscreen (window_config->state, is_fullscreen);
}

void
meta_window_config_get_position (MetaWindowConfig *window_config,
                                 int              *x,
                                 int              *y)
{
  MtkRectangle rect;

  g_return_if_fail (META_IS_WINDOW_CONFIG (window_config));

  rect = gr8_config_rect (window_config->state);
  if (x)
    *x = rect.x;
  if (y)
    *y = rect.y;
}

void
meta_window_config_set_position (MetaWindowConfig *window_config,
                                 int               x,
                                 int               y)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (window_config));

  gr8_config_set_position (window_config->state, x, y);
}

void
meta_window_config_get_size (MetaWindowConfig *window_config,
                             int              *width,
                             int              *height)
{
  MtkRectangle rect;

  g_return_if_fail (window_config);

  rect = gr8_config_rect (window_config->state);
  if (width)
    *width = rect.width;
  if (height)
    *height = rect.height;
}

void
meta_window_config_set_size (MetaWindowConfig *window_config,
                             int               width,
                             int               height)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (window_config));

  gr8_config_set_size (window_config->state, width, height);
}

gboolean
meta_window_config_get_is_fullscreen (MetaWindowConfig *window_config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (window_config), FALSE);

  return gr8_config_fullscreen (window_config->state);
}

gboolean
meta_window_config_is_maximized (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), FALSE);

  return (gr8_config_status (config->state) & GR8_WINDOW_MODE_MAXIMIZED) != 0;
}

gboolean
meta_window_config_is_any_maximized (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), FALSE);

  return !!gr8_config_axes (config->state);
}

gboolean
meta_window_config_is_maximized_horizontally (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), FALSE);

  return !!(gr8_config_axes (config->state) & META_MAXIMIZE_HORIZONTAL);
}

gboolean
meta_window_config_is_maximized_vertically (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), FALSE);

  return !!(gr8_config_axes (config->state) & META_MAXIMIZE_VERTICAL);
}

MetaMaximizeFlags
meta_window_config_get_maximize_flags (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), META_MAXIMIZE_NONE);

  return gr8_config_axes (config->state);
}

void
meta_window_config_set_maximize_flags (MetaWindowConfig  *config,
                                       MetaMaximizeFlags  flags)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (config));

  gr8_config_update_axes (config->state, flags, 0);
}

void
meta_window_config_unset_maximize_flags (MetaWindowConfig  *config,
                                         MetaMaximizeFlags  flags)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (config));

  gr8_config_update_axes (config->state, 0, flags);
}

void
meta_window_config_set_maximized_directions (MetaWindowConfig *config,
                                             gboolean          horizontally,
                                             gboolean          vertically)
{
  guint axes = 0;

  g_return_if_fail (META_IS_WINDOW_CONFIG (config));

  if (horizontally)
    axes |= META_MAXIMIZE_HORIZONTAL;
  if (vertically)
    axes |= META_MAXIMIZE_VERTICAL;
  gr8_config_update_axes (config->state, axes, G_MAXUINT);
}

MetaTileMode
meta_window_config_get_tile_mode (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), META_TILE_NONE);

  return gr8_config_tile (config->state);
}

int
meta_window_config_get_tile_monitor_number (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), -1);

  return gr8_config_monitor (config->state);
}

double
meta_window_config_get_tile_hfraction (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), -1.0);

  return gr8_config_fraction (config->state);
}

MetaWindow *
meta_window_config_get_tile_match (MetaWindowConfig *config)
{
  g_autoptr (MetaWindow) match = NULL;

  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), NULL);

  /* Inactive workspaces may skip stack recomputation on close. On this
   * thread meta_window_unmanage sets unmanaging before releasing the
   * construction reference, so a managed match outlives this temporary. */
  match = gr8_config_ref_partner (config->state);
  return match && !match->unmanaging ? match : NULL;
}

void
meta_window_config_set_tile_mode (MetaWindowConfig *config,
                                  MetaTileMode      tile_mode)
{
  gr8_config_set_tile (config->state, tile_mode);
}

void
meta_window_config_set_tile_monitor_number (MetaWindowConfig *config,
                                            int               tile_monitor_number)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (config));

  gr8_config_set_monitor (config->state, tile_monitor_number);
}

void
meta_window_config_set_tile_hfraction (MetaWindowConfig *config,
                                       double            hfraction)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (config));

  gr8_config_set_fraction (config->state, hfraction);
}

void
meta_window_config_set_tile_match (MetaWindowConfig *config,
                                   MetaWindow       *tile_match)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (config));

  gr8_config_set_partner (config->state, tile_match);
}

gboolean
meta_window_config_is_floating (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), FALSE);

  return (gr8_config_status (config->state) & GR8_WINDOW_MODE_FLOATING) != 0;
}

gboolean
meta_window_config_has_position (MetaWindowConfig *config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), FALSE);

  return gr8_config_positioned (config->state);
}

MetaWindowConfig *
meta_window_config_new (void)
{
  return g_object_new (META_TYPE_WINDOW_CONFIG,
                       NULL);
}

MetaWindowConfig *
meta_window_config_new_from (MetaWindowConfig *other_config)
{
  MetaWindowConfig *config;

  g_return_val_if_fail (META_IS_WINDOW_CONFIG (other_config), NULL);

  config = meta_window_config_new ();

  meta_window_config_set_from (config, other_config);

  return config;
}

void
meta_window_config_set_initial (MetaWindowConfig *config)
{
  g_return_if_fail (META_IS_WINDOW_CONFIG (config));

  gr8_config_set_initial (config->state);
}

gboolean
meta_window_config_is_equivalent (MetaWindowConfig *config,
                                  MetaWindowConfig *other_config)
{
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (config), FALSE);
  g_return_val_if_fail (META_IS_WINDOW_CONFIG (other_config), FALSE);

  return gr8_config_equivalent (config->state, other_config->state);
}

gboolean
meta_window_config_is_tiled_side_by_side (MetaWindowConfig *config)
{
  if (!META_IS_WINDOW_CONFIG (config))
    return meta_window_config_is_maximized_vertically (config);

  return (gr8_config_status (config->state) & GR8_WINDOW_MODE_TILED_SIDE_BY_SIDE) != 0;
}

void
meta_window_config_set_saved_rect (MetaWindowConfig *config,
                                   MtkRectangle      rect)
{
  gr8_config_save_rect (config->state, rect);
}

const MtkRectangle *
meta_window_config_get_saved_rect (MetaWindowConfig *config)
{
  return gr8_config_saved_rect (config->state);
}

void
meta_window_config_set_from (MetaWindowConfig *config,
                             MetaWindowConfig *other)
{
  /* A weak partner upgrade may run a toggle notification. */
  g_autoptr (MetaWindowConfig) destination = g_object_ref (config);

  gr8_config_copy (destination->state, other->state);
}
