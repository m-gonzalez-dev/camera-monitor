use std::{
    collections::BTreeMap,
    net::IpAddr,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use quick_xml::escape::escape;
use reqwest::Url;
use serde::Deserialize;
use tauri::{AppHandle, Manager, State};
use uuid::Uuid;

use crate::{
    live::PreviewSlot,
    onvif::{Onvif, PTZ},
    profiles,
};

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
    ip: IpAddr,
    client: Onvif,
    service: Url,
    profile: String,
    movement: Movement,
    control: Arc<tokio::sync::Mutex<()>>,
}

enum Movement {
    Continuous { space: Space, timeout: f32 },
    Relative(Space),
}

struct MoveCommand {
    operation: &'static str,
    body: String,
    stop: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Deserialize)]
struct OptionsBody {
    #[serde(rename = "GetConfigurationOptionsResponse")]
    response: OptionsResponse,
}

#[derive(Deserialize)]
struct OptionsResponse {
    #[serde(rename = "PTZConfigurationOptions")]
    options: Options,
}

#[derive(Deserialize)]
struct Options {
    #[serde(rename = "Spaces")]
    spaces: Spaces,
    #[serde(rename = "PTZTimeout")]
    timeout: Option<TimeoutRange>,
}

#[derive(Deserialize)]
struct Spaces {
    #[serde(rename = "ContinuousPanTiltVelocitySpace", default)]
    continuous: Vec<Space>,
    #[serde(rename = "RelativePanTiltTranslationSpace", default)]
    relative: Vec<Space>,
}

#[derive(Deserialize)]
struct Space {
    #[serde(rename = "URI")]
    uri: String,
    #[serde(rename = "XRange")]
    x: Range,
    #[serde(rename = "YRange")]
    y: Range,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Range {
    min: f32,
    max: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TimeoutRange {
    min: String,
    max: String,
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

    let mut controller = Controller::open(
        access.endpoint.ip(),
        access.password,
        access.onvif_address.as_deref(),
    )
    .await?;
    let mut controls = state
        .0
        .lock()
        .map_err(|_| "No se pudo abrir el control de la cámara.")?;
    if controls.slots[slot.index()].id != Some(id) {
        return Err("El control de la cámara se cerró.".into());
    }
    controls.devices.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = controls.devices.get(&controller.ip).and_then(Weak::upgrade) {
        controller.control = lock;
    } else {
        controls
            .devices
            .insert(controller.ip, Arc::downgrade(&controller.control));
    }
    controls.slots[slot.index()].controller = Some(Arc::new(controller));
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
    controller.move_once(direction).await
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

impl Controller {
    async fn open(
        ip: IpAddr,
        password: String,
        onvif_address: Option<&str>,
    ) -> Result<Self, String> {
        let client = Onvif::new(ip, password)?;
        let device = client.device_url(onvif_address);
        let capabilities = client.capabilities(&device).await?;
        let service = client.service_url(
            &device,
            &capabilities
                .ptz
                .ok_or("La cámara no anunció un servicio de movimiento ONVIF.")?
                .address,
        )?;
        let media = client.service_url(
            &device,
            &capabilities
                .media
                .ok_or("La cámara no anunció un servicio de perfiles ONVIF.")?
                .address,
        )?;

        let profile = client
            .profiles(&media)
            .await?
            .into_iter()
            .find(|profile| profile.configuration.is_some())
            .ok_or("La cámara no tiene un perfil ONVIF con giro e inclinación.")?;
        let configuration = profile
            .configuration
            .ok_or("Falta la configuración de movimiento ONVIF.")?;
        let body = format!(
            "<tptz:GetConfigurationOptions><tptz:ConfigurationToken>{}</tptz:ConfigurationToken></tptz:GetConfigurationOptions>",
            escape(&configuration.token)
        );
        let options: OptionsBody = client
            .query(&service, PTZ, "GetConfigurationOptions", &body)
            .await?;
        let movement = options
            .response
            .options
            .movement()
            .ok_or("La cámara no ofrece movimientos breves de giro e inclinación por ONVIF.")?;
        Ok(Self {
            ip,
            client,
            service,
            profile: profile.token,
            movement,
            control: Arc::default(),
        })
    }

    async fn move_once(&self, direction: Direction) -> Result<(), String> {
        let _guard = self
            .control
            .try_lock()
            .map_err(|_| "Esperá a que termine el movimiento anterior.")?;
        let command = self.movement.command(&self.profile, direction);
        let sent = self
            .client
            .send(&self.service, PTZ, command.operation, &command.body)
            .await;
        if let Some(stop) = command.stop {
            if sent.is_ok() {
                tokio::time::sleep(Duration::from_millis(320)).await;
            }
            let stopped = self.client.send(&self.service, PTZ, "Stop", &stop).await;
            return sent.and(stopped).map(|_| ());
        }
        sent.map(|_| ())
    }
}

impl Movement {
    fn command(&self, profile: &str, direction: Direction) -> MoveCommand {
        let profile = escape(profile);
        match self {
            Self::Continuous { space, timeout } => {
                let vector = space.vector(direction, 0.4);
                MoveCommand {
                    operation: "ContinuousMove",
                    body: format!(
                        "<tptz:ContinuousMove><tptz:ProfileToken>{profile}</tptz:ProfileToken><tptz:Velocity>{vector}</tptz:Velocity><tptz:Timeout>PT{timeout}S</tptz:Timeout></tptz:ContinuousMove>"
                    ),
                    stop: Some(format!(
                        "<tptz:Stop><tptz:ProfileToken>{profile}</tptz:ProfileToken><tptz:PanTilt>true</tptz:PanTilt><tptz:Zoom>false</tptz:Zoom></tptz:Stop>"
                    )),
                }
            }
            Self::Relative(space) => {
                let vector = space.vector(direction, 0.12);
                MoveCommand {
                    operation: "RelativeMove",
                    body: format!(
                        "<tptz:RelativeMove><tptz:ProfileToken>{profile}</tptz:ProfileToken><tptz:Translation>{vector}</tptz:Translation></tptz:RelativeMove>"
                    ),
                    stop: None,
                }
            }
        }
    }
}

impl Options {
    fn movement(self) -> Option<Movement> {
        let timeout = match self.timeout {
            None => Some(1.0),
            Some(range) => range.brief_timeout(),
        };
        if let Some(timeout) = timeout
            && let Some(space) = self
                .spaces
                .continuous
                .into_iter()
                .find(Space::supports_directions)
        {
            return Some(Movement::Continuous { space, timeout });
        }
        self.spaces
            .relative
            .into_iter()
            .find(Space::supports_directions)
            .map(Movement::Relative)
    }
}

impl Space {
    fn supports_directions(&self) -> bool {
        [&self.x, &self.y].into_iter().all(|range| {
            range.min.is_finite() && range.max.is_finite() && range.min < 0.0 && range.max > 0.0
        }) && !self.uri.is_empty()
    }

    fn vector(&self, direction: Direction, scale: f32) -> String {
        let (x, y) = match direction {
            Direction::Left => (self.x.min * scale, 0.0),
            Direction::Right => (self.x.max * scale, 0.0),
            Direction::Up => (0.0, self.y.max * scale),
            Direction::Down => (0.0, self.y.min * scale),
        };
        format!(
            r#"<tt:PanTilt x="{x}" y="{y}" space="{}"/>"#,
            escape(&self.uri)
        )
    }
}

impl TimeoutRange {
    fn brief_timeout(self) -> Option<f32> {
        let min = duration_seconds(&self.min)?.max(0.1);
        let max = duration_seconds(&self.max)?.min(2.0);
        (min <= max).then(|| 1.0_f32.clamp(min, max))
    }
}

fn duration_seconds(text: &str) -> Option<f32> {
    let mut time = text.strip_prefix("PT")?;
    let mut total = 0.0;
    for (suffix, multiplier) in [('H', 3600.0), ('M', 60.0), ('S', 1.0)] {
        if let Some((number, remaining)) = time.split_once(suffix) {
            total += number.parse::<f32>().ok()? * multiplier;
            time = remaining;
        }
    }
    (time.is_empty() && total.is_finite() && total >= 0.0).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onvif::decode_body;

    #[test]
    fn builds_a_bounded_downward_move_with_a_stop_command() {
        let options: OptionsBody = decode_body(
            r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"
                  xmlns:tptz="http://www.onvif.org/ver20/ptz/wsdl"
                  xmlns:tt="http://www.onvif.org/ver10/schema">
                <s:Body><tptz:GetConfigurationOptionsResponse><tptz:PTZConfigurationOptions>
                  <tt:Spaces><tt:ContinuousPanTiltVelocitySpace>
                    <tt:URI>http://www.onvif.org/ver10/tptz/PanTiltSpaces/VelocityGenericSpace</tt:URI>
                    <tt:XRange><tt:Min>-1</tt:Min><tt:Max>1</tt:Max></tt:XRange>
                    <tt:YRange><tt:Min>-1</tt:Min><tt:Max>1</tt:Max></tt:YRange>
                  </tt:ContinuousPanTiltVelocitySpace></tt:Spaces>
                  <tt:PTZTimeout><tt:Min>PT0.2S</tt:Min><tt:Max>PT10S</tt:Max></tt:PTZTimeout>
                </tptz:PTZConfigurationOptions></tptz:GetConfigurationOptionsResponse></s:Body>
              </s:Envelope>"#,
        )
        .unwrap();
        let movement = options.response.options.movement().unwrap();
        let command = movement.command("main&ptz", Direction::Down);
        assert_eq!(command.operation, "ContinuousMove");
        assert!(command.body.contains(r#"<tt:PanTilt x="0" y="-0.4""#));
        assert!(command.body.contains("<tptz:Timeout>PT1S</tptz:Timeout>"));
        let stop = command.stop.unwrap();
        assert!(stop.contains("<tptz:ProfileToken>main&amp;ptz</tptz:ProfileToken>"));
        assert!(stop.contains("<tptz:PanTilt>true</tptz:PanTilt>"));
        assert!(stop.contains("<tptz:Zoom>false</tptz:Zoom>"));
    }

    #[test]
    fn uses_relative_movement_if_the_continuous_timeout_is_too_long() {
        fn space() -> Space {
            Space {
                uri: "urn:test:space".into(),
                x: Range {
                    min: -1.0,
                    max: 1.0,
                },
                y: Range {
                    min: -1.0,
                    max: 1.0,
                },
            }
        }
        let options = Options {
            spaces: Spaces {
                continuous: vec![space()],
                relative: vec![space()],
            },
            timeout: Some(TimeoutRange {
                min: "PT3S".into(),
                max: "PT1M".into(),
            }),
        };
        let command = options
            .movement()
            .unwrap()
            .command("main", Direction::Right);
        assert_eq!(command.operation, "RelativeMove");
        assert!(command.body.contains(r#"<tt:PanTilt x="0.12" y="0""#));
        assert!(command.stop.is_none());
    }
}
