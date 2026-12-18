use camera_core::StreamQuality;
use std::{
    io::BufReader,
    process::Child,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, State, ipc::Response};
use uuid::Uuid;

use crate::{
    media::{self, StreamLocation},
    profiles, read_jpeg_frame, system_bridge,
};

const FRAME_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartedPreview {
    id: u32,
    stream: StreamQuality,
    can_try_legacy: bool,
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PreviewSlot {
    Primary,
    Secondary,
}

impl PreviewSlot {
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Primary => 0,
            Self::Secondary => 1,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct LiveError {
    message: String,
    retryable: bool,
}

impl LiveError {
    fn stop(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }

    fn retry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }
}

#[derive(Default)]
pub(crate) struct LiveState(Mutex<LivePreview>);

#[derive(Default)]
struct LivePreview {
    next_id: u32,
    slots: [Slot; 2],
}

#[derive(Default)]
struct Slot {
    reservation: Option<u32>,
    session: Option<LiveSession>,
}

impl LivePreview {
    fn reserve(&mut self, slot: PreviewSlot) -> u32 {
        self.next_id = self.next_id.wrapping_add(1);
        self.slots[slot.index()] = Slot {
            reservation: Some(self.next_id),
            session: None,
        };
        self.next_id
    }

    fn session(&self, id: u32) -> Option<&LiveSession> {
        self.slots
            .iter()
            .filter_map(|slot| slot.session.as_ref())
            .find(|session| session.id == id)
    }

    fn stop(&mut self, id: u32) {
        if let Some(slot) = self
            .slots
            .iter_mut()
            .find(|slot| slot.reservation == Some(id))
        {
            *slot = Slot::default();
        }
    }
}

#[derive(Default)]
struct Frames {
    latest: Option<Vec<u8>>,
    last_received: Option<Instant>,
    error: Option<LiveError>,
}

struct LiveSession {
    id: u32,
    started_at: Instant,
    startup_timeout: Duration,
    process: Child,
    frames: Arc<Mutex<Frames>>,
}

impl Drop for LiveSession {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl LiveState {
    fn reserve_session(&self, slot: PreviewSlot) -> Result<u32, LiveError> {
        let mut preview = self
            .0
            .lock()
            .map_err(|error| LiveError::stop(error.to_string()))?;
        Ok(preview.reserve(slot))
    }

    pub(crate) fn close(&self) {
        if let Ok(mut preview) = self.0.lock() {
            preview.slots = Default::default();
        }
    }
}

#[tauri::command]
pub(crate) async fn start_live(
    app: AppHandle,
    address: String,
    password: String,
    remembered_id: Option<Uuid>,
    stream: StreamQuality,
    slot: PreviewSlot,
    legacy_only: bool,
) -> Result<StartedPreview, LiveError> {
    let id = app.state::<LiveState>().reserve_session(slot)?;
    let access_app = app.clone();
    let access = tauri::async_runtime::spawn_blocking(move || {
        profiles::camera_access(&access_app, &address, password, remembered_id).map_err(|error| {
            LiveError {
                message: error.message,
                retryable: error.retryable,
            }
        })
    })
    .await
    .map_err(|error| LiveError::stop(format!("No se pudo iniciar la vista en vivo: {error}")))??;
    let location = media::resolve(&access, stream, legacy_only).await;
    tauri::async_runtime::spawn_blocking(move || {
        start_session(
            location,
            &access.password,
            &app.state::<LiveState>(),
            slot,
            id,
        )
    })
    .await
    .map_err(|error| LiveError::stop(format!("No se pudo iniciar la vista en vivo: {error}")))?
}

fn start_session(
    location: StreamLocation,
    password: &str,
    state: &LiveState,
    slot: PreviewSlot,
    id: u32,
) -> Result<StartedPreview, LiveError> {
    let mut preview = state
        .0
        .lock()
        .map_err(|error| LiveError::stop(error.to_string()))?;
    let slot = &mut preview.slots[slot.index()];
    if slot.reservation != Some(id) {
        return Err(LiveError::stop(
            "La vista en vivo fue reemplazada por otra conexión.",
        ));
    }

    let (latency, startup_timeout) = match location.quality {
        StreamQuality::Sub => (800, Duration::from_secs(8)),
        StreamQuality::Main => (1500, Duration::from_secs(12)),
    };
    let request = system_bridge::MediaRequest {
        location: location.url.as_str(),
        password,
        latency_ms: Some(latency),
    };
    let process = system_bridge::start("live", &request, None).map_err(LiveError::stop)?;

    let mut session = LiveSession {
        id,
        started_at: Instant::now(),
        startup_timeout,
        process,
        frames: Arc::default(),
    };
    let stdout = session
        .process
        .stdout
        .take()
        .ok_or_else(|| LiveError::stop("No se pudo abrir la salida de video."))?;
    let stderr = session
        .process
        .stderr
        .take()
        .ok_or_else(|| LiveError::stop("No se pudo abrir la salida de errores."))?;
    let frames = Arc::clone(&session.frames);
    thread::Builder::new()
        .name("camera-video".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let error = loop {
                match read_jpeg_frame(&mut reader) {
                    Ok(Some(jpeg)) => {
                        let mut frames = frames.lock().unwrap();
                        frames.latest = Some(jpeg);
                        frames.last_received = Some(Instant::now());
                    }
                    Ok(None) => break "La transmisión se cerró.".into(),
                    Err(error) => break format!("No se pudo leer la transmisión: {error}"),
                }
            };

            let mut frames = frames.lock().unwrap();
            frames.error.get_or_insert_with(|| LiveError::retry(error));
        })
        .map_err(|error| {
            LiveError::stop(format!("No se pudo iniciar la lectura de video: {error}"))
        })?;

    // Drain stderr so GStreamer keeps sending frames, without exposing its arguments.
    let frames = Arc::clone(&session.frames);
    thread::Builder::new()
        .name("camera-errors".into())
        .spawn(move || {
            use std::io::BufRead;

            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if line.contains("Unauthorized (401)") {
                    frames.lock().unwrap().error = Some(LiveError::stop(
                        "La cámara rechazó la contraseña local (401).",
                    ));
                } else if line.contains("not-negotiated") {
                    frames.lock().unwrap().error = Some(LiveError::retry(
                        "GStreamer no pudo conectar el flujo con el decodificador.",
                    ));
                } else if line.contains("Not Found (404)") {
                    frames.lock().unwrap().error =
                        Some(LiveError::retry("La cámara no ofrece ese flujo (404)."));
                } else if line.contains("No se pudo usar el servicio multimedia") {
                    frames.lock().unwrap().error = Some(LiveError::stop(
                        "GStreamer no está disponible en este equipo.",
                    ));
                }
            }
        })
        .map_err(|error| {
            LiveError::stop(format!("No se pudo leer el estado de GStreamer: {error}"))
        })?;

    slot.session = Some(session);
    Ok(StartedPreview {
        id,
        stream: location.quality,
        can_try_legacy: location.can_try_legacy,
    })
}

#[tauri::command]
pub(crate) fn read_live_frame(
    session_id: u32,
    state: State<'_, LiveState>,
) -> Result<Response, LiveError> {
    let preview = state
        .0
        .lock()
        .map_err(|error| LiveError::stop(error.to_string()))?;
    let session = preview
        .session(session_id)
        .ok_or_else(|| LiveError::stop("La vista en vivo está detenida."))?;
    let mut frames = session
        .frames
        .lock()
        .map_err(|error| LiveError::stop(error.to_string()))?;
    if let Some(jpeg) = frames.latest.take() {
        return Ok(Response::new(jpeg));
    }
    if let Some(error) = &frames.error {
        return Err(error.clone());
    }
    if let Some(last_received) = frames.last_received {
        if last_received.elapsed() >= FRAME_TIMEOUT {
            return Err(LiveError::retry("La cámara dejó de enviar fotogramas."));
        }
    } else if session.started_at.elapsed() >= session.startup_timeout {
        return Err(LiveError::retry(
            "La cámara no entregó el primer fotograma.",
        ));
    }
    Ok(Response::new(Vec::<u8>::new()))
}

#[tauri::command]
pub(crate) fn stop_live(session_id: u32, state: State<'_, LiveState>) -> Result<(), String> {
    let mut preview = state.0.lock().map_err(|error| error.to_string())?;
    preview.stop(session_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserving_one_slot_leaves_the_other_reservation_valid() {
        let mut preview = LivePreview::default();
        let first = preview.reserve(PreviewSlot::Primary);
        let second = preview.reserve(PreviewSlot::Secondary);
        let replacement = preview.reserve(PreviewSlot::Primary);

        preview.stop(first);
        assert_eq!(
            preview.slots[PreviewSlot::Primary.index()].reservation,
            Some(replacement)
        );
        assert_eq!(
            preview.slots[PreviewSlot::Secondary.index()].reservation,
            Some(second)
        );
    }

    #[cfg(unix)]
    #[test]
    fn stopping_one_stream_keeps_the_other_process_and_frame() {
        let mut preview = LivePreview::default();
        let first = preview.reserve(PreviewSlot::Primary);
        let second = preview.reserve(PreviewSlot::Secondary);
        for (slot, id, frame) in [
            (PreviewSlot::Primary, first, 1),
            (PreviewSlot::Secondary, second, 2),
        ] {
            preview.slots[slot.index()].session = Some(LiveSession {
                id,
                started_at: Instant::now(),
                startup_timeout: FRAME_TIMEOUT,
                process: std::process::Command::new("sleep")
                    .arg("10")
                    .spawn()
                    .unwrap(),
                frames: Arc::new(Mutex::new(Frames {
                    latest: Some(vec![frame]),
                    ..Default::default()
                })),
            });
        }

        preview.stop(first);
        assert!(preview.session(first).is_none());
        assert_eq!(
            preview
                .session(second)
                .unwrap()
                .frames
                .lock()
                .unwrap()
                .latest,
            Some(vec![2])
        );
        assert!(
            preview.slots[PreviewSlot::Secondary.index()]
                .session
                .as_mut()
                .unwrap()
                .process
                .try_wait()
                .unwrap()
                .is_none()
        );
    }
}
