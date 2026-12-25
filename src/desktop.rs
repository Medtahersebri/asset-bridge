use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, WindowBuilder};
use wry::WebViewBuilder;

#[derive(Debug, Clone, Copy)]
pub enum DesktopCmd {
    Drag,
    Minimize,
    Maximize,
    Close,
}

static DESKTOP_PROXY: OnceLock<Mutex<Option<EventLoopProxy<DesktopCmd>>>> = OnceLock::new();

fn parse_desktop_cmd(action: &str) -> Option<DesktopCmd> {
    match action.trim() {
        "drag" => Some(DesktopCmd::Drag),
        "minimize" => Some(DesktopCmd::Minimize),
        "maximize" => Some(DesktopCmd::Maximize),
        "close" => Some(DesktopCmd::Close),
        _ => None,
    }
}

/// Dispatch a window control action to the active `tao` desktop event loop, if running.
pub fn dispatch_window_action(action: &str) -> bool {
    let Some(cmd) = parse_desktop_cmd(action) else {
        return false;
    };
    let Some(lock) = DESKTOP_PROXY.get() else {
        return false;
    };
    if let Ok(guard) = lock.lock()
        && let Some(proxy) = guard.as_ref()
    {
        return proxy.send_event(cmd).is_ok();
    }
    false
}

fn load_app_icon() -> Option<Icon> {
    let bytes = include_bytes!("../assets/logo.ico");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Icon::from_rgba(img.into_raw(), width, height).ok()
}

fn is_port_listening(port: u16) -> bool {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    TcpStream::connect_timeout(&addr, Duration::from_millis(120)).is_ok()
}

#[cfg(target_os = "windows")]
fn apply_windows_frame_style(window: &tao::window::Window) {
    use tao::platform::windows::WindowExtWindows;
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            attr: u32,
            attr_value: *const i32,
            attr_size: u32,
        ) -> i32;
    }
    let hwnd = window.hwnd();
    unsafe {
        let dark: i32 = 1;
        DwmSetWindowAttribute(hwnd, 20, &dark, 4);
        let corner_round: i32 = 2;
        DwmSetWindowAttribute(hwnd, 33, &corner_round, 4);
        let border_color: i32 = 0x001a1816;
        DwmSetWindowAttribute(hwnd, 34, &border_color, 4);
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_windows_frame_style(_window: &tao::window::Window) {}

fn open_external_url(url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let _ = std::process::Command::new("cmd")
            .args(["/c", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// Launch Asset Bridge in a borderless native desktop window backed by WebView2/WebView.
pub fn run_desktop(
    port: u16,
    dist: PathBuf,
    library_path: PathBuf,
    type_map: PathBuf,
) -> Result<(), String> {
    if !is_port_listening(port) {
        std::thread::spawn(move || {
            if let Err(e) = crate::server::serve_with_options(port, dist, library_path, type_map) {
                eprintln!("Server failed: {}", e);
            }
        });
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline {
            if is_port_listening(port) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    let event_loop = EventLoopBuilder::<DesktopCmd>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let ipc_proxy = proxy.clone();
    if let Ok(mut guard) = DESKTOP_PROXY.get_or_init(|| Mutex::new(None)).lock() {
        *guard = Some(proxy);
    }

    let mut builder = WindowBuilder::new()
        .with_title("Asset Bridge")
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(1360.0, 860.0))
        .with_min_inner_size(LogicalSize::new(960.0, 620.0));
    if let Some(icon) = load_app_icon() {
        builder = builder.with_window_icon(Some(icon));
    }
    let window = builder
        .build(&event_loop)
        .map_err(|e| format!("Failed to create desktop window: {}", e))?;

    apply_windows_frame_style(&window);

    let url = format!("http://127.0.0.1:{}/?app=1", port);
    let _webview = WebViewBuilder::new()
        .with_url(&url)
        .with_background_color((10, 11, 13, 255))
        .with_ipc_handler(move |req| {
            if let Some(cmd) = parse_desktop_cmd(req.body()) {
                let _ = ipc_proxy.send_event(cmd);
            }
        })
        .with_new_window_req_handler(|url, _| {
            open_external_url(&url);
            wry::NewWindowResponse::Deny
        })
        .build(&window)
        .map_err(|e| format!("Failed to create WebView: {}", e))?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(cmd) => match cmd {
                DesktopCmd::Drag => {
                    let _ = window.drag_window();
                }
                DesktopCmd::Minimize => {
                    window.set_minimized(true);
                }
                DesktopCmd::Maximize => {
                    window.set_maximized(!window.is_maximized());
                }
                DesktopCmd::Close => {
                    *control_flow = ControlFlow::Exit;
                }
            },
            _ => {}
        }
    });
}
