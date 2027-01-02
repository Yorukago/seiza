/* SEIZA: outputs and the rounded screen corners. */
#include "seiza.h"

/* SEIZA rounded screen: four small black masks, one per corner, drawn above
 * everything. Each is an r x r antialiased quarter-circle bitmap; r is FRAME.screen (0 = square screen). */
struct corner_buf {
	struct wlr_buffer base;
	int r;
	uint32_t px[];
};

void corner_destroy(struct wlr_buffer *b) {
	struct corner_buf *cb = wl_container_of(b, cb, base);
	free(cb);
}

bool corner_begin(struct wlr_buffer *b, uint32_t flags, void **data, uint32_t *format, size_t *stride) {
	struct corner_buf *cb = wl_container_of(b, cb, base);
	if (flags & WLR_BUFFER_DATA_PTR_ACCESS_WRITE) {
		return false;
	}
	*data = cb->px;
	*format = DRM_FORMAT_ARGB8888;
	*stride = cb->r * 4;
	return true;
}

void corner_end(struct wlr_buffer *b) {}

static const struct wlr_buffer_impl corner_impl = {
	.destroy = corner_destroy,
	.begin_data_ptr_access = corner_begin,
	.end_data_ptr_access = corner_end,
};

struct wlr_buffer *corner_make(int r, bool flip_x, bool flip_y) {
	struct corner_buf *cb = calloc(1, sizeof(*cb) + sizeof(uint32_t) * r * r);
	cb->r = r;
	wlr_buffer_init(&cb->base, &corner_impl, r, r);
	for (int y = 0; y < r; y++) {
		for (int x = 0; x < r; x++) {
			int fx = flip_x ? r - 1 - x : x, fy = flip_y ? r - 1 - y : y;
			double d = hypot(fx + 0.5 - r, fy + 0.5 - r);
			double a = fmin(1.0, fmax(0.0, d - r + 0.5)); /* black outside the circle */
			cb->px[y * r + x] = (uint32_t)lround(a * 255.0) << 24; /* premultiplied black */
		}
	}
	return &cb->base;
}

/* An overview star: an antialiased four-point sparkle, size x size, in one colour. */
struct wlr_buffer *star_make(int size, const float color[3]) {
	struct corner_buf *cb = calloc(1, sizeof(*cb) + sizeof(uint32_t) * size * size);
	cb->r = size;
	wlr_buffer_init(&cb->base, &corner_impl, size, size);
	double half = size / 2.0;
	for (int y = 0; y < size; y++) {
		for (int x = 0; x < size; x++) {
			int in = 0;
			for (int s = 0; s < 16; s++) { /* 4x4 samples per pixel */
				double dx = fabs(x + (s % 4 + 0.5) / 4 - half) / half;
				double dy = fabs(y + (s / 4 + 0.5) / 4 - half) / half;
				in += pow(dx, 0.6) + pow(dy, 0.6) <= 1.0; /* below 1 the sides curve inwards */
			}
			double a = in / 16.0;
			uint32_t px = (uint32_t)lround(a * 255) << 24; /* premultiplied */
			for (int c = 0; c < 3; c++) {
				px |= (uint32_t)lround(color[c] * a * 255) << (16 - 8 * c);
			}
			cb->px[y * size + x] = px;
		}
	}
	return &cb->base;
}

/* Create the corners on first use, then (re)place them on this output's edges. */
void place_corners(struct tinywl_output *output) {
	struct tinywl_server *server = output->server;
	struct wlr_box box = {0};
	wlr_output_layout_get_box(server->output_layout, output->wlr_output, &box);
	int r = FRAME.screen;
	for (int i = 0; i < 4; i++) {
		if (output->corner[i] && output->corner_r != r) { /* the radius changed: rebuild */
			wlr_scene_node_destroy(&output->corner[i]->node);
			output->corner[i] = NULL;
		}
		if (!r) {
			continue;
		}
		if (!output->corner[i]) {
			struct wlr_buffer *b = corner_make(r, i & 1, i >> 1);
			output->corner[i] = wlr_scene_buffer_create(server->corner_tree, b);
			wlr_buffer_drop(b);
		}
		wlr_scene_node_set_position(&output->corner[i]->node,
			box.x + (i & 1 ? box.width - r : 0), box.y + (i >> 1 ? box.height - r : 0));
	}
	output->corner_r = r;
}

struct tinywl_output *primary_output(struct tinywl_server *server) {
	return wl_list_empty(&server->outputs) ? NULL : wl_container_of(server->outputs.next, (struct tinywl_output *)NULL, link);
}

void output_box(const struct tinywl_output *o, struct wlr_box *box) {
	*box = (struct wlr_box){0};
	wlr_output_layout_get_box(o->server->output_layout, o->wlr_output, box);
}

struct tinywl_output *output_at(struct tinywl_server *server, double lx, double ly) {
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		struct wlr_box b;
		output_box(o, &b);
		if (lx >= b.x && lx < b.x + b.width && ly >= b.y && ly < b.y + b.height) {
			return o;
		}
	}
	return NULL;
}

struct tinywl_output *active_output(struct tinywl_server *server) {
	struct tinywl_output *o = output_at(server, server->cursor->x, server->cursor->y);
	return o ? o : primary_output(server);
}

struct tinywl_output *overview_output(struct tinywl_server *server) {
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		if (o->overview) {
			return o;
		}
	}
	return NULL;
}

/* shortcut: 1920x1080 when the output has no size yet (a mode not committed), when headless outputs need none */
void output_half(const struct tinywl_output *o, double *hx, double *hy) {
	struct wlr_box b;
	output_box(o, &b);
	*hx = (b.width > 0 ? b.width : 1920) / 2.0;
	*hy = (b.height > 0 ? b.height : 1080) / 2.0;
}

/* The world point at the top-left of output o when it is centred on star s: a screen need not be STAR_W x STAR_H. */
void star_corner(const struct tinywl_output *o, const struct star *s, double *x, double *y) {
	double hx = STAR_W / 2.0, hy = STAR_H / 2.0;
	if (o) {
		output_half(o, &hx, &hy);
	}
	*x = s->cx - hx;
	*y = s->cy - hy;
}

/* A window too big for its cascade step is centred in the usable area instead of hanging off the right or bottom. */
void star_fit(struct tinywl_toplevel *tl) {
	struct wlr_box g = tl_geometry(tl);
	const struct tinywl_output *o = tl->home;
	if (!o || !o->usable.width || g.width <= 0 || g.height <= 0) {
		return; /* no size before the first commit */
	}
	double x, y;
	star_corner(o, tl->star, &x, &y);
	x += o->usable.x - o->full.x;
	y += o->usable.y - o->full.y;
	tl->wx = fmin(tl->wx, x + (o->usable.width - g.width) / 2.0);
	tl->wy = fmin(tl->wy, y + fmax(0, (o->usable.height - g.height) / 2.0)); /* never up under the bar */
}

/* The n-th window of a star opens a step down and right of the one before, on screen and inside the territory. */
void star_cascade(struct tinywl_toplevel *tl, int n) {
	double x, y;
	star_corner(tl->home, tl->star, &x, &y);
	tl->wx = fmax(x, tl->star->cx - STAR_W / 2.0) + 60 + 40 * (n % 8);
	tl->wy = fmax(y, tl->star->cy - STAR_H / 2.0) + 60 + 40 * (n % 8);
	star_fit(tl);
}

void cursor_world(struct tinywl_output *o, struct tinywl_server *server, double *wx, double *wy) {
	struct wlr_box b;
	output_box(o, &b);
	cam_to_world(&o->cam, b.x, b.y, server->cursor->x, server->cursor->y, wx, wy);
}

/* The fullscreen window on the star in view, or NULL. */
struct tinywl_toplevel *output_fullscreen(const struct tinywl_output *o) {
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &o->server->toplevels, link) {
		struct wlr_surface *surf = tl_surface(tl);
		if (!tl->hidden && tl->home == o && tl->mode == 2 && tl->star == o->current_star && surf && surf->mapped) {
			return tl;
		}
	}
	return NULL;
}

/* wlr_scene_output_commit() with two additions. The damage is trimmed to the output: it can reach past the edges,
 * screen capture passes it on to the portal, and wlroots disconnects a client that hands negative coordinates back.
 * With tear set, flip without waiting for vblank; where the hardware refuses (or the frame also changes something
 * a tearing flip cannot), it goes out as a normal one. */
static void commit_frame(struct wlr_output *wlr_output, struct wlr_scene_output *scene_output, bool tear) {
	if (!wlr_scene_output_needs_frame(scene_output)) {
		return;
	}
	struct wlr_output_state state;
	wlr_output_state_init(&state);
	if (wlr_scene_output_build_state(scene_output, &state, NULL)) {
		if (state.committed & WLR_OUTPUT_STATE_DAMAGE) {
			pixman_region32_intersect_rect(&state.damage, &state.damage, 0, 0, wlr_output->width, wlr_output->height);
		}
		if (tear) {
			state.tearing_page_flip = true;
			state.tearing_page_flip = wlr_output_test_state(wlr_output, &state);
			static int said = -1; /* once per change, not once per frame */
			if (said != state.tearing_page_flip) {
				said = state.tearing_page_flip;
				wlr_log(WLR_DEBUG, "seiza: tearing on %s: %s", wlr_output->name, said ? "flipping" : "refused, normal flips");
			}
		}
		wlr_output_commit_state(wlr_output, &state);
	}
	wlr_output_state_finish(&state);
}

void output_frame(struct wl_listener *listener, void *data) {
	/* This function is called every time an output is ready to display a frame,
	 * generally at the output's refresh rate (e.g. 60Hz). */
	struct tinywl_output *output = wl_container_of(listener, output, frame);
	struct wlr_scene *scene = output->server->scene;

	struct wlr_scene_output *scene_output = wlr_scene_get_scene_output(
		scene, output->wlr_output);

	anim_step(output);
	bool opening = open_step(output->server);
	opening |= ghost_step(output->server);

	/* A fullscreen window on the star in view covers the bar (layer Top); the constellation view hides it anyway. */
	struct tinywl_toplevel *fs = output_fullscreen(output);
	bool covered = fs != NULL;
	set_chrome(output, !output->overview && !covered, !output->overview);

	/* Render the scene if needed and commit the output */
	bool tear = fs != NULL && !output->overview && wlr_tearing_control_manager_v1_surface_hint_from_surface(
		output->server->tearing, tl_surface(fs)) == WP_TEARING_CONTROL_V1_PRESENTATION_HINT_ASYNC;
	commit_frame(output->wlr_output, scene_output, tear);
	if (output->anim.on || opening) {
		wlr_output_schedule_frame(output->wlr_output); /* the glide is not done: another frame */
	}

	struct timespec now;
	clock_gettime(CLOCK_MONOTONIC, &now);
	wlr_scene_output_send_frame_done(scene_output, &now);
}

void output_request_state(struct wl_listener *listener, void *data) {
	/* This function is called when the backend requests a new state for
	 * the output. For example, Wayland and X11 backends request a new mode
	 * when the output window is resized. */
	struct tinywl_output *output = wl_container_of(listener, output, request_state);
	const struct wlr_output_event_request_state *event = data;
	wlr_output_commit_state(output->wlr_output, event->state);
	arrange_outputs(output->server);
	place_corners(output);
	relayout_all(output->server); /* a new size moves the screen centre and what is clipped */
}

static bool g_screen_left; /* seiza.kdl screen.side: the extra monitors sit left of the primary */

/* Lines the monitors up in a row, the primary at one end. Not while locked: the lock surfaces do not move, so
 * lock_unlock does it afterwards. The pointer stays on the monitor it was on. */
void arrange_outputs(struct tinywl_server *server) {
	if (!server->cursor) { /* starting up, or shutting down with the scene gone */
		return;
	}
	if (server->locked) {
		if (server->lock_bg) {
			struct wlr_box all = {0};
			wlr_output_layout_get_box(server->output_layout, NULL, &all);
			wlr_scene_rect_set_size(server->lock_bg, all.width, all.height);
			wlr_scene_node_set_position(&server->lock_bg->node, all.x, all.y);
		}
		return;
	}
	struct tinywl_output *o, *under = output_at(server, server->cursor->x, server->cursor->y);
	struct wlr_box before = {0}, after;
	if (under) {
		output_box(under, &before);
	}
	int x = 0;
	for (struct wl_list *l = g_screen_left ? server->outputs.prev : server->outputs.next; l != &server->outputs;
			l = g_screen_left ? l->prev : l->next) {
		o = wl_container_of(l, o, link);
		int w, h;
		wlr_output_effective_resolution(o->wlr_output, &w, &h);
		wlr_output_layout_add(server->output_layout, o->wlr_output, x, 0);
		x += w;
	}
	if (under) {
		output_box(under, &after);
		wlr_cursor_move(server->cursor, NULL, after.x - before.x, after.y - before.y);
	}
	layers_arrange(server);
	wl_list_for_each(o, &server->outputs, link) {
		place_corners(o);
	}
	outmgr_publish(server);
}

float g_scale = 1.0f; /* screen { scale } in seiza.kdl */
static bool g_refresh_max; /* screen { refresh max } */

/* The preferred mode, or with `refresh max` the fastest one of the same size. */
static struct wlr_output_mode *wanted_mode(struct wlr_output *wo) {
	struct wlr_output_mode *best = wlr_output_preferred_mode(wo), *m;
	if (best && g_refresh_max) {
		wl_list_for_each(m, &wo->modes, link) {
			if (m->width == best->width && m->height == best->height && m->refresh > best->refresh) {
				best = m;
			}
		}
	}
	return best;
}

void screen_cfg_load(struct tinywl_server *server) {
	char *kdl = cfg_kdl(server, "screen");
	g_screen_left = kdl && strstr(kdl, "side=left");
	bool was_max = g_refresh_max;
	g_refresh_max = kdl && strstr(kdl, "refresh=max");
	const char *s = kdl ? strstr(kdl, "scale=") : NULL;
	float scale = s ? strtof(s + 6, NULL) : 1.0f;
	g_scale = scale >= 1.0f && scale <= 3.0f ? scale : 1.0f; /* shortcut: one scale for every monitor, make it per output if a mixed desk needs it */
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		/* the mode is only touched when the setting changed, so a mode picked with wlr-randr survives a reload */
		struct wlr_output_mode *mode = was_max != g_refresh_max ? wanted_mode(o->wlr_output) : NULL;
		if (o->wlr_output->scale != g_scale || mode) {
			struct wlr_output_state st;
			wlr_output_state_init(&st);
			wlr_output_state_set_scale(&st, g_scale);
			if (mode) {
				wlr_output_state_set_mode(&st, mode);
			}
			wlr_output_commit_state(o->wlr_output, &st);
			wlr_output_state_finish(&st);
		}
	}
	arrange_outputs(server);
}

static struct camera g_last_cam; /* where the last monitor looked when it went away (suspend: the panel unplugs for a moment) */
static bool g_have_last_cam;

/* A new output looks at a star: the first at the first star, a later one at the star after the primary's (wrapping),
 * so it opens on a fresh patch of sky. Windows left without an output (every monitor had gone) come to it. */
static void output_init_camera(struct tinywl_server *server, struct tinywl_output *o) {
	struct tinywl_output *primary = primary_output(server);
	struct star *s = wl_list_empty(&server->stars) ? NULL : wl_container_of(server->stars.next, s, link);
	if (s && primary != o && primary->current_star) {
		struct wl_list *next = primary->current_star->link.next;
		s = wl_container_of(next == &server->stars ? server->stars.next : next, s, link);
	}
	o->cam = (struct camera){0, 0, 1.0};
	if (g_have_last_cam && primary == o) { /* the only monitor is back: it picks up where it was */
		g_have_last_cam = false;
		o->cam = g_last_cam;
		update_current_star(o);
	} else if (s) {
		output_look_at(o, s);
	}
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->all_toplevels, all_link) {
		tl->home = tl->home ? tl->home : o;
	}
	struct xunmanaged *um;
	wl_list_for_each(um, &server->unmanaged, link) {
		um->home = um->home ? um->home : o;
	}
}

/* A window whose output is gone goes to `to` (NULL when no output is left) with the world position it had; one that
 * would then be out of sight is moved to the centre of the view, so unplugging a monitor never loses a window. */
static void window_adopt(struct tinywl_toplevel *tl, struct tinywl_output *to) {
	tl->home = to;
	if (!to) {
		return;
	}
	struct wlr_box g = tl_geometry(tl), b;
	output_box(to, &b);
	double lx, ly;
	cam_to_layout(&to->cam, b.x, b.y, tl->wx + g.width / 2.0, tl->wy + g.height / 2.0, &lx, &ly);
	if (lx >= b.x && lx < b.x + b.width && ly >= b.y && ly < b.y + b.height) {
		return;
	}
	double hx, hy, cx, cy;
	output_half(to, &hx, &hy);
	cam_to_world(&to->cam, b.x, b.y, b.x + hx, b.y + hy, &cx, &cy);
	tl->wx = cx - g.width / 2.0;
	tl->wy = cy - g.height / 2.0;
	struct star *s = star_at(tl->server, cx, cy);
	tl->star = s ? s : tl->star;
}

static bool g_lost_all_outputs; /* the last monitor went away, taking the satellites' layer surfaces with it */
void output_destroy(struct wl_listener *listener, void *data) {
	struct tinywl_output *output = wl_container_of(listener, output, destroy);

	struct seiza_layer *sl, *tmp;
	wl_list_for_each_safe(sl, tmp, &output->server->layer_surfaces, link) {
		if (sl->surf->output != output->wlr_output) {
			continue;
		}
		struct tinywl_output *other, *to = NULL;
		wl_list_for_each(other, &output->server->outputs, link) {
			to = !to && other != output ? other : to;
		}
		if (to && is_popup(sl->surf)) {
			sl->surf->output = to->wlr_output; /* these live as long as the session: closing would end them */
		} else {
			wlr_layer_surface_v1_destroy(sl->surf); /* the client sees "closed" */
		}
	}
	for (int i = 0; i < 4; i++) {
		if (output->corner[i]) {
			wlr_scene_node_destroy(&output->corner[i]->node);
		}
	}
	wl_list_remove(&output->frame.link);
	wl_list_remove(&output->request_state.link);
	wl_list_remove(&output->destroy.link);
	wl_list_remove(&output->link);
	struct tinywl_server *server = output->server;
	ghosts_forget(output);
	if (server->grabbed_toplevel && server->grabbed_toplevel->home == output) { /* a drag that began here ends with it */
		server->cursor_mode = TINYWL_CURSOR_PASSTHROUGH;
		server->grabbed_toplevel = NULL;
	}
	if (server->pan_output == output) {
		server->pan_output = NULL;
		server->cursor_mode = TINYWL_CURSOR_PASSTHROUGH;
	}
	if (output->overview) { /* the star markers are not shown on any other output */
		server->hover_star = NULL;
		server->drag_star = NULL;
	}
	struct tinywl_output *to = primary_output(server); /* NULL when it was the last one */
	if (!to) {
		g_last_cam = output->cam;
		g_have_last_cam = true;
	}
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->all_toplevels, all_link) {
		if (tl->home == output) {
			window_adopt(tl, to);
		}
	}
	struct xunmanaged *um;
	wl_list_for_each(um, &server->unmanaged, link) {
		um->home = um->home == output ? to : um->home;
	}
	arrange_outputs(server);
	relayout_all(server);
	g_lost_all_outputs = wl_list_empty(&output->server->outputs);
	free(output);
}

bool g_env_ready; /* WAYLAND_DISPLAY is set: programs started now can reach us */

/* The starfield and the bar from autostart only cover the primary monitor. Wherever one of them is running there,
 * every other monitor gets its own, told which it is; it exits when the monitor goes. */
void spawn_companions(struct tinywl_server *server, const char *only) {
	const char *progs[] = {"seiza-starfield", "seiza-bar"};
	struct tinywl_output *o;
	for (int i = 0; i < 2; i++) {
		if (only && strcmp(only, progs[i])) {
			continue; /* the other one's copies may be on their way: asking again would double them */
		}
		size_t len = strlen(progs[i]);
		bool primary_has = false;
		struct seiza_layer *sl;
		wl_list_for_each(sl, &server->layer_surfaces, link) {
			primary_has |= sl->surf->namespace && !strcmp(sl->surf->namespace, progs[i]);
		}
		wl_list_for_each(o, &server->outputs, link) {
			const char *name = o->wlr_output->name;
			bool has = !primary_has || o == primary_output(server) || strspn(name, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_") != strlen(name);
			wl_list_for_each(sl, &server->layer_surfaces, link) {
				const char *ns = sl->surf->namespace;
				has |= sl->surf->output == o->wlr_output && ns && !strncmp(ns, progs[i], len) && ns[len] == '@';
			}
			if (!has) {
				char cmd[200];
				snprintf(cmd, sizeof(cmd), "%s --on %s", progs[i], name);
				op_spawn(server, cmd);
			}
		}
	}
}

void server_new_output(struct wl_listener *listener, void *data) {
	/* This event is raised by the backend when a new output (aka a display or
	 * monitor) becomes available. */
	struct tinywl_server *server =
		wl_container_of(listener, server, new_output);
	struct wlr_output *wlr_output = data;

	/* Configures the output created by the backend to use our allocator
	 * and our renderer. Must be done once, before committing the output */
	wlr_output_init_render(wlr_output, server->allocator, server->renderer);

	/* The output may be disabled, switch it on. */
	struct wlr_output_state state;
	wlr_output_state_init(&state);
	wlr_output_state_set_enabled(&state, true);
	wlr_output_state_set_scale(&state, g_scale);

	/* Some backends don't have modes. DRM+KMS does, and we need to set a mode
	 * before we can use the output. The mode is a tuple of (width, height,
	 * refresh rate), and each monitor supports only a specific set of modes. We
	 * just pick the monitor's preferred mode, a more sophisticated compositor
	 * would let the user configure it. */
	struct wlr_output_mode *mode = wanted_mode(wlr_output);
	if (mode != NULL) {
		wlr_output_state_set_mode(&state, mode);
	}

	/* Atomically applies the new output state. */
	wlr_output_commit_state(wlr_output, &state);
	wlr_output_state_finish(&state);

	/* Allocates and configures our state for this output */
	struct tinywl_output *output = calloc(1, sizeof(*output));
	output->wlr_output = wlr_output;
	output->server = server;

	/* Sets up a listener for the frame event. */
	output->frame.notify = output_frame;
	wl_signal_add(&wlr_output->events.frame, &output->frame);

	/* Sets up a listener for the state request event. */
	output->request_state.notify = output_request_state;
	wl_signal_add(&wlr_output->events.request_state, &output->request_state);

	/* Sets up a listener for the destroy event. */
	output->destroy.notify = output_destroy;
	wl_signal_add(&wlr_output->events.destroy, &output->destroy);

	wl_list_insert(server->outputs.prev, &output->link); /* appended: the first monitor stays the primary one */

	/* Adds this to the output layout. The add_auto function arranges outputs
	 * from left-to-right in the order they appear. A more sophisticated
	 * compositor would let the user configure the arrangement of outputs in the
	 * layout.
	 *
	 * The output layout utility automatically adds a wl_output global to the
	 * display, which Wayland clients can see to find out information about the
	 * output (such as DPI, scale factor, manufacturer, etc).
	 */
	struct wlr_output_layout_output *l_output = wlr_output_layout_add_auto(server->output_layout,
		wlr_output);
	struct wlr_scene_output *scene_output = wlr_scene_output_create(server->scene, wlr_output);
	wlr_scene_output_layout_add_output(server->scene_layout, l_output, scene_output);
	night_output(wlr_output); /* a screen plugged in at night is warm too */
	arrange_outputs(server);
	place_corners(output); /* also while locked, when arrange_outputs does nothing */
	output_init_camera(server, output);
	relayout_all(server);
	if (g_env_ready) {
		spawn_companions(server, NULL); /* NULL: both */
	}
	if (g_lost_all_outputs && g_env_ready) { /* e.g. after suspend the panel reappears: the satellites exited when it went */
		g_lost_all_outputs = false;
		/* shortcut: a fixed list, not the user's autostart (which also holds programs that survive), when it needs to follow a custom autostart */
		for (const char *sat[] = {"seiza-starfield", "seiza-bar", "seiza-widgets", "seiza-osd", "seiza-notify", NULL}, **c = sat; *c; c++) {
			op_spawn(server, *c);
		}
	}
}
