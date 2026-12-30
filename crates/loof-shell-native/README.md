# loof-shell-native

The Windows base of the shell host (`loof-gpui-host`): screen capture, exclusion from capture, region
geometry, the Custom Glass surface and the system materials. The host keeps its window and the
rendering of its content; it hands this crate a region in physical pixels. The logs of this crate
start with `[loof-native]`.

To check a change, run the tests and Clippy of the main workspace, then those of
`crates/loof-gpui-host`, which is a workspace of its own.
