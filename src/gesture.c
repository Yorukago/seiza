/* SEIZA: touchpad gestures. Three fingers pan the sky (sideways in a strip star, they
 * scroll the strip), a pinch zooms (on empty sky, with Super held, or with
 * three fingers or more), four fingers swipe to the next or previous star. Anything else goes to the app under
 * the pointer through pointer-gestures, so a browser still pinch-zooms. */
#include "seiza.h"

#define GESTURE_PAN 2.0 /* sky pixels per touchpad unit; a touchpad reports small steps */
#define STAR_SWIPE 80.0 /* pixels of a four-finger swipe before it changes star */

static struct {
	struct tinywl_server *server;
	struct wl_listener l[8];
	struct wlr_pointer_gestures_v1 *global;
	int swipe;           /* 0 forwarded to the app, 3 pans, 4 changes star, 5 scrolls a strip */
	double travel;       /* the four-finger swipe so far, along x */
	bool changed;        /* that swipe already changed star */
	bool aimed;          /* a three-finger swipe has picked pan or strip */
	bool zoom;           /* this pinch zooms the sky; else it is forwarded */
	double last_scale;
} g;

static void forward_begin(struct tinywl_server *server, uint32_t t, uint32_t fingers, bool pinch) {
	(pinch ? wlr_pointer_gestures_v1_send_pinch_begin : wlr_pointer_gestures_v1_send_swipe_begin)(g.global, server->seat, t, fingers);
}

static void star_step(struct tinywl_server *server, int dir) {
	struct tinywl_output *o = active_output(server);
	struct star *s = o ? o->current_star : NULL;
	if (!s || wl_list_length(&server->stars) < 2) {
		return;
	}
	struct wl_list *to = dir > 0 ? s->link.next : s->link.prev;
	if (to == &server->stars) { /* wrap around */
		to = dir > 0 ? server->stars.next : server->stars.prev;
	}
	fly_to_star(o, wl_container_of(to, s, link));
}

static void swipe_begin(struct wl_listener *l, void *data) {
	struct tinywl_server *server = g.server;
	struct wlr_pointer_swipe_begin_event *e = data;
	idle_activity(server);
	g.swipe = server->locked ? 0 : e->fingers == 3 ? 3 : e->fingers >= 4 ? 4 : 0;
	g.travel = 0;
	g.changed = g.aimed = false;
	if (!g.swipe && !server->locked) {
		forward_begin(server, e->time_msec, e->fingers, false);
	}
}

static void swipe_update(struct wl_listener *l, void *data) {
	struct tinywl_server *server = g.server;
	struct wlr_pointer_swipe_update_event *e = data;
	struct tinywl_output *o = active_output(server);
	struct star *s = o && !o->overview && o->current_star && o->current_star->strip ? o->current_star : NULL;
	if (g.swipe == 3 && !g.aimed) {
		g.aimed = true;
		if (s && fabs(e->dx) > fabs(e->dy)) {
			g.swipe = 5;
		}
	}
	if (g.swipe == 5 && !(s && strip_swipe(server, s, e->dx * GESTURE_PAN / o->cam.zoom))) {
		g.swipe = 3;
	}
	if (g.swipe == 3) {
		pan_camera(active_output(server), -e->dx * GESTURE_PAN, -e->dy * GESTURE_PAN); /* the sky follows the fingers */
	} else if (g.swipe == 4) {
		g.travel += e->dx;
		if (!g.changed && fabs(g.travel) > STAR_SWIPE) {
			g.changed = true;
			star_step(server, g.travel < 0 ? 1 : -1); /* fingers to the left reveal the next star */
		}
	} else if (!g.swipe && !server->locked) {
		wlr_pointer_gestures_v1_send_swipe_update(g.global, server->seat, e->time_msec, e->dx, e->dy);
	}
}

static void swipe_end(struct wl_listener *l, void *data) {
	struct tinywl_server *server = g.server;
	struct wlr_pointer_swipe_end_event *e = data;
	if (!g.swipe && !server->locked) {
		wlr_pointer_gestures_v1_send_swipe_end(g.global, server->seat, e->time_msec, e->cancelled);
	}
	struct tinywl_output *o = active_output(server);
	if (g.swipe == 5 && o && o->current_star) {
		strip_release(server, o->current_star);
	}
	g.swipe = 0;
}

static void pinch_begin(struct wl_listener *l, void *data) {
	struct tinywl_server *server = g.server;
	struct wlr_pointer_pinch_begin_event *e = data;
	idle_activity(server);
	bool on_sky = !server->seat->pointer_state.focused_surface;
	g.zoom = !server->locked && (on_sky || e->fingers >= 3 || main_mod_held(server));
	g.last_scale = 1.0;
	if (!g.zoom && !server->locked) {
		forward_begin(server, e->time_msec, e->fingers, true);
	}
}

static void pinch_update(struct wl_listener *l, void *data) {
	struct tinywl_server *server = g.server;
	struct wlr_pointer_pinch_update_event *e = data;
	if (g.zoom) {
		if (e->scale > 0 && g.last_scale > 0) {
			zoom_at(active_output(server), e->scale / g.last_scale);
		}
		g.last_scale = e->scale;
	} else if (!server->locked) {
		wlr_pointer_gestures_v1_send_pinch_update(g.global, server->seat, e->time_msec, e->dx, e->dy, e->scale, e->rotation);
	}
}

static void pinch_end(struct wl_listener *l, void *data) {
	struct tinywl_server *server = g.server;
	struct wlr_pointer_pinch_end_event *e = data;
	if (!g.zoom && !server->locked) {
		wlr_pointer_gestures_v1_send_pinch_end(g.global, server->seat, e->time_msec, e->cancelled);
	}
	g.zoom = false;
}

static void hold_begin(struct wl_listener *l, void *data) {
	struct tinywl_server *server = g.server;
	struct wlr_pointer_hold_begin_event *e = data;
	idle_activity(server);
	if (!server->locked) {
		wlr_pointer_gestures_v1_send_hold_begin(g.global, server->seat, e->time_msec, e->fingers);
	}
}

static void hold_end(struct wl_listener *l, void *data) {
	struct tinywl_server *server = g.server;
	struct wlr_pointer_hold_end_event *e = data;
	if (!server->locked) {
		wlr_pointer_gestures_v1_send_hold_end(g.global, server->seat, e->time_msec, e->cancelled);
	}
}

void gestures_init(struct tinywl_server *server) {
	g.server = server;
	g.global = wlr_pointer_gestures_v1_create(server->wl_display);
	struct wl_signal *sig[8] = {
		&server->cursor->events.swipe_begin, &server->cursor->events.swipe_update, &server->cursor->events.swipe_end,
		&server->cursor->events.pinch_begin, &server->cursor->events.pinch_update, &server->cursor->events.pinch_end,
		&server->cursor->events.hold_begin, &server->cursor->events.hold_end,
	};
	wl_notify_func_t fn[8] = {swipe_begin, swipe_update, swipe_end, pinch_begin, pinch_update, pinch_end, hold_begin, hold_end};
	for (int i = 0; i < 8; i++) {
		g.l[i].notify = fn[i];
		wl_signal_add(sig[i], &g.l[i]);
	}
}

void gestures_finish(void) {
	for (int i = 0; i < 8; i++) {
		wl_list_remove(&g.l[i].link);
	}
}
