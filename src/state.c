/* SEIZA: saving the constellation, and the state published to the satellites. */
#include "seiza.h"

/* SEIZA persistence: the active constellation is rewritten whenever its
 * structure changes (never per frame). A failed save is logged, not fatal. */
int persist_write(struct tinywl_server *server, const char *name, bool make_last) {
	struct constellation c = {0};
	snprintf(c.name, sizeof(c.name), "%s", name);
	struct star *s;
	wl_list_for_each(s, &server->stars, link) {
		if (c.nstars >= CONST_STARS_MAX) {
			break;
		}
		struct cstar *cs = &c.stars[c.nstars++];
		snprintf(cs->name, sizeof(cs->name), "%s", s->name);
		cs->x = s->cx;
		cs->y = s->cy;
		cs->napps = s->napps;
		cs->tiled = s->tiled;
		cs->strip = s->strip;
		/* (links are copied below) */
		memcpy(cs->apps, s->apps, sizeof(cs->apps));
	}
	memcpy(c.links, server->links, sizeof(c.links));
	c.nlinks = server->nlinks;
	char last[32];
	bool last_changed = make_last && (constellation_get_last(server->cfg_dir, last, sizeof(last)) != 0 ||
		strcmp(last, c.name) != 0); /* avoids a second fsync on every autosave */
	if (constellation_save(&c, server->cfg_dir) != 0 ||
			(last_changed && constellation_set_last(server->cfg_dir, c.name) != 0)) {
		wlr_log(WLR_ERROR, "seiza: could not save constellation '%s' in %s",
			c.name, server->cfg_dir);
		return -1;
	}
	return 0;
}

void persist_save(struct tinywl_server *server) {
	persist_write(server, server->constellation_name, true);
}

/* Build the stars of `c` and make the first one current. */
void persist_apply(struct tinywl_server *server, const struct constellation *c) {
	snprintf(server->constellation_name, sizeof(server->constellation_name), "%s", c->name);
	memcpy(server->links, c->links, sizeof(server->links));
	server->nlinks = c->nlinks;
	for (int i = 0; i < c->nstars; i++) {
		struct star *s = star_create_at(server, c->stars[i].name, c->stars[i].x, c->stars[i].y);
		s->napps = c->stars[i].napps;
		s->tiled = c->stars[i].tiled;
		s->strip = c->stars[i].strip;
		memcpy(s->apps, c->stars[i].apps, sizeof(s->apps));
	}
	struct star *first = wl_container_of(server->stars.next, first, link);
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		o->current_star = first;
	}
	/* An older file named a figure and the point each star held: turn that into threads. */
	struct figure f;
	if (c->nlinks == 0 && c->figure[0] && figure_find(server->cfg_dir, c->figure, &f) == 0) {
		for (int l = 0; l < f.nlinks && server->nlinks < CONST_LINKS_MAX; l++) {
			int ends[2] = {-1, -1};
			for (int i = 0; i < c->nstars; i++) {
				for (int e = 0; e < 2; e++) {
					if (c->stars[i].fig_point == f.links[l][e] + 1) {
						ends[e] = i;
					}
				}
			}
			if (ends[0] >= 0 && ends[1] >= 0) {
				server->links[server->nlinks][0] = ends[0];
				server->links[server->nlinks++][1] = ends[1];
			}
		}
	}
}

/* Startup: open the constellation named in `last`, else the default one. */
void persist_startup(struct tinywl_server *server) {
	struct constellation c;
	char name[32];
	constellation_config_dir(server->cfg_dir, sizeof(server->cfg_dir));
	if (constellation_get_last(server->cfg_dir, name, sizeof(name)) != 0 ||
			constellation_load(server->cfg_dir, name, &c) != 0) {
		/* Don't start a blank 'default' over a real saved one: autosave would overwrite it. */
		if (constellation_load(server->cfg_dir, "default", &c) != 0) {
			wlr_log(WLR_INFO, "seiza: no usable saved constellation, starting 'default'");
			constellation_default(&c);
		}
	}
	persist_apply(server, &c);
}

/* Append `s` to buf as a JSON string. */
static size_t json_str(char *buf, size_t n, size_t at, const char *s) {
	at += snprintf(buf + at, n - at, "\"");
	for (; *s && at + 8 < n; s++) {
		if (*s == '"' || *s == '\\') {
			buf[at++] = '\\';
		}
		if ((unsigned char)*s >= 0x20) {
			buf[at++] = *s;
		}
	}
	buf[at] = '\0';
	return at + snprintf(buf + at, n - at, "\"");
}

/* The active keyboard layout by its configured name ("pt"), or nothing when there is only one to be in. */
static void active_layout(struct tinywl_server *server, char *out, size_t n) {
	out[0] = '\0';
	if (wl_list_empty(&server->keyboards)) {
		return;
	}
	struct tinywl_keyboard *k = wl_container_of(server->keyboards.next, k, link);
	struct wlr_keyboard *kb = k->wlr_keyboard;
	const char *list = server->kb_picked[0] ? server->kb_picked
		: server->kb_layout[0] ? server->kb_layout : getenv("XKB_DEFAULT_LAYOUT");
	if (!list || !kb->keymap || xkb_keymap_num_layouts(kb->keymap) < 2) {
		return;
	}
	for (xkb_layout_index_t i = xkb_state_serialize_layout(kb->xkb_state, XKB_STATE_LAYOUT_EFFECTIVE); i && list; i--) {
		list = strchr(list, ',');
		list = list ? list + 1 : NULL;
	}
	if (list) {
		snprintf(out, n, "%.*s", (int)strcspn(list, ","), list);
	}
}

/* Tell subscribers (satellites) the state they draw from. Screen position of a
 * world point is  world * zoom - cam;  star boxes are centered on x,y. Call
 * whenever any of this may have changed: ipc_publish drops repeats. */
void publish_state(struct tinywl_server *server) {
	static char buf[16384];
	double sw, sh;
	struct tinywl_output *po = primary_output(server); /* the top-level fields are the primary output's */
	struct camera pc = po ? po->cam : (struct camera){0, 0, 1.0};
	sw = 960, sh = 540;
	if (po) {
		output_half(po, &sw, &sh);
	}
	size_t at = snprintf(buf, sizeof(buf), "{\"constellation\":");
	at = json_str(buf, sizeof(buf), at, server->constellation_name);
	char layout[16];
	active_layout(server, layout, sizeof(layout));
	at += snprintf(buf + at, sizeof(buf) - at, ",\"layout\":");
	at = json_str(buf, sizeof(buf), at, layout);
	at += snprintf(buf + at, sizeof(buf) - at, ",\"current\":");
	at = json_str(buf, sizeof(buf), at, po && po->current_star ? po->current_star->name : "");
	at += snprintf(buf + at, sizeof(buf) - at,
		",\"overview\":%s,\"zoom\":%.4f,\"cam\":[%.1f,%.1f],\"screen\":[%.0f,%.0f],\"outputs\":[",
		po && po->overview ? "true" : "false", pc.zoom, pc.x, pc.y, sw * 2, sh * 2);
	struct tinywl_output *o; /* every monitor's own view; the fields above are the primary's */
	wl_list_for_each(o, &server->outputs, link) {
		struct wlr_box ob;
		output_box(o, &ob);
		at += snprintf(buf + at, sizeof(buf) - at, "%s{\"name\":", o->link.prev == &server->outputs ? "" : ",");
		at = json_str(buf, sizeof(buf), at, o->wlr_output->name);
		at += snprintf(buf + at, sizeof(buf) - at, ",\"x\":%d,\"y\":%d,\"screen\":[%d,%d],\"current\":", ob.x, ob.y, ob.width, ob.height);
		at = json_str(buf, sizeof(buf), at, o->current_star ? o->current_star->name : "");
		at += snprintf(buf + at, sizeof(buf) - at, ",\"overview\":%s,\"zoom\":%.4f,\"cam\":[%.1f,%.1f]}",
			o->overview ? "true" : "false", o->cam.zoom, o->cam.x, o->cam.y);
	}
	at += snprintf(buf + at, sizeof(buf) - at, "],\"stars\":[");
	struct star *st;
	wl_list_for_each(st, &server->stars, link) {
		int windows = 0;
		struct tinywl_toplevel *tl;
		wl_list_for_each(tl, &server->toplevels, link) {
			windows += tl->star == st && !tl_scratch(tl);
		}
		at += snprintf(buf + at, sizeof(buf) - at, "%s{\"name\":", st->link.prev == &server->stars ? "" : ",");
		at = json_str(buf, sizeof(buf), at, st->name);
		at += snprintf(buf + at, sizeof(buf) - at, ",\"x\":%.0f,\"y\":%.0f,\"w\":%d,\"h\":%d,\"windows\":%d,\"rgb\":[%.3f,%.3f,%.3f]}",
			st->cx, st->cy, STAR_W, STAR_H, windows,
			st->color[0], st->color[1], st->color[2]);
		if (at + 200 >= sizeof(buf)) {
			wlr_log(WLR_ERROR, "seiza: too many stars for the state buffer, subscribers keep the last state");
			return; /* does not fit: keep the last good state rather than send half */
		}
	}
	/* threads, as pairs of indexes into `stars` */
	at += snprintf(buf + at, sizeof(buf) - at, "],\"links\":[");
	for (int l = 0; l < server->nlinks && at + 40 < sizeof(buf); l++) {
		at += snprintf(buf + at, sizeof(buf) - at, "%s[%d,%d]", l ? "," : "", server->links[l][0], server->links[l][1]);
	}
	snprintf(buf + at, sizeof(buf) - at, "]}");
	ipc_publish(buf);
}
