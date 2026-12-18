//! Local IP camera discovery and ONVIF media and PTZ requests.

mod discovery;
mod media;
mod onvif;
mod ptz;

pub use discovery::{Camera, Protocol, discover_on_lan};
pub use media::{RtspStream, StreamQuality, resolve_rtsp};
pub use ptz::{Direction, PtzCamera};
