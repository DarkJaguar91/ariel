# ariel

A lightweight Wayland desktop shell for the **umbriel** compositor, written in Rust with **iced**. It's meant to replace Noctalia (Quickshell/QML) on the owner's NixOS machines, using far less memory while keeping the same features.

## Build and run

System libraries (wayland, libxkbcommon, vulkan-loader, libGL) come from the flake dev shell, so build inside it:

```sh
nix develop -c cargo build
nix develop -c cargo run      # runs alongside Noctalia; Ctrl-C to stop
nix develop -c cargo test
nix build                            # Nix package (rpath patched for dlopen'd libs)
```

**Never use `path:.` with any nix command** (`develop`, `build`, `flake check`): it ignores `.gitignore` and copies the whole folder into the Nix store, `target/` (~18 GB) included, each time something changed. That filled the disk (267 copies, 2026-12-28). Plain `nix develop` / `nix build` copy only files git tracks: cargo in the dev shell still sees untracked files, but `git add -N <file>` new ones before `nix build` or `nix flake check`.

## Architecture

```
src/
├── main.rs            entry: load config, start iced_layershell daemon (StartMode::Background)
├── app.rs             top-level state + Message; routes messages; one bar surface per output
├── theme.rs           config colours/font -> iced styling (label(), pill(), iced_theme())
├── bar/               the top bar
│   ├── mod.rs         layer-shell surface settings + left/center/right layout
│   ├── spot.rs        wraps every bar widget: reports a press's widget position (`Message::BarPressed`) before the widget's own message
│   ├── item.rs        `item()`: the button every clickable bar widget sits in (hover highlight, full bar height to aim at)
│   └── widgets/       one file per bar widget
│       ├── mod.rs     Kind enum (widget names used in config)
│       ├── clock.rs, workspaces.rs, launcher_button.rs
│       ├── battery.rs, sound.rs, network.rs, bluetooth.rs, performance.rs
│       ├── notifications.rs bell + unread count; click opens the tab, middle-click toggles do not disturb
│       ├── media/         current player's title over a visualizer (visualizer.rs, own widget: redraws only the bar); hidden unless playing. Holds all players; the control center and media keys read them from here
│       ├── recording.rs   red dot + timer while recording (hidden otherwise), click stops
│       └── control_center.rs  bar button; the panel is in src/control_center/
├── config/
│   ├── mod.rs         Config structs, defaults, load(), path()
│   ├── watch.rs       inotify watcher on the config DIRECTORY -> reload events
│   └── color.rs       "#rrggbb[aa]" parser (+ tests)
├── grow.rs            popups growing in and shrinking out: from an edge, a bar widget or the middle (own widget: redraws only its surface)
├── fit.rs             panels as tall as their content (own widget): either reports the height so the surface follows (control center), or leaves the surface and treats the empty part as outside (launcher, clipboard)
├── pick.rs            list rows selected by pointing at them (own widget); a resting pointer doesn't count
├── panel.rs           surfaces of a keyboard panel (control center, launcher, clipboard): open, close with its way out, backdrop
├── backdrop.rs        invisible full-screen click catcher under popups
├── launcher/          app launcher (mod.rs) + ranking (matching.rs) + launch history/frecency (history.rs)
├── palette/           colours from the wallpaper: scheme.rs (picture → dark scheme), oklch.rs, umbriel_theme.rs (scheme → umbriel's `[colors]`), mod.rs (when to make and send it)
│   └── apps/          the scheme in other apps' files: gtk.rs, qt.rs (qt5ct/qt6ct + KDE), ini.rs (edit single keys), mod.rs (safe writes, extra shades)
├── clipboard/         clipboard history picker (mod.rs, looks like the launcher) + the entries (history.rs, in memory only)
├── wallpaper/         per-output wallpaper: stills drawn by ariel (tiles.rs pre-scales + tiles ≤1024 px), videos via mpvpaper (video.rs, with mpv's control socket)
│   ├── fade.rs        widget that keeps a picture up until every tile of the next is loaded, then fades over; can also fade in and out as a whole (`reveal`)
│   └── selector/      full-screen picker: cards fanned like a hand (fan.rs, custom widget), live preview behind; choices in ~/.local/state/ariel/wallpaper.json
├── capture/           screenshots (umbriel captures → `ariel __screenshot` child → review overlay: Copy/Save) and recording (wf-recorder; slurp for areas)
├── lock/              `ariel lock`: separate ext-session-lock process (iced_sessionlock) + PAM (auth.rs)
├── idle/              dim → lock → screen off → suspend; lock before sleep / on lock-session
├── ipc/               `ariel msg <cmd>` client + socket server ($XDG_RUNTIME_DIR/ariel-$WAYLAND_DISPLAY.sock)
├── control_center/    tabbed panel (on_demand overlay), one file per tab
│   ├── mod.rs         Tab enum (name/icon/height), state, open/select/close, rail
│   ├── graph.rs       filled line graph (CPU history), a hand-built mesh
│   ├── ui.rs          shared bits: tile, slider_row, stat, meter, card, truncate
│   ├── overview.rs    toggles, volume/brightness, current player
│   ├── connections/   one tab, two pages (`Tab::Connections(Page)`), switch at the top
│   │   ├── wifi.rs    on/off, network list, connect (password prompt), disconnect, forget
│   │   └── bluetooth.rs power, scan (auto-stops after 30 s or on leaving), connect/pair, disconnect, forget, battery
│   ├── calendar.rs    month to page through, under the weather (now, hours, days); opened by the clock
│   ├── media.rs       every player: cover, progress/seek, controls. Covers load and positions are polled only while open
│   ├── notifications.rs history list, do not disturb, clear all (state lives in src/notifications/)
│   ├── sound_tab.rs   output/input pickers + volumes, per-app volume (`sound` clashes with the service)
│   ├── performance.rs CPU history + per core, memory/swap, temps, load (1s ticks while visible)
│   └── battery.rs     stats, charge limit (asusd or UPower), power profile
├── notifications/     popups (one surface, resized to fit), history, do not disturb
│   ├── mod.rs         state: items (popup and/or history), timers, hover, limits (+ tests)
│   ├── glint.rs       time left, as light on the popup's top border (own widget: redraws only the popups' surface)
│   └── card.rs        one notification's look; measures and cuts popup text so the surface height is known
├── osd/               volume/brightness overlay surface, opened on demand, closed by a timer
├── format.rs          {placeholder} filling for widget format strings
├── services/          backends, no UI: data types, event streams, actions
│   ├── umbriel.rs     umbriel IPC client
│   ├── dbus.rs        shared system-bus helper: snapshot, re-snapshot on signals
│   ├── apps.rs        .desktop scanning (first id wins), Exec cleanup, icons, launch via umbriel `spawn`
│   ├── idle.rs        ext-idle-notify-v1 on its own wayland connection (thread)
│   ├── logind.rs      PrepareForSleep + delay inhibitor, session Lock signal, Suspend
│   ├── battery.rs     UPower DisplayDevice; battery Details; charge limit via asusd/UPower
│   ├── mpris.rs       media players (session bus), playing ones first; the first is "current"
│   ├── http.rs        GET with a curl child
│   ├── weather.rs     Open-Meteo: place by name (or the timezone's city), current weather and forecast
│   ├── artwork.rs     covers from file:// or http(s), scaled down
│   ├── spectrum.rs    visualizer levels: records the default output's monitor (own thread), FFT into 32 bands, shared through `levels()`
│   ├── power_profile.rs power-profiles-daemon
│   ├── network.rs     NetworkManager primary connection (+ wifi AP)
│   ├── bluetooth.rs   BlueZ: adapter, paired + nearby devices, scan/pair/connect/forget on one shared connection
│   ├── bluetooth_agent.rs  org.bluez.Agent1 pairing agent: auto-accepts "just works" for devices we pair, prompts the Bluetooth page otherwise
│   ├── brightness.rs  /sys/class/backlight read, logind SetBrightness write
│   ├── wifi.rs        NetworkManager wifi: APs (deduped by SSID), saved profiles, connect/disconnect/forget/scan; runs only while the tab is open
│   ├── clipboard.rs   ext-data-control-v1 on its own wayland connection (thread): reads copies, sets the clipboard
│   ├── paste.rs       presses the paste shortcut in a given window (virtual keyboard, short-lived connection)
│   ├── thumbnail.rs   small versions of other apps' pictures; big ones decoded in a child (`ariel __thumbnail`)
│   ├── notifications/ org.freedesktop.Notifications server: mod.rs (calls, signals, ids), text.rs (strip markup), icon.rs (pictures, scaled to ≤96 px)
│   ├── sound.rs       PulseAudio: outputs, inputs, app streams as one `Audio` snapshot (libpulse, own thread)
│   └── performance.rs /proc/stat, /proc/meminfo, hwmon temps
```

### Conventions (required)
- **One widget per file** under `src/bar/widgets/`. Widgets belong to the surface that shows them: future lock-screen or desktop widgets get their own `widgets/` folder in `src/lock/`, `src/desktop/`, not this one. Each one has a state struct, its own `Message` enum, `update`, `view(&self, …, cfg: &Config)`, and an optional `subscription`. `app.rs` wraps it: `Message::Clock(clock::Message)`.
- **Backends go in `src/services/`** and contain no UI.
- **Larger features get their own folder** (`src/osd/`, `src/launcher/`, `src/lock/`, `src/notifications/`, …). Never pile code into `main.rs` or `app.rs`.
- To add a bar widget: create the file, add a variant to `bar::widgets::Kind`, add a match arm in `bar::widget()`, add a field + `Message` variant in `app.rs`, and document the name in `config.example.toml`.
- Use `theme::label()` / `theme::pill()` for text and styling so everything follows the config's colours and font.
- Solid accent (`theme::tile`) is only for things that are on or off. The chosen one of several (page, device, network, power profile) uses the quieter `theme::choice`, the rail `Pill::Here`. Text on the accent is `theme::on_accent` (the background colour is see-through).
- Lists scroll with `theme::scroll` (thin bar, takes room only when there's something to scroll), text fields use `theme::field`, rows of a list with a selection `theme::list_row` + `pick`.
- Clickable bar widgets go in `bar::item::item`; add `mouse_area` around it for scrolling and middle-click.
- Status widgets' `view` returns `Option<Element>`; `None` (no battery, service down) makes the bar skip them with no gap. Their subscriptions only run when the widget is in the layout (`Bar::uses`).
- D-Bus services use `services::dbus::watch(sender, snapshot)`: they re-read a full snapshot after each debounced burst of signals instead of merging partial `PropertiesChanged` data. Same idea as umbriel's snapshot events.
- Icons are Nerd Font Material Design glyphs (`\u{f0xxx}`) as consts in each widget file.
- A bad config must never crash the shell: keep the last good config and surface the error (`app.config_error`).

### Surfaces
- Every surface is transparent (`App::style`); each view paints its own background. That's how the OSD gets rounded corners.
- Closing the control center on outside clicks: a transparent full-screen **backdrop** (overlay layer, `exclusive_zone -1`, created just before the panel so it stacks below it) closes it on any press, including on the bar. Its memory cost measured ~0.3 MB RSS. The panel is also `on_demand`, and any `Unfocused` (from any of our ids) or Esc closes it. iced_layershell attributes focus events to its "current surface", which a pointer press changes, so the id isn't reliable: bar widgets open on press, and the release then made the bar "current". **No other ariel surface may take keyboard focus** (bar, OSD, backdrop are `KeyboardInteractivity::None`).
- The control center opens at the bar widget that was clicked (centred on it, kept on screen, on that bar's output) and at `control_center.position` from `ariel msg`. Bar clicks go through `App::open_from_bar`, commands through `App::open_tab`. The surface has its full size from the start and `Grow` uncovers it, so nothing resizes or reflows per frame. On close the backdrop and keyboard go at once and the panel shrinks (`Panel`); its tab's `leave` and `window::close` wait for `Gone`, with a timer as a net. Bars are top or bottom only; side bars would need `grow::frame`, `left_at` and `surface` extended.
- Launcher and clipboard grow from the middle, notification popups from their screen edge, the OSD out of the bar's middle (`osd.position = "bar"`), all with `Grow`. For panels, `is_open()` is false while closing; use `owns(id)` to draw. The OSD grows back if shown again while shrinking.
- A notification popup that ends moves to `leaving` (a copy) until it has shrunk; its surface only gets smaller after that. Its progress is a `Motion` kept in the popup, not in iced's tree: `keyed::Column` matches children by a guess that's wrong for appending, and moved the animation to another card.
- xdg popups with a grab were considered for click-away, but a keybind-opened popup has no fresh input serial (the compositor dismisses it at once) and popups can't resize per tab.
- Control center tabs: add a variant to `Tab` (name, title, icon, height), a file with state + `Message` + `update` + `view`, a `Message::<Tab>` wrapper, and an arm in `enter()` if it loads data on show. The panel is as tall as its content (`Fit`, up to `MAX_HEIGHT`), so nothing in a tab may have `height(Fill)`, scrollables included. `Tab::height` is only the first guess; the last real height is remembered per tab. Every status widget with a tab opens it on click (network, sound, performance, battery); keep that true for new tabs.
- Popups that need state from bar widgets get it through getters (`sound.sink()`, `network.status()`, `bluetooth.state()`), not copies. Network/bluetooth backends run when the bar uses `control-center`, even if their widgets aren't in the bar.
- The OSD surface only exists while visible: `Osd::show` opens it on the focused workspace's output and starts a timer; a `generation` counter stops stale timers from closing a refreshed OSD.
- `iced_layershell::daemon` starts with no windows. `App::sync_bars` opens a bar per enabled output (`NewLayerShell` with `OutputOption::OutputName`) from umbriel's `outputs` snapshot/event, and closes bars whose output disappears.
- Geometry changes on reload are sent as `AnchorSizeChange` + `ExclusiveZoneChange` per bar id. These message variants come from `#[to_layer_message(multi)]`.

## umbriel IPC

Docs live in umbriel's source: `docs/user/ipc.md`. Find the source with `nix flake archive --json` in `~/.config/NixOS` (it's the `umbriel` input).

- Socket: `$UMBRIEL_SOCKET`, else `$XDG_RUNTIME_DIR/umbriel-$WAYLAND_DISPLAY.sock`. Protocol is one JSON object per line. Replies are `{"ok":…}` or `{"err":"…"}`.
- Queries: `{"cmd":"workspaces"|"windows"|"outputs"|"layers"|"focused-window"|…}`.
- Actions: `{"cmd":"action","action":"workspace-switch","workspace":2,"output":"DP-1"}`.
- Events: `{"cmd":"subscribe","events":["workspaces","outputs",…]}`, then `{"event":…,"data":…}` lines. Payloads are **full snapshots**: replace local state, don't merge. A subscription starts with the current state of each family, so don't query first (that raced: a change between query and subscribe was lost). Other events include `windows`, `layers`, `submap`, `screencast` and `theme` (umbriel's colours; ariel sets those, see Colours).
- Virtual outputs for testing hotplug: `umbriel output-create NAME 1920x1080` / `umbriel output-destroy NAME`.
- Protocols umbriel supports that ariel will need: wlr-layer-shell, ext-session-lock-v1, wlr-screencopy, ext-image-copy-capture, wlr/ext data-control (clipboard), ext-workspace, foreign-toplevel, umbriel-screen-capture-v1. It also has an audio-spectrum input (64 bands) that Noctalia feeds.

## Commands (`ariel msg`)
- `clipboard` (toggle the picker), `clipboard-clear`.
- `dnd-toggle`, `notifications-hide` (popups → history), `notifications-clear`, and `control-center notifications`.
- Also `launcher`, `lock`, `wallpaper-next`, `wallpaper-selector`, `screenshot window|region|screen`, `record [window|region|screen]` (again, with or without a mode, stops). Internal: `screenshot-ready <dir>` (sent by the `__screenshot` child). `ariel lock` (no `msg`) runs the locker directly.
- `volume-up`, `volume-down`, `volume-mute`, `brightness-up`, `brightness-down`, `control-center [overview|calendar|notifications|media|wifi|bluetooth|sound|performance|battery]`, `media-toggle`, `media-next`, `media-previous`. The volume/brightness names match `noctalia msg …`; Noctalia's media ones are `media toggle` etc. (with a space). Swapping umbriel keybinds (`~/.config/umbriel/keybinds.toml`) only means changing the program name.
- Any sink volume/mute change shows the OSD (unless the control center is open), from keys, the bar or another app. Brightness only shows when changed through ariel, because sysfs brightness writes don't notify.
- The sound service always runs now (not only with the sound widget), since keys and the OSD need it.
- Add a command: a variant + name in `ipc::COMMANDS`, then a match arm in `App::command`.
- The reply `ok` means queued, not done. Each client gets its own task with a 2 s read deadline, so a stuck client can't block keybinds. `screenshot-ready <dir>` only accepts a directory directly inside the screenshot cache (its directory is deleted afterwards).

## Notifications
- One item list holds popups and history. A popup that times out moves to the history **without** `NotificationClosed`, so its actions keep working there (like GNOME; `notify-send --wait` therefore waits until it's dismissed). Exceptions: `transient` ones are dropped, and an explicit `expire_timeout` sends "expired" and leaves a history entry without actions.
- The history and do not disturb are in memory only: both reset when ariel restarts.
- We queue for the bus name (no flags), so ariel takes over when another daemon quits. `enabled = false` drops the connection and the name.
- Default/button actions send `ActivationToken` first so the app may focus itself. umbriel only gives tokens to programs it spawns, so `umbriel::activation_token` has it spawn `ariel __activation-token <socket>`, which sends its `$XDG_ACTIVATION_TOKEN` back.
- `body-markup` isn't advertised; known tags are stripped anyway because some apps send them.
- Pictures over 1 MP are decoded in a child (`ariel __thumbnail`, `services/thumbnail.rs`), same reason as wallpaper thumbnails.
- A `SizeChange` sent before iced_layershell has created the surface is silently lost, so the size is sent again on the window's `Opened` event.
- zbus is built without its `proxy` feature: use `MatchRule`/`call_method`, not `fdo::DBusProxy`.

## Clipboard
- Never on disk, by design: no history file, and ariel serves the clipboard itself instead of `wl-copy`, which writes to a temporary file. `Content`'s `Debug` prints only sizes, so logs stay clean. Quitting ariel drops the history and whatever it was serving.
- Copies offering `x-kde-passwordManagerHint` are skipped (`wl-copy --sensitive` sets it, for tests). Our own offers carry `application/x-ariel-clipboard` and are skipped too: reading one back would deadlock, since the reading thread also serves it.
- One type is kept per copy: files, else text, else an image. Rich text (HTML) comes back as plain text.
- Choosing an entry pastes it: `focused-window` (asked when the picker opens) still names the window that had the keyboard; after closing, `paste::into` waits until that window reports `focused`, asking umbriel to focus it if another got it, and presses nothing if that fails. Terminals (by app id or process name) get Ctrl+Shift+V, except for images.
- Limits: text 1 MiB, images 16 MiB each, 48 MiB in total.

## Colours
- `cfg.colors` is what views use; `cfg.palette` is `[colors]` as written. `Config::resolve_colors` merges: set by hand > wallpaper scheme > defaults. Call it after changing either.
- The scheme takes hue and strength from the picture, but lightness is fixed per role (OKLCH), so contrast holds for any wallpaper (tested for every hue). Dark schemes only.
- A grey picture with one strong colour in it (`scheme::detail`: at least 0.2% of the pixels, nearly all one hue) keeps grey backgrounds and takes its accent from that colour.
- It follows the focused output's wallpaper, checked only when a wallpaper changes, not when focus moves.
- Made in a child (`ariel __cache scheme`), cached in `~/.cache/ariel/wallpaper/schemes/` by file; bump `SCHEME_VERSION` when changing how schemes are made. `last.json` colours the first frames after a start, and the lock screen.
- umbriel gets the whole `colors` table as one runtime override (`config-set`; one reload). It replaces the table, so every key has to be in it. Its files aren't touched; `config-unset` gives its own colours back. Sent again when umbriel restarts.
- Other apps (`colors.gtk`, `colors.qt`, both on by default) get the wallpaper's scheme through files, never colours set by hand (same as umbriel). Only our own files, lines and keys are touched; turning it off, also while ariel wasn't running, takes them out.
  - GTK: `gtk-{3,4}.0/ariel.css`, imported by a line in `gtk.css` after other imports (Noctalia's leftovers lose, the user's own rules win). GTK reads it once, at start, so running apps keep their colours. GTK 3 needs the `adw-gtk3-dark` theme for the names to mean anything. Going back to Noctalia: turn `gtk` off first, or our import keeps winning.
  - Qt: `qt{5,6}ct/colors/ariel.conf`, chosen in `qt{5,6}ct.conf`. The plugin watches the directory of the settings, not `colors/`, so the settings are replaced (renamed over) on every change: that recolours running apps after 3 s. Needs `QT_QPA_PLATFORMTHEME=qt5ct` (both plugins answer to it).
  - KDE's libraries (EasyEffects) ignore that: they get `~/.local/share/color-schemes/ariel.colors`, plus the same groups and `[UiSettings] ColorScheme=ariel` in `kdeglobals`. Read at start.
- Launcher ranking: every typed word must match the name, or the start of a keyword. Typos are forgiven from five letters, since shorter words are often one letter apart (fire/file).

## Media
- The visualizer only records while the widget is in the bar and a player is playing, and only the *monitor* of the default output, never a microphone. Its subscription is keyed by output name, so a device change restarts it. Levels go through a static, not messages: a message per frame would rebuild every surface. About 2% of a core while playing.
- Levels are relative to the loudest recent band, so quiet music moves as much as loud.
- MPRIS never announces the position as it moves; the tab polls it once a second.
- Testing without touching the owner's audio or players: a private `pulseaudio -n` with `module-null-sink` and a unix socket in the nested session's `XDG_RUNTIME_DIR` (`PULSE_SERVER`), plus `mpv --script=<mpvScripts.mpris>` on the private D-Bus.

## Weather
- Open-Meteo needs no key; its licence asks for the credit shown on the card. Only the place is sent, and only while the Calendar tab is open: on opening if older than 15 min, then checked every minute. A failed fetch keeps the old weather, marked "Not up to date".
- An empty `weather.location` means the timezone's city, on purpose instead of locating by IP. The place search only knows bare names, so the part after a comma is matched against region/country here.
- Hours are the place's own local time; don't compare them with `Local::now()`. The time of fetching is a `SystemTime`, since `Instant` stands still during sleep.
- The tab's height is fixed (six weeks, room for all of the weather), so nothing moves when it loads or pages. The overview must stay at least as tall as the rail (8 tabs).

## Gotchas
- iced's image atlas (2048 px layers) silently draws nothing for some larger images. Wallpapers are pre-scaled to the output's exact pixel size and cut into ≤1024 px PNG tiles in `~/.cache/ariel/wallpaper/`, drawn by path so iced drops the CPU copy after upload. A child does the scaling, one at a time. With 2048 px tiles scaled in the shell, private memory grew to ~370 MB over a dozen changes; now it stays at ~28 MB.
- Changing wallpapers without a gap: iced draws nothing for an image that isn't loaded yet, so never swap handles directly (it showed an empty screen for up to ~0.9 s). `Fade` asks `measure_image` until all tiles are there. On apply the selector's cards close but its preview stays (`leaving`) until the wallpaper sends `Settled`; the wallpaper starts from the preview's tiles, so it needn't wait for scaling. A video plays above its own still frame, continuing where the preview was (`time-pos` over mpv's socket), and the old one stops once the new one moves.
- Surface format: iced takes the first non-sRGB format, which on Vulkan here was `AB30` (10-bit colour, **2-bit alpha**): every see-through surface was rounded to 0, ⅓, ⅔ or 1, so the bar was solid and fades jumped in steps. `main::prepare_graphics` sets Mesa's `vk_wsi_force_bgra8_unorm_first`. Check with `WAYLAND_DEBUG=1`: the format in `create_immed` should be 875713089 (`AR24`), not 808665665. The OpenGL backend has proper alpha too, but takes ~20 MB more.
- Selector animation: opening fades the preview in (`Fade::reveal`) while the fan rises; `leave()` sinks the cards and `hide()` fades the preview, at once for Esc, after `Settled` for Enter. Both surfaces close when both are done (`finish`), with timeouts as a net. mpvpaper can't fade, so mpv saves its current frame and that fades instead.
- Checking transitions: record a nested session with wf-recorder while a script switches between plainly coloured pictures and videos, then classify a patch of every frame (ffmpeg `crop,scale=1:1`). Any dark or old-coloured frame is a gap.
- Lock screen can't be screenshotted (umbriel blanks capture while locked). Test the locker in a nested umbriel (`umbriel -c <empty.toml>`, new `wayland-N`); it runs headless here.
- Don't `pkill -f <word>` in a shell whose own command line contains that word.
- PAM bindings (pam-sys) use bindgen: the flake adds `rustPlatform.bindgenHook` and `linux-pam`.
- Without a registered agent, bluetoothd refuses LE Secure Connections pairing even for "just works" mice ("No agent available for request type 2"). The agent lives on the shared bluetooth connection, is registered when the Bluetooth page opens and before every Pair, and refuses requests when no page is open to ask. The system bus won't let another client introspect it; check for a red error on the page instead.
- BlueZ stops a discovery when the D-Bus connection that started it closes, so `services::bluetooth` keeps one connection in a `OnceCell` for all actions.
- Driving the UI in tests: `wlrctl pointer move -5000 -5000; wlrctl pointer move X Y; wlrctl pointer click left` (logical coordinates; `nix build nixpkgs#wlrctl`). `umbriel outputs --json` gives the scale.
- Wi-Fi: a new profile is made with `AddAndActivateConnection` (NM fills the SSID from the AP; we pass `key-mgmt` + `psk`). If it doesn't reach "activated", the profile is deleted so a wrong password isn't saved. WPA2/WPA3 transition networks use `wpa-psk`; WPA3-only uses `sae`.
- The charge limit goes through asusd (`xyz.ljones.Platform.ChargeControlEndThreshold` on `/xyz/ljones`), which allows it without root. Without asusd it falls back to UPower's on/off `EnableChargeThreshold`; sysfs `charge_control_end_threshold` is root-only.
- `libpulseaudio` is linked, not dlopen'd: it's in the flake's `linkedLibs`, not `runtimeLibs`.
- `sound.rs` keeps two copies: `current` (with optimistic volume changes, so held keys build on each other) and `published` (what the UI last got). Diff new snapshots against `published`; diffing against `current` swallowed every key/slider change, because the optimistic copy already matched the server's report.
- `sound.rs` refreshes are coalesced: a change during a re-read sets `again` and one more runs after. Parts carry a generation number so a stale refresh's callbacks are dropped. `Target::DefaultOutput` is resolved by the worker, so keys and the bar act on whatever is default at that moment.
- `sound.rs`: libpulse callbacks run on libpulse's own thread. They only send a `Cmd` to the worker thread, which does all context calls under `mainloop.lock()`. Keep it that way; don't share state with the callbacks.
- zbus 6 deprecates the `zvariant::Owned*` re-exports; use `zbus::OwnedObjectPath` / `zbus::OwnedVariant`.
- iced builds a tokio runtime with one worker per CPU (34 threads on this 32-thread laptop). `main` sets `TOKIO_WORKER_THREADS=2` unless already set: 55 → 25 threads. The rest: mesa GL driver queues (`ariel:gl/sh/cs/disk$`…), pulse, idle, inotify, clipboard, zbus.
- Measured (release, settled, still wallpaper): ariel 25 threads / 103 MB RSS / 23 MB anon; Noctalia 44 / 185 / 53. mpvpaper (video wallpaper) is ~210 MB either way.
- **`winit-core` is pinned to `=0.31.0-beta.2`** in Cargo.toml. iced_exdevtools 0.19.1 (pulled in by iced_layershell) doesn't compile against beta.5. Remove the pin when iced_layershell bumps.
- iced wants `&'static str` font names. `config::intern` leaks each distinct family name once.
- An invalid strftime string panics in chrono's `to_string`, so the clock formats with `write!` and falls back to an error string.
- Test against a throwaway config with `XDG_CONFIG_HOME=<tmpdir>` so you don't touch the real `~/.config/ariel`. Set `XDG_DATA_HOME` too, or the KDE colour scheme lands in the real `~/.local/share`.
- The NixOS service's PATH is only coreutils/grep/sed/systemd, so the package wraps `bin/ariel` with mpvpaper + mpv on PATH (`runtimePrograms` in flake.nix). Before that, video wallpapers silently failed under the service ("mpvpaper: No such file or directory" in `journalctl --user -u ariel`). Any new external program goes in that list.
- Wallpaper selector memory: decoding big pictures in the shell left ~100 MB in its heap that `malloc_trim` didn't return, so thumbnails and previews are made by a child (`ariel __cache thumbnail|preview …`, `tiles::child_main`) and the shell only reads the cached JPEGs. iced uploads images through a `StagingBelt` of 4 MiB chunks and keeps every chunk forever; a bigger image gets a chunk its own size (heap memory on the GL backend), so previews are cut into ≤1024² tiles. Measured: +17 MB anon after browsing, flat across opens.
- iced can't rotate quads, and an image's `border_radius` is applied to its unrotated bounds. The fan draws card frames/shadows as hand-built triangle meshes (with a fading fringe for antialiasing) and thumbnails as rotated images, one `with_layer` per card, since within a layer iced draws all meshes before all images.
- Selector video previews: mpvpaper `--layer top`, above an opaque ariel surface on the top layer (the still preview, created first; umbriel stacks later surfaces above earlier ones within a layer), below the transparent card overlay. Making the overlay transparent once umbriel reported mpvpaper's surface `mapped` still flashed the windows: mapped ≠ a real frame yet. Checked with a red kitty window in a nested umbriel and bursts of `grim -t ppm` frames.
- Fan stacking order is a stable sort of last frame's order (`fan::restack`). Any fixed tie-break made a neighbour pop over the other when the hand came to rest in one of the two directions.
- Don't `pkill`/`pgrep -f target/release/ariel` while testing: the owner may be running that binary (`ariel-dev` unit). Copy it to the scratchpad and match that path.
- Screenshots: umbriel's `screenshot-*` actions take a `pipe` shell command that gets the PNG on stdin (and skip umbriel's own save/clipboard). ariel passes `'<current_exe>' __screenshot '<dir>' '<socket>'`; the child stores `shot.png`, cuts ≤1024 px PNG tiles, then sends `screenshot-ready`. Dirs live in `~/.cache/ariel/screenshots/`; each new shot clears the others. Copy is `wl-copy --type image/png`.
- Recording: wf-recorder gets `-y -f <file>` plus `-o <output>` or `-g "x,y WxH"` (window: umbriel `focused-window` x/y/w/h, layout coordinates; region: slurp's output). Stop = SIGINT (PDEATHSIG is SIGINT too, so the file is finished if ariel dies). Its stderr goes to `~/.cache/ariel/wf-recorder.log` (a pipe nobody reads would block it). It only grabs frames on damage, so an idle screen gives a low frame rate.
- Image files are decoded by content (`ImageReader::with_guessed_format`): `wallhaven-ex.png` is really a JPEG.
- Fully isolated nested session (what the notification checks used): give umbriel its own `XDG_RUNTIME_DIR` plus `WLR_BACKENDS=headless`, and find its socket there. Picking `wayland-N` out of its log once matched the real session. Wrap it in `dbus-run-session --config-file=<own conf>` (NixOS has no default session.conf there). No sound service in it.
- Testing overlays safely: run a nested `umbriel -c <empty.toml>` (it prints its `WAYLAND_DISPLAY`), `umbriel output-create TEST 1920x1200` with `UMBRIEL_SOCKET` pointing at the nested socket, start the dev ariel there (`LD_LIBRARY_PATH` from the dev shell), screenshot with `grim -o TEST` (`nix build nixpkgs#grim`). `wlrctl keyboard type l` sends letters (not arrows); `wtype -s 80 -k Return` sends any key (without the pause its first key is lost), and the first key only closes umbriel's keybinds hint.
- Verify live behaviour with `umbriel layers --json` (filter on `namespace == "ariel-bar"` and the process's `pid`).

## Roadmap

Done:
1. ✅ Bar on every output, with per-output workspaces and hotplug (tested with virtual outputs)
2. ✅ Live-reloaded TOML config (`config.example.toml`)
3. ✅ Bar status widgets: battery (UPower), sound (libpulse), network (NetworkManager), bluetooth (BlueZ, plain zbus, no `bluer`), performance (/proc + hwmon, no `sysinfo`)

4. ✅ OSD for volume and brightness, driven by `ariel msg` (`src/osd/`, `src/ipc/`)

5. ✅ Control center: wifi/bluetooth/sound/power-profile tiles, volume + brightness sliders, MPRIS controls
5a. ✅ Tabbed control center: overview, performance, battery (stats, charge limit 75–100% via asusd, power profile)
5b. ✅ Wi-Fi tab: on/off, scan, list, connect to saved/open/new (password) networks, disconnect, forget
5b2. ✅ Bluetooth page in a combined Connections tab (Wi-Fi | Bluetooth); bar bluetooth icon opens it
5c. ✅ Sound tab: output + input pickers with volume/mute, per-app volume/mute. Click the bar's sound widget to open it (middle-click mutes)
5d. ✅ Media tab (all players, progress, artwork) + bar widget with visualizer
5e. ✅ Calendar tab with weather; click the clock

6. ✅ Launcher, wallpapers (still + video), lock screen + idle (dim, lock, screen off, suspend, lock before sleep)
6a. ✅ Wallpaper selector (`ariel msg wallpaper-selector`): fanned cards from `wallpaper.images` / `wallpaper.videos`, preview behind, arrows/scroll/click, Enter or click the middle card applies

7. ✅ Notifications: server, popups, history tab, bell widget, do not disturb

Next:
8. ✅ Clipboard history picker (data-control, `src/clipboard/`)
11. ✅ Screenshots (window/region/screen → review overlay with Copy/Save) and recording (window/region/screen, toggle), `[screenshot]` / `[recording]` config
12. Package into the NixOS flake (`~/.config/NixOS`) as an input + a systemd user service on `umbriel-session.target`, then retire Noctalia

Ideas: popups via iced_layershell `NewPopUp`.

## Known bugs
- Notification popups at a `bottom-*` position jump for a frame when the surface changes size: umbriel places it by the new size before the new buffer arrives. A full-height surface with an input region would avoid it.
- Hotplug: the bar for a newly connected output can open on another output (seen with virtual outputs, 2026-12-28). `sync_bars` runs on umbriel's `outputs` event, sometimes before layershellev has the new `wl_output`'s name in `xdg_info_cache`; `OutputOption::OutputName` then resolves to `None` and the compositor picks.

## Unverified so far
- UI pass of 2026-12-28 (quieter highlights, bar hover, fitted panel heights, CPU graph, weather rows, forget confirmation, accent from a detail): checked in a nested umbriel with the bar at the top and bottom. Launcher and clipboard (fitted height, pointing, wheel, keys with a resting pointer, clicking the empty part) and the sound tab's streams were checked there too. Not checked: the lock screen's new text field, the panel's height with players or many notifications, confirming a forget, dragging the charge limit.
- Calendar and weather: checked in a nested umbriel against the real service (metric/24 h, imperial/12 h, a region, an unknown place, turned off, paging). Not checked: going offline with old weather shown, after sleep, the timezone's city live (only its unit test).
- Control center at the clicked widget, and growing: checked in a nested umbriel with virtual clicks (left, middle and right of the bar, top and bottom bar, a bar on an unfocused output). Not checked: the media widget itself, the real screen's scale. The first virtual click in a nested session is lost (older builds too), so click once before testing.
- Gapless wallpaper changes: every frame checked in a nested umbriel at 2880×1800, scale 1.33 (pictures and videos, from the selector and from config edits, Enter pressed at once). Not checked: several outputs, slideshows, `contain` fit.
- Wallpaper colours: checked in a nested umbriel (images, a video, own colours, turning each part off) and on a contact sheet of the owner's 62 wallpapers. Not checked: several outputs, the lock screen's colours, umbriel's tabs/title bars/overview by eye.
- Colours for other apps: checked in a nested umbriel with gtk3-widget-factory, small GTK 4 and libadwaita windows, qt6ct and EasyEffects, a wallpaper change under them, and turning it off. Not checked: Qt 5 apps, OrcaSlicer, Firefox, the owner's real session (whose NixOS config lacks adw-gtk3 and qt6ct as of 2026-12-29).
- Media: checked in a nested session with mpv on a private PulseAudio: widget, tab, controls, seeking, two players, output switch. Web covers checked against a local server. On the real machine only reading PipeWire's monitor was checked (with parec). Not recorded as tried: Firefox, Spotify.
- Clipboard: picker tried by the owner on the real screen ("looks good"). Auto-paste confirmed by the owner, and checked in a nested umbriel with kitty and a GTK entry (Enter, click, pointer over another window, target closed); which apps the owner tried isn't recorded, so browsers, Electron and X11 apps may be untested. Also checked in a nested umbriel with wl-copy/wl-paste and `wtype` keys: text, images, files, secrets skipped, search, Enter/arrows/Esc/Shift+Delete, clicks, limits. Not checked: real apps (browser images, file managers, KeePassXC/Bitwarden), X11 apps.
- Notifications: checked in a nested umbriel with virtual clicks: timeouts, hover, replace, dismiss, default/button actions, tokens sent, do not disturb, history tab, name hand-over, output removal, positions. Not checked: real apps (browser, chat, Electron), whether a token really focuses the app's window, middle-click on the bell, clicks inside the history tab, the real screen's scale.
- Lock screen: confirmed by the owner (look, video-still background appearing with the widgets, unlocking). Idle timeouts set but not yet observed end to end; suspend and lock-before-sleep haven't run for real (the inhibitor is taken).
- Screenshots/recording, checked in a nested umbriel: window and screen shots, the review overlay layout, `c` copies (clipboard offers image/png), clicking Save writes the file, recording screen and window (files play), the bar timer. Not checked: region modes (umbriel's selector and slurp need a real drag), Enter/Esc keys on the overlay, audio, a VAAPI codec, anything on the real screen.
- Wallpaper selector: checked in a nested umbriel on a 1920×1200 virtual output: layout, thumbnails (cold and cached), preview, click-to-select, click-to-apply, scroll, `h`/`l`/Space (wlrctl can't send arrows/Enter/Esc), the saved choice reopening selected, memory. Not seen on the real laptop screen (scale 1.33) yet; arrows/Enter/Esc/Shift+Enter, Home/End, applying a video, and multiple outputs haven't been pressed for real.
- Wallpaper: still (tiled) checked on a virtual output; video starts mpvpaper and dies with ariel. Slideshow rotation and per-output overrides haven't been watched.
- Launcher: confirmed working by the owner (`Mod` opens it).
- Wi-Fi tab: list, scan and the connected network's buttons are checked. Connecting, the password prompt, disconnect and forget haven't been clicked (testing them from a session that runs over this wifi would cut it off). Hidden networks and enterprise (802.1X) logins aren't supported yet.
- Bluetooth: power, scan start/stop (and stop on close), the nearby list and the page layout are checked. Pairing/connecting/disconnecting/forgetting a real device haven't been. The pairing agent registers (checked: no error on the page) but hasn't paired a real device yet; the first attempt without it failed with bluetoothd's "No agent available for request type 2".
- Click-away: verified with virtual clicks (`wlrctl pointer`) on the desktop, empty bar, and the opening icon itself, after opening from a bar widget.
- Sound tab: device lists, defaults and app streams match `pactl`. Switching devices and dragging the app/mic sliders haven't been clicked.
- Charge limit slider and "Charge to 100% once" haven't been clicked (they write asusd's persistent setting).
- Control center: opening/closing via `ariel msg`, the layout, and close-on-unfocus (window-focus action) are checked. Clicking tiles, dragging sliders, media buttons and Esc haven't been tested by hand.
- umbriel keybinds still call `noctalia msg`; ariel's OSD has only been driven by running `ariel msg` by hand. Both shells show an OSD while both run.
- Launcher, clipboard, notification and OSD animations: checked in a nested umbriel with the bar at the top and bottom (typing, pasting into kitty, reopening mid-close). The OSD was checked with a notice only, not volume or brightness.
- OSD on a non-focused or second output, and `position = "top"/"bottom"/"center"`, not seen since it animates.
- Sound click-to-mute / scroll-volume and bluetooth click-to-toggle haven't been tested by hand (external volume/mute changes do show up live).
- Wired, VPN, and "connecting" network states, and bluetooth with a connected device, haven't been seen live.
- Clicking a workspace to switch hasn't been tested by hand.
- The colours, workspace styling and config-warning tooltip haven't been checked visually.
- Not tested on real multi-monitor hardware (the PX13 laptop) yet.
