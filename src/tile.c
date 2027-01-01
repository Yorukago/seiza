/* SEIZA: tiling. */
#include "seiza.h"

/* Tiling: the first `max` windows of a star (oldest first) fill the area the bar leaves, a master on the left and the
 * others stacked on the right. Windows beyond max, and maximized ones, are left where they are.
 * A strip star instead puts every window in a column half the area wide, oldest first, and shows two at a time. */
static struct { bool on; int max, gap; double master; } g_tile = {false, 3, 10, 0.55};

void tile_load(struct tinywl_server *server) {
	g_tile.on = false;
	g_tile.max = 3;
	g_tile.gap = 10;
	g_tile.master = 0.55;
	char *kdl = cfg_kdl(server, "layout");
	const char *k;
	if (kdl) {
		g_tile.on = (k = strstr(kdl, "tile=")) && k[5] == '1';
		if ((k = strstr(kdl, "max="))) g_tile.max = atoi(k + 4);
		if ((k = strstr(kdl, "gap="))) g_tile.gap = atoi(k + 4);
		if ((k = strstr(kdl, "master="))) g_tile.master = atof(k + 7);
	}
	g_tile.max = g_tile.max < 1 ? 1 : g_tile.max > 8 ? 8 : g_tile.max;
}

bool star_tiled(const struct star *s) {
	return s->tiled ? s->tiled > 0 : g_tile.on;
}

/* The area of a star that its windows may fill, on the output that looks at it, else the primary one. */
static struct wlr_box star_area(struct tinywl_server *server, struct star *s, struct tinywl_output **out) {
	struct tinywl_output *o;
	*out = primary_output(server);
	wl_list_for_each(o, &server->outputs, link) {
		if (o->current_star == s) {
			*out = o;
			break;
		}
	}
	struct wlr_box r = *out ? (*out)->usable : (struct wlr_box){0}, full = *out ? (*out)->full : (struct wlr_box){0};
	double ax, ay;
	star_corner(*out, s, &ax, &ay);
	ax += (r.width ? r.x - full.x : 0) + g_tile.gap;
	ay += (r.height ? r.y - full.y : 0) + g_tile.gap;
	return (struct wlr_box){(int)ax, (int)ay, (r.width ? r.width : STAR_W) - 2 * g_tile.gap, (r.height ? r.height : STAR_H) - 2 * g_tile.gap};
}

static bool in_strip(const struct tinywl_toplevel *tl, const struct star *s) {
	struct wlr_surface *surf = tl_surface((struct tinywl_toplevel *)tl);
	return tl->star == s && !tl_scratch(tl) && tl->mode == 0 && surf && surf->mapped && tl_ready(tl);
}

struct tinywl_toplevel *strip_neighbour(struct tinywl_toplevel *cur, int dx) {
	struct tinywl_server *server = cur->server;
	struct tinywl_toplevel *tl, *prev = NULL;
	bool passed = false;
	wl_list_for_each_reverse(tl, &server->all_toplevels, all_link) {
		if (tl == cur) {
			if (dx < 0) {
				return prev;
			}
			passed = true;
		} else if (in_strip(tl, cur->star)) {
			if (passed) {
				return tl;
			}
			prev = tl;
		}
	}
	return NULL;
}

static void strip_star(struct tinywl_server *server, struct star *s) {
	struct tinywl_toplevel *tl, *focus = NULL;
	wl_list_for_each(tl, &server->toplevels, link) { /* most recently focused first */
		if (tl->star == s && !tl_scratch(tl)) {
			if (tl->mode) {
				return; /* it covers the strip: hold still, so restoring it changes nothing */
			}
			if (in_strip(tl, s)) {
				focus = tl;
				break;
			}
		}
	}
	int n = 0, at = 0;
	wl_list_for_each_reverse(tl, &server->all_toplevels, all_link) {
		if (in_strip(tl, s)) {
			at = tl == focus ? n : at;
			n++;
		}
	}
	/* scroll only as far as it takes to show the focused column, and leave no hole at the end */
	int first = s->strip_first;
	first = at < first ? at : at > first + 1 ? at - 1 : first;
	first = first > n - 2 ? n - 2 : first;
	first = first < 0 ? 0 : first;
	struct tinywl_output *out;
	struct wlr_box a = star_area(server, s, &out);
	int cw = (a.width - g_tile.gap) / 2, i = 0;
	double shift = (first - s->strip_first) * (double)(cw + g_tile.gap);
	s->strip_first = first;
	wl_list_for_each_reverse(tl, &server->all_toplevels, all_link) {
		if (!in_strip(tl, s)) {
			continue;
		}
		int col = i++ - first;
		bool off = col < 0 || col > 1;
		if (!off && shift && !server->motion.reduce) {
			tl->slide_t0 = mono_s();
			tl->slide_dx = shift;
			frames_all(server);
		}
		tl->offstrip = off;
		tl_set_size(tl, n == 1 ? a.width : cw, a.height);
		/* a hidden column waits inside its own star, so nothing takes it for a neighbour's window */
		tl->wx = a.x + (col > 0 ? cw + g_tile.gap : 0);
		tl->wy = a.y;
		layout_toplevel(tl);
	}
}

void tile_star(struct tinywl_server *server, struct star *s) {
	if (!s) {
		return;
	}
	struct tinywl_toplevel *w[8], *tl;
	/* whatever stopped being a column here (strip off, maximized, sent here from a strip) shows again */
	wl_list_for_each(tl, &server->all_toplevels, all_link) {
		if (tl->star == s && tl->offstrip && !(s->strip && in_strip(tl, s))) {
			tl->offstrip = false;
			layout_toplevel(tl);
		}
	}
	if (s->strip) {
		strip_star(server, s);
		return;
	}
	if (!star_tiled(s)) {
		return;
	}
	int n = 0;
	wl_list_for_each_reverse(tl, &server->all_toplevels, all_link) { /* the list has the newest first */
		struct wlr_surface *surf = tl_surface(tl);
		if (tl->star == s && !tl_scratch(tl) && tl->mode == 0 && surf && surf->mapped && tl_ready(tl) && n < g_tile.max) {
			w[n++] = tl;
		}
	}
	if (!n) {
		return;
	}
	struct tinywl_output *out;
	struct wlr_box a = star_area(server, s, &out);
	int gap = g_tile.gap, ax = a.x, ay = a.y, aw = a.width, ah = a.height;
	int mw = n == 1 ? aw : (int)((aw - gap) * g_tile.master);
	for (int i = 0; i < n; i++) {
		int x = ax, y = ay, tw = mw, th = ah;
		if (i > 0) { /* the stack: equal rows to the right of the master */
			int rows = n - 1;
			th = (ah - (rows - 1) * gap) / rows;
			x = ax + mw + gap;
			y = ay + (i - 1) * (th + gap);
			tw = aw - mw - gap;
		}
		tl_set_size(w[i], tw, th);
		w[i]->wx = x;
		w[i]->wy = y;
		layout_toplevel(w[i]);
	}
}
