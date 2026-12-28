use std::borrow::Cow;

use gpui_kit::component::theme::Theme;
use gpui_kit::{App, px};

const UI_FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/BeVietnamPro-Regular.ttf");

pub fn install(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![Cow::Borrowed(UI_FONT_BYTES)])
        .expect("failed to load bundled Be Vietnam Pro font");
    Theme::update(cx, |theme| {
        theme.font_family = "Be Vietnam Pro".into();
        theme.font_size = px(14.);
        theme.mono_font_size = px(12.);
    });
}
