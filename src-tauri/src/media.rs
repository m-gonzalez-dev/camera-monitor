use std::net::SocketAddr;

use camera_core::{RtspStream, StreamQuality, resolve_rtsp};
use url::Url;

use crate::profiles::CameraAccess;

pub(crate) struct StreamLocation {
    pub(crate) url: Url,
    pub(crate) quality: StreamQuality,
    pub(crate) can_try_legacy: bool,
}

impl StreamLocation {
    pub(crate) fn legacy(endpoint: SocketAddr, quality: StreamQuality) -> Self {
        let path = match quality {
            StreamQuality::Sub => "/h264/ch1/sub/av_stream",
            StreamQuality::Main => "/h264/ch1/main/av_stream",
        };
        let url = Url::parse(&format!("rtsp://{endpoint}{path}"))
            .expect("a socket address and the H8c path form a valid RTSP URL");
        Self {
            url,
            quality,
            can_try_legacy: false,
        }
    }

    fn from_onvif(stream: RtspStream, endpoint: SocketAddr) -> Self {
        let can_try_legacy = stream.url != Self::legacy(endpoint, stream.quality).url;
        Self {
            url: stream.url,
            quality: stream.quality,
            can_try_legacy,
        }
    }
}

pub(crate) async fn resolve(
    access: &CameraAccess,
    quality: StreamQuality,
    legacy_only: bool,
) -> StreamLocation {
    if !legacy_only
        && let Ok(stream) = resolve_rtsp(
            access.endpoint.ip(),
            access.onvif_address.as_deref(),
            &access.password,
            quality,
        )
        .await
    {
        return StreamLocation::from_onvif(stream, access.endpoint);
    }
    StreamLocation::legacy(access.endpoint, quality)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avoids_retrying_the_same_h8c_route() {
        let endpoint: SocketAddr = "192.0.2.10:554".parse().unwrap();
        let onvif = StreamLocation::from_onvif(
            RtspStream {
                url: Url::parse("rtsp://192.0.2.10:554/h264/ch1/main/av_stream").unwrap(),
                quality: StreamQuality::Main,
            },
            endpoint,
        );
        assert!(!onvif.can_try_legacy);
        let legacy = StreamLocation::legacy(endpoint, StreamQuality::Sub);
        assert_eq!(
            legacy.url.as_str(),
            "rtsp://192.0.2.10:554/h264/ch1/sub/av_stream"
        );
    }
}
