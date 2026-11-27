/* SEIZA: camera glides, the opening and closing of windows, the overview. */
#include "seiza.h"

/* SEIZA camera glides ("pan up" into the constellation, "pan down" into a star):
 * ease over the motion file's pan_secs, moving the world point at the screen centre in
 * a straight line and the zoom in log space, so zooming looks even. */

double mono_s(void) {
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return ts.tv_sec + ts.tv_nsec / 1e9;
}

void anim_cancel(struct tinywl_server *server) {
	server->anim.on = false;
}

/* One step of the glide, to the camera the clock says it should have now. It runs
 * from output_frame, so every frame shown has exactly one step in it: a separate
 * timer drifts against the screen's refresh and makes the glide stutter. */
void anim_step(struct tinywl_server *server) {
	if (!server->anim.on) {
		return;
	}
	double p = fmin(1.0, (mono_s() - server->anim.t0) / server->anim.dur);
	double e = motion_ease(&server->motion, p);
	double z = exp(log(server->anim.z0) + (log(server->anim.z1) - log(server->anim.z0)) * e);
	double wx = server->anim.cx0 + (server->anim.cx1 - server->anim.cx0) * e;
	double wy = server->anim.cy0 + (server->anim.cy1 - server->anim.cy0) * e;
	double sx, sy;
	screen_center(server, &sx, &sy);
	server->zoom = z;
	server->cam_x = wx * z - sx;
	server->cam_y = wy * z - sy;
	relayout_all(server);
	if (p >= 1.0) {
		server->anim.on = false;
	}
}

void frames_all(struct tinywl_server *server) {
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		wlr_output_schedule_frame(o->wlr_output);
	}
}

/* One step of every window that is still fading in; true while any is. */
bool open_step(struct tinywl_server *server) {
	bool any = false;
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->toplevels, link) {
		if (tl->open_t0) {
			layout_toplevel(tl);
			any |= tl->open_t0 != 0;
		}
	}
	return any;
}

/* A closed window lingers as a "ghost": its last frame, fading and shrinking like the open animation
 * played backwards. It owns its own nodes, because the client destroys the window right after it unmaps. */
#define CLOSE_SECS 0.2
#define CLOSE_CURVE "emphasizedAccel"
struct ghost {
	struct wl_list link;
	struct wlr_scene_tree *tree;
	struct wlr_scene_rect *border;
	struct wlr_scene_shadow *glow;
	struct wlr_scene_buffer *buf;
	double wx, wy, t0;
	struct wlr_box geo;
	int bx, by, sw, sh, mode; /* where the surface sits in the window, its unscaled size, maximized or not */
	bool focused;
};

struct grab_arg {
	struct wlr_surface *surface;
	struct wlr_scene_buffer *sb;
	int x, y;
};

static void grab_buffer(struct wlr_scene_buffer *sb, int sx, int sy, void *data) {
	struct grab_arg *a = data;
	struct wlr_scene_surface *ss = wlr_scene_surface_try_from_buffer(sb);
	if (!a->sb && ss && ss->surface == a->surface && sb->buffer) {
		a->sb = sb, a->x = sx, a->y = sy;
	}
}

/* Called as a window unmaps, while its scene still shows the last frame. */
void ghost_start(struct tinywl_toplevel *tl) {
	struct wlr_surface *surface = tl_surface(tl);
	if (!surface || !surface->mapped || tl->server->motion.reduce || tl->server->overview) {
		return;
	}
	struct grab_arg a = {surface, NULL, 0, 0};
	wlr_scene_node_for_each_buffer(&tl->scene_tree->node, grab_buffer, &a);
	if (!a.sb || surface->current.width <= 0 || surface->current.height <= 0) {
		return;
	}
	struct ghost *g = calloc(1, sizeof(*g));
	g->tree = wlr_scene_tree_create(tl->server->canvas);
	g->glow = wlr_scene_shadow_create(g->tree, 0, 0, WIN_RADIUS, GLOW_SIGMA, GLOW_IDLE);
	g->border = wlr_scene_rect_create(g->tree, 0, 0, BORDER_IDLE);
	g->buf = wlr_scene_buffer_create(g->tree, a.sb->buffer); /* locks the buffer: it outlives the client's */
	wlr_scene_buffer_set_source_box(g->buf, &a.sb->src_box);
	wlr_scene_buffer_set_transform(g->buf, a.sb->transform);
	g->wx = tl->wx, g->wy = tl->wy, g->t0 = mono_s();
	g->geo = tl_geometry(tl);
	g->bx = a.x, g->by = a.y, g->mode = tl->mode;
	g->sw = surface->current.width, g->sh = surface->current.height;
	g->focused = tl->server->seat->keyboard_state.focused_surface == surface;
	wl_list_insert(&tl->server->ghosts, &g->link);
	frames_all(tl->server);
}

static void ghost_free(struct ghost *g) {
	wlr_scene_node_destroy(&g->tree->node);
	wl_list_remove(&g->link);
	free(g);
}

/* One step of every closing ghost; true while any is left. */
bool ghost_step(struct tinywl_server *server) {
	bool any = false;
	struct ghost *g, *tmp;
	wl_list_for_each_safe(g, tmp, &server->ghosts, link) {
		double p = (mono_s() - g->t0) / CLOSE_SECS;
		if (p >= 1.0 || server->overview) {
			ghost_free(g);
			continue;
		}
		any = true;
		double e = fmin(1.0, fmax(0.0, motion_bezier(motion_curve(CLOSE_CURVE), p)));
		double z = server->zoom, pz = z * (1 - OPEN_POPIN * e);
		wlr_scene_node_set_position(&g->tree->node, lround(g->wx * z + (z - pz) * g->geo.width / 2),
			lround(g->wy * z + (z - pz) * g->geo.height / 2));
		wlr_scene_node_set_position(&g->buf->node, g->bx, g->by);
		wlr_scene_buffer_set_dest_size(g->buf, fmax(1, lround(g->sw * pz)), fmax(1, lround(g->sh * pz)));
		wlr_scene_buffer_set_corner_radius(g->buf, g->mode ? 0 : lround(WIN_RADIUS * pz));
		wlr_scene_buffer_set_opacity(g->buf, 1.0f - (float)e);
		frame_fit(g->border, g->glow, &g->geo, pz, !g->mode, g->focused, 1.0f - (float)e);
	}
	return any;
}

static void anim_to(struct tinywl_server *server, double cam_x, double cam_y, double zoom) {
	double sx, sy;
	screen_center(server, &sx, &sy);
	server->anim.cx0 = (server->cam_x + sx) / server->zoom;
	server->anim.cy0 = (server->cam_y + sy) / server->zoom;
	server->anim.z0 = server->zoom;
	server->anim.cx1 = (cam_x + sx) / zoom;
	server->anim.cy1 = (cam_y + sy) / zoom;
	server->anim.z1 = zoom;
	server->anim.t0 = mono_s();
	server->anim.dur = motion_duration(&server->motion);
	server->anim.on = true;
	frames_all(server); /* start the frames that will carry it */
}

/* The constellation view hides the bar (layer Top), the widgets (layer Bottom) and the windows. */
static void set_overview(struct tinywl_server *server, bool on) {
	server->overview = on;
	wlr_scene_node_set_enabled(&server->layers[2]->node, !on);
	wlr_scene_node_set_enabled(&server->layers[1]->node, !on);
}

/* Glide into a star at 1:1 zoom and make it the star new windows land in. */
void fly_to_star(struct tinywl_server *server, struct star *s) {
	double sx, sy;
	screen_center(server, &sx, &sy);
	server->current_star = s;
	set_overview(server, false);
	server->hover_star = NULL;
	wlr_log(WLR_INFO, "seiza: entered %s", s->name);
	anim_to(server, s->cx - sx, s->cy - sy, 1.0);
	relayout_all(server); /* windows reappear and the bar returns while it glides */
}

/* Zoom out so every star fits on screen and show the star markers. This
 * ignores ZOOM_MIN on purpose: fitting the whole constellation needs more.
 * shortcut: fit uses star centers + territory, so it is wrong if the output
 * is a different aspect ratio than 16:9, fine for the spike. */
void enter_overview(struct tinywl_server *server) {
	double minx = 1e18, miny = 1e18, maxx = -1e18, maxy = -1e18;
	struct star *s;
	wl_list_for_each(s, &server->stars, link) {
		minx = fmin(minx, s->cx - STAR_W / 2.0);
		maxx = fmax(maxx, s->cx + STAR_W / 2.0);
		miny = fmin(miny, s->cy - STAR_H / 2.0);
		maxy = fmax(maxy, s->cy + STAR_H / 2.0);
	}
	double sx, sy;
	screen_center(server, &sx, &sy);
	double z = 0.9 * fmin(2 * sx / (maxx - minx), 2 * sy / (maxy - miny));
	z = fmin(1.0, fmax(0.05, z));
	set_overview(server, true);
	wl_list_for_each(s, &server->stars, link) {
		wlr_scene_node_raise_to_top(&s->marker->node);
	}
	wlr_seat_pointer_clear_focus(server->seat);
	anim_to(server, (minx + maxx) / 2 * z - sx, (miny + maxy) / 2 * z - sy, z);
	relayout_all(server);
}

/* The star whose dot is under a screen point, if any. */
struct star *star_dot_at(struct tinywl_server *server, double x, double y) {
	struct star *s, *best = NULL;
	double best_d = STAR_HIT;
	wl_list_for_each(s, &server->stars, link) {
		double d = hypot(s->cx * server->zoom - server->cam_x - x, s->cy * server->zoom - server->cam_y - y);
		if (d < best_d) {
			best_d = d;
			best = s;
		}
	}
	return best;
}

/* Overview pointer handling: highlight the star under the cursor. */
void overview_pointer(struct tinywl_server *server) {
	struct star *s = star_dot_at(server, server->cursor->x, server->cursor->y);
	if (s != server->hover_star) {
		server->hover_star = s;
		relayout_all(server); /* recolors the hovered star */
	}
}
