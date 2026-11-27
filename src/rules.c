/* SEIZA: window rules. */
#include "seiza.h"

/* Window rules from `seiza-conf export rules`: tab-separated key=value lines. The first match wins. */
#define RULES_MAX 64
static struct rule {
	char app[64], title[64], star[32];
	int mode; /* 0 as it opens, 1 maximize */
	int w, h;
} g_rules[RULES_MAX];
static int g_nrules;

void rules_load(struct tinywl_server *server) {
	g_nrules = 0;
	char *kdl = cfg_kdl(server, "rules");
	for (char *save, *line = kdl ? strtok_r(kdl, "\n", &save) : NULL; line && g_nrules < RULES_MAX; line = strtok_r(NULL, "\n", &save)) {
		struct rule *r = &g_rules[g_nrules];
		memset(r, 0, sizeof(*r));
		for (char *s2, *f = strtok_r(line, "\t", &s2); f; f = strtok_r(NULL, "\t", &s2)) {
			if (!strncmp(f, "app=", 4)) snprintf(r->app, sizeof(r->app), "%s", f + 4);
			else if (!strncmp(f, "title=", 6)) snprintf(r->title, sizeof(r->title), "%s", f + 6);
			else if (!strncmp(f, "star=", 5)) snprintf(r->star, sizeof(r->star), "%s", f + 5);
			else if (!strcmp(f, "mode=maximize")) r->mode = 1;
			else if (!strncmp(f, "w=", 2)) r->w = atoi(f + 2);
			else if (!strncmp(f, "h=", 2)) r->h = atoi(f + 2);
		}
		g_nrules += r->app[0] || r->title[0];
	}
}

/* A window has just mapped: the first rule that fits sends it to its star, sizes it, maybe maximizes it.
 * A star name nobody has leaves it where it opened. */
void rules_apply(struct tinywl_toplevel *tl) {
	const char *app = tl->xsurface ? tl->xsurface->class : tl->xdg_toplevel ? tl->xdg_toplevel->app_id : NULL;
	const char *title = tl->xsurface ? tl->xsurface->title : tl->xdg_toplevel ? tl->xdg_toplevel->title : NULL;
	for (int i = 0; i < g_nrules; i++) {
		struct rule *r = &g_rules[i];
		if ((r->app[0] && (!app || strcasecmp(app, r->app))) || (r->title[0] && (!title || !strcasestr(title, r->title)))) {
			continue;
		}
		struct star *to = NULL, *s;
		wl_list_for_each(s, &tl->server->stars, link) {
			to = !to && r->star[0] && !strcmp(s->name, r->star) ? s : to;
		}
		if (to && to != tl->star) {
			int n = 0;
			struct tinywl_toplevel *o;
			wl_list_for_each(o, &tl->server->toplevels, link) {
				n += o->star == to;
			}
			tl->star = to;
			tl->wx = to->cx - STAR_W / 2.0 + 60 + 40 * (n % 8);
			tl->wy = to->cy - STAR_H / 2.0 + 60 + 40 * (n % 8);
		}
		if (r->w > 0 && r->h > 0) {
			tl_set_size(tl, r->w, r->h);
		}
		layout_toplevel(tl);
		if (r->mode == 1) {
			toplevel_set_mode(tl, 1);
		}
		return;
	}
}
