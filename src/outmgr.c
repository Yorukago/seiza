/* SEIZA: wlr-output-management. wlr-randr, kanshi and nwg-displays can list the monitors and change their mode,
 * rotation and refresh. Not offered, and refused when asked: changing the scale (that is screen { scale } in seiza.kdl) and switching a monitor off.
 * Positions are ignored: seiza lines the monitors up itself (arrange_outputs). */
#include "seiza.h"

/* Tells the clients what the monitors look like now. Called whenever they could have changed. */
void outmgr_publish(struct tinywl_server *server) {
	struct wlr_output_configuration_v1 *cfg = server->outmgr ? wlr_output_configuration_v1_create() : NULL;
	if (!cfg) {
		return;
	}
	struct tinywl_output *o;
	wl_list_for_each(o, &server->outputs, link) {
		struct wlr_output_configuration_head_v1 *h = wlr_output_configuration_head_v1_create(cfg, o->wlr_output);
		struct wlr_box b;
		if (h && wlr_output_layout_get(server->output_layout, o->wlr_output)) {
			wlr_output_layout_get_box(server->output_layout, o->wlr_output, &b);
			h->state.x = b.x;
			h->state.y = b.y;
		}
	}
	wlr_output_manager_v1_set_configuration(server->outmgr, cfg); /* takes the configuration over */
}

/* Checks every head, and when `apply` is set commits them. All or nothing as far as the checks go. */
static bool outmgr_run(struct tinywl_server *server, struct wlr_output_configuration_v1 *cfg, bool apply) {
	struct wlr_output_configuration_head_v1 *h;
	wl_list_for_each(h, &cfg->heads, link) {
		if (!h->state.enabled || fabsf(h->state.scale - h->state.output->scale) > 0.001f) {
			return false;
		}
		struct wlr_output_state st;
		wlr_output_state_init(&st);
		wlr_output_head_v1_state_apply(&h->state, &st);
		bool ok = wlr_output_test_state(h->state.output, &st);
		wlr_output_state_finish(&st);
		if (!ok) {
			return false;
		}
	}
	if (!apply) {
		return true;
	}
	bool ok = true;
	wl_list_for_each(h, &cfg->heads, link) {
		struct wlr_output_state st;
		wlr_output_state_init(&st);
		wlr_output_head_v1_state_apply(&h->state, &st);
		ok &= wlr_output_commit_state(h->state.output, &st);
		wlr_output_state_finish(&st);
	}
	arrange_outputs(server); /* a new size moves everything: the row, the corners, what is clipped */
	relayout_all(server);
	return ok;
}

static void outmgr_answer(struct tinywl_server *server, struct wlr_output_configuration_v1 *cfg, bool apply) {
	if (outmgr_run(server, cfg, apply)) {
		wlr_output_configuration_v1_send_succeeded(cfg);
	} else {
		wlr_output_configuration_v1_send_failed(cfg);
	}
	wlr_output_configuration_v1_destroy(cfg);
}

static void on_apply(struct wl_listener *l, void *data) {
	struct tinywl_server *server = wl_container_of(l, server, outmgr_apply);
	outmgr_answer(server, data, true);
}

static void on_test(struct wl_listener *l, void *data) {
	struct tinywl_server *server = wl_container_of(l, server, outmgr_test);
	outmgr_answer(server, data, false);
}

void outmgr_init(struct tinywl_server *server) {
	server->outmgr = wlr_output_manager_v1_create(server->wl_display);
	server->outmgr_apply.notify = on_apply;
	wl_signal_add(&server->outmgr->events.apply, &server->outmgr_apply);
	server->outmgr_test.notify = on_test;
	wl_signal_add(&server->outmgr->events.test, &server->outmgr_test);
}
