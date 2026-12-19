<p align="center">
	<img src="Mayday/Assets.xcassets/Logo.imageset/logo.png" alt="Mayday logo" width="96" height="96" />
</p>

<h1 align="center">Mayday</h1>

<p align="center">
	The app you hope you never get a notification from.
</p>

<p align="center">
	iOS Alertmanager companion + Rust Moscow gateway with Push-to-Start Live Activities,
	Time-Sensitive critical alerts, and one-tap silences.
</p>

## Architecture

- **`Mayday/` & `MaydayLiveActivity/`** — SwiftUI iOS 17+ app & Dynamic Island / Lock Screen Live Activity extension.
- **`server/` (`mayday-server`)** — Lightweight Rust daemon running on `vpn/moscow` (built on `ecosystem` crates + bundled SQLite):
  - Receives Alertmanager v4 webhooks (`POST /webhook`) and external home-watcher state transitions (`POST /internal/watcher`).
  - Stores incident history in SQLite and dispatches APNs `time-sensitive` pushes + `ActivityKit` Push-to-Start / Update / End events.
  - Proxies Alertmanager v2 live suppression status and silence creation/deletion (`GET/POST/DELETE /api/v1/silences`) back to home `vmauth`.

## Highlights

- **Firing / Suppressed / History** incident lifecycle tailored to Alertmanager
- **Dynamic Island & Lock Screen Live Activities** via iOS 17.2+ Push-to-Start
- **One-tap Silences** (`1h`, `4h`, `24h`, scoped to instance or whole rule on site)
- **External Moscow Watcher awareness** — alerts even if the home uplink or monitoring LXC goes dark
- **Static Bearer token auth** stored in Keychain + built-in end-to-end test alert in Settings

## Build

### iOS

1. Open `Mayday.xcodeproj` in Xcode
2. Select the `Mayday` scheme
3. Build and run on simulator or device

### Rust Gateway (`server/`)

```sh
cd server
cargo test
cargo build --release
```

## Icon Attribution

Icon from [lucide.dev](https://lucide.dev), released under the ISC License.

Copyright (c) 2026 Lucide Contributors
