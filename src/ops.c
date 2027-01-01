/* SEIZA: the operations behind every command (keys, socket, CLI). cmd.c does
 * the parsing; these do the work. `ud` is always the server. */
#include <wlr/interfaces/wlr_keyboard.h>
#include "seiza.h"

void op_overview(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_output *o = active_output(server);
	if (!o) {
		return;
	}
	if (o->overview) {
		fly_to_star(o, o->current_star);
	} else {
		enter_overview(o);
	}
}

int op_new_star(void *ud) {
	struct tinywl_server *server = ud;
	if (wl_list_length(&server->stars) >= CONST_STARS_MAX) {
		return -1; /* the file holds no more: a star past this would be gone on the next start */
	}
	struct star *s = star_create(server);
	struct tinywl_output *o = active_output(server);
	if (o) {
		fly_to_star(o, s);
	}
	persist_save(server);
	return 0;
}


/* Lay the constellation's stars out on a figure, in order, making stars for the points that
 * have none, and join them with the figure's threads; "none" cuts every thread. The figure is
 * only a template: afterwards the stars are free to move and the threads are the constellation's own. */
int op_set_figure(void *ud, const char *name) {
	struct tinywl_server *server = ud;
	struct star *s;
	if (strcmp(name, "none") == 0) {
		server->nlinks = 0;
	} else {
		struct figure f;
		if (figure_find(server->cfg_dir, name, &f) != 0) {
			return -1;
		}
		double scale = figure_scale(&f, STAR_DX, STAR_DY), x, y;
		int have = wl_list_length(&server->stars);
		if (f.n > CONST_STARS_MAX) {
			return -1;
		}
		for (int i = have; i < f.n; i++) { /* a star for every point that has none */
			char nm[32];
			star_new_name(server, nm);
			figure_point(&f, i, scale, STAR_W / 2.0, STAR_H / 2.0, &x, &y);
			star_create_at(server, nm, x, y);
		}
		int i = 0;
		wl_list_for_each(s, &server->stars, link) {
			if (i < f.n) {
				figure_point(&f, i, scale, STAR_W / 2.0, STAR_H / 2.0, &x, &y);
				star_move(server, s, x - s->cx, y - s->cy);
			}
			i++;
		}
		i = 0;
		wl_list_for_each(s, &server->stars, link) { /* stars past the last point go to free grid slots */
			if (i++ >= f.n) {
				int slot = grid_slot(server, &x, &y);
				(void)slot;
				star_move(server, s, x - s->cx, y - s->cy);
			}
		}
		server->nlinks = 0;
		for (int l = 0; l < f.nlinks && server->nlinks < CONST_LINKS_MAX; l++) {
			server->links[server->nlinks][0] = f.links[l][0];
			server->links[server->nlinks++][1] = f.links[l][1];
		}
	}
	persist_save(server);
	relayout_all(server);
	return 0;
}

/* Drop every star marker (the windows are not touched; the caller reassigns them). */
static void stars_clear(struct tinywl_server *server) {
	struct star *s, *tmp;
	wl_list_for_each_safe(s, tmp, &server->stars, link) {
		wl_list_remove(&s->link);
		wlr_scene_node_destroy(&s->marker->node);
		free(s);
	}
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		o->current_star = NULL;
	}
	server->hover_star = NULL;
	server->drag_star = NULL;
	server->nlinks = 0;
}

/* Star n of the constellation, counting from 1 in creation order; 0 is the current one. */
struct star *star_nth(struct tinywl_server *server, int n) {
	if (n == 0) {
		struct tinywl_output *o = active_output(server);
		return o ? o->current_star : NULL;
	}
	struct star *s;
	wl_list_for_each(s, &server->stars, link) {
		if (--n == 0) {
			return s;
		}
	}
	return NULL;
}

/* Only an empty star can go, and there is always at least one. */
int op_delete_star(void *ud, int n) {
	struct tinywl_server *server = ud;
	struct star *s = star_nth(server, n);
	struct tinywl_toplevel *tl;
	if (!s || wl_list_length(&server->stars) <= 1) {
		return -1;
	}
	wl_list_for_each(tl, &server->all_toplevels, all_link) { /* unmapped windows count too */
		if (tl->star == s && !tl_scratch(tl)) {
			return -1;
		}
	}
	struct star *next = wl_container_of(s->link.next == &server->stars ?
		server->stars.next : s->link.next, next, link);
	wl_list_for_each(tl, &server->all_toplevels, all_link) {
		if (tl->star == s) {
			tl->star = next;
		}
	}
	if (server->drag_star == s) {
		server->drag_star = NULL;
	}
	int gone = 0; /* its place in the list: the threads to it go, and later stars move up one */
	for (struct star *t = s; t->link.prev != &server->stars; ) {
		t = wl_container_of(t->link.prev, t, link);
		gone++;
	}
	int kept = 0;
	for (int l = 0; l < server->nlinks; l++) {
		int a = server->links[l][0], b = server->links[l][1];
		if (a != gone && b != gone) {
			server->links[kept][0] = a > gone ? a - 1 : a;
			server->links[kept++][1] = b > gone ? b - 1 : b;
		}
	}
	server->nlinks = kept;
	wl_list_remove(&s->link);
	wlr_scene_node_destroy(&s->marker->node);
	free(s);
	server->hover_star = NULL;
	bool moved = false;
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		if (o->current_star == s) { /* an output that was in the deleted star flies on to the next */
			fly_to_star(o, next);
			moved = true;
		}
	}
	if (!moved) {
		relayout_all(server); /* the cameras stay where they are */
	}
	persist_save(server);
	return 0;
}

/* A star's name is a line in the constellation file: printable, one line, and short. */
int op_rename_star(void *ud, int n, const char *name) {
	struct tinywl_server *server = ud;
	struct star *s = star_nth(server, n);
	size_t len = strlen(name);
	if (!s || len == 0 || len >= sizeof(s->name)) {
		return -1;
	}
	for (size_t i = 0; i < len; i++) {
		if ((unsigned char)name[i] < 0x20 || name[i] == 0x7f) {
			return -1;
		}
	}
	snprintf(s->name, sizeof(s->name), "%s", name);
	persist_save(server);
	relayout_all(server);
	return 0;
}

/* True if a star other than `except` sits so near (x, y) that their territories would overlap. */
bool star_too_near(struct tinywl_server *server, const struct star *except, double x, double y) {
	struct star *o;
	wl_list_for_each(o, &server->stars, link) {
		if (o != except && fabs(o->cx - x) < STAR_W && fabs(o->cy - y) < STAR_H) {
			return true;
		}
	}
	return false;
}

/* A star at a place of your choosing (the center of its territory), if there is room. */
int op_add_star_at(void *ud, double x, double y) {
	struct tinywl_server *server = ud;
	if (wl_list_length(&server->stars) >= CONST_STARS_MAX || star_too_near(server, NULL, x, y)) {
		return -1;
	}
	char name[32];
	star_new_name(server, name);
	star_create_at(server, name, x, y);
	persist_save(server);
	relayout_all(server);
	return 0;
}

int op_move_star(void *ud, int n, double x, double y) {
	struct tinywl_server *server = ud;
	struct star *s = star_nth(server, n);
	if (!s || star_too_near(server, s, x, y)) {
		return -1;
	}
	star_move(server, s, x - s->cx, y - s->cy);
	persist_save(server);
	return 0;
}

/* Say, in the log, what Seiza thinks every window is: for working out why a program misbehaves. */
void op_debug_windows(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_toplevel *tl;
	int i = 0;
	struct tinywl_output *ao = active_output(server);
	wlr_log(WLR_INFO, "seiza windows: zoom %.2f, camera (%.0f,%.0f), pointer focus %p, keyboard focus %p",
		ao ? ao->cam.zoom : 1.0, ao ? ao->cam.x : 0.0, ao ? ao->cam.y : 0.0, (void *)server->seat->pointer_state.focused_surface, (void *)server->seat->keyboard_state.focused_surface);
	wl_list_for_each(tl, &server->all_toplevels, all_link) { /* mapped ones, and ones that exist but are not shown */
		struct wlr_box g = tl_geometry(tl);
		int star = 0;
		struct star *s;
		wl_list_for_each(s, &server->stars, link) {
			if (s == tl->star) {
				break;
			}
			star++;
		}
		wlr_log(WLR_INFO, "seiza windows: #%d %s %s star %d at (%.0f,%.0f) %dx%d (drawn %dx%d) mode %d surface %p class '%s' title '%s'", i++,
			tl->xsurface ? "x11" : "wayland", tl->scene_tree->node.enabled ? "shown" : "NOT SHOWN", star, tl->wx, tl->wy, g.width, g.height,
			tl->x_scene ? tl->x_scene->buffer->dst_width : -1, tl->x_scene ? tl->x_scene->buffer->dst_height : -1, tl->mode, (void *)tl_surface(tl),
			tl->xsurface && tl->xsurface->class ? tl->xsurface->class : (tl->xdg_toplevel && tl->xdg_toplevel->app_id ? tl->xdg_toplevel->app_id : ""),
			tl->xsurface && tl->xsurface->title ? tl->xsurface->title : (tl->xdg_toplevel && tl->xdg_toplevel->title ? tl->xdg_toplevel->title : ""));
	}
	struct xunmanaged *um;
	wl_list_for_each(um, &server->unmanaged, link) {
		wlr_log(WLR_INFO, "seiza windows: x11 menu/tooltip at (%d,%d) in window at (%.0f,%.0f) %dx%d %s class '%s'", um->xs->x, um->xs->y, um->ax, um->ay, um->xs->width, um->xs->height,
			um->surf ? "shown" : "hidden", um->xs->class ? um->xs->class : "");
	}
}

/* For tests on a machine with no mouse: put the pointer there and click, through the same code a
 * real pointer goes through. Off unless SEIZA_DEBUG_INPUT is set. */
int op_debug_pointer(void *ud, double x, double y, int act) {
	struct tinywl_server *server = ud;
	if (!getenv("SEIZA_DEBUG_INPUT")) {
		return -1;
	}
	wlr_seat_set_capabilities(server->seat, WL_SEAT_CAPABILITY_POINTER | WL_SEAT_CAPABILITY_KEYBOARD);
	static uint32_t now_ms = 1000; /* real events carry rising times, and X programs drop ones that do not */
	now_ms += 50;
	wlr_cursor_warp(server->cursor, NULL, x, y);
	process_cursor_motion(server, now_ms);
	wlr_seat_pointer_notify_frame(server->seat); /* a real device ends each event with a frame */
	{
		double sx = 0, sy = 0;
		struct wlr_surface *surf = NULL;
		struct tinywl_toplevel *t = desktop_toplevel_at(server, server->cursor->x, server->cursor->y, &surf, &sx, &sy);
		wlr_log(WLR_INFO, "seiza debug: asked (%.0f,%.0f) cursor (%.1f,%.1f) cam (%.0f,%.0f) zoom %.2f -> window %p surface %p local (%.1f,%.1f)",
			x, y, server->cursor->x, server->cursor->y, active_output(server) ? active_output(server)->cam.x : 0.0,
			active_output(server) ? active_output(server)->cam.y : 0.0, active_output(server) ? active_output(server)->cam.zoom : 1.0, (void *)t, (void *)surf, sx, sy);
	}
	if (act == 2) {
		zoom_at(active_output(server), 1 / 1.1); /* one wheel notch out, like Super+scroll */
		process_cursor_motion(server, now_ms += 50);
		wlr_seat_pointer_notify_frame(server->seat);
	}
	if (act == 1 || act == 3) { /* click, or just the press */
		struct wlr_pointer_button_event ev = {.time_msec = now_ms, .button = BTN_LEFT, .state = WL_POINTER_BUTTON_STATE_PRESSED};
		server_cursor_button(&server->cursor_button, &ev);
		wlr_seat_pointer_notify_frame(server->seat);
	}
	if (act == 1 || act == 4) { /* click, or just the release */
		struct wlr_pointer_button_event ev = {.time_msec = now_ms += 50, .button = BTN_LEFT, .state = WL_POINTER_BUTTON_STATE_RELEASED};
		server_cursor_button(&server->cursor_button, &ev);
		wlr_seat_pointer_notify_frame(server->seat);
	}
	return 0;
}

/* A thread between stars a and b (1-based): there is one afterwards if there was none, and not if there was. */
int op_toggle_link(void *ud, int a, int b) {
	struct tinywl_server *server = ud;
	int count = wl_list_length(&server->stars);
	if (a < 1 || b < 1 || a > count || b > count || a == b) {
		return -1;
	}
	a--;
	b--;
	for (int l = 0; l < server->nlinks; l++) {
		if ((server->links[l][0] == a && server->links[l][1] == b) || (server->links[l][0] == b && server->links[l][1] == a)) {
			server->links[l][0] = server->links[server->nlinks - 1][0];
			server->links[l][1] = server->links[--server->nlinks][1];
			goto done;
		}
	}
	if (server->nlinks >= CONST_LINKS_MAX) {
		return -1;
	}
	server->links[server->nlinks][0] = a;
	server->links[server->nlinks++][1] = b;
done:
	persist_save(server);
	relayout_all(server);
	return 0;
}

/* A preset is a copy of the active constellation under another name. */
int op_save(void *ud, const char *name) {
	return persist_write(ud, name, false);
}

/* Replace the active constellation with `name`. Windows move to its first star. */
int op_load(void *ud, const char *name) {
	struct tinywl_server *server = ud;
	struct constellation c;
	if (constellation_load(server->cfg_dir, name, &c) != 0) {
		return -1;
	}
	stars_clear(server);
	persist_apply(server, &c);
	int n = 0;
	struct tinywl_toplevel *tl;
	struct star *first = wl_container_of(server->stars.next, first, link);
	wl_list_for_each(tl, &server->all_toplevels, all_link) {
		tl->star = first;
		tl->home = primary_output(server);
		star_cascade(tl, n);
		n++;
	}
	constellation_set_last(server->cfg_dir, name);
	fly_outputs_home(server);
	return 0;
}

/* A new constellation, empty but for one star, and open it. The one you were in is kept as it was. */
int op_new_constellation(void *ud, const char *name) {
	struct tinywl_server *server = ud;
	struct constellation c;
	if (constellation_load(server->cfg_dir, name, &c) == 0) {
		return -1; /* never overwrite one that is there */
	}
	constellation_default(&c);
	snprintf(c.name, sizeof(c.name), "%s", name);
	if (constellation_save(&c, server->cfg_dir) != 0) {
		return -1;
	}
	return op_load(server, name);
}

/* SEIZA: slide the camera by (dx, dy) screen pixels. */
void pan_camera(struct tinywl_output *o, double dx, double dy) {
	if (!o) {
		return;
	}
	anim_cancel(o);
	o->cam.x += dx;
	o->cam.y += dy;
	relayout_all(o->server);
	update_current_star(o);
}

void op_quit(void *ud) {
	struct tinywl_server *server = ud;
	wl_display_terminate(server->wl_display);
}

static void op_pan(void *ud, int dx, int dy) {
	struct tinywl_output *o = active_output(ud);
	if (o) {
		pan_camera(o, dx, dy);
	}
}

/* Reset zoom to 1:1, keeping the screen center fixed. */
static void op_zoom_reset(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_output *o = active_output(server);
	if (!o || o->overview) {
		return;
	}
	anim_cancel(o);
	double sx, sy;
	output_half(o, &sx, &sy);
	o->cam.x = (o->cam.x + sx) / o->cam.zoom - sx;
	o->cam.y = (o->cam.y + sy) / o->cam.zoom - sy;
	o->cam.zoom = 1.0;
	relayout_all(server);
}

/* Screen magnifier: zoom in 2x around the pointer; again, and the camera goes back to exactly where it was.
 * shortcut: a toggle, not hold-to-zoom (binds only see key presses); needs key-release binds to hold. */
static void op_magnify(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_output *o = active_output(server);
	if (!o || o->overview) {
		return;
	}
	if (o->mag_zoom > 0 && o->cam.zoom == o->mag_zoom) { /* still the magnified view: Super+0 or a scroll zoom ends it */
		anim_cancel(o);
		o->cam = o->mag_prev;
		o->mag_zoom = 0;
		relayout_all(server);
		return;
	}
	o->mag_prev = o->cam;
	zoom_at(o, 2.0);
	o->mag_zoom = o->cam.zoom;
}

/* Show the dropdown terminal where you are, or put it away if it is already in front of you.
 * The program is `scratch { cmd }` in seiza.kdl. */
static void op_scratch(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_output *o = active_output(server);
	if (!o || o->overview || server->locked) {
		return;
	}
	struct tinywl_toplevel *tl, *scratch = NULL;
	wl_list_for_each(tl, &server->toplevels, link) {
		if (tl_scratch(tl)) {
			scratch = tl;
		}
	}
	if (!scratch) {
		op_spawn(server, server->scratch_cmd[0] ? server->scratch_cmd : "kitty --class seiza-scratch");
		return;
	}
	if (scratch->hidden || scratch->home != o || (!scratch->shot.width && !scratch->drop_t0)) { /* away, or out of sight: bring it here */
		scratch_place(scratch);
		focus_toplevel(scratch);
		return;
	}
	bool focused = server->seat->keyboard_state.focused_surface == tl_surface(scratch);
	scratch->hidden = true;
	scratch->drop_t0 = server->motion.reduce ? 0 : mono_s();
	frames_all(server);
	layout_toplevel(scratch);
	wl_list_remove(&scratch->link); /* to the back: the window used before it is first again */
	wl_list_insert(server->toplevels.prev, &scratch->link);
	if (!focused) {
		return;
	}
	wl_list_for_each(tl, &server->toplevels, link) {
		if (!tl->hidden && tl->home == o) {
			focus_toplevel(tl);
			wlr_scene_node_raise_to_top(&scratch->scene_tree->node); /* it slides away over that window */
			return;
		}
	}
	wlr_seat_keyboard_notify_clear_focus(server->seat);
}

/* $XDG_RUNTIME_DIR/seiza-rects: the on-screen box of every shown window, "x,y WxH" in layout coordinates, most recently
 * used first. `seiza-shot window` hands it to slurp -r and the box that was clicked to grim. */
static void op_window_rects(void *ud) {
	struct tinywl_server *server = ud;
	const char *dir = getenv("XDG_RUNTIME_DIR");
	char path[300];
	snprintf(path, sizeof(path), "%s/seiza-rects", dir ? dir : "/tmp");
	FILE *f = fopen(path, "w");
	if (!f) {
		return;
	}
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->toplevels, link) {
		if (tl->shot.width > 0 && tl->shot.height > 0) {
			fprintf(f, "%d,%d %dx%d\n", tl->shot.x, tl->shot.y, tl->shot.width, tl->shot.height);
		}
	}
	fclose(f);
}

/* The window switcher and Alt-Tab only know the windows of the output the pointer is on. */
static bool on_active_output(struct tinywl_server *server, const struct tinywl_toplevel *tl) {
	return tl->home == active_output(server);
}

static void op_cycle_window(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_toplevel *tl, *oldest = NULL; /* the list is most recently used first */
	int n = 0;
	wl_list_for_each(tl, &server->toplevels, link) {
		if (on_active_output(server, tl) && !tl_scratch(tl)) {
			n++;
			oldest = tl;
		}
	}
	if (n >= 2) {
		focus_toplevel(oldest);
	}
}

/* Reap every launched program that has exited (no zombies). */
int reap_children(int signo, void *data) {
	(void)signo; (void)data;
	while (waitpid(-1, NULL, WNOHANG) > 0) {
	}
	return 0;
}

/* ysh here is yorushell, not the Oils shell of the same name: take it only when its own rc file is there. */
static bool has_ysh_rc(void) {
	const char *home = getenv("HOME"), *xdg = getenv("XDG_CONFIG_HOME");
	char cfg[512], rc[512];
	if (xdg && *xdg) {
		snprintf(cfg, sizeof(cfg), "%s/ysh/config.ysh", xdg);
	} else {
		snprintf(cfg, sizeof(cfg), "%s/.config/ysh/config.ysh", home ? home : "");
	}
	snprintf(rc, sizeof(rc), "%s/.yshrc", home ? home : "");
	return access(cfg, R_OK) == 0 || access(rc, R_OK) == 0;
}

/* Run through the configured shell, else yorushell if set up, else /bin/sh. */
void op_spawn(void *ud, const char *cmdline) {
	struct tinywl_server *server = ud;
	if (fork() == 0) {
		sigset_t none; /* the event loop blocks SIGCHLD here, and a blocked signal survives exec */
		sigemptyset(&none);
		sigprocmask(SIG_SETMASK, &none, NULL);
		const char *shell = server->keys.shell[0] ? server->keys.shell : has_ysh_rc() ? "ysh" : "/bin/sh";
		execlp(shell, shell, "-c", cmdline, (void *)NULL);
		execl("/bin/sh", "/bin/sh", "-c", cmdline, (void *)NULL);
		_exit(127);
	}
}

/* The only thing that ever launches remembered apps: an explicit request. */
static int op_relaunch(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_output *o = active_output(server);
	struct star *s = o ? o->current_star : NULL;
	if (!s) {
		return -1;
	}
	wlr_log(WLR_INFO, "seiza: relaunching %d app(s) for %s", s->napps, s->name);
	for (int i = 0; i < s->napps; i++) {
		op_spawn(server, s->apps[i]);
	}
	return 0;
}
/* Keyboard window ops act on the focused window (head of the toplevels list). */
static struct tinywl_toplevel *focused_toplevel(struct tinywl_server *server) {
	if (wl_list_empty(&server->toplevels)) {
		return NULL;
	}
	return wl_container_of(server->toplevels.next, (struct tinywl_toplevel *)NULL, link);
}

/* Mode 1 (maximized) fills what the bar leaves over, inside the window's star; mode 2 (fullscreen, asked for by the program)
 * fills the whole output and hides the bar while that star is in view (output_frame). The window's old place is remembered
 * and comes back on mode 0. Dragging or resizing a maximized or fullscreen window un-maximizes it (begin_interactive). */
void toplevel_set_mode(struct tinywl_toplevel *tl, int mode) {
	struct tinywl_server *server = tl->server;
	if (mode == tl->mode || !tl->star || !tl->home || !tl_ready(tl)) {
		return;
	}
	if (tl->mode == 0) {
		struct wlr_box geo = tl_geometry(tl), *g = &geo;
		tl->saved_wx = tl->wx;
		tl->saved_wy = tl->wy;
		tl->saved_w = g->width;
		tl->saved_h = g->height;
	}
	tl->mode = mode;
	if (mode == 0) {
		tl->wx = tl->saved_wx;
		tl->wy = tl->saved_wy;
		tl_set_size(tl, tl->saved_w, tl->saved_h);
	} else {
		struct wlr_box r = mode == 2 ? tl->home->full : tl->home->usable;
		int w = r.width ? r.width : STAR_W, h = r.height ? r.height : STAR_H;
		star_corner(tl->home, tl->star, &tl->wx, &tl->wy);
		tl->wx += r.width ? r.x - tl->home->full.x : 0;
		tl->wy += r.height ? r.y - tl->home->full.y : 0;
		tl_set_size(tl, w, h);
	}
	tl_set_maximized(tl, mode == 1);
	tl_set_fullscreen(tl, mode == 2);
	ftl_sync(tl);
	layout_toplevel(tl);
	tile_star(server, tl->star);
	if (tl->star == tl->home->current_star) {
		fly_to_star(tl->home, tl->star);
	}
}

static void op_toggle_tile(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_output *o = active_output(server);
	struct star *s = o ? o->current_star : NULL;
	if (s) {
		s->strip = false;
		s->tiled = star_tiled(s) ? -1 : 1;
		tile_star(server, s);
		persist_save(server);
	}
}

static void op_toggle_strip(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_output *o = active_output(server);
	struct star *s = o ? o->current_star : NULL;
	if (s) {
		s->strip = !s->strip;
		tile_star(server, s); /* leaving: back to tiled, or the windows stay where the strip had them */
		persist_save(server);
	}
}

static void op_toggle_maximize(void *ud) {
	struct tinywl_toplevel *tl = focused_toplevel(ud);
	if (tl) {
		toplevel_set_mode(tl, tl->mode ? 0 : 1); /* also the way out of a fullscreen that has no key of its own */
	}
}

static void op_toggle_fullscreen(void *ud) {
	struct tinywl_toplevel *tl = focused_toplevel(ud);
	if (tl) {
		toplevel_set_mode(tl, tl->mode == 2 ? 0 : 2);
	}
}

static int op_send_window(void *ud, int n) {
	struct tinywl_server *server = ud;
	struct tinywl_toplevel *tl = focused_toplevel(server), *other;
	struct star *to = NULL, *s;
	wl_list_for_each(s, &server->stars, link) {
		if (--n == 0) {
			to = s;
			break;
		}
	}
	if (!to || !tl || !tl->home || !tl->star || !tl_ready(tl) || tl_scratch(tl)) {
		return -1;
	}
	struct star *from = tl->star;
	if (to != from) {
		toplevel_set_mode(tl, 0); /* a maximized window belongs to the star it fills */
		int there = 0;
		wl_list_for_each(other, &server->toplevels, link) {
			there += other->star == to;
		}
		tl->star = to;
		star_cascade(tl, there);
		layout_toplevel(tl);
		tile_star(server, from);
		tile_star(server, to);
		persist_save(server);
	}
	fly_to_star(tl->home, to);
	focus_toplevel(tl);
	return 0;
}

static void op_move_window(void *ud, int dx, int dy) {
	struct tinywl_toplevel *tl = focused_toplevel(ud);
	if (tl) {
		tl->wx += dx;
		tl->wy += dy;
		layout_toplevel(tl);
		toplevel_follow_output(tl);
	}
}

static void op_resize_window(void *ud, int dw, int dh) {
	struct tinywl_toplevel *tl = focused_toplevel(ud);
	if (tl) {
		struct wlr_box g = tl_geometry(tl);
		tl_set_size(tl, fmax(MIN_WIN_W, g.width + dw), fmax(MIN_WIN_H, g.height + dh));
	}
}

static void op_close_window(void *ud) {
	struct tinywl_toplevel *tl = focused_toplevel(ud);
	if (tl) {
		tl_close(tl);
	}
}

/* Focus the nearest other window whose center lies in direction (dx, dy);
 * off-axis distance counts double so "right" prefers windows in the same row. */
static void op_focus_dir(void *ud, int dx, int dy) {
	struct tinywl_server *server = ud;
	struct tinywl_toplevel *cur = focused_toplevel(server), *tl, *best = NULL;
	if (!cur) {
		return;
	}
	if (dx && cur->star && cur->star->strip && (best = strip_neighbour(cur, dx))) {
		focus_toplevel(best); /* hidden columns have no place to be measured from */
		return;
	}
	double best_d = 1e18;
	wl_list_for_each(tl, &server->toplevels, link) {
		if (tl == cur || tl_scratch(tl) || tl->offstrip) {
			continue;
		}
		double ox = tl->wx - cur->wx, oy = tl->wy - cur->wy;
		double along = ox * dx + oy * dy, off = fabs(ox * dy) + fabs(oy * dx);
		if (along > 0 && along + 2 * off < best_d) {
			best_d = along + 2 * off;
			best = tl;
		}
	}
	focus_toplevel(best);
}

static int op_goto_star(void *ud, int n) {
	struct tinywl_server *server = ud;
	struct star *s;
	wl_list_for_each(s, &server->stars, link) {
		if (--n == 0) {
			struct tinywl_output *o = active_output(server);
			if (o) {
				fly_to_star(o, s);
			}
			return 0;
		}
	}
	return -1;
}

/* The help is a satellite; it reads the bindings keys_dump() wrote. */
static void op_help(void *ud) {
	op_spawn(ud, "seiza-help");
}

static int star_number(struct tinywl_server *server, const struct star *want) {
	int n = 1;
	struct star *s;
	wl_list_for_each(s, &server->stars, link) {
		if (s == want) {
			return n;
		}
		n++;
	}
	return 0;
}

/* $XDG_RUNTIME_DIR/seiza-windows, one window a line, most recently used first: star number, app id, title (tabs, newlines gone). */
static void op_switcher(void *ud) {
	struct tinywl_server *server = ud;
	const char *dir = getenv("XDG_RUNTIME_DIR");
	char path[300];
	snprintf(path, sizeof(path), "%s/seiza-windows", dir ? dir : "/tmp");
	FILE *f = fopen(path, "w");
	if (!f) {
		return;
	}
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->toplevels, link) {
		if (!on_active_output(server, tl) || tl_scratch(tl)) {
			continue;
		}
		const char *app = tl->xsurface ? tl->xsurface->class : tl->xdg_toplevel ? tl->xdg_toplevel->app_id : NULL;
		const char *title = tl->xsurface ? tl->xsurface->title : tl->xdg_toplevel ? tl->xdg_toplevel->title : NULL;
		char line[512];
		snprintf(line, sizeof(line), "%d\t%s\t%s", star_number(server, tl->star), app ? app : "", title ? title : "");
		for (char *c = line; *c; c++) {
			if (*c == '\n' || *c == '\r') {
				*c = ' ';
			}
		}
		fprintf(f, "%s\n", line);
	}
	fclose(f);
	op_spawn(server, "seiza-launcher --windows");
}

static int op_focus_window(void *ud, int n) {
	struct tinywl_server *server = ud;
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->toplevels, link) {
		if (on_active_output(server, tl) && !tl_scratch(tl) && --n == 0) {
			if (tl->star && tl->home && tl->star != tl->home->current_star) {
				fly_to_star(tl->home, tl->star);
			}
			focus_toplevel(tl);
			return 0;
		}
	}
	return -1;
}

/* Give a keyboard the xkb layout `layout` (e.g. "pt", "br", "us"; other rules come from XKB_DEFAULT_*). -1 and no change if xkb does not know it. */
int keyboard_set_layout(struct wlr_keyboard *kb, const char *layout) {
	struct xkb_rule_names names = {.layout = layout};
	struct xkb_context *context = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
	struct xkb_keymap *keymap = xkb_keymap_new_from_names(context, &names, XKB_KEYMAP_COMPILE_NO_FLAGS);
	if (keymap) {
		wlr_keyboard_set_keymap(kb, keymap);
		xkb_keymap_unref(keymap);
	}
	xkb_context_unref(context);
	return keymap ? 0 : -1;
}

static int op_keymap(void *ud, const char *layout) {
	struct tinywl_server *server = ud;
	struct tinywl_keyboard *k;
	int r = 0;
	wl_list_for_each(k, &server->keyboards, link) {
		r |= keyboard_set_layout(k->wlr_keyboard, layout);
	}
	if (!r) {
		snprintf(server->kb_picked, sizeof(server->kb_picked), "%s", layout);
		publish_state(server);
	}
	return r ? -1 : 0;
}

/* With a layout list ("pt,us") the keymap holds one xkb group per layout; locking the next group switches all of them at once. */
static int op_keymap_next(void *ud) {
	struct tinywl_server *server = ud;
	struct tinywl_keyboard *k;
	int n = 0;
	wl_list_for_each(k, &server->keyboards, link) {
		struct wlr_keyboard *kb = k->wlr_keyboard;
		xkb_layout_index_t groups = xkb_keymap_num_layouts(kb->keymap);
		xkb_layout_index_t cur = xkb_state_serialize_layout(kb->xkb_state, XKB_STATE_LAYOUT_EFFECTIVE);
		wlr_keyboard_notify_modifiers(kb, kb->modifiers.depressed, kb->modifiers.latched, kb->modifiers.locked, (cur + 1) % groups);
		n++;
	}
	return n ? 0 : -1;
}

static int op_night(void *ud, const char *mode) {
	if (!strcmp(mode, "on")) {
		g_night_force = 1;
	} else if (!strcmp(mode, "off")) {
		g_night_force = 0;
	} else if (!strcmp(mode, "auto")) {
		g_night_force = -1;
	} else {
		return -1;
	}
	night_apply(ud);
	return 0;
}

static int op_focus_output(void *ud, const char *name) {
	struct tinywl_server *server = ud;
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		if (strcmp(o->wlr_output->name, name) == 0) {
			struct wlr_box b;
			output_box(o, &b);
			wlr_cursor_warp(server->cursor, NULL, b.x + b.width / 2.0, b.y + b.height / 2.0);
			process_cursor_motion(server, (uint32_t)now_ms());
			return 0;
		}
	}
	return -1;
}

const struct cmd_ops seiza_ops = {
	op_overview, op_new_star, op_delete_star, op_save, op_load, op_new_constellation, op_relaunch,
	op_reload_config, op_quit, op_pan, op_zoom_reset, op_cycle_window, op_spawn,
	op_move_window, op_resize_window, op_close_window, op_goto_star, op_help, op_focus_dir,
	op_toggle_maximize, op_set_figure, op_rename_star, op_add_star_at, op_move_star, op_debug_windows, op_debug_pointer, op_toggle_link,
	op_switcher, op_focus_window, op_toggle_tile, op_night, op_keymap, op_keymap_next, op_focus_output, op_magnify, op_scratch, op_window_rects,
	op_toggle_fullscreen, op_send_window, op_toggle_strip,
};
