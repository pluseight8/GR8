/*
 * Wayland Support
 *
 * Copyright (C) 2013 Intel Corporation
 * Copyright (C) 2015 Red Hat, Inc.
 *
 * This library is free software; you can redistribute it and/or
 * modify it under the terms of the GNU Lesser General Public
 * License as published by the Free Software Foundation; either
 * version 2 of the License, or (at your option) any later version.
 *
 * This library is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
 * Lesser General Public License for more details.
 *
 * You should have received a copy of the GNU Lesser General Public
 * License along with this library. If not, see <http://www.gnu.org/licenses/>.
 */

/*
 * Copyright © 2008 Kristian Høgsberg
 *
 * Permission to use, copy, modify, distribute, and sell this software and its
 * documentation for any purpose is hereby granted without fee, provided that
 * the above copyright notice appear in all copies and that both that copyright
 * notice and this permission notice appear in supporting documentation, and
 * that the name of the copyright holders not be used in advertising or
 * publicity pertaining to distribution of the software without specific,
 * written prior permission.  The copyright holders make no representations
 * about the suitability of this software for any purpose.  It is provided "as
 * is" without express or implied warranty.
 *
 * THE COPYRIGHT HOLDERS DISCLAIM ALL WARRANTIES WITH REGARD TO THIS SOFTWARE,
 * INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS, IN NO
 * EVENT SHALL THE COPYRIGHT HOLDERS BE LIABLE FOR ANY SPECIAL, INDIRECT OR
 * CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE,
 * DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER
 * TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE
 * OF THIS SOFTWARE.
 */

#include "config.h"

#include "wayland/meta-wayland-popup.h"

#include "wayland/meta-wayland-pointer.h"
#include "wayland/meta-wayland-private.h"
#include "wayland/meta-wayland-surface-private.h"

G_DEFINE_INTERFACE (MetaWaylandPopupSurface, meta_wayland_popup_surface,
                    G_TYPE_OBJECT);

typedef struct
{
  MetaWaylandSurface *(*get_surface) (MetaWaylandPopupSurface *surface);
  MetaWaylandClient *(*surface_client) (MetaWaylandSurface *surface);
  gboolean (*surface_has_resource) (MetaWaylandSurface *surface);
  MetaWaylandInput *(*get_input) (MetaWaylandSeat *seat);
  MetaWaylandEventHandler *(*attach) (MetaWaylandInput     *input,
                                      MetaWaylandPopupGrab *grab);
  void (*detach) (MetaWaylandInput        *input,
                   MetaWaylandEventHandler *handler);
  MetaWaylandSurface *(*chain_focus) (MetaWaylandEventHandler *handler,
                                      ClutterFocus            *focus);
  gboolean (*is_current_handler) (MetaWaylandInput        *input,
                                   MetaWaylandEventHandler *handler);
  MetaWaylandSurface *(*current_surface) (MetaWaylandSeat    *seat,
                                           const ClutterEvent *event);
  void (*repick_focus) (MetaWaylandSeat *seat);
  void (*done) (MetaWaylandPopupSurface *surface);
  void (*dismiss) (MetaWaylandPopupSurface *surface);
  gboolean (*finish) (MetaWaylandPopupSurface *surface);
} Gr8PopupGrabCallbacks;

#pragma GCC visibility push(hidden)
MetaWaylandPopupGrab *gr8_wayland_popup_grab_create (MetaWaylandSeat             *seat,
                                                      MetaWaylandPopupSurface     *surface,
                                                      const Gr8PopupGrabCallbacks *callbacks);
void gr8_wayland_popup_grab_destroy (MetaWaylandPopupGrab *grab);
gboolean gr8_wayland_popup_grab_has_popups (const MetaWaylandPopupGrab *grab);
MetaWaylandSurface *gr8_wayland_popup_grab_get_top (const MetaWaylandPopupGrab *grab);
MetaWaylandPopup *gr8_wayland_popup_create (MetaWaylandPopupSurface *surface,
                                             MetaWaylandPopupGrab    *grab);
void gr8_wayland_popup_destroy (MetaWaylandPopup *popup);
void gr8_wayland_popup_dismiss (MetaWaylandPopup *popup);
MetaWaylandSurface *gr8_wayland_popup_get_top (const MetaWaylandPopup *popup);
MetaWaylandSurface *gr8_wayland_popup_focus_surface (MetaWaylandPopupGrab    *grab,
                                                      MetaWaylandEventHandler *handler,
                                                      ClutterFocus            *focus,
                                                      gboolean                 keyboard);
gboolean gr8_wayland_popup_release (MetaWaylandPopupGrab *grab,
                                     const ClutterEvent   *event,
                                     guint                 buttons);
#pragma GCC visibility pop

static void
meta_wayland_popup_surface_default_init (MetaWaylandPopupSurfaceInterface *iface)
{
}

static void
meta_wayland_popup_surface_done (MetaWaylandPopupSurface *popup_surface)
{
  META_WAYLAND_POPUP_SURFACE_GET_IFACE (popup_surface)->done (popup_surface);
}

static void
meta_wayland_popup_surface_dismiss (MetaWaylandPopupSurface *popup_surface)
{
  META_WAYLAND_POPUP_SURFACE_GET_IFACE (popup_surface)->dismiss (popup_surface);
}

static gboolean
meta_wayland_popup_surface_finish (MetaWaylandPopupSurface *popup_surface)
{
  return META_WAYLAND_POPUP_SURFACE_GET_IFACE (popup_surface)->finish (popup_surface);
}

static MetaWaylandSurface *
meta_wayland_popup_surface_get_surface (MetaWaylandPopupSurface *popup_surface)
{
  return META_WAYLAND_POPUP_SURFACE_GET_IFACE (popup_surface)->get_surface (popup_surface);
}

static gboolean
popup_surface_has_resource (MetaWaylandSurface *surface)
{
  return meta_wayland_surface_get_resource (surface) != NULL;
}

static MetaWaylandSurface *
popup_grab_get_focus_surface (MetaWaylandEventHandler *handler,
                              ClutterFocus            *focus,
                              gpointer                 user_data)
{
  return gr8_wayland_popup_focus_surface (user_data, handler, focus,
                                          CLUTTER_IS_KEY_FOCUS (focus));
}

static void
popup_grab_focus (MetaWaylandEventHandler *handler,
                  ClutterFocus            *focus,
                  MetaWaylandSurface      *surface,
                  gpointer                 user_data)
{
  meta_wayland_event_handler_chain_up_focus (handler, focus, surface);
}

static gboolean
popup_grab_release (MetaWaylandEventHandler *handler,
                    const ClutterEvent      *event,
                    gpointer                 user_data)
{
  guint buttons = clutter_event_get_state (event) &
                  (CLUTTER_BUTTON1_MASK | CLUTTER_BUTTON2_MASK |
                   CLUTTER_BUTTON3_MASK | CLUTTER_BUTTON4_MASK |
                   CLUTTER_BUTTON5_MASK);

  return gr8_wayland_popup_release (user_data, event, buttons);
}

static MetaWaylandEventInterface popup_event_interface = {
  popup_grab_get_focus_surface,
  popup_grab_focus,
  NULL, /* motion */
  NULL, /* press */
  popup_grab_release,
};

static MetaWaylandEventHandler *
popup_grab_attach (MetaWaylandInput     *input,
                   MetaWaylandPopupGrab *grab)
{
  return meta_wayland_input_attach_event_handler (input, &popup_event_interface,
                                                   TRUE, grab);
}

static MetaWaylandSurface *
popup_grab_current_surface (MetaWaylandSeat    *seat,
                             const ClutterEvent *event)
{
  MetaContext *context =
    meta_wayland_compositor_get_context (seat->compositor);
  MetaBackend *backend = meta_context_get_backend (context);
  ClutterStage *stage = CLUTTER_STAGE (meta_backend_get_stage (backend));
  ClutterBackend *clutter_backend =
    meta_backend_get_clutter_backend (backend);
  ClutterFocus *focus;

  focus = CLUTTER_FOCUS (clutter_backend_get_sprite (clutter_backend,
                                                     stage, event));
  return meta_wayland_seat_get_current_surface (seat, focus);
}

static void
popup_grab_repick_keyboard_focus (MetaWaylandSeat *seat)
{
  MetaContext *context =
    meta_wayland_compositor_get_context (seat->compositor);
  MetaBackend *backend = meta_context_get_backend (context);
  ClutterStage *stage = CLUTTER_STAGE (meta_backend_get_stage (backend));
  ClutterBackend *clutter_backend =
    meta_backend_get_clutter_backend (backend);
  ClutterKeyFocus *key_focus;
  MetaWaylandInput *input;

  input = meta_wayland_seat_get_input (seat);
  key_focus = clutter_backend_get_key_focus (clutter_backend, stage);
  meta_wayland_input_invalidate_focus (input, CLUTTER_FOCUS (key_focus));
}

static const Gr8PopupGrabCallbacks popup_grab_callbacks = {
  .get_surface = meta_wayland_popup_surface_get_surface,
  .surface_client = meta_wayland_surface_get_client,
  .surface_has_resource = popup_surface_has_resource,
  .get_input = meta_wayland_seat_get_input,
  .attach = popup_grab_attach,
  .detach = meta_wayland_input_detach_event_handler,
  .chain_focus = meta_wayland_event_handler_chain_up_get_focus_surface,
  .is_current_handler = meta_wayland_input_is_current_handler,
  .current_surface = popup_grab_current_surface,
  .repick_focus = popup_grab_repick_keyboard_focus,
  .done = meta_wayland_popup_surface_done,
  .dismiss = meta_wayland_popup_surface_dismiss,
  .finish = meta_wayland_popup_surface_finish,
};

MetaWaylandPopupGrab *
meta_wayland_popup_grab_create (MetaWaylandSeat         *seat,
                                MetaWaylandPopupSurface *popup_surface)
{
  return gr8_wayland_popup_grab_create (seat, popup_surface, &popup_grab_callbacks);
}

void
meta_wayland_popup_grab_destroy (MetaWaylandPopupGrab *grab)
{
  g_assert (!gr8_wayland_popup_grab_has_popups (grab));
  gr8_wayland_popup_grab_destroy (grab);
}

gboolean
meta_wayland_popup_grab_has_popups (MetaWaylandPopupGrab *grab)
{
  return gr8_wayland_popup_grab_has_popups (grab);
}

MetaWaylandSurface *
meta_wayland_popup_grab_get_top_popup (MetaWaylandPopupGrab *grab)
{
  g_assert (gr8_wayland_popup_grab_has_popups (grab));
  return gr8_wayland_popup_grab_get_top (grab);
}

MetaWaylandPopup *
meta_wayland_popup_create (MetaWaylandPopupSurface *popup_surface,
                           MetaWaylandPopupGrab    *grab)
{
  return gr8_wayland_popup_create (popup_surface, grab);
}

void
meta_wayland_popup_destroy (MetaWaylandPopup *popup)
{
  gr8_wayland_popup_destroy (popup);
}

void
meta_wayland_popup_dismiss (MetaWaylandPopup *popup)
{
  gr8_wayland_popup_dismiss (popup);
}

MetaWaylandSurface *
meta_wayland_popup_get_top_popup (MetaWaylandPopup *popup)
{
  return gr8_wayland_popup_get_top (popup);
}
