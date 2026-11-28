# idle-daemon

A small idle manager for Wayland compositors that support `ext-idle-notify-v1` (niri, Sway, Hyprland, river, ...). It runs commands when you go idle and come back, and before the system sleeps. Written in Rust as a replacement for [swayidle](https://github.com/swaywm/swayidle), configured with a TOML file.

- Any number of idle timeouts, each with an idle and a resume command
- Compositor idle inhibitors (video players, `wp_idle_inhibit`) are respected
- logind/elogind `idle` inhibitor locks pause the timeouts
- A before-sleep command that suspend waits for (a logind delay lock)
- After-resume, lock and unlock (`loginctl lock-session`) hooks
- Commands never block the daemon: each timeout has its own queue, so idle and resume commands run in order without delaying the others or the sleep hook
- Stopping the daemon runs the resume command of any timeout that is still idle, so a dimmed screen is restored

## Install

### Arch Linux

A PKGBUILD is in [`packaging/`](packaging/PKGBUILD):

```sh
git clone https://github.com/adelmonte/idle-daemon
cd idle-daemon/packaging
makepkg -si
```

### From source

Needs Rust 1.88+.

```sh
cargo build --release
install -Dm755 target/release/idle-daemon ~/.local/bin/idle-daemon
```

## Configuration

`~/.config/idle-daemon/config.toml` (or `$XDG_CONFIG_HOME`, or `--config FILE`). See [`config.example.toml`](config.example.toml).

```toml
before-sleep = "pgrep -x screenlock >/dev/null || screenlock -d"

[[timeout]]
seconds = 60
idle = "brightnessctl -s set 1%"
resume = "brightnessctl -r"

[[timeout]]
seconds = 900
idle = "loginctl suspend"
```

`idle-daemon check-config` validates the file.

## Running

Start it with your compositor or service manager:

```kdl
spawn-at-startup "idle-daemon"
```

```
idle-daemon [--config FILE] [--debug]
idle-daemon check-config [--config FILE]
```

`--debug` logs every event and command.

Signals:

- `SIGUSR1` goes idle now: every timeout that is not already idle fires, ignoring inhibitors, and the next input resumes as usual
- `SIGTERM` / `SIGINT` run pending resume commands, wait for them, and exit

## Differences from swayidle

- TOML config instead of command-line arguments and swayidle's config syntax
- Always waits for commands (swayidle's `-w`), but on a per-timeout queue instead of blocking the whole daemon
- Resume commands run when timeouts are paused by a logind inhibitor, and `SIGUSR1` does not re-run the idle command of a timeout that is already idle
- No `idlehint` and no `-S` seat selection; the first seat is used

## License

GPL-3.0-or-later
