# SEIZA -- the compositor (src/seiza.c) and its satellites.
#   make        build ./seiza
#   make run    run nested inside your current compositor, with kitty
#   make clipboard   same as run, with the clipboard shared with the host
#   make test   run the satellites' unit tests (cargo test)
#   make check   build the compositor, run the unit tests and clippy: run it before you push
#   make install   seiza + the satellites (starfield wallpaper, bar, session menu, launcher, lock screen, widgets, settings, constellation editor, constellation view) into $(PREFIX)/bin; Seiza autostarts them
#   make DESTDIR=pkg PREFIX=/usr install   the same, system wide, for packaging
#   make install-session   list Seiza as a session in SDDM/GDM (asks for sudo: it writes /usr/share/wayland-sessions)
#   seiza-update   (installed by make install) rebuild, install and restart the satellites from inside the session

PKGS    := wlroots-0.20 libinput scenefx-0.5 pixman-1 wayland-server xkbcommon xcb xcb-icccm xcb-ewmh
PKG_CONFIG ?= pkg-config
CFLAGS  ?= -O2 -g -Wall
# what the build cannot do without, kept apart so a packager's CFLAGS do not replace it
SEIZA_CFLAGS := -DWLR_USE_UNSTABLE -Isrc $(shell $(PKG_CONFIG) --cflags $(PKGS))
LDLIBS  := $(shell $(PKG_CONFIG) --libs $(PKGS))
XDG_SHELL_XML = $(shell $(PKG_CONFIG) --variable=pkgdatadir wayland-protocols)/stable/xdg-shell/xdg-shell.xml

CARGOFLAGS ?= --locked
export CARGO_TARGET_DIR ?= $(CURDIR)/satellites/target
RELEASE = $(CARGO_TARGET_DIR)/release

# Modules the tests link against (everything except the compositor and socket glue).
# Everything the compositor links.
ALL_SRC := $(wildcard src/*.c)

all: seiza

# The built-in figures, from figures/*.fig (figure.c includes the table).
src/figures-builtin.h: $(wildcard figures/*.fig) scripts/gen-figures.sh
	sh scripts/gen-figures.sh figures > $@

# Protocol header generated from the xdg-shell XML (seiza.c includes it).
src/xdg-shell-protocol.h:
	wayland-scanner server-header $(XDG_SHELL_XML) $@

# Vendored (protocols/): wlr-protocols is not installed everywhere. wlroots' layer-shell header includes the result.
src/wlr-layer-shell-unstable-v1-protocol.h: protocols/wlr-layer-shell-unstable-v1.xml
	wayland-scanner server-header $< $@

# Same for the output power protocol (wlroots' wlr_output_power_management_v1.h includes it).
src/wlr-output-power-management-unstable-v1-protocol.h: protocols/wlr-output-power-management-unstable-v1.xml
	wayland-scanner server-header $< $@

seiza: $(ALL_SRC) $(wildcard src/*.h) src/figures-builtin.h src/xdg-shell-protocol.h src/wlr-layer-shell-unstable-v1-protocol.h src/wlr-output-power-management-unstable-v1-protocol.h
	$(CC) $(CPPFLAGS) $(SEIZA_CFLAGS) $(CFLAGS) $(LDFLAGS) $(ALL_SRC) -o $@ $(LDLIBS)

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

satellites:
	cargo build --release $(CARGOFLAGS) --manifest-path satellites/Cargo.toml

PREFIX ?= $(HOME)/.local
SYSCONFDIR ?= /etc
BIN = $(DESTDIR)$(PREFIX)/bin
SHARE = $(DESTDIR)$(PREFIX)/share
# an install under your home sets up your own config; anything else is system wide, for every user
HOME_INSTALL = $(if $(DESTDIR),,$(filter $(HOME)/%,$(abspath $(PREFIX))/))

install: seiza satellites
	install -Dm755 seiza $(BIN)/seiza
	ln -sf seiza $(BIN)/seizactl
	install -Dm755 $(RELEASE)/seiza-starfield $(BIN)/seiza-starfield
	install -Dm755 $(RELEASE)/seiza-bar $(BIN)/seiza-bar
	install -Dm755 $(RELEASE)/seiza-session $(BIN)/seiza-session
	install -Dm755 $(RELEASE)/seiza-launcher $(BIN)/seiza-launcher
	install -Dm755 $(RELEASE)/seiza-lock $(BIN)/seiza-lock
	install -Dm755 $(RELEASE)/seiza-widgets $(BIN)/seiza-widgets
	install -Dm755 $(RELEASE)/seiza-osd $(BIN)/seiza-osd
	install -Dm755 $(RELEASE)/seiza-notify $(BIN)/seiza-notify
	install -Dm755 $(RELEASE)/seiza-panel $(BIN)/seiza-panel
	install -Dm755 $(RELEASE)/seiza-diary $(BIN)/seiza-diary
	install -Dm644 scripts/seiza-diary.desktop $(SHARE)/applications/seiza-diary.desktop
	install -Dm755 $(RELEASE)/seiza-settings $(BIN)/seiza-settings
	install -Dm644 scripts/seiza-settings.desktop $(SHARE)/applications/seiza-settings.desktop
	install -Dm755 $(RELEASE)/seiza-constellations $(BIN)/seiza-constellations
	install -Dm755 $(RELEASE)/seiza-carousel $(BIN)/seiza-carousel
	install -Dm755 $(RELEASE)/seiza-conf $(BIN)/seiza-conf
	install -Dm755 $(RELEASE)/seiza-help $(BIN)/seiza-help
	install -Dm644 scripts/seiza-help.desktop $(SHARE)/applications/seiza-help.desktop
	install -Dm755 $(RELEASE)/seiza-wonder $(BIN)/seiza-wonder
	install -Dm644 scripts/seiza-wonder.desktop $(SHARE)/applications/seiza-wonder.desktop
	install -Dm755 $(RELEASE)/seiza-hh $(BIN)/seiza-hh
	install -Dm755 $(RELEASE)/seiza-sleep $(BIN)/seiza-sleep
	install -Dm755 $(RELEASE)/seiza-polkit $(BIN)/seiza-polkit
ifneq ($(HOME_INSTALL),)
	install -Dm644 portals/seiza-portals.conf $(HOME)/.config/xdg-desktop-portal/seiza-portals.conf
	test -e $(HOME)/.config/xdg-desktop-portal-wlr/config || install -Dm644 portals/xdpw.conf $(HOME)/.config/xdg-desktop-portal-wlr/config
	install -Dm755 scripts/seiza-update $(BIN)/seiza-update
	mkdir -p $(SHARE)/seiza && echo '$(CURDIR)' > $(SHARE)/seiza/source
else
	install -Dm644 portals/seiza-portals.conf $(SHARE)/xdg-desktop-portal/seiza-portals.conf
	install -Dm644 portals/xdpw.conf $(DESTDIR)$(SYSCONFDIR)/xdg/xdg-desktop-portal-wlr/seiza
	install -d $(SHARE)/wayland-sessions
	sed 's|@BIN@|$(PREFIX)/bin|' scripts/seiza.desktop.in > $(SHARE)/wayland-sessions/seiza.desktop
	install -Dm644 LICENSE $(SHARE)/licenses/seiza/LICENSE
	install -Dm644 satellites/diary/fonts/OFL.txt $(SHARE)/licenses/seiza/OFL.txt
endif
	install -Dm755 scripts/seiza-shot $(BIN)/seiza-shot
	install -Dm755 scripts/seiza-dark $(BIN)/seiza-dark
	install -Dm755 scripts/seiza-pick $(BIN)/seiza-pick
	install -Dm755 scripts/seiza-doctor $(BIN)/seiza-doctor
	install -Dm755 scripts/seiza-report $(BIN)/seiza-report
	install -Dm755 scripts/seiza-wallpaper $(BIN)/seiza-wallpaper
	install -Dm755 scripts/seiza-clip-store $(BIN)/seiza-clip-store
	install -Dm644 scripts/wallust/wallust.toml $(SHARE)/seiza/wallust/wallust.toml
	install -Dm644 scripts/wallust/templates/seiza-palette $(SHARE)/seiza/wallust/templates/seiza-palette
	install -d $(SHARE)/seiza/sounds
	cd $(SHARE)/seiza/sounds && python3 -I $(CURDIR)/scripts/sounds/rain.py && python3 -I $(CURDIR)/scripts/sounds/crickets.py

# The session entry names the installed binary by its full path, since a display manager's PATH may not have $(PREFIX)/bin.
install-session:
	sed 's|@BIN@|$(abspath $(PREFIX))/bin|' scripts/seiza.desktop.in | sudo tee /usr/share/wayland-sessions/seiza.desktop >/dev/null

clean:
	rm -f seiza src/figures-builtin.h src/xdg-shell-protocol.h src/wlr-layer-shell-unstable-v1-protocol.h

.PHONY: all satellites run clipboard test check install install-session clean
