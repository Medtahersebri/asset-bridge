use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::{Icon, WindowBuilder};
use wry::WebViewBuilder;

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

    let event_loop = EventLoop::new();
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
        .build(&window)
        .map_err(|e| format!("Failed to create WebView: {}", e))?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
}
