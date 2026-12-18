/* SEIZA: wlr-foreign-toplevel-management. Task bars, launchers and wlrctl can list, focus, maximize and close windows.
 * A window has a handle from map to unmap. Minimize is not offered: seiza has no such state. */
#include "seiza.h"

static const char *tl_title(const struct tinywl_toplevel *tl) {
	const char *t = tl->xsurface ? tl->xsurface->title : tl->xdg_toplevel ? tl->xdg_toplevel->title : NULL;
	return t ? t : "";
}

static const char *tl_app(const struct tinywl_toplevel *tl) {
	const char *a = tl->xsurface ? tl->xsurface->class : tl->xdg_toplevel ? tl->xdg_toplevel->app_id : NULL;
	return a ? a : "";
}

/* Brings the handle up to date with the window; the wlroots setters only send what changed (the strings are compared here). */
void ftl_sync(struct tinywl_toplevel *tl) {
	struct wlr_foreign_toplevel_handle_v1 *h = tl->ftl;
	if (!h) {
		return;
	}
	if (!h->title || strcmp(h->title, tl_title(tl))) {
		wlr_foreign_toplevel_handle_v1_set_title(h, tl_title(tl));
	}
	if (!h->app_id || strcmp(h->app_id, tl_app(tl))) {
		wlr_foreign_toplevel_handle_v1_set_app_id(h, tl_app(tl));
	}
	struct wlr_surface *s = tl_surface(tl);
	wlr_foreign_toplevel_handle_v1_set_activated(h, s && tl->server->seat->keyboard_state.focused_surface == s);
	wlr_foreign_toplevel_handle_v1_set_maximized(h, tl->mode == 1);
	wlr_foreign_toplevel_handle_v1_set_fullscreen(h, tl->mode == 2);
	struct tinywl_output *o;
	wl_list_for_each(o, &tl->server->outputs, link) {
		if (o == tl->home) {
			wlr_foreign_toplevel_handle_v1_output_enter(h, o->wlr_output);
		} else {
			wlr_foreign_toplevel_handle_v1_output_leave(h, o->wlr_output);
		}
	}
}

void ftl_sync_all(struct tinywl_server *server) {
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->toplevels, link) {
		ftl_sync(tl);
	}
}

static void on_activate(struct wl_listener *l, void *data) {
	struct tinywl_toplevel *tl = wl_container_of(l, tl, ftl_activate);
	if (tl->server->locked) {
		return;
	}
	if (tl->star && tl->home && tl->star != tl->home->current_star) {
		fly_to_star(tl->home, tl->star);
	}
	focus_toplevel(tl);
}

static void on_close(struct wl_listener *l, void *data) {
	tl_close(wl_container_of(l, (struct tinywl_toplevel *)NULL, ftl_close));
}

static void on_maximize(struct wl_listener *l, void *data) {
	struct tinywl_toplevel *tl = wl_container_of(l, tl, ftl_maximize);
	const struct wlr_foreign_toplevel_handle_v1_maximized_event *e = data;
	toplevel_set_mode(tl, e->maximized ? 1 : 0);
}

static void on_fullscreen(struct wl_listener *l, void *data) {
	struct tinywl_toplevel *tl = wl_container_of(l, tl, ftl_fullscreen);
	const struct wlr_foreign_toplevel_handle_v1_fullscreen_event *e = data;
	toplevel_set_mode(tl, e->fullscreen ? 2 : 0);
}

static void on_text(struct wl_listener *l, void *data) { /* the title or the app id changed */
	ftl_sync(wl_container_of(l, (struct tinywl_toplevel *)NULL, ftl_title));
}

void ftl_map(struct tinywl_toplevel *tl) {
	struct tinywl_server *server = tl->server;
	tl->ftl = wlr_foreign_toplevel_handle_v1_create(server->ftl_mgr);
	if (!tl->ftl) {
		return;
	}
	tl->ftl_activate.notify = on_activate;
	wl_signal_add(&tl->ftl->events.request_activate, &tl->ftl_activate);
	tl->ftl_close.notify = on_close;
	wl_signal_add(&tl->ftl->events.request_close, &tl->ftl_close);
	tl->ftl_maximize.notify = on_maximize;
	wl_signal_add(&tl->ftl->events.request_maximize, &tl->ftl_maximize);
	tl->ftl_fullscreen.notify = on_fullscreen;
	wl_signal_add(&tl->ftl->events.request_fullscreen, &tl->ftl_fullscreen);
	tl->ftl_title.notify = on_text;
	tl->ftl_app.notify = on_text;
	if (tl->xsurface) {
		wl_signal_add(&tl->xsurface->events.set_title, &tl->ftl_title);
		wl_signal_add(&tl->xsurface->events.set_class, &tl->ftl_app);
	} else {
		wl_signal_add(&tl->xdg_toplevel->events.set_title, &tl->ftl_title);
		wl_signal_add(&tl->xdg_toplevel->events.set_app_id, &tl->ftl_app);
	}
	ftl_sync(tl);
}

/* Safe to call on a window that has no handle (not mapped, or never was). */
void ftl_unmap(struct tinywl_toplevel *tl) {
	if (!tl->ftl) {
		return;
	}
	wl_list_remove(&tl->ftl_activate.link);
	wl_list_remove(&tl->ftl_close.link);
	wl_list_remove(&tl->ftl_maximize.link);
	wl_list_remove(&tl->ftl_fullscreen.link);
	wl_list_remove(&tl->ftl_title.link);
	wl_list_remove(&tl->ftl_app.link);
	wlr_foreign_toplevel_handle_v1_destroy(tl->ftl);
	tl->ftl = NULL;
}
