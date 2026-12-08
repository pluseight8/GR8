/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/*
 * Copyright (C) 2014 Red Hat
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
 * Written by:
 *     Jasper St. Pierre <jstpierre@mecheye.net>
 */

#pragma once

#include "backends/meta-monitor-manager-private.h"
#include "wayland/meta-wayland-private.h"

#define META_TYPE_WAYLAND_OUTPUT (meta_wayland_output_get_type ())
G_DECLARE_FINAL_TYPE (MetaWaylandOutput, meta_wayland_output,
                      META, WAYLAND_OUTPUT, GObject)

META_EXPORT_TEST
const GList * meta_wayland_output_get_resources (MetaWaylandOutput *wayland_output);

MetaMonitor * meta_wayland_output_get_monitor (MetaWaylandOutput *wayland_output);

MetaMonitorMode * meta_wayland_output_get_monitor_mode (MetaWaylandOutput *wayland_output);

/* Borrowed read-only view, valid until the next index update. */
static inline GHashTable *
meta_wayland_outputs_peek (MetaWaylandCompositor *compositor)
{
  const struct _Gr8OutputIndex *index = compositor->output_index;

  return index ? index->active : NULL;
}

MetaWaylandOutput * meta_wayland_outputs_lookup (MetaWaylandCompositor *compositor,
                                                const MetaMonitorSpec *spec);

void meta_wayland_outputs_finalize (MetaWaylandCompositor *compositor);

void meta_wayland_outputs_init (MetaWaylandCompositor *compositor);
