use std::{net::IpAddr, time::Duration};

use quick_xml::escape::escape;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::onvif::{MEDIA, Onvif, Profile};

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StreamQuality {
    Sub,
    Main,
}

pub struct RtspStream {
    pub url: Url,
    /// The available profile can differ from the requested quality.
    pub quality: StreamQuality,
}

#[derive(Deserialize)]
struct StreamUriBody {
    #[serde(rename = "GetStreamUriResponse")]
    response: StreamUriResponse,
}

#[derive(Deserialize)]
struct StreamUriResponse {
    #[serde(rename = "MediaUri")]
    media_uri: MediaUri,
}

#[derive(Deserialize)]
struct MediaUri {
    #[serde(rename = "Uri")]
    uri: String,
}

/// Request a profile's unicast RTSP URL with ONVIF Media 1 and the `admin` user.
/// Runs inside a Tokio runtime. An absent ONVIF address uses the default device service.
pub async fn resolve_rtsp(
    ip: IpAddr,
    onvif_address: Option<&str>,
    password: &str,
    quality: StreamQuality,
) -> Result<RtspStream, String> {
    tokio::time::timeout(
        DISCOVERY_TIMEOUT,
        lookup(ip, onvif_address, password, quality),
    )
    .await
    .map_err(|_| "Se agotó el tiempo para consultar el flujo ONVIF.")?
}

async fn lookup(
    ip: IpAddr,
    onvif_address: Option<&str>,
    password: &str,
    quality: StreamQuality,
) -> Result<RtspStream, String> {
    let client = Onvif::new(ip, password.to_owned())?;
    let device = client.device_url(onvif_address);
    let services = client.capabilities(&device).await?;
    let media = services
        .media
        .ok_or("La cámara no anunció un servicio de video ONVIF.")?;
    let service = client.service_url(&device, &media.address)?;
    let profiles = client.profiles(&service).await?;
    let (profile, actual_quality) = select_profile(&profiles, quality)
        .ok_or("La cámara no anunció perfiles de video ONVIF.")?;
    let body = stream_uri_request(&profile.token);
    let stream: StreamUriBody = client.query(&service, MEDIA, "GetStreamUri", &body).await?;
    let url = rtsp_url(&stream.response.media_uri.uri, ip)
        .ok_or("La cámara no devolvió una URL RTSP válida.")?;
    Ok(RtspStream {
        url,
        quality: actual_quality,
    })
}

fn select_profile(
    profiles: &[Profile],
    requested: StreamQuality,
) -> Option<(&Profile, StreamQuality)> {
    let mut profiles = profiles
        .iter()
        .filter(|profile| !profile.token.trim().is_empty());
    let video = profiles.clone().filter_map(|profile| {
        profile
            .encoder
            .as_ref()
            .map(|encoder| (profile, encoder.quality()))
    });
    let Some((main, main_quality)) = video.clone().rev().max_by_key(|(_, quality)| *quality) else {
        return profiles
            .next()
            .map(|profile| (profile, StreamQuality::Main));
    };

    if requested == StreamQuality::Sub {
        let source = main
            .source
            .as_ref()
            .and_then(|source| source.token.as_deref());
        let sub = video
            .filter(|(profile, quality)| {
                profile.token != main.token
                    && *quality < main_quality
                    && source.is_none_or(|token| {
                        profile
                            .source
                            .as_ref()
                            .and_then(|source| source.token.as_deref())
                            == Some(token)
                    })
            })
            .min_by_key(|(_, quality)| *quality);
        if let Some((profile, _)) = sub {
            return Some((profile, StreamQuality::Sub));
        }
    }
    Some((main, StreamQuality::Main))
}

fn stream_uri_request(token: &str) -> String {
    format!(
        "<trt:GetStreamUri><trt:StreamSetup><tt:Stream>RTP-Unicast</tt:Stream>\
         <tt:Transport><tt:Protocol>RTSP</tt:Protocol></tt:Transport></trt:StreamSetup>\
         <trt:ProfileToken>{}</trt:ProfileToken></trt:GetStreamUri>",
        escape(token)
    )
}

fn rtsp_url(advertised: &str, ip: IpAddr) -> Option<Url> {
    let mut url = Url::parse(advertised.trim()).ok()?;
    if url.scheme() != "rtsp" || !url.has_host() || url.port() == Some(0) {
        return None;
    }
    // Keep the stream path and port while using the selected camera and separate credentials.
    url.set_ip_host(ip).ok()?;
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_port(Some(url.port().unwrap_or(554))).ok()?;
    url.set_fragment(None);
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onvif::{ProfilesBody, decode_body};

    #[test]
    fn selects_profiles_by_video_quality_for_the_same_source() {
        let profiles: ProfilesBody = decode_body(r#"
            <s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"
              xmlns:trt="http://www.onvif.org/ver10/media/wsdl"
              xmlns:tt="http://www.onvif.org/ver10/schema">
              <s:Body><trt:GetProfilesResponse>
                <trt:Profiles token="sub">
                  <tt:VideoSourceConfiguration><tt:SourceToken>front</tt:SourceToken></tt:VideoSourceConfiguration>
                  <tt:VideoEncoderConfiguration><tt:Resolution><tt:Width>640</tt:Width><tt:Height>360</tt:Height></tt:Resolution></tt:VideoEncoderConfiguration>
                </trt:Profiles>
                <trt:Profiles token="main">
                  <tt:VideoSourceConfiguration><tt:SourceToken>front</tt:SourceToken></tt:VideoSourceConfiguration>
                  <tt:VideoEncoderConfiguration><tt:Resolution><tt:Width>1920</tt:Width><tt:Height>1080</tt:Height></tt:Resolution></tt:VideoEncoderConfiguration>
                </trt:Profiles>
                <trt:Profiles token="other">
                  <tt:VideoSourceConfiguration><tt:SourceToken>back</tt:SourceToken></tt:VideoSourceConfiguration>
                  <tt:VideoEncoderConfiguration><tt:Resolution><tt:Width>320</tt:Width><tt:Height>240</tt:Height></tt:Resolution></tt:VideoEncoderConfiguration>
                </trt:Profiles>
              </trt:GetProfilesResponse></s:Body>
            </s:Envelope>"#).unwrap();
        let profiles = profiles.response.profiles;
        let (main, quality) = select_profile(&profiles, StreamQuality::Main).unwrap();
        assert_eq!(
            (main.token.as_str(), quality),
            ("main", StreamQuality::Main)
        );
        let (sub, quality) = select_profile(&profiles, StreamQuality::Sub).unwrap();
        assert_eq!((sub.token.as_str(), quality), ("sub", StreamQuality::Sub));
        let (only, quality) = select_profile(&profiles[1..], StreamQuality::Sub).unwrap();
        assert_eq!(
            (only.token.as_str(), quality),
            ("main", StreamQuality::Main)
        );
    }

    #[test]
    fn reads_the_stream_uri_and_keeps_its_path_port_and_query() {
        let stream: StreamUriBody = decode_body(r#"
            <s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"
              xmlns:trt="http://www.onvif.org/ver10/media/wsdl"
              xmlns:tt="http://www.onvif.org/ver10/schema">
              <s:Body><trt:GetStreamUriResponse><trt:MediaUri>
                <tt:Uri>rtsp://user:demo@camera.invalid:8554/Streaming/Channels/101?one=1&amp;two=2</tt:Uri>
              </trt:MediaUri></trt:GetStreamUriResponse></s:Body>
            </s:Envelope>"#).unwrap();
        let ip = "192.0.2.10".parse().unwrap();
        let url = rtsp_url(&stream.response.media_uri.uri, ip).unwrap();
        assert_eq!(
            url.as_str(),
            "rtsp://192.0.2.10:8554/Streaming/Channels/101?one=1&two=2"
        );
        assert!(rtsp_url("http://camera.invalid/video", ip).is_none());
        let body = stream_uri_request("profile&main");
        assert!(body.contains("<tt:Stream>RTP-Unicast</tt:Stream>"));
        assert!(body.contains("<tt:Protocol>RTSP</tt:Protocol>"));
        assert!(body.contains("<trt:ProfileToken>profile&amp;main</trt:ProfileToken>"));
    }

    #[test]
    fn fills_in_the_default_rtsp_port() {
        let ip = "192.0.2.10".parse().unwrap();
        let url = rtsp_url("rtsp://camera.invalid/live", ip).unwrap();
        assert_eq!(url.as_str(), "rtsp://192.0.2.10:554/live");
    }
}
