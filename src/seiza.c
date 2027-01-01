/* SEIZA: the compositor. */
#include <limits.h>
#include "seiza.h"

/* SEIZA window frame: a rounded plate behind the window (only its rim shows)
 * plus a soft gold bloom while focused. Thickness and radius are in screen px
 * at zoom 1; the radius follows the zoom, the thickness does not. */

/* A window is a Wayland one (xdg) or an X11 one (XWayland); the rest of the compositor asks these. */
struct wlr_surface *tl_surface(const struct tinywl_toplevel *tl) {
	return tl->xsurface ? tl->xsurface->surface : tl->xdg_toplevel->base->surface;
}

struct wlr_box tl_geometry(const struct tinywl_toplevel *tl) {
	if (tl->xsurface) {
		return (struct wlr_box){0, 0, tl->xsurface->width, tl->xsurface->height};
	}
	return tl->xdg_toplevel->base->geometry;
}

/* True once the client has something to configure: xdg is initialized, X11 is mapped. */
bool tl_ready(const struct tinywl_toplevel *tl) {
	if (tl->xsurface) {
		return tl->xsurface->surface && tl->xsurface->surface->mapped;
	}
	return tl->xdg_toplevel->base->initialized;
}

void tl_set_size(struct tinywl_toplevel *tl, int w, int h) {
	if (!tl->xsurface) {
		wlr_xdg_toplevel_set_size(tl->xdg_toplevel, w, h);
	} else if (w > 0 && h > 0) {
		wlr_xwayland_surface_configure(tl->xsurface, 0, 0, w, h);
	}
}

void tl_close(struct tinywl_toplevel *tl) {
	if (tl->xsurface) {
		wlr_xwayland_surface_close(tl->xsurface);
	} else {
		wlr_xdg_toplevel_send_close(tl->xdg_toplevel);
	}
}

static void tl_activate(struct tinywl_toplevel *tl, bool on) {
	if (tl->xsurface) {
		wlr_xwayland_surface_activate(tl->xsurface, on);
	} else {
		wlr_xdg_toplevel_set_activated(tl->xdg_toplevel, on);
	}
}

void tl_set_maximized(struct tinywl_toplevel *tl, bool on) {
	if (tl->xsurface) {
		wlr_xwayland_surface_set_maximized(tl->xsurface, on, on);
	} else {
		wlr_xdg_toplevel_set_maximized(tl->xdg_toplevel, on);
	}
}

void tl_set_fullscreen(struct tinywl_toplevel *tl, bool on) {
	if (tl->xsurface) {
		wlr_xwayland_surface_set_fullscreen(tl->xsurface, on);
	} else {
		wlr_xdg_toplevel_set_fullscreen(tl->xdg_toplevel, on);
	}
}

struct wlr_surface *tl_surface_at(const struct tinywl_toplevel *tl, double x, double y, double *sx, double *sy) {
	if (tl->xsurface) {
		return tl->xsurface->surface ? wlr_surface_surface_at(tl->xsurface->surface, x, y, sx, sy) : NULL;
	}
	/* x,y start at the window geometry, but wlroots wants surface coordinates (a CSD shadow margin comes first) */
	struct wlr_box g = tl->xdg_toplevel->base->geometry;
	return wlr_xdg_surface_surface_at(tl->xdg_toplevel->base, x + g.x, y + g.y, sx, sy);
}

pid_t tl_pid(const struct tinywl_toplevel *tl) {
	pid_t pid = 0;
	if (tl->xsurface) {
		return tl->xsurface->pid;
	}
	wl_client_get_credentials(wl_resource_get_client(tl->xdg_toplevel->base->resource), &pid, NULL, NULL);
	return pid;
}

/* The window that had keyboard focus, whichever kind it is, is told it no longer does. */
void surface_deactivate(struct wlr_surface *surface) {
	struct wlr_xdg_toplevel *xdg = wlr_xdg_toplevel_try_from_wlr_surface(surface);
	struct wlr_xwayland_surface *x = wlr_xwayland_surface_try_from_wlr_surface(surface);
	if (xdg) {
		wlr_xdg_toplevel_set_activated(xdg, false);
	} else if (x) {
		wlr_xwayland_surface_activate(x, false);
	}
}

/* Fit the frame around the window's current geometry and color it by focus. */
void frame_fit(struct wlr_scene_rect *border, struct wlr_scene_shadow *glow, const struct wlr_box *g,
		double z, bool shown, bool focused, float a, const struct fview *view) {
	int t = BORDER_W;
	int r = lround(WIN_RADIUS * z);
	int gx = 0, gy = 0; /* wlroots puts the geometry origin at the window's origin: a CSD shadow margin is cut off */
	int gw = lround(g->width * z), gh = lround(g->height * z);
	struct wlr_box br = {gx - t, gy - t, gw + 2 * t, gh + 2 * t};
	bool border_shown = shown;
	if (view) { /* the border is a plain rectangle: cut it to the home output by arithmetic */
		struct wlr_box cut;
		border_shown = shown && wlr_box_intersection(&cut, &br, &view->clip);
		br = border_shown ? cut : br;
	}
	wlr_scene_node_set_enabled(&border->node, border_shown);
	wlr_scene_node_set_enabled(&glow->node, shown && !(view && view->hide_glow)); /* a blur cannot be cut: it goes while it would show elsewhere */
	wlr_scene_rect_set_size(border, br.width, br.height);
	wlr_scene_rect_set_corner_radius(border, r + t);
	float bc[4], gc[4]; /* colours are premultiplied, so alpha scales every channel */
	for (int i = 0; i < 4; i++) {
		bc[i] = (focused ? BORDER_FOCUSED : BORDER_IDLE)[i] * a;
		gc[i] = (focused ? GLOW_FOCUSED : GLOW_IDLE)[i] * (i == 3 ? a : 1.0f); /* the shadow wants straight alpha */
	}
	wlr_scene_rect_set_color(border, bc);
	wlr_scene_node_set_position(&border->node, br.x, br.y);
	/* scenefx starts the fade one sigma inside the node, so sigma == bloom puts it on the frame's edge; it does not
	 * scale sigma by the output scale itself */
	int bloom = GLOW_REACH;
	wlr_scene_shadow_set_blur_sigma(glow, bloom * g_scale);
	wlr_scene_shadow_set_size(glow, gw + 2 * t + 2 * bloom, gh + 2 * t + 2 * bloom);
	wlr_scene_shadow_set_corner_radius(glow, r + t);
	wlr_scene_shadow_set_color(glow, gc);
	wlr_scene_node_set_position(&glow->node, gx - t - bloom, gy - t - bloom);
}

/* Cut the window's own rectangle out of the plate and the glow, leaving the frame around it. */
void frame_hole(struct wlr_scene_rect *border, struct wlr_scene_shadow *glow, int w, int h, int r) {
	struct clipped_region hole = {.area = {-border->node.x, -border->node.y, w, h}, .corners = corner_radii_new(r, r, r, r)};
	wlr_scene_rect_set_clipped_region(border, hole);
	hole.area.x = -glow->node.x;
	hole.area.y = -glow->node.y;
	wlr_scene_shadow_set_clipped_region(glow, hole);
}

/* Frosted glass: the blur fills the window's rectangle, and the plate and the glow get a hole there, or they would
 * be what the glass blurs (or, with opacity under 100, what shows through). Only a see-through window shows it. */
static void blur_fit(struct tinywl_toplevel *tl, const struct wlr_box *g, double z, bool shown, float a) {
	bool cut = (FRAME.blur != BLUR_OFF || FRAME.opacity < 100) && shown && tl->mode != 2;
	bool on = cut && FRAME.blur != BLUR_OFF && !tl->view.hide_glow; /* a blur cannot be cut, like the glow */
	wlr_scene_node_set_enabled(&tl->blur->node, on);
	struct clipped_region none = clipped_region_get_default();
	if (!cut) {
		wlr_scene_rect_set_clipped_region(tl->border, none);
		wlr_scene_shadow_set_clipped_region(tl->glow, none);
		return;
	}
	int r = lround(WIN_RADIUS * z), gw = lround(g->width * z), gh = lround(g->height * z);
	wlr_scene_blur_set_size(tl->blur, gw, gh);
	wlr_scene_blur_set_corner_radius(tl->blur, r);
	wlr_scene_blur_set_alpha(tl->blur, a);
	wlr_scene_node_set_position(&tl->blur->node, 0, 0);
	frame_hole(tl->border, tl->glow, gw, gh, r);
}

void update_border(struct tinywl_toplevel *tl) {
	struct wlr_box geo = tl_geometry(tl);
	bool focused = tl_surface(tl) && tl->server->seat->keyboard_state.focused_surface == tl_surface(tl);
	double z = tl_zoom(tl) * (1 - OPEN_POPIN * tl->faded);
	float a = fminf(1.0f, fmaxf(0.0f, 1.0f - tl->faded));
	frame_fit(tl->border, tl->glow, &geo, z, !tl->mode, focused, a, &tl->view);
	blur_fit(tl, &geo, z, !tl->mode, a);
}

/* SEIZA stars. Territory size and grid spacing, in world units. New stars are
 * placed on a 3-column grid, left to right, then down. */
#define STAR_DOT 24    /* screen px, constant at any zoom */

/* Place a star's dot for the camera of the output in the constellation view; brighten it if hovered. */
static void layout_star(struct tinywl_server *server, struct star *s) {
	struct tinywl_output *o = overview_output(server);
	wlr_scene_node_set_enabled(&s->marker->node, o != NULL);
	if (!o) {
		return;
	}
	struct wlr_box ob;
	output_box(o, &ob);
	double lx, ly;
	cam_to_layout(&o->cam, ob.x, ob.y, s->cx, s->cy, &lx, &ly);
	int cx = lround(lx), cy = lround(ly);
	for (int i = 0; i < 4; i++) { /* the territory box is not drawn: the constellation view is dots */
		wlr_scene_node_set_enabled(&s->frame[i]->node, false);
	}
	int lit = server->hover_star == s;
	if (lit != s->dot_lit) { /* the pixels are redrawn only when the colour changes */
		static const float white[3] = {1, 1, 1};
		struct wlr_buffer *star = star_make(STAR_DOT, lit ? white : s->color);
		wlr_scene_buffer_set_buffer(s->dot, star);
		wlr_buffer_drop(star);
		s->dot_lit = lit;
	}
	wlr_scene_node_set_position(&s->dot->node, cx - STAR_DOT / 2, cy - STAR_DOT / 2);
}

/* Make a star at a world position. Its color follows its creation order. */
struct star *star_create_at(struct tinywl_server *server, const char *name,
		double cx, double cy) {
	static const float palette[6][3] = {
		{0.95f, 0.60f, 0.90f}, {0.55f, 0.80f, 0.95f}, {0.98f, 0.85f, 0.50f},
		{0.60f, 0.92f, 0.70f}, {0.85f, 0.65f, 0.98f}, {0.98f, 0.65f, 0.55f},
	};
	int n = wl_list_length(&server->stars);
	struct star *s = calloc(1, sizeof(*s));
	snprintf(s->name, sizeof(s->name), "%s", name);
	s->cx = cx;
	s->cy = cy;
	memcpy(s->color, palette[n % 6], sizeof(float) * 3);
	s->marker = wlr_scene_tree_create(server->canvas);
	float none[4] = {0};
	for (int i = 0; i < 4; i++) {
		s->frame[i] = wlr_scene_rect_create(s->marker, 0, 0, none);
	}
	s->dot = wlr_scene_buffer_create(s->marker, NULL);
	s->dot_lit = -1; /* no pixels yet */
	wl_list_insert(server->stars.prev, &s->link);
	layout_star(server, s);
	return s;
}


/* The first free slot of the 3-column grid. */
int grid_slot(struct tinywl_server *server, double *cx, double *cy) {
	int slot = 0;
	for (;; slot++) {
		*cx = STAR_W / 2.0 + (slot % 3) * STAR_DX;
		*cy = STAR_H / 2.0 + (slot / 3) * STAR_DY;
		if (!star_at(server, *cx, *cy)) {
			return slot;
		}
	}
}

/* A name no star has yet: "star N" for the first N that is free. */
void star_new_name(struct tinywl_server *server, char name[32]) {
	for (int n = 0;; n++) {
		snprintf(name, 32, "star %d", n);
		struct star *s;
		bool taken = false;
		wl_list_for_each(s, &server->stars, link) {
			taken |= strcmp(s->name, name) == 0;
		}
		if (!taken) {
			return;
		}
	}
}

/* Make a new star in the first free slot of the grid. */
struct star *star_create(struct tinywl_server *server) {
	double cx, cy;
	int slot = grid_slot(server, &cx, &cy);
	char name[32];
	snprintf(name, sizeof(name), "star %d", slot);
	return star_create_at(server, name, cx, cy);
}

/* Which star's territory contains this world point, if any. */
struct star *star_at(struct tinywl_server *server, double wx, double wy) {
	struct star *s;
	wl_list_for_each(s, &server->stars, link) {
		if (fabs(wx - s->cx) <= STAR_W / 2.0 && fabs(wy - s->cy) <= STAR_H / 2.0) {
			return s;
		}
	}
	return NULL;
}

/* The current star follows the camera: whichever star's territory is under the
 * screen center. In empty space between stars it stays as it was. */
void update_current_star(struct tinywl_output *o) {
	double hx, hy;
	output_half(o, &hx, &hy);
	struct star *st = star_at(o->server, (hx + o->cam.x) / o->cam.zoom, (hy + o->cam.y) / o->cam.zoom);
	if (st && st != o->current_star) {
		o->current_star = st;
		wlr_log(WLR_INFO, "seiza: now in %s", st->name);
		publish_state(o->server);
	}
}

/* SEIZA limits. Past ~2x the stretched pixels turn grainy, below ~0.25x
 * windows become unreadable specks. Window sizes are in world units. */
#define ZOOM_MIN 0.25
#define ZOOM_MAX 2.0

/* SEIZA zoom. wlroots has no "scale this subtree", so each surface buffer is
 * drawn at a scaled size. wlroots resets that size on every client commit, so
 * this is re-applied from xdg_toplevel_commit.
 * shortcut: subsurface/popup buffers get scaled but not their offsets, and a
 * nonzero xdg geometry offset (CSD shadows) is not scaled either; fix when a
 * real app needs it. */
struct scale_arg {
	double z;
	int radius;
	float opacity;
	struct wlr_surface *root; /* an xdg window's main surface: layout_toplevel clips it to the window geometry */
	struct wlr_box geo;
	int bx, by; /* where the root buffer goes, from its surface tree: the geometry corner plus the cut-off part, scaled */
};

/* How far along its open animation a window is: 0 at the start, 1 at the end, past 1 while it bounces (the end clears open_t0). */
static float open_alpha(struct tinywl_toplevel *tl) {
	if (tl->open_t0 == 0) {
		return 1.0f;
	}
	double p = (mono_s() - tl->open_t0) / tl->server->motion.open_secs;
	if (p >= 1.0) {
		tl->open_t0 = 0;
		return 1.0f;
	}
	return (float)motion_bezier(tl->server->motion.open_c, p); /* may pass 1.0: the window overshoots */
}

/* How far the sliding scratch terminal is pulled up: 0 = in its place, 1 = gone above the screen. */
static double drop_amount(struct tinywl_toplevel *tl) {
	if (tl->drop_t0 == 0) {
		return 0;
	}
	const struct motion *m = &tl->server->motion;
	double p = (mono_s() - tl->drop_t0) / (tl->hidden ? m->close_secs : m->open_secs);
	if (p >= 1.0) {
		tl->drop_t0 = 0;
		return tl->hidden ? 1 : 0;
	}
	double e = fmin(1.0, motion_bezier(tl->hidden ? m->close_c : m->open_c, p)); /* no bounce: it would leave a gap above */
	return tl->hidden ? e : 1 - e;
}

#define STRIP_SECS 0.3

/* How far a strip column still is from its place, in world units. */
double slide_left(struct tinywl_toplevel *tl) {
	if (tl->slide_t0 == 0) {
		return 0;
	}
	double left = 1 - (mono_s() - tl->slide_t0) / STRIP_SECS;
	if (left <= 0) {
		tl->slide_t0 = 0;
		return 0;
	}
	return tl->slide_dx * left * left * left; /* ease out: quick to answer, soft to land */
}

static void scale_buffer(struct wlr_scene_buffer *sb, int sx, int sy, void *data) {
	struct scale_arg *arg = data;
	double z = arg->z;
	struct wlr_scene_surface *ss = wlr_scene_surface_try_from_buffer(sb);
	if (!ss) {
		return;
	}
	/* The unscaled size wlroots itself uses (surface.c: surface_reconfigure): the surface size,
	 * or the window geometry for an xdg main surface (its CSD shadow is clipped away). */
	int w = ss->surface->current.width, h = ss->surface->current.height;
	if (ss->surface == arg->root && arg->geo.width > 0 && arg->geo.height > 0) {
		w = arg->geo.width;
		h = arg->geo.height;
	}
	if (w <= 0 || h <= 0) {
		return;
	}
	wlr_scene_buffer_set_dest_size(sb, fmax(1, lround(w * z)), fmax(1, lround(h * z)));
	if (ss->surface == arg->root) { /* wlroots seats a cropped buffer at the crop's unscaled offset; the picture is scaled */
		wlr_scene_node_set_position(&sb->node, arg->bx, arg->by);
	}
	wlr_scene_buffer_set_corner_radius(sb, arg->radius);
	wlr_scene_buffer_set_opacity(sb, arg->opacity);
}

/* True if any part of `r` (layout coordinates) lies on an output other than `home`. */
static bool hits_other_output(const struct tinywl_output *home, const struct cbox *r) {
	struct tinywl_output *o;
	wl_list_for_each(o, &home->server->outputs, link) {
		struct wlr_box b;
		struct cbox ob, hit;
		output_box(o, &b);
		ob = (struct cbox){b.x, b.y, b.width, b.height};
		if (o != home && cbox_clip(r, &ob, &hit)) {
			return true;
		}
	}
	return false;
}

/* The window `tl` goes to output `to` and stays where it is on screen: its world position is recomputed through the
 * new camera. Its star becomes the one under its centre, else the one `to` looks at. */
void toplevel_rehome(struct tinywl_toplevel *tl, struct tinywl_output *to) {
	struct tinywl_server *server = tl->server;
	struct tinywl_output *from = tl->home;
	if (!to || to == from) {
		return;
	}
	if (from) {
		struct wlr_box fb, tb;
		output_box(from, &fb);
		output_box(to, &tb);
		cam_rehome(&from->cam, fb.x, fb.y, &to->cam, tb.x, tb.y, &tl->wx, &tl->wy);
		cam_rehome(&from->cam, fb.x, fb.y, &to->cam, tb.x, tb.y, &tl->saved_wx, &tl->saved_wy);
		if (server->grabbed_toplevel == tl) { /* the grab offset is in world units: scale it with the zoom */
			server->grab_x *= from->cam.zoom / to->cam.zoom;
			server->grab_y *= from->cam.zoom / to->cam.zoom;
		}
	}
	tl->home = to;
	struct wlr_box g = tl_geometry(tl);
	struct star *s = star_at(server, tl->wx + g.width / 2.0, tl->wy + g.height / 2.0);
	struct star *old = tl->star;
	tl->star = s ? s : to->current_star ? to->current_star : tl->star;
	if (old != tl->star) {
		tile_star(server, old); /* the windows it left behind close the gap */
	}
	relayout_all(server);
}

void toplevel_follow_output(struct tinywl_toplevel *tl) {
	if (!tl->home) {
		return;
	}
	struct wlr_box g = tl_geometry(tl), hb;
	output_box(tl->home, &hb);
	double lx, ly;
	cam_to_layout(&tl->home->cam, hb.x, hb.y, tl->wx + g.width / 2.0, tl->wy + g.height / 2.0, &lx, &ly);
	toplevel_rehome(tl, output_at(tl->server, lx, ly));
}

/* Put one window where world + camera + zoom say it should be, and show only what lies on its home output. */
void layout_toplevel(struct tinywl_toplevel *tl) {
	float alpha = open_alpha(tl);
	tl->faded = 1.0f - alpha;
	double drop = drop_amount(tl); /* before the check: this is what ends a slide */
	double slide = slide_left(tl);
	bool column = tl->star && tl->star->strip && !tl->mode && !tl_scratch(tl);
	double drag = column ? tl->star->strip_drag : 0;
	/* an off-strip column is still drawn while it is sliding or being swiped */
	if (!tl->home || (tl->offstrip && !tl->slide_t0 && !drag) || (tl->hidden && !tl->drop_t0)) { /* no output at all, or put away: nothing to draw */
		tl->shot = (struct wlr_box){0};
		wlr_scene_node_set_enabled(&tl->scene_tree->node, false);
		return;
	}
	double z = tl->home->cam.zoom, pz = z * (1 - OPEN_POPIN * tl->faded); /* pz: zoom while popping in */
	struct wlr_box ob;
	output_box(tl->home, &ob);
	int offx = lround(ob.x - tl->home->cam.x), offy = lround(ob.y - tl->home->cam.y); /* where the world's origin is in the layout */
	/* The constellation view shows no windows, and a window that is not on screen (an X11 program's
	 * helper windows exist long before, or without ever, being shown) gets no frame either. */
	struct wlr_surface *surface = tl_surface(tl);
	bool shown = surface && surface->mapped && !tl->home->overview;
	struct wlr_box geo = tl_geometry(tl); /* the smaller window keeps its centre */
	int px = offx + lround((tl->wx + (column ? tl->strip_off : 0) + drag + slide) * z + (z - pz) * geo.width / 2), py = offy + lround(tl->wy * z + (z - pz) * geo.height / 2);
	py -= lround(drop * (py - ob.y + geo.height * pz + BORDER_W + GLOW_REACH));
	/* Where the window's geometry is in the layout, and how much of it is on its home output. */
	struct cbox win = {px, py, lround(geo.width * pz), lround(geo.height * pz)}, home_box = {ob.x, ob.y, ob.width, ob.height}, vis;
	bool inside = cbox_clip(&win, &home_box, &vis);
	struct wlr_box crop = geo; /* the part of the surface that is drawn, in surface coordinates */
	if (inside && !tl->xsurface) {
		int cx1 = geo.width, cy1 = geo.height;
		/* Cut inwards, so that a rounding error can never put a pixel on the neighbouring monitor. */
		int cx0 = vis.x == win.x ? 0 : (int)ceil((vis.x - px) / pz);
		int cy0 = vis.y == win.y ? 0 : (int)ceil((vis.y - py) / pz);
		cx1 = vis.x + vis.w == win.x + win.w ? geo.width : (int)floor((vis.x + vis.w - px) / pz);
		cy1 = vis.y + vis.h == win.y + win.h ? geo.height : (int)floor((vis.y + vis.h - py) / pz);
		inside = cx1 > cx0 && cy1 > cy0;
		crop = (struct wlr_box){geo.x + cx0, geo.y + cy0, cx1 - cx0, cy1 - cy0};
	}
	int bloom = BORDER_W + GLOW_REACH; /* the glow reaches this far past the window */
	struct cbox glow_box = {win.x - bloom, win.y - bloom, win.w + 2 * bloom, win.h + 2 * bloom};
	bool near_other = hits_other_output(tl->home, &glow_box);
	/* shortcut: an X11 window cannot be cropped, so it goes while any of it would show on another monitor; upgrade if X11 programs need to straddle the seam. */
	bool on_screen = shown && inside && !(tl->xsurface && hits_other_output(tl->home, &win));
	wlr_scene_node_set_enabled(&tl->scene_tree->node, on_screen);
	tl->shot = on_screen ? (struct wlr_box){vis.x, vis.y, vis.w, vis.h} : (struct wlr_box){0}; /* for `seiza window-rects` */
	if (!tl->xsurface) {
		/* Cuts off a CSD shadow margin, and what is past the output. Not on scene_tree: popups hang off
		 * it too, and the clip would cut the menus. */
		wlr_scene_subsurface_tree_set_clip(tl->own_surfaces, &crop);
	}
	wlr_scene_node_set_position(&tl->scene_tree->node, px, py); /* the clip only crops: the geometry's corner stays at the node */
	tl->view = (struct fview){{ob.x - px, ob.y - py, ob.width, ob.height}, near_other};
	if (tl->xsurface && surface && surface->mapped && tl->xsurface->width && tl->xsurface->height &&
			(tl->xsurface->x != 0 || tl->xsurface->y != 0)) {
		/* Every X11 window sits at X position (0,0), whatever its place on our canvas: X only delivers
		 * the pointer to a window inside its own screen (the size of the output), and the canvas is far
		 * bigger than that. Which window gets the pointer follows Wayland pointer focus, not X geometry. */
		wlr_xwayland_surface_configure(tl->xsurface, 0, 0, tl->xsurface->width, tl->xsurface->height);
	}
	struct scale_arg arg = {pz, tl->mode ? 0 : lround(WIN_RADIUS * pz), fminf(1.0f, fmaxf(0.0f, alpha)) * (tl->mode == 2 ? 1.0f : FRAME.opacity / 100.0f), /* a fullscreen game or video stays solid */
		tl->xsurface ? NULL : surface, crop, /* maximized windows have square corners */
		geo.x + lround((crop.x - geo.x) * pz), geo.y + lround((crop.y - geo.y) * pz)};
	wlr_scene_node_for_each_buffer(&tl->scene_tree->node, scale_buffer, &arg);
	update_border(tl);
}

void layout_unmanaged(struct xunmanaged *u) {
	if (!u->home) {
		wlr_scene_node_set_enabled(&u->tree->node, false);
		return;
	}
	double z = u->home->cam.zoom;
	struct wlr_box ob;
	output_box(u->home, &ob);
	int ux = lround(ob.x - u->home->cam.x) + lround((u->ax + u->xs->x) * z), uy = lround(ob.y - u->home->cam.y) + lround((u->ay + u->xs->y) * z);
	struct cbox box = {ux, uy, lround(u->xs->width * z), lround(u->xs->height * z)};
	/* shortcut: a menu or tooltip cannot be cropped: it goes while any of it would show on another monitor */
	wlr_scene_node_set_enabled(&u->tree->node, !hits_other_output(u->home, &box));
	wlr_scene_node_set_position(&u->tree->node, ux, uy);
	struct scale_arg arg = {z, 0, 1.0f};
	wlr_scene_node_for_each_buffer(&u->tree->node, scale_buffer, &arg);
}

/* Each screen centre may stray one screen width/height outside the stars' bounding box. */
static void clamp_camera(struct tinywl_server *server, struct tinywl_output *o) {
	if (wl_list_empty(&server->stars)) {
		return;
	}
	double x0 = 1e18, y0 = 1e18, x1 = -1e18, y1 = -1e18, sx, sy;
	struct star *st;
	wl_list_for_each(st, &server->stars, link) {
		x0 = fmin(x0, st->cx - STAR_W / 2.0); x1 = fmax(x1, st->cx + STAR_W / 2.0);
		y0 = fmin(y0, st->cy - STAR_H / 2.0); y1 = fmax(y1, st->cy + STAR_H / 2.0);
	}
	output_half(o, &sx, &sy);
	double z = o->cam.zoom;
	o->cam.x = fmin(fmax(o->cam.x, (x0 - 2 * sx / z) * z - sx), (x1 + 2 * sx / z) * z - sx);
	o->cam.y = fmin(fmax(o->cam.y, (y0 - 2 * sy / z) * z - sy), (y1 + 2 * sy / z) * z - sy);
}

/* Re-place every window (and the star markers) through the camera of its output; call after a camera or zoom changes. */
void relayout_all(struct tinywl_server *server) {
	if (!server->cursor) {
		return; /* shutting down: the outputs go after the scene, so there is nothing left to place */
	}
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		clamp_camera(server, o);
	}
	wlr_scene_node_set_position(&server->canvas->node, 0, 0);
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->toplevels, link) {
		layout_toplevel(tl);
	}
	struct star *s;
	wl_list_for_each(s, &server->stars, link) {
		layout_star(server, s);
	}
	struct xunmanaged *um;
	wl_list_for_each(um, &server->unmanaged, link) {
		layout_unmanaged(um);
	}
	publish_state(server);
}


/* Multiply the zoom by `factor`, keeping the world point under the cursor
 * fixed on screen (so it zooms toward the pointer, like a map). */
void zoom_at(struct tinywl_output *o, double factor) {
	if (!o || o->overview) {
		return; /* the overview has its own fixed fit; leave it with Super+O */
	}
	struct tinywl_server *server = o->server;
	anim_cancel(o);
	double z = fmin(ZOOM_MAX, fmax(ZOOM_MIN, o->cam.zoom * factor));
	factor = z / o->cam.zoom;
	struct wlr_box ob;
	output_box(o, &ob);
	double cx = server->cursor->x - ob.x, cy = server->cursor->y - ob.y; /* the cursor on this output */
	o->cam.x = (cx + o->cam.x) * factor - cx;
	o->cam.y = (cy + o->cam.y) * factor - cy;
	o->cam.zoom = z;
	relayout_all(server);
}

bool main_mod_held(struct tinywl_server *server) {
	struct wlr_keyboard *kb = wlr_seat_get_keyboard(server->seat);
	return kb && (wlr_keyboard_get_modifiers(kb) & WLR_MODIFIER_LOGO);
}

bool tl_scratch(const struct tinywl_toplevel *tl) {
	const char *app = tl->xsurface ? tl->xsurface->class : tl->xdg_toplevel ? tl->xdg_toplevel->app_id : NULL;
	return app && !strcmp(app, "seiza-scratch");
}

/* Full width of the usable area of the output in use and 45% of its height, at the top of what is on screen there. */
void scratch_place(struct tinywl_toplevel *tl) {
	struct tinywl_output *o = active_output(tl->server);
	if (!o) {
		return;
	}
	if (tl->mode) {
		toplevel_set_mode(tl, 0);
	}
	struct wlr_box u = o->usable, f = o->full;
	struct camera cam = o->cam;
	if (o->anim.on) { /* mid-glide: where the camera will be, not where it is */
		double sx, sy;
		output_half(o, &sx, &sy);
		cam = (struct camera){o->anim.cx1 * o->anim.z1 - sx, o->anim.cy1 * o->anim.z1 - sy, o->anim.z1};
	}
	double z = cam.zoom;
	tl->hidden = false;
	tl->home = o;
	tl->star = o->current_star ? o->current_star : tl->star;
	tl->wx = (cam.x + u.x - f.x) / z;
	tl->wy = (cam.y + u.y - f.y) / z;
	tl_set_size(tl, u.width / z, u.height * 0.45 / z);
	tl->open_t0 = 0; /* it slides in instead of popping */
	if (!tl->server->motion.reduce) {
		tl->drop_t0 = mono_s();
		frames_all(tl->server);
	}
	layout_toplevel(tl);
}

void focus_toplevel(struct tinywl_toplevel *toplevel) {
	/* Note: this function only deals with keyboard focus. */
	if (toplevel == NULL || toplevel->hidden || toplevel->server->locked) {
		return;
	}
	struct tinywl_server *server = toplevel->server;
	struct wlr_seat *seat = server->seat;
	struct wlr_surface *prev_surface = seat->keyboard_state.focused_surface;
	struct wlr_surface *surface = tl_surface(toplevel);
	if (!surface || prev_surface == surface) {
		/* Don't re-focus an already focused surface. */
		return;
	}
	if (prev_surface) {
		/*
		 * Deactivate the previously focused surface. This lets the client know
		 * it no longer has focus and the client will repaint accordingly, e.g.
		 * stop displaying a caret.
		 */
		surface_deactivate(prev_surface);
	}
	struct wlr_keyboard *keyboard = wlr_seat_get_keyboard(seat);
	/* Move the toplevel to the front */
	wlr_scene_node_raise_to_top(&toplevel->scene_tree->node);
	wlr_scene_node_raise_to_top(&server->xtop->node); /* X11 menus stay above the windows */
	wl_list_remove(&toplevel->link);
	wl_list_insert(&server->toplevels, &toplevel->link);
	/* Activate the new surface */
	tl_activate(toplevel, true);
	if (toplevel->xsurface) { /* X keeps its own stacking order: keep it the same as ours */
		wlr_xwayland_surface_restack(toplevel->xsurface, NULL, XCB_STACK_MODE_ABOVE);
	}
	/*
	 * Tell the seat to have the keyboard enter this surface. wlroots will keep
	 * track of this and automatically send key events to the appropriate
	 * clients without additional work on your part.
	 */
	if (keyboard != NULL) {
		wlr_seat_keyboard_notify_enter(seat, surface,
			keyboard->keycodes, keyboard->num_keycodes, &keyboard->modifiers);
	}
	/* SEIZA: recolor every frame now that focus moved. */
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->toplevels, link) {
		update_border(tl);
	}
	ftl_sync_all(server);
	if (toplevel->star && toplevel->star->strip) {
		tile_star(server, toplevel->star); /* scroll it into view */
	}
}

void keyboard_handle_modifiers(
		struct wl_listener *listener, void *data) {
	/* This event is raised when a modifier key, such as shift or alt, is
	 * pressed. We simply communicate this to the client. */
	struct tinywl_keyboard *keyboard =
		wl_container_of(listener, keyboard, modifiers);
	/*
	 * A seat can only have one keyboard, but this is a limitation of the
	 * Wayland protocol - not wlroots. We assign all connected keyboards to the
	 * same seat. You can swap out the underlying wlr_keyboard like this and
	 * wlr_seat handles this transparently.
	 */
	wlr_seat_set_keyboard(keyboard->server->seat, keyboard->wlr_keyboard);
	/* Send modifiers to the client. */
	wlr_seat_keyboard_notify_modifiers(keyboard->server->seat,
		&keyboard->wlr_keyboard->modifiers);
	publish_state(keyboard->server); /* the layout may be the thing that changed; repeats are dropped */
}

/* Sends stderr (ours and every program we spawn) to <state dir>/seiza/seiza.log, keeping the
 * previous run as seiza.log.old. SEIZA_LOG=stderr opts out. Failure leaves stderr untouched. */
static void log_to_file(void) {
	const char *opt = getenv("SEIZA_LOG");
	if (opt && !strcmp(opt, "stderr")) {
		return;
	}
	const char *state = getenv("XDG_STATE_HOME"), *home = getenv("HOME");
	char dir[512], path[600], old[610];
	if (state && state[0]) {
		snprintf(dir, sizeof dir, "%s/seiza", state);
	} else if (home && home[0]) {
		snprintf(dir, sizeof dir, "%s/.local/state/seiza", home);
	} else {
		return;
	}
	char parent[512];
	snprintf(parent, sizeof parent, "%s", dir);
	char *slash = strrchr(parent, '/');
	if (slash) {
		*slash = 0;
		mkdir(parent, 0755); /* shortcut: only the last two levels are created */
	}
	mkdir(dir, 0755);
	snprintf(path, sizeof path, "%s/seiza.log", dir);
	snprintf(old, sizeof old, "%s.old", path);
	rename(path, old);
	if (freopen(path, "w", stderr)) {
		setvbuf(stderr, NULL, _IOLBF, 0);
	}
}

static void server_new_shortcuts_inhibitor(struct wl_listener *listener, void *data) {
	wlr_keyboard_shortcuts_inhibitor_v1_activate(data); /* every request is granted; it only holds while focused */
}

/* The satellites and seiza-conf are started by name: find them next to this binary when the PATH a display manager
 * gave us lacks that directory. Appended, so nothing already on the PATH is overruled. */
static void path_add_own_dir(void) {
	char self[PATH_MAX];
	ssize_t n = readlink("/proc/self/exe", self, sizeof(self) - 1);
	if (n <= 0) {
		return;
	}
	self[n] = '\0';
	char *slash = strrchr(self, '/');
	if (!slash) {
		return;
	}
	*slash = '\0';
	const char *path = getenv("PATH") ? getenv("PATH") : "/usr/local/bin:/usr/bin";
	size_t len = strlen(self);
	for (const char *p = path; p; p = strchr(p, ':') ? strchr(p, ':') + 1 : NULL) {
		if (!strncmp(p, self, len) && (p[len] == ':' || p[len] == '\0')) {
			return;
		}
	}
	char *joined = malloc(strlen(path) + len + 2);
	if (joined) {
		sprintf(joined, "%s:%s", path, self);
		setenv("PATH", joined, 1);
		free(joined);
	}
}

int main(int argc, char *argv[]) {
	path_add_own_dir();
	/* `seiza validate` checks ~/.config/seiza/seiza.kdl; it needs no running compositor. */
	if (argc == 2 && !strcmp(argv[1], "validate")) {
		execlp("seiza-conf", "seiza-conf", "check", (char *)NULL);
		perror("seiza-conf (is it installed? make install)");
		return 127;
	}
	/* `seiza doctor` lists missing optional programs; it needs no running compositor either. */
	if (argc == 2 && !strcmp(argv[1], "doctor")) {
		execlp("seiza-doctor", "seiza-doctor", (char *)NULL);
		perror("seiza-doctor (is it installed? make install)");
		return 127;
	}
	/* `seiza report` writes a file to send with a bug report; also without a running compositor. */
	if (argc == 2 && !strcmp(argv[1], "report")) {
		execlp("seiza-report", "seiza-report", (char *)NULL);
		perror("seiza-report (is it installed? make install)");
		return 127;
	}
	/* `seizactl <command>` (a link to this binary) is the same as `seiza <command>`. */
	const char *prog = strrchr(argv[0], '/');
	if (!strcmp(prog ? prog + 1 : argv[0], "seizactl")) {
		if (argc < 2) {
			fprintf(stderr, "usage: seizactl <command> [args]   (seizactl help lists the commands)\n");
			return 2;
		}
		return ipc_client(argc, argv);
	}
	/* `seiza <command>` from a shell talks to the running compositor. */
	if (argc > 1 && argv[1][0] != '-') {
		return ipc_client(argc, argv);
	}
	log_to_file();
	wlr_log_init(WLR_INFO, NULL); /* DEBUG logs two lines for every refused tearing flip: hundreds of MB while gaming */
	char *startup_cmd = NULL;

	int c;
	while ((c = getopt(argc, argv, "s:h")) != -1) {
		switch (c) {
		case 's':
			startup_cmd = optarg;
			break;
		default:
			printf("Usage: %s [-s startup command]\n", argv[0]);
			return 0;
		}
	}
	if (optind < argc) {
		printf("Usage: %s [-s startup command]\n", argv[0]);
		return 0;
	}

	struct tinywl_server server = {0};
	/* The Wayland display is managed by libwayland. It handles accepting
	 * clients from the Unix socket, managing Wayland globals, and so on. */
	server.wl_display = wl_display_create();
	/* The backend is a wlroots feature which abstracts the underlying input and
	 * output hardware. The autocreate option will choose the most suitable
	 * backend based on the current environment, such as opening an X11 window
	 * if an X11 server is running. */
	server.backend = wlr_backend_autocreate(wl_display_get_event_loop(server.wl_display), &server.session);
	if (server.backend == NULL) {
		wlr_log(WLR_ERROR, "failed to create wlr_backend");
		return 1;
	}

	/* Autocreates a renderer, either Pixman, GLES2 or Vulkan for us. The user
	 * can also specify a renderer using the WLR_RENDERER env var.
	 * The renderer is responsible for defining the various pixel formats it
	 * supports for shared memory, this configures that for clients. */
	server.renderer = fx_renderer_create(server.backend);
	if (server.renderer == NULL) {
		wlr_log(WLR_ERROR, "failed to create wlr_renderer");
		return 1;
	}

	wlr_renderer_init_wl_display(server.renderer, server.wl_display);

	/* Autocreates an allocator for us.
	 * The allocator is the bridge between the renderer and the backend. It
	 * handles the buffer creation, allowing wlroots to render onto the
	 * screen */
	server.allocator = wlr_allocator_autocreate(server.backend,
		server.renderer);
	if (server.allocator == NULL) {
		wlr_log(WLR_ERROR, "failed to create wlr_allocator");
		return 1;
	}

	/* This creates some hands-off wlroots interfaces. The compositor is
	 * necessary for clients to allocate surfaces, the subcompositor allows to
	 * assign the role of subsurfaces to surfaces and the data device manager
	 * handles the clipboard. Each of these wlroots interfaces has room for you
	 * to dig your fingers in and play with their behavior if you want. Note that
	 * the clients cannot set the selection directly without compositor approval,
	 * see the handling of the request_set_selection event below.*/
	struct wlr_compositor *compositor = wlr_compositor_create(server.wl_display, 5, server.renderer);
	wlr_subcompositor_create(server.wl_display);
	wlr_data_device_manager_create(server.wl_display);
	wlr_primary_selection_v1_device_manager_create(server.wl_display); /* SEIZA: middle-click paste */
	wlr_data_control_manager_v1_create(server.wl_display); /* SEIZA: lets wl-paste --watch see the clipboard (make clipboard) */
	/* SEIZA: screenshots (grim) and screen sharing (portals) */
	wlr_screencopy_manager_v1_create(server.wl_display);
	server.ftl_mgr = wlr_foreign_toplevel_manager_v1_create(server.wl_display);
	server.relative_pointer = wlr_relative_pointer_manager_v1_create(server.wl_display);
	server.constraints = wlr_pointer_constraints_v1_create(server.wl_display);
	server.new_constraint.notify = server_new_constraint;
	wl_signal_add(&server.constraints->events.new_constraint, &server.new_constraint);
	wlr_ext_output_image_capture_source_manager_v1_create(server.wl_display, 1);
	wlr_ext_image_copy_capture_manager_v1_create(server.wl_display, 1);

	/* Creates an output layout, which a wlroots utility for working with an
	 * arrangement of screens in a physical layout. */
	server.output_layout = wlr_output_layout_create(server.wl_display);

	/* Configure a listener to be notified when new outputs are available on the
	 * backend. */
	wl_list_init(&server.outputs);
	server.new_output.notify = server_new_output;
	wl_signal_add(&server.backend->events.new_output, &server.new_output);

	/* Create a scene graph. This is a wlroots abstraction that handles all
	 * rendering and damage tracking. All the compositor author needs to do
	 * is add things that should be rendered to the scene graph at the proper
	 * positions and then call wlr_scene_output_commit() to render a frame if
	 * necessary.
	 */
	server.scene = wlr_scene_create();
	server.scene_layout = wlr_scene_attach_output_layout(server.scene, server.output_layout);
	server.layers[0] = wlr_scene_tree_create(&server.scene->tree);
	server.layers[1] = wlr_scene_tree_create(&server.scene->tree);
	server.canvas = wlr_scene_tree_create(&server.scene->tree);
	server.xtop = wlr_scene_tree_create(server.canvas);
	wl_list_init(&server.unmanaged);
	server.layers[2] = wlr_scene_tree_create(&server.scene->tree);
	server.layers[3] = wlr_scene_tree_create(&server.scene->tree);
	server.drag_icons = wlr_scene_tree_create(&server.scene->tree); /* above the panels, under the lock */
	server.lock_tree = wlr_scene_tree_create(&server.scene->tree);
	server.corner_tree = wlr_scene_tree_create(&server.scene->tree);
	server.idle_inhibit = wlr_idle_inhibit_v1_create(server.wl_display);
	wlr_presentation_create(server.wl_display, server.backend, 2); /* the scene reports when frames were shown */
	server.tearing = wlr_tearing_control_manager_v1_create(server.wl_display, 1);
	server.idle_notifier = wlr_idle_notifier_v1_create(server.wl_display);
	output_power_init(&server);
	wlr_single_pixel_buffer_manager_v1_create(server.wl_display);
	struct wlr_xdg_foreign_registry *foreign = wlr_xdg_foreign_registry_create(server.wl_display); /* a portal dialog attaches to the window that asked */
	wlr_xdg_foreign_v1_create(server.wl_display, foreign);
	wlr_xdg_foreign_v2_create(server.wl_display, foreign);
	server.dim_rect = wlr_scene_rect_create(server.corner_tree, 1, 1, (float[4]){0, 0, 0, 0.6f});
	wlr_scene_node_set_enabled(&server.dim_rect->node, false);
	wl_list_init(&server.layer_surfaces);
	wl_list_init(&server.stars);
	wl_list_init(&server.ghosts);
	/* Start in star 0: its territory is centered so the default camera
	 * (0,0) already looks at it on a 1920x1080 screen. */
	persist_startup(&server);
	/* the starter seiza.kdl; without it everything still works. Status 3: it was just created, a first start */
	int init = system("timeout 2 seiza-conf init");
	bool first_start = WIFEXITED(init) && WEXITSTATUS(init) == 3;
	if (init && !first_start) {
		wlr_log(WLR_INFO, "seiza: could not write a starter seiza.kdl");
	}
	keyboard_cfg_load(&server);
	input_cfg_load(&server);
	screen_cfg_load(&server);
	keys_load(&server);
	rules_load(&server);
	tile_load(&server);
	g_last_input_ms = now_ms();
	g_idle_timer = wl_event_loop_add_timer(wl_display_get_event_loop(server.wl_display), idle_tick, &server);
	g_night_timer = wl_event_loop_add_timer(wl_display_get_event_loop(server.wl_display), night_tick, &server);
	wl_event_source_timer_update(g_night_timer, 1000);
	frame_colors_load(&server);

	/* Set up xdg-shell version 3. The xdg-shell is a Wayland protocol which is
	 * used for application windows. For more detail on shells, refer to
	 * https://drewdevault.com/2018/07/29/Wayland-shells.html.
	 */
	wl_list_init(&server.toplevels);
	wl_list_init(&server.all_toplevels);
	server.xdg_shell = wlr_xdg_shell_create(server.wl_display, 3);
	/* XWayland, started when the first X11 program connects. The programs we launch inherit
	 * DISPLAY from here, so setting it is all they need to find it. */
	/* Read before XWayland sets DISPLAY below, or every session would look nested. */
	int real_session = !getenv("WAYLAND_DISPLAY") && !getenv("DISPLAY");
	server.xwayland = wlr_xwayland_create(server.wl_display, compositor, true);
	if (server.xwayland) {
		server.new_xwayland_surface.notify = server_new_xwayland_surface;
		wl_signal_add(&server.xwayland->events.new_surface, &server.new_xwayland_surface);
		server.xwayland_ready.notify = xwayland_ready;
		wl_signal_add(&server.xwayland->events.ready, &server.xwayland_ready);
		setenv("DISPLAY", server.xwayland->display_name, true);
	} else {
		wlr_log(WLR_ERROR, "seiza: could not set up XWayland: X11 programs will not run");
	}

	struct wlr_xdg_decoration_manager_v1 *deco = wlr_xdg_decoration_manager_v1_create(server.wl_display);
	static struct wl_listener new_deco = {.notify = server_new_decoration};
	wl_signal_add(&deco->events.new_toplevel_decoration, &new_deco);
	server.new_xdg_toplevel.notify = server_new_xdg_toplevel;
	wl_signal_add(&server.xdg_shell->events.new_toplevel, &server.new_xdg_toplevel);
	wlr_viewporter_create(server.wl_display);
	wlr_fractional_scale_manager_v1_create(server.wl_display, 1); /* the scene tells each surface its scale */
	wlr_xdg_output_manager_v1_create(server.wl_display, server.output_layout);
	outmgr_init(&server);
	server.shortcuts_inhibit = wlr_keyboard_shortcuts_inhibit_v1_create(server.wl_display);
	static struct wl_listener new_inhibitor = {.notify = server_new_shortcuts_inhibitor};
	wl_signal_add(&server.shortcuts_inhibit->events.new_inhibitor, &new_inhibitor);
	server.lock_mgr = wlr_session_lock_manager_v1_create(server.wl_display);
	server.new_lock.notify = server_new_lock;
	wl_signal_add(&server.lock_mgr->events.new_lock, &server.new_lock);
	server.layer_shell = wlr_layer_shell_v1_create(server.wl_display, 4);
	server.new_layer_surface.notify = server_new_layer_surface;
	wl_signal_add(&server.layer_shell->events.new_surface, &server.new_layer_surface);
	server.new_xdg_popup.notify = server_new_xdg_popup;
	wl_signal_add(&server.xdg_shell->events.new_popup, &server.new_xdg_popup);

	/*
	 * Creates a cursor, which is a wlroots utility for tracking the cursor
	 * image shown on screen.
	 */
	server.cursor = wlr_cursor_create();
	wlr_cursor_attach_output_layout(server.cursor, server.output_layout);

	/* Creates an xcursor manager, another wlroots utility which loads up
	 * Xcursor themes to source cursor images from and makes sure that cursor
	 * images are available at all scale factors on the screen (necessary for
	 * HiDPI support). */
	server.cursor_mgr = wlr_xcursor_manager_create(NULL, 24);

	/*
	 * wlr_cursor *only* displays an image on screen. It does not move around
	 * when the pointer moves. However, we can attach input devices to it, and
	 * it will generate aggregate events for all of them. In these events, we
	 * can choose how we want to process them, forwarding them to clients and
	 * moving the cursor around. More detail on this process is described in
	 * https://drewdevault.com/2018/07/17/Input-handling-in-wlroots.html.
	 *
	 * And more comments are sprinkled throughout the notify functions above.
	 */
	server.cursor_mode = TINYWL_CURSOR_PASSTHROUGH;
	server.cursor_motion.notify = server_cursor_motion;
	wl_signal_add(&server.cursor->events.motion, &server.cursor_motion);
	server.cursor_motion_absolute.notify = server_cursor_motion_absolute;
	wl_signal_add(&server.cursor->events.motion_absolute,
			&server.cursor_motion_absolute);
	server.cursor_button.notify = server_cursor_button;
	wl_signal_add(&server.cursor->events.button, &server.cursor_button);
	server.cursor_axis.notify = server_cursor_axis;
	wl_signal_add(&server.cursor->events.axis, &server.cursor_axis);
	server.cursor_frame.notify = server_cursor_frame;
	wl_signal_add(&server.cursor->events.frame, &server.cursor_frame);
	gestures_init(&server);

	/*
	 * Configures a seat, which is a single "seat" at which a user sits and
	 * operates the computer. This conceptually includes up to one keyboard,
	 * pointer, touch, and drawing tablet device. We also rig up a listener to
	 * let us know when new input devices are available on the backend.
	 */
	wl_list_init(&server.keyboards);
	wl_list_init(&server.pointers);
	server.new_virtual_keyboard.notify = server_new_virtual_keyboard;
	wl_signal_add(&wlr_virtual_keyboard_manager_v1_create(server.wl_display)->events.new_virtual_keyboard, &server.new_virtual_keyboard);
	server.new_virtual_pointer.notify = server_new_virtual_pointer;
	wl_signal_add(&wlr_virtual_pointer_manager_v1_create(server.wl_display)->events.new_virtual_pointer, &server.new_virtual_pointer);
	server.new_input.notify = server_new_input;
	wl_signal_add(&server.backend->events.new_input, &server.new_input);
	server.seat = wlr_seat_create(server.wl_display, "seat0");
	server.request_cursor.notify = seat_request_cursor;
	wl_signal_add(&server.seat->events.request_set_cursor,
			&server.request_cursor);
	struct wlr_cursor_shape_manager_v1 *shapes = wlr_cursor_shape_manager_v1_create(server.wl_display, 1);
	server.request_shape.notify = seat_request_shape;
	wl_signal_add(&shapes->events.request_set_shape, &server.request_shape);
	struct wlr_xdg_activation_v1 *activation = wlr_xdg_activation_v1_create(server.wl_display);
	server.request_activate.notify = seat_request_activate;
	wl_signal_add(&activation->events.request_activate, &server.request_activate);
	server.pointer_focus_change.notify = seat_pointer_focus_change;
	wl_signal_add(&server.seat->pointer_state.events.focus_change,
			&server.pointer_focus_change);
	server.request_set_selection.notify = seat_request_set_selection;
	wl_signal_add(&server.seat->events.request_set_selection,
			&server.request_set_selection);
	server.request_set_primary_selection.notify = seat_request_set_primary_selection;
	wl_signal_add(&server.seat->events.request_set_primary_selection, &server.request_set_primary_selection);
	server.request_start_drag.notify = seat_request_start_drag;
	wl_signal_add(&server.seat->events.request_start_drag, &server.request_start_drag);
	server.start_drag.notify = seat_start_drag;
	wl_signal_add(&server.seat->events.start_drag, &server.start_drag);

	/* Add a Unix socket to the Wayland display. */
	const char *socket = wl_display_add_socket_auto(server.wl_display);
	if (!socket) {
		wlr_backend_destroy(server.backend);
		return 1;
	}

	/* Start the backend. This will enumerate outputs and inputs, become the DRM
	 * master, etc */
	if (!wlr_backend_start(server.backend)) {
		wlr_backend_destroy(server.backend);
		wl_display_destroy(server.wl_display);
		return 1;
	}

	/* Set the WAYLAND_DISPLAY environment variable to our socket and run the
	 * startup command if requested. */
	setenv("WAYLAND_DISPLAY", socket, true);
	/* SEIZA: portals pick their backends by desktop name (portals/seiza-portals.conf).
	 * Only a real session publishes this to dbus/systemd: a nested one must not repoint the host's portals. */
	setenv("XDG_CURRENT_DESKTOP", "seiza", true);
	setenv("XDG_SESSION_TYPE", "wayland", true);
	g_env_ready = true;
	if (real_session && fork() == 0) {
		execlp("dbus-update-activation-environment", "dbus-update-activation-environment", "--systemd",
			"WAYLAND_DISPLAY", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE", (void *)NULL);
		_exit(1);
	}
	if (startup_cmd) {
		if (fork() == 0) {
			execl("/bin/sh", "/bin/sh", "-c", startup_cmd, (void *)NULL);
		}
	}
	/* Run the Wayland event loop. This does not return until you exit the
	 * compositor. Starting the backend rigged up all of the necessary event
	 * loop configuration to listen to libinput events, DRM events, generate
	 * frame events at the refresh rate, and so on. */
	wlr_log(WLR_INFO, "Running Wayland compositor on WAYLAND_DISPLAY=%s",
			socket);
	wl_event_loop_add_signal(wl_display_get_event_loop(server.wl_display), SIGCHLD, reap_children, NULL);
	ipc_serve(wl_display_get_event_loop(server.wl_display), &seiza_ops, &server);
	autostart(&server);
	if (first_start && server.session) { /* a real login, not a nested or headless run */
		op_spawn(&server, "seiza-help --welcome");
	}
	watch_config(&server);
	wl_display_run(server.wl_display);
	ipc_close();


	/* Once wl_display_run returns, we destroy all clients then shut down the
	 * server. */
	if (server.xwayland) {
		wl_list_remove(&server.new_xwayland_surface.link);
		wl_list_remove(&server.xwayland_ready.link);
		wlr_xwayland_destroy(server.xwayland);
	}
	wl_display_destroy_clients(server.wl_display);

	wl_list_remove(&server.new_xdg_toplevel.link);
	wl_list_remove(&server.new_xdg_popup.link);
	wl_list_remove(&server.new_layer_surface.link);
	wl_list_remove(&server.new_lock.link);
	wl_list_remove(&new_deco.link); /* wlroots asserts that no listener is left on the manager when the display goes */
	wl_list_remove(&new_inhibitor.link);
	wl_list_remove(&server.new_constraint.link);
	if (server.constraint) {
		wl_list_remove(&server.constraint_destroy.link);
	}

	wl_list_remove(&server.cursor_motion.link);
	wl_list_remove(&server.cursor_motion_absolute.link);
	wl_list_remove(&server.cursor_button.link);
	wl_list_remove(&server.cursor_axis.link);
	wl_list_remove(&server.cursor_frame.link);
	gestures_finish();

	wl_list_remove(&server.new_input.link);
	wl_list_remove(&server.new_virtual_keyboard.link);
	wl_list_remove(&server.new_virtual_pointer.link);
	wl_list_remove(&server.request_cursor.link);
	wl_list_remove(&server.request_shape.link);
	wl_list_remove(&server.request_activate.link);
	wl_list_remove(&server.pointer_focus_change.link);
	wl_list_remove(&server.request_set_selection.link);
	wl_list_remove(&server.request_set_primary_selection.link);
	wl_list_remove(&server.request_start_drag.link);
	wl_list_remove(&server.start_drag.link);

	wl_list_remove(&server.new_output.link);
	wl_list_remove(&server.output_power_set_mode.link);
	wl_list_remove(&server.outmgr_apply.link);
	wl_list_remove(&server.outmgr_test.link);

	/* The corner masks and closing windows hang off the scene; output_destroy (run by the backend below) must not free them twice. */
	struct tinywl_output *out;
	wl_list_for_each(out, &server.outputs, link) {
		ghosts_forget(out);
		for (int i = 0; i < 4; i++) {
			if (out->corner[i]) {
				wlr_scene_node_destroy(&out->corner[i]->node);
				out->corner[i] = NULL;
			}
		}
	}
	wlr_scene_node_destroy(&server.scene->tree.node);
	wlr_xcursor_manager_destroy(server.cursor_mgr);
	wlr_cursor_destroy(server.cursor);
	server.cursor = NULL; /* output_destroy, run below, must not arrange what is gone */
	wlr_allocator_destroy(server.allocator);
	wlr_renderer_destroy(server.renderer);
	wlr_backend_destroy(server.backend);
	wl_display_destroy(server.wl_display);
	return 0;
}
