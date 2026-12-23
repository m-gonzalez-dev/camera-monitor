//! Linux RTSP playback and snapshots through Python GObject and GStreamer.
//! Camera credentials are passed to the subprocess over stdin.

use std::{
    fmt,
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;
use url::Url;

use crate::{RtspStream, StreamQuality};

const SCRIPT: &str = include_str!("gstreamer.py");
const FRAME_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Serialize)]
struct MediaRequest<'a> {
    location: &'a str,
    password: &'a str,
    latency_ms: Option<u32>,
}

fn start(mode: &str, request: &MediaRequest<'_>, timeout: Option<&str>) -> Result<Child, String> {
    let mut command = if let Some(seconds) = timeout {
        let mut command = Command::new("timeout");
        command.args([seconds, "/usr/bin/python3"]);
        command
    } else {
        Command::new("/usr/bin/python3")
    };

    let mut child = command
        .args(["-I", "-c", SCRIPT, mode])
        .env_remove("GST_DEBUG")
        .env_remove("GST_DEBUG_FILE")
        .env_remove("GST_DEBUG_DUMP_DOT_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("No se pudo iniciar el servicio local: {error}"))?;

    let sent = child.stdin.take().is_some_and(|mut pipe| {
        serde_json::to_writer(&mut pipe, request).is_ok() && pipe.flush().is_ok()
    });
    if !sent {
        let _ = child.kill();
        let _ = child.wait();
        return Err("No se pudo enviar la solicitud al servicio local.".into());
    }
    Ok(child)
}

/// Capture a complete JPEG using the camera's `admin` account. The decoder has a 20-second timeout.
pub fn capture_jpeg(url: &Url, password: &str) -> Result<Vec<u8>, String> {
    let request = MediaRequest {
        location: url.as_str(),
        password,
        latency_ms: None,
    };
    let output = start("snapshot", &request, Some("20s"))?
        .wait_with_output()
        .map_err(|error| format!("Se interrumpió la captura: {error}"))?;

    let complete =
        output.stdout.starts_with(&[0xff, 0xd8]) && output.stdout.ends_with(&[0xff, 0xd9]);
    if !complete {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "GStreamer: {}. Recibió {} bytes. {}",
            output.status,
            output.stdout.len(),
            detail.trim()
        ));
    }
    Ok(output.stdout)
}

/// A stream failure and whether reopening the stream may recover it.
#[derive(Clone, Debug)]
pub struct StreamError {
    pub message: String,
    pub retryable: bool,
}

impl StreamError {
    fn stop(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }

    fn retry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }
}

impl fmt::Display for StreamError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for StreamError {}

#[derive(Default)]
struct Frames {
    latest: Option<Vec<u8>>,
    last_received: Option<Instant>,
    error: Option<StreamError>,
}

/// A running RTSP stream that keeps the most recent decoded JPEG.
pub struct LiveStream {
    started_at: Instant,
    startup_timeout: Duration,
    process: Child,
    frames: Arc<Mutex<Frames>>,
}

impl Drop for LiveStream {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl LiveStream {
    /// Start decoding an RTSP stream as `admin`. Dropping the stream stops the decoder.
    pub fn start(stream: &RtspStream, password: &str) -> Result<Self, StreamError> {
        let (latency, startup_timeout) = match stream.quality {
            StreamQuality::Sub => (800, Duration::from_secs(8)),
            StreamQuality::Main => (1500, Duration::from_secs(12)),
        };
        let request = MediaRequest {
            location: stream.url.as_str(),
            password,
            latency_ms: Some(latency),
        };
        let process = start("live", &request, None).map_err(StreamError::stop)?;

        let mut session = Self {
            started_at: Instant::now(),
            startup_timeout,
            process,
            frames: Arc::default(),
        };
        let stdout = session
            .process
            .stdout
            .take()
            .ok_or_else(|| StreamError::stop("No se pudo abrir la salida de video."))?;
        let stderr = session
            .process
            .stderr
            .take()
            .ok_or_else(|| StreamError::stop("No se pudo abrir la salida de errores."))?;
        let frames = Arc::clone(&session.frames);
        thread::Builder::new()
            .name("camera-video".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let error = loop {
                    match read_jpeg_frame(&mut reader) {
                        Ok(Some(jpeg)) => {
                            let mut frames = frames.lock().unwrap();
                            frames.latest = Some(jpeg);
                            frames.last_received = Some(Instant::now());
                        }
                        Ok(None) => break "La transmisión se cerró.".into(),
                        Err(error) => break format!("No se pudo leer la transmisión: {error}"),
                    }
                };

                let mut frames = frames.lock().unwrap();
                frames
                    .error
                    .get_or_insert_with(|| StreamError::retry(error));
            })
            .map_err(|error| {
                StreamError::stop(format!("No se pudo iniciar la lectura de video: {error}"))
            })?;

        // Drain stderr so GStreamer keeps sending frames, without exposing its arguments.
        let frames = Arc::clone(&session.frames);
        thread::Builder::new()
            .name("camera-errors".into())
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if line.contains("Unauthorized (401)") {
                        frames.lock().unwrap().error = Some(StreamError::stop(
                            "La cámara rechazó la contraseña local (401).",
                        ));
                    } else if line.contains("not-negotiated") {
                        frames.lock().unwrap().error = Some(StreamError::retry(
                            "GStreamer no pudo conectar el flujo con el decodificador.",
                        ));
                    } else if line.contains("Not Found (404)") {
                        frames.lock().unwrap().error =
                            Some(StreamError::retry("La cámara no ofrece ese flujo (404)."));
                    } else if line.contains("No se pudo usar el servicio multimedia") {
                        frames.lock().unwrap().error = Some(StreamError::stop(
                            "GStreamer no está disponible en este equipo.",
                        ));
                    }
                }
            })
            .map_err(|error| {
                StreamError::stop(format!("No se pudo leer el estado de GStreamer: {error}"))
            })?;

        Ok(session)
    }

    /// Take the latest decoded JPEG, or return `None` if no new frame is ready.
    pub fn read_frame(&self) -> Result<Option<Vec<u8>>, StreamError> {
        let mut frames = self
            .frames
            .lock()
            .map_err(|error| StreamError::stop(error.to_string()))?;
        if let Some(jpeg) = frames.latest.take() {
            return Ok(Some(jpeg));
        }
        if let Some(error) = &frames.error {
            return Err(error.clone());
        }
        if let Some(last_received) = frames.last_received {
            if last_received.elapsed() >= FRAME_TIMEOUT {
                return Err(StreamError::retry("La cámara dejó de enviar fotogramas."));
            }
        } else if self.started_at.elapsed() >= self.startup_timeout {
            return Err(StreamError::retry(
                "La cámara no entregó el primer fotograma.",
            ));
        }
        Ok(None)
    }
}

fn read_jpeg_frame(reader: &mut impl BufRead) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::{Error, ErrorKind};

    let mut line = String::new();

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line.trim_end() == "--frame--" {
            return Ok(None);
        }
        if line.trim_end() == "--frame" {
            break;
        }
    }

    let mut length = None;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "Encabezado incompleto",
            ));
        }

        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }

    let length = length
        .filter(|size| (1..=8 * 1024 * 1024).contains(size))
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "Tamaño de JPEG inválido"))?;

    let mut jpeg = vec![0; length];
    reader.read_exact(&mut jpeg)?;
    Ok(Some(jpeg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_the_jpeg_bytes_between_multipart_headers() {
        let mut stream = &b"--frame\r\nContent-Type: image/jpeg\r\nContent-Length: 5\r\n\r\n\xff\xd8\x0a\xff\xd9\r\n--frame--\r\n"[..];
        assert_eq!(
            read_jpeg_frame(&mut stream).unwrap().as_deref(),
            Some(&b"\xff\xd8\x0a\xff\xd9"[..])
        );
        assert!(read_jpeg_frame(&mut stream).unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn dropping_one_stream_leaves_the_other_decoder_and_frame_available() {
        let stream = |frame| LiveStream {
            started_at: Instant::now(),
            startup_timeout: FRAME_TIMEOUT,
            process: Command::new("sleep").arg("10").spawn().unwrap(),
            frames: Arc::new(Mutex::new(Frames {
                latest: Some(vec![frame]),
                ..Default::default()
            })),
        };
        let first = stream(1);
        let mut second = stream(2);

        drop(first);
        assert_eq!(second.read_frame().unwrap(), Some(vec![2]));
        assert!(second.process.try_wait().unwrap().is_none());
    }
}
