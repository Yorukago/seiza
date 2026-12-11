//! The prompt window: a small card in the middle of the screen asking for a password. It stays up while the
//! password is checked (polkit's helper takes a couple of seconds over a wrong one), asks again after a wrong
//! one, and exits 0 once the password was right, 1 if cancelled or out of tries.

use seiza_common::{draw::Canvas, kit::Anim};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::client::{
        globals::registry_queue_init,
        protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        Connection, QueueHandle,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};

use crate::{agent, ui::Ui};

const BTN_LEFT: u32 = 0x110;

struct Prompt {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    pool: SlotPool,
    layer: LayerSurface,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    size: (u32, u32),
    configured: bool,
    frame_pending: bool,
    dirty: bool,
    exit: bool,
    chord: bool, // ctrl, alt or logo held: not typing
    hover: u8,   // 1 cancel, 2 allow
    anim: Anim,
    shown: f32,
    // shortcut: the password lives in a plain String until it is printed; it is cleared on the way out but not locked in memory.
    password: String,
    pending: Option<String>, // submitted, waiting for polkit's verdict
    granted: bool,
    ui: Ui,
}

impl Prompt {
    fn visibility(&mut self) -> (f32, bool) {
        let (e, moving, done) = self.anim.visibility();
        self.exit |= done;
        (e, moving)
    }

    fn submit(&mut self) {
        if !self.password.is_empty() {
            self.pending = Some(std::mem::take(&mut self.password));
            self.ui.checking = true;
            self.dirty = true;
        }
    }

    fn cancel(&mut self) {
        self.password.clear();
        self.anim.close();
    }

    fn key(&mut self, event: &KeyEvent) {
        if self.anim.is_closing() || self.ui.checking {
            return;
        }
        match event.keysym {
            Keysym::Escape => self.cancel(),
            Keysym::Return | Keysym::KP_Enter => {
                self.submit();
                return; // the stars stay on the card while it checks
            }
            Keysym::BackSpace => {
                self.password.pop();
            }
            _ => match event.utf8.as_deref() {
                Some(s) if !self.chord && !s.chars().any(char::is_control) => self.password.push_str(s),
                _ => return,
            },
        }
        self.ui.typed = self.password.chars().count();
        self.ui.wrong = false;
        self.dirty = true;
    }

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        if !self.configured || self.frame_pending {
            return;
        }
        let (e, moving) = self.visibility();
        if self.exit || !(self.dirty || moving || e != self.shown) {
            return;
        }
        self.dirty = false;
        self.shown = e;
        let cv: Canvas = self.ui.render(self.size.0 as usize, self.size.1 as usize, e, self.hover);
        let (buffer, canvas) = self.pool.create_buffer(cv.w as i32, cv.h as i32, cv.w as i32 * 4, wl_shm::Format::Argb8888).expect("create buffer");
        // shortcut: assumes a little-endian host, which Argb8888 in memory then matches.
        let bytes = unsafe { std::slice::from_raw_parts(cv.px.as_ptr() as *const u8, cv.px.len() * 4) };
        canvas[..bytes.len()].copy_from_slice(bytes);
        let surface = self.layer.wl_surface();
        surface.damage_buffer(0, 0, cv.w as i32, cv.h as i32);
        surface.frame(qh, FrameCallbackData(surface.clone()));
        buffer.attach_to(surface).expect("buffer attach");
        self.layer.commit();
        self.frame_pending = true;
    }
}

impl CompositorHandler for Prompt {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        self.draw(qh);
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Prompt {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Prompt {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.exit = true;
    }
    fn configure(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        let size = (c.new_size.0.max(1), c.new_size.1.max(1));
        // Seiza re-sends the same configure after every commit; redrawing for it would loop forever.
        if self.configured && size == self.size {
            return;
        }
        self.size = size;
        self.configured = true;
        self.anim.open();
        self.dirty = true;
        self.draw(qh);
    }
}

impl SeatHandler for Prompt {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
        if cap == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for Prompt {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(&event);
        self.draw(qh);
    }
    fn repeat_key(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        if event.keysym != Keysym::Return && event.keysym != Keysym::Escape {
            self.key(&event);
            self.draw(qh);
        }
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
        self.chord = m.ctrl || m.alt || m.logo;
    }
}

impl PointerHandler for Prompt {
    fn pointer_frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        let lay = self.ui.layout(self.size.0 as usize, self.size.1 as usize);
        let inside = |(x, y): (f32, f32), r: (f32, f32, f32, f32)| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3;
        for e in events {
            if &e.surface != self.layer.wl_surface() {
                continue;
            }
            let at = (e.position.0 as f32, e.position.1 as f32);
            let over = if inside(at, lay.cancel) { 1 } else if inside(at, lay.allow) { 2 } else { 0 };
            match e.kind {
                PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } if over != self.hover => {
                    self.hover = over;
                    self.dirty = true;
                }
                PointerEventKind::Leave { .. } if self.hover != 0 => {
                    self.hover = 0;
                    self.dirty = true;
                }
                PointerEventKind::Press { button: BTN_LEFT, .. } if !self.anim.is_closing() && !self.ui.checking => match over {
                    1 => self.cancel(),
                    2 => self.submit(),
                    _ => {}
                },
                _ => {}
            }
        }
        self.draw(qh);
    }
}

impl ShmHandler for Prompt {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(Prompt);

impl ProvidesRegistryState for Prompt {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(Prompt);

/// Show the prompt until the password is right (true), or it was cancelled or the tries ran out (false).
pub fn run(message: &str, user: &str, cookie: &str) -> bool {
    let conn = Connection::connect_to_env().expect("no Wayland compositor to connect to");
    let (globals, mut event_queue) = registry_queue_init(&conn).unwrap();
    let qh = event_queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor missing");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("compositor has no layer-shell");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm missing");

    let layer = layer_shell.create_layer_surface(&qh, compositor.create_surface(&qh), Layer::Overlay, Some("seiza-polkit"), None);
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer.set_size(0, 0);
    layer.commit();

    let mut app = Prompt {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        pool: SlotPool::new(4096, &shm).expect("shm pool"),
        shm,
        layer,
        keyboard: None,
        pointer: None,
        size: (1, 1),
        configured: false,
        frame_pending: false,
        dirty: true,
        exit: false,
        chord: false,
        hover: 0,
        anim: Default::default(),
        shown: -1.0,
        password: String::new(),
        pending: None,
        granted: false,
        ui: Ui::new(message, user, false),
    };
    let mut tries = 0;
    while !app.exit {
        if let Some(password) = app.pending.take() {
            // the "checking" frame must be on screen before the helper makes us wait
            while (app.frame_pending || app.dirty) && !app.exit {
                if event_queue.blocking_dispatch(&mut app).is_err() {
                    return false;
                }
            }
            let right = agent::check(cookie, user, &password).unwrap_or_else(|e| {
                eprintln!("seiza-polkit: {e}");
                false
            });
            tries += 1;
            app.ui.checking = false;
            if right || tries >= agent::TRIES {
                app.granted = right;
                app.anim.close();
            } else {
                app.ui.wrong = true;
                app.ui.typed = 0;
            }
            app.dirty = true;
            app.draw(&qh);
        }
        if event_queue.blocking_dispatch(&mut app).is_err() {
            return false; // the compositor went away
        }
    }
    app.granted
}
