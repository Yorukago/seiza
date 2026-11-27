/* SEIZA: tiling. */
#include "seiza.h"

/* Tiling: the first `max` windows of a star (oldest first) fill the area the bar leaves, a master on the left and the
 * others stacked on the right. Windows beyond max, and maximized ones, are left where they are.
 * shortcut: no scrolling strip for the windows beyond max yet. */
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

void tile_star(struct tinywl_server *server, struct star *s) {
	if (!s || !star_tiled(s)) {
		return;
	}
	struct tinywl_toplevel *w[8], *tl;
	int n = 0;
	wl_list_for_each_reverse(tl, &server->all_toplevels, all_link) { /* the list has the newest first */
		struct wlr_surface *surf = tl_surface(tl);
		if (tl->star == s && tl->mode == 0 && surf && surf->mapped && tl_ready(tl) && n < g_tile.max) {
			w[n++] = tl;
		}
	}
	if (!n) {
		return;
	}
	struct wlr_box r = server->usable;
	int gap = g_tile.gap;
	double ax = s->cx - STAR_W / 2.0 + (r.width ? r.x - server->full.x : 0) + gap;
	double ay = s->cy - STAR_H / 2.0 + (r.height ? r.y - server->full.y : 0) + gap;
	int aw = (r.width ? r.width : STAR_W) - 2 * gap, ah = (r.height ? r.height : STAR_H) - 2 * gap;
	int mw = n == 1 ? aw : (int)((aw - gap) * g_tile.master);
	for (int i = 0; i < n; i++) {
		int x = (int)ax, y = (int)ay, tw = mw, th = ah;
		if (i > 0) { /* the stack: equal rows to the right of the master */
			int rows = n - 1;
			th = (ah - (rows - 1) * gap) / rows;
			x = (int)ax + mw + gap;
			y = (int)ay + (i - 1) * (th + gap);
			tw = aw - mw - gap;
		}
		tl_set_size(w[i], tw, th);
		struct wlr_box g = tl_geometry(w[i]);
		w[i]->wx = x - g.x;
		w[i]->wy = y - g.y;
		layout_toplevel(w[i]);
	}
}
