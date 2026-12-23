use camera_core::{
    StreamLocation, StreamQuality,
    gstreamer::{LiveStream, StreamError},
};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State, ipc::Response};
use uuid::Uuid;

use crate::profiles;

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

#[derive(Debug, serde::Serialize)]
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
}

impl From<StreamError> for LiveError {
    fn from(error: StreamError) -> Self {
        Self {
            message: error.message,
            retryable: error.retryable,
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
    session: Option<LiveStream>,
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

    fn session(&self, id: u32) -> Option<&LiveStream> {
        self.slots
            .iter()
            .filter(|slot| slot.reservation == Some(id))
            .find_map(|slot| slot.session.as_ref())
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
    let location = access.resolve_stream(stream, legacy_only).await;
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

    slot.session = Some(LiveStream::start(&location.stream, password)?);
    Ok(StartedPreview {
        id,
        stream: location.stream.quality,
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
    let jpeg = session.read_frame()?.unwrap_or_default();
    Ok(Response::new(jpeg))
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

    #[test]
    fn stopping_one_slot_keeps_the_other_reservation() {
        let mut preview = LivePreview::default();
        let first = preview.reserve(PreviewSlot::Primary);
        let second = preview.reserve(PreviewSlot::Secondary);

        preview.stop(first);
        assert_eq!(
            preview.slots[PreviewSlot::Primary.index()].reservation,
            None
        );
        assert_eq!(
            preview.slots[PreviewSlot::Secondary.index()].reservation,
            Some(second)
        );
    }
}
