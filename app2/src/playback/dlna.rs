mod discovery;
mod relay;
#[cfg(test)]
pub(super) mod tests;

use std::{
    net::SocketAddrV4,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use roxmltree::Document;

pub(super) use discovery::discover;
#[cfg(test)]
use discovery::discover_on;
use relay::Relay;
use ureq::{
    Body, SendBody,
    http::{Request, Response},
    middleware::MiddlewareNext,
};
use url::Url;

const XML_LIMIT: u64 = 128 * 1024;
const SEEK_READY_TIMEOUT: Duration = Duration::from_secs(2);
const SEEK_READY_INTERVAL: Duration = Duration::from_millis(100);
const STOP_READY_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub(super) struct Renderer {
    pub id: String,
    pub label: String,
    peer: SocketAddrV4,
    transport: Service,
    rendering: Option<Service>,
}

#[derive(Clone, Debug)]
struct Service {
    kind: String,
    control: Url,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RemoteState {
    Playing,
    Paused,
    Buffering,
    Stopped,
}

pub(super) struct Snapshot {
    pub position: f64,
    pub duration: Option<f64>,
    pub seekable: bool,
    pub state: RemoteState,
}

struct PositionReport {
    current_track: bool,
    position: Option<f64>,
    duration: Option<f64>,
}

pub(super) struct Session {
    agent: ureq::Agent,
    renderer: Renderer,
    relay: Relay,
    last_position: AtomicU64,
    parked: AtomicBool,
    owns_track: AtomicBool,
}

pub(super) struct StartFailure {
    pub error: String,
    pub session: Option<Box<Session>>,
}

impl std::fmt::Debug for StartFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StartFailure")
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl From<String> for StartFailure {
    fn from(error: String) -> Self {
        Self {
            error,
            session: None,
        }
    }
}

impl Renderer {
    pub(super) fn supports_volume(&self) -> bool {
        self.rendering.is_some()
    }

    pub(super) fn start(
        &self,
        path: &Path,
        title: &str,
        position: f64,
        paused: bool,
    ) -> Result<Session, StartFailure> {
        let mime = audio_mime(path).ok_or_else(|| crate::tr!("dlna.file-format").to_owned())?;
        let session = Session {
            agent: lan_agent(Duration::from_secs(2)),
            renderer: self.clone(),
            relay: Relay::open(self.peer, path, mime)?,
            last_position: AtomicU64::new(position.max(0.0).to_bits()),
            parked: AtomicBool::new(paused),
            owns_track: AtomicBool::new(true),
        };
        if paused
            && matches!(
                session.transport_state(false)?,
                RemoteState::Playing | RemoteState::Buffering
            )
        {
            return Err(crate::tr!("dlna.already-playing").to_owned().into());
        }
        let metadata = didl(title, &session.relay.url, mime);
        let result = session
            .transport(
                "SetAVTransportURI",
                &[
                    ("CurrentURI", &session.relay.url),
                    ("CurrentURIMetaData", &metadata),
                ],
            )
            .and_then(|_| {
                if position >= 1.0 {
                    session.seek(position)
                } else {
                    Ok(())
                }
            })
            .and_then(|()| if paused { Ok(()) } else { session.pause(false) });
        if let Err(error) = result {
            return Err(StartFailure {
                error,
                session: Some(Box::new(session)),
            });
        }
        Ok(session)
    }
}

impl Session {
    pub(super) fn revoke_relay(&self) {
        self.relay.close();
    }

    pub(super) fn pause(&self, paused: bool) -> Result<(), String> {
        if paused {
            if !self.parked.load(Ordering::Acquire) {
                self.transport("Pause", &[])?;
            }
        } else {
            self.transport("Play", &[("Speed", "1")])?;
            self.parked.store(false, Ordering::Release);
        }
        Ok(())
    }

    pub(super) fn seek(&self, seconds: f64) -> Result<(), String> {
        if !seconds.is_finite() || !(0.0..=9_999_999.0).contains(&seconds) {
            return Err(crate::tr!("dlna.position-unavailable").into());
        }
        let whole = seconds as u64;
        let target = format!(
            "{:02}:{:02}:{:02}",
            whole / 3600,
            whole / 60 % 60,
            whole % 60
        );
        self.transport("Seek", &[("Unit", "REL_TIME"), ("Target", &target)])?;
        self.wait_for_seek()
    }

    pub(super) fn set_volume(&self, volume: u32) -> Result<(), String> {
        let service = self
            .renderer
            .rendering
            .as_ref()
            .ok_or(crate::tr!("dlna.volume-unsupported"))?;
        service.action(
            &self.agent,
            "SetVolume",
            &[
                ("Channel", "Master"),
                ("DesiredVolume", &volume.min(100).to_string()),
            ],
        )?;
        Ok(())
    }

    pub(super) fn stop(&self) -> Result<(), String> {
        if self.still_owns_transport()? {
            let stopped = self.transport("Stop", &[]);
            let deadline = Instant::now() + STOP_READY_TIMEOUT;
            while self.still_owns_transport()? {
                if let Err(error) = &stopped {
                    return Err(error.clone());
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(crate::tr!("dlna.stop-unconfirmed").into());
                }
                thread::sleep(remaining.min(SEEK_READY_INTERVAL));
            }
        }
        self.owns_track.store(false, Ordering::Release);
        Ok(())
    }

    fn still_owns_transport(&self) -> Result<bool, String> {
        if !self.owns_track.load(Ordering::Acquire)
            || self.transport_state(false)? == RemoteState::Stopped
        {
            return Ok(false);
        }
        match self.position_info() {
            Ok(report) if report.current_track => Ok(true),
            Ok(_) => Err(crate::tr!("dlna.track-unconfirmed").into()),
            Err(error) if self.owns_track.load(Ordering::Acquire) => Err(error),
            Err(_) => Ok(false),
        }
    }

    fn wait_for_seek(&self) -> Result<(), String> {
        let deadline = Instant::now() + SEEK_READY_TIMEOUT;
        while self.transport_state(false)? == RemoteState::Buffering {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(crate::tr!("dlna.seek-unconfirmed").into());
            }
            thread::sleep(remaining.min(SEEK_READY_INTERVAL));
        }
        Ok(())
    }

    fn transport_state(&self, present_parked_as_paused: bool) -> Result<RemoteState, String> {
        let transport = self.transport("GetTransportInfo", &[])?;
        let transport =
            Document::parse(&transport).map_err(|_| crate::tr!("dlna.invalid-response"))?;
        if element_value(&transport, "CurrentTransportStatus") == Some("ERROR_OCCURRED") {
            return Err(crate::tr!("dlna.file-playback-failed").into());
        }
        match element_value(&transport, "CurrentTransportState") {
            Some("PLAYING") => Ok(RemoteState::Playing),
            Some("PAUSED_PLAYBACK") => Ok(RemoteState::Paused),
            Some("TRANSITIONING") => Ok(RemoteState::Buffering),
            Some("STOPPED") if present_parked_as_paused && self.parked.load(Ordering::Acquire) => {
                Ok(RemoteState::Paused)
            }
            Some("STOPPED" | "NO_MEDIA_PRESENT") => Ok(RemoteState::Stopped),
            _ => Err(crate::tr!("dlna.playback-unconfirmed").into()),
        }
    }

    fn position_info(&self) -> Result<PositionReport, String> {
        let position = self.transport("GetPositionInfo", &[])?;
        let position =
            Document::parse(&position).map_err(|_| crate::tr!("dlna.invalid-position"))?;
        let track_uri = element_value(&position, "TrackURI")
            .filter(|uri| !matches!(*uri, "" | "NOT_IMPLEMENTED"));
        if track_uri.is_some_and(|uri| uri != self.relay.url) {
            self.owns_track.store(false, Ordering::Release);
            return Err(crate::tr!("dlna.track-changed").into());
        }
        Ok(PositionReport {
            current_track: track_uri.is_some(),
            position: element_value(&position, "RelTime").and_then(parse_time),
            duration: element_value(&position, "TrackDuration")
                .and_then(parse_time)
                .filter(|&value| value > 0.0),
        })
    }

    pub(super) fn poll(&self) -> Result<Snapshot, String> {
        let state = self.transport_state(true)?;
        let report = self.position_info()?;
        if let Some(value) = report.position {
            self.last_position.store(value.to_bits(), Ordering::Release);
        }
        let seekable = self
            .transport("GetCurrentTransportActions", &[])
            .ok()
            .is_some_and(|response| {
                Document::parse(&response).is_ok_and(|document| {
                    element_value(&document, "Actions").is_some_and(|actions| {
                        actions
                            .split(',')
                            .any(|action| action.trim().eq_ignore_ascii_case("Seek"))
                    })
                })
            });
        Ok(Snapshot {
            position: f64::from_bits(self.last_position.load(Ordering::Acquire)),
            duration: report.duration,
            seekable,
            state,
        })
    }

    fn transport(&self, action: &str, values: &[(&str, &str)]) -> Result<String, String> {
        self.renderer.transport.action(&self.agent, action, values)
    }
}

impl Service {
    fn action(
        &self,
        agent: &ureq::Agent,
        action: &str,
        values: &[(&str, &str)],
    ) -> Result<String, String> {
        use std::fmt::Write as _;

        let kind = &self.kind;
        let mut body = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{kind}\"><InstanceID>0</InstanceID>"
        );
        for (name, value) in values {
            let _ = write!(body, "<{name}>{}</{name}>", xml_escape(value));
        }
        let _ = write!(body, "</u:{action}></s:Body></s:Envelope>");
        let mut response = agent
            .post(self.control.as_str())
            .header("Content-Type", "text/xml; charset=utf-8")
            .header("SOAPAction", format!("\"{kind}#{action}\""))
            .send(body.as_str())
            .map_err(|_| crate::tr!("dlna.device-no-response"))?;
        if !response.status().is_success() {
            return Err(crate::tr!("dlna.command-rejected").into());
        }
        response
            .body_mut()
            .with_config()
            .limit(XML_LIMIT)
            .read_to_string()
            .map_err(|_| crate::tr!("dlna.response-unreadable").into())
    }
}

fn element_value<'a>(document: &'a Document<'_>, name: &str) -> Option<&'a str> {
    document
        .descendants()
        .find(|node| node.has_tag_name(name))?
        .text()
        .map(str::trim)
}

fn lan_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .middleware(renderer_request)
        .build()
        .into()
}

fn renderer_request(
    request: Request<SendBody>,
    next: MiddlewareNext<'_>,
) -> Result<Response<Body>, ureq::Error> {
    crate::telemetry::diagnostics::observe(
        request,
        next,
        crate::telemetry::diagnostics::caller("dlna", "ureq_lan", "renderer_request"),
    )
}

fn parse_time(value: &str) -> Option<f64> {
    let mut parts = value.split(':');
    let hours: u32 = parts.next()?.parse().ok()?;
    let minutes: u32 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    (parts.next().is_none() && minutes < 60 && (0.0..60.0).contains(&seconds))
        .then_some(f64::from(hours) * 3600.0 + f64::from(minutes) * 60.0 + seconds)
}

fn audio_mime(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mp3" => Some("audio/mpeg"),
        "flac" => Some("audio/flac"),
        "wav" | "wave" => Some("audio/wav"),
        "m4a" | "mp4" => Some("audio/mp4"),
        "aac" => Some("audio/aac"),
        "ogg" | "oga" | "opus" => Some("audio/ogg"),
        _ => None,
    }
}

fn didl(title: &str, url: &str, mime: &str) -> String {
    let title = xml_escape(title);
    let url = xml_escape(url);
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\"><item id=\"audio\" parentID=\"0\" restricted=\"1\"><dc:title>{title}</dc:title><upnp:class>object.item.audioItem.musicTrack</upnp:class><res protocolInfo=\"http-get:*:{mime}:*\">{url}</res></item></DIDL-Lite>"
    )
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
