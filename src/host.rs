//! wry & tao desktop window host for rust-md-viewer.

use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::WebViewBuilder;

use crate::bridge::{pywebview_shim_script, IpcMessage};
use crate::cli::Args;
use crate::config::{load_prefs, prefs_path, resolve_csv_aligned, resolve_font, resolve_style};
use crate::page::build_page;

#[derive(Debug)]
pub enum UiEvent {
    Eval(String),
    Quit,
}

pub fn run_host(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let event_loop: EventLoop<UiEvent> = EventLoopBuilder::with_user_event().build();
    let _proxy = event_loop.create_proxy();

    let prefs_file = prefs_path();
    let prefs = load_prefs(&prefs_file);
    let style = resolve_style(args.style.as_deref(), &prefs);
    let font = resolve_font(None, &prefs);
    let csv_aligned = resolve_csv_aligned(&prefs);
    let zoom = 1.0;

    let html_content = build_page(style, font, zoom, csv_aligned);
    let shim = pywebview_shim_script();

    let window = WindowBuilder::new()
        .with_title("md-view")
        .with_inner_size(tao::dpi::LogicalSize::new(1100.0, 820.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(420.0, 320.0))
        .build(&event_loop)?;

    let _webview = WebViewBuilder::new()
        .with_initialization_script(shim)
        .with_ipc_handler(|request| {
            if let Ok(msg) = serde_json::from_str::<IpcMessage>(request.body()) {
                let _ = msg;
            }
        })
        .with_html(&html_content)
        .build(&window)?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UiEvent::Quit) => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UiEvent::Eval(_script)) => {
                // evaluate script in webview when implemented
            }
            _ => {}
        }
    });
}
