/* SEIZA: how the camera moves. `~/.config/seiza/motion`, lines of `key=value`:
 *     pan_secs = 0.35          how long a pan or fly takes
 *     easing   = drift         drift (fast, then settles), glide (slow at both ends), float (even slower start),
 *                              or the name of a Hyprland curve (motion_curve): expressiveFastSpatial bounces
 *     curve    = 0.4,0,0.2,1   a custom cubic-bezier (x1,y1,x2,y2) for the pan, wins over `easing`
 *     open_secs / close_secs   how long a window takes to open (0.3) and to close (0.2)
 *     open_curve / close_curve a curve name or x1,y1,x2,y2 for them
 *     reduce   = 1             no gliding: the camera jumps */
#ifndef SEIZA_MOTION_H
#define SEIZA_MOTION_H
#include <stdbool.h>

enum { EASE_DRIFT, EASE_GLIDE, EASE_FLOAT };

struct motion {
	double pan_secs;
	int easing;
	const double *curve; /* a named bezier from motion_curve, used instead of `easing` when set */
	int reduce;
	double pan_c[4]; /* the bezier `curve` points at */
	double open_secs, close_secs; /* how long a window takes to open and to close */
	double open_c[4], close_c[4];  /* their curves */
};

void motion_defaults(struct motion *m);

/* Apply the lines of `text` on top of `m`; bad lines are skipped. */
void motion_parse(const char *text, struct motion *m);

/* A CSS cubic-bezier c = {x1, y1, x2, y2}: time p in 0..1 -> eased value (above 1 = overshoot, the bounce). */
double motion_bezier(const double c[4], double p);

/* Fill out from a curve name or "x1,y1,x2,y2"; false (out untouched) for anything else. */
bool motion_curve_parse(const char *s, double out[4]);

/* The curves of the user's Hyprland rice by name ("emphasizedDecel", "expressiveFastSpatial", ...); NULL if unknown. */
const double *motion_curve(const char *name);

/* How long a pan takes, and the eased progress for p in 0..1. */
double motion_duration(const struct motion *m);
double motion_ease(const struct motion *m, double p);

#endif
