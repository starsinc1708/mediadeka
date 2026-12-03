use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

use gtk::{gio, glib, prelude::*};
use javascriptcore::ValueExt as _;
use url::Url;
use webkit2gtk::{
    CookieManager, CookieManagerExt, CookiePersistentStorage, DownloadExt,
    HardwareAccelerationPolicy, LoadEvent, NavigationAction, NavigationPolicyDecision,
    NavigationPolicyDecisionExt, PermissionRequestExt, PolicyDecisionExt, PolicyDecisionType,
    ResponsePolicyDecision, ResponsePolicyDecisionExt, SettingsExt, URIRequestExt, WebContext,
    WebContextExt, WebView, WebViewExt, WebsiteDataManager, WebsiteDataManagerExt,
};

use super::{Action, Response, browser_unavailable, check_cancelled, network_timeout, unavailable};
use crate::providers::{ErrorKind, ProviderError, transport::LOGIN_TIMEOUT};

const SIGN_IN: &str = "https://soundcloud.com/signin";
const ORIGIN: &str = "https://soundcloud.com/";
const DOMAIN: &str = "soundcloud.com";
const ACCESS: &str = "oauth_token";
const REFRESH: &str = "oauth_refresh_token";
const WEBKIT_POLL: Duration = Duration::from_millis(25);
const COOKIE_INTERVAL: Duration = Duration::from_millis(400);
const COOKIE_TIMEOUT: Duration = Duration::from_secs(3);
const RENEW_PAGE_TIMEOUT: Duration = Duration::from_secs(10);
const REFRESH_TIMEOUT: Duration = Duration::from_secs(6);

struct Cookies {
    access: Option<String>,
    can_refresh: bool,
}

pub(super) fn run(directory: &Path, action: Action, cancelled: &AtomicBool) -> Response {
    gtk::init().map_err(|_| browser_unavailable())?;
    let (context, cookie_jar) = browser_storage(directory)?;
    let view = WebView::builder().web_context(&context).build();
    let finished = Rc::new(Cell::new(false));
    view.connect_web_process_terminated({
        let finished = Rc::clone(&finished);
        move |_, _| finished.set(true)
    });
    let result = match action {
        Action::SignIn => sign_in(&view, &cookie_jar, &finished, cancelled),
        Action::Renew { expired } => renew(&view, &cookie_jar, &expired, &finished, cancelled),
    };
    view.stop_loading();
    drain_events();
    result
}

fn browser_storage(directory: &Path) -> Result<(WebContext, CookieManager), ProviderError> {
    let data = directory.join("data");
    let cache = directory.join("cache");
    let cookies = directory.join("cookies.sqlite3");
    let manager = WebsiteDataManager::builder()
        .base_data_directory(webkit_path(&data)?)
        .base_cache_directory(webkit_path(&cache)?)
        .build();
    manager.set_persistent_credential_storage_enabled(false);
    let cookie_jar = manager.cookie_manager().ok_or_else(browser_unavailable)?;
    cookie_jar.set_persistent_storage(webkit_path(&cookies)?, CookiePersistentStorage::Sqlite);
    let context = WebContext::with_website_data_manager(&manager);
    context.connect_download_started(|_, download| download.cancel());
    Ok((context, cookie_jar))
}

fn sign_in(
    view: &WebView,
    jar: &CookieManager,
    finished: &Cell<bool>,
    cancelled: &AtomicBool,
) -> Response {
    let window = window_for(view);
    let closed = Rc::new(Cell::new(false));
    window.connect_delete_event({
        let closed = Rc::clone(&closed);
        move |_, _| {
            closed.set(true);
            glib::Propagation::Proceed
        }
    });
    apply_policy(view, login_navigation);

    let popups = Rc::new(RefCell::new(Vec::<gtk::Window>::new()));
    let popup_windows = Rc::downgrade(&popups);
    let parent = window.downgrade();
    view.connect_create(move |view, action| {
        let windows = popup_windows.upgrade()?;
        let parent = parent.upgrade()?;
        if !navigation_matches(action, login_navigation) || windows.borrow().len() >= 6 {
            return None;
        }
        let popup = WebView::builder().related_view(view).build();
        apply_policy(&popup, login_navigation);
        let window = window_for(&popup);
        window.set_transient_for(Some(&parent));
        let visible = window.downgrade();
        popup.connect_ready_to_show(move |_| {
            if let Some(window) = visible.upgrade() {
                window.show_all();
                window.present();
            }
        });
        let close = window.downgrade();
        popup.connect_close(move |_| {
            if let Some(window) = close.upgrade() {
                window.close();
            }
        });
        let windows_weak = Rc::downgrade(&windows);
        window.connect_destroy(move |window| {
            if let Some(windows) = windows_weak.upgrade() {
                windows.borrow_mut().retain(|entry| entry != window);
            }
        });
        windows.borrow_mut().push(window);
        Some(popup.upcast())
    });

    window.show_all();
    window.present();
    view.load_uri(SIGN_IN);
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    let result = (|| {
        loop {
            check_browser(finished, &closed, cancelled)?;
            if let Some(access) = read_cookies(jar, cancelled)?.access {
                break Ok(Some(access));
            }
            if Instant::now() >= deadline {
                break Err(network_timeout());
            }
            let next_check = Instant::now() + COOKIE_INTERVAL;
            while Instant::now() < next_check {
                poll_events();
                check_browser(finished, &closed, cancelled)?;
            }
        }
    })();
    let remaining = popups.borrow().clone();
    for popup in remaining {
        popup.close();
    }
    if !closed.get() {
        window.close();
    }
    result
}

fn renew(
    view: &WebView,
    jar: &CookieManager,
    expired: &str,
    finished: &Cell<bool>,
    cancelled: &AtomicBool,
) -> Response {
    let cookies = read_cookies(jar, cancelled)?;
    if let Some(current) = cookies.access.filter(|current| current != expired) {
        return Ok(Some(current));
    }
    if !cookies.can_refresh {
        return Ok(None);
    }

    apply_policy(view, first_party);
    let loaded = Rc::new(Cell::new(false));
    view.connect_load_changed({
        let loaded = Rc::clone(&loaded);
        move |view, event| {
            if event == LoadEvent::Finished {
                loaded.set(view.uri().is_some_and(|uri| first_party(&uri)));
            }
        }
    });
    let failed = Rc::new(Cell::new(false));
    view.connect_load_failed({
        let failed = Rc::clone(&failed);
        move |_, _, _, _| {
            failed.set(true);
            true
        }
    });
    view.load_uri(ORIGIN);
    let deadline = Instant::now() + RENEW_PAGE_TIMEOUT;
    while !loaded.get() {
        check_cancelled(cancelled)?;
        if failed.get() || finished.get() || Instant::now() >= deadline {
            return Err(network_timeout());
        }
        poll_events();
    }

    let status = async_result(REFRESH_TIMEOUT, cancelled, |operation, reply| {
        // The first-party Webi client posts to this endpoint. Only WebKit sees the
        // refresh cookie. The isolated script sends no user-supplied values.
        view.call_async_javascript_function(
            "return (await fetch('/n/api/refresh-token', {method:'POST', credentials:'include', redirect:'error', headers:{Accept:'application/json'}})).status;",
            None,
            Some("MediadekaSoundCloudRenewal"),
            None,
            Some(operation),
            move |value| reply.set(Some(value.map(|value| value.to_int32()))),
        );
    })?;
    match status {
        200..=299 => {}
        401 | 403 => return Ok(None),
        _ => return Err(network_timeout()),
    }
    let deadline = Instant::now() + COOKIE_TIMEOUT;
    loop {
        if let Some(token) = read_cookies(jar, cancelled)?.access
            && token != expired
        {
            return Ok(Some(token));
        }
        if Instant::now() >= deadline {
            return Err(unavailable(crate::tr!(
                "provider.soundcloud.renew-session-missing"
            )));
        }
        poll_events();
    }
}

fn read_cookies(jar: &CookieManager, cancelled: &AtomicBool) -> Result<Cookies, ProviderError> {
    let cookies = async_result(COOKIE_TIMEOUT, cancelled, |operation, reply| {
        jar.cookies(ORIGIN, Some(operation), move |result| {
            reply.set(Some(result))
        });
    })?;
    let mut result = Cookies {
        access: None,
        can_refresh: false,
    };
    for mut cookie in cookies {
        if !cookie.is_secure()
            || cookie
                .domain()
                .as_deref()
                .map(|domain| domain.trim_start_matches('.'))
                != Some(DOMAIN)
            || cookie.path().as_deref() != Some("/")
        {
            continue;
        }
        match cookie.name().as_deref() {
            Some(ACCESS) if result.access.is_none() => {
                result.access = cookie
                    .value()
                    .map(Into::into)
                    .filter(|token: &String| super::valid_token(token, super::super::TOKEN_LIMIT));
            }
            Some(REFRESH) => result.can_refresh |= cookie.is_http_only(),
            _ => {}
        }
    }
    Ok(result)
}

type AsyncResult<T> = Rc<Cell<Option<Result<T, glib::Error>>>>;

fn async_result<T>(
    timeout: Duration,
    cancelled: &AtomicBool,
    begin: impl FnOnce(&gio::Cancellable, AsyncResult<T>),
) -> Result<T, ProviderError> {
    let operation = gio::Cancellable::new();
    let reply = Rc::new(Cell::new(None));
    begin(&operation, Rc::clone(&reply));
    let deadline = Instant::now() + timeout;
    loop {
        if let Err(error) = check_cancelled(cancelled) {
            operation.cancel();
            return Err(error);
        }
        if let Some(result) = reply.take() {
            return result.map_err(|_| browser_unavailable());
        }
        if Instant::now() >= deadline {
            operation.cancel();
            return Err(network_timeout());
        }
        poll_events();
    }
}

fn window_for(view: &WebView) -> gtk::Window {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(crate::tr!("provider.soundcloud.window-title"));
    window.set_default_size(890, 670);
    window.add(view);
    window
}

fn apply_policy(view: &WebView, allow_navigation: fn(&str) -> bool) {
    if let Some(settings) = WebViewExt::settings(view) {
        settings.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Never);
        settings.set_enable_write_console_messages_to_stdout(false);
    }
    view.connect_permission_request(|_, request| {
        request.deny();
        true
    });
    view.connect_decide_policy(move |_, decision, kind| {
        let allowed = match kind {
            PolicyDecisionType::NavigationAction | PolicyDecisionType::NewWindowAction => decision
                .downcast_ref::<NavigationPolicyDecision>()
                .and_then(NavigationPolicyDecisionExt::navigation_action)
                .is_some_and(|action| navigation_matches(&action, allow_navigation)),
            PolicyDecisionType::Response => decision
                .downcast_ref::<ResponsePolicyDecision>()
                .is_some_and(ResponsePolicyDecisionExt::is_mime_type_supported),
            _ => false,
        };
        if !allowed {
            decision.ignore();
        }
        !allowed
    });
}

fn navigation_matches(action: &NavigationAction, allowed: fn(&str) -> bool) -> bool {
    action
        .request()
        .and_then(|request| request.uri())
        .is_some_and(|uri| allowed(&uri))
}

fn login_navigation(uri: &str) -> bool {
    matches!(uri, "about:blank" | "about:srcdoc") || super::super::browser_policy::login_url(uri)
}

fn first_party(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some(DOMAIN)
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
    })
}

fn check_browser(
    finished: &Cell<bool>,
    closed: &Cell<bool>,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    check_cancelled(cancelled)?;
    if finished.get() {
        return Err(browser_unavailable());
    }
    if closed.get() {
        return Err(ProviderError::new(
            ErrorKind::Cancelled,
            crate::tr!("provider.soundcloud.window-closed"),
        ));
    }
    Ok(())
}

fn webkit_path(path: &Path) -> Result<&str, ProviderError> {
    path.to_str().ok_or_else(browser_unavailable)
}

fn drain_events() {
    let main = glib::MainContext::default();
    for _ in 0..64 {
        if !main.iteration(false) {
            break;
        }
    }
}

fn poll_events() {
    drain_events();
    thread::sleep(WEBKIT_POLL);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_accepts_embedded_provider_documents() {
        assert!(login_navigation("about:srcdoc"));
        assert!(login_navigation("https://secure.soundcloud.com/web-auth"));
        assert!(!login_navigation("about:config"));
        assert!(!login_navigation(
            "https://secure.soundcloud.com.example.org/web-auth"
        ));
    }

    #[test]
    #[ignore = "requires a native Linux graphical session with WebKitGTK"]
    fn native_browser_opens_and_uses_a_scoped_cookie_database() {
        crate::localization::activate(crate::localization::Locale::English);
        gtk::init().expect("native GTK display");
        let profile = tempfile::tempdir().unwrap();
        let other_profile = tempfile::tempdir().unwrap();
        let stopped = AtomicBool::new(false);
        {
            let (context, jar) = browser_storage(profile.path()).unwrap();
            let view = WebView::builder().web_context(&context).build();
            apply_policy(&view, login_navigation);
            let window = window_for(&view);
            assert_eq!(
                window.title().as_deref(),
                Some("SoundCloud sign-in — Mediadeka")
            );
            let loaded = Rc::new(Cell::new(false));
            view.connect_load_changed({
                let loaded = Rc::clone(&loaded);
                move |_, event| {
                    if event == LoadEvent::Finished {
                        loaded.set(true);
                    }
                }
            });
            window.show_all();
            view.load_uri("about:blank");
            let deadline = Instant::now() + COOKIE_TIMEOUT;
            while !loaded.get() && Instant::now() < deadline {
                poll_events();
            }
            assert!(loaded.get() && window.is_visible());

            add_cookie(
                &jar,
                ACCESS,
                "different-path",
                "/elsewhere",
                false,
                &stopped,
            );
            add_cookie(&jar, REFRESH, "fixture-native-refresh", "/", true, &stopped);
            add_cookie(&jar, ACCESS, "fixture-native-access", "/", false, &stopped);
            let cookies = read_cookies(&jar, &stopped).unwrap();
            assert_eq!(cookies.access.as_deref(), Some("fixture-native-access"));
            assert!(cookies.can_refresh);
            window.close();
            drain_events();
        }
        let (_other_context, other_jar) = browser_storage(other_profile.path()).unwrap();
        let other = read_cookies(&other_jar, &stopped).unwrap();
        assert!(other.access.is_none() && !other.can_refresh);
        let (context, active_jar) = browser_storage(profile.path()).unwrap();
        let view = WebView::builder().web_context(&context).build();
        assert_eq!(
            renew(
                &view,
                &active_jar,
                "older-access",
                &Cell::new(false),
                &stopped
            )
            .unwrap(),
            Some("fixture-native-access".into())
        );
    }

    fn add_cookie(
        jar: &CookieManager,
        name: &str,
        value: &str,
        path: &str,
        http_only: bool,
        cancelled: &AtomicBool,
    ) {
        let mut cookie = soup::Cookie::new(name, value, DOMAIN, path, 600);
        cookie.set_secure(true);
        cookie.set_http_only(http_only);
        async_result(COOKIE_TIMEOUT, cancelled, |operation, reply| {
            jar.add_cookie(&mut cookie, Some(operation), move |result| {
                reply.set(Some(result))
            });
        })
        .unwrap();
    }
}
