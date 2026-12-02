use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use block2::RcBlock;
use gpui::{
    App, AppContext, AsyncApp, Context, IntoElement, Render, TitlebarOptions, Window, WindowHandle,
    WindowOptions, div, prelude::*,
};
use objc2_foundation::{
    NSArray, NSHTTPCookie, NSMutableURLRequest, NSProcessInfo, NSString, NSURL,
};
use wry::{
    NewWindowResponse, PermissionResponse, WebView, WebViewBuilder, WebViewBuilderExtDarwin,
    WebViewBuilderExtMacos, WebViewExtDarwin, WebViewExtMacOS,
};

use crate::providers::{
    BrowserAction as Action, BrowserJob, BrowserResponse as Response, BrowserStoreId as StoreId,
    ErrorKind, LOGIN_TIMEOUT, ProviderError, browser_jobs, browser_login_url as login_url,
    check_cancelled, valid_browser_token,
};

const SIGN_IN: &str = "https://soundcloud.com/signin";
const REFRESH: &str = "https://soundcloud.com/n/api/refresh-token";
const SESSION_DOMAIN: &str = "soundcloud.com";
const SESSION_COOKIE: &str = "oauth_token";
const REFRESH_COOKIE: &str = "oauth_refresh_token";
const COOKIE_INTERVAL: Duration = Duration::from_millis(450);
const REFRESH_TIMEOUT: Duration = Duration::from_secs(12);
const WEBKIT_TIMEOUT: Duration = Duration::from_secs(5);
const WEBKIT_POLL: Duration = Duration::from_millis(100);

struct BrowserWindow {
    view: Option<Rc<WebView>>,
}

impl Render for BrowserWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

type Popups = Rc<RefCell<Vec<WindowHandle<BrowserWindow>>>>;

pub(crate) fn install(cx: &App) {
    let Some(incoming) = browser_jobs() else {
        return;
    };
    cx.spawn(async move |cx| {
        while let Ok(job) = incoming.recv().await {
            cx.spawn(async move |cx| {
                run_job(job, cx).await;
            })
            .detach();
        }
    })
    .detach();
}

async fn run_job(job: BrowserJob, cx: &mut AsyncApp) {
    let result = run(job.id, job.action, &job.cancelled, cx).await;
    let _ = job.reply.send(result);
}

fn unavailable(message: &'static str) -> ProviderError {
    ProviderError {
        kind: ErrorKind::Unavailable,
        message: message.into(),
    }
}

async fn run(id: StoreId, action: Action, cancelled: &AtomicBool, cx: &mut AsyncApp) -> Response {
    // Wry falls back to the shared default data store on older systems.
    if NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion
        < 14
    {
        return Err(unavailable(
            "Для отдельного профиля SoundCloud нужна macOS 14 или новее.",
        ));
    }
    check_cancelled(cancelled)?;
    match action {
        Action::Remove => remove_store(id, cx).await.map(|()| None),
        Action::SignIn => {
            let result = run_window(id, None, cancelled, cx).await;
            if result.is_err() && remove_store(id, cx).await.is_err() {
                eprintln!("Не удалось очистить прерванный сеанс SoundCloud.");
            }
            result
        }
        Action::Renew(expired) => run_window(id, Some(&expired), cancelled, cx).await,
    }
}

async fn run_window(
    id: StoreId,
    expired: Option<&str>,
    cancelled: &AtomicBool,
    cx: &mut AsyncApp,
) -> Response {
    let interactive = expired.is_none();
    let popups = Popups::default();
    let terminated = Rc::new(Cell::new(false));
    let closed = Rc::clone(&terminated);
    let mut builder = protected_builder()
        .with_data_store_identifier(id)
        .with_on_web_content_process_terminate_handler(move || closed.set(true));
    if interactive {
        let popup_windows = Rc::clone(&popups);
        let popup_context = cx.clone();
        builder = builder
            .with_navigation_handler(|url| login_url(&url))
            .with_new_window_req_handler(move |url, features| {
                if url != "about:blank" && !login_url(&url) {
                    return NewWindowResponse::Deny;
                }
                let mut popup_context = popup_context.clone();
                let builder = protected_builder()
                    .with_webview_configuration(features.opener.target_configuration)
                    .with_navigation_handler(|url| url == "about:blank" || login_url(&url));
                let Ok(popup) = open_window(builder, true, &popup_context) else {
                    return NewWindowResponse::Deny;
                };
                let Some(view) =
                    window_view(popup, &mut popup_context).filter(|view| uses_store(view, &id))
                else {
                    close_window(popup, &mut popup_context);
                    return NewWindowResponse::Deny;
                };
                popup_windows.borrow_mut().push(popup);
                NewWindowResponse::Create {
                    webview: view.webview().into_super(),
                }
            });
    } else {
        builder = builder
            .with_visible(false)
            .with_javascript_disabled()
            .with_navigation_handler(|url| url == REFRESH);
    }
    let window = open_window(builder, interactive, cx)?;
    let result = if let Some(view) = window_view(window, cx).filter(|view| uses_store(view, &id)) {
        wait_for_cookie(&view, window, expired, &terminated, cancelled, cx).await
    } else {
        Err(unavailable(
            "WKWebView не открыл отдельное хранилище SoundCloud.",
        ))
    };
    for popup in popups.take() {
        close_window(popup, cx);
    }
    close_window(window, cx);
    result
}

fn protected_builder() -> WebViewBuilder<'static> {
    WebViewBuilder::new()
        .with_allow_link_preview(false)
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
}

fn open_window(
    builder: WebViewBuilder<'static>,
    visible: bool,
    cx: &AsyncApp,
) -> Result<WindowHandle<BrowserWindow>, ProviderError> {
    cx.open_window(
        WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Вход в SoundCloud — Mediadeka".into()),
                ..Default::default()
            }),
            show: visible,
            focus: visible,
            ..Default::default()
        },
        move |window, cx| {
            let view = builder.build(window).ok().map(Rc::new);
            cx.new(|_| BrowserWindow { view })
        },
    )
    .map_err(|_| unavailable("Не удалось открыть окно входа SoundCloud."))
}

fn window_view(window: WindowHandle<BrowserWindow>, cx: &mut AsyncApp) -> Option<Rc<WebView>> {
    window
        .update(cx, |browser, _, _| browser.view.clone())
        .ok()
        .flatten()
}

fn close_window(window: WindowHandle<BrowserWindow>, cx: &mut AsyncApp) {
    let _ = window.update(cx, |browser, window, _| {
        browser.view.take();
        window.remove_window();
    });
}

fn uses_store(view: &WebView, id: &StoreId) -> bool {
    // SAFETY: this is a live main-thread WKWebView and run has checked macOS >= 14.
    let identifier = unsafe {
        view.webview()
            .configuration()
            .websiteDataStore()
            .identifier()
    };
    identifier.is_some_and(|identifier| identifier.as_bytes() == *id)
}

async fn wait_for_cookie(
    view: &WebView,
    window: WindowHandle<BrowserWindow>,
    expired: Option<&str>,
    terminated: &Cell<bool>,
    cancelled: &AtomicBool,
    cx: &mut AsyncApp,
) -> Response {
    let timeout = if let Some(expired) = expired {
        let (current, has_refresh) = session(view, cx).await?;
        if current.as_deref().is_some_and(|token| token != expired) {
            return Ok(current);
        }
        if !has_refresh {
            return Ok(None);
        }
        post_refresh(view)?;
        REFRESH_TIMEOUT
    } else {
        view.load_url(SIGN_IN)
            .map_err(|_| unavailable("Не удалось загрузить страницу входа SoundCloud."))?;
        LOGIN_TIMEOUT
    };
    let deadline = Instant::now() + timeout;
    loop {
        check_cancelled(cancelled)?;
        if terminated.get() {
            return Err(unavailable(
                "Веб-процесс SoundCloud завершился. Повторите вход.",
            ));
        }
        if window.update(cx, |_, _, _| ()).is_err() {
            return Err(ProviderError {
                kind: ErrorKind::Cancelled,
                message: "Окно входа SoundCloud закрыто.".into(),
            });
        }
        let (current, _) = session(view, cx).await?;
        if current
            .as_deref()
            .is_some_and(|token| Some(token) != expired)
        {
            return Ok(current);
        }
        if Instant::now() >= deadline {
            return if expired.is_some() {
                Ok(None)
            } else {
                Err(ProviderError {
                    kind: ErrorKind::Network,
                    message: "Истекло время входа в SoundCloud.".into(),
                })
            };
        }
        cx.background_executor().timer(COOKIE_INTERVAL).await;
    }
}

fn post_refresh(view: &WebView) -> Result<(), ProviderError> {
    let endpoint =
        NSURL::URLWithString(&NSString::from_str(REFRESH)).expect("static SoundCloud URL");
    let request = NSMutableURLRequest::requestWithURL(&endpoint);
    request.setHTTPMethod(&NSString::from_str("POST"));
    // SAFETY: WKWebView is live on the main thread. The request keeps the first-party cookie
    // jar in WebKit. It contains no externally supplied headers or credentials.
    unsafe { view.webview().loadRequest(&request) }
        .map(|_| ())
        .ok_or_else(|| unavailable("Не удалось обновить сеанс SoundCloud."))
}

async fn session(view: &WebView, cx: &AsyncApp) -> Result<(Option<String>, bool), ProviderError> {
    let (send, receive) = async_channel::bounded(1);
    // SAFETY: the WebView runs on the main thread. WebKit retains the callback
    // and passes a non-null array valid for the duration of the callback.
    unsafe {
        view.webview()
            .configuration()
            .websiteDataStore()
            .httpCookieStore()
            .getAllCookies(&RcBlock::new(
                move |cookies: NonNull<NSArray<NSHTTPCookie>>| {
                    let mut current = None;
                    let mut has_refresh = false;
                    for cookie in cookies.as_ref().to_vec() {
                        if !cookie.isSecure()
                            || cookie.domain().to_string().trim_start_matches('.') != SESSION_DOMAIN
                            || cookie.path().to_string() != "/"
                        {
                            continue;
                        }
                        match cookie.name().to_string().as_str() {
                            SESSION_COOKIE => {
                                let token = cookie.value().to_string();
                                if valid_browser_token(&token) {
                                    current = Some(token);
                                }
                            }
                            REFRESH_COOKIE => has_refresh |= cookie.isHTTPOnly(),
                            _ => {}
                        }
                    }
                    let _ = send.try_send((current, has_refresh));
                },
            ));
    }
    await_webkit(&receive, cx)
        .await
        .ok_or_else(|| unavailable("Не удалось проверить сеанс SoundCloud."))
}

async fn remove_store(id: StoreId, cx: &AsyncApp) -> Result<(), ProviderError> {
    let (found, stores) = async_channel::bounded(1);
    WebView::fetch_data_store_identifiers(move |ids| {
        let _ = found.try_send(ids.contains(&id));
    })
    .map_err(|_| unavailable("Не удалось проверить профили браузера SoundCloud."))?;
    match await_webkit(&stores, cx).await {
        Some(false) => return Ok(()),
        Some(true) => {}
        None => {
            return Err(unavailable(
                "Не удалось проверить профили браузера SoundCloud.",
            ));
        }
    }
    let (send, receive) = async_channel::bounded(1);
    WebView::remove_data_store(&id, move |result| {
        let _ = send.try_send(result.is_ok());
    });
    if await_webkit(&receive, cx).await == Some(true) {
        Ok(())
    } else {
        Err(unavailable(
            "Не удалось очистить профиль браузера SoundCloud.",
        ))
    }
}

async fn await_webkit<T>(receive: &async_channel::Receiver<T>, cx: &AsyncApp) -> Option<T> {
    let deadline = Instant::now() + WEBKIT_TIMEOUT;
    loop {
        match receive.try_recv() {
            Ok(value) => return Some(value),
            Err(async_channel::TryRecvError::Closed) => return None,
            Err(async_channel::TryRecvError::Empty) if Instant::now() >= deadline => return None,
            Err(async_channel::TryRecvError::Empty) => {
                cx.background_executor().timer(WEBKIT_POLL).await;
            }
        }
    }
}
