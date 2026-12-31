# gloof

A Dock and a Status bar for Windows, drawn in place of the taskbar. Written in Rust, rendered on the
GPU, and changed by clicking on it.

[gloof.app](https://gloof.app) · [Download](https://gloof.app/download/) ·
[Changelog](https://gloof.app/changelog/) · [Issues](https://github.com/edulcoweb/gloof/issues)

> [!NOTE]
> gloof is in beta. Behaviors and file formats may still change from one version to the next.

## What it does

- **Dock**: pin apps, files and folders, group them, put the Dock on any edge of any screen.
- **Status bar**: clock, calendar, notification area, media, CPU, memory, network, weather and more.
- **Launcher**: a shortcut, a few letters, Enter.
- **Carve**: the editor opens beside your real desktop. Pick a part, change it, compare, save.
- **Themes, layers and Effects**: a Theme at the bottom, layers that hold only what they change.

gloof runs next to Explorer. It injects nothing into other applications and sends no telemetry. The
Windows taskbar is hidden while gloof runs, and comes back when you quit or uninstall it.

gloof is designed and directed by one person, and built with AI assistance. It is tested on real
hardware and by over 6,000 automated tests.

If you like gloof, a star on this repository helps other people find it.

## Install

Download the setup from [gloof.app](https://gloof.app/download/). Updates come from the same site,
and are refused if they are not signed like the version you run.

gloof is built on Windows 11, and also runs on Windows 10.

## Build

You need Windows, the MSVC build tools with the Windows SDK, Rust through
[rustup](https://rustup.rs) (the toolchain is pinned), Python 3.12 or later, and Git.

```powershell
.\dev-run.ps1
```

The script builds the core and its helpers, generates the patched GPUI, builds the shell and Settings,
then starts gloof from `target\debug`.

| Folder | Content |
| --- | --- |
| `crates/loof-core` | the core: windows, configuration, Themes, updates |
| `crates/loof-gpui-host` | the shell: Dock, Status bar, popups |
| `crates/loof-settings` | Settings and Carve |
| `crates/loof-shell-native` | Windows materials, capture and glass |
| `third_party/gpui` | the patches gloof applies to GPUI |

`loof` is the code name of gloof: it stays in the names of crates and internal protocols.

## Contributing

Bug reports and ideas are welcome as issues. Pull requests are not accepted: see
[CONTRIBUTING.md](CONTRIBUTING.md).

## License

[AGPL-3.0](LICENSE), version 3 only, with the terms of [NOTICE](NOTICE). The name and the logo are not
covered: see [TRADEMARK.md](TRADEMARK.md). Third-party components are listed in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

gloof is an independent project, not affiliated with Microsoft.
