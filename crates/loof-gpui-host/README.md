# loof-gpui-host

The GPUI host of the shell: it draws the Docks, the Bars, the Launcher and their popups. The core
starts it with `--surfaces`, `--ws-port`, `--session`, `--core-pid` and the WebSocket token in the
environment. Each surface announces itself in `hello`, then beats every second; the host stops with the
core.

## Building

A GPUI workspace of its own, outside the product workspace: the GPUI graph keeps its lock, its
`deny.toml` and its toolchain. The host is its root; `crates/loof-gpui-kit` (the widget kit) and
`crates/loof-settings` (Settings, `gloof-settings.exe`) are members and share the same lock, the same
`[patch.crates-io]` (the patched GPUI) and the same `target/`. From the root of the repository:

```powershell
python scripts/gpui-vendor.py          # the patched GPUI in target/gpui-vendor, verified
cd crates/loof-gpui-host
cargo build --locked                   # the host alone, its binary in target/debug next to the core
cargo build --locked -p loof-settings  # Settings
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked        # host, kit and Settings
cargo deny --locked check advisories licenses bans sources
```

A `cargo build` with neither `-p` nor `--workspace` compiles the host only. `dev-run.ps1` and
`package.ps1` build the host **and** Settings: both binaries ship next to the core.

`gpui-vendor.py` applies the patches and modules of [`third_party/gpui`](../../third_party/gpui/README.md)
to the pinned crates, then compares every file with the reviewed manifest. A fix of GPUI is made
there, never here.

`dev-run.ps1 -Profile <name> -Parallel` runs a whole candidate session, Settings included, next to the
active shell, without any system effect.

## Gallery of the widget kit

`crates/loof-gpui-kit/examples/gallery` shows each widget of the kit in each of its states (normal,
hover, focus, disabled, error; hover and focus are frozen there by `.preview(…)`), with an interactive
"Live" section on each page.

```powershell
cargo run -p loof-gpui-kit --example gallery                  # one tab per page
cargo run -p loof-gpui-kit --example gallery -- --page select
```

## Captures: never a copy of the screen

**No tool of this repository copies the screen** (`CopyFromScreen`, `BitBlt` or `StretchBlt` from the DC
of the screen or of a window, `PrintWindow`, Graphics Capture on a window or a monitor, external tool).
The GPUI windows are DirectComposition surfaces: `PrintWindow` does not see them, and a copy of the area
of the screen photographs what covers them, that is the user's desktop.

The capture is made **inside the process of the application**, from its own rendering: the presentation
provider of the kit (`loof-gpui-kit`, `presentation.rs`) keeps the swap chain of each window;
`capture_png` copies its back buffer into a D3D11 staging texture that the CPU reads, and `capture.rs`
drives the request (redraws, check of fresh frames, writing of the PNG).

| Variable | Effect |
| --- | --- |
| `LOOF_SETTINGS_GPUI_CAPTURE=<image.png>` | the gallery or Settings captures itself, writes the PNG and quits (exit code 1 on failure); `LOOF_SETTINGS_GPUI_CAPTURE_DELAY_MS` sets the wait (2,000 ms) |
| `LOOF_SETTINGS_GPUI_OFFSCREEN=1` | Settings opens **outside every screen**: its window is created hidden, without focus or taskbar button, and shown only once parked left of the virtual desktop (`offscreen.rs`). `LOOF_SETTINGS_GPUI_WINDOW` sets its size (at least the minimum, 960 × 540) |
| `LOOF_GPUI_CAPTURE_WATCH=<folder>` | on request: a script writes the path of the PNG into `<folder>/request.txt` (write, then rename), the application captures and answers in `<folder>/response.txt` (`ok path` or `error message`); it does not quit |

Properties (test `crates/loof-gpui-kit/tests/capture_leak.rs`): a window of a plain colour laid on top
leaves no pixel of its colour in the capture; a window outside the screens can be captured; a minimized
window presents no frame any more, and its capture then fails cleanly ("no fresh frame") instead of
reading a stale buffer again. Limits: the image is the **client area** in physical pixels (no title bar,
no system frame); the windows of the system (emoji panel, IME panel) and those of another process are not
in it; the popups of the kit, drawn in the window, are.

## Tracing the Dock

What the Dock receives from the core and draws while its icons come and go (an application that
opens or closes, a window that is replaced) can be written to a file, to replay a sequence that only
shows on a real screen. Nothing is built, opened or written without the variable (every call site
asks `dock_trace::on()` first), so it costs nothing when absent.

| Variable | Effect |
| --- | --- |
| `LOOF_DOCK_TRACE=<file>` | read once when the host starts: writes JSON lines into `<file>` (an earlier trace is replaced), flushed line by line; `Dock trace: <file>` is printed on stderr |

In a session started by the core (`dev-run.ps1`), set it in the environment the core is started
from: the host inherits it. One object per line, `t` in milliseconds since the host began tracing,
`surface` the Dock that wrote it (`src/dock_trace.rs`):

| `ev` | When | Fields |
| --- | --- | --- |
| `state` | every state of the core that reaches a Dock | `held` (a gesture keeps it waiting), `entries`: `key`, `windows`, `focused`, `minimized`, `pinned`, `kind`, `items` |
| `shown` | the state was shown | `keys` (the icons of the row), `changed`, `ghosts` (`key`, `at`, `separator`, `held`: a departure that waits, `silent`: handed over to another icon, `wave`), `deflates`, `starting` (applications that got a window less than 1.5 s ago, `ago_ms`), `launches`, `focused` (the item that holds the focus), `watching` (`null` when the Dock shows the windows that close, otherwise why not) |
| `context` | the style, the declaration of the surface, a fullscreen application or the auto-hide changed what the Dock reads | `why` (`style`, `configure`, `covered`, `auto-hide`), `effect` (`null` without the Dock app response Effect, else `launch`, `focus`, `close`, `intensity`, `duration_ms`, `timeout_s`), `reduced_motion` (Windows animations off), `listed`, `covered`, `hidden`, `edge`, `watching` |
| `click` | a click reached an item (`activate`) | `index`, `key`, `kind`, `windows`, `focused`, `minimized`, `commands` (the methods that leave for the core) |
| `perform` | an action of the Dock starts, whatever started it (a click on an idle pin, a menu, a jump list, a drag off the Dock, a Flyout) | `action`, `spot`, `commands` |
| `answer` | the Dock decided about an answer of the Dock app response Effect | `what` (`launch`, `press`, `deflate`, `leave`), `key`, `source` (what made it answer: `dock_click` for a click or any action of the Dock, `focus_change` for an application that took the focus from anywhere, `launcher` and `first_window` for a start the core told, `window_closed` for a window that disappeared), `played`, `reason` (why nothing plays: no Effect, the choice is none, Windows animations off, already launching, the application is starting, a click on the Dock pressed it already, the Dock is retracted…; also why a start waits: no icon on the Dock yet), `effect` |
| `frame` | every rendered frame, for 3 s after a change of the list of icons and for as long as an answer of the Dock app response Effect is under way (a launch, a press, a deflate, an icon that leaves) | `content_width`, `content_left`, `glass_width`; `model` (centre of each icon along the edge as the layout computes it) and `painted` (as the last paint measured it, with `painted_keys`); `shifts` that run (`key`, `from`, `to`, `value`), `separator_shift`; `ghosts` (`room` still taken, `scale`, `opacity`); `deflates`, `presses`, `launches`; `drawn` (what the paint is handed for each icon that answers: `lift`, `grow`, `glow` and `ring` of a launch, `sunk` by a press, `scale` and `opacity` under a deflate); `vanish` (progress of an unpin), `arrival`, `carry`, `drag`; `waves` above 1; `pointer`, `over_item`, `over_capsule`, `focus_slide` |

Reading a trace: an icon that is drawn twice has a `ghosts` entry and the same key in `keys`; a
row that widens for a moment shows in `content_width`; icons that slide show in `model` and
`painted`, and a `painted` that disagrees with `model` is the layout of GPUI disagreeing with the
Dock's own geometry. The states are enough to replay a sequence in `src/dock_sequences.rs`.

A review where an animation of the Dock app response Effect does not play is read from the `click`,
`perform` and `answer` lines: a click that never reaches the Dock leaves no `click`; one that does
says what it started (`perform`) and, for each answer, whether it plays or why not. An answer that
plays shows in the `frame` lines that follow, with what the paint was handed in `drawn`. A Dock
closed to the Effect says so in `context` (`effect`, `reduced_motion`, `covered`, `hidden`).
A launch that does not start from the Dock leaves no `perform`: if the core told the Dock (the
Launcher launched it, or the first window of a new process showed up) there is an `answer` with the
source `launcher` or `first_window`; a process that began more than 15 s ago (a tray application
showing its window again) is told to nobody, and nothing plays. A focus taken from elsewhere
(Alt+Tab, a click on a window) leaves an `answer` with the source `focus_change`, played or not.

### Real rendering of the Dock, off screen

`src/dock_render.rs` draws the real `Dock` in a GPUI window created hidden and parked outside every
screen, and reads back what it painted, never the screen: the icons' own transformation (`probe`,
tests only), and the pixels of its own swap chain (`loof_gpui_kit::presentation::capture_frame`).
Both tests open a window and are ignored by default:

```powershell
cargo test the_icons_stay_where -- --ignored --nocapture
cargo test every_answer_of_the_app_response -- --ignored --nocapture
cargo test the_answers_play_in_a_window_made_a_surface -- --ignored --nocapture
```

The second feeds the Dock what the core sends (the style, the declaration of the surface, one
`windows` event at a time), clicks as GPUI hands the click to the Dock, and checks, on each edge of
the screen, with the pointer on the icon and without, that a launch (each animation), a press, a
deflate and an icon that leaves move, swell, shrink or fade the pixels of the icon, and, with no
click on the Dock, that an application taking the focus presses its icon and that a start the core
tells (the Launcher launched it, its first window showed up) launches it. The third does
the same with the presentation, the shell-surface styles and the click-through of the host.

## Settings

The window of `loof-settings` is the shell of Settings: sidebar (Home, Library, Updates, System),
breadcrumb with its way back (history of the model's `Router`), adaptive button **Save** / **Save and
restart**, **Discard**, panel of the changes and confirmation on close. Everything about an object or a
Theme is edited in Carve (`src/carve/`, faces `Look` and `Options`); the former `objects/…` paths are
aliases that `loof_settings_model::route::legacy` sends there.

| File (`crates/loof-settings/src`) | Role |
| --- | --- |
| `app.rs` | `Shell`: model of Settings, client of the core, saving, restart, previews, closing |
| `chrome.rs` | drawing: sidebar, header, panel of the changes, closing dialog |
| `previews.rs` | preview sessions `settings.theme.preview` / `settings.effects.preview` (planning, without GPUI) |
| `kinds.rs` | table `kind` → widget of the kit, and the test that it covers the real registry |
| `kinds_page.rs` | demonstration page of the widgets by `kind` on real parameters |

Development access: a click on the state of the connection, at the foot of the sidebar, opens the
diagnostic, which leads to the Gates page and to the demonstration of the `kind`s.

Trial variables, all ignored when absent:

| Variable | Effect |
| --- | --- |
| `LOOF_SETTINGS_GPUI_PAGE=diagnostics\|gates\|kinds` | opens on a development page |
| `LOOF_SETTINGS_GPUI_OFFLINE=1` | demonstration snapshot (compiled registry, example configuration) without a core: captures and trials of the interface, saving impossible |
| `LOOF_SETTINGS_GPUI_OFFLINE_THEME=<document.json>` | with `OFFLINE`: the demonstration takes this Theme document (`{ "id", "name", "values" }`) as its active Theme, and every scenario draws Settings with its palette, for instance `crates/loof-core/tests/fixtures/bundled-themes/daylight.json` |
| `LOOF_SETTINGS_GPUI_SHELL_DEMO=edited\|changes\|close\|carve-options-…` | with `OFFLINE`: puts the shell in a demonstration state |
| `LOOF_SETTINGS_GPUI_SHELL_SELFTEST=<report.json>` | end-to-end trial against a real core |
| `LOOF_SETTINGS_GPUI_SNAPSHOT_SELFTEST=<report.json>` | trial of the undoable adoption of a state of the core ("Keep my changes") against a real core |
| `LOOF_SETTINGS_GPUI_CONTROLS_SELFTEST=<report.json>` | trial of the controls and the mouse, without a core: durations and pause of the toasts, Back and Forward buttons of the mouse, and **width of the controls independent of the edited or inherited state** (layout probe `loof_gpui_kit::probe`) |

### Gates page

The Gates page proves three things the rest relies on: a text field with IME, the keyboard (Tab,
Shift+Tab, Enter, Space, Escape, arrows) and a virtualized list of 400 real parameters of the registry,
with a scrolling bench and frame times. The application starts alone, without a core, in a profile of its
own:

```powershell
$env:LOOF_PROFILE='gates'; $env:LOOF_SETTINGS_GPUI_PAGE='gates'
.\target\debug\gloof-settings.exe
```

| Variable | Effect |
| --- | --- |
| `LOOF_SETTINGS_GPUI_SELFTEST=<report.json>` | replays keystrokes, real Win32 messages and IME calls in the real window, writes the report, quits (code 1 if a check fails) |
| `LOOF_SETTINGS_GPUI_DEMO=ime\|keys\|list\|empty\|bench` | freezes the page in a demonstration state (captures, measures) |
| `LOOF_SETTINGS_GPUI_DUMP=<state.json>` | writes the state of field A every 400 ms (trials driven from outside) |
| `LOOF_GATES_REPORT=<bench.json>` | writes the result of the scrolling bench |

### Keyboard recipe

`LOOF_SETTINGS_GPUI_KEYBOARD_SELFTEST=<report.json>` (with `LOOF_SETTINGS_GPUI_OFFLINE=1`) goes through
Settings **with the keyboard alone**, in the real window (`crates/loof-settings/src/keyboard/`): every
section is reached with Tab and Enter or Space from the sidebar; the focus goes round the window without a
trap; each page is swept one Tab stop at a time, each stop is activated by Enter, Space, the arrows or a
letter, and what it changes (route, drafts, panels, menus, toasts) is recorded; expectations per page
check that its main controls are reached and answer; Escape closes every menu, list, colour picker, sheet,
catalogue and armed deletion. The keys go through `Window::dispatch_keystroke` in the process: no mouse, no
system keystroke. The file pickers and the clipboard are inert meanwhile (`inert.rs`).

| Variable | Effect |
| --- | --- |
| `LOOF_SETTINGS_GPUI_KEYBOARD_SELFTEST=<report.json>` | runs the recipe, writes the report, quits (code 1 if a step fails) |
| `LOOF_SETTINGS_GPUI_KEYBOARD_ONLY=chrome,pages,menus` | replays only these parts |
| `LOOF_SETTINGS_GPUI_KEYBOARD_PAGE=theme` | sweeps only this page |
| `LOOF_SETTINGS_GPUI_KEYBOARD_SNAPSHOTS=<folder>` | captures the rendering of each page swept (the application's swap chain, never the screen) |
| `LOOF_SETTINGS_GPUI_KEYBOARD_SNAPSHOT_STOPS=3,8` | captures these Tab stops too (visible focus ring) |

It opens a window for a few minutes, so it is ignored by the usual `cargo test`, as `capture_leak` of
the kit is:

```powershell
cargo test -p loof-settings --test keyboard_recipe -- --ignored
```

## Scratchpad

The Scratchpad (`src/scratchpad.rs`) is the floating notepad Settings opens from the Popups page of Look: the notes
area is the kit's `TextArea` (`loof-gpui-kit/src/text_area.rs`), the notes are `scratchpad.txt` in the roaming
root of the profile (`src/scratchpad/notes.rs`, the host alone reads and writes it), and a `scratchpad` event
`{ action: "append", text }` from the core (`settings.scratchpad.append`, sent by "Copy the key") adds a line
while the window is open.

Its in-process test opens the real window hidden, left of the whole virtual desktop, drives it with
`Window::dispatch_keystroke` (typing, Up and Down, undo and redo, Tab, Clear, an appended key, the file on
disk, closing and reopening) and reads its own swap chain: nothing on the desktop, nothing on the clipboard.
Ignored by default, from this folder:

```text
cargo test scratchpad_in_a_window -- --ignored --nocapture
```

`LOOF_SCRATCHPAD_SHOTS=<folder>` leaves the captures there (empty, text, focus on Clear, smallest window).
