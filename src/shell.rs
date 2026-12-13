//! Window shell: a tao window hosting the UI in WebView2 via wry.
//!
//! The UI (`ui/`) is embedded in the exe and served from `http://app.localhost/`.
//! `ui/` talks to the Rust core through `window.api`, which is injected below and
//! forwards each call to [`eam::app::App`] over wry's IPC channel.

use eam::app::App;
use eam::model::StwMission;
use eam::win_ffi;
use eam::winplat::WinPlatform;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::num::NonZeroIsize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{IconExtWindows, WindowExtWindows};
use tao::window::{Icon, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon as TrayIconImage, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use wry::http::{header::CONTENT_TYPE, Request, Response};
use wry::{NewWindowResponse, PageLoadEvent, WebContext, WebViewBuilder, WebViewBuilderExtWindows};

const TITLE: &str = "Epic Account Manager";
const HOST: &str = "app.localhost";
const ORIGIN: &str = "http://app.localhost";
const SINGLE_INSTANCE_MUTEX: &str = "Local\\EpicAccountManager.SingleInstance";

/// Everything the UI is made of; embedded in the exe and served from `http://app.localhost/`.
const ASSETS: &[(&str, &str, &str)] = &[
    ("/", "text/html; charset=utf-8", include_str!("../ui/index.html")),
    ("/index.html", "text/html; charset=utf-8", include_str!("../ui/index.html")),
    ("/styles.css", "text/css; charset=utf-8", include_str!("../ui/styles.css")),
    ("/i18n.js", "text/javascript; charset=utf-8", include_str!("../ui/i18n.js")),
    ("/locales/en.js", "text/javascript; charset=utf-8", include_str!("../ui/locales/en.js")),
    ("/locales/es.js", "text/javascript; charset=utf-8", include_str!("../ui/locales/es.js")),
    ("/locales/pl.js", "text/javascript; charset=utf-8", include_str!("../ui/locales/pl.js")),
    ("/strings.js", "text/javascript; charset=utf-8", include_str!("../ui/strings.js")),
    ("/renderer.js", "text/javascript; charset=utf-8", include_str!("../ui/renderer.js")),
];

/// Replaces the old Electron `preload.js`: same `window.api` surface, backed by wry IPC.
const BRIDGE_JS: &str = r#"
(() => {
  const pending = new Map();
  let next = 1;
  window.__eamReply = (id, reply) => {
    const resolve = pending.get(id);
    if (resolve) { pending.delete(id); resolve(reply); }
  };
  const call = (cmd, arg) => new Promise((resolve) => {
    const id = next++;
    pending.set(id, resolve);
    window.ipc.postMessage(JSON.stringify({ id, cmd, arg: arg === undefined ? {} : arg }));
  });
  window.api = Object.freeze({
    state: () => call('state'),
    status: () => call('status'),
    save: (name, game) => call('save', { ...(name ? { name } : {}), ...(game ? { game } : {}) }),
    switchTo: (name, game) => call('switch', game ? { name, game } : { name }),
    rename: (oldName, newName) => call('rename', { oldName, newName }),
    remove: (name) => call('remove', { name }),
    settings: (patch) => call('settings', patch),
    refreshStw: (lang) => call('refreshStw', { lang }),
    browse: (opts) => call('browse', opts || {}),
    launch: () => call('launch'),
    pickImage: (opts) => call('pickImage', opts || {}),
    setAvatar: (name, avatar) => call('setAvatar', { name, avatar }),
    setMeta: (name, meta) => call('setMeta', { name, ...meta }),
    openDataFolder: () => call('openDataFolder'),
  });
})();
"#;

enum UserEvent {
    Reply { id: u64, json: String },
    Show,
    TrayMenu(MenuEvent),
    TrayClick(TrayIconEvent),
    TrayState { state: Value, sync_ui: bool },
    TrayRefreshFailed,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrayMissions {
    total_vbucks: u32,
    missions: Vec<StwMission>,
    locale: String,
}

fn tray_missions_from_state(state: &Value) -> Option<TrayMissions> {
    serde_json::from_value(state.get("settings")?.get("stwMissions")?.clone()).ok()
}

fn menu_text(text: &str) -> String {
    let mut result = String::new();
    for character in text.chars().filter(|character| !character.is_control())    .take(180) {
        if character == '&' {
            result.push_str("&&");
        } else {
            result.push(character);
        }
    }
    result
}

fn tray_text(locale: &str, english: &'static str, spanish: &'static str, polish: &'static str) -> &'static str {
    match locale {
        "es" => spanish,
        "pl" => polish,
        _ => english,
    }
}

fn tray_menu(missions: Option<&TrayMissions>, refresh_failed: bool) -> Result<Menu, String> {
    let locale = missions.map(|data| data.locale.as_str()).unwrap_or("en");
    let summary = missions.map_or_else(
        || tray_text(locale, "Save the World missions", "Misiones de Salvar el Mundo", "Misje Ratuj Świat").to_string(),
        |data| match locale {
            "es" => format!("Salvar el Mundo · {} pavos", data.total_vbucks),
            "pl" => format!("Ratuj Świat · {} V-dolców", data.total_vbucks),
            _ => format!("Save the World · {} V-Bucks", data.total_vbucks),
        },
    );
    let header = MenuItem::new(summary, false, None);
    let refresh = MenuItem::with_id(
        "refresh-stw",
        tray_text(locale, "Refresh missions", "Actualizar misiones", "Odśwież misje"),
        true,
        None,
    );
    let open = MenuItem::with_id("show-window", tray_text(locale, "Open", "Abrir", "Otwórz"), true, None);
    let exit = MenuItem::with_id("exit-app", tray_text(locale, "Exit", "Salir", "Zamknij"), true, None);
    let separator = PredefinedMenuItem::separator();
    let menu = Menu::new();
    menu.append(&header).map_err(|error| error.to_string())?;
    if refresh_failed {
        let failed = MenuItem::new(
            tray_text(locale, "Mission refresh failed", "No se pudieron actualizar las misiones", "Nie udało się odświeżyć misji"),
            false,
            None,
        );
        menu.append(&failed).map_err(|error| error.to_string())?;
    }
    if let Some(data) = missions {
        if data.missions.is_empty() {
            let empty = MenuItem::new(
                tray_text(locale, "No V-Bucks missions today", "Hoy no hay misiones con pavos", "Dziś brak misji z V-dolcami"),
                false,
                None,
            );
            menu.append(&empty).map_err(|error| error.to_string())?;
        } else {
            for mission in &data.missions {
                let label = format!(
                    "PL {} · {} V-Bucks · {} ({} · {})",
                    mission.power_level, mission.vbucks, mission.name, mission.zone, mission.biome
                );
                let item = MenuItem::new(menu_text(&label), false, None);
                menu.append(&item).map_err(|error| error.to_string())?;
            }
        }
    } else {
        let empty = MenuItem::new(
            tray_text(locale, "Missions not loaded", "Misiones sin cargar", "Misje nie są wczytane"),
            false,
            None,
        );
        menu.append(&empty).map_err(|error| error.to_string())?;
    }
    menu.append(&separator).map_err(|error| error.to_string())?;
    menu.append(&refresh).map_err(|error| error.to_string())?;
    menu.append(&open).map_err(|error| error.to_string())?;
    menu.append(&PredefinedMenuItem::separator()).map_err(|error| error.to_string())?;
    menu.append(&exit).map_err(|error| error.to_string())?;
    Ok(menu)
}

/// Lets native dialogs be modal to the main window while running on a worker thread.
struct Parent(isize);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0).ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        // SAFETY: the HWND belongs to the main window, which lives until the process exits.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl HasDisplayHandle for Parent {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

fn serve(req: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = req.uri().path();
    let Some(&(_, mime, body)) = ASSETS.iter().find(|(p, _, _)| *p == path) else {
        return Response::builder()
            .status(404)
            .header(CONTENT_TYPE, "text/plain")
            .body(Cow::Borrowed(&b"Not found"[..]))
            .expect("static response");
    };
    Response::builder()
        .status(200)
        .header(CONTENT_TYPE, mime)
        .body(Cow::Borrowed(body.as_bytes()))
        .expect("static response")
}

fn pick(parent: isize, title: &str, filter_name: &str, exts: &[&str]) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter(filter_name, exts)
        .set_parent(&Parent(parent))
        .pick_file()
}

/// Text for a native dialog. The UI sends it already translated, so cap the
/// length and drop control characters before handing it to Win32.
fn dialog_text(arg: &Value, key: &str, fallback: &str) -> String {
    arg.get(key)
        .and_then(Value::as_str)
        .map(|s| s.chars().filter(|c| !c.is_control()).take(80).collect::<String>())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

fn handle_ipc(req: Request<String>, app: &Arc<App>, proxy: &EventLoopProxy<UserEvent>, hwnd: isize) {
    // Only our own embedded page may drive the backend.
    if req.uri().host() != Some(HOST) {
        return;
    }
    let Ok(msg) = serde_json::from_str::<Value>(req.body()) else { return };
    let Some(id) = msg.get("id").and_then(Value::as_u64) else { return };
    let cmd = msg.get("cmd").and_then(Value::as_str).unwrap_or("").to_string();
    let arg = msg.get("arg").cloned().unwrap_or(Value::Null);

    let app = Arc::clone(app);
    let proxy = proxy.clone();
    // Commands can block for seconds (closing the launcher, native dialogs),
    // so they never run on the UI thread.
    std::thread::spawn(move || {
        let reply = match cmd.as_str() {
            "browse" => {
                let title = dialog_text(&arg, "title", "Select EpicGamesLauncher.exe");
                let filter = dialog_text(&arg, "filter", "EpicGamesLauncher.exe");
                app.apply_browse(pick(hwnd, &title, &filter, &["exe"]))
            }
            "pickImage" => {
                let title = dialog_text(&arg, "title", "Choose a picture");
                let filter = dialog_text(&arg, "filter", "Images");
                app.load_image(pick(hwnd, &title, &filter, &["png", "jpg", "jpeg", "webp", "gif", "bmp"]))
            }
            _ => app.call(&cmd, &arg),
        };
        if cmd == "refreshStw" && reply.get("ok").and_then(Value::as_bool) == Some(true) {
            let _ = proxy.send_event(UserEvent::TrayState { state: reply["data"].clone(), sync_ui: false });
        }
        let _ = proxy.send_event(UserEvent::Reply { id, json: reply.to_string() });
    });
}

pub fn run() {
    if let Err(message) = try_run() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(TITLE)
            .set_description(message)
            .show();
    }
}

fn try_run() -> Result<(), String> {
    if !win_ffi::acquire_single_instance(SINGLE_INSTANCE_MUTEX) {
        win_ffi::focus_window_by_title(TITLE);
        return Ok(());
    }

    let app = Arc::new(App::new(Arc::new(WinPlatform)));

    let mut builder = EventLoopBuilder::<UserEvent>::with_user_event();
    let event_loop = builder.build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(1040.0, 720.0))
        .with_min_inner_size(LogicalSize::new(820.0, 560.0))
        .with_visible(false) // shown once the page has loaded, so there is no white flash
        .with_theme(Some(tao::window::Theme::Dark))
        .with_window_icon(Icon::from_resource(1, None).ok())
        .build(&event_loop)
        .map_err(|e| format!("Could not create the window: {e}"))?;
    let hwnd = window.hwnd();
    let initial_reply = app.call("state", &json!({}));
    let mut tray_missions = tray_missions_from_state(&initial_reply["data"]);
    let tray_icon = TrayIconBuilder::new()
        .with_icon(
            TrayIconImage::from_resource(1, Some((32, 32)))
                .map_err(|e| format!("Could not load the tray icon: {e}"))?,
        )
        .with_tooltip("Epic Account Manager")
        .with_menu(Box::new(tray_menu(tray_missions.as_ref(), false)?))
        .build()
        .map_err(|e| format!("Could not create the system tray icon: {e}"))?;

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let _ = menu_proxy.send_event(UserEvent::TrayMenu(event));
    })));
    let tray_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = tray_proxy.send_event(UserEvent::TrayClick(event));
    }));

    // Keep WebView2's cache out of the folder next to the exe (portable-friendly).
    let webview_dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("EpicAccountManager")
        .join("WebView2");
    let mut context = WebContext::new(Some(webview_dir));

    let ipc_app = Arc::clone(&app);
    let ipc_proxy = proxy.clone();
    let load_proxy = proxy.clone();

    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_background_color((14, 14, 16, 255))
        .with_initialization_script(BRIDGE_JS)
        .with_custom_protocol("app".into(), |_id, req| serve(req))
        .with_url(format!("{ORIGIN}/"))
        .with_ipc_handler(move |req| handle_ipc(req, &ipc_app, &ipc_proxy, hwnd))
        .with_navigation_handler(|url| url.starts_with(ORIGIN))
        .with_new_window_req_handler(|_url, _features| NewWindowResponse::Deny)
        .with_drag_drop_handler(|_event| true) // swallow file drops instead of navigating to them
        .with_on_page_load_handler(move |event, _url| {
            if matches!(event, PageLoadEvent::Finished) {
                let _ = load_proxy.send_event(UserEvent::Show);
            }
        })
        .with_devtools(false)
        .with_browser_accelerator_keys(false)
        .with_default_context_menus(false)
        .with_theme(wry::Theme::Dark)
        .build(&window)
        .map_err(|e| {
            format!(
                "Could not start the WebView2 runtime: {e}\n\n\
                 Epic Account Manager needs the Microsoft Edge WebView2 Runtime \
                 (preinstalled on Windows 11 and current Windows 10)."
            )
        })?;

    // Safety net: never leave the window hidden if the load event does not arrive.
    let fallback = proxy.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        let _ = fallback.send_event(UserEvent::Show);
    });

    event_loop.run(move |event, _target, control_flow| {
        let _keep_alive = &context;
        let _keep_tray_alive = &tray_icon;
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Reply { id, json }) => {
                let _ = webview.evaluate_script(&format!("window.__eamReply({id},{json})"));
            }
            Event::UserEvent(UserEvent::Show) => {
                if !window.is_visible() {
                    window.set_visible(true);
                }
                window.set_focus();
            }
            Event::UserEvent(UserEvent::TrayMenu(event)) => {
                if event.id == "refresh-stw" {
                    let locale = tray_missions.as_ref().map(|data| data.locale.clone()).unwrap_or_else(|| "en".into());
                    let app = Arc::clone(&app);
                    let refresh_proxy = proxy.clone();
                    std::thread::spawn(move || {
                        let reply = app.call("refreshStw", &json!({ "lang": locale }));
                        if reply.get("ok").and_then(Value::as_bool) == Some(true) {
                            let _ = refresh_proxy.send_event(UserEvent::TrayState { state: reply["data"].clone(), sync_ui: true });
                        } else {
                            let _ = refresh_proxy.send_event(UserEvent::TrayRefreshFailed);
                        }
                    });
                } else if event.id == "show-window" {
                    let _ = proxy.send_event(UserEvent::Show);
                } else if event.id == "exit-app" {
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(UserEvent::TrayClick(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }))
            | Event::UserEvent(UserEvent::TrayClick(TrayIconEvent::DoubleClick { .. })) => {
                let _ = proxy.send_event(UserEvent::Show);
            }
            Event::UserEvent(UserEvent::TrayState { state, sync_ui }) => {
                tray_missions = tray_missions_from_state(&state);
                match tray_menu(tray_missions.as_ref(), false) {
                    Ok(menu) => tray_icon.set_menu(Some(Box::new(menu))),
                    Err(error) => eprintln!("Could not update the tray menu: {error}"),
                }
                if sync_ui {
                    let script = format!(
                        "window.dispatchEvent(new CustomEvent('eam:stw-state', {{ detail: {} }}))",
                        state
                    );
                    if let Err(error) = webview.evaluate_script(&script) {
                        eprintln!("Could not update Save the World missions in the app: {error}");
                    }
                }
            }
            Event::UserEvent(UserEvent::TrayRefreshFailed) => {
                match tray_menu(tray_missions.as_ref(), true) {
                    Ok(menu) => tray_icon.set_menu(Some(Box::new(menu))),
                    Err(error) => eprintln!("Could not update the tray menu: {error}"),
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => window.set_visible(false),
            _ => {}
        }
    })
}
