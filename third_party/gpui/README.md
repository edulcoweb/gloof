# GPUI, as gloof uses it

gloof is rendered by [GPUI](https://github.com/zed-industries/zed) 0.2.2 (Apache-2.0), with the patches
of this folder. The patched sources are generated, never committed:

```powershell
python scripts/gpui-vendor.py
```

The script takes six crates from the Cargo cache or from crates.io (`sources.json`), checks their
SHA-256, applies `patches/` in order, adds `modules/` to the `gpui` crate, then compares every file with
`expected-sources.sha256.json`. A difference refuses the generation. The result goes to
`target/gpui-vendor`, which the `[patch.crates-io]` of `crates/loof-gpui-host` points to.

## Changing GPUI

1. Add or edit a patch in `patches/`, or a module in `modules/`. Paths in a patch start from the folder
   that holds `vendor/`.
2. Run `python scripts/gpui-vendor.py --update-manifest`: it accepts the generated sources as reviewed.
3. Read the change of `expected-sources.sha256.json`: only the files you meant to change may differ.
4. Build and test `crates/loof-gpui-host`, then commit the patch and the manifest together.

Never edit `target/gpui-vendor`: the next generation replaces it.

## Patches

Dependencies: smaller and maintained.

| Patch | Why |
| --- | --- |
| `01-futures-lite` | `gpui_util` on `futures-lite` 2, without the unmaintained `instant` |
| `02-stacksafe` | `stacksafe` 1, without `proc-macro-error2` |
| `03-reqwest` | `reqwest` in place of the `zed-reqwest` fork, without `rustls-pemfile` |
| `04-tar-blocking`, `09-http-status`, `10-remove-downloader` | the GitHub download helper: hardened, then removed, since nothing uses it |
| `05-svg` | `resvg` and `usvg` 0.48, on maintained font crates |
| `06-paste-metal`, `07-paste-pulp`, `08-paste-rav1e` | `pastey` in place of the unmaintained `paste` |
| `24-dependency-trim` | only the image decoders gloof needs, and no HTTP client |

Rendering and windows.

| Patch | Why | Drop it when |
| --- | --- | --- |
| `11-renderer-ownership` | renderer resources stay valid, or empty, after a failed operation | GPUI owns them safely after an error |
| `12-typed-presentation` | the host is told when a swap chain is attached, resized or lost | GPUI has an equivalent interface |
| `13-renderer-fault` | a loss of the GPU can be simulated, once, without touching the driver | GPUI offers the same test hook |
| `14-frame-feedback` | what DXGI says about each presented frame can be read, for diagnostics | GPUI exposes frame statistics |
| `15-composition-provider` | the host can present the frame itself | GPUI has an equivalent interface |
| `16-input-retention`, `17-focus-retention` | the input areas of a presented scene can be kept, without keeping the focus alive | GPUI keeps them itself |
| `18-device-loss-redraw` | no scene that refers to a lost atlas is drawn (port of an upstream fix) | the GPUI version includes `a8e0de37ac99` |
| `19-event-loop-hold` | the event loop stays alive while the host stops | GPUI lets the host decide |
| `20-group-transform` | a group of elements is drawn under one transform (the wave of the Dock) | GPUI has group transforms |
| `21-frame-demand` | only the windows that asked for a frame are redrawn, and the vsync thread sleeps otherwise | GPUI redraws only invalid windows |
| `22-reentrant-window-messages` | a window message that arrives during an update is applied after it, not lost | GPUI defers these messages |
| `23-sprite-tile-clamp` | no fringe around an enlarged icon: the sample stays in its atlas tile | GPUI clamps it, or spaces its tiles |
| `25-text-runs-truncation` | no crash when a truncated text is measured again at a larger width | GPUI no longer modifies the captured runs |
| `26-host-texture` | a texture of the host (a window preview) is painted like an image | GPUI paints external surfaces on Windows |
| `27-window-procedure-panic-guard` | a panic ends the process with the exit code of a panic, which the supervisor counts as a crash | GPUI guards its window procedures |
| `28-fair-frame-delivery` | every window that asked for a frame gets one, even when the UI thread is saturated | GPUI serves its windows fairly |
| `29-outer-shadow` | a shadow is drawn outside its element only, so a translucent background is not darkened by it | GPUI cuts the shadow out of the element |

The license of each crate stays in its generated folder, and is listed in `THIRD-PARTY-NOTICES.md`.
