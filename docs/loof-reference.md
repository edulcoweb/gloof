# gloof configuration reference

Generated from the canonical registry (`crates/loof-registry/registry/*.toml`) — do not edit by hand. Regenerate with `cargo run -p loof-registry --example loof_reference`. Every setting below is written to `gloof.toml`; `key` is its real field or option name there.

Every Module also takes `enabled` (boolean, default `true`), not repeated below: `enabled = false` puts it in standby, declared at its rank but not shown.

## Editor autocompletion

[`schemas/gloof.schema.json`](../schemas/gloof.schema.json) is a JSON Schema (draft-07) of `gloof.toml`, generated from the same registry: key names, types, enums (with their descriptions), bounds, defaults and descriptions. TOML editors built on [Taplo](https://taplo.tamasfe.dev/) (the Even Better TOML extension of VS Code, and the language servers of Helix, Neovim and Zed) use it for completion, hover documentation and validation.

Point the editor at the schema in one of two ways:

- A directive on the first line of `gloof.toml`: `#:schema <path or URL of gloof.schema.json>` (for instance `#:schema file:///C:/path/to/loof/schemas/gloof.schema.json`).
- A `.taplo.toml` next to the file (or in a parent folder), which leaves `gloof.toml` itself untouched:

```toml
[[rule]]
include = ["**/gloof.toml"]
schema.path = "file:///C:/path/to/loof/schemas/gloof.schema.json"
```

Like gloof itself, the schema tolerates unknown keys: a key gloof does not know is set aside, not flagged as an error. Regenerate the schema after any `registry/config.toml` change with `cargo run -p loof-registry --features json --example gloof_schema`; the crate's `gloof_schema_is_up_to_date` test fails the build when the committed file drifts.

## Bar — `bar`

### Name — `name`

The Bar's name, unique among your Bars and Docks: up to 64 lowercase letters, digits, hyphens and underscores, starting with a letter or a digit. Capitals are turned into lowercase.

- Type: `string`
- Default: `(required, unique)`
- Applied live

### On the desktop — `enabled`

Whether the Bar is on the desktop. Turned off, it keeps its settings, modules and pinned apps but takes no room on screen. At least one Bar or Dock always stays on.

- Type: `bool`
- Default: `true`
- Applied live

### Anchor edge — `edge`

The screen edge the Bar sits on.

- Type: `enum`
- Default: `top`
- Values: top, bottom
- Applied live

### Bar thickness — `thickness`

How thick the Bar is, from its screen edge. Thinner than the reserved space leaves a gap between the Bar and maximized windows; thicker lets the Bar cover their edge.

- Type: `number`
- Default: `44`
- Bounds: 1px to 4096px
- Applied live

### Reserved space — `reserved`

How much of the screen edge maximized windows leave free for the Bar. 0 reserves nothing: the Bar floats over windows. An auto-hiding Bar reserves nothing.

- Type: `number`
- Default: `44`
- Bounds: 0px to 4096px
- Applied live

### Auto-hide — `auto_hide`

Hides the Bar until the pointer rests on its screen edge, and hides it again once the pointer has left it for a moment. It comes out above the windows and reserves nothing.

- Type: `bool`
- Default: `false`
- Applied live

### Auto-hide delay — `auto_hide_delay`

How long the Bar waits, once the pointer leaves it, before it hides.

- Type: `integer`
- Default: `800`
- Bounds: 0ms to 60000ms
- Applied live

### Wake-zone thickness — `auto_hide_wake`

How thick the strip along the screen edge is where resting the pointer brings the Bar back. It runs along the whole edge of the screen.

- Type: `integer`
- Default: `4`
- Bounds: 1px to 1024px
- Applied live

### Wake dwell time — `auto_hide_wake_delay`

How long the pointer must rest on the screen edge before the Bar comes back, so that passing over to another screen does not wake it.

- Type: `integer`
- Default: `50`
- Bounds: 0ms to 60000ms
- Applied live

### Monitor — `monitor`

The screen the Bar is on: the main screen, or a given screen. If that screen is unplugged, the Bar comes back when it is plugged in again; if no Bar is left on screen, the first Bar moves to the main screen so that Settings stays within reach.

- Type: `string`
- Default: `primary`
- Applied live

### Start zone — `start`

The modules at the left end of the Bar, in order.

- Type: `module list`
- Default: `[]`
- Applied live

### Centre zone — `center`

The modules in the middle of the Bar, in order.

- Type: `module list`
- Default: `[]`
- Applied live

### End zone — `end`

The modules at the right end of the Bar, in order.

- Type: `module list`
- Default: `[]`
- Applied live


## Defaults — `bar.defaults`

### Default anchor edge — `edge`

The screen edge every Bar sits on, unless a Bar sets its own.

- Type: `enum`
- Default: `top`
- Values: top, bottom
- Applied live

### Default bar thickness — `thickness`

How thick every Bar is, from its screen edge, unless a Bar sets its own.

- Type: `number`
- Default: `44`
- Bounds: 1px to 4096px
- Applied live

### Default reserved space — `reserved`

How much of the screen edge maximized windows leave free for every Bar, unless a Bar sets its own. 0 lets Bars float over windows. An auto-hiding Bar reserves nothing.

- Type: `number`
- Default: `44`
- Bounds: 0px to 4096px
- Applied live

### Default auto-hide — `auto_hide`

Hides every Bar until the pointer rests on its screen edge, unless a Bar sets its own. An auto-hiding Bar comes out above the windows and reserves nothing.

- Type: `bool`
- Default: `false`
- Applied live

### Default auto-hide delay — `auto_hide_delay`

How long every auto-hiding Bar waits, once the pointer leaves it, before it hides, unless a Bar sets its own.

- Type: `integer`
- Default: `800`
- Bounds: 0ms to 60000ms
- Applied live

### Default wake-zone thickness — `auto_hide_wake`

How thick the strip along the screen edge is where resting the pointer brings an auto-hiding Bar back, unless a Bar sets its own. It runs along the whole edge of the screen.

- Type: `integer`
- Default: `4`
- Bounds: 1px to 1024px
- Applied live

### Default wake dwell time — `auto_hide_wake_delay`

How long the pointer must rest on the screen edge before an auto-hiding Bar comes back, unless a Bar sets its own, so that passing over to another screen does not wake it.

- Type: `integer`
- Default: `50`
- Bounds: 0ms to 60000ms
- Applied live


## Behavior — `behavior`

### Config document version — `version`

Version of the settings file format, kept up to date by gloof. An older file is updated automatically, with a backup. Do not change it by hand.

- Type: `integer`
- Default: `8`
- Applied live

### Hide the native taskbar — `hide_taskbar`

Hides the Windows taskbar once your Bars and Docks are on screen. gloof shows it again when it stops; restarting Windows Explorer also brings it back.

- Type: `bool`
- Default: `false`
- Applied live

### While an app is fullscreen — `fullscreen_saving`

What the Bars and Docks still in view do while an app runs fullscreen: those on other screens, and a Dock that stays over the app. Those on the fullscreen screen always pause. Modules keep updating in every mode.

- Type: `enum`
- Default: `economy`
- Values: normal, economy, standby
- Applied live

### Customize with right-click plus — `customize_modifier`

The key to hold while you right-click a Bar or a Dock to open its customization menu, on a module (customize it, remove it, add another) or on the free background. A right-click alone only does what the module does.

- Type: `enum`
- Default: `shift`
- Values: shift, ctrl
- Applied live


## Dock — `dock`

### Name — `name`

The Dock's name, unique among your Bars and Docks: up to 64 lowercase letters, digits, hyphens and underscores, starting with a letter or a digit. Capitals are turned into lowercase.

- Type: `string`
- Default: `(required, unique)`
- Applied live

### On the desktop — `enabled`

Whether the Dock is on the desktop. Turned off, it keeps its settings, modules and pinned apps but takes no room on screen. At least one Bar or Dock always stays on.

- Type: `bool`
- Default: `true`
- Applied live

### Anchor edge — `edge`

The screen edge the Dock sits on.

- Type: `enum`
- Default: `bottom`
- Values: top, bottom, left, right
- Applied live

### Minimum thickness — `thickness`

The smallest thickness of the Dock, from its screen edge. The Dock grows when its magnified or dragged icons need more room. It does not change the space kept free for the Dock.

- Type: `number`
- Default: `110`
- Bounds: 1px to 4096px
- Applied live

### Reserved space — `reserved`

How much of the screen edge maximized windows leave free for the Dock. It does not change the Dock's thickness.

- Type: `number`
- Default: `64`
- Bounds: 1px to 4096px
- Applied live

### Reserve screen space — `reserves_space`

Keeps maximized windows out of the Dock's strip of screen. Off, maximized windows use the whole screen. An auto-hiding Dock reserves nothing. A Bar has no such switch: it keeps its space unless its reserved space is 0 or it auto-hides.

- Type: `bool`
- Default: `false`
- Applied live

### Stay above windows — `on_top`

Keeps the Dock above the windows. Off, any window can cover the Dock, and it shows again with the desktop.

- Type: `bool`
- Default: `true`
- Applied live

### Monitor — `monitor`

The screen the Dock is on: the main screen, or a given screen. If that screen is unplugged, the Dock comes back when it is plugged in again; if no Bar is left on screen, the first Bar moves to the main screen so that Settings stays within reach.

- Type: `string`
- Default: `primary`
- Applied live

### Auto-hide — `auto_hide`

Hides the Dock until the pointer rests on its screen edge, and hides it again once the pointer has left it for a moment. It comes out above the windows and reserves nothing.

- Type: `bool`
- Default: `false`
- Applied live

### Auto-hide delay — `auto_hide_delay`

How long the Dock waits, once the pointer leaves it, before it hides.

- Type: `integer`
- Default: `800`
- Bounds: 0ms to 60000ms
- Applied live

### Wake-zone thickness — `auto_hide_wake`

How thick the strip along the screen edge is where resting the pointer brings the Dock back. It runs along the whole edge of the screen.

- Type: `integer`
- Default: `4`
- Bounds: 1px to 1024px
- Applied live

### Wake dwell time — `auto_hide_wake_delay`

How long the pointer must rest on the screen edge before the Dock comes back, so that passing over to another screen does not wake it.

- Type: `integer`
- Default: `50`
- Bounds: 0ms to 60000ms
- Applied live

### Collapsed hint — `collapsed_hint`

What stays at the screen edge while the Dock is hidden. The handle lets clicks through, takes the accent color, brightens as the pointer comes near and disappears under a fullscreen app.

- Type: `enum`
- Default: `handle`
- Values: handle, none
- Applied live

### Handle width — `collapsed_hint_width`

How long the handle of the hidden Dock is along the screen edge: as long as the Dock, or a fixed length.

- Type: `enum`
- Default: `dock`
- Values: dock, fixed
- Applied live

### Fixed handle width — `collapsed_hint_fixed_width`

Length of the handle, centred on the Dock. On a side edge it is a height.

- Type: `integer`
- Default: `36`
- Bounds: 8px to 4096px
- Applied live

### Start zone — `start`

The modules at the start of the Dock: on the left, or at the top of a Dock on a side edge.

- Type: `module list`
- Default: `[]`
- Applied live

### Centre zone — `center`

The modules in the middle of the Dock, in order: those listed before the apps come before them, the others after.

- Type: `module list`
- Default: `[]`
- Applied live

### End zone — `end`

The modules at the end of the Dock: on the right, or at the bottom of a Dock on a side edge.

- Type: `module list`
- Default: `[]`
- Applied live

### Pinned apps (migration only) — `pinned`

Only read to bring pinned apps over from an older file: gloof moves them to the Dock's own list, then removes them from here. Pin and unpin apps from the Dock itself.

- Type: `pinned list`
- Default: `[]`
- Applied live


## Defaults — `dock.defaults`

### Default anchor edge — `edge`

The screen edge every Dock sits on, unless a Dock sets its own.

- Type: `enum`
- Default: `bottom`
- Values: top, bottom, left, right
- Applied live

### Default minimum thickness — `thickness`

The smallest thickness of every Dock, from its screen edge, unless a Dock sets its own. A Dock grows when its magnified or dragged icons need more room.

- Type: `number`
- Default: `110`
- Bounds: 1px to 4096px
- Applied live

### Default reserved space — `reserved`

How much of the screen edge maximized windows leave free for every Dock that reserves screen space, unless a Dock sets its own.

- Type: `number`
- Default: `64`
- Bounds: 1px to 4096px
- Applied live

### Default reserve screen space — `reserves_space`

Keeps maximized windows out of every Dock's strip of screen, unless a Dock sets its own. Off, maximized windows use the whole screen. An auto-hiding Dock reserves nothing.

- Type: `bool`
- Default: `false`
- Applied live

### Default stay above windows — `on_top`

Keeps every Dock above the windows, unless a Dock sets its own. Off, windows can cover the Docks, which show again with the desktop.

- Type: `bool`
- Default: `true`
- Applied live

### Default auto-hide — `auto_hide`

Hides every Dock until the pointer rests on its screen edge, unless a Dock sets its own. An auto-hiding Dock comes out above the windows and reserves nothing.

- Type: `bool`
- Default: `false`
- Applied live

### Default auto-hide delay — `auto_hide_delay`

How long every auto-hiding Dock waits, once the pointer leaves it, before it hides, unless a Dock sets its own.

- Type: `integer`
- Default: `800`
- Bounds: 0ms to 60000ms
- Applied live

### Default wake-zone thickness — `auto_hide_wake`

How thick the strip along the screen edge is where resting the pointer brings an auto-hiding Dock back, unless a Dock sets its own.

- Type: `integer`
- Default: `4`
- Bounds: 1px to 1024px
- Applied live

### Default wake dwell time — `auto_hide_wake_delay`

How long the pointer must rest on the screen edge before an auto-hiding Dock comes back, unless a Dock sets its own.

- Type: `integer`
- Default: `50`
- Bounds: 0ms to 60000ms
- Applied live

### Default collapsed hint — `collapsed_hint`

What stays at the screen edge while an auto-hiding Dock is hidden, unless a Dock sets its own.

- Type: `enum`
- Default: `handle`
- Values: handle, none
- Applied live

### Default handle width — `collapsed_hint_width`

How long the handle of a hidden Dock is along the screen edge, unless a Dock sets its own.

- Type: `enum`
- Default: `dock`
- Values: dock, fixed
- Applied live

### Default fixed handle width — `collapsed_hint_fixed_width`

Length of a fixed-length handle, unless a Dock sets its own. On a side edge it is a height.

- Type: `integer`
- Default: `36`
- Bounds: 8px to 4096px
- Applied live


## Launcher — `launcher`

### Enable the Launcher — `enabled`

Turns on the Launcher: a search box, opened with a keyboard shortcut, that starts an app or a gloof command. It does not replace the Start menu or Windows search, and never takes over the Windows key.

- Type: `bool`
- Default: `false`
- Applied live

### Shortcut — `shortcut`

The keys that open and close the Launcher: Ctrl, Alt or Shift (Win may be added) plus one key, such as Ctrl+Alt+Space. If another program already uses them, gloof tells you.

- Type: `string`
- Default: ``
- Applied live

### Presentation — `presentation`

How the Launcher appears: as a card on the desktop, or over the whole screen. Each takes its look from the matching popup of the Theme.

- Type: `enum`
- Default: `flyout`
- Values: flyout, fullscreen
- Applied live

### Width — `width`

Width of the Launcher card. Its position and number of rows do not change.

- Type: `integer`
- Default: `560`
- Bounds: 400px to 960px
- Applied live

### While an app is fullscreen — `fullscreen`

What the shortcut does while an app runs fullscreen.

- Type: `enum`
- Default: `ignore`
- Values: ignore, open
- Applied live


## Active window — `modules.active-window`

### Window icon — `show_icon`

Shows the icon of the app you are using before its window title.

- Type: `bool`
- Default: `true`
- Applied live

### Maximum title length — `max_length`

How many characters of the window title are kept before the ellipsis.

- Type: `integer`
- Default: `80`
- Bounds: 8characters to 256characters
- Applied live

### Ellipsis — `ellipsis`

What is added at the end of a title that was cut, up to 8 characters.

- Type: `string`
- Default: `…`
- Applied live

### This screen only — `monitor_exclusive`

Shows a title only while the window you are using is on this Bar's screen. Off, the title follows the window you are using on every screen.

- Type: `bool`
- Default: `true`
- Applied live

### Window controls — `controls`

Window buttons shown after the title, in order. Maximize turns into Restore while the window is maximized.

- Type: `string list`
- Default: `[]`
- Values: minimize, maximize, close
- Applied live


## Applications — `modules.applications`

### Listed applications — `show`

Which apps the list shows: pinned and running apps, pinned apps only (a launcher), or running apps only. On a Bar, pinned apps come first, in the order they were pinned.

- Type: `enum`
- Default: `all`
- Values: all, pinned, running
- Settings section: Listing
- Applied live

### Pinned apps — `group_pinned`

Where pinned apps sit among running apps: together at the start, together at the end, or in the order you dragged them into.

- Type: `enum`
- Default: `start`
- Values: start, end, ungrouped
- Applies to: dock
- Settings section: Listing
- Applied live

### Separator — `separator`

Draws a separator between the pinned apps and the running apps that are not pinned, when there are both.

- Type: `bool`
- Default: `true`
- Applies to: dock
- Settings section: Listing
- Applied live

### Window scope — `windows`

Whose windows the list shows: those on every screen, or only those on the screen of this Bar or Dock. Unless you choose, a Dock shows every screen and a Bar only its own.

- Type: `enum`
- Default: `all`
- Values: all, this_monitor
- Settings section: Listing
- Applied live

### Visible applications — `max_visible`

How many apps the Bar shows before the others go into an overflow popup. 0 shows as many as fit: pinned apps stay, and the apps you used least recently go first.

- Type: `integer`
- Default: `0`
- Bounds: 0apps to 64apps
- Applies to: bar
- Settings section: Listing
- Applied live

### Window list on hover — `preview`

Shows the windows of a running app when the pointer rests on its icon, as a list of titles or as thumbnails.

- Type: `bool`
- Default: `true`
- Settings section: Window list
- Applied live

### Layout — `preview_layout`

How the windows of an app are shown when the pointer rests on its icon: a list, or thumbnails in a row, a column or a grid.

- Type: `enum`
- Default: `list`
- Values: list, row, column, grid
- Settings section: Window list
- Applied live

### Thumbnails — `preview_thumbnails`

Adds a small live thumbnail at the start of each line of the List layout. Row, Column and Grid always show thumbnails.

- Type: `bool`
- Default: `false`
- Settings section: Window list
- Applied live

### Counter — `show_window_counter`

Shows how many windows an app has open, on its icon. Off, no app shows a number or dots.

- Type: `bool`
- Default: `true`
- Applies to: dock
- Settings section: Indicators
- Applied live

### Window counter — `window_counter`

How the number of windows of an app is shown: a number, or one dot per window. It appears from two windows, or from one with Counter from one window.

- Type: `enum`
- Default: `dots`
- Values: number, dots
- Applies to: dock
- Settings section: Indicators
- Applied live

### Counter from one window — `window_counter_from_one`

Shows the window counter as soon as an app has one window, instead of from two.

- Type: `bool`
- Default: `true`
- Applies to: dock
- Settings section: Indicators
- Applied live

### Open window — `show_open_indicator`

Shows a small mark on the icon of every app that has a window open.

- Type: `bool`
- Default: `false`
- Applies to: dock
- Settings section: Indicators
- Applied live

### Hide when focused — `hide_open_indicator_when_focused`

Hides that mark on the app you are using, so it does not overlap the focus indicator.

- Type: `bool`
- Default: `true`
- Settings section: Indicators
- Applied live

### Drag out to unpin — `unpin_distance`

How far you drag an icon away from the Dock to unpin it when you let go. A running app stays among the open windows; a group dragged out is taken apart and its apps stay pinned. 0 turns the gesture off.

- Type: `integer`
- Default: `64`
- Bounds: 0px to 400px
- Applies to: dock
- Settings section: Unpinning
- Applied live

### Unpin delay — `unpin_delay`

How long an icon dragged off the Dock waits before letting go unpins it, so that a quick swing past the edge unpins nothing. 0 makes it immediate.

- Type: `integer`
- Default: `60`
- Bounds: 0ms to 1000ms
- Applies to: dock
- Settings section: Unpinning
- Applied live


## Bluetooth — `modules.bluetooth`

### Click — `click`

What a click on the Bluetooth module opens: its details, or the Windows Bluetooth & devices settings. With the settings, a right click opens the details.

- Type: `enum`
- Default: `flyout`
- Values: flyout, tool
- Applied live

### Show — `show`

When the module is visible. A computer without Bluetooth never shows it.

- Type: `enum`
- Default: `always`
- Values: always, connected
- Applied live

### Battery — `battery`

Shows the lowest battery among the connected devices that report one. It turns to the warning color at 20% or less.

- Type: `bool`
- Default: `true`
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Gloofy — `modules.brand`

### Left click — `left_click`

What a left click on Gloofy, the gloof mascot, opens. The Launcher must be turned on to open it.

- Type: `enum`
- Default: `settings`
- Values: none, settings, carve, start_menu, launcher
- Applied live

### Right click — `right_click`

What a right click on Gloofy, the gloof mascot, opens. Holding the customize key while you right-click still opens the customization menu.

- Type: `enum`
- Default: `none`
- Values: none, settings, carve, start_menu, launcher
- Applied live

### Label — `text`

A short text shown next to Gloofy, the gloof mascot, on a Bar. Empty by default.

- Type: `string`
- Default: `(none)`
- Applies to: bar
- Applied live

### Motion — `motion`

How Gloofy, the gloof mascot, moves. Playful adds short expressions now and then, only while its Bar or Dock is on screen.

- Type: `enum`
- Default: `playful`
- Values: still, reactive, playful
- Settings section: Animation
- Applied live

### Expression frequency — `frequency`

About how often Gloofy plays an expression. The exact moment stays random.

- Type: `enum`
- Default: `lively`
- Values: calm, normal, lively
- Settings section: Animation
- Applied live

### Expressions — `expressions`

The expressions Gloofy may play in Playful mode, at random and never the same twice in a row. An empty list keeps Gloofy reactive only; the wink at the pointer stays.

- Type: `string list`
- Default: `["wink", "double_blink", "look_left", "look_right", "surprised", "squint", "bounce", "sleepy"]`
- Values: wink, double_blink, look_left, look_right, surprised, squint, bounce, sleepy
- Settings section: Animation
- Applied live

### Force animations — `force_animations`

Plays Gloofy's animations even when Windows asks apps to reduce motion. Other gloof animations still follow Windows.

- Type: `bool`
- Default: `false`
- Settings section: Animation
- Applied live


## Brightness — `modules.brightness`

### Wheel — `wheel`

What the mouse wheel does over the Brightness module. It changes the screen the Bar is on.

- Type: `enum`
- Default: `level`
- Values: level, none
- Applied live

### Step — `step`

How much, in percent, one notch of the wheel or one arrow key in the details changes the brightness.

- Type: `integer`
- Default: `5`
- Bounds: 1% to 20%
- Applied live

### Value display — `value_display`

How the brightness of the screen the Bar is on is shown after the sun. The module hides when that screen's brightness cannot be changed from here.

- Type: `enum`
- Default: `percentage`
- Values: percentage, vertical_gauge, radial_gauge, none
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## CPU — `modules.cpu`

### Click — `click`

What a click on the CPU module opens: its details, or a Windows tool.

- Type: `enum`
- Default: `flyout`
- Values: flyout, tool
- Applied live

### Windows tool — `manager`

The Windows tool a click opens, directly or from the bottom of the details.

- Type: `enum`
- Default: `task_manager`
- Values: task_manager, resource_monitor
- Applied live

### Leading — `leading`

What the module shows before the processor usage. A click works the same either way.

- Type: `enum`
- Default: `icon`
- Values: label, icon
- Applied live

### Value display — `value_display`

How the processor usage is shown.

- Type: `enum`
- Default: `radial_gauge`
- Values: percentage, radial_gauge, vertical_gauge, graph
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Date & time — `modules.datetime`

### Blocks — `blocks`

The pieces the date and time are made of, in order, such as the weekday, the day, the month, the hours and the minutes. From 1 to 32 pieces; a piece can repeat. With seconds, the clock refreshes every second.

- Type: `string list`
- Default: `["day_2", "separator_slash", "month_2", "separator_slash", "year_4", "space", "space", "hour_24", "separator_colon", "minute_2"]`
- Values: weekday_short, weekday_long, day_2, month_2, month_short, month_long, year_2, year_4, hour_24, hour_12, minute_2, second_2, period, space, separator_colon, separator_slash, separator_dash, separator_comma, separator_dot
- Applied live

### Click — `click`

What a click on the Date & time module opens: a calendar, the Windows date and time settings, or nothing.

- Type: `enum`
- Default: `flyout`
- Values: flyout, tool, none
- Applied live

### Week numbers — `week_numbers`

Shows the week numbers in a column before the days of the calendar, counted the way Windows counts them.

- Type: `bool`
- Default: `false`
- Applied live

### First day of the week — `first_day`

The day the weeks of the calendar start on: the one set in Windows, or a fixed day.

- Type: `enum`
- Default: `auto`
- Values: auto, monday, sunday, saturday
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live

### Chip while counting — `timer_chip`

What the clock adds while a timer, a Pomodoro or a stopwatch runs.

- Type: `enum`
- Default: `remaining`
- Values: remaining, ring, none
- Settings section: Timer
- Applied live

### Quick durations — `timer_presets`

The durations, in minutes, that start a timer in one click from the Timer tab of the calendar. From 1 to 6, shown in the order given.

- Type: `string list`
- Default: `["1", "5", "10", "15", "25", "45"]`
- Values: 1, 2, 3, 5, 10, 15, 20, 25, 30, 40, 45, 60, 90, 120, 180, 240, 480, 720
- Settings section: Timer
- Applied live

### Sound — `timer_sound`

Plays the Windows reminder sound when a timer, a Pomodoro stretch or an alarm ends. Your Windows notification and focus settings still apply.

- Type: `bool`
- Default: `true`
- Settings section: Timer
- Applied live

### Focus — `pomodoro_focus`

Length of a Pomodoro focus stretch, in minutes.

- Type: `integer`
- Default: `25`
- Bounds: 5min to 90min
- Settings section: Pomodoro
- Applied live

### Break — `pomodoro_break`

Length of the break between two focus stretches, in minutes. The last focus stretch has no break.

- Type: `integer`
- Default: `5`
- Bounds: 1min to 30min
- Settings section: Pomodoro
- Applied live

### Rounds — `pomodoro_rounds`

How many focus stretches a Pomodoro has before it ends.

- Type: `integer`
- Default: `4`
- Bounds: 1 to 12
- Settings section: Pomodoro
- Applied live


## Disk — `modules.disk`

### Click — `click`

What a click on the Disk module opens: its details, or the Windows storage settings.

- Type: `enum`
- Default: `flyout`
- Values: flyout, tool
- Applied live

### Leading — `leading`

What the module shows before the space used on the Windows drive. A click works the same either way.

- Type: `enum`
- Default: `icon`
- Values: label, icon
- Applied live

### Value display — `value_display`

How the space used on the Windows drive is shown.

- Type: `enum`
- Default: `radial_gauge`
- Values: percentage, radial_gauge, vertical_gauge
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## GPU — `modules.gpu`

### Click — `click`

What a click on the GPU module opens: its details, or Task Manager.

- Type: `enum`
- Default: `flyout`
- Values: flyout, tool
- Applied live

### Leading — `leading`

What the module shows before the graphics card's value. A click works the same either way.

- Type: `enum`
- Default: `icon`
- Values: label, icon
- Applied live

### Value display — `value_display`

How the value chosen in Metric is shown.

- Type: `enum`
- Default: `radial_gauge`
- Values: percentage, radial_gauge, vertical_gauge, graph
- Applied live

### Metric — `metric`

What the module measures. The details always show both.

- Type: `enum`
- Default: `load`
- Values: load, vram
- Applied live

### Temperature — `temperature`

Shows the temperature of the graphics card after its value, when its driver reports one. In Fahrenheit when Windows uses US units.

- Type: `bool`
- Default: `false`
- Applied live

### Graphics card — `adapter`

The graphics card the module follows: auto chooses the dedicated card if there is one; otherwise type a card's name as the details list it. A name no card has falls back to auto.

- Type: `string`
- Default: `auto`
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Label — `modules.label`

### Text — `text`

The text the module shows.

- Type: `string`
- Default: `(required)`
- Applied live


## Keyboard language — `modules.language`

### Click — `click`

What a click on the Keyboard language module does: switch to the next keyboard layout, or show the list of layouts. With Next layout, a right click shows the list.

- Type: `enum`
- Default: `next`
- Values: next, flyout
- Applied live

### Display — `display`

How the keyboard layout in use is written: its code or its name. Never a flag, since a flag names a country, not a language.

- Type: `enum`
- Default: `code`
- Values: code, name
- Applied live

### Lock indicators — `indicators`

Which locks the module shows while they are on. Watching them costs a little on every key press, so it happens only when a lock is listed here and the module is on a Bar.

- Type: `string list`
- Default: `[]`
- Values: caps, num
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Media — `modules.media`

### Click — `click`

What a click on the Media module does: play or pause, or show its details. With Play or pause, a right click shows the details.

- Type: `enum`
- Default: `play_pause`
- Values: play_pause, flyout
- Applied live

### Wheel — `wheel`

What the mouse wheel does over the Media module: skip tracks, or nothing.

- Type: `enum`
- Default: `tracks`
- Values: tracks, none
- Applied live

### Leading — `leading`

What the Media module shows before its text. A click works the same either way.

- Type: `enum`
- Default: `cover`
- Values: cover, app_icon, none
- Applied live

### Label — `label`

The text of the Media module.

- Type: `enum`
- Default: `title_artist`
- Values: title_artist, title, none
- Applies to: bar
- Applied live

### Long text — `overflow`

What happens to a title too long to fit: it is cut, or it scrolls once while the pointer is over it (not when Windows reduces motion).

- Type: `enum`
- Default: `truncate`
- Values: truncate, scroll
- Applies to: bar
- Applied live

### Controls — `controls`

Whether the module shows the previous, play or pause, and next buttons.

- Type: `enum`
- Default: `none`
- Values: none, always
- Applies to: bar
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Microphone — `modules.mic`

### Click — `click`

What a click on the Microphone module does: mute or unmute the microphone, or show its details. With Mute, a right click shows the details.

- Type: `enum`
- Default: `mute`
- Values: mute, flyout
- Applied live

### Wheel — `wheel`

What the mouse wheel does over the Microphone module: change the microphone level by 2 percent per notch, or nothing.

- Type: `enum`
- Default: `level`
- Values: level, none
- Applied live

### Value display — `value_display`

How the microphone level is shown next to the microphone icon. Turn the mouse wheel over the module to change it.

- Type: `enum`
- Default: `none`
- Values: none, percentage, vertical_gauge, radial_gauge
- Applied live

### Show — `show`

When the Microphone module is visible: whenever there is a microphone, or only while it is muted. Without a microphone it stays hidden.

- Type: `enum`
- Default: `always`
- Values: always, muted
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Network — `modules.net`

### Click — `click`

What a click on the Network module opens: its details, or the Windows quick settings.

- Type: `enum`
- Default: `flyout`
- Values: flyout, tool
- Applied live

### Leading — `leading`

What the module shows before the network value. The icon follows the connection like the Windows network icon, with a dot when there is no internet. A click works the same either way.

- Type: `enum`
- Default: `icon`
- Values: label, icon
- Applied live

### Value display — `value_display`

How the network traffic is shown: the speed of the busier direction, download or upload, or how much of the connection's speed it uses.

- Type: `enum`
- Default: `rate`
- Values: rate, percentage, radial_gauge, vertical_gauge, graph
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Notifications — `modules.notifications`

### Surface — `popup_surface`

The kind of popup the notifications open in. Its size and look come from the Theme.

- Type: `enum`
- Default: `panel`
- Values: flyout, panel, overlay
- Applied live

### Alignment — `alignment`

How the notifications popup lines up with the bell. It always stays within the screen.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Privacy — `modules.privacy`

### Devices — `devices`

Which devices the Privacy module watches. It shows while an app uses one of them, with one sign per device in use.

- Type: `string list`
- Default: `["microphone", "camera"]`
- Values: microphone, camera
- Applied live

### Label — `label`

The text next to the signs of the Privacy module: nothing, or the name of the app that started using a device last.

- Type: `enum`
- Default: `none`
- Values: none, app
- Applied live

### Click — `click`

What a click on the Privacy module does: show its details, or open the Windows privacy settings of the device in use (the camera's first). With the privacy settings, a right click shows the details.

- Type: `enum`
- Default: `flyout`
- Values: flyout, tool
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Memory — `modules.ram`

### Click — `click`

What a click on the Memory module opens: its details, or a Windows tool.

- Type: `enum`
- Default: `flyout`
- Values: flyout, tool
- Applied live

### Windows tool — `manager`

The Windows tool a click opens, directly or from the bottom of the details.

- Type: `enum`
- Default: `task_manager`
- Values: task_manager, resource_monitor
- Applied live

### Leading — `leading`

What the module shows before the memory usage. A click works the same either way.

- Type: `enum`
- Default: `icon`
- Values: label, icon
- Applied live

### Value display — `value_display`

How the memory usage is shown.

- Type: `enum`
- Default: `radial_gauge`
- Values: percentage, radial_gauge, vertical_gauge, graph
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Spacer — `modules.spacer`

### Width — `width`

Width of the empty space the spacer adds.

- Type: `integer`
- Default: `24`
- Applied live


## Start — `modules.start`

### Click — `click`

What a click on the Start button opens: the Windows Start menu, or the Launcher, which must be turned on.

- Type: `enum`
- Default: `start_menu`
- Values: start_menu, launcher
- Applied live


## System menu — `modules.system-menu`

### Surface — `popup_surface`

The kind of popup the System menu opens in. Its size and look come from the Theme.

- Type: `enum`
- Default: `flyout`
- Values: flyout, panel, overlay
- Settings section: Popup
- Applied live

### Alignment — `alignment`

How the System menu lines up with its button. It always stays within the screen.

- Type: `enum`
- Default: `center`
- Values: start, center, end
- Settings section: Popup
- Applied live

### Overlay monitor — `monitor`

The screen the System menu covers: anchor (the screen of its button), cursor (the screen under the pointer), primary (the main screen), or a screen's identifier. A screen that is missing falls back to the main one.

- Type: `string`
- Default: `anchor`
- Settings section: Popup
- Applied live

### Overlay bounds — `bounds`

How much of the screen the System menu covers: all of it, or what the taskbar, Bars and Docks leave free.

- Type: `enum`
- Default: `monitor`
- Values: monitor, work_area
- Settings section: Popup
- Applied live

### Actions — `actions`

The actions the System menu offers, in order.

- Type: `string list`
- Default: `["lock", "sleep", "sign_out", "restart", "shutdown"]`
- Values: lock, sleep, sign_out, restart, shutdown
- Settings section: Menu items
- Applied live

### Confirm before running — `confirm`

Actions that ask you to confirm before they run. Sign out, Restart and Shut down ask by default; an empty list asks for none.

- Type: `string list`
- Default: `["sign_out", "restart", "shutdown"]`
- Values: lock, sleep, sign_out, restart, shutdown
- Settings section: Menu items
- Applied live

### Show icons — `icons`

Shows an icon next to each action of the System menu.

- Type: `bool`
- Default: `true`
- Settings section: Menu items
- Applied live


## Tray — `modules.tray`

### Collapsed — `collapsed`

Starts with the hidden tray icons folded behind an arrow.

- Type: `bool`
- Default: `true`
- Applied live

### Extended menu — `overflow_mode`

Where the hidden tray icons appear: unfolded inside the Bar or Dock, or in a separate popup.

- Type: `enum`
- Default: `inline`
- Values: inline, flyout
- Applied live

### Flyout layout — `flyout_layout`

How the hidden icons are arranged in their popup. The list shows each icon's tooltip and a pin button.

- Type: `enum`
- Default: `grid`
- Values: grid, list, strip
- Applied live

### Columns — `flyout_columns`

How many icons a row of the grid holds before it wraps.

- Type: `integer`
- Default: `6`
- Bounds: 2 to 8
- Applied live

### Orientation — `strip_orientation`

Direction of the strip of hidden icons, whatever the edge of the Bar or Dock.

- Type: `enum`
- Default: `horizontal`
- Values: horizontal, vertical
- Applied live

### When the list is long — `list_overflow`

What the list of hidden icons does past twelve icons (fewer on a short screen): keep growing, or continue in a second column.

- Type: `enum`
- Default: `grow`
- Values: grow, columns
- Applied live

### Chevron position — `chevron_position`

Which end of the tray the arrow for hidden icons sits at. Hidden icons unfold between the arrow and the visible icons.

- Type: `enum`
- Default: `start`
- Values: start, end
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Volume — `modules.vol`

### Click — `click`

What a click on the Volume module opens: its details, or the Windows quick settings.

- Type: `enum`
- Default: `flyout`
- Values: flyout, tool
- Applied live

### Leading — `leading`

What the module shows before the volume. A click works the same either way.

- Type: `enum`
- Default: `icon`
- Values: label, icon
- Applied live

### Value display — `value_display`

How the volume is shown. Turn the mouse wheel over the module to change it.

- Type: `enum`
- Default: `vertical_gauge`
- Values: percentage, radial_gauge, vertical_gauge
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Weather — `modules.weather`

### Place name — `location_name`

The name shown at the top of the weather details. It is only a name: the forecast follows the latitude and longitude below.

- Type: `string`
- Default: ``
- Applied live

### Latitude — `latitude`

Latitude of the place, in degrees from -90 to 90, such as 45.7640. Nothing is requested until a place is set: gloof never guesses where you are.

- Type: `string`
- Default: ``
- Applied live

### Longitude — `longitude`

Longitude of the place, in degrees from -180 to 180, such as 4.8357.

- Type: `string`
- Default: ``
- Applied live

### Display — `display`

What the module shows of the weather.

- Type: `enum`
- Default: `icon_temperature`
- Values: icon_temperature, temperature, icon
- Applied live

### Units — `units`

The units of the temperature and of the wind.

- Type: `enum`
- Default: `auto`
- Values: auto, metric, imperial
- Applied live

### Update interval — `interval`

The shortest time between two forecast updates, in minutes. Nothing is requested without a place, without a connection, or while no Bar shows the module.

- Type: `integer`
- Default: `30`
- Bounds: 15min to 120min
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live


## Windows Update — `modules.windows-update`

### Show — `show`

When the Windows Update module is visible: only while Windows waits for a restart, or also while updates are ready to install. The second choice asks Windows to count them, at most every six hours.

- Type: `enum`
- Default: `restart`
- Values: restart, pending
- Applied live

### Click — `click`

What a click on the Windows Update module does: open Windows Update, or show its details. With Windows Update, a right click shows the details.

- Type: `enum`
- Default: `tool`
- Values: tool, flyout
- Applied live

### Label — `label`

Shows Restart required, the planned time or the number of updates next to the icon. Off, the icon is shown alone.

- Type: `bool`
- Default: `true`
- Applied live

### Alignment — `alignment`

How the module's popup lines up with the module, along the Bar or Dock. The popup always keeps its distance from the screen edge.

- Type: `enum`
- Default: `end`
- Values: start, center, end
- Applied live

