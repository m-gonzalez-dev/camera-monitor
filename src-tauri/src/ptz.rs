use std::{
    collections::BTreeMap,
    net::IpAddr,
    sync::{Arc, Mutex, Weak},
};

use camera_core::{Direction, PtzCamera};
use tauri::{AppHandle, Manager, State};
use uuid::Uuid;

use crate::{live::PreviewSlot, profiles};

#[derive(Default)]
pub(crate) struct PtzState(Mutex<Controls>);

#[derive(Default)]
struct Controls {
    slots: [Slot; 2],
    devices: BTreeMap<IpAddr, Weak<tokio::sync::Mutex<()>>>,
}

#[derive(Default)]
struct Slot {
    id: Option<Uuid>,
    controller: Option<Arc<Controller>>,
}

struct Controller {
    camera: PtzCamera,
    control: Arc<tokio::sync::Mutex<()>>,
}

#[tauri::command]
pub(crate) async fn open_ptz(
    app: AppHandle,
    slot: PreviewSlot,
    address: String,
    password: String,
    remembered_id: Option<Uuid>,
) -> Result<Uuid, String> {
    let state = app.state::<PtzState>();
    let id = Uuid::new_v4();
    state
        .0
        .lock()
        .map_err(|_| "No se pudo abrir el control de la cámara.")?
        .slots[slot.index()] = Slot {
        id: Some(id),
        controller: None,
    };

    let access_app = app.clone();
    let access = tauri::async_runtime::spawn_blocking(move || {
        profiles::camera_access(&access_app, &address, password, remembered_id)
            .map_err(|error| error.message)
    })
    .await
    .map_err(|_| "No se pudo acceder a la cámara.")??;

    let ip = access.endpoint.ip();
    let camera = PtzCamera::open(ip, access.password, access.onvif_address.as_deref()).await?;
    let mut controls = state
        .0
        .lock()
        .map_err(|_| "No se pudo abrir el control de la cámara.")?;
    if controls.slots[slot.index()].id != Some(id) {
        return Err("El control de la cámara se cerró.".into());
    }
    controls.devices.retain(|_, lock| lock.strong_count() > 0);
    let control = controls
        .devices
        .get(&ip)
        .and_then(Weak::upgrade)
        .unwrap_or_else(|| {
            let control = Arc::default();
            controls.devices.insert(ip, Arc::downgrade(&control));
            control
        });
    controls.slots[slot.index()].controller = Some(Arc::new(Controller { camera, control }));
    Ok(id)
}

#[tauri::command]
pub(crate) async fn move_ptz(
    id: Uuid,
    direction: Direction,
    state: State<'_, PtzState>,
) -> Result<(), String> {
    let controller = state
        .0
        .lock()
        .map_err(|_| "No se pudo acceder al control de la cámara.")?
        .slots
        .iter()
        .find(|slot| slot.id == Some(id))
        .and_then(|slot| slot.controller.clone())
        .ok_or("Abrí los controles de movimiento de la cámara.")?;
    let _guard = controller
        .control
        .try_lock()
        .map_err(|_| "Esperá a que termine el movimiento anterior.")?;
    controller.camera.move_once(direction).await
}

#[tauri::command]
pub(crate) fn close_ptz(id: Uuid, state: State<'_, PtzState>) -> Result<(), String> {
    let mut controls = state
        .0
        .lock()
        .map_err(|_| "No se pudo cerrar el control de la cámara.")?;
    if let Some(slot) = controls.slots.iter_mut().find(|slot| slot.id == Some(id)) {
        *slot = Slot::default();
    }
    Ok(())
}
