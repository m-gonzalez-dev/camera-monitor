# Camera Monitor

A Linux desktop app for monitoring IP cameras on your local network. Discover cameras via ONVIF or SADP, watch up to two RTSP streams at once, take snapshots, and control cameras that support ONVIF pan and tilt. The app is built with Rust, Tauri, and React.

## Architecture

```mermaid
flowchart LR
    UI[React interface] <-->|Tauri commands| App[Tauri desktop app]
    App <--> Core[camera-core Rust library]
    App <--> Keyring[Linux keyring]
    Core <-->|ONVIF, SADP, and RTSP| Camera[IP camera]
```

- **Reusable camera code.** The [`camera-core`](crates/camera-core) crate handles discovery, ONVIF stream URLs and camera controls, and RTSP fallback paths for the EZVIZ H8c. Its optional `gstreamer` feature adds live JPEG frames and snapshots on Linux. Other Rust applications can use the crate without Tauri.
- **Independent previews.** The [desktop backend](src-tauri/src/live.rs) manages each stream separately, and the [React client](src/livePreview.ts) retries interrupted streams. Starting or stopping one view leaves the other running.
- **Local credentials.** The desktop app stores saved camera metadata in its local configuration and keeps remembered passwords in the Linux keyring.

## Tested hardware

Before the latest library changes, testing with an **EZVIZ H8c** covered discovery, live video, reconnection, and pan and tilt. An earlier build of the Debian package was installed on 64-bit Pop!_OS 22.04 LTS. The current build was verified with automated tests and by inspecting the generated Debian package.

## Connect a camera

1. Connect your computer and camera to the same local network. The app searches for cameras on startup. Click **Buscar cámaras** (Find cameras) to search again.
2. Select a discovered camera or enter its IP address manually. Enter the camera's local password. This version uses `admin` as the local camera username.
3. Click **Ver en vivo** (Live view). Open **Mover cámara** (Move camera) to use the pan and tilt controls once the app confirms ONVIF support.
4. If **Recordar contraseña** (Remember password) is available for the selected camera, use it to save the password in your Linux keyring.

## Develop and build

To build on Linux, install stable Rust, Node.js 22.12 or later, and the development packages listed in the Tauri prerequisites. Install the following runtime packages to test video and password storage when running from source. [Tauri prerequisites for Linux](https://v2.tauri.app/start/prerequisites/#linux)

```bash
sudo apt install python3 python3-gi gir1.2-gstreamer-1.0 gir1.2-secret-1 \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-libav gnome-keyring
```

Run these commands from the project root to install JavaScript dependencies and start the development app.

```bash
npm ci
npm run tauri dev
```

Run `npm run tauri build -- --bundles deb` to build the production installer. The package is written to `src-tauri/target/release/bundle/deb/`.

Install the package from the directory containing it.

```bash
sudo apt install ./camera-monitor_0.1.0_amd64.deb
```

After installation, open **camera-monitor** from your application menu. APT resolves the runtime dependencies declared by the package. [Debian packaging in Tauri](https://v2.tauri.app/distribute/debian/)

## Tests

The Rust tests cover discovery responses, ONVIF stream selection, JPEG frame parsing, and preview session isolation. The frontend tests exercise reconnecting and stopping a live stream.

```bash
cargo test --manifest-path crates/camera-core/Cargo.toml --all-features
cargo test --manifest-path src-tauri/Cargo.toml --locked
node --test tests/*.test.mjs
```
