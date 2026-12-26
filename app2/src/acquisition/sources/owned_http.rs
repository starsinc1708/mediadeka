use std::{
    fs::File,
    io::{Read, Seek, Write},
    net::Ipv4Addr,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use ureq::Agent;
use url::{Host, Url};

use crate::acquisition::{decode_hash, digest, err, hex, quality::ContentVersion};

use super::{DeclaredAudioFormat, SavedCatalog, SourceCatalog, registry};

const RECEIPT_PREFIX: &[u8] = b"\xffMDHTTP\x01";
const MAX_GRANT_BYTES: usize = 16 * 1024;
const MAX_AUDIO_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Transport {
    OwnedHttp,
    OwnedHttps,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::acquisition) struct Grant {
    schema: u16,
    transport: Transport,
    pub(in crate::acquisition) owner: String,
    pub(in crate::acquisition) grant_id: String,
    pub(in crate::acquisition) reference: String,
    epoch: i64,
    download: bool,
    valid_from_unix: u64,
    expires_unix: u64,
    pub(in crate::acquisition) recording: String,
    pub(in crate::acquisition) title: String,
    pub(in crate::acquisition) artist: String,
    pub(in crate::acquisition) album: Option<String>,
    pub(in crate::acquisition) year: Option<u16>,
    pub(in crate::acquisition) edition: String,
    pub(in crate::acquisition) version: ContentVersion,
    pub(in crate::acquisition) format: Option<DeclaredAudioFormat>,
    pub(in crate::acquisition) bytes: u64,
    pub(in crate::acquisition) sha256: String,
    pub(in crate::acquisition) url: String,
}

pub(in crate::acquisition) struct Reviewed {
    pub(in crate::acquisition) grant: Grant,
    pub(in crate::acquisition) pin: String,
    document: Vec<u8>,
    endpoint: Url,
}

impl Reviewed {
    pub(in crate::acquisition) fn identify(bytes: &[u8]) -> bool {
        #[derive(Deserialize)]
        struct Header {
            transport: Option<Transport>,
        }
        serde_json::from_slice::<Header>(bytes).is_ok_and(|value| value.transport.is_some())
    }

    pub(in crate::acquisition) fn parse(document: Vec<u8>) -> Result<Self, String> {
        if document.len() > MAX_GRANT_BYTES {
            return Err("The HTTP grant exceeds its size limit".into());
        }
        let grant: Grant =
            serde_json::from_slice(&document).map_err(|_| "Invalid HTTP original grant")?;
        let endpoint = Url::parse(&grant.url).map_err(|_| "Invalid HTTP original URL")?;
        if endpoint.as_str() != grant.url {
            return Err("Supply the exact canonical URL of the original".into());
        }
        match grant.transport {
            Transport::OwnedHttps => {
                super::NetworkCatalogEndpoint::parse(&grant.url)?;
            }
            Transport::OwnedHttp => {
                if endpoint.scheme() != "http"
                    || !matches!(endpoint.host(), Some(Host::Ipv4(ip)) if ip == Ipv4Addr::LOCALHOST)
                    || endpoint
                        .port_or_known_default()
                        .is_none_or(|port| port == 0)
                    || !endpoint.username().is_empty()
                    || endpoint.password().is_some()
                    || endpoint.query().is_some()
                    || endpoint.fragment().is_some()
                {
                    return Err(
                        "Use an exact 127.0.0.1 HTTP URL without credentials or URL parameters"
                            .into(),
                    );
                }
            }
        }
        if grant.schema != 1
            || grant.epoch <= 0
            || grant.expires_unix <= grant.valid_from_unix
            || !(1..=MAX_AUDIO_BYTES).contains(&grant.bytes)
            || !crate::acquisition::valid_receipt_source_id(grant.grant_id.as_bytes())
            || !valid_text(&grant.owner, 96)
            || !valid_text(&grant.reference, 1024)
            || !valid_text(&grant.recording, 256)
            || !valid_text(&grant.title, 512)
            || !valid_text(&grant.artist, 512)
            || grant
                .album
                .as_ref()
                .is_some_and(|album| !valid_text(album, 512))
            || grant.year.is_some_and(|year| !(1..=9999).contains(&year))
            || !valid_text(&grant.edition, 512)
        {
            return Err("The HTTP grant has invalid identity, validity or media evidence".into());
        }
        decode_hash::<32>(&grant.sha256)?;
        let pin = hex(&digest(&document));
        Ok(Self {
            grant,
            pin,
            document,
            endpoint,
        })
    }

    pub(in crate::acquisition) fn read(path: &Path) -> Result<Self, String> {
        Self::parse(SourceCatalog::read_local_bytes(path)?)
    }

    pub(in crate::acquisition) fn from_receipt(packet: &[u8]) -> Result<Option<Self>, String> {
        packet
            .strip_prefix(RECEIPT_PREFIX)
            .map(|bytes| Self::parse(bytes.to_vec()))
            .transpose()
    }

    pub(in crate::acquisition) fn receipt(&self) -> Vec<u8> {
        [RECEIPT_PREFIX, self.document.as_slice()].concat()
    }

    pub(in crate::acquisition) fn delivery_id(&self) -> [u8; 20] {
        let hash = digest(&self.receipt());
        let mut id = [0; 20];
        id.copy_from_slice(&hash[..20]);
        id
    }

    pub(in crate::acquisition) fn check_grant(&self) -> Result<(), String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "Cannot check HTTP rights without a valid local clock")?
            .as_secs();
        if !self.grant.download {
            return Err("The HTTP original does not have confirmed download rights".into());
        }
        if !(self.grant.valid_from_unix..self.grant.expires_unix).contains(&now) {
            return Err("The HTTP original grant is not currently valid".into());
        }
        Ok(())
    }

    pub(in crate::acquisition) fn register(
        &self,
        profile: &Path,
        trusted_pin: &str,
    ) -> Result<SavedCatalog, String> {
        if !self.pin.eq_ignore_ascii_case(trusted_pin.trim()) {
            return Err("The HTTP grant does not match the independently approved SHA-256".into());
        }
        self.check_grant()?;
        let mut db =
            registry::connect(profile, true)?.ok_or("Cannot create the source registry")?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        registry::upgrade_owned_http(&tx)?;
        let previous: Option<(i64, String, Option<i64>)> = tx
            .query_row(
                "SELECT epoch, pin, length(manifest) FROM owned_http_grants
                 WHERE owner = ?1 AND grant_id = ?2",
                params![self.grant.owner, self.grant.grant_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(err)?;
        match previous {
            Some((epoch, pin, Some(_))) if epoch == self.grant.epoch && pin == self.pin => {}
            Some((epoch, _, _)) if epoch >= self.grant.epoch => {
                return Err(
                    "The HTTP grant was revoked, superseded or changed without a new epoch".into(),
                );
            }
            previous => {
                let old_size = previous.as_ref().and_then(|(_, _, bytes)| *bytes);
                registry::check_budget(
                    &tx,
                    i64::from(previous.is_none()),
                    i64::from(old_size.is_none()),
                    self.document.len() as i64 - old_size.unwrap_or(0),
                )?;
                tx.execute(
                    "INSERT INTO owned_http_grants (owner, grant_id, epoch, pin, manifest)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (owner, grant_id) DO UPDATE SET
                         epoch = excluded.epoch, pin = excluded.pin, manifest = excluded.manifest",
                    params![
                        self.grant.owner,
                        self.grant.grant_id,
                        self.grant.epoch,
                        self.pin,
                        self.document
                    ],
                )
                .map_err(err)?;
            }
        }
        tx.commit().map_err(err)?;
        Ok(SavedCatalog {
            pin: self.pin.clone(),
            label: grant_label(&self.grant.owner, &self.grant.grant_id),
        })
    }

    pub(in crate::acquisition) fn check_current(&self, profile: &Path) -> Result<(), String> {
        self.check_grant()?;
        let db = open_registry(profile)?.ok_or("The HTTP grant is not registered")?;
        let active: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM owned_http_grants
                 WHERE owner = ?1 AND grant_id = ?2 AND epoch = ?3 AND pin = ?4 AND manifest = ?5)",
                params![
                    self.grant.owner,
                    self.grant.grant_id,
                    self.grant.epoch,
                    self.pin,
                    self.document
                ],
                |row| row.get(0),
            )
            .map_err(err)?;
        if active {
            Ok(())
        } else {
            Err("The HTTP grant is no longer approved in this profile".into())
        }
    }

    pub(in crate::acquisition) fn download(
        &self,
        staged: &mut File,
        stopped: &AtomicBool,
        mib_per_second: u8,
        check: impl Fn() -> Result<(), String>,
        mut progress: impl FnMut(u64),
    ) -> Result<(), String> {
        let check = || {
            if stopped.load(Ordering::Acquire) {
                return Err("The HTTP original download was cancelled".into());
            }
            check()
        };
        check()?;
        let config = Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .max_idle_connections(0)
            .max_response_header_size(16 * 1024)
            .timeout_resolve(Some(Duration::from_secs(2)))
            .timeout_connect(Some(Duration::from_secs(3)))
            .timeout_recv_response(Some(Duration::from_secs(5)))
            .timeout_per_read(Some(Duration::from_secs(3)))
            .timeout_recv_body(Some(Duration::from_secs(600)));
        let agent = match self.grant.transport {
            Transport::OwnedHttp => Agent::new_with_config(config.build()),
            Transport::OwnedHttps => super::network::public_agent(config.https_only(true).build()),
        };
        let saved = staged.metadata().map_err(err)?.len();
        let resume = (1..self.grant.bytes).contains(&saved);
        let mut request = agent
            .get(self.endpoint.as_str())
            .header(
                "user-agent",
                concat!(
                    "Mediadeka/",
                    env!("CARGO_PKG_VERSION"),
                    " (https://github.com/starsinc1708/mediadeka)"
                ),
            )
            .header("accept-encoding", "identity");
        if resume {
            request = request.header("range", format!("bytes={saved}-"));
        }
        let mut response = request
            .call()
            .map_err(|_| "Could not read the approved HTTP original")?;
        let headers = response.headers();
        let range = single_header(headers, "content-range")?;
        let total = self.grant.bytes;
        let offset = match response.status().as_u16() {
            200 if range.is_none() => 0,
            206 if resume
                && range.is_some_and(|value| {
                    value.eq_ignore_ascii_case(&format!("bytes {saved}-{}/{total}", total - 1))
                }) =>
            {
                saved
            }
            _ => return Err("The HTTP original response has an unexpected range".into()),
        };
        if single_header(headers, "content-encoding")?
            .is_some_and(|value| !value.eq_ignore_ascii_case("identity"))
            || single_header(headers, "content-length")?.is_some_and(|value| {
                !value.bytes().all(|byte| byte.is_ascii_digit())
                    || value.parse::<u64>().ok() != Some(total - offset)
            })
        {
            return Err(
                "The HTTP original response does not match the approved file size or encoding"
                    .into(),
            );
        }
        check()?;
        if offset == 0 {
            staged.set_len(0).map_err(err)?;
        }
        if staged.seek(std::io::SeekFrom::End(0)).map_err(err)? != offset {
            return Err("The staged HTTP original changed during the request".into());
        }
        progress(offset);
        let mut buffer = vec![0_u8; 64 * 1024];
        let mut size = offset;
        let mut body = response.body_mut().as_reader();
        let start = std::time::Instant::now();
        let bytes_per_second = f64::from(mib_per_second) * 1024.0 * 1024.0;
        loop {
            check()?;
            let count = body
                .read(&mut buffer)
                .map_err(|_| "The HTTP original transfer was interrupted")?;
            check()?;
            if count == 0 {
                break;
            }
            size += count as u64;
            if size > self.grant.bytes {
                return Err("The HTTP original exceeds the approved file size".into());
            }
            staged.write_all(&buffer[..count]).map_err(err)?;
            progress(size);
            if mib_per_second != 0 {
                let elapsed = Duration::from_secs_f64((size - offset) as f64 / bytes_per_second);
                while let Some(left) = elapsed.checked_sub(start.elapsed()) {
                    check()?;
                    std::thread::sleep(left.min(Duration::from_millis(25)));
                }
            }
        }
        if size != self.grant.bytes {
            return Err("The HTTP original is incomplete".into());
        }
        Ok(())
    }
}

fn single_header<'a>(
    headers: &'a ureq::http::HeaderMap,
    name: &'static str,
) -> Result<Option<&'a str>, String> {
    let mut values = headers.get_all(name).into_iter();
    let first = values.next();
    if values.next().is_some() {
        return Err("The HTTP original response contains duplicate headers".into());
    }
    first
        .map(|value| value.to_str())
        .transpose()
        .map_err(|_| "Invalid HTTP original response header".into())
}

fn open_registry(profile: &Path) -> Result<Option<Connection>, String> {
    let Some(db) = registry::connect(profile, false)? else {
        return Ok(None);
    };
    let version = db
        .pragma_query_value(None, "user_version", |row| row.get::<_, u16>(0))
        .map_err(err)?;
    Ok((version == 2).then_some(db))
}

pub(in crate::acquisition) fn load(profile: &Path, pin: &str) -> Result<Option<Reviewed>, String> {
    let Some(db) = open_registry(profile)? else {
        return Ok(None);
    };
    let document: Option<Option<Vec<u8>>> = db
        .query_row(
            "SELECT manifest FROM owned_http_grants WHERE pin = ?1",
            [pin.to_ascii_lowercase()],
            |row| row.get(0),
        )
        .optional()
        .map_err(err)?;
    match document {
        Some(Some(document)) => {
            let reviewed = Reviewed::parse(document)?;
            if !reviewed.pin.eq_ignore_ascii_case(pin) {
                return Err("The saved HTTP grant no longer matches its pinned digest".into());
            }
            Ok(Some(reviewed))
        }
        Some(None) => Err("The HTTP grant was revoked".into()),
        None => Ok(None),
    }
}

pub(super) fn visit_searchable(
    profile: &Path,
    mut visit: impl FnMut(&Reviewed),
) -> Result<(), String> {
    let Some(db) = open_registry(profile)? else {
        return Ok(());
    };
    let mut statement = db
        .prepare(
            "SELECT owner, grant_id, epoch, pin, manifest FROM owned_http_grants
             WHERE manifest IS NOT NULL AND length(manifest) <= ?1 ORDER BY pin LIMIT ?2",
        )
        .map_err(err)?;
    let mut rows = statement
        .query(params![MAX_GRANT_BYTES as i64, registry::MAX_ACTIVE])
        .map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let Ok(reviewed) = Reviewed::parse(row.get(4).map_err(err)?) else {
            continue;
        };
        if reviewed.grant.owner == row.get::<_, String>(0).map_err(err)?
            && reviewed.grant.grant_id == row.get::<_, String>(1).map_err(err)?
            && reviewed.grant.epoch == row.get::<_, i64>(2).map_err(err)?
            && reviewed.pin == row.get::<_, String>(3).map_err(err)?
            && reviewed.check_grant().is_ok()
        {
            visit(&reviewed);
        }
    }
    Ok(())
}

pub(in crate::acquisition) fn list(profile: &Path) -> Result<Vec<SavedCatalog>, String> {
    let Some(db) = open_registry(profile)? else {
        return Ok(Vec::new());
    };
    let mut statement = db
        .prepare("SELECT pin, owner, grant_id FROM owned_http_grants WHERE manifest IS NOT NULL ORDER BY owner, grant_id, pin")
        .map_err(err)?;
    statement
        .query_map([], |row| {
            Ok(SavedCatalog {
                pin: row.get(0)?,
                label: grant_label(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?),
            })
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)
}

pub(in crate::acquisition) fn revoke(profile: &Path, pin: &str) -> Result<bool, String> {
    let Some(db) = open_registry(profile)? else {
        return Ok(false);
    };
    Ok(db
        .execute(
            "UPDATE owned_http_grants SET manifest = NULL WHERE pin = ?1",
            [pin.to_ascii_lowercase()],
        )
        .map_err(err)?
        > 0)
}

fn grant_label(owner: &str, grant_id: &str) -> String {
    format!("{owner} · {grant_id}")
}

fn valid_text(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.len() <= limit
        && !value.chars().any(|character| {
            character.is_control()
                || matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}
