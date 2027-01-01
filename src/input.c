/* SEIZA: keyboards, new input devices, key bindings, seat requests. */
#include "seiza.h"

/* True while the focused window holds the shortcuts for itself. */
static bool shortcuts_inhibited(struct tinywl_server *server) {
	struct wlr_keyboard_shortcuts_inhibitor_v1 *i;
	wl_list_for_each(i, &server->shortcuts_inhibit->inhibitors, link) {
		if (i->active && i->surface == server->seat->keyboard_state.focused_surface) {
			return true;
		}
	}
	return false;
}

/* Run the binding for this key combo, if there is one. True if it was one. */
bool handle_keybinding(struct tinywl_server *server, uint32_t mods, xkb_keysym_t sym) {
	/* Super+Escape (and Alt+Escape) quit, even if the keys file is broken or rebinds them. Not while a lock screen is
	 * up: that would let anyone end the session. With the lock screen gone it stays the way out (there is no VT switching). */
	if ((mods == KMOD_SUPER || mods == KMOD_ALT) && xkb_keysym_to_lower(sym) == XKB_KEY_Escape && !server->lock) {
		op_quit(server);
		return true;
	}
	const struct binding *b = keys_find(&server->keys, mods, sym);
	/* a locked session gets no compositor keys, only the lock client; if that died, the lock key brings it back */
	bool relock = b && !server->lock && !strcmp(b->cmd, "seiza-lock");
	if (!b || (server->locked && !relock) || shortcuts_inhibited(server)) {
		return false;
	}
	char reply[128];
	if (cmd_run(&seiza_ops, server, b->cmd, reply, sizeof(reply)) != 0) {
		wlr_log(WLR_INFO, "seiza: %s -> %s", b->cmd, reply);
	}
	return true;
}

void keyboard_handle_key(
		struct wl_listener *listener, void *data) {
	/* This event is raised when a key is pressed or released. */
	struct tinywl_keyboard *keyboard =
		wl_container_of(listener, keyboard, key);
	struct tinywl_server *server = keyboard->server;
	struct wlr_keyboard_key_event *event = data;
	idle_activity(server);
	struct wlr_seat *seat = server->seat;

	/* Translate libinput keycode -> xkbcommon */
	uint32_t keycode = event->keycode + 8;
	/* Get a list of keysyms based on the keymap for this keyboard */
	const xkb_keysym_t *syms;
	int nsyms = xkb_state_key_get_syms(
			keyboard->wlr_keyboard->xkb_state, keycode, &syms);

	bool handled = false;
	uint32_t wm = wlr_keyboard_get_modifiers(keyboard->wlr_keyboard);
	uint32_t modifiers = ((wm & WLR_MODIFIER_SHIFT) ? KMOD_SHIFT : 0) |
		((wm & WLR_MODIFIER_CTRL) ? KMOD_CTRL : 0) |
		((wm & WLR_MODIFIER_ALT) ? KMOD_ALT : 0) |
		((wm & WLR_MODIFIER_LOGO) ? KMOD_SUPER : 0); /* caps/num lock don't count */
	if (event->state == WL_KEYBOARD_KEY_STATE_PRESSED) {
		/* A pressed key is tried as a compositor keybinding first. */
		for (int i = 0; i < nsyms; i++) {
			/* Ctrl+Alt+F1..F12 arrive as these; they must work even locked, as the way out of a stuck session */
			if (server->session && syms[i] >= XKB_KEY_XF86Switch_VT_1 && syms[i] <= XKB_KEY_XF86Switch_VT_12) {
				wlr_session_change_vt(server->session, syms[i] - XKB_KEY_XF86Switch_VT_1 + 1);
				handled = true;
				continue;
			}
			handled = handle_keybinding(server, modifiers, syms[i]) || handled;
		}
		/* Shift turns "1" into "!", so a bind like Super+Shift+1 is looked up by the unshifted key */
		const xkb_keysym_t *base;
		struct wlr_keyboard *kb = keyboard->wlr_keyboard;
		if (!handled && (modifiers & KMOD_SHIFT) && xkb_keymap_key_get_syms_by_level(kb->keymap, keycode,
				xkb_state_key_get_layout(kb->xkb_state, keycode), 0, &base) == 1) {
			handled = handle_keybinding(server, modifiers, base[0]);
		}
	}

	if (!handled) {
		/* Otherwise, we pass it along to the client. */
		wlr_seat_set_keyboard(seat, keyboard->wlr_keyboard);
		wlr_seat_keyboard_notify_key(seat, event->time_msec,
			event->keycode, event->state);
	}
}

void keyboard_handle_destroy(struct wl_listener *listener, void *data) {
	/* This event is raised by the keyboard base wlr_input_device to signal
	 * the destruction of the wlr_keyboard. It will no longer receive events
	 * and should be destroyed.
	 */
	struct tinywl_keyboard *keyboard =
		wl_container_of(listener, keyboard, destroy);
	wl_list_remove(&keyboard->modifiers.link);
	wl_list_remove(&keyboard->key.link);
	wl_list_remove(&keyboard->destroy.link);
	wl_list_remove(&keyboard->link);
	free(keyboard);
}

/* input { } from seiza.kdl: what libinput is told about touchpads and mice, and how fast held keys repeat. */
static struct { bool tap, dwt, left_handed, natural, mouse_natural; double accel; int rate, delay; } g_input = {true, true, false, false, false, 0, 25, 600};

void server_new_keyboard(struct tinywl_server *server,
		struct wlr_input_device *device) {
	struct wlr_keyboard *wlr_keyboard = wlr_keyboard_from_input_device(device);

	struct tinywl_keyboard *keyboard = calloc(1, sizeof(*keyboard));
	keyboard->server = server;
	keyboard->wlr_keyboard = wlr_keyboard;

	/* A virtual keyboard (wtype...) sends its own keymap, so it keeps it and stays out of server->keyboards,
	 * whose members get the configured layout pushed onto them. */
	bool virt = wlr_input_device_get_virtual_keyboard(device) != NULL;
	if (!virt) {
		/* An unknown layout would leave the keyboard without a keymap, so fall back to xkb's own default. */
		if (keyboard_set_layout(wlr_keyboard, server->kb_layout[0] ? server->kb_layout : NULL) != 0) {
			keyboard_set_layout(wlr_keyboard, NULL);
		}
		wlr_keyboard_set_repeat_info(wlr_keyboard, g_input.rate, g_input.delay);
	}

	/* Here we set up listeners for keyboard events. */
	keyboard->modifiers.notify = keyboard_handle_modifiers;
	wl_signal_add(&wlr_keyboard->events.modifiers, &keyboard->modifiers);
	keyboard->key.notify = keyboard_handle_key;
	wl_signal_add(&wlr_keyboard->events.key, &keyboard->key);
	keyboard->destroy.notify = keyboard_handle_destroy;
	wl_signal_add(&device->events.destroy, &keyboard->destroy);

	if (virt) {
		wl_list_init(&keyboard->link); /* so the destroy handler can still unlink it */
		if (!wlr_seat_get_keyboard(server->seat)) { /* no physical keyboard: focus needs one on the seat */
			wlr_seat_set_keyboard(server->seat, wlr_keyboard);
		}
	} else {
		wlr_seat_set_keyboard(server->seat, keyboard->wlr_keyboard);
	}
	publish_state(server);
	if (server->locked && server->lock && !wl_list_empty(&server->lock->surfaces)) {
		struct wlr_session_lock_surface_v1 *ls = wl_container_of(server->lock->surfaces.next, ls, link);
		lock_focus(server, ls->surface);
	}
	if (virt) {
		return;
	}
	/* And add the keyboard to our list of keyboards */
	wl_list_insert(&server->keyboards, &keyboard->link);
}

void server_new_virtual_keyboard(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(listener, server, new_virtual_keyboard);
	struct wlr_virtual_keyboard_v1 *vkb = data;
	server_new_keyboard(server, &vkb->keyboard.base);
	wlr_seat_set_capabilities(server->seat, server->seat->capabilities | WL_SEAT_CAPABILITY_KEYBOARD);
}

static void pointer_apply(struct libinput_device *li) {
	if (libinput_device_config_tap_get_finger_count(li) > 0) { /* libinput leaves tap-to-click off */
		libinput_device_config_tap_set_enabled(li, g_input.tap ? LIBINPUT_CONFIG_TAP_ENABLED : LIBINPUT_CONFIG_TAP_DISABLED);
	}
	if (libinput_device_config_scroll_has_natural_scroll(li)) {
		/* a touchpad is what has tap fingers; everything else with natural scroll is a mouse */
		bool touchpad = libinput_device_config_tap_get_finger_count(li) > 0;
		libinput_device_config_scroll_set_natural_scroll_enabled(li, touchpad ? g_input.natural : g_input.mouse_natural);
	}
	if (libinput_device_config_dwt_is_available(li)) {
		libinput_device_config_dwt_set_enabled(li, g_input.dwt ? LIBINPUT_CONFIG_DWT_ENABLED : LIBINPUT_CONFIG_DWT_DISABLED);
	}
	if (libinput_device_config_left_handed_is_available(li)) {
		libinput_device_config_left_handed_set(li, g_input.left_handed);
	}
	if (libinput_device_config_accel_is_available(li)) {
		libinput_device_config_accel_set_speed(li, g_input.accel);
	}
}

void input_cfg_load(struct tinywl_server *server) {
	g_input.tap = true;
	g_input.dwt = true;
	g_input.left_handed = false;
	g_input.natural = false;
	g_input.mouse_natural = false;
	g_input.accel = 0;
	g_input.rate = 25;
	g_input.delay = 600;
	char *kdl = cfg_kdl(server, "input");
	const char *k;
	if (kdl) {
		if ((k = strstr(kdl, "tap="))) g_input.tap = k[4] == '1';
		if ((k = strstr(kdl, "disable_while_typing="))) g_input.dwt = k[21] == '1';
		if ((k = strstr(kdl, "left_handed="))) g_input.left_handed = k[12] == '1';
		if ((k = strstr(kdl, "natural_scroll="))) g_input.natural = k[15] == '1';
		if ((k = strstr(kdl, "mouse_natural="))) g_input.mouse_natural = k[14] == '1';
		if ((k = strstr(kdl, "accel="))) g_input.accel = atof(k + 6);
		if ((k = strstr(kdl, "repeat_rate="))) g_input.rate = atoi(k + 12);
		if ((k = strstr(kdl, "repeat_delay="))) g_input.delay = atoi(k + 13);
	}
	g_input.accel = g_input.accel < -1 ? -1 : g_input.accel > 1 ? 1 : g_input.accel;
	g_input.rate = g_input.rate < 1 ? 1 : g_input.rate > 100 ? 100 : g_input.rate;
	g_input.delay = g_input.delay < 100 ? 100 : g_input.delay > 2000 ? 2000 : g_input.delay;
	if (!server->pointers.next) { /* startup: the lists are not set up yet, and no device exists */
		return;
	}
	struct tinywl_pointer *p;
	wl_list_for_each(p, &server->pointers, link) {
		pointer_apply(p->li);
	}
	struct tinywl_keyboard *kb;
	wl_list_for_each(kb, &server->keyboards, link) {
		wlr_keyboard_set_repeat_info(kb->wlr_keyboard, g_input.rate, g_input.delay);
	}
}

static void pointer_handle_destroy(struct wl_listener *listener, void *data) {
	(void)data;
	struct tinywl_pointer *p = wl_container_of(listener, p, destroy);
	wl_list_remove(&p->destroy.link);
	wl_list_remove(&p->link);
	free(p);
}

void server_new_pointer(struct tinywl_server *server,
		struct wlr_input_device *device) {
	/* We don't do anything special with pointers. All of our pointer handling
	 * is proxied through wlr_cursor. On another compositor, you might take this
	 * opportunity to do libinput configuration on the device to set
	 * acceleration, etc. */
	if (wlr_input_device_is_libinput(device)) {
		struct tinywl_pointer *p = calloc(1, sizeof(*p));
		p->li = wlr_libinput_get_device_handle(device);
		p->destroy.notify = pointer_handle_destroy;
		wl_signal_add(&device->events.destroy, &p->destroy);
		wl_list_insert(&server->pointers, &p->link);
		pointer_apply(p->li);
	}
	wlr_cursor_attach_input_device(server->cursor, device);
}

void server_new_input(struct wl_listener *listener, void *data) {
	/* This event is raised by the backend when a new input device becomes
	 * available. */
	struct tinywl_server *server =
		wl_container_of(listener, server, new_input);
	struct wlr_input_device *device = data;
	switch (device->type) {
	case WLR_INPUT_DEVICE_KEYBOARD:
		server_new_keyboard(server, device);
		break;
	case WLR_INPUT_DEVICE_POINTER:
		server_new_pointer(server, device);
		break;
	default:
		break;
	}
	/* We need to let the wlr_seat know what our capabilities are, which is
	 * communiciated to the client. In TinyWL we always have a cursor, even if
	 * there are no pointer devices, so we always include that capability. */
	uint32_t caps = WL_SEAT_CAPABILITY_POINTER;
	if (!wl_list_empty(&server->keyboards)) {
		caps |= WL_SEAT_CAPABILITY_KEYBOARD;
	}
	wlr_seat_set_capabilities(server->seat, caps);
}

void server_new_virtual_pointer(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(listener, server, new_virtual_pointer);
	struct wlr_virtual_pointer_v1_new_pointer_event *event = data;
	server_new_pointer(server, &event->new_pointer->pointer.base);
}

void seat_request_cursor(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(
			listener, server, request_cursor);
	/* This event is raised by the seat when a client provides a cursor image */
	struct wlr_seat_pointer_request_set_cursor_event *event = data;
	struct wlr_seat_client *focused_client =
		server->seat->pointer_state.focused_client;
	/* This can be sent by any client, so we check to make sure this one is
	 * actually has pointer focus first. */
	if (focused_client == event->seat_client) {
		/* Once we've vetted the client, we can tell the cursor to use the
		 * provided surface as the cursor image. It will set the hardware cursor
		 * on the output that it's currently on and continue to do so as the
		 * cursor moves between outputs. */
		wlr_cursor_set_surface(server->cursor, event->surface,
				event->hotspot_x, event->hotspot_y);
	}
}

void seat_request_shape(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(listener, server, request_shape);
	struct wlr_cursor_shape_manager_v1_request_set_shape_event *event = data;
	/* only the client that has the pointer may change it, as with a cursor surface */
	if (event->device_type == WLR_CURSOR_SHAPE_MANAGER_V1_DEVICE_TYPE_POINTER &&
			server->seat->pointer_state.focused_client == event->seat_client) {
		wlr_cursor_set_xcursor(server->cursor, server->cursor_mgr, wlr_cursor_shape_v1_name(event->shape));
	}
}

/* A program asks to be shown (a link clicked in a chat app, a notification): fly to its star and focus it. */
void seat_request_activate(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(listener, server, request_activate);
	struct wlr_xdg_activation_v1_request_activate_event *event = data;
	struct tinywl_toplevel *tl;
	wl_list_for_each(tl, &server->toplevels, link) {
		if (tl_surface(tl) == event->surface) {
			if (tl->star && tl->home && tl->star != tl->home->current_star) {
				fly_to_star(tl->home, tl->star);
			}
			focus_toplevel(tl);
			return;
		}
	}
}

/* A program (a game, through XWayland) can lock the pointer: it then reads raw motion and the cursor stays put.
 * shortcut: only a lock holds the pointer, a confine is accepted but not enforced; upgrade if a game needs real confinement. */
void constraint_destroyed(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(listener, server, constraint_destroy);
	wl_list_remove(&server->constraint_destroy.link);
	server->constraint = NULL;
}

void constraint_set(struct tinywl_server *server, struct wlr_pointer_constraint_v1 *c) {
	if (server->constraint == c) {
		return;
	}
	if (server->constraint) {
		wl_list_remove(&server->constraint_destroy.link);
		wlr_pointer_constraint_v1_send_deactivated(server->constraint);
	}
	server->constraint = c;
	if (c) {
		server->constraint_destroy.notify = constraint_destroyed;
		wl_signal_add(&c->events.destroy, &server->constraint_destroy);
		wlr_pointer_constraint_v1_send_activated(c);
	}
}

void server_new_constraint(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(listener, server, new_constraint);
	struct wlr_pointer_constraint_v1 *c = data;
	if (c->surface == server->seat->pointer_state.focused_surface) { /* asked for while already pointed at */
		constraint_set(server, c);
	}
}

bool pointer_locked(const struct tinywl_server *server) {
	return server->constraint && server->constraint->type == WLR_POINTER_CONSTRAINT_V1_LOCKED
		&& server->cursor_mode == TINYWL_CURSOR_PASSTHROUGH;
}

void seat_pointer_focus_change(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(
			listener, server, pointer_focus_change);
	/* This event is raised when the pointer focus is changed, including when the
	 * client is closed. We set the cursor image to its default if target surface
	 * is NULL */
	struct wlr_seat_pointer_focus_change_event *event = data;
	if (event->new_surface == NULL) {
		wlr_cursor_set_xcursor(server->cursor, server->cursor_mgr, "default");
	}
	constraint_set(server, event->new_surface ? wlr_pointer_constraints_v1_constraint_for_surface(server->constraints, event->new_surface, server->seat) : NULL);
}

void seat_request_set_selection(struct wl_listener *listener, void *data) {
	/* This event is raised by the seat when a client wants to set the selection,
	 * usually when the user copies something. wlroots allows compositors to
	 * ignore such requests if they so choose, but in tinywl we always honor
	 */
	struct tinywl_server *server = wl_container_of(
			listener, server, request_set_selection);
	struct wlr_seat_request_set_selection_event *event = data;
	wlr_seat_set_selection(server->seat, event->source, event->serial);
}

void seat_request_set_primary_selection(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(listener, server, request_set_primary_selection);
	struct wlr_seat_request_set_primary_selection_event *event = data;
	wlr_seat_set_primary_selection(server->seat, event->source, event->serial);
}

/* A drag only starts from a button that is really held on the program that asks. */
void seat_request_start_drag(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(listener, server, request_start_drag);
	struct wlr_seat_request_start_drag_event *event = data;
	if (wlr_seat_validate_pointer_grab_serial(server->seat, event->origin, event->serial)) {
		wlr_seat_start_pointer_drag(server->seat, event->drag, event->serial);
	} else {
		wlr_data_source_destroy(event->drag->source);
	}
}

void seat_start_drag(struct wl_listener *listener, void *data) {
	struct tinywl_server *server = wl_container_of(listener, server, start_drag);
	struct wlr_drag *drag = data;
	if (drag->icon) { /* the scene removes it when the drag ends */
		wlr_scene_drag_icon_create(server->drag_icons, drag->icon);
		wlr_scene_node_set_position(&server->drag_icons->node, server->cursor->x, server->cursor->y);
	}
}
