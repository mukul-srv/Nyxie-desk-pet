//! Nyxie's native app window: frameless WebView2 around the local app
//! (http://localhost:7777). Started as `nyxie.exe --app` by the running pet.

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::WindowBuilderExtWindows;
use tao::window::{Icon, WindowBuilder};
use wry::WebViewBuilder;

const TITLE: &str = "Nyxie";
const URL: &str = "http://localhost:7777/?native=1";

enum Ui {
    Drag,
    Min,
    Max,
    Close,
    Notifications,
    RequestMicrophone,
    MicrophoneSettings,
}

/// Brings an already open app window forward. Returns true if one existed.
fn focus_existing() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };
    let title: Vec<u16> = "Nyxie".encode_utf16().chain(Some(0)).collect();
    let class: Vec<u16> = "NyxieAppWindow".encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = FindWindowW(class.as_ptr(), title.as_ptr());
        if h.is_null() {
            return false;
        }
        ShowWindow(h, SW_RESTORE);
        SetForegroundWindow(h);
    }
    true
}

/// Black rounded tile with Nyxie's final canonical idle pose.
fn icon() -> Option<Icon> {
    const N: u32 = 64;
    let source = image::load_from_memory(crate::pet_motion::CANONICAL_PNG)
        .ok()?
        .to_rgba8();
    let max_side = source.width().max(source.height()).max(1) as f32;
    let scale = 54.0 / max_side;
    let (width, height) = (
        (source.width() as f32 * scale).round().max(1.0) as u32,
        (source.height() as f32 * scale).round().max(1.0) as u32,
    );
    let sprite = image::imageops::resize(
        &source,
        width,
        height,
        image::imageops::FilterType::Lanczos3,
    );
    let mut tile = image::RgbaImage::from_pixel(N, N, image::Rgba([8, 11, 5, 255]));
    image::imageops::overlay(
        &mut tile,
        &sprite,
        ((N - width) / 2) as i64,
        ((N - height) / 2) as i64,
    );
    Icon::from_rgba(tile.into_raw(), N, N).ok()
}

pub fn run() {
    if focus_existing() {
        return;
    }
    if !crate::win::single_instance("Local\\NyxiePlannerWindow") {
        // The first launch may still be starting WebView2 and creating its window.
        for _ in 0..25 {
            if focus_existing() { break; }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        return;
    }
    let event_loop = EventLoopBuilder::<Ui>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = match WindowBuilder::new()
        .with_title(TITLE)
        .with_window_classname("NyxieAppWindow")
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_inner_size(LogicalSize::new(1240.0, 820.0))
        .with_min_inner_size(LogicalSize::new(760.0, 520.0))
        .with_window_icon(icon())
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            crate::log(&format!("app window failed: {e}"));
            return;
        }
    };

    let webview = WebViewBuilder::new()
        .with_url(URL)
        .with_background_color((0, 0, 0, 255))
        .with_devtools(cfg!(debug_assertions))
        .with_new_window_req_handler(|url, _| {
            if url.starts_with("http://") || url.starts_with("https://") {
                let _ = std::process::Command::new("explorer").arg(&url).spawn();
            }
            wry::NewWindowResponse::Deny
        })
        .with_ipc_handler(move |req| {
            let ev = match req.body().as_str() {
                "drag" => Ui::Drag,
                "min" => Ui::Min,
                "max" => Ui::Max,
                "close" => Ui::Close,
                "notifications" => Ui::Notifications,
                "request-microphone" => Ui::RequestMicrophone,
                "microphone-settings" => Ui::MicrophoneSettings,
                _ => return,
            };
            let _ = proxy.send_event(ev);
        })
        .build(&window);
    let _webview = match webview {
        Ok(w) => w,
        Err(e) => {
            crate::log(&format!("webview failed (WebView2 missing?): {e}"));
            return;
        }
    };

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Ui::Drag) => {
                let _ = window.drag_window();
            }
            Event::UserEvent(Ui::Min) => window.set_minimized(true),
            Event::UserEvent(Ui::Max) => window.set_maximized(!window.is_maximized()),
            Event::UserEvent(Ui::Close)
            | Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *flow = ControlFlow::Exit,
            Event::UserEvent(Ui::Notifications) => match crate::notifications::request_access() {
                Ok(status) => crate::log(&format!("notification access request: {status}")),
                Err(e) => crate::log(&format!("notification access request failed: {e}")),
            },
            Event::UserEvent(Ui::RequestMicrophone) => {
                match crate::voice::request_microphone_access_async() {
                    Ok(()) => crate::log(
                        "Windows microphone permission request started from Nyxie's app window.",
                    ),
                    Err(e) => crate::log(&format!(
                        "Windows microphone permission request failed: {e}"
                    )),
                }
            }
            Event::UserEvent(Ui::MicrophoneSettings) => {
                if let Err(e) = std::process::Command::new("explorer.exe")
                    .arg("ms-settings:privacy-microphone")
                    .spawn()
                {
                    crate::log(&format!("could not open Windows microphone settings: {e}"));
                }
            }
            _ => {}
        }
    });
}
