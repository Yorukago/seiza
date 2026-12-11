/* SEIZA: the per-output camera maths. No wlroots in here, so the tests can cover it.
 *
 * Every output has a camera. Its x, y are relative to the output's top-left corner, in screen pixels. A world
 * point lands on the layout (the plane all outputs share) at
 *     layout = origin + world * zoom - cam
 * where origin is the output's top-left corner in the layout. */
#ifndef SEIZA_CAMERA_H
#define SEIZA_CAMERA_H

#include <stdbool.h>

struct camera {
	double x, y, zoom;
};

struct cbox {
	int x, y, w, h;
};

static inline void cam_to_layout(const struct camera *c, int ox, int oy, double wx, double wy, double *lx, double *ly) {
	*lx = ox + wx * c->zoom - c->x;
	*ly = oy + wy * c->zoom - c->y;
}

static inline void cam_to_world(const struct camera *c, int ox, int oy, double lx, double ly, double *wx, double *wy) {
	*wx = (lx - ox + c->x) / c->zoom;
	*wy = (ly - oy + c->y) / c->zoom;
}

/* The world position that sits at the same layout point under camera `to` as (wx, wy) does under `from`. */
static inline void cam_rehome(const struct camera *from, int fox, int foy, const struct camera *to, int tox, int toy,
		double *wx, double *wy) {
	double lx, ly;
	cam_to_layout(from, fox, foy, *wx, *wy, &lx, &ly);
	cam_to_world(to, tox, toy, lx, ly, wx, wy);
}

/* The overlap of two boxes in `out`; false (and `out` untouched) when they share no area. */
static inline bool cbox_clip(const struct cbox *a, const struct cbox *b, struct cbox *out) {
	int x0 = a->x > b->x ? a->x : b->x, y0 = a->y > b->y ? a->y : b->y;
	int x1 = a->x + a->w < b->x + b->w ? a->x + a->w : b->x + b->w;
	int y1 = a->y + a->h < b->y + b->h ? a->y + a->h : b->y + b->h;
	if (x1 <= x0 || y1 <= y0) {
		return false;
	}
	*out = (struct cbox){x0, y0, x1 - x0, y1 - y0};
	return true;
}

#endif
