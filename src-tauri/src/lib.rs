mod discovery;
mod live;
mod media;
mod onvif;
mod profiles;
mod ptz;
mod system_bridge;

use media::{StreamLocation, StreamQuality};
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
        let location = media::resolve(&access, StreamQuality::Main, false).await;
        SocketAddr::new(
            access.endpoint.ip(),
            location.url.port().unwrap_or(access.endpoint.port()),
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
    let location = media::resolve(&access, StreamQuality::Main, false).await;
    tauri::async_runtime::spawn_blocking(move || {
        capture_jpeg(&location, &access.password).or_else(|error| {
            if location.can_try_legacy {
                let fallback = StreamLocation::legacy(access.endpoint, StreamQuality::Main);
                return capture_jpeg(&fallback, &access.password).or(Err(error));
            }
            Err(error)
        })
    })
    .await
    .map_err(|error| format!("Falló la tarea de captura: {error}"))?
}

fn capture_jpeg(location: &StreamLocation, password: &str) -> Result<tauri::ipc::Response, String> {
    let request = system_bridge::MediaRequest {
        location: location.url.as_str(),
        password,
        latency_ms: None,
    };
    let output = system_bridge::start("snapshot", &request, Some("20s"))?
        .wait_with_output()
        .map_err(|error| format!("Se interrumpió la captura: {error}"))?;

    let complete =
        output.stdout.starts_with(&[0xff, 0xd8]) && output.stdout.ends_with(&[0xff, 0xd9]);
    if !complete {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "GStreamer: {}. Recibió {} bytes. {}",
            output.status,
            output.stdout.len(),
            detail.trim()
        ));
    }
    Ok(tauri::ipc::Response::new(output.stdout))
}

fn read_jpeg_frame(reader: &mut impl std::io::BufRead) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::{Error, ErrorKind};

    let mut line = String::new();

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line.trim_end() == "--frame--" {
            return Ok(None);
        }
        if line.trim_end() == "--frame" {
            break;
        }
    }

    let mut length = None;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "Encabezado incompleto",
            ));
        }

        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }

    let length = length
        .filter(|size| (1..=8 * 1024 * 1024).contains(size))
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "Tamaño de JPEG inválido"))?;

    let mut jpeg = vec![0; length];
    reader.read_exact(&mut jpeg)?;
    Ok(Some(jpeg))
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
