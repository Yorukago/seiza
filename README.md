<!-- ASSET: docs/assets/banner.png (1280x320). When it exists, put it above the title:
<p align="center"><img src="docs/assets/banner.png" alt="Seiza" width="100%"></p>
-->

<h1 align="center">✦ Seiza ✦</h1>

<p align="center">
  A Wayland compositor where your workspaces are stars.<br>
  Windows live in stars, stars form constellations, and you fly a camera between them.
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#first-keys">First keys</a> ·
  <a href="#configure">Configure</a> ·
  <a href="docs/ipc.md">Scripting</a>
</p>

![The Seiza desktop: bar, widgets and two terminals over a night sky](docs/assets/desktop.png)

Seiza is a compositor written in C on top of wlroots and scenefx, plus a set of
Rust programs ("satellites") that make up the rest of the desktop. *Seiza*
(星座) is Japanese for "constellation".

Seiza started on a whim; there is no grand story behind her. I have always
loved Hyprland and how much you can customize it, and when I saw driftwm doing
something so different, I wanted to adapt that idea to the things I like: the
night sky and the stars. So I called her Seiza, after the constellations.

## A look around

| | |
|---|---|
| ![Overview: four named stars joined by threads](docs/assets/overview.png) | ![Launcher showing apps as stars](docs/assets/launcher.png) |
| **The overview** (`Super+o`): every star at once | **The launcher** (`Super+l`): apps as a list or as stars |

![The help window listing the key bindings](docs/assets/help.png)

**Help** (`Super+h`) lists the bindings you actually have, including your own.

<!-- ASSET: docs/assets/demo.gif (1280x720, about 10 s): flying between stars, zooming out to the overview and back. -->

## What you get

- **A sky instead of a workspace list.** Pan and zoom the camera, make new
  stars, name them, move them, and join them with threads.
- **Constellations.** Lay your stars out on a figure, or draw your own in the
  constellation editor (`Super+c`) and browse them with `Super+k`.
- **Floating windows, tiling when you want it.** New windows cascade;
  `Super+t` tiles the current star.
- **Seasons.** Petals, fireflies, leaves or snow drift across the sky, tinted
  to match, and the lock screen moon dresses for the occasion. On some nights she
  has a secret.
- **A whole desktop:** bar, launcher with clipboard history, lock screen,
  notifications, volume and brightness OSD, widgets, side panel, settings,
  help, screenshots and screen recording, session menu and polkit agent.
- **Extras:** a diary, a music player (wonder), and
  [HueHaven](https://github.com/Yorukago/HueHeaven-CLI) palettes.
- **Hot-reloaded configuration:** changes apply about 200 ms after you save.
- **Also:** multiple monitors (each with its own camera, sky and bar),
  fractional scaling, night light, XWayland and a scripting socket.

## Install

### Arch and Arch-based: build the package

```sh
sudo pacman -S --needed git
git clone https://github.com/Yorukago/seiza.git
cd seiza
./install.sh
```

This installs `seiza-git` with its dependencies, the HueHaven palettes and the
optional programs listed further down. For the package without the optional
programs, run `makepkg -si` in `packaging/arch`. To update, run `./install.sh` again. Log out and pick **Seiza** on
the login screen, or run `seiza` from a text console. The first start shows the few keys you need, and offers to fix any missing basics (terminal, sound, Wi-Fi, Bluetooth). `seiza doctor` lists
anything still missing. It is not on the AUR yet.

The rest of this section is for building from source by hand.

### 1. Dependencies (Arch and Arch-based)

```sh
sudo pacman -S --needed git base-devel rust \
  wlroots0.20 scenefx libinput wayland wayland-protocols libxkbcommon \
  libxcb xcb-util-wm \
  kitty xorg-xwayland wl-clipboard libnotify ttf-jetbrains-mono-nerd
```

The first three lines are what the build needs (with `rust`, or a recent stable
toolchain from rustup; the crates use edition 2024). The last line is for daily
use: `kitty` is the default terminal and `xorg-xwayland` runs X11 apps.

On other distributions you need: wlroots 0.20, scenefx 0.5, libinput,
wayland-server, wayland-protocols, xkbcommon, xcb (with icccm and ewmh), a C
compiler, `make`, `pkg-config`, `wayland-scanner` and a Rust toolchain.

<details>
<summary><b>Optional programs</b> (a card or button stays empty without its program)</summary>

| Arch package | Used for |
|---|---|
| `wireplumber` | volume in the bar, panel, OSD and media keys |
| `playerctl` | media card and media keys |
| `pipewire` (`pw-play`) | optional sky sounds |
| `libpulse` (`pactl`) | optional: the bar hears of volume changes instead of polling for them |
| `networkmanager`, `bluez-utils` | Wi-Fi and Bluetooth in the bar and panel |
| `brightnessctl` | brightness slider and keys |
| `udiskie` | mounting USB sticks by itself |
| `upower` | battery time estimate |
| `curl` | weather, calendar feeds, wonder covers |
| `grim`, `slurp` | screenshots and the color picker |
| `tesseract`, `tesseract-data-eng` | copy text from the screen |
| `wf-recorder` | screen recording |
| `imagemagick` | picture thumbnails and cover art |
| `wallust` | colors taken from a wallpaper picture |
| `mpv`, `yt-dlp` | the music player |
| `pacman-contrib` (and `yay`) | the updates card |
| `xdg-desktop-portal-wlr`, `xdg-desktop-portal-gtk` | screen sharing and file dialogs |

The interface font is [Maple Mono NF](https://github.com/subframe7536/maple-font)
(AUR: `maplemono-nf`). Without it JetBrains Mono is used, and Settings lets you
pick any installed font.

After installing, `seiza doctor` lists what is missing.

If something breaks, `seiza report` writes `~/seiza-report.txt` with the logs,
graphics card and missing programs. Read it, then attach it to an
[issue](https://github.com/Yorukago/seiza/issues).
</details>

### 2. Build and try it in a window

```sh
git clone https://github.com/Yorukago/seiza.git
cd seiza
make                     # the compositor
make satellites          # everything else (downloads crates the first time)
make install             # into ~/.local/bin (PREFIX to change)
make run LAYOUT=us       # nested inside your current compositor
```

`LAYOUT` is your keyboard layout; without it `make run` uses `pt`. Installing
first matters: a nested Seiza starts its satellites from your `PATH` or from the
directory of the `seiza` binary. A host compositor may keep some `Super`
combinations for itself.

`make install` also writes portal settings to `~/.config/xdg-desktop-portal/`.

HueHaven's built-in palettes are compiled in only if its repository is at
`~/Projects/HueHeaven-CLI` (or `HH_DIR` points to it) at build time. Without it,
`Super+g` lists only your own palettes.

### 3. Use it as your session

```sh
make install-session     # list Seiza in SDDM/GDM (needs sudo)
```

Then log out and pick **Seiza**. From inside a session, `seiza-update` rebuilds,
installs and restarts the satellites from the same checkout.

<details>
<summary>For packagers</summary>

```sh
make satellites
make DESTDIR="$pkgdir" PREFIX=/usr install
```

A system-wide install also places the session entry, portal settings and
licenses.
</details>

## First keys

`Super` is the Windows/Meta key.

| Keys | What it does |
|---|---|
| `Super+h` | help: every binding |
| `Super+Return` | terminal (kitty) |
| `Super+l` | launcher (`Tab` switches between list and stars) |
| `Super+q` / `Super+m` / `Super+t` | close / maximize window, tile the star |
| `Super+Tab` | window switcher |
| `Super+Shift+n` | scrolling columns in this star; `Super+Ctrl+h`/`l`, a three-finger swipe or `Super+Shift`+wheel moves along them |
| `Super+n`, `Super+1`...`9` | new star, fly to a star |
| `Super+o` | overview |
| `Super+s` / `Super+d` | settings / side panel |
| `Super+v` | clipboard history |
| `Super+p` or `Print` | screenshot an area |
| `Super+Shift+l` | lock |
| `Super+Escape` (or `Alt+Escape`) | quit Seiza |

| Mouse | What it does |
|---|---|
| `Super` + left drag | move a window, or drag the sky to pan the camera |
| `Super` + right drag | resize a window |
| `Super` + scroll | zoom |
| rest the pointer in the top-right corner | open the side panel |

## Configure

Everything lives in `~/.config/seiza/`, mainly `seiza.kdl`. The first start
writes it for you, with every option listed and commented out. Most of it can
also be changed in Settings (`Super+s`), and `seiza validate` checks it for
mistakes.

```kdl
keyboard { layout "us"; }   // XKB_DEFAULT_LAYOUT, when set, wins over this

sky { season "auto"; hemisphere "north"; }   // or "off", or a season by name

binds {
    Super+b { spawn "firefox"; }
}
```

Your bindings are added to the built-in ones; the same combination replaces one.
Scripts can drive Seiza through `seiza <command>` and its socket: see
[docs/ipc.md](docs/ipc.md).

## Project layout

| Path | What lives there |
|------|------------------|
| `src/` | the compositor (C) |
| `satellites/` | Rust workspace: one crate per satellite, plus `common` |
| `figures/` | built-in figures (`.fig`) compiled into the compositor |
| `protocols/` | vendored Wayland protocol XML |
| `portals/` | xdg-desktop-portal configuration |
| `scripts/` | helpers, desktop entries, `seiza-update` |
| `packaging/` | the Arch `PKGBUILD` |
| `docs/ipc.md` | the IPC between the compositor and satellites |

`make test` runs the satellites' unit tests, and `make check` adds the build and
clippy.

## Status

It works, and it is daily drivable.

- Multiple monitors work (tested with a laptop and a TV). The second screen goes
  to the left or right of the first, chosen in Settings > screens.
- Screen sharing works, but the picker is basic: it only chooses a whole screen.
- Window rules in `seiza.kdl` can send an app to a named star. Autostarting apps
  per star or constellation (XDG autostart) is still an idea.

## Warnings

Sometimes, when suspending a laptop, Seiza just stops wanting to exist (honestly,
same). Some AMD laptops need panel self-refresh turned off to resume.

This is very much a love project, made to work with ysh and to show love for the
game of making "things" that might make my life easier (or harder... I'm looking
at you, screen sharing).

## Credits

I have to thank my friends, who made me finally make this repo; usually I'm too
shy to show off my work.

I also have to thank Claude, from Anthropic, who helped quite a lot in the making
of this. It would have taken me a thousand years without my bestie Claudie!!!

Thank you to [driftwm](https://github.com/malbiruk/driftwm), where I first saw a
desktop on an infinite canvas and wanted one of my own.

And everyone who directly or indirectly made and contributed to Rust, wlroots,
the Maple Mono font, and everything else. And you, dear reader.

<!-- ASSET: docs/assets/signature.png (400x120, transparent), optional: a small doodle or sign-off. -->

## License

MIT, see [LICENSE](LICENSE).
