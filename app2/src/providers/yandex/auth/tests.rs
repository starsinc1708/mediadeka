use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::atomic::Ordering,
    thread,
};

use serde_json::json;

use super::*;
use crate::providers::{
    LoginInput, renew as renew_account, restore as restore_account, sign_in as sign_in_device,
};
use crate::{state::ConnectionMaintenance, storage::Store};

const CHILD: &str = "MEDIADEKA_YANDEX_RECOVERY_FIXTURE_CHILD";
const TEST: &str = "providers::yandex::auth::tests::device_grant_recovery_through_http";
const FIRST_ACCESS: &str = "fixture-access-1";
const FIRST_REFRESH: &str = "fixture-refresh-1";
const SECOND_ACCESS: &str = "fixture-access-2";
const SECOND_REFRESH: &str = "fixture-refresh-2";
const DURABLE_ACCESS: &str = "fixture-access-durable";
const DURABLE_REFRESH: &str = "fixture-refresh-durable";
const THIRD_ACCESS: &str = "fixture-access-3";
const FIRST_LIFETIME: u64 = 7200;
const SECOND_LIFETIME: u64 = 3600;

#[test]
fn existing_session_survives_without_device_configuration() {
    if std::env::var(CHILD).as_deref() != Ok("unconfigured") {
        let profile = tempfile::tempdir().unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "providers::yandex::auth::tests::existing_session_survives_without_device_configuration", "--nocapture"])
            .env(CHILD, "unconfigured")
            .env("MEDIADEKA_PROFILE_DIR", profile.path())
            .env_remove("MEDIADEKA_YANDEX_CLIENT_SECRET")
            .env_remove("MEDIADEKA_YANDEX_CLIENT_ID")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let store = Store::open_default().unwrap();
    let cancelled = AtomicBool::new(false);
    assert!(!crate::providers::sign_in_available(PROVIDER));
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    crate::providers::yandex::test_server::use_loopback(listener.local_addr().unwrap());
    assert!(matches!(
        sign_in_device(PROVIDER, LoginInput::YandexDevice, &cancelled, |_| panic!("unexpected device prompt")),
        Err(error) if error.kind == ErrorKind::Unavailable
    ));
    let session = Session::new(
        Profile {
            id: "74368".into(),
            name: "Fixture".into(),
        },
        Credentials::YandexMusic {
            access_token: FIRST_ACCESS.into(),
            refresh_token: Some(FIRST_REFRESH.into()),
            access_expires_at: Some(epoch_seconds().unwrap() + 60),
        },
    );
    assert_eq!(session.credentials.renewal_deadline(), None);
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let server = thread::spawn(move || {
        respond(
            listener.accept().unwrap().0,
            Request::Account(FIRST_ACCESS),
            200,
            json!({"result":{"account":{"uid":74368,"displayName":"Fixture"}}}),
        );
        respond(
            listener.accept().unwrap().0,
            Request::Account(FIRST_ACCESS),
            401,
            json!({}),
        );
    });
    let checks = ConnectionMaintenance::default()
        .poll(&store, &cancelled)
        .unwrap();
    assert_eq!(checks.len(), 1);
    assert!(checks[0].problem.is_none());
    let mut credentials = session.credentials.clone();
    assert!(matches!(
        restore_account(PROVIDER, &session.profile, &mut credentials, &cancelled),
        Err(error) if error.kind == ErrorKind::Unavailable
    ));
    server.join().unwrap();
    let account = store.preferred_account(PROVIDER).unwrap().unwrap();
    assert!(credentials == session.credentials);
    assert!(store.credentials(&account).unwrap().unwrap() == credentials);
    store
        .disconnect_account(PROVIDER, &account.profile.id, || Some(()))
        .unwrap();
}

#[test]
fn device_grant_recovery_through_http() {
    if std::env::var_os(CHILD).is_none() {
        let profile = tempfile::tempdir().unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, "1")
            .env("MEDIADEKA_PROFILE_DIR", profile.path())
            .env("MEDIADEKA_YANDEX_CLIENT_SECRET", "fixture-client-secret")
            .env("MEDIADEKA_YANDEX_CLIENT_ID", "fixture-client")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    assert!(crate::providers::sign_in_available(PROVIDER));
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    crate::providers::yandex::test_server::use_loopback(listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        use Request::{Account, Device, Exchange};

        let profile = json!({"result":{"account":{"uid":74368,"displayName":"Fixture"}}});
        let steps = [
            (
                Device,
                200,
                json!({
                    "device_code":"fixture-device",
                    "user_code":"abc123",
                    "interval":1,
                    "expires_in":30,
                }),
            ),
            (
                Exchange("device_code", "code", "fixture-device"),
                200,
                json!({
                    "access_token":FIRST_ACCESS,
                    "refresh_token":FIRST_REFRESH,
                    "expires_in":FIRST_LIFETIME,
                }),
            ),
            (Account(FIRST_ACCESS), 200, profile.clone()),
            (Account(FIRST_ACCESS), 200, profile.clone()),
            (
                Exchange("refresh_token", "refresh_token", FIRST_REFRESH),
                200,
                json!({
                    "access_token":SECOND_ACCESS,
                    "refresh_token":SECOND_REFRESH,
                    "expires_in":SECOND_LIFETIME,
                }),
            ),
            (Account(SECOND_ACCESS), 200, profile.clone()),
            (Account(SECOND_ACCESS), 401, json!({})),
            (
                Exchange("refresh_token", "refresh_token", SECOND_REFRESH),
                200,
                json!({"access_token":DURABLE_ACCESS,"refresh_token":DURABLE_REFRESH}),
            ),
            (Account(DURABLE_ACCESS), 200, profile.clone()),
            (Account(DURABLE_ACCESS), 401, json!({})),
            (
                Exchange("refresh_token", "refresh_token", DURABLE_REFRESH),
                200,
                json!({"access_token":THIRD_ACCESS}),
            ),
            (Account(THIRD_ACCESS), 200, profile.clone()),
            (Account(THIRD_ACCESS), 401, json!({})),
            (
                Exchange("refresh_token", "refresh_token", DURABLE_REFRESH),
                503,
                json!({"error":"expired_token"}),
            ),
            (Account(THIRD_ACCESS), 403, json!({})),
            (Account(THIRD_ACCESS), 200, json!({})),
            (Account(THIRD_ACCESS), 401, json!({})),
            (
                Exchange("refresh_token", "refresh_token", DURABLE_REFRESH),
                400,
                json!({"error":"invalid_grant"}),
            ),
            (Account(THIRD_ACCESS), 200, profile),
            (Account(THIRD_ACCESS), 401, json!({})),
        ];
        for (request, status, response) in steps {
            respond(listener.accept().unwrap().0, request, status, response);
        }
    });
    let cancelled = AtomicBool::new(false);
    let first_started = epoch_seconds().unwrap();
    let first = sign_in_device(PROVIDER, LoginInput::YandexDevice, &cancelled, |prompt| {
        assert_eq!(
            prompt,
            LoginPrompt::Code {
                code: "abc123".into(),
                url: VERIFICATION_URL.into(),
            }
        );
    })
    .unwrap();
    assert_eq!(first.profile.id, "74368");
    assert_grant(&first, FIRST_ACCESS, Some(FIRST_REFRESH));
    assert_expiration(&first, first_started, FIRST_LIFETIME);
    assert_eq!(first.credentials.renewal_deadline(), expire_at(&first));

    let restore =
        |mut credentials| restore_account(PROVIDER, &first.profile, &mut credentials, &cancelled);
    let second_started = epoch_seconds().unwrap();
    let mut due = first.clone();
    let Credentials::YandexMusic {
        access_expires_at, ..
    } = &mut due.credentials
    else {
        unreachable!()
    };
    *access_expires_at = Some(second_started + 60);
    assert!(store.use_account(&due, || Some(()), || {}).unwrap());
    let checks = ConnectionMaintenance::default()
        .poll(&store, &cancelled)
        .unwrap();
    assert_eq!(checks.len(), 1);
    assert!(checks[0].problem.is_none());
    let reopened = Store::open(directory.path()).unwrap();
    let account = reopened.preferred_account(PROVIDER).unwrap().unwrap();
    let second = Session::new(
        account.profile.clone(),
        reopened.credentials(&account).unwrap().unwrap(),
    );
    assert_eq!(second.profile, first.profile);
    assert_grant(&second, SECOND_ACCESS, Some(SECOND_REFRESH));
    assert_expiration(&second, second_started, SECOND_LIFETIME);

    let checks = ConnectionMaintenance::default()
        .poll(&reopened, &cancelled)
        .unwrap();
    assert_eq!(checks.len(), 1);
    assert!(checks[0].problem.is_none());
    let reopened = Store::open(directory.path()).unwrap();
    let recovered = reopened.preferred_account(PROVIDER).unwrap().unwrap();
    let durable = Session::new(
        recovered.profile.clone(),
        reopened.credentials(&recovered).unwrap().unwrap(),
    );
    reopened
        .disconnect_account(PROVIDER, &recovered.profile.id, || Some(()))
        .unwrap();
    assert_eq!(recovered.profile, account.profile);
    assert_eq!(recovered.capabilities, account.capabilities);
    assert_grant(&durable, DURABLE_ACCESS, Some(DURABLE_REFRESH));
    assert_ne!(recovered, account);
    let third = restore(durable.credentials).unwrap();
    assert_grant(&third, THIRD_ACCESS, Some(DURABLE_REFRESH));
    assert_eq!(expire_at(&third), None);
    assert_eq!(third.credentials.renewal_deadline(), None);

    for kind in [
        ErrorKind::Network,
        ErrorKind::Unavailable,
        ErrorKind::Unavailable,
        ErrorKind::Expired,
    ] {
        assert!(matches!(restore(third.credentials.clone()), Err(error) if error.kind == kind));
    }

    let legacy: Credentials =
        serde_json::from_value(json!({"provider":"yandex-music","access_token":THIRD_ACCESS}))
            .unwrap();
    let restored = restore(legacy.clone()).unwrap();
    assert_eq!(restored.profile, first.profile);
    assert_grant(&restored, THIRD_ACCESS, None);
    assert_eq!(expire_at(&restored), None);
    assert_eq!(restored.credentials.renewal_deadline(), None);
    let mut restored = restored;
    assert!(matches!(
        renew_account(&mut restored, &cancelled),
        Err(error) if error.kind == ErrorKind::Expired
    ));
    assert!(matches!(restore(legacy.clone()), Err(error) if error.kind == ErrorKind::Expired));
    cancelled.store(true, Ordering::Relaxed);
    assert!(matches!(restore(legacy), Err(error) if error.kind == ErrorKind::Cancelled));
    let mut third = third;
    assert!(matches!(
        renew_account(&mut third, &cancelled),
        Err(error) if error.kind == ErrorKind::Cancelled
    ));
    server.join().unwrap();

    use crate::providers::{ProviderId, ensure_current, renewal_key, services};
    let epoch = services::auth_epoch(PROVIDER);
    let spotify = services::auth_epoch(ProviderId::Spotify);
    let public = services::epoch();
    let before = renewal_key(&first.credentials).unwrap();
    assert!(!before.contains(FIRST_REFRESH));
    services::set_service_override("yandex-music", Some("vault-fixture")).unwrap();
    let selected = services::yandex_client().map(|client| client.id);
    services::set_service_override("yandex-music", None).unwrap();
    assert_eq!(selected.unwrap(), "vault-fixture");
    assert_eq!(services::yandex_client().unwrap().id, "fixture-client");
    assert_eq!(
        ensure_current(PROVIDER, epoch).unwrap_err().kind,
        ErrorKind::Cancelled
    );
    assert_ne!(before, renewal_key(&first.credentials).unwrap());
    assert_eq!(services::auth_epoch(ProviderId::Spotify), spotify);
    assert_eq!(services::epoch(), public);
}

fn assert_grant(session: &Session, access: &str, refresh: Option<&str>) {
    let Credentials::YandexMusic {
        access_token,
        refresh_token,
        ..
    } = &session.credentials
    else {
        panic!("expected Yandex credentials")
    };
    assert_eq!(access_token, access);
    assert_eq!(refresh_token.as_deref(), refresh);
}

fn expire_at(session: &Session) -> Option<u64> {
    let Credentials::YandexMusic {
        access_expires_at, ..
    } = &session.credentials
    else {
        panic!("expected Yandex credentials")
    };
    *access_expires_at
}

fn assert_expiration(session: &Session, started: u64, lifetime: u64) {
    let finished = epoch_seconds().unwrap();
    assert!((started + lifetime..=finished + lifetime).contains(&expire_at(session).unwrap()));
}

enum Request<'a> {
    Account(&'a str),
    Device,
    Exchange(&'a str, &'a str, &'a str),
}

fn respond(mut stream: TcpStream, expected: Request<'_>, status: u16, response: Value) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut request = BufReader::new(&mut stream);
    let mut line = String::new();
    request.read_line(&mut line).unwrap();
    let route = line
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    let mut length = 0;
    let mut authorization = None;
    loop {
        line.clear();
        assert_ne!(request.read_line(&mut line).unwrap(), 0);
        let Some((key, value)) = line.trim_end().split_once(':') else {
            break;
        };
        if key.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap();
        }
        if key.eq_ignore_ascii_case("authorization") {
            authorization = Some(value.trim().to_owned());
        }
    }
    let mut body = vec![0; length];
    request.read_exact(&mut body).unwrap();
    let form: std::collections::HashMap<_, _> = url::form_urlencoded::parse(&body).collect();
    match expected {
        Request::Account(access) => {
            assert_eq!(route, "GET /account/status");
            assert_eq!(authorization, Some(format!("OAuth {access}")));
        }
        Request::Device => {
            assert_eq!(route, "POST /device/code");
            assert!(form.get("device_id").is_some_and(|value| !value.is_empty()));
            assert_eq!(form["device_name"], "Mediadeka");
        }
        Request::Exchange(grant, parameter, value) => {
            assert_eq!(route, "POST /token");
            assert_eq!(form["client_id"], "fixture-client");
            assert_eq!(form["client_secret"], "fixture-client-secret");
            assert_eq!(form["grant_type"], grant);
            assert_eq!(form[parameter], value);
        }
    }
    let response = response.to_string();
    write!(
        stream,
        "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
        response.len()
    )
    .unwrap();
}
