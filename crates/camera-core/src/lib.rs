//! Local IP camera discovery, ONVIF control, and RTSP video.

mod discovery;
#[cfg(feature = "gstreamer")]
pub mod gstreamer;
mod media;
mod onvif;
mod ptz;

pub use discovery::{Camera, Protocol, discover_on_lan};
pub use media::{RtspStream, StreamLocation, StreamQuality, resolve_rtsp};
pub use ptz::{Direction, PtzCamera};
