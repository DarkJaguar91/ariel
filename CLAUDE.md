# ariel

A lightweight Wayland desktop shell for the **umbriel** compositor, written in Rust with **iced**. It's meant to replace Noctalia (Quickshell/QML) on the owner's NixOS machines, using far less memory while keeping the same features.

## Build and run

System libraries (wayland, libxkbcommon, vulkan-loader, libGL) come from the flake dev shell, so build inside it:

```sh
nix develop path:. -c cargo build
nix develop path:. -c cargo run      # runs alongside Noctalia; Ctrl-C to stop
nix develop path:. -c cargo test
nix build path:.                     # Nix package (rpath patched for dlopen'd libs)
```

`path:.` makes Nix read untracked files too. Without it, flakes only see files git tracks.

## Architecture

```
src/
├── main.rs            entry: load config, start iced_layershell daemon (StartMode::Background)
├── app.rs             top-level state + Message; routes messages; one bar surface per output
├── theme.rs           config colours/font -> iced styling (label(), pill(), iced_theme())
├── bar/mod.rs         bar layer-shell surface settings + left/center/right layout
├── config/
│   ├── mod.rs         Config structs, defaults, load(), path()
│   ├── watch.rs       inotify watcher on the config DIRECTORY -> reload events
│   └── color.rs       "#rrggbb[aa]" parser (+ tests)
├── ipc/               `ariel msg <cmd>` client + socket server ($XDG_RUNTIME_DIR/ariel-$WAYLAND_DISPLAY.sock)
├── osd/               volume/brightness overlay surface, opened on demand, closed by a timer
├── format.rs          {placeholder} filling for widget format strings
├── services/          backends, no UI: data types, event streams, actions
│   ├── umbriel.rs     umbriel IPC client
│   ├── dbus.rs        shared system-bus helper: snapshot, re-snapshot on signals
│   ├── battery.rs     UPower DisplayDevice
│   ├── network.rs     NetworkManager primary connection (+ wifi AP)
│   ├── bluetooth.rs   BlueZ adapter power + connected devices
│   ├── brightness.rs  /sys/class/backlight read, logind SetBrightness write
│   ├── sound.rs       PulseAudio default sink (libpulse, own thread)
│   └── performance.rs /proc/stat, /proc/meminfo, hwmon temps
└── widgets/           one file per bar widget
    ├── mod.rs         Kind enum (widget names used in config)
    ├── clock.rs, workspaces.rs
    └── battery.rs, sound.rs, network.rs, bluetooth.rs, performance.rs
```

### Conventions (required)
- **One widget per file** under `src/widgets/`. Each one has a state struct, its own `Message` enum, `update`, `view(&self, …, cfg: &Config)`, and an optional `subscription`. `app.rs` wraps it: `Message::Clock(clock::Message)`.
- **Backends go in `src/services/`** and contain no UI.
- **Larger features get their own folder** (`src/osd/`, `src/launcher/`, `src/lock/`, `src/notifications/`, …). Never pile code into `main.rs` or `app.rs`.
- To add a bar widget: create the file, add a variant to `widgets::Kind`, add a match arm in `bar::widget()`, add a field + `Message` variant in `app.rs`, and document the name in `config.example.toml`.
- Use `theme::label()` / `theme::pill()` for text and styling so everything follows the config's colours and font.
- Status widgets' `view` returns `Option<Element>`; `None` (no battery, service down) makes the bar skip them with no gap. Their subscriptions only run when the widget is in the layout (`Bar::uses`).
- D-Bus services use `services::dbus::watch(sender, snapshot)`: they re-read a full snapshot after each debounced burst of signals instead of merging partial `PropertiesChanged` data. Same idea as umbriel's snapshot events.
- Icons are Nerd Font Material Design glyphs (`\u{f0xxx}`) as consts in each widget file.
- A bad config must never crash the shell: keep the last good config and surface the error (`app.config_error`).

### Surfaces
- Every surface is transparent (`App::style`); each view paints its own background. That's how the OSD gets rounded corners.
- The OSD surface only exists while visible: `Osd::show` opens it on the focused workspace's output and starts a timer; a `generation` counter stops stale timers from closing a refreshed OSD.
- `iced_layershell::daemon` starts with no windows. `App::sync_bars` opens a bar per enabled output (`NewLayerShell` with `OutputOption::OutputName`) from umbriel's `outputs` snapshot/event, and closes bars whose output disappears.
- Geometry changes on reload are sent as `AnchorSizeChange` + `ExclusiveZoneChange` per bar id. These message variants come from `#[to_layer_message(multi)]`.

## umbriel IPC

Docs live in umbriel's source: `docs/user/ipc.md`. Find the source with `nix flake archive --json` in `~/.config/NixOS` (it's the `umbriel` input).

- Socket: `$UMBRIEL_SOCKET`, else `$XDG_RUNTIME_DIR/umbriel-$WAYLAND_DISPLAY.sock`. Protocol is one JSON object per line. Replies are `{"ok":…}` or `{"err":"…"}`.
- Queries: `{"cmd":"workspaces"|"windows"|"outputs"|"layers"|"focused-window"|…}`.
- Actions: `{"cmd":"action","action":"workspace-switch","workspace":2,"output":"DP-1"}`.
- Events: `{"cmd":"subscribe","events":["workspaces","outputs",…]}`, then `{"event":…,"data":…}` lines. Payloads are **full snapshots**: replace local state, don't merge. Other events include `windows`, `layers`, `submap`, `screencast` and `theme` (umbriel's colours, which could drive ariel's theme).
- Virtual outputs for testing hotplug: `umbriel output-create NAME 1920x1080` / `umbriel output-destroy NAME`.
- Protocols umbriel supports that ariel will need: wlr-layer-shell, ext-session-lock-v1, wlr-screencopy, ext-image-copy-capture, wlr/ext data-control (clipboard), ext-workspace, foreign-toplevel, umbriel-screen-capture-v1. It also has an audio-spectrum input (64 bands) that Noctalia feeds.

## Commands (`ariel msg`)
- `volume-up`, `volume-down`, `volume-mute`, `brightness-up`, `brightness-down`. The names match `noctalia msg …`, so swapping umbriel keybinds (`~/.config/umbriel/keybinds.toml`) only means changing the program name.
- Any sink volume/mute change shows the OSD, from keys, the bar or another app. Brightness only shows when changed through ariel, because sysfs brightness writes don't notify.
- The sound service always runs now (not only with the sound widget), since keys and the OSD need it.
- Add a command: a variant + name in `ipc::COMMANDS`, then a match arm in `App::command`.

## Gotchas
- `libpulseaudio` is linked, not dlopen'd: it's in the flake's `linkedLibs`, not `runtimeLibs`.
- `sound.rs`: libpulse callbacks run on libpulse's own thread. They only send a `Cmd` to the worker thread, which does all context calls under `mainloop.lock()`. Keep it that way; don't share state with the callbacks.
- zbus 6 deprecates the `zvariant::Owned*` re-exports; use `zbus::OwnedObjectPath` / `zbus::OwnedVariant`.
- The release build runs ~50 threads (wgpu + tokio's multi-thread runtime); worth trimming eventually.
- **`winit-core` is pinned to `=0.31.0-beta.2`** in Cargo.toml. iced_exdevtools 0.19.1 (pulled in by iced_layershell) doesn't compile against beta.5. Remove the pin when iced_layershell bumps.
- iced wants `&'static str` font names. `config::intern` leaks each distinct family name once.
- An invalid strftime string panics in chrono's `to_string`, so the clock formats with `write!` and falls back to an error string.
- Test against a throwaway config with `XDG_CONFIG_HOME=<tmpdir>` so you don't touch the real `~/.config/ariel`.
- Verify live behaviour with `umbriel layers --json` (filter on `namespace == "ariel-bar"` and the process's `pid`).

## Roadmap

Done:
1. ✅ Bar on every output, with per-output workspaces and hotplug (tested with virtual outputs)
2. ✅ Live-reloaded TOML config (`config.example.toml`)
3. ✅ Bar status widgets: battery (UPower), sound (libpulse), network (NetworkManager), bluetooth (BlueZ, plain zbus, no `bluer`), performance (/proc + hwmon, no `sysinfo`)

4. ✅ OSD for volume and brightness, driven by `ariel msg` (`src/osd/`, `src/ipc/`)

Next:
5. Control-center panel: sliders, toggles, and an MPRIS music widget
6. Notifications: own `org.freedesktop.Notifications` server (`src/notifications/`)
7. Launcher: `.desktop` parsing + fuzzy search (`freedesktop-desktop-entry`, `nucleo`)
8. Clipboard history picker (data-control)
9. Lock screen: `iced_sessionlock` + PAM (`src/lock/`)
10. Wallpaper switching, including video (GStreamer or mpvpaper)
11. Screenshots and recording (screencopy/portal, or wrap grim/slurp + wf-recorder/gpu-screen-recorder)
12. Package into the NixOS flake (`~/.config/NixOS`) as an input + a systemd user service on `umbriel-session.target`, then retire Noctalia

Ideas: follow umbriel's `theme` event for colours. Popups via iced_layershell `NewPopUp`.

## Unverified so far
- umbriel keybinds still call `noctalia msg`; ariel's OSD has only been driven by running `ariel msg` by hand. Both shells show an OSD while both run.
- OSD on a non-focused or second output, and `position = "top"/"center"`, not seen yet.
- Sound click-to-mute / scroll-volume and bluetooth click-to-toggle haven't been tested by hand (external volume/mute changes do show up live).
- Wired, VPN, and "connecting" network states, and bluetooth with a connected device, haven't been seen live.
- Clicking a workspace to switch hasn't been tested by hand.
- The colours, workspace styling and config-warning tooltip haven't been checked visually.
- Not tested on real multi-monitor hardware (the PX13 laptop) yet.
