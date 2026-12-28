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
├── services/          backends, no UI: data types, event streams, actions
│   └── umbriel.rs     umbriel IPC client
└── widgets/           one file per bar widget
    ├── mod.rs         Kind enum (widget names used in config)
    ├── clock.rs
    └── workspaces.rs
```

### Conventions (required)
- **One widget per file** under `src/widgets/`. Each one has a state struct, its own `Message` enum, `update`, `view(&self, …, cfg: &Config)`, and an optional `subscription`. `app.rs` wraps it: `Message::Clock(clock::Message)`.
- **Backends go in `src/services/`** and contain no UI.
- **Larger features get their own folder** (`src/osd/`, `src/launcher/`, `src/lock/`, `src/notifications/`, …). Never pile code into `main.rs` or `app.rs`.
- To add a bar widget: create the file, add a variant to `widgets::Kind`, add a match arm in `bar::widget()`, add a field + `Message` variant in `app.rs`, and document the name in `config.example.toml`.
- Use `theme::label()` / `theme::pill()` for text and styling so everything follows the config's colours and font.
- A bad config must never crash the shell: keep the last good config and surface the error (`app.config_error`).

### Surfaces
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

## Gotchas
- **`winit-core` is pinned to `=0.31.0-beta.2`** in Cargo.toml. iced_exdevtools 0.19.1 (pulled in by iced_layershell) doesn't compile against beta.5. Remove the pin when iced_layershell bumps.
- iced wants `&'static str` font names. `config::intern` leaks each distinct family name once.
- An invalid strftime string panics in chrono's `to_string`, so the clock formats with `write!` and falls back to an error string.
- Test against a throwaway config with `XDG_CONFIG_HOME=<tmpdir>` so you don't touch the real `~/.config/ariel`.
- Verify live behaviour with `umbriel layers --json` (filter on `namespace == "ariel-bar"` and the process's `pid`).

## Roadmap

Done:
1. ✅ Bar on every output, with per-output workspaces and hotplug (tested with virtual outputs)
2. ✅ Live-reloaded TOML config (`config.example.toml`)

Next:
3. Bar status widgets, each a service + widget pair:
   - battery: UPower over D-Bus (`zbus`)
   - sound: PipeWire / PulseAudio (`pipewire` or `libpulse-binding`)
   - wifi: NetworkManager D-Bus
   - bluetooth: BlueZ (`bluer`)
   - performance: CPU/RAM/temps (`sysinfo`, `/sys`)
4. OSD for volume and brightness (`src/osd/`, overlay layer surface)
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
- Clicking a workspace to switch hasn't been tested by hand.
- The colours, workspace styling and config-warning tooltip haven't been checked visually.
- Not tested on real multi-monitor hardware (the PX13 laptop) yet.
