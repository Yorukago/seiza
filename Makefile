# SEIZA -- the compositor (src/seiza.c) and its satellites.
#   make        build ./seiza
#   make run    run nested inside your current compositor, with kitty
#   make clipboard   same as run, with the clipboard shared with the host
#   make test   run the satellites' unit tests (cargo test)
#   make check   build the compositor, run the unit tests and clippy: run it before you push
#   make install   seiza + the satellites (starfield wallpaper, bar, session menu, launcher, lock screen, widgets, settings, constellation editor, constellation view) into $(PREFIX)/bin; Seiza autostarts them
#   make install-session   list Seiza as a session in SDDM/GDM (asks for sudo: it writes /usr/share/wayland-sessions)
#   seiza-update   (installed by make install) rebuild, install and restart the satellites from inside the session

PKGS    := wlroots-0.20 libinput scenefx-0.5 wayland-server xkbcommon xcb xcb-icccm xcb-ewmh
CFLAGS  := -O2 -g -Wall -DWLR_USE_UNSTABLE -Isrc $(shell pkg-config --cflags $(PKGS))
LDLIBS  := $(shell pkg-config --libs $(PKGS))

# Modules the tests link against (everything except the compositor and socket glue).
# Everything the compositor links.
ALL_SRC := $(wildcard src/*.c)

all: seiza

# The built-in figures, from figures/*.fig (figure.c includes the table).
src/figures-builtin.h: $(wildcard figures/*.fig) scripts/gen-figures.sh
	sh scripts/gen-figures.sh figures > $@

# Protocol header generated from the xdg-shell XML (seiza.c includes it).
src/xdg-shell-protocol.h:
	wayland-scanner server-header /usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml $@

# Vendored (protocols/): wlr-protocols is not installed everywhere. wlroots' layer-shell header includes the result.
src/wlr-layer-shell-unstable-v1-protocol.h: protocols/wlr-layer-shell-unstable-v1.xml
	wayland-scanner server-header $< $@

# Same for the output power protocol (wlroots' wlr_output_power_management_v1.h includes it).
src/wlr-output-power-management-unstable-v1-protocol.h: protocols/wlr-output-power-management-unstable-v1.xml
	wayland-scanner server-header $< $@

seiza: $(ALL_SRC) $(wildcard src/*.h) src/figures-builtin.h src/xdg-shell-protocol.h src/wlr-layer-shell-unstable-v1-protocol.h src/wlr-output-power-management-unstable-v1-protocol.h
	$(CC) $(CFLAGS) $(ALL_SRC) -o $@ $(LDLIBS)

# The nested compositor doesn't inherit Hyprland's keyboard layout, so pass it
# in (xkbcommon reads XKB_DEFAULT_*). Override with: make run LAYOUT=us
LAYOUT ?= pt

run: seiza
	XKB_DEFAULT_LAYOUT=$(LAYOUT) ./seiza -s kitty

# Like `make run`, plus two-way text clipboard sync with the host (scripts/clipbridge, needs wl-clipboard).
clipboard: seiza
	XKB_DEFAULT_LAYOUT=$(LAYOUT) HOST_WAYLAND_DISPLAY=$$WAYLAND_DISPLAY ./seiza -s 'scripts/clipbridge & exec kitty'

test:
	cargo test --quiet --manifest-path satellites/Cargo.toml

check: seiza test
	cargo clippy --quiet --manifest-path satellites/Cargo.toml --all-targets -- -D warnings

PREFIX ?= $(HOME)/.local

install: seiza
	cargo build --release --manifest-path satellites/Cargo.toml
	install -Dm755 seiza $(PREFIX)/bin/seiza
	ln -sf seiza $(PREFIX)/bin/seizactl
	install -Dm755 satellites/target/release/seiza-starfield $(PREFIX)/bin/seiza-starfield
	install -Dm755 satellites/target/release/seiza-bar $(PREFIX)/bin/seiza-bar
	install -Dm755 satellites/target/release/seiza-session $(PREFIX)/bin/seiza-session
	install -Dm755 satellites/target/release/seiza-launcher $(PREFIX)/bin/seiza-launcher
	install -Dm755 satellites/target/release/seiza-lock $(PREFIX)/bin/seiza-lock
	install -Dm755 satellites/target/release/seiza-widgets $(PREFIX)/bin/seiza-widgets
	install -Dm755 satellites/target/release/seiza-osd $(PREFIX)/bin/seiza-osd
	install -Dm755 satellites/target/release/seiza-notify $(PREFIX)/bin/seiza-notify
	install -Dm755 satellites/target/release/seiza-panel $(PREFIX)/bin/seiza-panel
	install -Dm755 satellites/target/release/seiza-diary $(PREFIX)/bin/seiza-diary
	install -Dm644 scripts/seiza-diary.desktop $(PREFIX)/share/applications/seiza-diary.desktop
	install -Dm755 satellites/target/release/seiza-settings $(PREFIX)/bin/seiza-settings
	install -Dm644 scripts/seiza-settings.desktop $(PREFIX)/share/applications/seiza-settings.desktop
	install -Dm755 satellites/target/release/seiza-constellations $(PREFIX)/bin/seiza-constellations
	install -Dm755 satellites/target/release/seiza-carousel $(PREFIX)/bin/seiza-carousel
	install -Dm755 satellites/target/release/seiza-conf $(PREFIX)/bin/seiza-conf
	install -Dm755 satellites/target/release/seiza-help $(PREFIX)/bin/seiza-help
	install -Dm644 scripts/seiza-help.desktop $(PREFIX)/share/applications/seiza-help.desktop
	install -Dm755 satellites/target/release/seiza-wonder $(PREFIX)/bin/seiza-wonder
	install -Dm644 scripts/seiza-wonder.desktop $(PREFIX)/share/applications/seiza-wonder.desktop
	install -Dm755 satellites/target/release/seiza-hh $(PREFIX)/bin/seiza-hh
	install -Dm755 satellites/target/release/seiza-sleep $(PREFIX)/bin/seiza-sleep
	install -Dm755 satellites/target/release/seiza-polkit $(PREFIX)/bin/seiza-polkit
	install -Dm644 portals/seiza-portals.conf $(HOME)/.config/xdg-desktop-portal/seiza-portals.conf
	test -e $(HOME)/.config/xdg-desktop-portal-wlr/config || install -Dm644 portals/xdpw.conf $(HOME)/.config/xdg-desktop-portal-wlr/config
	install -Dm755 scripts/seiza-update $(PREFIX)/bin/seiza-update
	mkdir -p $(PREFIX)/share/seiza && echo '$(CURDIR)' > $(PREFIX)/share/seiza/source
	install -Dm755 scripts/seiza-shot $(PREFIX)/bin/seiza-shot
	install -Dm755 scripts/seiza-pick $(PREFIX)/bin/seiza-pick
	install -Dm755 scripts/seiza-doctor $(PREFIX)/bin/seiza-doctor
	install -Dm755 scripts/seiza-wallpaper $(PREFIX)/bin/seiza-wallpaper
	install -Dm755 scripts/seiza-clip-store $(PREFIX)/bin/seiza-clip-store
	install -Dm644 scripts/wallust/wallust.toml $(PREFIX)/share/seiza/wallust/wallust.toml
	install -Dm644 scripts/wallust/templates/seiza-palette $(PREFIX)/share/seiza/wallust/templates/seiza-palette

# The session entry names the installed binary by its full path, since a display manager's PATH may not have $(PREFIX)/bin.
install-session:
	sed 's|@BIN@|$(abspath $(PREFIX))/bin|' scripts/seiza.desktop.in | sudo tee /usr/share/wayland-sessions/seiza.desktop >/dev/null

clean:
	rm -f seiza src/figures-builtin.h src/xdg-shell-protocol.h src/wlr-layer-shell-unstable-v1-protocol.h

.PHONY: all run clipboard test check install install-session clean
