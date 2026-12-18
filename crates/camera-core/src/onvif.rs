use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use quick_xml::{Reader, events::Event};
use reqwest::{Client, Response, StatusCode, header::WWW_AUTHENTICATE};
use serde::{Deserialize, de::DeserializeOwned};
use sha1::{Digest, Sha1};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use url::Url;
use uuid::Uuid;

const DEVICE: &str = "http://www.onvif.org/ver10/device/wsdl";
pub(crate) const MEDIA: &str = "http://www.onvif.org/ver10/media/wsdl";
pub(crate) const PTZ: &str = "http://www.onvif.org/ver20/ptz/wsdl";
const USER: &str = "admin";
const MAX_RESPONSE: usize = 512 * 1024;

pub(crate) struct Onvif {
    client: Client,
    ip: IpAddr,
    password: String,
}

#[derive(Deserialize)]
struct CapabilityBody {
    #[serde(rename = "GetCapabilitiesResponse")]
    response: CapabilitiesResponse,
}

#[derive(Deserialize)]
struct CapabilitiesResponse {
    #[serde(rename = "Capabilities")]
    capabilities: Capabilities,
}

#[derive(Deserialize)]
pub(crate) struct Capabilities {
    #[serde(rename = "Media")]
    pub(crate) media: Option<Service>,
    #[serde(rename = "PTZ")]
    pub(crate) ptz: Option<Service>,
}

#[derive(Deserialize)]
pub(crate) struct Service {
    #[serde(rename = "XAddr")]
    pub(crate) address: String,
}

#[derive(Deserialize)]
pub(crate) struct ProfilesBody {
    #[serde(rename = "GetProfilesResponse")]
    pub(crate) response: ProfilesResponse,
}

#[derive(Deserialize)]
pub(crate) struct ProfilesResponse {
    #[serde(rename = "Profiles", default)]
    pub(crate) profiles: Vec<Profile>,
}

#[derive(Deserialize)]
pub(crate) struct Profile {
    #[serde(rename = "@token")]
    pub(crate) token: String,
    #[serde(rename = "PTZConfiguration")]
    pub(crate) configuration: Option<PtzConfiguration>,
    #[serde(rename = "VideoSourceConfiguration")]
    pub(crate) source: Option<VideoSource>,
    #[serde(rename = "VideoEncoderConfiguration")]
    pub(crate) encoder: Option<VideoEncoder>,
}

#[derive(Deserialize)]
pub(crate) struct PtzConfiguration {
    #[serde(rename = "@token")]
    pub(crate) token: String,
}

#[derive(Deserialize)]
pub(crate) struct VideoSource {
    #[serde(rename = "SourceToken")]
    pub(crate) token: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct VideoEncoder {
    #[serde(rename = "Resolution")]
    resolution: Option<VideoResolution>,
    #[serde(rename = "RateControl")]
    rate: Option<VideoRate>,
}

impl VideoEncoder {
    pub(crate) fn quality(&self) -> (u64, u32) {
        let pixels = self
            .resolution
            .as_ref()
            .map_or(0, |size| u64::from(size.width) * u64::from(size.height));
        let bitrate = self.rate.as_ref().map_or(0, |rate| rate.bitrate);
        (pixels, bitrate)
    }
}

#[derive(Deserialize)]
struct VideoResolution {
    #[serde(rename = "Width", default)]
    width: u32,
    #[serde(rename = "Height", default)]
    height: u32,
}

#[derive(Deserialize)]
struct VideoRate {
    #[serde(rename = "BitrateLimit", default)]
    bitrate: u32,
}

impl Onvif {
    pub(crate) fn new(ip: IpAddr, password: String) -> Result<Self, String> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(3))
            .build()
            .map_err(|_| "No se pudo iniciar el cliente ONVIF.")?;
        Ok(Self {
            client,
            ip,
            password,
        })
    }

    pub(crate) fn device_url(&self, advertised: Option<&str>) -> Url {
        let default = Url::parse(&format!(
            "http://{}/onvif/device_service",
            SocketAddr::new(self.ip, 80)
        ))
        .expect("a socket address is a valid URL host");
        advertised
            .and_then(|url| self.service_url(&default, url).ok())
            .unwrap_or(default)
    }

    pub(crate) fn service_url(&self, device: &Url, advertised: &str) -> Result<Url, String> {
        let mut url = device
            .join(advertised.trim())
            .map_err(|_| "La cámara devolvió una dirección ONVIF inválida.")?;
        if url.scheme() != "http" || !url.username().is_empty() || url.password().is_some() {
            return Err(
                "El servicio ONVIF anunciado requiere un transporte no admitido por esta versión."
                    .into(),
            );
        }
        // Keep the announced port and route, but send credentials only to the selected camera.
        url.set_ip_host(self.ip)
            .map_err(|_| "La dirección de la cámara no es válida.")?;
        url.set_fragment(None);
        Ok(url)
    }

    pub(crate) async fn capabilities(&self, device: &Url) -> Result<Capabilities, String> {
        let body: CapabilityBody = self
            .query(
                device,
                DEVICE,
                "GetCapabilities",
                "<tds:GetCapabilities><tds:Category>All</tds:Category></tds:GetCapabilities>",
            )
            .await?;
        Ok(body.response.capabilities)
    }

    pub(crate) async fn profiles(&self, media: &Url) -> Result<Vec<Profile>, String> {
        let body: ProfilesBody = self
            .query(media, MEDIA, "GetProfiles", "<trt:GetProfiles/>")
            .await?;
        Ok(body.response.profiles)
    }

    pub(crate) async fn query<T: DeserializeOwned>(
        &self,
        url: &Url,
        service: &str,
        operation: &str,
        body: &str,
    ) -> Result<T, String> {
        let xml = self.send(url, service, operation, body).await?;
        decode_body(&xml).map_err(|_| {
            format!("La cámara devolvió una respuesta ONVIF inválida para {operation}.")
        })
    }

    pub(crate) async fn send(
        &self,
        url: &Url,
        service: &str,
        operation: &str,
        body: &str,
    ) -> Result<String, String> {
        let action = format!("{service}/{operation}");
        let content_type = format!("application/soap+xml; charset=utf-8; action=\"{action}\"");
        let token = username_token(&self.password)?;
        let send_error = || format!("No se pudo comunicar con la cámara por ONVIF ({operation}).");

        let mut response = self
            .client
            .post(url.clone())
            .header(reqwest::header::CONTENT_TYPE, &content_type)
            .body(envelope(&token, body))
            .send()
            .await
            .map_err(|_| send_error())?;

        if response.status() == StatusCode::UNAUTHORIZED {
            let challenge = response
                .headers()
                .get_all(WWW_AUTHENTICATE)
                .iter()
                .filter_map(|value| value.to_str().ok())
                .find_map(digest_challenge);
            if let Some(challenge) = challenge {
                let uri = match url.query() {
                    Some(query) => format!("{}?{query}", url.path()),
                    None => url.path().to_string(),
                };
                let nonce = Uuid::new_v4().simple().to_string();
                let authorization =
                    digest_authorization(&challenge, USER, &self.password, &uri, &nonce)?;
                response = self
                    .client
                    .post(url.clone())
                    .header(reqwest::header::CONTENT_TYPE, &content_type)
                    .header(reqwest::header::AUTHORIZATION, authorization)
                    .body(envelope("", body))
                    .send()
                    .await
                    .map_err(|_| send_error())?;
            }
        }

        let status = response.status();
        let xml = read_response(response).await?;
        if status == StatusCode::UNAUTHORIZED
            || status == StatusCode::FORBIDDEN
            || xml.contains("NotAuthorized")
        {
            return Err(
                "La cámara rechazó la autenticación ONVIF. Revisá la contraseña local.".into(),
            );
        }
        if !status.is_success() || is_soap_fault(&xml) {
            return Err(format!(
                "La cámara rechazó el comando ONVIF {operation} (HTTP {}).",
                status.as_u16()
            ));
        }
        Ok(xml)
    }
}

pub(crate) fn decode_body<T: DeserializeOwned>(xml: &str) -> Result<T, quick_xml::DeError> {
    #[derive(Deserialize)]
    struct Envelope<T> {
        #[serde(rename = "Body")]
        body: T,
    }
    quick_xml::de::from_str::<Envelope<T>>(xml).map(|envelope| envelope.body)
}

fn envelope(header: &str, body: &str) -> String {
    format!(
        r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"
        xmlns:tds="{DEVICE}" xmlns:trt="{MEDIA}" xmlns:tptz="{PTZ}"
        xmlns:tt="http://www.onvif.org/ver10/schema">
        <s:Header>{header}</s:Header><s:Body>{body}</s:Body></s:Envelope>"#
    )
}

fn username_token(password: &str) -> Result<String, String> {
    let nonce = Uuid::new_v4();
    let created = OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .map_err(|_| "No se pudo preparar la marca de tiempo ONVIF.")?
        .format(&Rfc3339)
        .map_err(|_| "No se pudo preparar la marca de tiempo ONVIF.")?;
    let mut hash = Sha1::new();
    hash.update(nonce.as_bytes());
    hash.update(created.as_bytes());
    hash.update(password.as_bytes());
    let digest = STANDARD.encode(hash.finalize());
    let nonce = STANDARD.encode(nonce.as_bytes());

    Ok(format!(
        r#"<wsse:Security s:mustUnderstand="1"
        xmlns:wsse="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd"
        xmlns:wsu="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd">
        <wsse:UsernameToken><wsse:Username>{USER}</wsse:Username>
        <wsse:Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{digest}</wsse:Password>
        <wsse:Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{nonce}</wsse:Nonce>
        <wsu:Created>{created}</wsu:Created></wsse:UsernameToken></wsse:Security>"#
    ))
}

async fn read_response(mut response: Response) -> Result<String, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Se interrumpió la respuesta ONVIF.")?
    {
        if chunk.len() > MAX_RESPONSE - bytes.len() {
            return Err("La respuesta ONVIF supera el tamaño esperado.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| "La cámara devolvió texto ONVIF inválido.".into())
}

fn is_soap_fault(xml: &str) -> bool {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag) | Event::Empty(tag)) if tag.local_name().as_ref() == "Fault" => {
                return true;
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

fn digest_challenge(header: &str) -> Option<BTreeMap<String, String>> {
    let (scheme, parameters) = header.trim().split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("Digest") {
        return None;
    }

    let mut quoted = false;
    let mut escaped = false;
    let mut start = 0;
    let mut fields = BTreeMap::new();
    for (index, ch) in parameters
        .char_indices()
        .chain(std::iter::once((parameters.len(), ',')))
    {
        if index == parameters.len() || (ch == ',' && !quoted) {
            if let Some((key, value)) = parameters[start..index].split_once('=') {
                let value = value.trim();
                let value = value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .unwrap_or(value);
                fields.insert(
                    key.trim().to_ascii_lowercase(),
                    value.replace("\\\"", "\"").replace("\\\\", "\\"),
                );
            }
            start = index + 1;
        } else if escaped {
            escaped = false;
        } else if quoted && ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            quoted = !quoted;
        }
    }
    Some(fields)
}

fn digest_authorization(
    fields: &BTreeMap<String, String>,
    user: &str,
    password: &str,
    uri: &str,
    client_nonce: &str,
) -> Result<String, String> {
    let realm = fields
        .get("realm")
        .ok_or("La cámara no indicó su dominio de autenticación ONVIF.")?;
    let nonce = fields
        .get("nonce")
        .ok_or("La cámara no indicó su identificador de autenticación ONVIF.")?;
    let algorithm = fields
        .get("algorithm")
        .map(String::as_str)
        .unwrap_or("MD5")
        .to_ascii_uppercase();
    let hash: fn(&str) -> String = match algorithm.as_str() {
        "MD5" | "MD5-SESS" => |value| hex(&md5::Md5::digest(value.as_bytes())),
        "SHA-256" | "SHA-256-SESS" => |value| hex(&sha2::Sha256::digest(value.as_bytes())),
        _ => {
            return Err(
                "El algoritmo de autenticación ONVIF de esta cámara no es compatible.".into(),
            );
        }
    };
    let mut identity = hash(&format!("{user}:{realm}:{password}"));
    let session = algorithm.ends_with("-SESS");
    if session {
        identity = hash(&format!("{identity}:{nonce}:{client_nonce}"));
    }
    let request = hash(&format!("POST:{uri}"));
    let qop = match fields.get("qop") {
        Some(values)
            if values
                .split(',')
                .any(|value| value.trim().eq_ignore_ascii_case("auth")) =>
        {
            true
        }
        Some(_) => return Err("La cámara no ofrece autenticación ONVIF Digest compatible.".into()),
        None => false,
    };
    let response = if qop {
        hash(&format!(
            "{identity}:{nonce}:00000001:{client_nonce}:auth:{request}"
        ))
    } else {
        hash(&format!("{identity}:{nonce}:{request}"))
    };
    let quote = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
    let mut header = format!(
        "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", response=\"{response}\", algorithm={algorithm}",
        quote(user),
        quote(realm),
        quote(nonce),
        quote(uri)
    );
    if qop {
        header.push_str(&format!(
            ", qop=auth, nc=00000001, cnonce=\"{client_nonce}\""
        ));
    } else if session {
        header.push_str(&format!(", cnonce=\"{client_nonce}\""));
    }
    if let Some(opaque) = fields.get("opaque") {
        header.push_str(&format!(", opaque=\"{}\"", quote(opaque)));
    }
    Ok(header)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 15) as usize] as char);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gets_service_addresses_and_ptz_tokens_from_soap() {
        let capabilities: CapabilityBody = decode_body(
            r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"
                  xmlns:tds="http://www.onvif.org/ver10/device/wsdl"
                  xmlns:tt="http://www.onvif.org/ver10/schema">
                <s:Body><tds:GetCapabilitiesResponse><tds:Capabilities>
                  <tt:Media><tt:XAddr>http://192.0.2.10/onvif/media</tt:XAddr></tt:Media>
                  <tt:PTZ><tt:XAddr>http://192.0.2.10/onvif/ptz</tt:XAddr></tt:PTZ>
                </tds:Capabilities></tds:GetCapabilitiesResponse></s:Body>
              </s:Envelope>"#,
        )
        .unwrap();
        let capabilities = capabilities.response.capabilities;
        assert_eq!(
            capabilities.media.unwrap().address,
            "http://192.0.2.10/onvif/media"
        );
        assert_eq!(
            capabilities.ptz.unwrap().address,
            "http://192.0.2.10/onvif/ptz"
        );

        let profiles: ProfilesBody = decode_body(
            r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"
                  xmlns:trt="http://www.onvif.org/ver10/media/wsdl"
                  xmlns:tt="http://www.onvif.org/ver10/schema">
                <s:Body><trt:GetProfilesResponse>
                  <trt:Profiles token="fixed"><tt:Name>Fixed</tt:Name></trt:Profiles>
                  <trt:Profiles token="main"><tt:PTZConfiguration token="ptz1"/></trt:Profiles>
                </trt:GetProfilesResponse></s:Body>
              </s:Envelope>"#,
        )
        .unwrap();
        let profiles = profiles.response.profiles;
        assert!(profiles[0].configuration.is_none());
        assert_eq!(profiles[1].token, "main");
        assert_eq!(profiles[1].configuration.as_ref().unwrap().token, "ptz1");
    }

    #[test]
    fn uses_the_cameras_ip_and_the_announced_service_route() {
        let client = Onvif::new("192.0.2.10".parse().unwrap(), String::new()).unwrap();
        let device = client.device_url(Some("http://camera.invalid:8080/onvif/device"));
        assert_eq!(device.as_str(), "http://192.0.2.10:8080/onvif/device");
        let url = client.service_url(&device, "ptz_service").unwrap();
        assert_eq!(url.as_str(), "http://192.0.2.10:8080/onvif/ptz_service");
        assert!(
            client
                .service_url(&device, "http://user@camera.invalid/onvif")
                .is_err()
        );
    }

    #[test]
    fn answers_a_digest_challenge_for_the_post_request() {
        let challenge = digest_challenge(
            r#"Digest realm="camera", nonce="srv123", qop="auth,auth-int", opaque="opaque,1""#,
        )
        .unwrap();
        let header = digest_authorization(
            &challenge,
            "admin",
            "demo123",
            "/onvif/ptz_service",
            "client123",
        )
        .unwrap();
        assert!(header.contains(r#"response="5355eac5ea2bd4e96fce7f78d3321dbf""#));
        assert!(header.contains(r#"opaque="opaque,1""#));
        assert!(!header.contains("demo123"));
    }
}
