# System health compact

First installable demonstration Module for gloof. It groups CPU load, used memory and network
throughput, provided by the existing native providers, into one Status bar.

The package exposes three settings: network display, visible network direction and the load
highlight threshold. The aggregation logic lives in `worker.js`; `view.js` is limited to DOM
rendering.

Import `system-health-compact.gloof-module` from **Modules > Import**, save, restart gloof, then add
**System health compact** from the **Modules** section of a Status bar.

The archive contains `module.toml`, `view.js`, `worker.js`, `module.css` and the static illustration
`illustration.svg`, all at its root. The illustration is a monochrome mask: Settings keeps its
geometry and opacities, then colors it automatically with the active Theme.
