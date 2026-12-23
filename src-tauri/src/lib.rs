mod keyring;
mod live;
mod profiles;
mod ptz;

use camera_core::{StreamLocation, StreamQuality, gstreamer::capture_jpeg};
use std::net::{IpAddr, SocketAddr};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

fn camera_endpoint(address: &str) -> Result<SocketAddr, String> {
    let ip = address
        .trim()
        .parse::<IpAddr>()
        .map_err(|_| "Ingresá una dirección IP válida.".to_string())?;
    Ok(SocketAddr::new(ip, 554))
}

#[tauri::command]
async fn check_camera_connection(
    app: AppHandle,
    address: String,
    password: Option<String>,
    remembered_id: Option<Uuid>,
) -> Result<String, String> {
    use std::net::TcpStream;
    use std::time::Duration;

    let password = password.unwrap_or_default();
    let endpoint = if !password.is_empty() || remembered_id.is_some() {
        let access = tauri::async_runtime::spawn_blocking(move || {
            profiles::camera_access(&app, &address, password, remembered_id)
                .map_err(|error| error.message)
        })
        .await
        .map_err(|error| format!("Falló la comprobación: {error}"))??;
        let location = access.resolve_stream(StreamQuality::Main, false).await;
        SocketAddr::new(
            access.endpoint.ip(),
            location.stream.url.port().unwrap_or(access.endpoint.port()),
        )
    } else {
        camera_endpoint(&address)?
    };

    tauri::async_runtime::spawn_blocking(move || {
        TcpStream::connect_timeout(&endpoint, Duration::from_secs(3))
            .map(|_| format!("Puerto {} accesible en {}.", endpoint.port(), endpoint.ip()))
            .map_err(|error| format!("No se pudo conectar a {endpoint}. {error}"))
    })
    .await
    .map_err(|error| format!("Falló la comprobación: {error}"))?
}

#[tauri::command]
async fn capture_frame(
    app: AppHandle,
    address: String,
    password: String,
    remembered_id: Option<Uuid>,
) -> Result<tauri::ipc::Response, String> {
    let access = tauri::async_runtime::spawn_blocking(move || {
        profiles::camera_access(&app, &address, password, remembered_id)
            .map_err(|error| error.message)
    })
    .await
    .map_err(|error| format!("Falló la tarea de captura: {error}"))??;
    let location = access.resolve_stream(StreamQuality::Main, false).await;
    tauri::async_runtime::spawn_blocking(move || {
        capture_jpeg(&location.stream.url, &access.password)
            .or_else(|error| {
                if location.can_try_legacy {
                    let fallback = StreamLocation::legacy(access.endpoint, StreamQuality::Main);
                    return capture_jpeg(&fallback.stream.url, &access.password).or(Err(error));
                }
                Err(error)
            })
            .map(tauri::ipc::Response::new)
    })
    .await
    .map_err(|error| format!("Falló la tarea de captura: {error}"))?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(live::LiveState::default())
        .manage(profiles::CameraProfiles::default())
        .manage(ptz::PtzState::default())
        .invoke_handler(tauri::generate_handler![
            profiles::discover_cameras,
            profiles::remember_camera,
            profiles::forget_camera,
            check_camera_connection,
            capture_frame,
            live::start_live,
            live::read_live_frame,
            live::stop_live,
            ptz::open_ptz,
            ptz::move_ptz,
            ptz::close_ptz,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<live::LiveState>().close();
            }
        });
}
