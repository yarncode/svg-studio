mod app;
mod editor;
mod export;
mod fonts;
mod gpu;
mod mcp;
mod render;
mod shortcuts;
mod store;
mod svg_doc;

use gpui_kit::*;

fn main() {
    if mcp::maybe_run_bridge() {
        return;
    }
    let initial = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from);
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            fonts::install(cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1360.), px(860.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("SVG Studio".into()),
                    ..gpui_kit::component::TitleBar::title_bar_options()
                }),
                ..gpui_kit::component::TitleBar::window_options()
            };

            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(move |cx| app::SvgStudioApp::new(window, cx, initial))
            })
            .detach_and_log_err(cx);
        });
}
