# Camera Monitor

A desktop monitor for IP cameras on your local network, built with Tauri, Rust, and React. Discover cameras via ONVIF or SADP, watch up to two live streams at once, take snapshots, and control cameras that support ONVIF pan and tilt.

## Install on Linux

The `camera-monitor_0.1.0_amd64.deb` package was built and installed on 64-bit Pop!_OS 22.04 LTS. Run the following command from the directory containing the package.

```bash
sudo apt install ./camera-monitor_0.1.0_amd64.deb
```

After installation, open **camera-monitor** from your application menu. APT resolves the runtime dependencies declared by the package. [Debian packaging in Tauri](https://v2.tauri.app/distribute/debian/)

## Connect a camera

1. Connect your computer and camera to the same local network. The app searches for cameras on startup. Click **Buscar cámaras** (Find cameras) to search again.
2. Select a discovered camera or enter its IP address manually. Enter the camera's local password. This version uses `admin` as the local camera username.
3. Click **Ver en vivo** (Live view). Open **Mover cámara** (Move camera) to use the pan and tilt controls once the app confirms ONVIF support.
4. If **Recordar contraseña** (Remember password) is available for the selected camera, use it to save the password in your Linux keyring.

Discovery, live video, reconnection, and pan and tilt were tested with an **EZVIZ H8c**. The app plays RTSP streams, requests their URLs through ONVIF, and can fall back to the known H8c stream paths.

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

## Rust camera library

The [`camera-core`](crates/camera-core) crate handles local camera discovery, ONVIF stream URLs, and PTZ requests independently of Tauri. The desktop app uses it as a path dependency and handles credentials, RTSP fallback paths, and playback.

Run `cargo test --manifest-path crates/camera-core/Cargo.toml` to test the library on its own.
