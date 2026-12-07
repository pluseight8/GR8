/* -*- mode: C; c-file-style: "gnu"; indent-tabs-mode: nil; -*- */

/* Mutter window group private header */

/*
 * Copyright (C) 2002 Red Hat Inc.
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

#include "meta/meta-x11-group.h"

#include <X11/Xlib.h>

/* Rust X11 group owner boundary. */
G_GNUC_INTERNAL MetaGroup * gr8_x11_group_new (MetaX11Display *x11_display,
                                               Window          group_leader);
G_GNUC_INTERNAL void gr8_x11_group_free (MetaGroup *group);
G_GNUC_INTERNAL void gr8_x11_group_ref (MetaGroup *group);
G_GNUC_INTERNAL int gr8_x11_group_release (MetaGroup *group);
G_GNUC_INTERNAL MetaX11Display * gr8_x11_group_display (const MetaGroup *group);
G_GNUC_INTERNAL Window gr8_x11_group_leader (const MetaGroup *group);
G_GNUC_INTERNAL void gr8_x11_group_add_window (MetaGroup *group,
                                              MetaWindow *window);
G_GNUC_INTERNAL void gr8_x11_group_remove_window (MetaGroup *group,
                                                 MetaWindow *window);
G_GNUC_INTERNAL GSList * gr8_x11_group_peek_windows (const MetaGroup *group);
G_GNUC_INTERNAL GSList * gr8_x11_group_list_windows (const MetaGroup *group);
G_GNUC_INTERNAL const char * gr8_x11_group_startup_id (const MetaGroup *group);
G_GNUC_INTERNAL const char * gr8_x11_group_set_startup_id (MetaGroup  *group,
                                                          const char *value);
G_GNUC_INTERNAL const char * gr8_x11_group_set_client_machine (MetaGroup  *group,
                                                               const char *value);

MetaGroup * meta_group_new (MetaX11Display *x11_display,
                            Window          group_leader);

void meta_group_unref (MetaGroup *group);

/* note, can return NULL */
MetaGroup * meta_x11_display_lookup_group (MetaX11Display *x11_display,
                                           Window          group_leader);

gboolean meta_x11_display_has_groups (MetaX11Display *x11_display);
void meta_x11_display_register_group (MetaX11Display *x11_display,
                                       Window          leader,
                                       MetaGroup      *group);
void meta_x11_display_unregister_group (MetaX11Display *x11_display,
                                         Window          leader);

void meta_group_update_layers (MetaGroup *group);

const char* meta_group_get_startup_id (MetaGroup *group);

gboolean meta_group_property_notify (MetaGroup  *group,
                                     XEvent     *event);
