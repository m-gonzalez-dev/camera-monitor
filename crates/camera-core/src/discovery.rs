use std::{
    collections::BTreeMap,
    io::{self, ErrorKind},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    thread,
    time::{Duration, Instant},
};

use percent_encoding::percent_decode_str;
use quick_xml::{Reader, escape::unescape, events::Event};
use serde::Serialize;
use socket2::{Domain, Socket, Type};
use uuid::Uuid;

const MULTICAST: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
const SEARCH_DURATION: Duration = Duration::from_secs(2);
const RECEIVE_TIMEOUT: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Protocol {
    Onvif,
    Sadp,
}

impl Protocol {
    fn port(self) -> u16 {
        match self {
            Self::Onvif => 3702,
            Self::Sadp => 37020,
        }
    }

    fn probe(self, id: Uuid) -> String {
        match self {
            Self::Onvif => format!(
                r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"
                    xmlns:a="http://schemas.xmlsoap.org/ws/2004/08/addressing"
                    xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery"
                    xmlns:dn="http://www.onvif.org/ver10/network/wsdl">
                    <s:Header>
                        <a:MessageID>urn:uuid:{id}</a:MessageID>
                        <a:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</a:To>
                        <a:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</a:Action>
                    </s:Header>
                    <s:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></s:Body>
                </s:Envelope>"#
            ),
            Self::Sadp => format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><Probe><Uuid>{}</Uuid><Types>inquiry</Types></Probe>",
                id.to_string().to_ascii_uppercase()
            ),
        }
    }

    fn socket(self) -> io::Result<UdpSocket> {
        if self == Self::Sadp {
            // Some EZVIZ devices send the reply to the SADP multicast port.
            let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
            socket.set_reuse_address(true)?;
            if socket
                .bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, self.port()).into())
                .is_ok()
            {
                let socket = UdpSocket::from(socket);
                let _ = socket.join_multicast_v4(&MULTICAST, &Ipv4Addr::UNSPECIFIED);
                return Ok(socket);
            }
        }
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Camera {
    pub address: Ipv4Addr,
    pub name: Option<String>,
    pub protocols: Vec<Protocol>,
    #[serde(skip)]
    pub identities: Vec<String>,
    #[serde(skip)]
    pub onvif_address: Option<String>,
}

/// Send ONVIF and SADP probes on the local IPv4 network and merge camera replies.
/// This function blocks while the probes collect responses.
pub fn discover_on_lan() -> Result<Vec<Camera>, String> {
    thread::scope(|scope| {
        let onvif = scope.spawn(|| discover(Protocol::Onvif));
        let sadp = discover(Protocol::Sadp);
        let onvif = onvif.join().map_err(|_| "Falló la búsqueda ONVIF.")?;

        if let (Err(onvif), Err(sadp)) = (&onvif, &sadp) {
            return Err(format!(
                "No se pudo buscar en la red. ONVIF: {onvif}. SADP: {sadp}."
            ));
        }
        Ok(merge_results(
            onvif.unwrap_or_default(),
            sadp.unwrap_or_default(),
        ))
    })
}

fn discover(protocol: Protocol) -> io::Result<Vec<Camera>> {
    let socket = protocol.socket()?;
    socket.set_multicast_ttl_v4(1)?;
    socket.set_read_timeout(Some(RECEIVE_TIMEOUT))?;

    let id = Uuid::new_v4();
    let probe = protocol.probe(id);
    let target = (MULTICAST, protocol.port());
    socket.send_to(probe.as_bytes(), target)?;

    let started = Instant::now();
    let mut resent = false;
    let mut buffer = [0; 8192];
    let mut cameras = BTreeMap::new();
    while started.elapsed() < SEARCH_DURATION {
        if !resent && started.elapsed() >= Duration::from_millis(300) {
            let _ = socket.send_to(probe.as_bytes(), target);
            resent = true;
        }
        match socket.recv_from(&mut buffer) {
            Ok((n, SocketAddr::V4(peer))) => {
                let address = *peer.ip();
                if !address.is_unspecified()
                    && !address.is_loopback()
                    && !address.is_multicast()
                    && let Some(reply) = parse_reply(protocol, id, &buffer[..n])
                {
                    cameras.insert(
                        address,
                        Camera {
                            address,
                            name: reply.name,
                            protocols: vec![protocol],
                            identities: reply.identities,
                            onvif_address: reply.onvif_address,
                        },
                    );
                }
            }
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                ) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(cameras.into_values().collect())
}

#[derive(Debug, PartialEq, Eq)]
struct Reply {
    name: Option<String>,
    identities: Vec<String>,
    onvif_address: Option<String>,
}

fn parse_reply(protocol: Protocol, id: Uuid, bytes: &[u8]) -> Option<Reply> {
    let mut reader = Reader::from_str(std::str::from_utf8(bytes).ok()?.trim_end_matches('\0'));
    let mut found_match = false;
    let mut correlation = String::new();
    let mut types = String::new();
    let mut scopes = String::new();
    let mut service_addresses = String::new();
    let mut model = String::new();
    let mut analog_channels = String::new();
    let mut digital_channels = String::new();
    let mut endpoint = String::new();
    let mut in_endpoint = false;
    let mut serial = String::new();
    let mut mac = String::new();

    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) => {
                let slot = match (protocol, tag.local_name().as_ref()) {
                    (_, "ProbeMatch") => {
                        found_match = true;
                        continue;
                    }
                    (Protocol::Onvif, "EndpointReference") if found_match => {
                        in_endpoint = true;
                        continue;
                    }
                    (Protocol::Onvif, "Address") if in_endpoint => &mut endpoint,
                    (Protocol::Onvif, "RelatesTo") | (Protocol::Sadp, "Uuid") => &mut correlation,
                    (_, "Types") if found_match => &mut types,
                    (Protocol::Onvif, "Scopes") if found_match => &mut scopes,
                    (Protocol::Onvif, "XAddrs") if found_match => &mut service_addresses,
                    (Protocol::Sadp, "DeviceDescription") if found_match => &mut model,
                    (Protocol::Sadp, "DeviceSN") if found_match => &mut serial,
                    (Protocol::Sadp, "MAC") if found_match => &mut mac,
                    (Protocol::Sadp, "AnalogChannelNum") if found_match => &mut analog_channels,
                    (Protocol::Sadp, "DigitalChannelNum") if found_match => &mut digital_channels,
                    _ => continue,
                };
                let raw = reader.read_text(tag.name()).ok()?;
                *slot = unescape(raw.trim()).ok()?.into_owned();
            }
            Event::End(tag) if tag.local_name().as_ref() == "EndpointReference" => {
                in_endpoint = false
            }
            Event::DocType(_) => return None,
            Event::Eof => break,
            _ => {}
        }
    }

    if !found_match || Uuid::parse_str(correlation.trim_start_matches("uuid:")).ok()? != id {
        return None;
    }

    match protocol {
        Protocol::Onvif => {
            let is_camera = types
                .split_whitespace()
                .any(|kind| kind.rsplit(':').next() == Some("NetworkVideoTransmitter"))
                || scopes.split_whitespace().any(|scope| {
                    matches!(
                        scope,
                        "onvif://www.onvif.org/type/NetworkVideoTransmitter"
                            | "onvif://www.onvif.org/type/video_encoder"
                    )
                });
            is_camera.then(|| Reply {
                name: onvif_name(&scopes),
                identities: Uuid::parse_str(endpoint.trim_start_matches("uuid:"))
                    .ok()
                    .filter(|uuid| !uuid.is_nil())
                    .map(|uuid| format!("onvif:{uuid}"))
                    .into_iter()
                    .collect(),
                onvif_address: service_addresses
                    .split_ascii_whitespace()
                    .find(|address| address.starts_with("http://"))
                    .map(str::to_owned),
            })
        }
        Protocol::Sadp => {
            let name = model.to_ascii_lowercase();
            let is_camera = analog_channels.parse::<u16>().unwrap_or(0) == 0
                && digital_channels.parse::<u16>().unwrap_or(1) <= 1
                && !name.contains("nvr")
                && !name.contains("dvr");
            (types.eq_ignore_ascii_case("inquiry") && !model.is_empty() && is_camera).then(|| {
                let mut identities = Vec::new();
                if (8..=128).contains(&serial.len())
                    && serial
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                {
                    identities.push(format!("sadp:serial:{}", serial.to_ascii_uppercase()));
                }
                let mac: String = mac.chars().filter(|ch| *ch != ':' && *ch != '-').collect();
                if mac.len() == 12
                    && mac.bytes().all(|byte| byte.is_ascii_hexdigit())
                    && mac != "000000000000"
                    && !mac.eq_ignore_ascii_case("ffffffffffff")
                {
                    identities.push(format!("sadp:mac:{}", mac.to_ascii_uppercase()));
                }
                Reply {
                    name: Some(model.chars().take(80).collect()),
                    identities,
                    onvif_address: None,
                }
            })
        }
    }
}

fn onvif_name(scopes: &str) -> Option<String> {
    [
        "onvif://www.onvif.org/name/",
        "onvif://www.onvif.org/hardware/",
    ]
    .into_iter()
    .find_map(|prefix| {
        let value = scopes
            .split_whitespace()
            .find_map(|scope| scope.strip_prefix(prefix))?;
        let name = percent_decode_str(value).decode_utf8().ok()?;
        (!name.trim().is_empty()).then(|| name.trim().chars().take(80).collect())
    })
}

fn merge_results(onvif: Vec<Camera>, sadp: Vec<Camera>) -> Vec<Camera> {
    let mut cameras: BTreeMap<_, _> = onvif
        .into_iter()
        .map(|camera| (camera.address, camera))
        .collect();
    for mut camera in sadp {
        if let Some(existing) = cameras.get_mut(&camera.address) {
            existing.name = existing.name.take().or(camera.name);
            existing.protocols.append(&mut camera.protocols);
            existing.identities.append(&mut camera.identities);
        } else {
            cameras.insert(camera.address, camera);
        }
    }
    cameras.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onvif_requires_a_matching_video_response() {
        let id = Uuid::new_v4();
        let camera_id = Uuid::new_v4();
        let reply = format!(
            r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"
                xmlns:a="http://schemas.xmlsoap.org/ws/2004/08/addressing"
                xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery">
                <s:Header><a:RelatesTo>urn:uuid:{id}</a:RelatesTo></s:Header>
                <s:Body><d:ProbeMatches><d:ProbeMatch>
                    <a:EndpointReference><a:Address>urn:uuid:{camera_id}</a:Address></a:EndpointReference>
                    <d:Types>dn:NetworkVideoTransmitter</d:Types>
                    <d:Scopes>onvif://www.onvif.org/name/C%C3%A1mara%20de%20entrada</d:Scopes>
                    <d:XAddrs>https://camera/onvif/device_service http://camera:8080/device</d:XAddrs>
                </d:ProbeMatch></d:ProbeMatches></s:Body>
            </s:Envelope>"#
        );

        assert_eq!(
            parse_reply(Protocol::Onvif, id, reply.as_bytes()),
            Some(Reply {
                name: Some("Cámara de entrada".into()),
                identities: vec![format!("onvif:{camera_id}")],
                onvif_address: Some("http://camera:8080/device".into()),
            })
        );
        assert_eq!(
            parse_reply(Protocol::Onvif, Uuid::new_v4(), reply.as_bytes()),
            None
        );
        assert_eq!(
            parse_reply(
                Protocol::Onvif,
                id,
                reply
                    .replace("dn:NetworkVideoTransmitter", "a:Device")
                    .as_bytes()
            ),
            None
        );
    }

    #[test]
    fn sadp_reads_the_camera_model_and_rejects_a_recorder() {
        let id = Uuid::new_v4();
        let reply = format!(
            "<ProbeMatch><Uuid>{}</Uuid><Types>inquiry</Types>\
                <DeviceDescription>CS-H8c &amp; cámara</DeviceDescription>\
                <DeviceSN>CS-H8C-TESTCAMERA</DeviceSN><MAC>02:01:02:03:04:05</MAC>\
                <AnalogChannelNum>0</AnalogChannelNum><DigitalChannelNum>1</DigitalChannelNum>\
            </ProbeMatch>\0",
            id.to_string().to_ascii_uppercase()
        );

        assert_eq!(
            parse_reply(Protocol::Sadp, id, reply.as_bytes()),
            Some(Reply {
                name: Some("CS-H8c & cámara".into()),
                identities: vec![
                    "sadp:serial:CS-H8C-TESTCAMERA".into(),
                    "sadp:mac:020102030405".into()
                ],
                onvif_address: None,
            })
        );
        assert_eq!(
            parse_reply(
                Protocol::Sadp,
                id,
                reply
                    .replace("<DigitalChannelNum>1", "<DigitalChannelNum>8")
                    .as_bytes()
            ),
            None
        );
    }

    #[test]
    fn presents_one_camera_when_both_protocols_reply() {
        let address = Ipv4Addr::new(192, 168, 1, 20);
        let cameras = merge_results(
            vec![Camera {
                address,
                name: None,
                protocols: vec![Protocol::Onvif],
                identities: vec!["onvif:test".into()],
                onvif_address: Some("http://camera:8080/onvif/device_service".into()),
            }],
            vec![Camera {
                address,
                name: Some("CS-H8c".into()),
                protocols: vec![Protocol::Sadp],
                identities: vec!["sadp:serial:TESTCAMERA".into()],
                onvif_address: None,
            }],
        );

        assert_eq!(cameras.len(), 1);
        assert_eq!(cameras[0].protocols, vec![Protocol::Onvif, Protocol::Sadp]);
        assert_eq!(cameras[0].name.as_deref(), Some("CS-H8c"));
        assert!(cameras[0].onvif_address.is_some());
        assert_eq!(
            cameras[0].identities,
            vec!["onvif:test", "sadp:serial:TESTCAMERA"]
        );
        assert_eq!(
            serde_json::to_value(&cameras[0]).unwrap(),
            serde_json::json!({
                "address": "192.168.1.20",
                "name": "CS-H8c",
                "protocols": ["ONVIF", "SADP"]
            })
        );
    }
}
