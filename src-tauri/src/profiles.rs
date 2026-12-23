use std::{
    fs::{self, File},
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use camera_core::{Camera, StreamLocation, StreamQuality, discover_on_lan};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

use crate::{camera_endpoint, keyring};

#[derive(Default)]
pub(crate) struct CameraProfiles(Mutex<ProfileState>);

type Discovery = OnceLock<Result<(), String>>;

#[derive(Default)]
struct ProfileState {
    detected: Vec<Camera>,
    discovery_error: Option<String>,
    active_discovery: Option<Arc<Discovery>>,
}

impl CameraProfiles {
    fn pending_discovery(&self) -> Result<Arc<Discovery>, String> {
        let mut state = self.0.lock().map_err(|error| error.to_string())?;
        Ok(Arc::clone(
            state.active_discovery.get_or_insert_with(Arc::default),
        ))
    }

    fn refresh_discovery(
        &self,
        discover: impl FnOnce() -> Result<Vec<Camera>, String>,
    ) -> Result<(), String> {
        // Concurrent callers share one probe without holding the profile lock while it runs.
        self.pending_discovery()?
            .get_or_init(|| {
                let result = discover();
                let mut state = self.0.lock().map_err(|error| error.to_string())?;
                state.discovery_error = result.as_ref().err().cloned();
                if let Ok(detected) = result {
                    state.detected = detected;
                }
                state.active_discovery = None;
                Ok(())
            })
            .clone()
    }
}

#[derive(Deserialize, Serialize)]
struct SavedCamera {
    id: Uuid,
    name: Option<String>,
    last_address: Ipv4Addr,
    identities: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CameraEntry {
    #[serde(flatten)]
    camera: Camera,
    remembered_id: Option<Uuid>,
    online: bool,
    can_remember: bool,
}

#[derive(Serialize)]
pub(crate) struct CameraDirectory {
    cameras: Vec<CameraEntry>,
    warning: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct RememberedCamera {
    id: Uuid,
    cameras: Vec<CameraEntry>,
}

pub(crate) struct AccessError {
    pub(crate) message: String,
    pub(crate) retryable: bool,
}

pub(crate) struct CameraAccess {
    pub(crate) endpoint: SocketAddr,
    pub(crate) password: String,
    pub(crate) onvif_address: Option<String>,
}

impl CameraAccess {
    pub(crate) async fn resolve_stream(
        &self,
        quality: StreamQuality,
        legacy_only: bool,
    ) -> StreamLocation {
        StreamLocation::resolve(
            self.endpoint,
            self.onvif_address.as_deref(),
            &self.password,
            quality,
            legacy_only,
        )
        .await
    }
}

impl AccessError {
    fn retry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }
}

impl From<String> for AccessError {
    fn from(message: String) -> Self {
        Self {
            message,
            retryable: false,
        }
    }
}

impl From<&str> for AccessError {
    fn from(message: &str) -> Self {
        message.to_string().into()
    }
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|path| path.join("cameras.json"))
        .map_err(|error| format!("No se pudo abrir la configuración: {error}"))
}

fn load_profiles(path: &Path) -> Result<Vec<SavedCamera>, String> {
    match File::open(path) {
        Ok(file) => serde_json::from_reader(file)
            .map_err(|error| format!("No se pudo leer cameras.json: {error}")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("No se pudo abrir cameras.json: {error}")),
    }
}

fn save_profiles(path: &Path, profiles: &[SavedCamera]) -> Result<(), String> {
    let directory = path
        .parent()
        .ok_or("No se encontró la carpeta de configuración.")?;
    fs::create_dir_all(directory)
        .map_err(|error| format!("No se pudo crear la configuración: {error}"))?;
    let temp = tempfile::NamedTempFile::new_in(directory)
        .map_err(|error| format!("No se pudo crear el archivo temporal: {error}"))?;
    serde_json::to_writer_pretty(temp.as_file(), profiles)
        .map_err(|error| format!("No se pudo escribir cameras.json: {error}"))?;
    temp.as_file()
        .sync_all()
        .map_err(|error| format!("No se pudo guardar cameras.json: {error}"))?;
    temp.persist(path)
        .map_err(|error| format!("No se pudo actualizar cameras.json: {error}"))?;
    Ok(())
}

fn same_camera(left: &[String], right: &[String]) -> bool {
    left.iter().any(|identity| right.contains(identity))
}

fn known_address<'a>(profile: &SavedCamera, detected: &'a [Camera]) -> Option<&'a Camera> {
    let mut matches = detected
        .iter()
        .filter(|camera| same_camera(&profile.identities, &camera.identities));
    let camera = matches.next()?;
    matches.next().is_none().then_some(camera)
}

fn unambiguous_address<'a>(
    profile: &SavedCamera,
    profiles: &[SavedCamera],
    detected: &'a [Camera],
) -> Option<&'a Camera> {
    let camera = known_address(profile, detected)?;
    (!profiles
        .iter()
        .any(|other| other.id != profile.id && same_camera(&other.identities, &camera.identities)))
    .then_some(camera)
}

fn entries(detected: &[Camera], profiles: &[SavedCamera]) -> Vec<CameraEntry> {
    let mut cameras = Vec::new();
    for profile in profiles {
        let current = unambiguous_address(profile, profiles, detected);
        cameras.push(CameraEntry {
            camera: current.cloned().unwrap_or_else(|| Camera {
                address: profile.last_address,
                name: profile.name.clone(),
                protocols: Vec::new(),
                identities: Vec::new(),
                onvif_address: None,
            }),
            remembered_id: Some(profile.id),
            online: current.is_some(),
            can_remember: current.is_some(),
        });
    }
    for camera in detected {
        if cameras
            .iter()
            .any(|entry| entry.online && entry.camera.address == camera.address)
        {
            continue;
        }
        let can_remember = !camera.identities.is_empty()
            && !detected.iter().any(|other| {
                other.address != camera.address
                    && same_camera(&other.identities, &camera.identities)
            });
        cameras.push(CameraEntry {
            camera: camera.clone(),
            remembered_id: None,
            online: true,
            can_remember,
        });
    }
    cameras
}

fn refresh_addresses(profiles: &mut [SavedCamera], detected: &[Camera]) -> bool {
    let addresses: Vec<_> = profiles
        .iter()
        .map(|profile| {
            unambiguous_address(profile, profiles, detected).map(|camera| camera.address)
        })
        .collect();
    let mut changed = false;
    for (profile, address) in profiles.iter_mut().zip(addresses) {
        if let Some(address) = address
            && profile.last_address != address
        {
            profile.last_address = address;
            changed = true;
        }
    }
    changed
}

#[tauri::command]
pub(crate) async fn discover_cameras(app: AppHandle) -> Result<CameraDirectory, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<CameraProfiles>();
        state.refresh_discovery(discover_on_lan)?;
        let mut directory = state.0.lock().map_err(|error| error.to_string())?;
        let mut warning = directory.discovery_error.clone();
        if warning.is_some() {
            directory.detected.clear();
        }
        let detected = &directory.detected;
        let path = config_path(&app)?;
        match load_profiles(&path) {
            Ok(mut profiles) => {
                if refresh_addresses(&mut profiles, detected)
                    && let Err(error) = save_profiles(&path, &profiles)
                {
                    warning = Some(error);
                }
                Ok(CameraDirectory {
                    cameras: entries(detected, &profiles),
                    warning,
                })
            }
            Err(error) => Ok(CameraDirectory {
                cameras: entries(detected, &[]),
                warning: Some(error),
            }),
        }
    })
    .await
    .map_err(|error| format!("Falló la búsqueda de cámaras: {error}"))?
}

#[tauri::command]
pub(crate) async fn remember_camera(
    app: AppHandle,
    address: String,
    password: String,
) -> Result<RememberedCamera, String> {
    if password.is_empty() {
        return Err("Ingresá la contraseña local antes de guardarla.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let address = address
            .trim()
            .parse::<Ipv4Addr>()
            .map_err(|_| "Seleccioná una cámara detectada.")?;
        let state = app.state::<CameraProfiles>();
        let directory = state.0.lock().map_err(|error| error.to_string())?;
        let detected = &directory.detected;
        let camera = detected
            .iter()
            .find(|camera| camera.address == address && !camera.identities.is_empty())
            .ok_or("Seleccioná una cámara detectada que tenga identificador.")?;
        if detected.iter().any(|other| {
            other.address != address && same_camera(&other.identities, &camera.identities)
        }) {
            return Err(
                "Hay dos cámaras con el mismo identificador. Ingresá la contraseña al conectarte."
                    .into(),
            );
        }

        let path = config_path(&app)?;
        let mut profiles = load_profiles(&path)?;
        let matching: Vec<_> = profiles
            .iter_mut()
            .filter(|profile| same_camera(&profile.identities, &camera.identities))
            .collect();
        let (id, new_profile) = match matching.as_slice() {
            [] => {
                let id = Uuid::new_v4();
                profiles.push(SavedCamera {
                    id,
                    name: camera.name.clone(),
                    last_address: camera.address,
                    identities: camera.identities.clone(),
                });
                (id, true)
            }
            [_] => {
                let profile = matching.into_iter().next().unwrap();
                profile.name.clone_from(&camera.name);
                profile.last_address = camera.address;
                for identity in &camera.identities {
                    if !profile.identities.contains(identity) {
                        profile.identities.push(identity.clone());
                    }
                }
                (profile.id, false)
            }
            _ => return Err("Hay más de una cámara guardada con este identificador.".into()),
        };

        keyring::store_password(id, &password)?;
        if let Err(error) = save_profiles(&path, &profiles) {
            if new_profile {
                let _ = keyring::forget_password(id);
            }
            return Err(error);
        }
        Ok(RememberedCamera {
            id,
            cameras: entries(detected, &profiles),
        })
    })
    .await
    .map_err(|error| format!("No se pudo guardar la cámara: {error}"))?
}

#[tauri::command]
pub(crate) async fn forget_camera(app: AppHandle, id: Uuid) -> Result<Vec<CameraEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<CameraProfiles>();
        let directory = state.0.lock().map_err(|error| error.to_string())?;
        let path = config_path(&app)?;
        let mut profiles = load_profiles(&path)?;
        if profiles.iter().any(|profile| profile.id == id) {
            keyring::forget_password(id)?;
            profiles.retain(|profile| profile.id != id);
            save_profiles(&path, &profiles)?;
        }
        Ok(entries(&directory.detected, &profiles))
    })
    .await
    .map_err(|error| format!("No se pudo quitar la cámara guardada: {error}"))?
}

pub(crate) fn camera_access(
    app: &AppHandle,
    address: &str,
    password: String,
    remembered_id: Option<Uuid>,
) -> Result<CameraAccess, AccessError> {
    let state = app.state::<CameraProfiles>();
    if !password.is_empty() {
        let endpoint = camera_endpoint(address)?;
        let onvif_address = state.0.try_lock().ok().and_then(|directory| {
            directory
                .detected
                .iter()
                .find(|camera| endpoint.ip() == camera.address)
                .and_then(|camera| camera.onvif_address.clone())
        });
        return Ok(CameraAccess {
            endpoint,
            password,
            onvif_address,
        });
    }
    let id = remembered_id.ok_or("Ingresá la contraseña local de la cámara.")?;
    // Resolve the identity again before using a secret. A router may have reused the last IP.
    state.refresh_discovery(discover_on_lan)?;
    let directory = state.0.lock().map_err(|error| error.to_string())?;
    if let Some(error) = &directory.discovery_error {
        return Err(AccessError::retry(error.clone()));
    }
    let profiles = load_profiles(&config_path(app)?)?;
    let profile = profiles
        .iter()
        .find(|profile| profile.id == id)
        .ok_or("Esa cámara ya no está guardada.")?;
    let camera = unambiguous_address(profile, &profiles, &directory.detected).ok_or_else(|| {
        AccessError::retry("No se encontró la cámara guardada con su identificador.")
    })?;
    let endpoint = SocketAddr::new(camera.address.into(), 554);
    let onvif_address = camera.onvif_address.clone();
    drop(directory);
    Ok(CameraAccess {
        endpoint,
        password: keyring::recall_password(id)?,
        onvif_address,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Duration};

    fn profile() -> SavedCamera {
        SavedCamera {
            id: Uuid::new_v4(),
            name: Some("Entrada".into()),
            last_address: Ipv4Addr::new(192, 168, 1, 10),
            identities: vec!["sadp:serial:TESTCAMERA".into()],
        }
    }

    fn detected(address: Ipv4Addr, identity: &str) -> Camera {
        Camera {
            address,
            name: None,
            protocols: vec![],
            identities: vec![identity.into()],
            onvif_address: None,
        }
    }

    #[test]
    fn concurrent_access_shares_the_discovery_without_locking_profiles() {
        let profiles = CameraProfiles::default();
        let address = Ipv4Addr::new(192, 168, 1, 20);

        thread::scope(|scope| {
            let (started, running) = mpsc::channel();
            let (finish, wait_for_finish) = mpsc::channel();
            let state = &profiles;
            let first = scope.spawn(move || {
                state.refresh_discovery(|| {
                    started.send(()).unwrap();
                    wait_for_finish
                        .recv_timeout(Duration::from_secs(2))
                        .unwrap();
                    Ok(vec![detected(address, "sadp:serial:TESTCAMERA")])
                })
            });

            running.recv_timeout(Duration::from_secs(2)).unwrap();
            let active = profiles
                .0
                .try_lock()
                .ok()
                .and_then(|state| state.active_discovery.clone());
            let second = active.as_ref().map(|_| profiles.pending_discovery());
            finish.send(()).unwrap();
            first.join().unwrap().unwrap();

            let active = active.expect("the profile state is available during the probe");
            assert!(Arc::ptr_eq(&active, &second.unwrap().unwrap()));
            assert_eq!(active.get(), Some(&Ok(())));
        });

        let state = profiles.0.lock().unwrap();
        assert!(state.active_discovery.is_none());
        assert_eq!(state.detected[0].address, address);
    }

    #[test]
    fn failed_discovery_is_reported_and_the_next_attempt_refreshes_the_address() {
        let profiles = CameraProfiles::default();
        profiles
            .refresh_discovery(|| Err("Red no disponible".into()))
            .unwrap();
        assert_eq!(
            profiles.0.lock().unwrap().discovery_error.as_deref(),
            Some("Red no disponible")
        );

        let address = Ipv4Addr::new(192, 168, 1, 20);
        profiles
            .refresh_discovery(|| Ok(vec![detected(address, "sadp:serial:TESTCAMERA")]))
            .unwrap();
        let state = profiles.0.lock().unwrap();
        assert!(state.discovery_error.is_none());
        assert_eq!(state.detected[0].address, address);
    }

    #[test]
    fn remembered_camera_follows_its_identity_and_rejects_reused_addresses() {
        let saved = vec![profile()];
        let new_address = Ipv4Addr::new(192, 168, 1, 20);
        let cameras = vec![
            detected(saved[0].last_address, "sadp:serial:ANOTHERCAMERA"),
            detected(new_address, "sadp:serial:TESTCAMERA"),
        ];
        assert_eq!(
            unambiguous_address(&saved[0], &saved, &cameras)
                .unwrap()
                .address,
            new_address
        );
        assert!(unambiguous_address(&saved[0], &saved, &cameras[..1]).is_none());
        let mut saved = saved;
        assert!(refresh_addresses(&mut saved, &cameras));
        assert_eq!(saved[0].last_address, new_address);
    }

    #[test]
    fn duplicate_identities_are_not_used_to_open_a_saved_camera() {
        let saved = vec![profile()];
        let cameras = vec![
            detected(saved[0].last_address, "sadp:serial:TESTCAMERA"),
            detected(Ipv4Addr::new(192, 168, 1, 20), "sadp:serial:TESTCAMERA"),
        ];
        assert!(unambiguous_address(&saved[0], &saved, &cameras).is_none());
    }

    #[test]
    fn configuration_contains_only_camera_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cameras.json");
        assert!(load_profiles(&path).unwrap().is_empty());
        let saved = vec![profile()];
        save_profiles(&path, &saved).unwrap();
        let value: serde_json::Value = serde_json::from_reader(File::open(&path).unwrap()).unwrap();
        let keys = value[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        assert_eq!(keys, vec!["id", "identities", "last_address", "name"]);
        assert_eq!(load_profiles(&path).unwrap()[0].id, saved[0].id);
    }
}
