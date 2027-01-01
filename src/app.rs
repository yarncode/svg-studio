use crate::editor::{self, CopiedItem, EditorHandle, EditorItem, EditorState};
use crate::gpu;
use crate::render;
use crate::shortcuts::{self, ShortcutAction, ShortcutConfig};
use crate::store::AppStore;
use crate::svg_doc::SvgDoc;
use gpui_kit::assets::IconName;
use gpui_kit::base::{ElementExt as _, StyledExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{
    Editor, EditorState as CodeEditorState, Input, InputEvent, InputState,
};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IndexPath, Sizable as _, TitleBar,
    VirtualListScrollHandle, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::ScrollHandle;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Bounds, ClickEvent, Context, CursorStyle, Entity, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, Pixels, Render, RenderImage,
    ScrollDelta, ScrollEvent, ScrollStrategy, Size, StatefulInteractiveElement as _, Styled,
    StyledImage as _, Subscription, Window, div, img, px, size,
};
use crate::mcp::{self, McpShared, McpUiCommand};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone)]
enum FileHistoryEntry {
    SoftDelete {
        path: PathBuf,
        before: HashSet<usize>,
        after: HashSet<usize>,
    },
    FileContent {
        path: PathBuf,
        before: String,
        after: String,
        desc: String,
    },
}

#[derive(Clone, PartialEq)]
struct PreviewKey {
    path: PathBuf,
    bw: i32,
    bh: i32,
    zoom: i32,
    pan_x: i32,
    pan_y: i32,
    sf: i32,
    tree_gen: u64,
}

#[derive(Clone, PartialEq)]
struct HighlightKey {
    path: PathBuf,
    bw: i32,
    bh: i32,
    zoom: i32,
    pan_x: i32,
    pan_y: i32,
    sf: i32,
    selected: Vec<usize>,
    hovered: Option<usize>,
}

impl HighlightKey {
    fn same_view(&self, other: &HighlightKey) -> bool {
        self.path == other.path
            && self.bw == other.bw
            && self.bh == other.bh
            && self.zoom == other.zoom
            && self.pan_x == other.pan_x
            && self.pan_y == other.pan_y
            && self.sf == other.sf
    }

    fn matches_preview(&self, preview: &PreviewKey) -> bool {
        self.path == preview.path
            && self.bw == preview.bw
            && self.bh == preview.bh
            && self.zoom == preview.zoom
            && self.pan_x == preview.pan_x
            && self.pan_y == preview.pan_y
            && self.sf == preview.sf
    }
}

#[derive(Clone)]
struct ContextMenuState {
    pos: (f32, f32),
    object: usize,
}

#[derive(Clone)]
struct LeftMenuState {
    pos: (f32, f32),
    path: PathBuf,
    is_dir: bool,
}

const EDITOR_STATE_KEY: &str = "editor_state_v1";
const EDITOR_OPEN_KEY: &str = "editor_open_v1";
const EDITOR_BG_MODE_KEY: &str = "editor_bg_mode_v1";
const EDITOR_BG_COLOR_KEY: &str = "editor_bg_color_v1";
const EDITOR_BG_IMAGE_KEY: &str = "editor_bg_image_v1";
const EDITOR_BG_RECT_KEY: &str = "editor_bg_rect_v1";
const EDITOR_BG_LOCK_KEY: &str = "editor_bg_aspect_lock_v1";

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorBgMode {
    Transparent,
    Color,
    Image,
}

impl EditorBgMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Transparent => "transparent",
            Self::Color => "color",
            Self::Image => "image",
        }
    }
    fn from_str(s: &str) -> Self {
        match s {
            "color" => Self::Color,
            "image" => Self::Image,
            _ => Self::Transparent,
        }
    }
}

const EDITOR_CANVAS_PRESETS: &[(&str, f32, f32)] = &[
    ("800 × 600", 800.0, 600.0),
    ("1200 × 800", 1200.0, 800.0),
    ("1920 × 1080", 1920.0, 1080.0),
    ("1080 × 1080", 1080.0, 1080.0),
    ("1080 × 1920", 1080.0, 1920.0),
    ("512 × 512", 512.0, 512.0),
    ("Custom", 0.0, 0.0),
];

fn editor_canvas_preset_labels() -> Vec<String> {
    EDITOR_CANVAS_PRESETS
        .iter()
        .map(|(label, _, _)| (*label).to_string())
        .collect()
}

fn editor_canvas_preset_index(w: f32, h: f32) -> IndexPath {
    let found = EDITOR_CANVAS_PRESETS
        .iter()
        .enumerate()
        .find(|(_, (_, pw, ph))| *pw > 0.0 && (*pw - w).abs() < 0.5 && (*ph - h).abs() < 0.5)
        .map(|(i, _)| i)
        .unwrap_or(EDITOR_CANVAS_PRESETS.len() - 1);
    IndexPath::new(found)
}

#[cfg(target_os = "windows")]
fn mouse_button_down(vk: i32) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(vk: i32) -> i16;
    }
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

#[cfg(not(target_os = "windows"))]
fn mouse_button_down(_vk: i32) -> bool {
    true
}

fn left_mouse_down() -> bool {
    mouse_button_down(0x01)
}

fn middle_mouse_down() -> bool {
    mouse_button_down(0x04)
}

fn escape_xml_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_xml_attr(s: &str) -> String {
    escape_xml_text(s)
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn round_rect(rect: [f32; 4]) -> [f32; 4] {
    [
        (rect[0] * 100.0).round() / 100.0,
        (rect[1] * 100.0).round() / 100.0,
        (rect[2] * 100.0).round() / 100.0,
        (rect[3] * 100.0).round() / 100.0,
    ]
}

fn clock_hms() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        % 86400;
    format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
}

fn find_editor_item(items: &[EditorItem], id: u64) -> Option<&EditorItem> {
    for item in items {
        if item.id == id {
            return Some(item);
        }
        if let Some(found) = find_editor_item(&item.children, id) {
            return Some(found);
        }
    }
    None
}

fn enforce_bg_aspect(rect: [f32; 4], dims: Option<(u32, u32)>) -> [f32; 4] {
    let Some((iw, ih)) = dims else {
        return rect;
    };
    if iw == 0 || ih == 0 {
        return rect;
    }
    let aspect = iw as f32 / ih as f32;
    let [x, y, w, h] = rect;
    let rect_aspect = w / h.max(1e-6);
    if (rect_aspect - aspect).abs() <= 0.001 {
        return rect;
    }
    if rect_aspect > aspect {
        let new_w = h * aspect;
        [x + (w - new_w) * 0.5, y, new_w, h]
    } else {
        let new_h = w / aspect;
        [x, y + (h - new_h) * 0.5, w, new_h]
    }
}

fn fit_bg_rect_to_canvas(
    cw: f32,
    ch: f32,
    dims: Option<(u32, u32)>,
    locked: bool,
) -> [f32; 4] {
    if locked {
        if let Some((iw, ih)) = dims {
            if iw > 0 && ih > 0 {
                let iw = iw as f32;
                let ih = ih as f32;
                let scale = (cw / iw).min(ch / ih);
                let w = (iw * scale).max(1.0);
                let h = (ih * scale).max(1.0);
                return [(cw - w) * 0.5, (ch - h) * 0.5, w, h];
            }
        }
    }
    [0.0, 0.0, cw, ch]
}

fn parse_hex_color(input: &str) -> Option<[u8; 3]> {
    let raw = input.trim().trim_start_matches('#');
    let hex = match raw.len() {
        3 => raw
            .chars()
            .flat_map(|c| [c, c])
            .collect::<String>(),
        6 => raw.to_string(),
        _ => return None,
    };
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

fn rgb_to_hsla(rgb: [u8; 3]) -> gpui_kit::Hsla {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-6 {
        return gpui_kit::hsla(0.0, 0.0, l, 1.0);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() < 1e-6 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    gpui_kit::hsla(h.clamp(0.0, 1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0), 1.0)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    if s <= 1e-6 {
        let v = (l.clamp(0.0, 1.0) * 255.0).round() as u8;
        return [v, v, v];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let channel = |mut t: f32| -> u8 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    [
        channel(h + 1.0 / 3.0),
        channel(h),
        channel(h - 1.0 / 3.0),
    ]
}

fn hsla_to_hex(color: gpui_kit::Hsla) -> String {
    let [r, g, b] = hsl_to_rgb(color.h, color.s, color.l);
    format!("#{:02x}{:02x}{:02x}", r, g, b)
}

fn make_checkerboard_image(w: u32, h: u32) -> Option<Arc<RenderImage>> {
    let w = w.max(1) as f32;
    let h = h.max(1) as f32;
    let scale = (512.0 / w.max(h)).min(1.0);
    let pw = ((w * scale).ceil() as u32).clamp(1, 512);
    let ph = ((h * scale).ceil() as u32).clamp(1, 512);
    let cell = (pw.min(ph) / 24).max(4);
    let mut data = vec![255u8; (pw * ph * 4) as usize];
    for y in 0..ph {
        for x in 0..pw {
            let dark = ((x / cell) + (y / cell)) % 2 == 0;
            let c = if dark { 205u8 } else { 236u8 };
            let i = ((y * pw + x) * 4) as usize;
            data[i] = c;
            data[i + 1] = c;
            data[i + 2] = c;
            data[i + 3] = 255;
        }
    }
    render::premul_rgba_to_render_image(data, pw, ph)
}

fn load_bg_render_image(path: &std::path::Path) -> Option<(Arc<RenderImage>, (u32, u32))> {
    let bytes = std::fs::read(path).ok()?;
    let image = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = image.dimensions();
    let mut data = image.into_raw();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as f32 / 255.0;
        if a < 1.0 {
            px[0] = (px[0] as f32 * a).round() as u8;
            px[1] = (px[1] as f32 * a).round() as u8;
            px[2] = (px[2] as f32 * a).round() as u8;
        }
    }
    Some((render::premul_rgba_to_render_image(data, w, h)?, (w, h)))
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16)
            | ((bytes[i + 1] as u32) << 8)
            | bytes[i + 2] as u32;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

fn background_image_data_uri(path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let image = image::load_from_memory(&bytes).ok()?;
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(format!("data:image/png;base64,{}", base64_encode(&png)))
}

#[allow(clippy::too_many_arguments)]
fn render_editor_png_pixmap(
    parser: &render::Parser,
    svg: &str,
    cw: f32,
    ch: f32,
    bg_color: Option<tiny_skia::Color>,
    bg_image: Option<&std::path::Path>,
    bg_rect: [f32; 4],
) -> Option<tiny_skia::Pixmap> {
    let tree = (parser)(svg).ok()?;
    let max_dim = cw.max(ch).clamp(64.0, 8192.0);
    let scale = (max_dim / cw.max(ch).max(1.0)).min(1.0).max(0.001);
    let pw = ((cw * scale).ceil() as u32).clamp(1, 8192);
    let ph = ((ch * scale).ceil() as u32).clamp(1, 8192);
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph)?;
    if let Some(path) = bg_image {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(img) = image::load_from_memory(&bytes) {
                let box_w = ((bg_rect[2] * scale).round() as u32).max(1);
                let box_h = ((bg_rect[3] * scale).round() as u32).max(1);
                let box_x = (bg_rect[0] * scale).round() as i32;
                let box_y = (bg_rect[1] * scale).round() as i32;
                let rgba = img.to_rgba8();
                let resized = image::imageops::resize(
                    &rgba,
                    box_w,
                    box_h,
                    image::imageops::FilterType::Triangle,
                );
                let src = resized.into_raw();
                let dest = pixmap.data_mut();
                for sy in 0..box_h {
                    let dy = box_y + sy as i32;
                    if dy < 0 || dy >= ph as i32 {
                        continue;
                    }
                    for sx in 0..box_w {
                        let dx = box_x + sx as i32;
                        if dx < 0 || dx >= pw as i32 {
                            continue;
                        }
                        let si = ((sy * box_w + sx) * 4) as usize;
                        let alpha = src[si + 3] as f32 / 255.0;
                        if alpha <= 0.0 {
                            continue;
                        }
                        let inv = 1.0 - alpha;
                        let di = ((dy as u32 * pw + dx as u32) * 4) as usize;
                        dest[di] = (src[si] as f32 * alpha + dest[di] as f32 * inv)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        dest[di + 1] = (src[si + 1] as f32 * alpha + dest[di + 1] as f32 * inv)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        dest[di + 2] = (src[si + 2] as f32 * alpha + dest[di + 2] as f32 * inv)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        dest[di + 3] = (src[si + 3] as f32 + dest[di + 3] as f32 * inv)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    } else if let Some(color) = bg_color {
        pixmap.fill(color);
    }
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(pixmap)
}

#[derive(Clone)]
struct EditorLayerImage {
    image: Arc<RenderImage>,
    px_w: u32,
    px_h: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Rendering,
    Shortcuts,
    AiAgent,
}

#[derive(Clone)]
struct AiActivityEntry {
    time: String,
    agent: String,
    tool: String,
    summary: String,
    ok: bool,
    approx_tokens: usize,
}

#[derive(Clone, Serialize, Deserialize)]
struct McpProfile {
    id: String,
    name: String,
    token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    http_config: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stdio_config: Option<String>,
}

#[derive(Clone)]
struct AiHighlight {
    rect: [f32; 4],
    until: Instant,
    color: u32,
}

#[derive(Default)]
struct AiVisualState {
    cursor_pos: Option<(f32, f32)>,
    cursor_target: Option<(f32, f32)>,
    label: Option<String>,
    label_until: Option<Instant>,
    ripple: Option<((f32, f32), Instant)>,
    highlights: Vec<AiHighlight>,
    toast: Option<(String, Instant)>,
}

#[derive(Clone, PartialEq, Eq)]
enum EditorModal {
    Export,
    Background,
    Rename(u64),
    RenameProfile(String),
    EditMcpConfig(String),
    NewConfirm,
}

enum EditorLayerRowData {
    Item {
        id: u64,
        root_id: u64,
        depth: usize,
        label: String,
        has_children: bool,
        expanded: bool,
    },
    Raw {
        group_id: u64,
        obj_id: usize,
        root_id: u64,
        label: String,
        indent: f32,
    },
}

fn editor_item_row_key(id: u64) -> u64 {
    id
}

fn editor_raw_row_key(group_id: u64, obj_id: usize) -> u64 {
    (1u64 << 63)
        | ((group_id & 0x7fff_ffff) << 32)
        | ((obj_id as u64) & 0xffff_ffff)
}

fn collect_editor_layer_rows(
    item: &EditorItem,
    depth: usize,
    root_id: u64,
    expanded: &HashSet<u64>,
    out: &mut Vec<EditorLayerRowData>,
) {
    let has_children = !item.sub_nodes.is_empty() || !item.children.is_empty();
    let is_expanded = expanded.contains(&item.id);
    out.push(EditorLayerRowData::Item {
        id: item.id,
        root_id,
        depth,
        label: item.name.clone(),
        has_children,
        expanded: is_expanded,
    });
    if !is_expanded {
        return;
    }
    let included: HashSet<usize> = item.sub_nodes.iter().map(|s| s.obj_id).collect();
    let mut raw_by_parent: HashMap<Option<usize>, Vec<&crate::editor::EditorSubNode>> =
        HashMap::new();
    for sub in &item.sub_nodes {
        let key = sub.parent_obj.filter(|p| included.contains(p));
        raw_by_parent.entry(key).or_default().push(sub);
    }
    for list in raw_by_parent.values_mut() {
        list.sort_by_key(|s| s.start);
    }
    let mut kids_by_parent: HashMap<Option<usize>, Vec<(usize, &EditorItem)>> = HashMap::new();
    for (idx, child) in item.children.iter().enumerate() {
        let anchor = child
            .anchor
            .unwrap_or_else(|| item.inner_svg.len())
            .min(item.inner_svg.len());
        let mut best: Option<&crate::editor::EditorSubNode> = None;
        for sub in &item.sub_nodes {
            if matches!(sub.tag.as_str(), "g" | "a" | "switch")
                && sub.start <= anchor
                && anchor <= sub.end
            {
                let better = match best {
                    None => true,
                    Some(b) => {
                        sub.end.saturating_sub(sub.start) < b.end.saturating_sub(b.start)
                    }
                };
                if better {
                    best = Some(sub);
                }
            }
        }
        kids_by_parent
            .entry(best.map(|s| s.obj_id))
            .or_default()
            .push((idx, child));
    }
    for list in kids_by_parent.values_mut() {
        list.sort_by(|a, b| {
            let aa = a.1.anchor.unwrap_or(usize::MAX);
            let ba = b.1.anchor.unwrap_or(usize::MAX);
            ba.cmp(&aa).then(b.0.cmp(&a.0))
        });
    }
    emit_raw_container(
        None,
        item,
        depth,
        root_id,
        expanded,
        &raw_by_parent,
        &kids_by_parent,
        out,
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_raw_container<'a>(
    parent_key: Option<usize>,
    item: &'a EditorItem,
    depth: usize,
    root_id: u64,
    expanded: &HashSet<u64>,
    raw_by_parent: &HashMap<Option<usize>, Vec<&'a crate::editor::EditorSubNode>>,
    kids_by_parent: &HashMap<Option<usize>, Vec<(usize, &'a EditorItem)>>,
    out: &mut Vec<EditorLayerRowData>,
) {
    let empty_raw: Vec<&crate::editor::EditorSubNode> = Vec::new();
    let raw_list = raw_by_parent.get(&parent_key).unwrap_or(&empty_raw);
    let empty_kids: Vec<(usize, &EditorItem)> = Vec::new();
    let kids = kids_by_parent.get(&parent_key).unwrap_or(&empty_kids);
    let mut kid_idx = 0usize;
    // raw_list is in document order (bottom to top); iterate reversed so the
    // top-most raw nodes are listed first, matching the top-level layer list.
    for raw in raw_list.iter().rev() {
        while kid_idx < kids.len() {
            let child = kids[kid_idx].1;
            let anchor = child.anchor.unwrap_or(usize::MAX);
            if anchor > raw.start {
                collect_editor_layer_rows(child, depth + 1, root_id, expanded, out);
                kid_idx += 1;
            } else {
                break;
            }
        }
        out.push(EditorLayerRowData::Raw {
            group_id: item.id,
            obj_id: raw.obj_id,
            root_id,
            label: format!("{} [{}]", raw.label, raw.tag),
            indent: depth as f32 * 14.0 + raw.depth as f32 * 12.0 + 14.0,
        });
        if raw_by_parent.contains_key(&Some(raw.obj_id))
            || kids_by_parent.contains_key(&Some(raw.obj_id))
        {
            emit_raw_container(
                Some(raw.obj_id),
                item,
                depth,
                root_id,
                expanded,
                raw_by_parent,
                kids_by_parent,
                out,
            );
        }
    }
    while kid_idx < kids.len() {
        collect_editor_layer_rows(kids[kid_idx].1, depth + 1, root_id, expanded, out);
        kid_idx += 1;
    }
}

#[derive(Clone)]
struct PendingDelete {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    title: String,
    desc: String,
}

#[derive(Clone)]
enum ThumbState {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

pub struct SvgStudioApp {
    store: Option<AppStore>,
    parser: render::Parser,
    folder: Option<PathBuf>,
    subfolders: Vec<PathBuf>,
    folder_name_input: Entity<InputState>,
    files: Vec<PathBuf>,
    filter_input: Entity<InputState>,
    filtered_files: Rc<Vec<PathBuf>>,
    file_sizes: Rc<Vec<Size<Pixels>>>,
    file_scroll: VirtualListScrollHandle,
    selected_file: Option<PathBuf>,
    selected_file_sig: Option<(u64, u128)>,
    file_bytes: Option<u64>,
    merge_checked: HashSet<PathBuf>,
    checked_folders: HashSet<PathBuf>,
    left_menu: Option<LeftMenuState>,
    pending_delete: Option<PendingDelete>,
    thumbs: HashMap<PathBuf, ThumbState>,

    doc: Option<Arc<SvgDoc>>,
    tree: Option<Arc<usvg::Tree>>,
    doc_gpu_ok: bool,
    load_gen: u64,
    doc_loading: Option<PathBuf>,
    render_choice: gpu::RenderBackendChoice,
    settings_open: bool,
    render_select: Entity<SelectState<Vec<String>>>,
    render_options: Vec<String>,
    gpu_adapters: Vec<gpu::GpuAdapterChoice>,
    gpu_active: Option<String>,
    gpu_error: Option<String>,
    gpu_busy: bool,
    gpu_config_started: bool,
    gpu_config_gen: u64,

    preview_image: Option<Arc<RenderImage>>,
    preview_px: [u32; 2],
    preview_key: Option<PreviewKey>,
    preview_in_flight: Option<PreviewKey>,
    highlight_image: Option<Arc<RenderImage>>,
    highlight_rect: [u32; 4],
    highlight_key: Option<HighlightKey>,
    highlight_want: Option<HighlightKey>,
    highlight_in_flight: Option<HighlightKey>,
    zoom: f32,
    pan_x: f32,
    pan_y: f32,
    canvas_bounds: Option<Bounds<Pixels>>,
    panning: bool,
    pan_last: Option<(f32, f32)>,
    marquee: Option<((f32, f32), (f32, f32))>,
    marquee_additive: bool,
    hovered_object: Option<usize>,
    context_menu: Option<ContextMenuState>,

    selected_objects: HashSet<usize>,
    last_selected_object: Option<usize>,
    hidden_objects: HashSet<usize>,
    soft_deleted_objects: HashSet<usize>,
    hide_gen: u64,
    tree_gen: u64,
    visible_objects: Rc<Vec<usize>>,
    collapsed: HashSet<usize>,
    object_sizes: Rc<Vec<Size<Pixels>>>,
    object_scroll: VirtualListScrollHandle,

    focus_handle: FocusHandle,
    shortcuts: ShortcutConfig,
    capturing_shortcut: Option<ShortcutAction>,
    clipboard: Vec<CopiedItem>,
    file_undo_stack: Vec<FileHistoryEntry>,
    file_redo_stack: Vec<FileHistoryEntry>,

    editor_open: bool,
    editor: EditorState,
    editor_render_plan: Vec<editor::EditorRenderFragment>,
    editor_plan_sig: u64,
    editor_layer_images: HashMap<u64, EditorLayerImage>,
    editor_layer_in_flight: HashMap<u64, (u32, u32)>,
    editor_layer_session: u64,
    editor_save_gen: u64,
    editor_save_running: bool,
    editor_zoom: f32,
    editor_pan_x: f32,
    editor_pan_y: f32,
    editor_canvas_bounds: Option<Bounds<Pixels>>,
    editor_dragging: bool,
    editor_drag_last: Option<(f32, f32)>,
    editor_drag_start: Option<(f32, f32)>,
    editor_drag_start_bounds: Option<[f32; 4]>,
    editor_drag_undo_pushed: bool,
    editor_resizing: Option<(EditorHandle, [f32; 4], Vec<EditorItem>)>,
    editor_hover_item: Option<u64>,
    editor_expanded: HashSet<u64>,
    editor_layer_drag: Option<u64>,
    editor_layer_drag_undo_pushed: bool,
    editor_layer_row_bounds: HashMap<u64, (f32, f32)>,
    editor_layers_scroll: ScrollHandle,
    editor_layer_pointer: Option<(f32, f32)>,
    editor_layer_autoscroll_running: bool,
    editor_panning: bool,
    editor_pan_last: Option<(f32, f32)>,
    editor_modal: Option<EditorModal>,
    editor_rename_input: Entity<InputState>,
    settings_tab: SettingsTab,
    mcp_server: Option<mcp::McpServer>,
    mcp_shared: Arc<McpShared>,
    mcp_cmd_tx: async_channel::Sender<McpUiCommand>,
    mcp_profiles: Vec<McpProfile>,
    mcp_port: Option<u16>,
    mcp_enabled: bool,
    mcp_profile_name_input: Entity<InputState>,
    mcp_config_editor: Entity<CodeEditorState>,
    mcp_config_edit_stdio: bool,
    revision: u64,
    mcp_in_action: bool,
    ai_show_cursor: bool,
    ai_show_overlay: bool,
    ai_animation_speed: f32,
    ai_reduced_motion: bool,
    ai_activity: VecDeque<AiActivityEntry>,
    ai_visual: AiVisualState,
    ai_anim_running: bool,
    editor_canvas_select: Entity<SelectState<Vec<String>>>,
    editor_canvas_w_input: Entity<InputState>,
    editor_canvas_h_input: Entity<InputState>,
    editor_export_bg_input: Entity<InputState>,
    editor_bg_mode: EditorBgMode,
    editor_bg_color_hex: String,
    editor_bg_picker: Entity<ColorPickerState>,
    editor_bg_image_path: Option<PathBuf>,
    editor_bg_image: Option<Arc<RenderImage>>,
    editor_bg_image_dims: Option<(u32, u32)>,
    editor_bg_aspect_lock: bool,
    editor_bg_rect: [f32; 4],
    editor_bg_selected: bool,
    editor_bg_dragging: bool,
    editor_bg_drag_start: Option<(f32, f32)>,
    editor_bg_drag_rect: Option<[f32; 4]>,
    editor_bg_resizing: Option<(EditorHandle, [f32; 4])>,
    editor_checkerboard: Option<((u32, u32), Arc<RenderImage>)>,

    scan_gen: u64,
    watch_gen: u64,
    scanning: bool,
    pending_initial: Option<PathBuf>,

    status: String,
    _subscriptions: Vec<Subscription>,
}

impl SvgStudioApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, initial: Option<PathBuf>) -> Self {
        let filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search by file name..."));
        let subscription = cx.subscribe_in(
            &filter_input,
            window,
            |this: &mut Self, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let needle = state.read(cx).value().to_lowercase();
                    this.apply_filter(needle.trim());
                    cx.notify();
                }
            },
        );

        let folder_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Subfolder name..."));
        let editor_rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Enter layer name..."));
        let rename_subscription = cx.subscribe_in(
            &editor_rename_input,
            window,
            |this: &mut Self, _state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.commit_editor_rename(window, cx);
                }
            },
        );

        let store = AppStore::open();
        let shortcuts = ShortcutConfig::load(store.as_ref());
        let editor = store
            .as_ref()
            .and_then(|s| s.get(EDITOR_STATE_KEY))
            .and_then(|json| EditorState::from_persisted_json(&json))
            .unwrap_or_default();
        let editor_open = store
            .as_ref()
            .and_then(|s| s.get(EDITOR_OPEN_KEY))
            .map(|v| v == "1")
            .unwrap_or(!editor.items.is_empty());
        let editor_bg_mode = store
            .as_ref()
            .and_then(|s| s.get(EDITOR_BG_MODE_KEY))
            .map(|v| EditorBgMode::from_str(&v))
            .unwrap_or(EditorBgMode::Transparent);
        let editor_bg_color_hex = store
            .as_ref()
            .and_then(|s| s.get(EDITOR_BG_COLOR_KEY))
            .filter(|v| parse_hex_color(v).is_some())
            .unwrap_or_else(|| String::from("#ffffff"));
        let editor_bg_image_path = store
            .as_ref()
            .and_then(|s| s.get(EDITOR_BG_IMAGE_KEY))
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_file());
        let editor_bg_aspect_lock = store
            .as_ref()
            .and_then(|s| s.get(EDITOR_BG_LOCK_KEY))
            .map(|v| v != "0")
            .unwrap_or(true);
        let loaded_bg = editor_bg_image_path
            .as_deref()
            .and_then(load_bg_render_image);
        let (editor_bg_image, editor_bg_image_dims) = match loaded_bg {
            Some((img, dims)) => (Some(img), Some(dims)),
            None => (None, None),
        };
        let mut editor_bg_rect = store
            .as_ref()
            .and_then(|s| s.get(EDITOR_BG_RECT_KEY))
            .and_then(|v| {
                let nums: Vec<f32> = v
                    .split(',')
                    .filter_map(|p| p.trim().parse::<f32>().ok())
                    .collect();
                if nums.len() == 4 && nums[2] > 1.0 && nums[3] > 1.0 {
                    Some([nums[0], nums[1], nums[2], nums[3]])
                } else {
                    None
                }
            })
            .unwrap_or([0.0, 0.0, editor.canvas_w, editor.canvas_h]);
        if editor_bg_aspect_lock {
            if let Some((iw, ih)) = editor_bg_image_dims {
                if iw > 0 && ih > 0 {
                    let aspect = iw as f32 / ih as f32;
                    let rect_aspect = editor_bg_rect[2] / editor_bg_rect[3].max(1e-6);
                    if (rect_aspect - aspect).abs() > 0.005 {
                        if rect_aspect > aspect {
                            let new_w = editor_bg_rect[3] * aspect;
                            editor_bg_rect[0] += (editor_bg_rect[2] - new_w) * 0.5;
                            editor_bg_rect[2] = new_w;
                        } else {
                            let new_h = editor_bg_rect[2] / aspect;
                            editor_bg_rect[1] += (editor_bg_rect[3] - new_h) * 0.5;
                            editor_bg_rect[3] = new_h;
                        }
                    }
                }
            }
        }
        let bg_rgb = parse_hex_color(&editor_bg_color_hex).unwrap_or([255, 255, 255]);
        let canvas_options = editor_canvas_preset_labels();
        let canvas_index = Some(editor_canvas_preset_index(editor.canvas_w, editor.canvas_h));
        let editor_canvas_select = cx.new(|cx| {
            SelectState::new(canvas_options.clone(), canvas_index, window, cx)
        });
        let canvas_select_subscription = cx.subscribe_in(
            &editor_canvas_select,
            window,
            |this: &mut Self, _state, event: &SelectEvent<Vec<String>>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.apply_editor_canvas_preset(value.clone(), window, cx);
                }
            },
        );
        let editor_canvas_w_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Width"));
        let editor_canvas_h_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Height"));
        let editor_export_bg_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("#ffffff"));
        editor_export_bg_input.update(cx, |state, cx| {
            state.set_value(editor_bg_color_hex.clone(), window, cx);
        });
        let editor_bg_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx).default_value(rgb_to_hsla(bg_rgb))
        });
        let w_subscription = cx.subscribe_in(
            &editor_canvas_w_input,
            window,
            |this: &mut Self, state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let raw = state.read(cx).value().to_string();
                    if let Ok(v) = raw.trim().parse::<f32>() {
                        if v.is_finite() && v >= 16.0 {
                            let v = v.round().clamp(16.0, 10000.0);
                            if (this.editor.canvas_w - v).abs() > 0.01 {
                                this.editor.canvas_w = v;
                                this.sync_canvas_select(window, cx);
                                this.schedule_editor_save(cx);
                                cx.notify();
                            }
                        }
                    }
                }
            },
        );
        let h_subscription = cx.subscribe_in(
            &editor_canvas_h_input,
            window,
            |this: &mut Self, state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let raw = state.read(cx).value().to_string();
                    if let Ok(v) = raw.trim().parse::<f32>() {
                        if v.is_finite() && v >= 16.0 {
                            let v = v.round().clamp(16.0, 10000.0);
                            if (this.editor.canvas_h - v).abs() > 0.01 {
                                this.editor.canvas_h = v;
                                this.sync_canvas_select(window, cx);
                                this.schedule_editor_save(cx);
                                cx.notify();
                            }
                        }
                    }
                }
            },
        );
        let bg_subscription = cx.subscribe_in(
            &editor_export_bg_input,
            window,
            |this: &mut Self, state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let raw = state.read(cx).value().to_string();
                    this.editor_bg_color_hex = raw.clone();
                    if let Some(rgb) = parse_hex_color(&raw) {
                        let hsla = rgb_to_hsla(rgb);
                        let target_hex = format!(
                            "#{:02x}{:02x}{:02x}",
                            rgb[0], rgb[1], rgb[2]
                        );
                        let differs = this
                            .editor_bg_picker
                            .read(cx)
                            .value()
                            .map_or(true, |cur| hsla_to_hex(cur) != target_hex);
                        if differs {
                            this.editor_bg_picker.update(cx, |state, cx| {
                                state.set_value(hsla, window, cx);
                            });
                        }
                    }
                    this.schedule_editor_save(cx);
                    cx.notify();
                }
            },
        );
        let bg_picker_subscription = cx.subscribe_in(
            &editor_bg_picker,
            window,
            |this: &mut Self, _state, event: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = event {
                    let hex = hsla_to_hex(*color);
                    this.editor_bg_color_hex = hex.clone();
                    this.editor_export_bg_input.update(cx, |state, cx| {
                        state.set_value(hex, window, cx);
                    });
                    this.schedule_editor_save(cx);
                    cx.notify();
                }
            },
        );
        let focus_handle = cx.focus_handle();
        let render_choice = store
            .as_ref()
            .and_then(|s| s.get("render_backend"))
            .map(|v| gpu::choice_from_str(&v))
            .unwrap_or(gpu::RenderBackendChoice::Auto);
        if let Some(mode) = store.as_ref().and_then(|s| s.get("theme_mode")) {
            let mode = if mode == "dark" {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            };
            Theme::change(mode, None, cx);
        }
        let pending_initial = initial.or_else(|| {
            store
                .as_ref()
                .and_then(|s| s.get("last_folder"))
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
        });

        let initial_options = render_option_labels(&[]);
        let initial_index = render_option_index(&render_choice, &[]);
        let render_select = cx.new(|cx| {
            SelectState::new(initial_options.clone(), initial_index, window, cx)
        });
        let select_subscription = cx.subscribe_in(
            &render_select,
            window,
            |this: &mut Self, _state, event: &SelectEvent<Vec<String>>, _window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.handle_render_select_confirm(value.clone(), cx);
                }
            },
        );
        let mcp_enabled = store
            .as_ref()
            .and_then(|s| s.get("mcp_enabled_v1"))
            .map(|v| v != "0")
            .unwrap_or(true);
        let ai_show_cursor = store
            .as_ref()
            .and_then(|s| s.get("ai_show_cursor_v1"))
            .map(|v| v != "0")
            .unwrap_or(true);
        let ai_show_overlay = store
            .as_ref()
            .and_then(|s| s.get("ai_show_overlay_v1"))
            .map(|v| v != "0")
            .unwrap_or(true);
        let ai_animation_speed = store
            .as_ref()
            .and_then(|s| s.get("ai_animation_speed_v1"))
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| *v > 0.05 && *v <= 10.0)
            .unwrap_or(1.0);
        let ai_reduced_motion = store
            .as_ref()
            .and_then(|s| s.get("ai_reduced_motion_v1"))
            .map(|v| v == "1")
            .unwrap_or(false);
        let old_mcp_token = store.as_ref().and_then(|s| s.get("mcp_token_v1"));
        let mut mcp_profiles: Vec<McpProfile> = store
            .as_ref()
            .and_then(|s| s.get("mcp_profiles_v1"))
            .and_then(|json| serde_json::from_str::<Vec<McpProfile>>(&json).ok())
            .unwrap_or_default();
        if mcp_profiles.is_empty() {
            let token = old_mcp_token
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(mcp::generate_token);
            mcp_profiles.push(McpProfile {
                id: String::from("default"),
                name: String::from("Default"),
                token,
                http_config: None,
                stdio_config: None,
            });
        }
        let mut mcp_port = store
            .as_ref()
            .and_then(|s| s.get("mcp_port_v1"))
            .and_then(|v| v.parse::<u16>().ok())
            .filter(|p| *p > 1024);
        let mcp_shared = Arc::new(McpShared::new());
        let (mcp_tx, mcp_rx) = async_channel::unbounded::<McpUiCommand>();
        let mcp_auth = Arc::new(std::sync::RwLock::new(
            mcp_profiles
                .iter()
                .map(|p| (p.token.clone(), p.name.clone()))
                .collect::<HashMap<String, String>>(),
        ));
        let mcp_server = if mcp_enabled {
            mcp::McpServer::start(
                mcp_tx.clone(),
                mcp_shared.clone(),
                mcp_auth,
                mcp_port,
            )
        } else {
            None
        };
        if let Some(server) = &mcp_server {
            mcp_port = Some(server.port);
        }
        if let Some(store) = &store {
            store.set(
                "mcp_profiles_v1",
                &serde_json::to_string(&mcp_profiles).unwrap_or_default(),
            );
            if let Some(first) = mcp_profiles.first() {
                store.set("mcp_token_v1", &first.token);
            }
            if let Some(port) = mcp_port {
                store.set("mcp_port_v1", &port.to_string());
            }
        }
        let mcp_profile_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Profile name"));
        let mcp_config_editor = cx.new(|cx| CodeEditorState::new(window, cx));
        let profile_rename_subscription = cx.subscribe_in(
            &mcp_profile_name_input,
            window,
            |this: &mut Self, _state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.commit_mcp_profile_rename(window, cx);
                }
            },
        );
        cx.spawn(async move |this, cx| {
            while let Ok(cmd) = mcp_rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.handle_mcp_command(cmd, cx);
                });
            }
        })
        .detach();

        Self {
            store,
            parser: render::make_parser(),
            folder: None,
            subfolders: Vec::new(),
            folder_name_input,
            files: Vec::new(),
            filter_input,
            filtered_files: Rc::new(Vec::new()),
            file_sizes: Rc::new(Vec::new()),
            file_scroll: VirtualListScrollHandle::new(),
            selected_file: None,
            selected_file_sig: None,
            file_bytes: None,
            merge_checked: HashSet::new(),
            checked_folders: HashSet::new(),
            left_menu: None,
            pending_delete: None,
            thumbs: HashMap::new(),
            doc: None,
            tree: None,
            doc_gpu_ok: false,
            load_gen: 0,
            doc_loading: None,
            render_choice,
            settings_open: false,
            render_select,
            render_options: initial_options,
            gpu_adapters: Vec::new(),
            gpu_active: None,
            gpu_error: None,
            gpu_busy: false,
            gpu_config_started: false,
            gpu_config_gen: 0,
            preview_image: None,
            preview_px: [0, 0],
            preview_key: None,
            preview_in_flight: None,
            highlight_image: None,
            highlight_rect: [0, 0, 0, 0],
            highlight_key: None,
            highlight_want: None,
            highlight_in_flight: None,
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            canvas_bounds: None,
            panning: false,
            pan_last: None,
            marquee: None,
            marquee_additive: false,
            hovered_object: None,
            context_menu: None,
            selected_objects: HashSet::new(),
            last_selected_object: None,
            hidden_objects: HashSet::new(),
            soft_deleted_objects: HashSet::new(),
            hide_gen: 0,
            tree_gen: 0,
            visible_objects: Rc::new(Vec::new()),
            collapsed: HashSet::new(),
            object_sizes: Rc::new(Vec::new()),
            object_scroll: VirtualListScrollHandle::new(),
            focus_handle,
            shortcuts,
            capturing_shortcut: None,
            clipboard: Vec::new(),
            file_undo_stack: Vec::new(),
            file_redo_stack: Vec::new(),
            editor_open,
            editor,
            editor_render_plan: Vec::new(),
            editor_plan_sig: 0,
            editor_layer_images: HashMap::new(),
            editor_layer_in_flight: HashMap::new(),
            editor_layer_session: 0,
            editor_save_gen: 0,
            editor_save_running: false,
            editor_zoom: 1.0,
            editor_pan_x: 0.0,
            editor_pan_y: 0.0,
            editor_canvas_bounds: None,
            editor_dragging: false,
            editor_drag_last: None,
            editor_drag_start: None,
            editor_drag_start_bounds: None,
            editor_drag_undo_pushed: false,
            editor_resizing: None,
            editor_hover_item: None,
            editor_expanded: HashSet::new(),
            editor_layer_drag: None,
            editor_layer_drag_undo_pushed: false,
            editor_layer_row_bounds: HashMap::new(),
            editor_layers_scroll: ScrollHandle::new(),
            editor_layer_pointer: None,
            editor_layer_autoscroll_running: false,
            editor_panning: false,
            editor_pan_last: None,
            editor_modal: None,
            editor_rename_input,
            settings_tab: SettingsTab::Rendering,
            mcp_server,
            mcp_shared,
            mcp_cmd_tx: mcp_tx,
            mcp_profiles,
            mcp_port,
            mcp_enabled,
            mcp_profile_name_input,
            mcp_config_editor,
            mcp_config_edit_stdio: false,
            revision: 0,
            mcp_in_action: false,
            ai_show_cursor,
            ai_show_overlay,
            ai_animation_speed,
            ai_reduced_motion,
            ai_activity: VecDeque::new(),
            ai_visual: AiVisualState::default(),
            ai_anim_running: false,
            editor_canvas_select,
            editor_canvas_w_input,
            editor_canvas_h_input,
            editor_export_bg_input,
            editor_bg_mode,
            editor_bg_color_hex,
            editor_bg_picker,
            editor_bg_image_path,
            editor_bg_image,
            editor_bg_image_dims,
            editor_bg_aspect_lock,
            editor_bg_rect,
            editor_bg_selected: false,
            editor_bg_dragging: false,
            editor_bg_drag_start: None,
            editor_bg_drag_rect: None,
            editor_bg_resizing: None,
            editor_checkerboard: None,
            scan_gen: 0,
            watch_gen: 0,
            scanning: false,
            pending_initial,
            status: String::from("Open a folder to get started"),
            _subscriptions: vec![
                subscription,
                select_subscription,
                rename_subscription,
                canvas_select_subscription,
                w_subscription,
                h_subscription,
                bg_subscription,
                bg_picker_subscription,
                profile_rename_subscription,
            ],
        }
    }

    fn configure_gpu(&mut self, choice: gpu::RenderBackendChoice, cx: &mut Context<Self>) {
        self.render_choice = choice.clone();
        self.gpu_config_gen = self.gpu_config_gen.wrapping_add(1);
        let gen = self.gpu_config_gen;
        self.gpu_busy = true;
        self.status = String::from("Configuring renderer...");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let report = cx.background_spawn(async move { gpu::configure(choice) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.gpu_config_gen != gen {
                    return;
                }
                this.gpu_busy = false;
                this.gpu_adapters = report.adapters;
                this.gpu_active = report.active;
                this.gpu_error = report.error;
                if this.tree.is_some() {
                    this.preview_key = None;
                    this.preview_in_flight = None;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_render_choice(&mut self, choice: gpu::RenderBackendChoice, cx: &mut Context<Self>) {
        if let Some(store) = &self.store {
            store.set("render_backend", &gpu::choice_to_str(&choice));
        }
        self.configure_gpu(choice, cx);
    }

    fn handle_render_select_confirm(&mut self, label: String, cx: &mut Context<Self>) {
        let choice = if label == AUTO_RENDER_LABEL {
            gpu::RenderBackendChoice::Auto
        } else if label == CPU_RENDER_LABEL {
            gpu::RenderBackendChoice::Cpu
        } else {
            let found = self.gpu_adapters.iter().find_map(|a| {
                if render_adapter_label(a) == label {
                    Some(gpu::RenderBackendChoice::Adapter {
                        name: a.name.clone(),
                        backend: a.backend.clone(),
                    })
                } else {
                    None
                }
            });
            match found {
                Some(c) => c,
                None => return,
            }
        };
        self.select_render_choice(choice, cx);
    }

    fn render_gpu_status_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = h_flex().gap_2().items_center();
        if self.gpu_busy {
            row = row
                .child(Spinner::new().small())
                .child(div().text_sm().child("Initializing renderer..."));
        } else if let Some(name) = &self.gpu_active {
            row = row.child(div().text_sm().child(format!("Using: GPU — {}", name)));
        } else if let Some(err) = &self.gpu_error {
            row = row.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(format!("GPU error: {}. Using CPU (resvg).", err)),
            );
        } else if matches!(self.render_choice, gpu::RenderBackendChoice::Cpu) {
            row = row.child(div().text_sm().child("Using: CPU (resvg)"));
        } else {
            row = row.child(
                div()
                    .text_sm()
                    .child("Using: CPU (resvg) — no hardware GPU detected"),
            );
        }
        row.into_any_element()
    }

    fn handle_mcp_command(&mut self, cmd: McpUiCommand, cx: &mut Context<Self>) {
        let started = Instant::now();
        self.mcp_in_action = true;
        let (mut payload, changed, mutated) = self.execute_mcp_tool(&cmd.tool, &cmd.args, cx);
        self.mcp_in_action = false;
        let agent_label = cmd
            .agent
            .clone()
            .unwrap_or_else(|| String::from("AI"));
        if mutated {
            self.bump_revision(
                "ai",
                changed,
                Some(cmd.tool.clone()),
                cmd.agent.clone(),
            );
        }
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("rev".to_string(), json!(self.revision));
        }
        let summary_raw = serde_json::to_string(&cmd.args).unwrap_or_default();
        let summary: String = summary_raw.chars().take(140).collect();
        let approx_tokens = serde_json::to_string(&payload)
            .map(|s| s.len() / 4)
            .unwrap_or(0);
        let ok = payload.get("ok").and_then(|v| v.as_bool()) != Some(false);
        let entry = AiActivityEntry {
            time: clock_hms(),
            agent: agent_label,
            tool: cmd.tool.clone(),
            summary,
            ok,
            approx_tokens,
        };
        self.ai_activity.push_front(entry);
        while self.ai_activity.len() > 40 {
            self.ai_activity.pop_back();
        }
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "ms".to_string(),
                json!(started.elapsed().as_millis() as u64),
            );
        }
        let _ = cmd.respond.send(payload);
        cx.notify();
    }

    fn execute_mcp_tool(
        &mut self,
        tool: &str,
        args: &Value,
        cx: &mut Context<Self>,
    ) -> (Value, Vec<u64>, bool) {
        match tool {
            "app_state" => {
                let view = if self.settings_open {
                    "settings"
                } else if self.editor_open {
                    "editor"
                } else if self.doc.is_some() {
                    "file"
                } else {
                    "home"
                };
                let folder = self
                    .folder
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string());
                let file = self
                    .selected_file
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string());
                let value = json!({
                    "ok": true,
                    "view": view,
                    "editor_open": self.editor_open,
                    "settings_open": self.settings_open,
                    "folder": folder,
                    "file": file,
                    "selected_objects": self.selected_objects.len(),
                    "editor_layers": self.editor.items.len(),
                    "rev": self.revision,
                });
                (value, vec![], false)
            }
            "app_open" => {
                let target = args.get("target").and_then(|v| v.as_str()).unwrap_or("");
                match target {
                    "folder" => {
                        let Some(path) = args.get("path").and_then(|v| v.as_str()) else {
                            return (json!({"ok": false, "err": "missing_path"}), vec![], false);
                        };
                        self.open_folder(PathBuf::from(path), cx);
                        (json!({"ok": true, "opened_folder": path}), vec![], true)
                    }
                    "file" => {
                        let Some(path) = args.get("path").and_then(|v| v.as_str()) else {
                            return (json!({"ok": false, "err": "missing_path"}), vec![], false);
                        };
                        self.editor_open = false;
                        self.save_editor_open_flag();
                        self.open_file(PathBuf::from(path), cx);
                        (json!({"ok": true, "opened_file": path}), vec![], true)
                    }
                    "editor" => {
                        self.editor_open = true;
                        self.settings_open = false;
                        self.save_editor_open_flag();
                        self.sync_editor_tree(cx);
                        (json!({"ok": true, "view": "editor"}), vec![], true)
                    }
                    "settings" => {
                        self.settings_open = true;
                        if let Some(tab) = args.get("tab").and_then(|v| v.as_str()) {
                            self.settings_tab = match tab {
                                "shortcuts" => SettingsTab::Shortcuts,
                                "ai" | "mcp" | "ai_agent" => SettingsTab::AiAgent,
                                _ => SettingsTab::Rendering,
                            };
                        }
                        (json!({"ok": true, "view": "settings"}), vec![], false)
                    }
                    _ => (
                        json!({"ok": false, "err": "unknown_target", "hint": "folder|file|editor|settings"}),
                        vec![],
                        false,
                    ),
                }
            }
            "assets_list" => self.mcp_assets_list(args),
            "asset_place" => self.mcp_asset_place(args, cx),
            "svg_query" => self.mcp_svg_query(args),
            "svg_select" => self.mcp_svg_select(args, cx),
            "svg_action" => self.mcp_svg_action(args, cx),
            "editor_state" => (self.mcp_editor_state(args), vec![], false),
            "editor_query" => (self.mcp_editor_query(args), vec![], false),
            "editor_edit" => self.mcp_editor_edit(args, cx),
            "editor_export" => self.mcp_editor_export(args, cx),
            "ui_cursor" => self.mcp_ui_cursor(args, cx),
            _ => (
                json!({"ok": false, "err": "unknown_tool"}),
                vec![],
                false,
            ),
        }
    }

    fn mcp_assets_list(&self, args: &Value) -> (Value, Vec<u64>, bool) {
        let search = args
            .get("search")
            .and_then(|v| v.as_str())
            .map(|s| s.to_lowercase());
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(100)
            .clamp(1, 500) as usize;
        let mut items = Vec::new();
        for path in &self.files {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            let kind = match ext.as_str() {
                "svg" => "svg",
                "png" => "png",
                "jpg" | "jpeg" => "jpeg",
                "webp" => "webp",
                "bmp" => "bmp",
                "gif" => "gif",
                _ => continue,
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if let Some(q) = &search {
                if !name.to_lowercase().contains(q) {
                    continue;
                }
            }
            let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            items.push(json!({
                "name": name,
                "path": path.to_string_lossy(),
                "size": size,
                "kind": kind,
            }));
            if items.len() >= limit {
                break;
            }
        }
        (
            json!({
                "ok": true,
                "folder": self.folder.as_ref().map(|p| p.to_string_lossy().to_string()),
                "count": items.len(),
                "items": items,
            }),
            vec![],
            false,
        )
    }

    fn mcp_asset_place(&mut self, args: &Value, cx: &mut Context<Self>) -> (Value, Vec<u64>, bool) {
        let Some(path_str) = args.get("path").and_then(|v| v.as_str()) else {
            return (json!({"ok": false, "err": "missing_path"}), vec![], false);
        };
        let path = PathBuf::from(path_str);
        let Some(ext) = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_lowercase())
        else {
            return (json!({"ok": false, "err": "missing_extension"}), vec![], false);
        };
        let x = args
            .get("x")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as f32;
        let y = args
            .get("y")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as f32;
        let w_arg = args.get("w").or_else(|| args.get("width")).and_then(|v| v.as_f64());
        let h_arg = args.get("h").or_else(|| args.get("height")).and_then(|v| v.as_f64());
        let name = args
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if ext == "svg" {
            let Ok(source) = std::fs::read_to_string(&path) else {
                return (json!({"ok": false, "err": "read_failed"}), vec![], false);
            };
            let Ok(doc) = crate::svg_doc::SvgDoc::from_source(path.clone(), source) else {
                return (json!({"ok": false, "err": "svg_parse_failed"}), vec![], false);
            };
            let top_ids: Vec<usize> = doc
                .objects
                .iter()
                .enumerate()
                .filter(|(_, o)| o.parent.is_none())
                .map(|(i, _)| i)
                .collect();
            if top_ids.is_empty() {
                return (json!({"ok": false, "err": "no_objects"}), vec![], false);
            }
            let copied = editor::copy_objects_from_doc(&doc, &top_ids, self.parser.as_ref());
            let Some(copied) = copied.first() else {
                return (json!({"ok": false, "err": "copy_failed"}), vec![], false);
            };
            let w = w_arg.unwrap_or(copied.width as f64) as f32;
            let h = h_arg.unwrap_or(copied.height as f64) as f32;
            let id = self.editor.add_copied_item_at(copied, x, y, w, h, name);
            self.editor_open = true;
            self.settings_open = false;
            self.save_editor_open_flag();
            self.sync_editor_tree(cx);
            self.trigger_ai_feedback(
                vec![id],
                format!("AI: placed {}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
                cx,
            );
            self.status = format!("AI placed asset {}", path.display());
            cx.notify();
            (
                json!({"ok": true, "id": id, "rect": [x, y, w, h]}),
                vec![id],
                true,
            )
        } else {
            let Ok(bytes) = std::fs::read(&path) else {
                return (json!({"ok": false, "err": "read_failed"}), vec![], false);
            };
            let mime = match ext.as_str() {
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                "bmp" => "image/bmp",
                "gif" => "image/gif",
                _ => "image/png",
            };
            let uri = format!("data:{};base64,{}", mime, base64_encode(&bytes));
            let w = w_arg.unwrap_or(100.0) as f32;
            let h = h_arg.unwrap_or(100.0) as f32;
            let body = format!(
                r#"<image x="0" y="0" width="1" height="1" preserveAspectRatio="none" href="{}"/>"#,
                uri
            );
            let name = name.unwrap_or_else(|| {
                path.file_stem()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| String::from("image"))
            });
            let id = self
                .editor
                .add_generated_svg(&name, &body, [0.0, 0.0, 1.0, 1.0], x, y, w, h);
            self.editor_open = true;
            self.settings_open = false;
            self.save_editor_open_flag();
            self.sync_editor_tree(cx);
            self.trigger_ai_feedback(vec![id], format!("AI: placed {}", name), cx);
            self.status = format!("AI placed image {}", path.display());
            cx.notify();
            (
                json!({"ok": true, "id": id, "rect": [x, y, w, h]}),
                vec![id],
                true,
            )
        }
    }

    fn mcp_svg_query(&self, args: &Value) -> (Value, Vec<u64>, bool) {
        let Some(doc) = self.doc.as_ref() else {
            return (
                json!({"ok": false, "err": "no_file_open", "hint": "Use app_open target=file"}),
                vec![],
                false,
            );
        };
        let search = args
            .get("search")
            .and_then(|v| v.as_str())
            .map(|s| s.to_lowercase());
        let tag = args.get("tag").and_then(|v| v.as_str());
        let parent = args.get("parent").and_then(|v| v.as_u64()).map(|v| v as usize);
        let depth_max = args
            .get("depth_max")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize);
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(100)
            .clamp(1, 500) as usize;
        let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let mut matched = Vec::new();
        for (id, obj) in doc.objects.iter().enumerate() {
            if let Some(p) = parent {
                if obj.parent != Some(p) {
                    continue;
                }
            }
            if let Some(t) = tag {
                if obj.tag != t {
                    continue;
                }
            }
            if let Some(dm) = depth_max {
                if obj.depth > dm {
                    continue;
                }
            }
            if let Some(q) = &search {
                if !obj.label.to_lowercase().contains(q) && id.to_string() != *q {
                    continue;
                }
            }
            matched.push(id);
        }
        let total = matched.len();
        let items: Vec<Value> = matched
            .iter()
            .skip(offset)
            .take(limit)
            .filter_map(|&id| {
                let obj = doc.objects.get(id)?;
                let mut m = serde_json::Map::new();
                m.insert("id".to_string(), json!(id));
                m.insert("label".to_string(), json!(obj.label));
                m.insert("tag".to_string(), json!(obj.tag));
                m.insert("depth".to_string(), json!(obj.depth));
                if let Some(p) = obj.parent {
                    m.insert("parent".to_string(), json!(p));
                }
                if let Some(b) = doc.cached_bbox(id) {
                    m.insert("bbox".to_string(), json!(round_rect(b)));
                }
                Some(Value::Object(m))
            })
            .collect();
        let next = if offset + items.len() < total {
            Some(offset + items.len())
        } else {
            None
        };
        (
            json!({
                "ok": true,
                "total": total,
                "offset": offset,
                "items": items,
                "next": next,
            }),
            vec![],
            false,
        )
    }

    fn mcp_svg_select(&mut self, args: &Value, cx: &mut Context<Self>) -> (Value, Vec<u64>, bool) {
        let mode = args
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("replace");
        if mode == "clear" {
            self.selected_objects.clear();
            self.last_selected_object = None;
            self.status = String::from("Selection cleared");
            cx.notify();
            return (json!({"ok": true, "sel": []}), vec![], true);
        }
        if mode == "all" {
            if let Some(doc) = self.doc.as_ref() {
                self.selected_objects = (0..doc.objects.len())
                    .filter(|&id| !self.is_excluded(id))
                    .collect();
                self.last_selected_object = self.selected_objects.iter().next().copied();
            }
        } else {
            let ids: Vec<usize> = args
                .get("ids")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_u64().map(|n| n as usize))
                        .collect()
                })
                .unwrap_or_default();
            match mode {
                "add" => {
                    for id in &ids {
                        self.selected_objects.insert(*id);
                    }
                    self.last_selected_object = ids.last().copied();
                }
                "toggle" => {
                    for id in &ids {
                        if !self.selected_objects.insert(*id) {
                            self.selected_objects.remove(id);
                        }
                    }
                    self.last_selected_object = ids.last().copied();
                }
                _ => {
                    self.selected_objects = ids.iter().copied().collect();
                    self.last_selected_object = ids.last().copied();
                }
            }
        }
        let mut sel: Vec<usize> = self.selected_objects.iter().copied().collect();
        sel.sort_unstable();
        self.status = format!("Selected {} objects", sel.len());
        cx.notify();
        (json!({"ok": true, "sel": sel}), vec![], true)
    }

    fn mcp_svg_action(&mut self, args: &Value, cx: &mut Context<Self>) -> (Value, Vec<u64>, bool) {
        let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(arr) = args.get("ids").and_then(|v| v.as_array()) {
            self.selected_objects = arr
                .iter()
                .filter_map(|v| v.as_u64().map(|n| n as usize))
                .collect();
            self.last_selected_object = self.selected_objects.iter().next().copied();
        }
        match action {
            "copy" => {
                let Some(doc) = self.doc.clone() else {
                    return (json!({"ok": false, "err": "no_file_open"}), vec![], false);
                };
                let ids = self.export_ids();
                if ids.is_empty() {
                    return (json!({"ok": false, "err": "no_selection"}), vec![], false);
                }
                let copied =
                    editor::copy_objects_from_doc(&doc, &ids, self.parser.as_ref());
                let n = copied.len();
                if copied.is_empty() {
                    return (json!({"ok": false, "err": "copy_failed"}), vec![], false);
                }
                self.clipboard = copied;
                self.status = format!("Copied {} objects", n);
                cx.notify();
                (json!({"ok": true, "copied": n}), vec![], false)
            }
            "soft_delete" => {
                if self.selected_objects.is_empty() {
                    return (json!({"ok": false, "err": "no_selection"}), vec![], false);
                }
                let n = self.selected_objects.len();
                self.soft_delete_selected(cx);
                (json!({"ok": true, "marked": n}), vec![], true)
            }
            "hide" => {
                let ids: Vec<usize> = self.selected_objects.iter().copied().collect();
                for id in &ids {
                    self.hidden_objects.insert(*id);
                }
                self.refresh_excluded_preview(cx);
                self.status = format!("Hiding {} objects", ids.len());
                (json!({"ok": true, "hidden": ids.len()}), vec![], true)
            }
            "show" => {
                let ids: Vec<usize> = self.selected_objects.iter().copied().collect();
                for id in &ids {
                    self.hidden_objects.remove(id);
                }
                self.refresh_excluded_preview(cx);
                (json!({"ok": true, "visible": ids.len()}), vec![], true)
            }
            "restore" => {
                let ids: Vec<usize> = self.selected_objects.iter().copied().collect();
                for id in &ids {
                    self.soft_deleted_objects.remove(id);
                }
                self.refresh_excluded_preview(cx);
                (json!({"ok": true, "restored": ids.len()}), vec![], true)
            }
            _ => (
                json!({"ok": false, "err": "unknown_action", "hint": "copy|soft_delete|hide|show|restore"}),
                vec![],
                false,
            ),
        }
    }

    fn mcp_editor_state(&self, args: &Value) -> Value {
        let since_rev = args.get("since_rev").and_then(|v| v.as_u64());
        if let Some(since) = since_rev {
            if since >= self.revision {
                return json!({"ok": true, "rev": self.revision, "unchanged": true});
            }
        }
        let depth = args.get("depth").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let include_bg = args
            .get("include_background")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let fields: Option<Vec<String>> = args.get("fields").and_then(|v| v.as_array()).map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        });
        let include = |name: &str| -> bool {
            match &fields {
                None => matches!(name, "name" | "rect" | "children"),
                Some(list) => list.iter().any(|f| f == name),
            }
        };
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(50)
            .clamp(1, 200) as usize;
        let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let abs = self.editor.abs_rects();
        fn item_json(
            item: &EditorItem,
            depth_left: usize,
            abs: &HashMap<u64, [f32; 4]>,
            include: &impl Fn(&str) -> bool,
        ) -> Value {
            let mut m = serde_json::Map::new();
            m.insert("id".to_string(), json!(item.id));
            if include("name") {
                m.insert("name".to_string(), json!(item.name));
            }
            if include("rect") {
                if let Some(rect) = abs.get(&item.id) {
                    m.insert("rect".to_string(), json!(round_rect(*rect)));
                }
            }
            if include("children") {
                m.insert("children".to_string(), json!(item.children.len()));
            }
            if depth_left > 0 && !item.children.is_empty() && include("items") {
                let kids: Vec<Value> = item
                    .children
                    .iter()
                    .map(|c| item_json(c, depth_left - 1, abs, include))
                    .collect();
                m.insert("items".to_string(), json!(kids));
            } else if depth_left > 0 && !item.children.is_empty() {
                let kids: Vec<Value> = item
                    .children
                    .iter()
                    .map(|c| item_json(c, depth_left - 1, abs, include))
                    .collect();
                m.insert("items".to_string(), json!(kids));
            }
            Value::Object(m)
        }
        let total = self.editor.items.len();
        let layers: Vec<Value> = self
            .editor
            .items
            .iter()
            .rev()
            .skip(offset)
            .take(limit)
            .map(|it| item_json(it, depth, &abs, &include))
            .collect();
        let next = if offset + layers.len() < total {
            Some(offset + layers.len())
        } else {
            None
        };
        let mut sel: Vec<u64> = self.editor.selected.iter().copied().collect();
        sel.sort_unstable();
        let mut out = serde_json::Map::new();
        out.insert("ok".to_string(), json!(true));
        out.insert("active".to_string(), json!("editor"));
        out.insert("open".to_string(), json!(self.editor_open));
        out.insert(
            "canvas".to_string(),
            json!([
                self.editor.canvas_w.round() as i64,
                self.editor.canvas_h.round() as i64
            ]),
        );
        out.insert("sel".to_string(), json!(sel));
        out.insert("layers".to_string(), json!(layers));
        if let Some(n) = next {
            out.insert("next".to_string(), json!(n));
        }
        if include_bg || self.editor_bg_mode != EditorBgMode::Transparent {
            let bg = match self.editor_bg_mode {
                EditorBgMode::Transparent => json!({"mode": "transparent"}),
                EditorBgMode::Color => json!({"mode": "color", "color": self.editor_bg_color_hex}),
                EditorBgMode::Image => json!({
                    "mode": "image",
                    "rect": round_rect(self.editor_bg_rect),
                    "lock": self.editor_bg_aspect_lock,
                    "image": self.editor_bg_image_path.as_ref().map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
                }),
            };
            out.insert("bg".to_string(), bg);
        }
        Value::Object(out)
    }

    fn mcp_editor_query(&self, args: &Value) -> Value {
        let abs = self.editor.abs_rects();
        if let Some(id) = args.get("id").and_then(|v| v.as_u64()) {
            return match find_editor_item(&self.editor.items, id) {
                Some(item) => {
                    let mut m = serde_json::Map::new();
                    m.insert("ok".to_string(), json!(true));
                    m.insert("id".to_string(), json!(item.id));
                    m.insert("name".to_string(), json!(item.name));
                    if let Some(rect) = abs.get(&id) {
                        m.insert("rect".to_string(), json!(round_rect(*rect)));
                    }
                    m.insert("viewBox".to_string(), json!(round_rect(item.view_box)));
                    m.insert("children".to_string(), json!(item.children.len()));
                    m.insert("selected".to_string(), json!(self.editor.selected.contains(&id)));
                    m.insert("text_len".to_string(), json!(item.inner_svg.len()));
                    if args
                        .get("raw_svg")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        let max_bytes = args
                            .get("max_bytes")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(8000) as usize;
                        if item.inner_svg.len() <= max_bytes {
                            m.insert("svg".to_string(), json!(item.inner_svg));
                        } else {
                            m.insert("truncated".to_string(), json!(true));
                            m.insert(
                                "hint".to_string(),
                                json!("Increase max_bytes or use editor_export"),
                            );
                        }
                    }
                    Value::Object(m)
                }
                None => json!({"ok": false, "err": "layer_not_found", "id": id}),
            };
        }
        let search = args
            .get("search")
            .and_then(|v| v.as_str())
            .map(|s| s.to_lowercase());
        let parent = args
            .get("parent_id")
            .and_then(|v| v.as_u64())
            .map(|v| v as u64);
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(60)
            .clamp(1, 300) as usize;
        let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        fn walk<'a>(
            list: &'a [EditorItem],
            parent_id: Option<u64>,
            parent_filter: Option<u64>,
            search: &Option<String>,
            out: &mut Vec<(&'a EditorItem, Option<u64>)>,
        ) {
            for item in list {
                let parent_match = match parent_filter {
                    None => true,
                    Some(pid) => parent_id == Some(pid),
                };
                let name_match = match search {
                    None => true,
                    Some(q) => {
                        item.name.to_lowercase().contains(q)
                            || item.id.to_string() == *q
                    }
                };
                if parent_match && name_match {
                    out.push((item, parent_id));
                }
                walk(&item.children, Some(item.id), parent_filter, search, out);
            }
        }
        let mut found = Vec::new();
        walk(&self.editor.items, None, parent, &search, &mut found);
        let total = found.len();
        let items: Vec<Value> = found
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(item, parent_id)| {
                let mut m = serde_json::Map::new();
                m.insert("id".to_string(), json!(item.id));
                m.insert("name".to_string(), json!(item.name));
                if let Some(pid) = parent_id {
                    m.insert("parent".to_string(), json!(pid));
                }
                if let Some(rect) = abs.get(&item.id) {
                    m.insert("rect".to_string(), json!(round_rect(*rect)));
                }
                m.insert("children".to_string(), json!(item.children.len()));
                Value::Object(m)
            })
            .collect();
        let next = if offset + items.len() < total {
            Some(offset + items.len())
        } else {
            None
        };
        json!({
            "ok": true,
            "total": total,
            "offset": offset,
            "items": items,
            "next": next,
        })
    }

    fn mcp_editor_edit(
        &mut self,
        args: &Value,
        cx: &mut Context<Self>,
    ) -> (Value, Vec<u64>, bool) {
        let steps = args
            .get("steps")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if steps.is_empty() {
            return (json!({"ok": false, "err": "empty_steps"}), vec![], false);
        }
        let animate = args.get("animate").and_then(|v| v.as_bool()).unwrap_or(true);
        let stop_on_error = args
            .get("stop_on_error")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let mut changed: Vec<u64> = Vec::new();
        let mut results: Vec<Value> = Vec::new();
        let mut errors: Option<Value> = None;
        let mut mutated = false;
        let mut ops_summary: Vec<String> = Vec::new();
        for step in steps {
            let op = step.get("op").and_then(|v| v.as_str()).unwrap_or("");
            ops_summary.push(op.to_string());
            let res = self.apply_mcp_edit_step(op, &step, cx, &mut changed);
            if res.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                if stop_on_error {
                    errors = Some(res.clone());
                    results.push(res);
                    break;
                }
            }
            if res.get("mutated").and_then(|v| v.as_bool()) == Some(true) {
                mutated = true;
            }
            results.push(res);
        }
        let summary = format!("AI: {}", ops_summary.join(" → "));
        if animate && mutated {
            self.trigger_ai_feedback(changed.clone(), summary, cx);
        }
        let mut out = json!({
            "ok": errors.is_none(),
            "results": results,
        });
        if let Some(err) = errors {
            out.as_object_mut()
                .map(|m| m.insert("err".to_string(), err));
        }
        if changed.is_empty() && mutated {
            changed = self.editor.collect_all_ids();
            changed.truncate(8);
        }
        (out, changed, mutated)
    }

    fn apply_mcp_edit_step(
        &mut self,
        op: &str,
        step: &Value,
        cx: &mut Context<Self>,
        changed: &mut Vec<u64>,
    ) -> Value {
        let id_list = |v: &Value| -> Vec<u64> {
            v.get("ids")
                .and_then(|a| a.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_u64()).collect())
                .unwrap_or_default()
        };
        let select_ids = |this: &mut Self, ids: &[u64]| {
            if !ids.is_empty() {
                this.editor.selected = ids.iter().copied().collect();
                this.editor.last_selected = ids.last().copied();
            }
        };
        match op {
            "select" => {
                let ids = id_list(step);
                let mode = step.get("mode").and_then(|v| v.as_str()).unwrap_or("replace");
                match mode {
                    "add" => {
                        for id in &ids { self.editor.selected.insert(*id); }
                    }
                    "toggle" => {
                        for id in &ids {
                            if !self.editor.selected.insert(*id) {
                                self.editor.selected.remove(id);
                            }
                        }
                    }
                    _ => {
                        self.editor.selected = ids.iter().copied().collect();
                    }
                }
                if let Some(last) = ids.last() {
                    self.editor.last_selected = Some(*last);
                }
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "sel": self.editor.selected.iter().copied().collect::<Vec<_>>(), "mutated": true})
            }
            "select_all" => {
                let ids = self.editor.collect_all_ids();
                self.editor.selected = ids.iter().copied().collect();
                self.editor.last_selected = ids.last().copied();
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "count": ids.len(), "mutated": true})
            }
            "clear_selection" => {
                self.editor.selected.clear();
                self.editor.last_selected = None;
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "mutated": true})
            }
            "open_editor" => {
                self.editor_open = true;
                self.settings_open = false;
                self.save_editor_open_flag();
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "mutated": true})
            }
            "copy" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let copied = self.editor.copy_selected_as_items();
                if copied.is_empty() {
                    return json!({"op": op, "ok": false, "err": "no_selection"});
                }
                let n = copied.len();
                self.clipboard = copied;
                json!({"op": op, "ok": true, "copied": n, "mutated": false})
            }
            "cut" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let copied = self.editor.copy_selected_as_items();
                if copied.is_empty() {
                    return json!({"op": op, "ok": false, "err": "no_selection"});
                }
                let n = copied.len();
                self.clipboard = copied;
                let removed = self.editor.delete_selected();
                self.sync_editor_tree(cx);
                for id in &ids { changed.push(*id); }
                json!({"op": op, "ok": true, "cut": removed.max(n), "mutated": true})
            }
            "paste" => {
                if self.clipboard.is_empty() {
                    return json!({"op": op, "ok": false, "err": "clipboard_empty", "hint": "Use svg_action copy or editor_edit copy first"});
                }
                self.editor_open = true;
                self.save_editor_open_flag();
                self.paste_to_editor(cx);
                let ids: Vec<u64> = self.editor.selected.iter().copied().collect();
                changed.extend(ids.iter().copied());
                json!({"op": op, "ok": true, "ids": ids, "mutated": true})
            }
            "duplicate" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let offset = step.get("offset").and_then(|v| v.as_f64()).unwrap_or(12.0) as f32;
                let new_ids = self.editor.duplicate_selected(offset);
                if new_ids.is_empty() {
                    return json!({"op": op, "ok": false, "err": "no_selection"});
                }
                changed.extend(new_ids.iter().copied());
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "ids": new_ids, "mutated": true})
            }
            "move" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let (mut dx, mut dy) = (
                    step.get("dx").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                    step.get("dy").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                );
                if let (Some(x), Some(y)) = (
                    step.get("x").and_then(|v| v.as_f64()),
                    step.get("y").and_then(|v| v.as_f64()),
                ) {
                    if let Some(sel) = self.editor.selection_bounds() {
                        dx = x as f32 - sel[0];
                        dy = y as f32 - sel[1];
                    }
                }
                if self.editor.selected.is_empty() {
                    return json!({"op": op, "ok": false, "err": "no_selection"});
                }
                self.editor.push_undo();
                self.editor.move_selected(dx, dy);
                let sel: Vec<u64> = self.editor.selected.iter().copied().collect();
                changed.extend(sel.iter().copied());
                self.sync_editor_tree(cx);
                let rect = self.editor.selection_bounds().map(round_rect);
                json!({"op": op, "ok": true, "ids": sel, "rect": rect, "mutated": true})
            }
            "resize" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let rect_value = step.get("rect").cloned().unwrap_or_else(|| step.clone());
                let (x, y, w, h) = if let Some(r) = rect_value.get("rect") {
                    (
                        r.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        r.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        r.get("w").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        r.get("h").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    )
                } else {
                    (
                        rect_value.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        rect_value.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        rect_value
                            .get("w")
                            .or_else(|| rect_value.get("width"))
                            .and_then(|v| v.as_f64())
                            .unwrap_or(0.0),
                        rect_value
                            .get("h")
                            .or_else(|| rect_value.get("height"))
                            .and_then(|v| v.as_f64())
                            .unwrap_or(0.0),
                    )
                };
                let Some(orig) = self.editor.selection_bounds() else {
                    return json!({"op": op, "ok": false, "err": "no_selection"});
                };
                let target = [
                    x as f32,
                    y as f32,
                    (w as f32).max(8.0),
                    (h as f32).max(8.0),
                ];
                self.editor.push_undo();
                let snapshot = self.editor.items.clone();
                self.editor.apply_resize_from_snapshot(&snapshot, orig, target);
                let sel: Vec<u64> = self.editor.selected.iter().copied().collect();
                changed.extend(sel.iter().copied());
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "ids": sel, "rect": round_rect(target), "mutated": true})
            }
            "rename" => {
                let Some(id) = step.get("id").and_then(|v| v.as_u64()) else {
                    return json!({"op": op, "ok": false, "err": "missing_id"});
                };
                let Some(name) = step.get("name").and_then(|v| v.as_str()) else {
                    return json!({"op": op, "ok": false, "err": "missing_name"});
                };
                let ok = self.editor.rename_item(id, name);
                if !ok {
                    return json!({"op": op, "ok": false, "err": "rename_failed", "id": id});
                }
                changed.push(id);
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "id": id, "name": name, "mutated": true})
            }
            "delete" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let removed = self.editor.delete_selected();
                if removed == 0 {
                    return json!({"op": op, "ok": false, "err": "no_selection"});
                }
                changed.extend(ids.iter().copied());
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "removed": removed, "mutated": true})
            }
            "insert_into_group" => {
                let Some(layer_id) = step.get("layer_id").and_then(|v| v.as_u64()) else {
                    return json!({"op": op, "ok": false, "err": "missing_layer_id"});
                };
                let Some(group_id) = step.get("group_id").and_then(|v| v.as_u64()) else {
                    return json!({"op": op, "ok": false, "err": "missing_group_id"});
                };
                let target_obj = step
                    .get("target_obj_id")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize);
                let above = step.get("above").and_then(|v| v.as_bool()).unwrap_or(true);
                self.editor.push_undo();
                if !self
                    .editor
                    .insert_item_into_group(layer_id, group_id, target_obj, above)
                {
                    return json!({"op": op, "ok": false, "err": "insert_failed"});
                }
                self.editor_expanded.insert(group_id);
                changed.extend([layer_id, group_id]);
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "layer_id": layer_id, "group_id": group_id, "mutated": true})
            }
            "move_before" => {
                let Some(drag_id) = step.get("drag_id").and_then(|v| v.as_u64()) else {
                    return json!({"op": op, "ok": false, "err": "missing_drag_id"});
                };
                let Some(target_id) = step.get("target_id").and_then(|v| v.as_u64()) else {
                    return json!({"op": op, "ok": false, "err": "missing_target_id"});
                };
                let before = step
                    .get("visually_before")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                self.editor.push_undo();
                if !self.editor.move_item_relative(drag_id, target_id, before) {
                    return json!({"op": op, "ok": false, "err": "move_failed"});
                }
                changed.extend([drag_id, target_id]);
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "mutated": true})
            }
            "bring_forward" => {
                self.editor.bring_selected_forward();
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "mutated": true})
            }
            "send_backward" => {
                self.editor.send_selected_backward();
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "mutated": true})
            }
            "ungroup" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let Some(id) = self.editor.selected.iter().next().copied() else {
                    return json!({"op": op, "ok": false, "err": "no_selection"});
                };
                let has_children = self
                    .editor
                    .items
                    .iter()
                    .find(|i| i.id == id)
                    .map(|i| !i.children.is_empty())
                    .unwrap_or(false);
                if has_children {
                    let new_ids = self.editor.ungroup_group_children(id);
                    if new_ids.is_empty() {
                        return json!({"op": op, "ok": false, "err": "ungroup_failed"});
                    }
                    changed.extend(new_ids.iter().copied());
                    self.sync_editor_tree(cx);
                    return json!({"op": op, "ok": true, "ids": new_ids, "mutated": true});
                }
                let parser = self.parser.clone();
                match self.editor.ungroup_item(id, parser.as_ref()) {
                    Some(new_ids) => {
                        changed.extend(new_ids.iter().copied());
                        self.sync_editor_tree(cx);
                        json!({"op": op, "ok": true, "ids": new_ids, "mutated": true})
                    }
                    None => json!({"op": op, "ok": false, "err": "ungroup_failed"}),
                }
            }
            "fit_selected" => {
                let ok = self.editor.fit_selected_to_canvas();
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": ok, "mutated": ok})
            }
            "fit_canvas" => {
                self.editor.fit_canvas_to_items();
                changed.extend(self.editor.collect_all_ids().into_iter().take(8));
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "canvas": [self.editor.canvas_w, self.editor.canvas_h], "mutated": true})
            }
            "set_canvas" => {
                let w = step
                    .get("width")
                    .or_else(|| step.get("w"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(self.editor.canvas_w as f64) as f32;
                let h = step
                    .get("height")
                    .or_else(|| step.get("h"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(self.editor.canvas_h as f64) as f32;
                self.editor.canvas_w = w.round().clamp(16.0, 10000.0);
                self.editor.canvas_h = h.round().clamp(16.0, 10000.0);
                self.schedule_editor_save(cx);
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "canvas": [self.editor.canvas_w, self.editor.canvas_h], "mutated": true})
            }
            "set_background" => {
                let mode = step
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("transparent");
                self.editor_bg_mode = match mode {
                    "color" => EditorBgMode::Color,
                    "image" => EditorBgMode::Image,
                    _ => EditorBgMode::Transparent,
                };
                if let Some(color) = step.get("color").and_then(|v| v.as_str()) {
                    if parse_hex_color(color).is_some() {
                        self.editor_bg_color_hex = color.to_string();
                    }
                }
                if let Some(path) = step.get("image_path").and_then(|v| v.as_str()) {
                    let p = PathBuf::from(path);
                    if let Some((img, dims)) = load_bg_render_image(&p) {
                        self.editor_bg_image = Some(img);
                        self.editor_bg_image_dims = Some(dims);
                        self.editor_bg_image_path = Some(p);
                        self.editor_bg_rect = fit_bg_rect_to_canvas(
                            self.editor.canvas_w,
                            self.editor.canvas_h,
                            Some(dims),
                            self.editor_bg_aspect_lock,
                        );
                    } else {
                        return json!({"op": op, "ok": false, "err": "image_load_failed"});
                    }
                }
                if let Some(lock) = step.get("aspect_lock").and_then(|v| v.as_bool()) {
                    self.editor_bg_aspect_lock = lock;
                    if lock {
                        self.editor_bg_rect = enforce_bg_aspect(
                            self.editor_bg_rect,
                            self.editor_bg_image_dims,
                        );
                    }
                }
                if let Some(rect) = step.get("rect").and_then(|v| v.as_array()) {
                    if rect.len() == 4 {
                        let r = [
                            rect[0].as_f64().unwrap_or(0.0) as f32,
                            rect[1].as_f64().unwrap_or(0.0) as f32,
                            rect[2].as_f64().unwrap_or(1.0) as f32,
                            rect[3].as_f64().unwrap_or(1.0) as f32,
                        ];
                        self.editor_bg_rect = if self.editor_bg_aspect_lock {
                            enforce_bg_aspect(r, self.editor_bg_image_dims)
                        } else {
                            r
                        };
                    }
                }
                self.schedule_editor_save(cx);
                cx.notify();
                json!({"op": op, "ok": true, "mode": self.editor_bg_mode.as_str(), "mutated": true})
            }
            "set_bg_rect" => {
                let r = [
                    step.get("x").and_then(|v| v.as_f64()).unwrap_or(self.editor_bg_rect[0] as f64) as f32,
                    step.get("y").and_then(|v| v.as_f64()).unwrap_or(self.editor_bg_rect[1] as f64) as f32,
                    step
                        .get("width")
                        .or_else(|| step.get("w"))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(self.editor_bg_rect[2] as f64) as f32,
                    step
                        .get("height")
                        .or_else(|| step.get("h"))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(self.editor_bg_rect[3] as f64) as f32,
                ];
                if let Some(lock) = step.get("aspect_lock").and_then(|v| v.as_bool()) {
                    self.editor_bg_aspect_lock = lock;
                }
                self.editor_bg_rect = if self.editor_bg_aspect_lock {
                    enforce_bg_aspect(r, self.editor_bg_image_dims)
                } else {
                    r
                };
                self.schedule_editor_save(cx);
                cx.notify();
                json!({"op": op, "ok": true, "rect": round_rect(self.editor_bg_rect), "mutated": true})
            }
            "undo" => {
                self.editor_open = true;
                self.undo(cx);
                changed.extend(self.editor.collect_all_ids().into_iter().take(8));
                json!({"op": op, "ok": true, "mutated": true})
            }
            "redo" => {
                self.editor_open = true;
                self.redo(cx);
                changed.extend(self.editor.collect_all_ids().into_iter().take(8));
                json!({"op": op, "ok": true, "mutated": true})
            }
            "new" => {
                if step.get("confirm").and_then(|v| v.as_bool()) != Some(true) {
                    return json!({"op": op, "ok": false, "err": "needs_confirmation", "hint": "Pass confirm:true to create a new Editor"});
                }
                self.editor = EditorState::default();
                self.editor_expanded.clear();
                self.editor_render_plan.clear();
                self.editor_plan_sig = 0;
                self.editor_layer_images.clear();
                self.editor_layer_in_flight.clear();
                self.editor_layer_session = self.editor_layer_session.wrapping_add(1);
                self.editor_open = true;
                self.save_editor_open_flag();
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "mutated": true})
            }
            "group" => {
                let name = step.get("name").and_then(|v| v.as_str()).map(|s| s.to_string());
                match self.editor.group_selected(name) {
                    Some(id) => {
                        changed.push(id);
                        self.sync_editor_tree(cx);
                        json!({"op": op, "ok": true, "id": id, "mutated": true})
                    }
                    None => json!({"op": op, "ok": false, "err": "no_selection"}),
                }
            }
            "align" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let mode = step.get("mode").and_then(|v| v.as_str()).unwrap_or("left");
                let ok = self.editor.align_selected(mode);
                if ok {
                    changed.extend(self.editor.selected.iter().copied());
                    self.sync_editor_tree(cx);
                }
                json!({"op": op, "ok": ok, "mode": mode, "mutated": ok})
            }
            "distribute" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let axis = step.get("axis").and_then(|v| v.as_str()).unwrap_or("horizontal");
                let ok = self.editor.distribute_selected(axis != "vertical");
                if ok {
                    changed.extend(self.editor.selected.iter().copied());
                    self.sync_editor_tree(cx);
                }
                json!({"op": op, "ok": ok, "axis": axis, "mutated": ok})
            }
            "bring_to_front" => {
                self.editor.bring_selected_to_front();
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "mutated": true})
            }
            "send_to_back" => {
                self.editor.send_selected_to_back();
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "mutated": true})
            }
            "set_opacity" => {
                let ids = id_list(step);
                select_ids(self, &ids);
                let value = step
                    .get("opacity")
                    .or_else(|| step.get("value"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0) as f32;
                let count = self.editor.set_selected_opacity(value);
                if count > 0 {
                    changed.extend(self.editor.selected.iter().copied());
                    self.sync_editor_tree(cx);
                }
                json!({"op": op, "ok": count > 0, "updated": count, "mutated": count > 0})
            }
            "add_text" => {
                let content = step
                    .get("text")
                    .or_else(|| step.get("content"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Text");
                let x = step.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let y = step.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let font_size = step
                    .get("font_size")
                    .or_else(|| step.get("size"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(64.0) as f32;
                let family = step
                    .get("font_family")
                    .or_else(|| step.get("font"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Georgia, 'Times New Roman', serif");
                let weight = step
                    .get("font_weight")
                    .map(|v| {
                        v.as_str()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| v.to_string())
                    })
                    .unwrap_or_else(|| String::from("400"));
                let fill = step.get("fill").and_then(|v| v.as_str()).unwrap_or("#ffffff");
                let letter = step.get("letter_spacing").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let align = step.get("align").and_then(|v| v.as_str()).unwrap_or("left");
                let chars = content.chars().count() as f32;
                // Measure real glyph bounds with usvg so auto-sized text layers
                // are not clipped by the editor's layer bounds.
                let probe = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1" width="1" height="1"><text x="0" y="0" font-family="{}" font-size="{font_size:.2}" font-weight="{}" letter-spacing="{letter:.2}" text-anchor="start">{}</text></svg>"#,
                    escape_xml_attr(family),
                    escape_xml_attr(&weight),
                    escape_xml_text(content)
                );
                let measured = (self.parser)(&probe)
                    .ok()
                    .and_then(|tree| render::tree_bbox(&tree))
                    .filter(|b| b[2] > 0.01 && b[3] > 0.01);
                let pad = 4.0f32;
                let (auto_w, auto_h, bbox_x, bbox_y, bbox_h) = match measured {
                    Some([bx, by, bw, bh]) => (
                        (bw + pad * 2.0).max(font_size * 0.5),
                        (bh + pad * 2.0).max(font_size),
                        bx,
                        by,
                        bh,
                    ),
                    None => {
                        let est_w = (chars * font_size * 0.78
                            + (chars - 1.0).max(0.0) * letter)
                            .max(font_size);
                        (
                            est_w + pad * 2.0,
                            font_size * 1.3 + pad * 2.0,
                            -pad,
                            -font_size * 0.9,
                            font_size * 1.15,
                        )
                    }
                };
                let w = step
                    .get("w")
                    .or_else(|| step.get("width"))
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(auto_w);
                let h = step
                    .get("h")
                    .or_else(|| step.get("height"))
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(auto_h);
                let anchor = match align {
                    "center" | "middle" => "middle",
                    "right" | "end" => "end",
                    _ => "start",
                };
                let tx = match anchor {
                    "middle" => w * 0.5,
                    "end" => w - pad,
                    _ => pad - bbox_x,
                };
                let baseline = (h - bbox_h) * 0.5 - bbox_y;
                let body = format!(
                    r#"<text x="{tx:.2}" y="{baseline:.2}" font-family="{}" font-size="{font_size:.2}" font-weight="{}" fill="{}" letter-spacing="{letter:.2}" text-anchor="{}">{}</text>"#,
                    escape_xml_attr(family),
                    escape_xml_attr(&weight),
                    escape_xml_attr(fill),
                    anchor,
                    escape_xml_text(content)
                );
                let name = step
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Text");
                let id = self.editor.add_generated_svg(name, &body, [0.0, 0.0, w, h], x, y, w, h);
                changed.push(id);
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "id": id, "rect": [x, y, w, h], "mutated": true})
            }
            "add_rect" | "add_ellipse" => {
                let x = step.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let y = step.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let w = step.get("w").or_else(|| step.get("width")).and_then(|v| v.as_f64()).unwrap_or(100.0) as f32;
                let h = step.get("h").or_else(|| step.get("height")).and_then(|v| v.as_f64()).unwrap_or(100.0) as f32;
                let fill = step.get("fill").and_then(|v| v.as_str()).unwrap_or("#ffffff");
                let stroke = step.get("stroke").and_then(|v| v.as_str()).unwrap_or("none");
                let stroke_w = step.get("stroke_width").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let opacity = step.get("opacity").and_then(|v| v.as_f64()).unwrap_or(1.0);
                let body = if op == "add_rect" {
                    let rx = step.get("rx").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    format!(
                        r#"<rect x="0" y="0" width="{w:.2}" height="{h:.2}" rx="{rx:.2}" fill="{}" stroke="{}" stroke-width="{stroke_w:.2}" opacity="{opacity:.3}"/>"#,
                        escape_xml_attr(fill), escape_xml_attr(stroke)
                    )
                } else {
                    format!(
                        r#"<ellipse cx="{:.2}" cy="{:.2}" rx="{:.2}" ry="{:.2}" fill="{}" stroke="{}" stroke-width="{stroke_w:.2}" opacity="{opacity:.3}"/>"#,
                        w * 0.5, h * 0.5, w * 0.5, h * 0.5,
                        escape_xml_attr(fill), escape_xml_attr(stroke)
                    )
                };
                let name = step.get("name").and_then(|v| v.as_str()).unwrap_or(if op == "add_rect" { "Rectangle" } else { "Ellipse" });
                let id = self.editor.add_generated_svg(name, &body, [0.0, 0.0, w, h], x, y, w, h);
                changed.push(id);
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "id": id, "rect": [x, y, w, h], "mutated": true})
            }
            "add_line" => {
                let x1 = step.get("x1").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let y1 = step.get("y1").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let x2 = step.get("x2").and_then(|v| v.as_f64()).unwrap_or(100.0) as f32;
                let y2 = step.get("y2").and_then(|v| v.as_f64()).unwrap_or(100.0) as f32;
                let stroke = step.get("stroke").and_then(|v| v.as_str()).unwrap_or("#ffffff");
                let stroke_w = step.get("stroke_width").and_then(|v| v.as_f64()).unwrap_or(4.0);
                let minx = x1.min(x2);
                let miny = y1.min(y2);
                let w = (x1 - x2).abs().max(1.0);
                let h = (y1 - y2).abs().max(1.0);
                let body = format!(
                    r#"<line x1="{x1:.2}" y1="{y1:.2}" x2="{x2:.2}" y2="{y2:.2}" stroke="{}" stroke-width="{stroke_w:.2}"/>"#,
                    escape_xml_attr(stroke)
                );
                let name = step.get("name").and_then(|v| v.as_str()).unwrap_or("Line");
                let id = self.editor.add_generated_svg(name, &body, [minx, miny, w, h], minx, miny, w, h);
                changed.push(id);
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "id": id, "rect": [minx, miny, w, h], "mutated": true})
            }
            "add_polygon" | "add_star" => {
                let fill = step.get("fill").and_then(|v| v.as_str()).unwrap_or("#ffffff");
                let stroke = step.get("stroke").and_then(|v| v.as_str()).unwrap_or("none");
                let stroke_w = step.get("stroke_width").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let pts: Vec<(f32, f32)> = if op == "add_polygon" {
                    step.get("points")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|p| {
                                    let pair = p.as_array()?;
                                    if pair.len() >= 2 {
                                        Some((
                                            pair[0].as_f64()? as f32,
                                            pair[1].as_f64()? as f32,
                                        ))
                                    } else {
                                        None
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    let cx = step.get("cx").and_then(|v| v.as_f64()).unwrap_or(50.0) as f32;
                    let cy = step.get("cy").and_then(|v| v.as_f64()).unwrap_or(50.0) as f32;
                    let points = step.get("points").and_then(|v| v.as_u64()).unwrap_or(5).max(3);
                    let outer = step.get("outer").and_then(|v| v.as_f64()).unwrap_or(50.0) as f32;
                    let inner = step
                        .get("inner")
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(outer * 0.45);
                    (0..points * 2)
                        .map(|i| {
                            let r = if i % 2 == 0 { outer } else { inner };
                            let a = -std::f32::consts::FRAC_PI_2
                                + i as f32 * std::f32::consts::PI / points as f32;
                            (cx + r * a.cos(), cy + r * a.sin())
                        })
                        .collect()
                };
                if pts.len() < 3 {
                    json!({"op": op, "ok": false, "err": "invalid_points"})
                } else {
                    let minx = pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
                    let miny = pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
                    let maxx = pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
                    let maxy = pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
                    let w = (maxx - minx).max(1.0);
                    let h = (maxy - miny).max(1.0);
                    let points_str = pts
                        .iter()
                        .map(|(px, py)| format!("{:.2},{:.2}", px, py))
                        .collect::<Vec<_>>()
                        .join(" ");
                    let body = format!(
                        r#"<polygon points="{points_str}" fill="{}" stroke="{}" stroke-width="{stroke_w:.2}"/>"#,
                        escape_xml_attr(fill), escape_xml_attr(stroke)
                    );
                    let name = step.get("name").and_then(|v| v.as_str()).unwrap_or(if op == "add_polygon" { "Polygon" } else { "Star" });
                    let id = self.editor.add_generated_svg(name, &body, [minx, miny, w, h], minx, miny, w, h);
                    changed.push(id);
                    self.sync_editor_tree(cx);
                    json!({"op": op, "ok": true, "id": id, "rect": [minx, miny, w, h], "mutated": true})
                }
            }
            "add_path" => {
                let d = step.get("d").and_then(|v| v.as_str()).unwrap_or("");
                if d.trim().is_empty() {
                    return json!({"op": op, "ok": false, "err": "missing_d"});
                }
                let fill = step.get("fill").and_then(|v| v.as_str()).unwrap_or("none");
                let stroke = step.get("stroke").and_then(|v| v.as_str()).unwrap_or("#ffffff");
                let stroke_w = step.get("stroke_width").and_then(|v| v.as_f64()).unwrap_or(2.0);
                let opacity = step.get("opacity").and_then(|v| v.as_f64()).unwrap_or(1.0);
                let body = format!(
                    r#"<path d="{}" fill="{}" stroke="{}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity:.3}"/>"#,
                    escape_xml_attr(d), escape_xml_attr(fill), escape_xml_attr(stroke)
                );
                let explicit_vb = step
                    .get("view_box")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 4)
                    .map(|a| {
                        [
                            a[0].as_f64().unwrap_or(0.0) as f32,
                            a[1].as_f64().unwrap_or(0.0) as f32,
                            a[2].as_f64().unwrap_or(1.0) as f32,
                            a[3].as_f64().unwrap_or(1.0) as f32,
                        ]
                    });
                let measured = if explicit_vb.is_none() {
                    let probe = format!(
                        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1" width="1" height="1">{body}</svg>"#
                    );
                    (self.parser)(&probe)
                        .ok()
                        .and_then(|tree| render::tree_bbox(&tree))
                } else {
                    None
                };
                let view_box = explicit_vb
                    .or(measured)
                    .filter(|vb| vb[2] > 0.01 && vb[3] > 0.01)
                    .unwrap_or([0.0, 0.0, self.editor.canvas_w, self.editor.canvas_h]);
                let num = |key: &str, fallback: f32| -> f32 {
                    step.get(key)
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(fallback)
                };
                let x = num("x", view_box[0]);
                let y = num("y", view_box[1]);
                let w = step
                    .get("w")
                    .or_else(|| step.get("width"))
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(view_box[2]);
                let h = step
                    .get("h")
                    .or_else(|| step.get("height"))
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(view_box[3]);
                let name = step.get("name").and_then(|v| v.as_str()).unwrap_or("Path");
                let id = self
                    .editor
                    .add_generated_svg(name, &body, view_box, x, y, w, h);
                changed.push(id);
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "id": id, "rect": [x, y, w, h], "view_box": view_box, "mutated": true})
            }
            "add_raw_svg" => {
                let body = step
                    .get("svg")
                    .or_else(|| step.get("body"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if body.trim().is_empty() {
                    return json!({"op": op, "ok": false, "err": "missing_svg"});
                }
                let x = step.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let y = step.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let w = step.get("w").or_else(|| step.get("width")).and_then(|v| v.as_f64()).unwrap_or(self.editor.canvas_w as f64) as f32;
                let h = step.get("h").or_else(|| step.get("height")).and_then(|v| v.as_f64()).unwrap_or(self.editor.canvas_h as f64) as f32;
                let view_box = step
                    .get("view_box")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 4)
                    .map(|a| [a[0].as_f64().unwrap_or(0.0) as f32, a[1].as_f64().unwrap_or(0.0) as f32, a[2].as_f64().unwrap_or(w as f64) as f32, a[3].as_f64().unwrap_or(h as f64) as f32])
                    .unwrap_or([0.0, 0.0, w, h]);
                let name = step.get("name").and_then(|v| v.as_str()).unwrap_or("Custom SVG");
                let id = self.editor.add_generated_svg(name, body, view_box, x, y, w, h);
                changed.push(id);
                self.sync_editor_tree(cx);
                json!({"op": op, "ok": true, "id": id, "rect": [x, y, w, h], "mutated": true})
            }
            "add_image" => {
                let (payload, ch, mutated) = self.mcp_asset_place(step, cx);
                changed.extend(ch);
                let ok = payload.get("ok").and_then(|v| v.as_bool()) != Some(false);
                json!({
                    "op": op,
                    "ok": ok,
                    "id": payload.get("id"),
                    "rect": payload.get("rect"),
                    "mutated": mutated,
                    "err": payload.get("err"),
                })
            }
            _ => json!({"op": op, "ok": false, "err": "unknown_op"}),
        }
    }

    fn mcp_editor_export(
        &mut self,
        args: &Value,
        cx: &mut Context<Self>,
    ) -> (Value, Vec<u64>, bool) {
        if self.editor.items.is_empty() {
            return (json!({"ok": false, "err": "editor_empty"}), vec![], false);
        }
        let format = args
            .get("format")
            .and_then(|v| v.as_str())
            .unwrap_or("svg")
            .to_lowercase();
        let base_dir = self
            .folder
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| std::env::temp_dir());
        let default_name = if format == "png" {
            "editor-export.png"
        } else {
            "editor-export.svg"
        };
        let name = args
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(default_name);
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
            .map(|p| if p.is_absolute() { p } else { base_dir.join(p) })
            .unwrap_or_else(|| base_dir.join(name));
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let result: anyhow::Result<()> = (|| {
            if format == "png" {
                let bg_color = self
                    .export_background_hex()
                    .as_deref()
                    .and_then(parse_hex_color)
                    .map(|[r, g, b]| tiny_skia::Color::from_rgba8(r, g, b, 255));
                let svg_str = self.editor.to_svg_string_with_bg(None);
                let bg_image_path = if self.editor_bg_mode == EditorBgMode::Image {
                    self.editor_bg_image_path.clone()
                } else {
                    None
                };
                let pixmap = render_editor_png_pixmap(
                    &self.parser,
                    &svg_str,
                    self.editor.canvas_w,
                    self.editor.canvas_h,
                    bg_color,
                    bg_image_path.as_deref(),
                    self.editor_bg_rect,
                )
                .ok_or_else(|| anyhow::anyhow!("render_failed"))?;
                pixmap
                    .save_png(&path)
                    .map_err(|e| anyhow::anyhow!("save_failed: {e}"))?;
            } else {
                let background = self.export_background_hex();
                let bg_image_uri = self.export_background_image_uri();
                let bg_image_arg = bg_image_uri
                    .as_deref()
                    .map(|uri| (uri, self.editor_bg_rect));
                let svg_str = self
                    .editor
                    .to_svg_string_full(background.as_deref(), bg_image_arg);
                std::fs::write(&path, svg_str)
                    .map_err(|e| anyhow::anyhow!("save_failed: {e}"))?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.status = format!("AI exported {} -> {}", format.to_uppercase(), path.display());
                self.trigger_ai_feedback(
                    Vec::new(),
                    format!("AI: exported {} → {}", format.to_uppercase(), path.display()),
                    cx,
                );
                cx.notify();
                (
                    json!({"ok": true, "path": path.to_string_lossy(), "format": format}),
                    vec![],
                    true,
                )
            }
            Err(e) => (json!({"ok": false, "err": e.to_string()}), vec![], false),
        }
    }

    fn mcp_ui_cursor(
        &mut self,
        args: &Value,
        cx: &mut Context<Self>,
    ) -> (Value, Vec<u64>, bool) {
        let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
        let x = args.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let y = args.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        match action {
            "move" => {
                self.ai_cursor_move_to((x, y), args.get("text").and_then(|v| v.as_str()).map(|s| s.to_string()));
            }
            "click" => {
                self.ai_cursor_move_to((x, y), None);
                self.ai_visual.ripple = Some(((x, y), Instant::now()));
            }
            "highlight" => {
                let ids: Vec<u64> = args
                    .get("ids")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|v| v.as_u64()).collect())
                    .unwrap_or_default();
                self.trigger_ai_feedback(ids, "AI highlight".to_string(), cx);
            }
            "toast" => {
                let text = args
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("AI")
                    .to_string();
                self.ai_visual.toast = Some((text, Instant::now()));
            }
            "wait" => {
                return (json!({"ok": true}), vec![], false);
            }
            _ => return (json!({"ok": false, "err": "unknown_action"}), vec![], false),
        }
        self.ensure_ai_anim_loop(cx);
        cx.notify();
        (json!({"ok": true}), vec![], false)
    }

    fn save_ai_settings(&self) {
        if let Some(store) = &self.store {
            store.set("mcp_enabled_v1", if self.mcp_enabled { "1" } else { "0" });
            store.set("ai_show_cursor_v1", if self.ai_show_cursor { "1" } else { "0" });
            store.set("ai_show_overlay_v1", if self.ai_show_overlay { "1" } else { "0" });
            store.set(
                "ai_animation_speed_v1",
                &format!("{}", self.ai_animation_speed),
            );
            store.set(
                "ai_reduced_motion_v1",
                if self.ai_reduced_motion { "1" } else { "0" },
            );
            store.set(
                "mcp_profiles_v1",
                &serde_json::to_string(&self.mcp_profiles).unwrap_or_default(),
            );
            if let Some(first) = self.mcp_profiles.first() {
                store.set("mcp_token_v1", &first.token);
            }
            if let Some(port) = self.mcp_port {
                store.set("mcp_port_v1", &port.to_string());
            }
        }
    }

    fn sync_mcp_tokens(&self) {
        if let Some(server) = &self.mcp_server {
            let map: HashMap<String, String> = self
                .mcp_profiles
                .iter()
                .map(|p| (p.token.clone(), p.name.clone()))
                .collect();
            server.set_tokens(map);
        }
    }

    fn mcp_auth_map(&self) -> Arc<std::sync::RwLock<HashMap<String, String>>> {
        Arc::new(std::sync::RwLock::new(
            self.mcp_profiles
                .iter()
                .map(|p| (p.token.clone(), p.name.clone()))
                .collect(),
        ))
    }

    fn restart_mcp_server(&mut self) {
        if let Some(mut server) = self.mcp_server.take() {
            server.shutdown();
        }
        if self.mcp_enabled {
            self.mcp_server = mcp::McpServer::start(
                self.mcp_cmd_tx.clone(),
                self.mcp_shared.clone(),
                self.mcp_auth_map(),
                self.mcp_port,
            );
            if let Some(server) = &self.mcp_server {
                self.mcp_port = Some(server.port);
            }
        }
        self.save_ai_settings();
    }

    fn add_mcp_profile(&mut self) {
        let mut n = self.mcp_profiles.len() + 1;
        let mut id = format!("agent-{n}");
        while self.mcp_profiles.iter().any(|p| p.id == id) {
            n += 1;
            id = format!("agent-{n}");
        }
        let name = format!("Agent {n}");
        let token = mcp::generate_token();
        self.mcp_profiles.push(McpProfile {
            id,
            name,
            token,
            http_config: None,
            stdio_config: None,
        });
        self.sync_mcp_tokens();
        self.save_ai_settings();
    }

    fn remove_mcp_profile(&mut self, id: &str) {
        if self.mcp_profiles.len() <= 1 {
            return;
        }
        self.mcp_profiles.retain(|p| p.id != id);
        self.sync_mcp_tokens();
        self.save_ai_settings();
    }

    fn regenerate_mcp_profile_token(&mut self, id: &str) {
        let Some(profile) = self.mcp_profiles.iter_mut().find(|p| p.id == id) else {
            return;
        };
        profile.token = mcp::generate_token();
        let name = profile.name.clone();
        self.sync_mcp_tokens();
        self.save_ai_settings();
        self.status = format!("Regenerated MCP token for {}", name);
    }

    fn open_mcp_profile_rename(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.mcp_profiles.iter().find(|p| p.id == id) else {
            return;
        };
        let current = profile.name.clone();
        self.editor_modal = Some(EditorModal::RenameProfile(id.to_string()));
        self.mcp_profile_name_input.update(cx, |state, cx| {
            state.set_value(current, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_mcp_profile_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(EditorModal::RenameProfile(id)) = self.editor_modal.clone() else {
            return;
        };
        let name = self
            .mcp_profile_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            self.status = String::from("Profile name cannot be empty");
            cx.notify();
            return;
        }
        if let Some(profile) = self.mcp_profiles.iter_mut().find(|p| p.id == id) {
            profile.name = name.clone();
            self.sync_mcp_tokens();
            self.save_ai_settings();
            self.status = format!("MCP profile renamed to {}", name);
        }
        self.editor_modal = None;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn mcp_config_port(&self) -> u16 {
        self.mcp_server
            .as_ref()
            .map(|s| s.port)
            .or(self.mcp_port)
            .unwrap_or(0)
    }

    fn mcp_profile_config_text(&self, id: &str, stdio: bool) -> String {
        let Some(profile) = self.mcp_profiles.iter().find(|p| p.id == id) else {
            return String::new();
        };
        let override_text = if stdio {
            profile.stdio_config.clone()
        } else {
            profile.http_config.clone()
        };
        if let Some(text) = override_text.filter(|t| !t.trim().is_empty()) {
            return text;
        }
        let port = self.mcp_config_port();
        if stdio {
            mcp::config_stdio(port, &profile.token)
        } else {
            mcp::config_http(port, &profile.token)
        }
    }

    fn load_mcp_config_editor(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.mcp_profile_config_text(id, self.mcp_config_edit_stdio);
        self.mcp_config_editor.update(cx, |state, cx| {
            state.set_value(text, window, cx);
        });
        cx.notify();
    }

    fn open_mcp_config_editor(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.mcp_profiles.iter().any(|p| p.id == id) {
            return;
        }
        self.mcp_config_edit_stdio = false;
        self.editor_modal = Some(EditorModal::EditMcpConfig(id.to_string()));
        self.load_mcp_config_editor(id, window, cx);
        cx.notify();
    }

    fn format_mcp_config_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.mcp_config_editor.read(cx).value().trim().to_string();
        match serde_json::from_str::<Value>(&text) {
            Ok(value) => {
                if let Ok(pretty) = serde_json::to_string_pretty(&value) {
                    self.mcp_config_editor.update(cx, |state, cx| {
                        state.set_value(pretty, window, cx);
                    });
                    self.status = String::from("Formatted and validated MCP config JSON");
                }
            }
            Err(e) => {
                self.status = format!("Invalid JSON: {}", e);
            }
        }
        cx.notify();
    }

    fn save_mcp_config_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(EditorModal::EditMcpConfig(id)) = self.editor_modal.clone() else {
            return;
        };
        let text = self
            .mcp_config_editor
            .read(cx)
            .value()
            .trim()
            .to_string();
        if let Some(profile) = self.mcp_profiles.iter_mut().find(|p| p.id == id) {
            let value = if text.is_empty() { None } else { Some(text) };
            if self.mcp_config_edit_stdio {
                profile.stdio_config = value;
            } else {
                profile.http_config = value;
            }
        }
        self.save_ai_settings();
        self.editor_modal = None;
        self.focus_handle.focus(window, cx);
        self.status = String::from("Saved MCP config");
        cx.notify();
    }

    fn editor_rect_to_window(&self, rect: [f32; 4]) -> Option<[f32; 4]> {
        let bounds = self.editor_canvas_bounds?;
        let bw = f32::from(bounds.size.width);
        let bh = f32::from(bounds.size.height);
        let (scale, dcx, dcy) = self.editor_view_scale(bw, bh);
        let art_x = bw / 2.0 + self.editor_pan_x - dcx * scale;
        let art_y = bh / 2.0 + self.editor_pan_y - dcy * scale;
        Some([
            f32::from(bounds.origin.x) + art_x + rect[0] * scale,
            f32::from(bounds.origin.y) + art_y + rect[1] * scale,
            rect[2] * scale,
            rect[3] * scale,
        ])
    }

    fn ai_cursor_move_to(&mut self, target: (f32, f32), label: Option<String>) {
        if self.ai_visual.cursor_pos.is_none() {
            self.ai_visual.cursor_pos = Some((target.0 + 36.0, target.1 + 26.0));
        }
        self.ai_visual.cursor_target = Some(target);
        if let Some(text) = label {
            self.ai_visual.label = Some(text);
            self.ai_visual.label_until =
                Some(Instant::now() + Duration::from_secs_f32((2.4 / self.ai_animation_speed).clamp(0.8, 6.0)));
        }
    }

    fn trigger_ai_feedback(&mut self, changed: Vec<u64>, label: String, cx: &mut Context<Self>) {
        if !self.ai_show_cursor && !self.ai_show_overlay {
            return;
        }
        let now = Instant::now();
        let dur = Duration::from_secs_f32(
            (1.1 / self.ai_animation_speed).clamp(0.25, 3.0),
        );
        let abs = self.editor.abs_rects();
        let editor_visible = self.editor_open && !self.settings_open && self.editor_modal.is_none();
        let mut target: Option<(f32, f32)> = None;
        if editor_visible && self.ai_show_overlay && !self.ai_reduced_motion {
            for id in changed.iter().take(10) {
                if let Some(rect) = abs.get(id).copied() {
                    if let Some(win) = self.editor_rect_to_window(rect) {
                        self.ai_visual.highlights.push(AiHighlight {
                            rect: win,
                            until: now + dur,
                            color: 0x3b82f6,
                        });
                        target = Some((win[0] + win[2] * 0.5, win[1] + win[3] * 0.5));
                    }
                }
            }
        }
        if target.is_none() && editor_visible {
            if let Some(bounds) = self.editor_canvas_bounds {
                let bw = f32::from(bounds.size.width);
                let bh = f32::from(bounds.size.height);
                target = Some((
                    f32::from(bounds.origin.x) + bw * 0.5,
                    f32::from(bounds.origin.y) + bh * 0.5,
                ));
            }
        }
        if let Some(t) = target {
            if self.ai_show_cursor {
                self.ai_cursor_move_to(t, Some(label.clone()));
            }
            if self.ai_show_overlay && !self.ai_reduced_motion {
                self.ai_visual.ripple = Some((t, now));
                self.ai_visual.toast = Some((label.clone(), now));
            }
        } else if self.ai_show_overlay {
            self.ai_visual.toast = Some((label, now));
        }
        self.ensure_ai_anim_loop(cx);
    }

    fn ensure_ai_anim_loop(&mut self, cx: &mut Context<Self>) {
        if self.ai_anim_running {
            return;
        }
        self.ai_anim_running = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                let _ = executor.timer(Duration::from_millis(16)).await;
                let keep = this
                    .update(cx, |this, cx| {
                        let active = this.tick_ai_visual();
                        if active {
                            cx.notify();
                        } else {
                            this.ai_anim_running = false;
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    fn tick_ai_visual(&mut self) -> bool {
        let now = Instant::now();
        let mut active = false;
        if let (Some(pos), Some(target)) =
            (self.ai_visual.cursor_pos, self.ai_visual.cursor_target)
        {
            let factor = (0.24 * self.ai_animation_speed).clamp(0.08, 1.0);
            let nx = pos.0 + (target.0 - pos.0) * factor;
            let ny = pos.1 + (target.1 - pos.1) * factor;
            if (target.0 - nx).abs() > 0.8 || (target.1 - ny).abs() > 0.8 {
                self.ai_visual.cursor_pos = Some((nx, ny));
                active = true;
            } else {
                self.ai_visual.cursor_pos = Some(target);
                self.ai_visual.cursor_target = None;
            }
        } else if self.ai_visual.cursor_target.is_some() {
            active = true;
        }
        if let Some((_, t0)) = self.ai_visual.ripple {
            if now.duration_since(t0) > Duration::from_millis(650) {
                self.ai_visual.ripple = None;
            } else {
                active = true;
            }
        }
        self.ai_visual.highlights.retain(|h| h.until > now);
        if !self.ai_visual.highlights.is_empty() {
            active = true;
        }
        if let Some(until) = self.ai_visual.label_until {
            if now >= until {
                self.ai_visual.label = None;
                self.ai_visual.label_until = None;
            } else {
                active = true;
            }
        }
        if let Some((_, t0)) = &self.ai_visual.toast {
            let dur = Duration::from_secs_f32((2.4 / self.ai_animation_speed).clamp(0.8, 6.0));
            if now.duration_since(*t0) > dur {
                self.ai_visual.toast = None;
            } else {
                active = true;
            }
        }
        if !active && self.ai_visual.cursor_target.is_none() {
            self.ai_visual.cursor_pos = None;
        }
        active
    }

    fn run_ai_demo(&mut self, cx: &mut Context<Self>) {
        if self.editor.items.is_empty() {
            self.trigger_ai_feedback(Vec::new(), String::from("AI demo: editor is empty"), cx);
        } else {
            let ids = self.editor.collect_all_ids();
            self.trigger_ai_feedback(
                ids.into_iter().take(8).collect(),
                String::from("AI demo: highlighting editor layers"),
                cx,
            );
        }
        self.status = String::from("AI demo animation running");
        cx.notify();
    }

    fn render_ai_overlay(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let now = Instant::now();
        let mut layer = div().absolute().inset_0();
        let editor_visible = self.editor_open && !self.settings_open && self.editor_modal.is_none();
        if self.ai_show_overlay && editor_visible {
            for h in &self.ai_visual.highlights {
                if h.until > now {
                    let remaining = h.until.duration_since(now).as_secs_f32() / 1.2;
                    let alpha = (remaining.clamp(0.15, 1.0) * 190.0) as u32;
                    let color = (h.color & 0x00ff_ffff) | (alpha << 24);
                    layer = layer.child(
                        div()
                            .absolute()
                            .left(px(h.rect[0]))
                            .top(px(h.rect[1]))
                            .w(px(h.rect[2].max(2.0)))
                            .h(px(h.rect[3].max(2.0)))
                            .border_2()
                            .border_color(gpui_kit::rgba(color))
                            .rounded(px(4.)),
                    );
                }
            }
            if let Some(((rx, ry), t0)) = self.ai_visual.ripple {
                let p = (now.duration_since(t0).as_secs_f32() / 0.65).clamp(0.0, 1.0);
                let size = 14.0 + p * 38.0;
                let alpha = ((1.0 - p) * 200.0) as u32;
                let color = 0x22d3eeu32 | (alpha << 24);
                layer = layer.child(
                    div()
                        .absolute()
                        .left(px(rx - size * 0.5))
                        .top(px(ry - size * 0.5))
                        .w(px(size))
                        .h(px(size))
                        .rounded_full()
                        .border_2()
                        .border_color(gpui_kit::rgba(color)),
                );
            }
        }
        if self.ai_show_cursor && editor_visible {
            if let Some((cx_pos, cy_pos)) = self.ai_visual.cursor_pos {
                layer = layer.child(
                    div()
                        .absolute()
                        .left(px(cx_pos - 2.0))
                        .top(px(cy_pos - 2.0))
                        .child(
                            Icon::new(IconName::MousePointer2)
                                .small()
                                .text_color(gpui_kit::rgb(0x22d3ee)),
                        ),
                );
                if let Some(label) = &self.ai_visual.label {
                    let fg = cx.theme().foreground;
                    let bg = cx.theme().background;
                    let border = cx.theme().border;
                    let vp = window.viewport_size();
                    let vw = f32::from(vp.width);
                    let vh = f32::from(vp.height);
                    let lx = (cx_pos + 18.0).min((vw - 250.0).max(4.0));
                    let ly = (cy_pos + 14.0).min((vh - 36.0).max(4.0));
                    layer = layer.child(
                        div()
                            .absolute()
                            .left(px(lx))
                            .top(px(ly))
                            .max_w(px(240.))
                            .px_2()
                            .py_0p5()
                            .rounded(px(6.))
                            .bg(bg)
                            .border_1()
                            .border_color(border)
                            .text_xs()
                            .text_color(fg)
                            .whitespace_nowrap()
                            .truncate()
                            .child(label.clone()),
                    );
                }
            }
        }
        if self.ai_show_overlay {
            if let Some((toast, _)) = &self.ai_visual.toast {
                let fg = gpui_kit::white();
                layer = layer.child(
                    div()
                        .absolute()
                        .top(px(54.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_3()
                                .py_1()
                                .rounded(px(8.))
                                .bg(gpui_kit::rgb(0x111827))
                                .border_1()
                                .border_color(gpui_kit::rgb(0x22d3ee))
                                .text_xs()
                                .text_color(fg)
                                .child(toast.clone()),
                        ),
                );
            }
        }
        layer.into_any_element()
    }

    fn render_settings_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let desired_options = render_option_labels(&self.gpu_adapters);
        let desired_index = render_option_index(&self.render_choice, &self.gpu_adapters);
        let options_changed = self.render_options != desired_options;
        let current_index = self.render_select.read(cx).selected_index(cx);
        if options_changed || current_index != desired_index {
            let entity = self.render_select.clone();
            let opts = desired_options.clone();
            entity.update(cx, |state, cx| {
                if options_changed {
                    state.set_items(opts, window, cx);
                }
                state.set_selected_index(desired_index, window, cx);
            });
            if options_changed {
                self.render_options = desired_options;
            }
        }

        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let tab = self.settings_tab;
        let render_card = v_flex()
            .w_full()
            .max_w(px(760.))
            .gap_3()
            .p_4()
            .border_1()
            .border_color(border)
            .rounded(cx.theme().radius)
            .child(div().text_base().child("Render"))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(
                        "Choose where previews and thumbnails are rendered. Automatically prefers discrete GPU → integrated GPU → CPU. When no GPU is available or the GPU fails, the app uses CPU (resvg).",
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_sm().child("Render mode"))
                    .child(
                        div().w(px(480.)).child(
                            Select::new(&self.render_select)
                                .placeholder("Select render mode"),
                        ),
                    ),
            )
            .child(self.render_gpu_status_line(cx))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("The selection is saved automatically and applies to previews and thumbnails of large files."),
            );
        let content: AnyElement = match tab {
            SettingsTab::Rendering => render_card.into_any_element(),
            SettingsTab::Shortcuts => self.render_shortcuts_settings(cx),
            SettingsTab::AiAgent => self.render_ai_agent_settings(cx),
        };
        v_flex()
            .id("settings-view")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .bg(cx.theme().background)
            .p_6()
            .gap_4()
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(
                        Button::new("settings-back")
                            .ghost()
                            .icon(IconName::ArrowLeft)
                            .label("Back")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.settings_open = false;
                                cx.notify();
                            })),
                    )
                    .child(div().text_lg().child("Settings")),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("settings-tab-rendering")
                            .small()
                            .map(|b| if tab == SettingsTab::Rendering { b.primary() } else { b.outline() })
                            .label("Rendering")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.settings_tab = SettingsTab::Rendering;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings-tab-shortcuts")
                            .small()
                            .map(|b| if tab == SettingsTab::Shortcuts { b.primary() } else { b.outline() })
                            .label("Shortcuts")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.settings_tab = SettingsTab::Shortcuts;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings-tab-ai")
                            .small()
                            .map(|b| if tab == SettingsTab::AiAgent { b.primary() } else { b.outline() })
                            .icon(IconName::Bot)
                            .label("AI Agent")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.settings_tab = SettingsTab::AiAgent;
                                cx.notify();
                            })),
                    ),
            )
            .child(content)
            .into_any_element()
    }

    fn render_ai_agent_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let card_bg = cx.theme().background;
        let radius = cx.theme().radius;
        let running = self.mcp_server.is_some();
        let port = self
            .mcp_server
            .as_ref()
            .map(|s| s.port)
            .or(self.mcp_port)
            .unwrap_or(0);
        let url = if port > 0 {
            format!("http://127.0.0.1:{}", port)
        } else {
            String::from("—")
        };
        let profiles = self.mcp_profiles.clone();
        let first_profile_preview = profiles.first().map(|p| {
            p.http_config
                .clone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| mcp::config_http(port, &p.token))
        });
        let can_remove_profile = profiles.len() > 1;
        let speed = self.ai_animation_speed;
        let activity: Vec<AiActivityEntry> = self.ai_activity.iter().take(15).cloned().collect();
        let card = v_flex()
            .w_full()
            .max_w(px(760.))
            .gap_3()
            .p_4()
            .border_1()
            .border_color(border)
            .rounded(radius)
            .bg(card_bg)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(IconName::Bot)
                            .small()
                            .text_color(if running {
                                gpui_kit::rgb(0x22c55e)
                            } else {
                                gpui_kit::rgb(0xef4444)
                            }),
                    )
                    .child(div().text_base().child("AI Agent / MCP Server"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if running {
                                gpui_kit::rgb(0x22c55e)
                            } else {
                                gpui_kit::rgb(0x9ca3af)
                            })
                            .child(if running { "Running" } else { "Stopped" }),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("Server: {} (port {})", url, port)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(
                                "Tokens are persistent across restarts unless you press Regenerate. Each profile can be used by a separate agent or subagent simultaneously.",
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .items_center()
                            .child(
                                Button::new("mcp-toggle")
                                    .small()
                                    .outline()
                                    .label(if self.mcp_enabled {
                                        "Disable MCP"
                                    } else {
                                        "Enable MCP"
                                    })
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                        this.mcp_enabled = !this.mcp_enabled;
                                        this.restart_mcp_server();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("mcp-add-profile")
                                    .small()
                                    .primary()
                                    .icon(IconName::Plus)
                                    .label("Add profile")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                        this.add_mcp_profile();
                                        this.status = String::from("Added new MCP profile");
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("mcp-demo")
                                    .small()
                                    .outline()
                                    .icon(IconName::Sparkles)
                                    .label("Run demo animation")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                        this.run_ai_demo(cx);
                                    })),
                            ),
                    )
                    .child(div().text_sm().child("Profiles"))
                    .children(profiles.into_iter().enumerate().map(|(idx, profile)| {
                        let pid_rename = profile.id.clone();
                        let pid_regen = profile.id.clone();
                        let pid_remove = profile.id.clone();
                        let pid_edit = profile.id.clone();
                        let http_cfg = if !running {
                            String::new()
                        } else {
                            profile
                                .http_config
                                .clone()
                                .filter(|t| !t.trim().is_empty())
                                .unwrap_or_else(|| mcp::config_http(port, &profile.token))
                        };
                        let stdio_cfg = if !running {
                            String::new()
                        } else {
                            profile
                                .stdio_config
                                .clone()
                                .filter(|t| !t.trim().is_empty())
                                .unwrap_or_else(|| mcp::config_stdio(port, &profile.token))
                        };
                        let http_cfg_copy = http_cfg.clone();
                        let stdio_cfg_copy = stdio_cfg.clone();
                        let profile_name_http = profile.name.clone();
                        let profile_name_stdio = profile.name.clone();
                        v_flex()
                            .w_full()
                            .gap_1()
                            .p_2()
                            .border_1()
                            .border_color(border)
                            .rounded(radius)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(
                                                Icon::new(IconName::Bot)
                                                    .small()
                                                    .text_color(muted),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .child(profile.name.clone()),
                                            ),
                                    )
                                    .child(
                                        Button::new(("mcp-profile-rename", idx))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Pencil)
                                            .tooltip("Rename profile")
                                            .on_click(cx.listener(
                                                move |this, _ev: &ClickEvent, window, cx| {
                                                    this.open_mcp_profile_rename(
                                                        &pid_rename, window, cx,
                                                    );
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(format!("Token: {}", profile.token)),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        Button::new(("mcp-profile-copy-http", idx))
                                            .xsmall()
                                            .primary()
                                            .icon(IconName::Copy)
                                            .label("Copy HTTP")
                                            .disabled(!running)
                                            .tooltip("Copy HTTP MCP config for this profile")
                                            .on_click(cx.listener(
                                                move |this, _ev: &ClickEvent, _w, cx| {
                                                    if !http_cfg_copy.is_empty() {
                                                        cx.write_to_clipboard(
                                                            gpui_kit::ClipboardItem::new_string(
                                                                http_cfg_copy.clone(),
                                                            ),
                                                        );
                                                        this.status = format!(
                                                            "Copied HTTP config for {}",
                                                            profile_name_http
                                                        );
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new(("mcp-profile-copy-stdio", idx))
                                            .xsmall()
                                            .outline()
                                            .icon(IconName::Copy)
                                            .label("Copy stdio")
                                            .disabled(!running)
                                            .tooltip("Copy stdio bridge config for this profile")
                                            .on_click(cx.listener(
                                                move |this, _ev: &ClickEvent, _w, cx| {
                                                    if !stdio_cfg_copy.is_empty() {
                                                        cx.write_to_clipboard(
                                                            gpui_kit::ClipboardItem::new_string(
                                                                stdio_cfg_copy.clone(),
                                                            ),
                                                        );
                                                        this.status = format!(
                                                            "Copied stdio config for {}",
                                                            profile_name_stdio
                                                        );
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new(("mcp-profile-edit-config", idx))
                                            .xsmall()
                                            .outline()
                                            .icon(IconName::FileCog)
                                            .label("Edit config")
                                            .tooltip("Edit HTTP/stdio config text for this profile")
                                            .on_click(cx.listener(
                                                move |this, _ev: &ClickEvent, window, cx| {
                                                    this.open_mcp_config_editor(
                                                        &pid_edit, window, cx,
                                                    );
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new(("mcp-profile-regen", idx))
                                            .xsmall()
                                            .outline()
                                            .icon(IconName::RotateCcw)
                                            .label("Regenerate")
                                            .tooltip("Generate a new token for this profile only")
                                            .on_click(cx.listener(
                                                move |this, _ev: &ClickEvent, _w, cx| {
                                                    this.regenerate_mcp_profile_token(&pid_regen);
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .when(can_remove_profile, |row| {
                                        row.child(
                                            Button::new(("mcp-profile-remove", idx))
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Trash)
                                                .label("Remove")
                                                .on_click(cx.listener(
                                                    move |this, _ev: &ClickEvent, _w, cx| {
                                                        this.remove_mcp_profile(&pid_remove);
                                                        cx.notify();
                                                    },
                                                )),
                                        )
                                    }),
                            )
                    }))
                    .when(running && first_profile_preview.is_some(), |col| {
                        col.child(
                            div()
                                .max_h(px(180.))
                                .overflow_hidden()
                                .p_2()
                                .rounded(radius)
                                .bg(gpui_kit::rgba(0x00000033))
                                .font_family("Consolas")
                                .text_xs()
                                .child(first_profile_preview.clone().unwrap_or_default()),
                        )
                    }),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().child("Animation"))
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        Checkbox::new(("ai-show-cursor", 0usize))
                                            .checked(self.ai_show_cursor)
                                            .on_change(cx.listener(|this, checked, _w, cx| {
                                                this.ai_show_cursor = *checked;
                                                this.save_ai_settings();
                                                cx.notify();
                                            })),
                                    )
                                    .child(div().text_xs().child("Virtual cursor")),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        Checkbox::new(("ai-show-overlay", 0usize))
                                            .checked(self.ai_show_overlay)
                                            .on_change(cx.listener(|this, checked, _w, cx| {
                                                this.ai_show_overlay = *checked;
                                                this.save_ai_settings();
                                                cx.notify();
                                            })),
                                    )
                                    .child(div().text_xs().child("Action overlays")),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        Checkbox::new(("ai-reduced-motion", 0usize))
                                            .checked(self.ai_reduced_motion)
                                            .on_change(cx.listener(|this, checked, _w, cx| {
                                                this.ai_reduced_motion = *checked;
                                                this.save_ai_settings();
                                                cx.notify();
                                            })),
                                    )
                                    .child(div().text_xs().child("Reduced motion")),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_xs().text_color(muted).child("Speed"))
                            .child(
                                Button::new("ai-speed-05")
                                    .xsmall()
                                    .map(|b| if (speed - 0.5).abs() < 0.01 { b.primary() } else { b.outline() })
                                    .label("0.5x")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                        this.ai_animation_speed = 0.5;
                                        this.save_ai_settings();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ai-speed-1")
                                    .xsmall()
                                    .map(|b| if (speed - 1.0).abs() < 0.01 { b.primary() } else { b.outline() })
                                    .label("1x")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                        this.ai_animation_speed = 1.0;
                                        this.save_ai_settings();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ai-speed-2")
                                    .xsmall()
                                    .map(|b| if (speed - 2.0).abs() < 0.01 { b.primary() } else { b.outline() })
                                    .label("2x")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                        this.ai_animation_speed = 2.0;
                                        this.save_ai_settings();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ai-speed-instant")
                                    .xsmall()
                                    .map(|b| if speed >= 5.0 { b.primary() } else { b.outline() })
                                    .label("Instant")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                        this.ai_animation_speed = 8.0;
                                        this.ai_reduced_motion = true;
                                        this.save_ai_settings();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().child("Activity log"))
                    .when(activity.is_empty(), |col| {
                        col.child(div().text_xs().text_color(muted).child("No AI tool calls yet"))
                    })
                    .children(activity.iter().map(|entry| {
                        h_flex()
                            .gap_2()
                            .items_center()
                            .w_full()
                            .text_xs()
                            .child(div().text_color(muted).child(entry.time.clone()))
                            .child(
                                div()
                                    .text_color(gpui_kit::rgb(0x22d3ee))
                                    .child(format!("[{}]", entry.agent)),
                            )
                            .child(
                                div()
                                    .text_color(if entry.ok {
                                        gpui_kit::rgb(0x22c55e)
                                    } else {
                                        gpui_kit::rgb(0xef4444)
                                    })
                                    .child(entry.tool.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(muted)
                                    .child(entry.summary.clone()),
                            )
                            .child(div().text_color(muted).child(format!("~{}t", entry.approx_tokens)))
                    })),
            );
        card.into_any_element()
    }

    fn render_shortcuts_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let mut card = v_flex()
            .w_full()
            .max_w(px(760.))
            .gap_3()
            .p_4()
            .border_1()
            .border_color(border)
            .rounded(cx.theme().radius)
            .child(div().text_base().child("Shortcuts"))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("Click a shortcut button then press the new key combination to change it (Esc to cancel). The configuration is saved automatically."),
            );

        for action in ShortcutAction::ALL {
            let capturing = self.capturing_shortcut == Some(action);
            let combo = if capturing {
                String::from("Press new keys...")
            } else {
                self.shortcuts.get(action).to_string()
            };
            let is_default = self.shortcuts.get(action) == action.default_combo();
            let row = h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_3()
                .child(div().text_sm().child(action.label()))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Button::new(("shortcut-bind", action as usize))
                                .small()
                                .map(|b| if capturing { b.primary() } else { b.outline() })
                                .label(combo)
                                .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                                    this.capturing_shortcut = if this.capturing_shortcut == Some(action) {
                                        None
                                    } else {
                                        Some(action)
                                    };
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("shortcut-reset", action as usize))
                                .small()
                                .ghost()
                                .label("Default")
                                .disabled(is_default)
                                .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                                    this.shortcuts.reset(action);
                                    this.shortcuts.save(this.store.as_ref(), action);
                                    if this.capturing_shortcut == Some(action) {
                                        this.capturing_shortcut = None;
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            card = card.child(row);
        }
        card.into_any_element()
    }

    fn apply_filter(&mut self, needle: &str) {
        let filtered: Vec<PathBuf> = self
            .files
            .iter()
            .filter(|p| {
                needle.is_empty()
                    || p.file_name()
                        .map(|n| n.to_string_lossy().to_lowercase().contains(needle))
                        .unwrap_or(false)
            })
            .cloned()
            .collect();
        let n = filtered.len();
        self.filtered_files = Rc::new(filtered);
        self.file_sizes = Rc::new(vec![size(px(100.), px(32.)); n]);
    }

    fn open_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.folder = Some(dir.clone());
        self.merge_checked.clear();
        self.checked_folders.clear();
        self.left_menu = None;
        self.start_scan(dir, cx);
    }

    fn start_scan(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.folder = Some(dir.clone());
        self.scan_gen = self.scan_gen.wrapping_add(1);
        let gen = self.scan_gen;
        self.scanning = true;
        self.status = format!("Scanning {}...", dir.display());
        cx.notify();

        let watch_dir = dir.clone();
        cx.spawn(async move |this, cx| {
            let dir2 = dir.clone();
            let (dirs, files) = cx
                .background_spawn(async move {
                    let mut dirs = Vec::new();
                    let mut files = Vec::new();
                    if let Ok(rd) = std::fs::read_dir(&dir2) {
                        for e in rd.flatten() {
                            let p = e.path();
                            if p.is_dir() {
                                dirs.push(p);
                            } else if p
                                .extension()
                                .and_then(|x| x.to_str())
                                .map(|x| x.eq_ignore_ascii_case("svg"))
                                .unwrap_or(false)
                            {
                                files.push(p);
                            }
                        }
                    }
                    dirs.sort();
                    files.sort();
                    (dirs, files)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.scan_gen != gen {
                    return;
                }
                this.scanning = false;
                this.subfolders = dirs;
                this.files = files;
                let files_now = this.files.clone();
                let dirs_now = this.subfolders.clone();
                this.merge_checked.retain(|p| files_now.contains(p));
                this.checked_folders.retain(|p| dirs_now.contains(p));
                let needle = this.filter_input.read(cx).value().to_lowercase();
                this.apply_filter(needle.trim());
                if let (Some(store), Some(folder)) = (&this.store, &this.folder) {
                    store.set("last_folder", &folder.to_string_lossy());
                }
                let folder_name = this
                    .folder
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                this.status = format!(
                    "Opened {} ({} files, {} subfolders)",
                    folder_name,
                    this.files.len(),
                    this.subfolders.len()
                );
                this.start_watcher(watch_dir, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn start_watcher(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.watch_gen = self.watch_gen.wrapping_add(1);
        let gen = self.watch_gen;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let d = dir.clone();
            let mut last_sig = cx.background_spawn(async move { dir_signature(&d) }).await;
            loop {
                let _ = executor.timer(std::time::Duration::from_millis(700)).await;
                let alive = this
                    .update(cx, |this, _| this.watch_gen == gen)
                    .unwrap_or(false);
                if !alive {
                    break;
                }
                let d = dir.clone();
                let sig = cx.background_spawn(async move { dir_signature(&d) }).await;
                if sig == last_sig {
                    continue;
                }
                last_sig = sig;
                let triggered = this
                    .update(cx, |this, cx| {
                        if this.watch_gen != gen {
                            return false;
                        }
                        if let Some(sel) = this.selected_file.clone() {
                            if !sel.exists() {
                                this.close_open_file();
                            } else if file_sig(&sel) != this.selected_file_sig {
                                this.open_file(sel, cx);
                            }
                        }
                        if this.folder.as_deref() == Some(dir.as_path()) {
                            this.start_scan(dir.clone(), cx);
                            return true;
                        }
                        false
                    })
                    .unwrap_or(false);
                if triggered {
                    break;
                }
            }
        })
        .detach();
    }

    fn create_subfolder(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let name = self.folder_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.status = String::from("Enter a subfolder name first");
            cx.notify();
            return;
        }
        if name.contains('/') || name.contains('\\') || name == "." || name == ".." {
            self.status = String::from("Invalid folder name");
            cx.notify();
            return;
        }
        let target = folder.join(&name);
        match std::fs::create_dir_all(&target) {
            Ok(_) => {
                self.status = format!("Created folder {}", target.display());
                self.start_scan(folder, cx);
            }
            Err(e) => {
                self.status = format!("Folder creation error: {}", e);
                cx.notify();
            }
        }
    }

    fn confirm_delete_selected(&mut self, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = self
            .merge_checked
            .iter()
            .filter(|p| self.files.contains(p))
            .cloned()
            .collect();
        let dirs: Vec<PathBuf> = self
            .checked_folders
            .iter()
            .filter(|p| self.subfolders.contains(p))
            .cloned()
            .collect();
        let total = files.len() + dirs.len();
        if total == 0 {
            return;
        }
        self.pending_delete = Some(PendingDelete {
            title: String::from("Delete selected items"),
            desc: format!(
                "Delete {} selected items ({} files, {} folders)?\nFolders will be deleted with all their contents.",
                total,
                files.len(),
                dirs.len()
            ),
            files,
            dirs,
        });
        self.left_menu = None;
        self.context_menu = None;
        cx.notify();
    }

    fn confirm_delete_entry(&mut self, path: PathBuf, is_dir: bool, cx: &mut Context<Self>) {
        let desc = if is_dir {
            format!("Delete folder {} and all its contents?", path.display())
        } else {
            format!("Delete file {}?", path.display())
        };
        self.pending_delete = Some(PendingDelete {
            title: String::from("Delete"),
            desc,
            files: if is_dir { Vec::new() } else { vec![path.clone()] },
            dirs: if is_dir { vec![path] } else { Vec::new() },
        });
        self.left_menu = None;
        self.context_menu = None;
        cx.notify();
    }

    fn delete_paths(&mut self, files: Vec<PathBuf>, dirs: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut errors = Vec::new();
        let mut deleted = 0usize;
        let mut deleted_paths: Vec<PathBuf> = Vec::new();
        for d in &dirs {
            match std::fs::remove_dir_all(d) {
                Ok(_) => {
                    deleted += 1;
                    deleted_paths.push(d.clone());
                }
                Err(e) => errors.push(format!("{}: {}", d.display(), e)),
            }
        }
        for f in &files {
            match std::fs::remove_file(f) {
                Ok(_) => {
                    deleted += 1;
                    deleted_paths.push(f.clone());
                }
                Err(e) => errors.push(format!("{}: {}", f.display(), e)),
            }
        }
        for p in &deleted_paths {
            self.merge_checked.remove(p);
            self.checked_folders.remove(p);
            self.thumbs.remove(p);
        }
        if let Some(sel) = self.selected_file.clone() {
            if deleted_paths
                .iter()
                .any(|p| sel == *p || sel.starts_with(p))
                || !sel.exists()
            {
                self.close_open_file();
            }
        }
        self.left_menu = None;
        self.status = if errors.is_empty() {
            format!("Deleted {} items", deleted)
        } else {
            format!("Deleted {} items; errors: {}", deleted, errors.join("; "))
        };
        if let Some(dir) = self.folder.clone() {
            self.start_scan(dir, cx);
        } else {
            cx.notify();
        }
    }

    fn open_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.load_gen = self.load_gen.wrapping_add(1);
        let gen = self.load_gen;
        self.selected_file = Some(path.clone());
        self.selected_file_sig = file_sig(&path);
        self.file_bytes = None;
        self.left_menu = None;
        self.doc = None;
        self.tree = None;
        self.doc_gpu_ok = false;
        self.doc_loading = Some(path.clone());
        self.preview_image = None;
        self.preview_px = [0, 0];
        self.preview_key = None;
        self.preview_in_flight = None;
        self.highlight_image = None;
        self.highlight_rect = [0, 0, 0, 0];
        self.highlight_key = None;
        self.highlight_want = None;
        self.highlight_in_flight = None;
        self.zoom = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.panning = false;
        self.pan_last = None;
        self.marquee = None;
        self.marquee_additive = false;
        self.hovered_object = None;
        self.context_menu = None;
        self.selected_objects.clear();
        self.hidden_objects.clear();
        self.soft_deleted_objects.clear();
        self.hide_gen = self.hide_gen.wrapping_add(1);
        self.visible_objects = Rc::new(Vec::new());
        self.collapsed.clear();
        self.object_sizes = Rc::new(Vec::new());
        self.object_scroll = VirtualListScrollHandle::new();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        self.status = format!("Loading {}...", name);
        cx.notify();

        let parser = self.parser.clone();
        cx.spawn(async move |this, cx| {
            let path2 = path.clone();
            let parser2 = parser.clone();
            let result = cx
                .background_spawn(async move {
                    let src = std::fs::read_to_string(&path2).map_err(anyhow::Error::from)?;
                    let bytes = src.len() as u64;
                    let doc = SvgDoc::from_source(path2, src)?;
                    let tree = parser2(&doc.source)?;
                    let gpu_ok = gpu::tree_supported(&tree);
                    Ok::<_, anyhow::Error>((doc, tree, gpu_ok, bytes))
                })
                .await;
            let display_path = path.display().to_string();
            let _ = this.update(cx, |this, cx| {
                if this.load_gen != gen {
                    return;
                }
                this.doc_loading = None;
                match result {
                    Ok((doc, tree, gpu_ok, bytes)) => {
                        let n = doc.objects.len();
                        this.file_bytes = Some(bytes);
                        this.selected_file_sig = file_sig(&path);
                        let doc_arc = Arc::new(doc);
                        let collapsed: HashSet<usize> = if n > 200 {
                            doc_arc
                                .objects
                                .iter()
                                .enumerate()
                                .filter(|(_, o)| !o.children.is_empty())
                                .map(|(i, _)| i)
                                .collect()
                        } else {
                            HashSet::new()
                        };
                        let visible = rebuild_visible(&doc_arc, &collapsed);
                        let vis_n = visible.len();
                        this.doc = Some(doc_arc.clone());
                        this.tree = Some(Arc::new(tree));
                        this.doc_gpu_ok = gpu_ok;
                        this.tree_gen = this.tree_gen.wrapping_add(1);
                        this.hidden_objects.clear();
                        this.soft_deleted_objects.clear();
                        this.collapsed = collapsed;
                        this.visible_objects = Rc::new(visible);
                        this.object_sizes = Rc::new(vec![size(px(100.), px(26.)); vis_n]);
                        this.selected_objects.clear();
                        this.hovered_object = None;
                        this.marquee = None;
                        this.panning = false;
                        this.pan_last = None;
                        this.context_menu = None;
                        this.preview_image = None;
                        this.preview_key = None;
                        this.preview_in_flight = None;
                        this.status = format!("Opened {} ({} objects)", display_path, n);

                        let bbox_doc = doc_arc;
                        let bbox_parser = this.parser.clone();
                        let bbox_gen = gen;
                        cx.spawn(async move |this, cx| {
                            cx.background_spawn(async move {
                                for id in 0..bbox_doc.objects.len() {
                                    bbox_doc.compute_bbox_simple(id, bbox_parser.as_ref());
                                }
                            })
                            .await;
                            let _ = this.update(cx, |this, cx| {
                                if this.load_gen == bbox_gen {
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    Err(e) => {
                        this.doc = None;
                        this.tree = None;
                        this.file_bytes = None;
                        this.visible_objects = Rc::new(Vec::new());
                        this.collapsed.clear();
                        this.object_sizes = Rc::new(Vec::new());
                        this.status = format!("Error: {}", e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close_open_file(&mut self) {
        self.selected_file = None;
        self.selected_file_sig = None;
        self.file_bytes = None;
        self.doc = None;
        self.tree = None;
        self.doc_gpu_ok = false;
        self.doc_loading = None;
        self.preview_image = None;
        self.preview_px = [0, 0];
        self.preview_key = None;
        self.preview_in_flight = None;
        self.highlight_image = None;
        self.highlight_rect = [0, 0, 0, 0];
        self.highlight_key = None;
        self.highlight_want = None;
        self.highlight_in_flight = None;
        self.zoom = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.panning = false;
        self.pan_last = None;
        self.marquee = None;
        self.marquee_additive = false;
        self.hovered_object = None;
        self.context_menu = None;
        self.selected_objects.clear();
        self.hidden_objects.clear();
        self.soft_deleted_objects.clear();
        self.hide_gen = self.hide_gen.wrapping_add(1);
        self.visible_objects = Rc::new(Vec::new());
        self.collapsed.clear();
        self.object_sizes = Rc::new(Vec::new());
        self.object_scroll = VirtualListScrollHandle::new();
        self.status = String::from("No SVG file open");
    }

    fn is_hidden(&self, id: usize) -> bool {
        let Some(doc) = self.doc.as_ref() else {
            return false;
        };
        let mut cur = Some(id);
        while let Some(i) = cur {
            if self.hidden_objects.contains(&i) {
                return true;
            }
            cur = doc.objects.get(i).and_then(|o| o.parent);
        }
        false
    }

    fn is_soft_deleted(&self, id: usize) -> bool {
        let Some(doc) = self.doc.as_ref() else {
            return false;
        };
        let mut cur = Some(id);
        while let Some(i) = cur {
            if self.soft_deleted_objects.contains(&i) {
                return true;
            }
            cur = doc.objects.get(i).and_then(|o| o.parent);
        }
        false
    }

    fn is_excluded(&self, id: usize) -> bool {
        self.is_hidden(id) || self.is_soft_deleted(id)
    }

    fn refresh_excluded_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(h) = self.hovered_object {
            if self.is_excluded(h) {
                self.hovered_object = None;
            }
        }
        let Some(doc) = self.doc.clone() else {
            cx.notify();
            return;
        };
        let mut excluded = self.hidden_objects.clone();
        excluded.extend(self.soft_deleted_objects.iter().copied());
        self.hide_gen = self.hide_gen.wrapping_add(1);
        let gen = self.hide_gen;
        let load_gen = self.load_gen;
        let parser = self.parser.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let tree_res = cx
                .background_spawn(async move {
                    let src = doc.source_without_hidden(&excluded);
                    let tree = (parser)(&src)?;
                    let gpu_ok = gpu::tree_supported(&tree);
                    Ok::<_, anyhow::Error>((tree, gpu_ok))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.load_gen != load_gen || this.hide_gen != gen {
                    return;
                }
                match tree_res {
                    Ok((tree, gpu_ok)) => {
                        this.tree = Some(Arc::new(tree));
                        this.doc_gpu_ok = gpu_ok;
                        this.tree_gen = this.tree_gen.wrapping_add(1);
                        this.preview_key = None;
                        this.highlight_key = None;
                        this.highlight_image = None;
                        this.highlight_want = None;
                        this.hovered_object = None;
                        let hidden_n = this.hidden_objects.len();
                        let del_n = this.soft_deleted_objects.len();
                        this.status = match (hidden_n, del_n) {
                            (0, 0) => String::from("Showing all objects"),
                            (h, 0) => format!("Hiding {} objects", h),
                            (0, d) => format!("Marking {} objects for soft delete", d),
                            (h, d) => format!("Hiding {} · pending delete {}", h, d),
                        };
                    }
                    Err(e) => {
                        this.status = format!("Visibility update error: {}", e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_visibility(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.hidden_objects.contains(&id) {
            self.hidden_objects.remove(&id);
        } else {
            self.hidden_objects.insert(id);
        }
        self.refresh_excluded_preview(cx);
    }

    fn push_file_undo(&mut self, entry: FileHistoryEntry) {
        self.file_undo_stack.push(entry);
        if self.file_undo_stack.len() > 50 {
            self.file_undo_stack.remove(0);
        }
        self.file_redo_stack.clear();
    }

    fn toggle_soft_delete(&mut self, id: usize, cx: &mut Context<Self>) {
        let before = self.soft_deleted_objects.clone();
        if self.soft_deleted_objects.contains(&id) {
            self.soft_deleted_objects.remove(&id);
        } else {
            self.soft_deleted_objects.insert(id);
        }
        if let Some(path) = self.selected_file.clone() {
            self.push_file_undo(FileHistoryEntry::SoftDelete {
                path,
                before,
                after: self.soft_deleted_objects.clone(),
            });
        }
        self.refresh_excluded_preview(cx);
    }

    fn soft_delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected_objects.is_empty() {
            return;
        }
        let before = self.soft_deleted_objects.clone();
        let all_marked = self
            .selected_objects
            .iter()
            .all(|id| self.soft_deleted_objects.contains(id));
        if all_marked {
            for id in &self.selected_objects {
                self.soft_deleted_objects.remove(id);
            }
        } else {
            self.soft_deleted_objects
                .extend(self.selected_objects.iter().copied());
        }
        if let Some(path) = self.selected_file.clone() {
            self.push_file_undo(FileHistoryEntry::SoftDelete {
                path,
                before,
                after: self.soft_deleted_objects.clone(),
            });
        }
        self.refresh_excluded_preview(cx);
    }

    fn commit_soft_deleted(&mut self, cx: &mut Context<Self>) {
        let (Some(doc), Some(path)) = (self.doc.clone(), self.selected_file.clone()) else {
            return;
        };
        if self.soft_deleted_objects.is_empty() {
            return;
        }
        let removed_count = self.soft_deleted_objects.len();
        let before_src = doc.source.clone();
        let new_src = doc.source_without_hidden(&self.soft_deleted_objects);
        self.push_file_undo(FileHistoryEntry::FileContent {
            path: path.clone(),
            before: before_src,
            after: new_src.clone(),
            desc: format!("Delete {} objects", removed_count),
        });
        self.apply_file_source_edit(
            path,
            new_src,
            format!("Deleted {} objects from file", removed_count),
            cx,
        );
    }

    fn apply_file_source_edit(
        &mut self,
        path: PathBuf,
        new_src: String,
        ok_status: String,
        cx: &mut Context<Self>,
    ) {
        let gen = self.load_gen;
        let parser = self.parser.clone();
        self.status = String::from("Updating SVG file...");
        cx.notify();

        cx.spawn(async move |this, cx| {
            let path2 = path.clone();
            let result = cx
                .background_spawn(async move {
                    std::fs::write(&path2, &new_src).map_err(anyhow::Error::from)?;
                    let bytes = new_src.len() as u64;
                    let new_doc = SvgDoc::from_source(path2, new_src)?;
                    let tree = (parser)(&new_doc.source)?;
                    let gpu_ok = gpu::tree_supported(&tree);
                    Ok::<_, anyhow::Error>((new_doc, tree, gpu_ok, bytes))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.load_gen != gen {
                    return;
                }
                match result {
                    Ok((new_doc, tree, gpu_ok, bytes)) => {
                        this.thumbs.remove(&path);
                        if this.selected_file.as_ref() == Some(&path) {
                            let n = new_doc.objects.len();
                            this.file_bytes = Some(bytes);
                            this.selected_file_sig = file_sig(&path);
                            let doc_arc = Arc::new(new_doc);
                            let collapsed: HashSet<usize> = if n > 200 {
                                doc_arc
                                    .objects
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, o)| !o.children.is_empty())
                                    .map(|(i, _)| i)
                                    .collect()
                            } else {
                                HashSet::new()
                            };
                            let visible = rebuild_visible(&doc_arc, &collapsed);
                            let vis_n = visible.len();
                            this.doc = Some(doc_arc.clone());
                            this.tree = Some(Arc::new(tree));
                            this.doc_gpu_ok = gpu_ok;
                            this.tree_gen = this.tree_gen.wrapping_add(1);
                            this.hidden_objects.clear();
                            this.soft_deleted_objects.clear();
                            this.collapsed = collapsed;
                            this.visible_objects = Rc::new(visible);
                            this.object_sizes = Rc::new(vec![size(px(100.), px(26.)); vis_n]);
                            this.selected_objects.clear();
                            this.last_selected_object = None;
                            this.hovered_object = None;
                            this.context_menu = None;
                            this.preview_key = None;
                            this.highlight_key = None;
                            this.highlight_image = None;
                            this.highlight_want = None;

                            let bbox_doc = doc_arc;
                            let bbox_parser = this.parser.clone();
                            let bbox_gen = gen;
                            cx.spawn(async move |this, cx| {
                                cx.background_spawn(async move {
                                    for id in 0..bbox_doc.objects.len() {
                                        bbox_doc.compute_bbox_simple(id, bbox_parser.as_ref());
                                    }
                                })
                                .await;
                                let _ = this.update(cx, |this, cx| {
                                    if this.load_gen == bbox_gen {
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                        }
                        this.status = ok_status;
                    }
                    Err(e) => {
                        this.status = format!("File update error: {}", e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if self.editor_open {
            if self.editor.undo() {
                self.sync_editor_tree(cx);
                self.status = String::from("Undo in Editor");
            } else {
                self.status = String::from("Nothing to undo");
            }
            cx.notify();
            return;
        }
        let Some(entry) = self.file_undo_stack.pop() else {
            self.status = String::from("No file action to undo");
            cx.notify();
            return;
        };
        self.file_redo_stack.push(entry.clone());
        match entry {
            FileHistoryEntry::SoftDelete { path, before, .. } => {
                if self.selected_file.as_ref() == Some(&path) {
                    self.soft_deleted_objects = before;
                    self.refresh_excluded_preview(cx);
                } else {
                    self.status = String::from("Undid soft-delete mark");
                    cx.notify();
                }
            }
            FileHistoryEntry::FileContent {
                path, before, desc, ..
            } => {
                self.apply_file_source_edit(path, before, format!("Undo: {}", desc), cx);
            }
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if self.editor_open {
            if self.editor.redo() {
                self.sync_editor_tree(cx);
                self.status = String::from("Redo in Editor");
            } else {
                self.status = String::from("Nothing to redo");
            }
            cx.notify();
            return;
        }
        let Some(entry) = self.file_redo_stack.pop() else {
            self.status = String::from("No file action to redo");
            cx.notify();
            return;
        };
        self.file_undo_stack.push(entry.clone());
        match entry {
            FileHistoryEntry::SoftDelete { path, after, .. } => {
                if self.selected_file.as_ref() == Some(&path) {
                    self.soft_deleted_objects = after;
                    self.refresh_excluded_preview(cx);
                } else {
                    self.status = String::from("Redid soft-delete mark");
                    cx.notify();
                }
            }
            FileHistoryEntry::FileContent {
                path, after, desc, ..
            } => {
                self.apply_file_source_edit(path, after, format!("Redo: {}", desc), cx);
            }
        }
    }

    fn copy_selected_objects(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let ids = self.export_ids();
        if ids.is_empty() {
            self.status = String::from("No objects selected to copy");
            cx.notify();
            return;
        }
        let parser = self.parser.clone();
        let paste_key = self.shortcuts.get(ShortcutAction::Paste).to_string();
        cx.spawn(async move |this, cx| {
            let copied = cx
                .background_spawn(async move {
                    editor::copy_objects_from_doc(&doc, &ids, parser.as_ref())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if copied.is_empty() {
                    this.status = String::from("Could not copy selected objects");
                } else {
                    let n = copied.len();
                    this.clipboard = copied;
                    this.status = format!(
                        "Copied {} objects (press {} to paste into Editor)",
                        n, paste_key
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn paste_to_editor(&mut self, cx: &mut Context<Self>) {
        if self.clipboard.is_empty() {
            self.status = String::from("Clipboard is empty — copy objects from an SVG file first");
            cx.notify();
            return;
        }
        self.editor_open = true;
        self.save_editor_open_flag();
        self.settings_open = false;
        self.context_menu = None;
        self.left_menu = None;
        let pasted = self.editor.paste_items(&self.clipboard);
        self.sync_editor_tree(cx);
        self.status = format!("Pasted {} objects into Editor", pasted.len());
        cx.notify();
    }

    fn sync_editor_tree(&mut self, cx: &mut Context<Self>) {
        self.schedule_editor_save(cx);
        cx.notify();
    }

    fn bump_revision(
        &mut self,
        by: &str,
        changed: Vec<u64>,
        action: Option<String>,
        agent: Option<String>,
    ) {
        self.revision = self.revision.wrapping_add(1);
        let event = mcp::ChangeEvent {
            rev: self.revision,
            by: by.to_string(),
            changed,
            action,
            agent,
        };
        if let Some(server) = &self.mcp_server {
            server.publish_change(event);
        } else {
            self.mcp_shared.update(event);
        }
    }

    fn schedule_editor_save(&mut self, cx: &mut Context<Self>) {
        if !self.mcp_in_action {
            self.bump_revision("user", Vec::new(), None, None);
        }
        self.editor_save_gen = self.editor_save_gen.wrapping_add(1);
        if self.editor_save_running {
            return;
        }
        self.editor_save_running = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                let gen = match this.update(cx, |this, _| this.editor_save_gen) {
                    Ok(g) => g,
                    Err(_) => return,
                };
                let _ = executor.timer(std::time::Duration::from_millis(350)).await;
                let done = this
                    .update(cx, |this, _| {
                        if this.editor_save_gen != gen {
                            return false;
                        }
                        this.flush_editor_save();
                        this.editor_save_running = false;
                        true
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    fn flush_editor_save(&mut self) {
        if let Some(store) = &self.store {
            let json = self.editor.to_persisted_json();
            store.set(EDITOR_STATE_KEY, &json);
            self.persist_background_settings(store);
        }
    }

    fn persist_background_settings(&self, store: &AppStore) {
        store.set(EDITOR_BG_MODE_KEY, self.editor_bg_mode.as_str());
        store.set(EDITOR_BG_COLOR_KEY, &self.editor_bg_color_hex);
        let image_path = self
            .editor_bg_image_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        store.set(EDITOR_BG_IMAGE_KEY, &image_path);
        let rect = &self.editor_bg_rect;
        store.set(
            EDITOR_BG_RECT_KEY,
            &format!("{},{},{},{}", rect[0], rect[1], rect[2], rect[3]),
        );
        store.set(
            EDITOR_BG_LOCK_KEY,
            if self.editor_bg_aspect_lock { "1" } else { "0" },
        );
    }

    fn choose_editor_bg_image(&mut self, cx: &mut Context<Self>) {
        self.status = String::from("Choosing background image...");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_spawn(async move {
                    rfd::FileDialog::new()
                        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp", "gif"])
                        .pick_file()
                })
                .await;
            let Some(path) = picked else {
                let _ = this.update(cx, |this, cx| {
                    this.status = String::from("Background image selection cancelled");
                    cx.notify();
                });
                return;
            };
            let path_load = path.clone();
            let loaded = cx
                .background_spawn(async move { load_bg_render_image(&path_load) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some((image, dims)) = loaded {
                    this.editor_bg_image = Some(image);
                    this.editor_bg_image_dims = Some(dims);
                    this.editor_bg_image_path = Some(path.clone());
                    this.editor_bg_mode = EditorBgMode::Image;
                    let cw = this.editor.canvas_w.max(1.0);
                    let ch = this.editor.canvas_h.max(1.0);
                    if this.editor_bg_aspect_lock && dims.0 > 0 && dims.1 > 0 {
                        let iw = dims.0 as f32;
                        let ih = dims.1 as f32;
                        let scale = (cw / iw).min(ch / ih);
                        let w = (iw * scale).max(1.0);
                        let h = (ih * scale).max(1.0);
                        this.editor_bg_rect = [(cw - w) * 0.5, (ch - h) * 0.5, w, h];
                    } else {
                        this.editor_bg_rect = [0.0, 0.0, cw, ch];
                    }
                    this.editor_bg_selected = false;
                    this.status = format!("Background image: {}", path.display());
                    this.schedule_editor_save(cx);
                } else {
                    this.status = String::from("Could not load background image");
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_editor_open_flag(&self) {
        if let Some(store) = &self.store {
            store.set(EDITOR_OPEN_KEY, if self.editor_open { "1" } else { "0" });
        }
    }

    fn prepare_editor_layers(&mut self, cx: &mut Context<Self>) {
        if !self.editor_open {
            return;
        }
        if self.editor_bg_mode == EditorBgMode::Transparent {
            let key = (
                self.editor.canvas_w.round().max(1.0) as u32,
                self.editor.canvas_h.round().max(1.0) as u32,
            );
            let need = self
                .editor_checkerboard
                .as_ref()
                .map(|(k, _)| *k != key)
                .unwrap_or(true);
            if need {
                self.editor_checkerboard =
                    make_checkerboard_image(key.0, key.1).map(|img| (key, img));
            }
        }
        let sig = self.editor.render_plan_signature();
        if sig != self.editor_plan_sig {
            self.editor_plan_sig = sig;
            self.editor_render_plan = self.editor.render_fragments();
        }
        let abs_map = self.editor.abs_rects();
        let idle = !self.editor_dragging
            && self.editor_resizing.is_none()
            && self.editor_layer_drag.is_none()
            && !self.editor_panning;
        let mut spawns: Vec<(u64, u32, u32, String, [f32; 4])> = Vec::new();
        for frag in &self.editor_render_plan {
            let Some(abs) = abs_map.get(&frag.owner_id).copied() else {
                continue;
            };
            let (pw, ph) = editor_layer_px_size(abs, frag.view_box);
            let needs = match self.editor_layer_images.get(&frag.key) {
                None => true,
                Some(existing) => {
                    idle
                        && (pw as f32 > existing.px_w as f32 * 1.4
                            || ph as f32 > existing.px_h as f32 * 1.4)
                }
            };
            if needs && !self.editor_layer_in_flight.contains_key(&frag.key) {
                spawns.push((frag.key, pw, ph, frag.body.clone(), frag.view_box));
            }
        }
        for (key, pw, ph, body, view_box) in spawns {
            self.editor_layer_in_flight.insert(key, (pw, ph));
            let session = self.editor_layer_session;
            let parser = self.parser.clone();
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_spawn(async move {
                        render_editor_fragment(&parser, &body, view_box, pw, ph)
                            .map(|image| (image, pw, ph))
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.editor_layer_session != session {
                        return;
                    }
                    this.editor_layer_in_flight.remove(&key);
                    if let Some((image, pw, ph)) = result {
                        let better = this
                            .editor_layer_images
                            .get(&key)
                            .map_or(true, |old| pw >= old.px_w || ph >= old.px_h);
                        if better {
                            this.editor_layer_images.insert(
                                key,
                                EditorLayerImage {
                                    image,
                                    px_w: pw,
                                    px_h: ph,
                                },
                            );
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn cancel_pointer_drags(&mut self) -> bool {
        let had = self.editor_dragging
            || self.editor_resizing.is_some()
            || self.editor_bg_dragging
            || self.editor_bg_resizing.is_some()
            || self.editor_panning
            || self.editor_layer_drag.is_some();
        if !had {
            return false;
        }
        self.editor_dragging = false;
        self.editor_drag_last = None;
        self.editor_drag_start = None;
        self.editor_drag_start_bounds = None;
        self.editor_drag_undo_pushed = false;
        self.editor_resizing = None;
        self.editor_bg_dragging = false;
        self.editor_bg_drag_start = None;
        self.editor_bg_drag_rect = None;
        self.editor_bg_resizing = None;
        self.editor_panning = false;
        self.editor_pan_last = None;
        self.editor_layer_drag = None;
        self.editor_layer_drag_undo_pushed = false;
        self.editor_layer_pointer = None;
        true
    }

    fn start_editor_layer_autoscroll(&mut self, cx: &mut Context<Self>) {
        if self.editor_layer_autoscroll_running {
            return;
        }
        self.editor_layer_autoscroll_running = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                let _ = executor.timer(std::time::Duration::from_millis(16)).await;
                let keep = this
                    .update(cx, |this, cx| {
                        if this.editor_layer_drag.is_none() {
                            this.editor_layer_autoscroll_running = false;
                            this.editor_layer_pointer = None;
                            false
                        } else {
                            this.editor_layer_autoscroll_tick(cx);
                            true
                        }
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    fn editor_layer_autoscroll_tick(&mut self, cx: &mut Context<Self>) {
        if self.editor_layer_drag.is_none() {
            return;
        }
        if !left_mouse_down() {
            self.cancel_pointer_drags();
            self.editor_layer_autoscroll_running = false;
            cx.notify();
            return;
        }
        let Some((_, py)) = self.editor_layer_pointer else {
            return;
        };
        let bounds = self.editor_layers_scroll.bounds();
        let top = f32::from(bounds.origin.y);
        let height = f32::from(bounds.size.height);
        if height < 1.0 {
            return;
        }
        let bottom = top + height;
        let edge = 34.0_f32.min(height * 0.4);
        let max_speed = 26.0_f32;
        let mut dy = 0.0_f32;
        if py < top + edge {
            let t = ((top + edge - py) / edge).clamp(0.0, 1.0);
            dy = 2.0 + t * max_speed;
        } else if py > bottom - edge {
            let t = ((py - (bottom - edge)) / edge).clamp(0.0, 1.0);
            dy = -(2.0 + t * max_speed);
        }
        if dy.abs() <= 0.01 {
            return;
        }
        let cur = self.editor_layers_scroll.offset();
        let max = self.editor_layers_scroll.max_offset();
        let cur_y = cur.y.as_f32();
        let min_y = -max.y.as_f32().abs();
        let new_y = (cur_y + dy).clamp(min_y, 0.0);
        if (new_y - cur_y).abs() > 0.001 {
            self.editor_layers_scroll
                .set_offset(gpui_kit::point(px(0.0), px(new_y)));
            cx.notify();
        }
        if let Some((key, _)) = self
            .editor_layer_row_bounds
            .iter()
            .find(|(_, (y0, y1))| py >= *y0 && py < *y1)
            .map(|(k, b)| (*k, *b))
        {
            self.apply_editor_layer_drag_row(key, py, cx);
        }
    }

    fn apply_editor_layer_drag_row(&mut self, row_key: u64, pointer_y: f32, cx: &mut Context<Self>) {
        let Some(drag_id) = self.editor_layer_drag else {
            return;
        };
        let visually_before = self
            .editor_layer_row_bounds
            .get(&row_key)
            .map(|(y0, y1)| pointer_y < (y0 + y1) * 0.5)
            .unwrap_or(true);
        if row_key & (1u64 << 63) != 0 {
            let group_id = (row_key >> 32) & 0x7fff_ffff;
            let obj_id = (row_key & 0xffff_ffff) as usize;
            if drag_id == group_id {
                return;
            }
            if !self.editor_layer_drag_undo_pushed {
                self.editor.push_undo();
                self.editor_layer_drag_undo_pushed = true;
            }
            if self
                .editor
                .insert_item_into_group(drag_id, group_id, Some(obj_id), visually_before)
            {
                self.editor_expanded.insert(group_id);
                let group_name = self.editor.item_name(group_id).unwrap_or_default();
                let child_name = self.editor.item_name(drag_id).unwrap_or_default();
                self.status = format!(
                    "Inserted layer {} into group {} {}",
                    child_name,
                    group_name,
                    if visually_before { "above" } else { "below" }
                );
                self.sync_editor_tree(cx);
                cx.notify();
            }
        } else {
            let item_id = row_key;
            if drag_id == item_id {
                return;
            }
            if !self.editor_layer_drag_undo_pushed {
                self.editor.push_undo();
                self.editor_layer_drag_undo_pushed = true;
            }
            if self
                .editor
                .move_item_relative(drag_id, item_id, visually_before)
            {
                self.sync_editor_tree(cx);
                let moved_name = self.editor.item_name(drag_id).unwrap_or_default();
                let target_name = self.editor.item_name(item_id).unwrap_or_default();
                self.status = format!(
                    "Moved layer {} {} {}",
                    moved_name,
                    if visually_before {
                        "above"
                    } else {
                        "below"
                    },
                    target_name
                );
                cx.notify();
            }
        }
    }

    fn confirm_new_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = EditorState::default();
        self.editor_expanded.clear();
        self.editor_layer_row_bounds.clear();
        self.editor_render_plan.clear();
        self.editor_plan_sig = 0;
        self.editor_layer_images.clear();
        self.editor_layer_in_flight.clear();
        self.editor_layer_session = self.editor_layer_session.wrapping_add(1);
        self.editor_dragging = false;
        self.editor_drag_last = None;
        self.editor_drag_start = None;
        self.editor_drag_start_bounds = None;
        self.editor_drag_undo_pushed = false;
        self.editor_resizing = None;
        self.editor_hover_item = None;
        self.editor_layer_drag = None;
        self.editor_layer_drag_undo_pushed = false;
        self.editor_bg_selected = false;
        self.editor_bg_dragging = false;
        self.editor_bg_drag_start = None;
        self.editor_bg_drag_rect = None;
        self.editor_bg_resizing = None;
        self.editor_zoom = 1.0;
        self.editor_pan_x = 0.0;
        self.editor_pan_y = 0.0;
        self.editor_modal = None;
        self.editor_open = true;
        self.save_editor_open_flag();
        self.flush_editor_save();
        self.status = String::from("Created new Editor");
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn open_editor_rename(&mut self, item_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.editor.item_name(item_id) else {
            return;
        };
        self.editor_layer_drag = None;
        self.editor_layer_drag_undo_pushed = false;
        self.editor_modal = Some(EditorModal::Rename(item_id));
        let input = self.editor_rename_input.clone();
        input.update(cx, |state, cx| {
            state.set_value(current, window, cx);
            state.focus(window, cx);
        });
        self.status = String::from("Rename layer");
        cx.notify();
    }

    fn commit_editor_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(EditorModal::Rename(item_id)) = self.editor_modal.clone() else {
            return;
        };
        let name = self.editor_rename_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.status = String::from("Layer name cannot be empty");
            cx.notify();
            return;
        }
        if self.editor.rename_item(item_id, &name) {
            self.sync_editor_tree(cx);
            self.status = format!("Renamed layer to {}", name);
        } else {
            self.status = format!("Layer name unchanged: {}", name);
        }
        self.editor_modal = None;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn sync_canvas_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let idx = Some(editor_canvas_preset_index(
            self.editor.canvas_w,
            self.editor.canvas_h,
        ));
        self.editor_canvas_select
            .update(cx, |state, cx| state.set_selected_index(idx, window, cx));
    }

    fn apply_editor_canvas_preset(
        &mut self,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, pw, ph)) = EDITOR_CANVAS_PRESETS
            .iter()
            .find(|(l, _, _)| *l == label.as_str())
        else {
            return;
        };
        if *pw <= 0.0 || *ph <= 0.0 {
            return;
        }
        self.editor.canvas_w = *pw;
        self.editor.canvas_h = *ph;
        let w_text = format!("{}", pw.round() as i64);
        let h_text = format!("{}", ph.round() as i64);
        self.editor_canvas_w_input.update(cx, |state, cx| {
            state.set_value(w_text, window, cx);
        });
        self.editor_canvas_h_input.update(cx, |state, cx| {
            state.set_value(h_text, window, cx);
        });
        self.schedule_editor_save(cx);
        self.status = format!("Canvas set to {} × {}", pw, ph);
        cx.notify();
    }

    fn open_editor_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_layer_drag = None;
        self.editor_layer_drag_undo_pushed = false;
        self.editor_modal = Some(EditorModal::Export);
        let w_text = format!("{}", self.editor.canvas_w.round() as i64);
        let h_text = format!("{}", self.editor.canvas_h.round() as i64);
        self.editor_canvas_w_input.update(cx, |state, cx| {
            state.set_value(w_text, window, cx);
        });
        self.editor_canvas_h_input.update(cx, |state, cx| {
            state.set_value(h_text, window, cx);
        });
        let bg_cur = self.editor_export_bg_input.read(cx).value().to_string();
        if bg_cur.trim().is_empty() {
            self.editor_export_bg_input.update(cx, |state, cx| {
                state.set_value("#ffffff", window, cx);
            });
        }
        self.sync_canvas_select(window, cx);
        cx.notify();
    }

    fn export_background_hex(&self) -> Option<String> {
        if self.editor_bg_mode != EditorBgMode::Color {
            return None;
        }
        let rgb = parse_hex_color(&self.editor_bg_color_hex).unwrap_or([255, 255, 255]);
        Some(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]))
    }

    fn export_background_image_uri(&self) -> Option<String> {
        if self.editor_bg_mode != EditorBgMode::Image {
            return None;
        }
        let path = self.editor_bg_image_path.as_ref()?;
        background_image_data_uri(path)
    }

    fn export_editor_svg(&mut self, cx: &mut Context<Self>) {
        if self.editor.items.is_empty() {
            self.status = String::from("Editor is empty");
            cx.notify();
            return;
        }
        let background = self.export_background_hex();
        let bg_image_uri = self.export_background_image_uri();
        let bg_image_arg = bg_image_uri
            .as_deref()
            .map(|uri| (uri, self.editor_bg_rect));
        let svg_str = self
            .editor
            .to_svg_string_full(background.as_deref(), bg_image_arg);
        let default_dir = self.folder.clone();
        cx.spawn(async move |this, cx| {
            let out = cx
                .background_spawn(async move {
                    let mut dlg = rfd::FileDialog::new()
                        .set_file_name("editor-export.svg")
                        .add_filter("SVG", &["svg"]);
                    if let Some(dir) = default_dir {
                        dlg = dlg.set_directory(dir);
                    }
                    let Some(path) = dlg.save_file() else {
                        return Ok::<_, anyhow::Error>(None);
                    };
                    std::fs::write(&path, svg_str)?;
                    Ok(Some(path))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match out {
                    Ok(Some(p)) => {
                        this.status = format!("Exported SVG -> {}", p.display());
                    }
                    Ok(None) => {}
                    Err(e) => {
                        this.status = format!("SVG export error: {}", e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn export_editor_png(&mut self, cx: &mut Context<Self>) {
        if self.editor.items.is_empty() {
            self.status = String::from("Editor is empty");
            cx.notify();
            return;
        }
        let background_hex = self.export_background_hex();
        let svg_str = self.editor.to_svg_string_with_bg(None);
        let cw = self.editor.canvas_w;
        let ch = self.editor.canvas_h;
        let parser = self.parser.clone();
        let default_dir = self.folder.clone();
        let bg_color = background_hex.as_deref().and_then(parse_hex_color).map(|[r, g, b]| {
            tiny_skia::Color::from_rgba8(r, g, b, 255)
        });
        let bg_image_path = if self.editor_bg_mode == EditorBgMode::Image {
            self.editor_bg_image_path.clone()
        } else {
            None
        };
        let bg_rect = self.editor_bg_rect;
        cx.spawn(async move |this, cx| {
            let out = cx
                .background_spawn(async move {
                    let mut dlg = rfd::FileDialog::new()
                        .set_file_name("editor-export.png")
                        .add_filter("PNG", &["png"]);
                    if let Some(dir) = default_dir {
                        dlg = dlg.set_directory(dir);
                    }
                    let Some(path) = dlg.save_file() else {
                        return Ok::<_, anyhow::Error>(None);
                    };
                    let pixmap = render_editor_png_pixmap(
                        &parser,
                        &svg_str,
                        cw,
                        ch,
                        bg_color,
                        bg_image_path.as_deref(),
                        bg_rect,
                    )
                    .ok_or_else(|| anyhow::anyhow!("Could not rasterize PNG"))?;
                    pixmap
                        .save_png(&path)
                        .map_err(|e| anyhow::anyhow!("Failed to save PNG: {}", e))?;
                    Ok(Some(path))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match out {
                    Ok(Some(p)) => {
                        this.status = format!("Exported PNG -> {}", p.display());
                    }
                    Ok(None) => {}
                    Err(e) => {
                        this.status = format!("PNG export error: {}", e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_object_in_tree(
        &mut self,
        id: usize,
        shift: bool,
        ctrl: bool,
        cx: &mut Context<Self>,
    ) {
        if shift {
            if let Some(anchor) = self.last_selected_object {
                let pos_a = self.visible_objects.iter().position(|&x| x == anchor);
                let pos_b = self.visible_objects.iter().position(|&x| x == id);
                if let (Some(a), Some(b)) = (pos_a, pos_b) {
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    if !ctrl {
                        self.selected_objects.clear();
                    }
                    for &obj_id in &self.visible_objects[lo..=hi] {
                        self.selected_objects.insert(obj_id);
                    }
                    cx.notify();
                    return;
                }
            }
        }
        if ctrl {
            if !self.selected_objects.insert(id) {
                self.selected_objects.remove(&id);
            }
        } else {
            self.selected_objects.clear();
            self.selected_objects.insert(id);
        }
        self.last_selected_object = Some(id);
        cx.notify();
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor_modal.is_some() {
            if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                self.editor_modal = None;
                self.focus_handle.focus(window, cx);
                cx.notify();
            }
            return;
        }
        if self.settings_open {
            if let Some(action) = self.capturing_shortcut {
                if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                    self.capturing_shortcut = None;
                    cx.notify();
                    return;
                }
                if let Some(combo) = shortcuts::format_keystroke(&ev.keystroke) {
                    self.shortcuts.set(action, combo);
                    self.shortcuts.save(self.store.as_ref(), action);
                    self.capturing_shortcut = None;
                    cx.notify();
                }
                return;
            }
        }

        if self.filter_input.focus_handle(cx).is_focused(window)
            || self.folder_name_input.focus_handle(cx).is_focused(window)
            || self.editor_rename_input.focus_handle(cx).is_focused(window)
            || self.editor_canvas_w_input.focus_handle(cx).is_focused(window)
            || self.editor_canvas_h_input.focus_handle(cx).is_focused(window)
            || self.editor_export_bg_input.focus_handle(cx).is_focused(window)
        {
            return;
        }

        if self.editor_open && !self.settings_open {
            let key = ev.keystroke.key.to_ascii_lowercase();
            let ctrl = ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform;
            let shift = ev.keystroke.modifiers.shift;
            if !ctrl && matches!(key.as_str(), "left" | "right" | "up" | "down") {
                if !self.editor.selected.is_empty() {
                    let step = if shift { 10.0 } else { 1.0 };
                    let (dx, dy) = match key.as_str() {
                        "left" => (-step, 0.0),
                        "right" => (step, 0.0),
                        "up" => (0.0, -step),
                        _ => (0.0, step),
                    };
                    self.editor.push_undo();
                    self.editor.move_selected(dx, dy);
                    self.sync_editor_tree(cx);
                    cx.notify();
                }
                return;
            }
            if !ctrl && key.eq_ignore_ascii_case("escape") {
                if !self.editor.selected.is_empty() {
                    self.editor.selected.clear();
                    self.editor.last_selected = None;
                    cx.notify();
                }
                return;
            }
            if !ctrl && key.eq_ignore_ascii_case("backspace") {
                let n = self.editor.delete_selected();
                if n > 0 {
                    self.sync_editor_tree(cx);
                    self.status = format!("Removed {} objects from Editor", n);
                    cx.notify();
                }
                return;
            }
            if ctrl && (key == "]" || key == "[") {
                if !self.editor.selected.is_empty() {
                    if key == "]" {
                        self.editor.bring_selected_forward();
                    } else {
                        self.editor.send_selected_backward();
                    }
                    self.sync_editor_tree(cx);
                    cx.notify();
                }
                return;
            }
            if ctrl && key == "y" {
                self.redo(cx);
                return;
            }
            if ctrl && key == "s" {
                self.flush_editor_save();
                self.status = String::from("Saved");
                cx.notify();
                return;
            }
        }

        match self.shortcuts.match_keystroke(&ev.keystroke) {
            Some(ShortcutAction::Copy) => {
                if self.editor_open && !self.settings_open {
                    let copied = self.editor.copy_selected_as_items();
                    if !copied.is_empty() {
                        let n = copied.len();
                        self.clipboard = copied;
                        self.status = format!("Copied {} layers", n);
                        cx.notify();
                    }
                } else if !self.editor_open && !self.settings_open {
                    self.copy_selected_objects(cx);
                }
            }
            Some(ShortcutAction::Cut) => {
                if self.editor_open && !self.settings_open {
                    let copied = self.editor.copy_selected_as_items();
                    if !copied.is_empty() {
                        let n = copied.len();
                        self.clipboard = copied;
                        let removed = self.editor.delete_selected();
                        self.sync_editor_tree(cx);
                        self.status = format!("Cut {} layers", removed.max(n));
                        cx.notify();
                    }
                }
            }
            Some(ShortcutAction::Paste) => {
                if !self.settings_open {
                    self.paste_to_editor(cx);
                }
            }
            Some(ShortcutAction::Duplicate) => {
                if self.editor_open && !self.settings_open {
                    let ids = self.editor.duplicate_selected(12.0);
                    if !ids.is_empty() {
                        self.sync_editor_tree(cx);
                        self.status = format!("Duplicated {} layers", ids.len());
                        cx.notify();
                    }
                }
            }
            Some(ShortcutAction::SelectAll) => {
                if self.settings_open {
                    return;
                }
                if self.editor_open {
                    let ids = self.editor.collect_all_ids();
                    self.editor.selected = ids.iter().copied().collect();
                    self.editor.last_selected = ids.last().copied();
                    self.status = format!("Selected all {} objects in Editor", self.editor.selected.len());
                    cx.notify();
                } else if let Some(d) = &self.doc {
                    self.selected_objects = (0..d.objects.len())
                        .filter(|&id| !self.is_excluded(id))
                        .collect();
                    self.status = format!("Selected all {} objects", self.selected_objects.len());
                    cx.notify();
                }
            }
            Some(ShortcutAction::Undo) => {
                if !self.settings_open {
                    self.undo(cx);
                }
            }
            Some(ShortcutAction::Redo) => {
                if !self.settings_open {
                    self.redo(cx);
                }
            }
            Some(ShortcutAction::Delete) => {
                if self.settings_open {
                    return;
                }
                if self.editor_open {
                    let n = self.editor.delete_selected();
                    if n > 0 {
                        self.sync_editor_tree(cx);
                        self.status = format!("Removed {} objects from Editor", n);
                        cx.notify();
                    }
                } else if !self.selected_objects.is_empty() {
                    self.soft_delete_selected(cx);
                }
            }
            Some(ShortcutAction::ZoomIn) => {
                if self.editor_open && !self.settings_open {
                    self.editor_zoom = (self.editor_zoom * 1.2).clamp(0.1, 40.0);
                    cx.notify();
                }
            }
            Some(ShortcutAction::ZoomOut) => {
                if self.editor_open && !self.settings_open {
                    self.editor_zoom = (self.editor_zoom / 1.2).clamp(0.1, 40.0);
                    cx.notify();
                }
            }
            Some(ShortcutAction::ZoomReset) => {
                if self.editor_open && !self.settings_open {
                    self.editor_zoom = 1.0;
                    self.editor_pan_x = 0.0;
                    self.editor_pan_y = 0.0;
                    cx.notify();
                }
            }
            Some(ShortcutAction::Export) => {
                if self.editor_open && !self.settings_open {
                    self.open_editor_export(window, cx);
                }
            }
            None => {}
        }
    }

    fn rebuild_tree_rows(&mut self) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let visible = rebuild_visible(&doc, &self.collapsed);
        let n = visible.len();
        self.visible_objects = Rc::new(visible);
        self.object_sizes = Rc::new(vec![size(px(100.), px(26.)); n]);
    }

    fn reveal_in_tree(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        if id >= doc.objects.len() {
            return;
        }
        let mut changed = false;
        let mut cur = doc.objects[id].parent;
        while let Some(pid) = cur {
            if self.collapsed.remove(&pid) {
                changed = true;
            }
            cur = doc.objects.get(pid).and_then(|o| o.parent);
        }
        if changed {
            self.rebuild_tree_rows();
        }
        if let Some(pos) = self.visible_objects.iter().position(|&x| x == id) {
            self.object_scroll.scroll_to_item(pos, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn toggle_collapse(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.collapsed.contains(&id) {
            self.collapsed.remove(&id);
        } else {
            self.collapsed.insert(id);
        }
        self.rebuild_tree_rows();
        cx.notify();
    }

    fn expand_all_nodes(&mut self, cx: &mut Context<Self>) {
        self.collapsed.clear();
        self.rebuild_tree_rows();
        cx.notify();
    }

    fn collapse_all_nodes(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        self.collapsed = doc
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| !o.children.is_empty())
            .map(|(i, _)| i)
            .collect();
        self.rebuild_tree_rows();
        cx.notify();
    }

    fn canvas_size(&self) -> Option<(f32, f32)> {
        let b = self.canvas_bounds?;
        let bw = f32::from(b.size.width);
        let bh = f32::from(b.size.height);
        if bw < 4.0 || bh < 4.0 {
            None
        } else {
            Some((bw, bh))
        }
    }

    fn local_from_window(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let b = self.canvas_bounds?;
        Some((x - f32::from(b.origin.x), y - f32::from(b.origin.y)))
    }

    fn view_scale(&self, bw: f32, bh: f32) -> Option<(f32, f32, f32)> {
        let doc = self.doc.as_ref()?;
        let fit = (bw / doc.width.max(1.0)).min(bh / doc.height.max(1.0)) * 0.92;
        Some((fit * self.zoom, doc.width / 2.0, doc.height / 2.0))
    }

    fn local_to_user(&self, local: (f32, f32), bw: f32, bh: f32) -> Option<(f32, f32)> {
        let (scale, dcx, dcy) = self.view_scale(bw, bh)?;
        Some((
            dcx + (local.0 - bw / 2.0 - self.pan_x) / scale,
            dcy + (local.1 - bh / 2.0 - self.pan_y) / scale,
        ))
    }

    fn point_covered(
        &self,
        doc: &SvgDoc,
        id: usize,
        ux: f32,
        uy: f32,
        scale: f32,
    ) -> bool {
        let Some(svg) = doc.selection_svg(&[id]) else {
            return false;
        };
        let Ok(tree) = (self.parser)(&svg) else {
            return false;
        };
        let s = scale.max(2.0);
        let Some(mut pixmap) = tiny_skia::Pixmap::new(3, 3) else {
            return false;
        };
        let transform = tiny_skia::Transform::from_row(
            s,
            0.0,
            0.0,
            s,
            1.5 - ux * s,
            1.5 - uy * s,
        );
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        pixmap.data()[(3 + 1) * 4 + 3] > 8
    }

    fn hit_test(&self, local: (f32, f32), bw: f32, bh: f32) -> Option<usize> {
        let (ux, uy) = self.local_to_user(local, bw, bh)?;
        let doc = self.doc.as_ref()?;
        let scale = self.view_scale(bw, bh)?.0;
        for id in (0..doc.objects.len()).rev() {
            if !is_drawable_tag(&doc.objects[id].tag) || self.is_excluded(id) {
                continue;
            }
            let Some(b) = doc.cached_bbox(id) else {
                continue;
            };
            if ux >= b[0]
                && ux <= b[0] + b[2]
                && uy >= b[1]
                && uy <= b[1] + b[3]
                && self.point_covered(doc, id, ux, uy, scale)
            {
                return Some(id);
            }
        }
        None
    }

    fn object_intersects_user_rect(
        &self,
        doc: &SvgDoc,
        id: usize,
        rx0: f32,
        ry0: f32,
        rx1: f32,
        ry1: f32,
        view_scale: f32,
    ) -> bool {
        let Some(svg) = doc.selection_svg(&[id]) else {
            return false;
        };
        let Ok(tree) = (self.parser)(&svg) else {
            return false;
        };
        let w = (rx1 - rx0).max(0.001);
        let h = (ry1 - ry0).max(0.001);
        let s = view_scale.max(4.0);
        let pw = (w * s).ceil() as u32;
        let ph = (h * s).ceil() as u32;
        if pw == 0 || ph == 0 || pw > 256 || ph > 256 {
            return true;
        }
        let Some(mut pixmap) = tiny_skia::Pixmap::new(pw, ph) else {
            return true;
        };
        let transform = tiny_skia::Transform::from_row(s, 0.0, 0.0, s, -rx0 * s, -ry0 * s);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        pixmap.data().chunks_exact(4).any(|px| px[3] > 8)
    }

    fn objects_in_local_rect(
        &self,
        a: (f32, f32),
        b: (f32, f32),
        bw: f32,
        bh: f32,
    ) -> Vec<usize> {
        let Some((ux1, uy1)) = self.local_to_user(a, bw, bh) else {
            return Vec::new();
        };
        let Some((ux2, uy2)) = self.local_to_user(b, bw, bh) else {
            return Vec::new();
        };
        let rx0 = ux1.min(ux2);
        let rx1 = ux1.max(ux2);
        let ry0 = uy1.min(uy2);
        let ry1 = uy1.max(uy2);
        let Some(doc) = self.doc.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for id in 0..doc.objects.len() {
            if !is_drawable_tag(&doc.objects[id].tag) || self.is_excluded(id) {
                continue;
            }
            if let Some(bb) = doc.cached_bbox(id) {
                let x0 = bb[0];
                let y0 = bb[1];
                let x1 = bb[0] + bb[2];
                let y1 = bb[1] + bb[3];
                if x1 >= rx0 && x0 <= rx1 && y1 >= ry0 && y0 <= ry1 {
                    out.push(id);
                }
            }
        }
        if out.len() <= 64 {
            let view_scale = self.view_scale(bw, bh).map(|v| v.0).unwrap_or(1.0);
            out.retain(|&id| {
                self.object_intersects_user_rect(doc, id, rx0, ry0, rx1, ry1, view_scale)
            });
        }
        out
    }

    fn export_ids(&self) -> Vec<usize> {
        let Some(doc) = self.doc.as_ref() else {
            return Vec::new();
        };
        let mut ids: Vec<usize> = self.selected_objects.iter().copied().collect();
        ids.sort_unstable();
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let mut cur = doc.objects.get(id).and_then(|o| o.parent);
            let mut covered = false;
            while let Some(pid) = cur {
                if self.selected_objects.contains(&pid) {
                    covered = true;
                    break;
                }
                cur = doc.objects.get(pid).and_then(|o| o.parent);
            }
            if !covered {
                out.push(id);
            }
        }
        out.retain(|&id| !self.is_excluded(id));
        out
    }

    fn request_preview(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (Some(doc), Some(tree)) = (self.doc.as_ref(), self.tree.as_ref()) else {
            return;
        };
        if self.doc_loading.is_some() {
            return;
        }
        let Some(bounds) = self.canvas_bounds else {
            return;
        };
        let bw = f32::from(bounds.size.width);
        let bh = f32::from(bounds.size.height);
        if bw < 4.0 || bh < 4.0 {
            return;
        }
        let fit = (bw / doc.width.max(1.0)).min(bh / doc.height.max(1.0)) * 0.92;
        let scale = (fit * self.zoom).max(0.001);
        let sf = window.scale_factor();
        let s_dev = (scale * sf).max(0.001);
        let pw = ((bw * sf).ceil() as u32).max(1);
        let ph = ((bh * sf).ceil() as u32).max(1);
        let tx = (bw / 2.0 + self.pan_x - (doc.width / 2.0) * scale) * sf;
        let ty = (bh / 2.0 + self.pan_y - (doc.height / 2.0) * scale) * sf;
        let key = PreviewKey {
            path: self.selected_file.clone().unwrap_or_default(),
            bw: (bw * 10.0).round() as i32,
            bh: (bh * 10.0).round() as i32,
            zoom: (self.zoom * 1000.0).round() as i32,
            pan_x: (self.pan_x * 10.0).round() as i32,
            pan_y: (self.pan_y * 10.0).round() as i32,
            sf: (sf * 1000.0).round() as i32,
            tree_gen: self.tree_gen,
        };
        if self.preview_key.as_ref() == Some(&key) {
            return;
        }
        if self.preview_in_flight.is_some() {
            return;
        }

        let tree = tree.clone();
        let gen = self.load_gen;
        let use_gpu = self.doc_gpu_ok;
        self.preview_in_flight = Some(key.clone());
        cx.spawn(async move |this, cx| {
            let key2 = key.clone();
            let result = cx
                .background_spawn(async move {
                    if use_gpu {
                        if let Some(r) = gpu::render_svg_view(&tree, pw, ph, s_dev, tx, ty) {
                            return Some(r);
                        }
                    }
                    let pixmap = render::render_view(&tree, pw, ph, s_dev, tx, ty)?;
                    let pw2 = pixmap.width();
                    let ph2 = pixmap.height();
                    let img = render::pixmap_to_render_image(pixmap)?;
                    Some((img, [pw2, ph2]))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.load_gen != gen {
                    return;
                }
                if key2.tree_gen != this.tree_gen {
                    this.preview_in_flight = None;
                    cx.notify();
                    return;
                }
                this.preview_in_flight = None;
                match result {
                    Some((img, px)) => {
                        this.preview_image = Some(img);
                        this.preview_px = px;
                        this.preview_key = Some(key2);
                    }
                    None => {
                        this.preview_key = Some(key2);
                        this.status = String::from("Could not build preview");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request_highlight(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.doc_loading.is_some() {
            self.highlight_want = None;
            return;
        }
        let Some(doc) = self.doc.clone() else {
            self.highlight_want = None;
            if self.highlight_image.is_some() || self.highlight_key.is_some() {
                self.highlight_image = None;
                self.highlight_key = None;
            }
            return;
        };
        let Some(bounds) = self.canvas_bounds else {
            self.highlight_want = None;
            return;
        };
        let bw = f32::from(bounds.size.width);
        let bh = f32::from(bounds.size.height);
        if bw < 4.0 || bh < 4.0 {
            self.highlight_want = None;
            return;
        }

        let mut selected: Vec<usize> = self.selected_objects.iter().copied().collect();
        selected.sort_unstable();
        selected.retain(|&id| id < doc.objects.len() && !self.is_excluded(id));
        let hovered = self
            .hovered_object
            .filter(|h| !self.selected_objects.contains(h) && !self.is_excluded(*h));
        if selected.is_empty() && hovered.is_none() {
            self.highlight_want = None;
            if self.highlight_image.is_some() || self.highlight_key.is_some() {
                self.highlight_image = None;
                self.highlight_key = None;
            }
            return;
        }

        let sf = window.scale_factor();
        let key = HighlightKey {
            path: self.selected_file.clone().unwrap_or_default(),
            bw: (bw * 10.0).round() as i32,
            bh: (bh * 10.0).round() as i32,
            zoom: (self.zoom * 1000.0).round() as i32,
            pan_x: (self.pan_x * 10.0).round() as i32,
            pan_y: (self.pan_y * 10.0).round() as i32,
            sf: (sf * 1000.0).round() as i32,
            selected: selected.clone(),
            hovered,
        };
        self.highlight_want = Some(key.clone());
        if self.highlight_key.as_ref() == Some(&key) {
            return;
        }
        if self.highlight_in_flight.is_some() {
            return;
        }

        let fit = (bw / doc.width.max(1.0)).min(bh / doc.height.max(1.0)) * 0.92;
        let scale = (fit * self.zoom).max(0.001);
        let s_dev = (scale * sf).max(0.001);
        let pw = ((bw * sf).ceil() as u32).max(1);
        let ph = ((bh * sf).ceil() as u32).max(1);
        let tx = (bw / 2.0 + self.pan_x - (doc.width / 2.0) * scale) * sf;
        let ty = (bh / 2.0 + self.pan_y - (doc.height / 2.0) * scale) * sf;

        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut full_region = false;
        for id in selected.iter().copied().chain(hovered.into_iter()) {
            match doc.cached_bbox(id) {
                Some(b) => {
                    let left = bw / 2.0 + self.pan_x + (b[0] - doc.width / 2.0) * scale;
                    let top = bh / 2.0 + self.pan_y + (b[1] - doc.height / 2.0) * scale;
                    let right = left + b[2] * scale;
                    let bottom = top + b[3] * scale;
                    min_x = min_x.min(left);
                    min_y = min_y.min(top);
                    max_x = max_x.max(right);
                    max_y = max_y.max(bottom);
                }
                None => {
                    full_region = true;
                }
            }
        }
        let region = if full_region || !min_x.is_finite() {
            [0, 0, pw, ph]
        } else {
            let pad = 6.0_f32;
            let x0 = (((min_x - pad).clamp(0.0, bw)) * sf).floor().max(0.0) as u32;
            let y0 = (((min_y - pad).clamp(0.0, bh)) * sf).floor().max(0.0) as u32;
            let x1 = (((max_x + pad).clamp(0.0, bw)) * sf)
                .ceil()
                .min(pw as f32) as u32;
            let y1 = (((max_y + pad).clamp(0.0, bh)) * sf)
                .ceil()
                .min(ph as f32) as u32;
            if x1 <= x0 || y1 <= y0 {
                self.highlight_want = None;
                return;
            }
            [x0, y0, x1 - x0, y1 - y0]
        };

        let doc2 = doc;
        let parser = self.parser.clone();
        let gen = self.load_gen;
        self.highlight_in_flight = Some(key.clone());
        cx.spawn(async move |this, cx| {
            let key2 = key.clone();
            let result = cx
                .background_spawn(async move {
                    build_highlight(
                        &doc2,
                        &parser,
                        &selected,
                        hovered,
                        region,
                        s_dev,
                        tx,
                        ty,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.load_gen != gen {
                    return;
                }
                this.highlight_in_flight = None;
                this.highlight_key = Some(key2);
                match result {
                    Some((img, rect)) => {
                        this.highlight_image = Some(img);
                        this.highlight_rect = rect;
                    }
                    None => {
                        this.highlight_image = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn thumb_for(&mut self, path: &Path, cx: &mut Context<Self>) -> ThumbState {
        if let Some(state) = self.thumbs.get(path) {
            return state.clone();
        }
        self.thumbs.insert(path.to_path_buf(), ThumbState::Loading);
        let p = path.to_path_buf();
        let parser = self.parser.clone();
        cx.spawn(async move |this, cx| {
            let p2 = p.clone();
            let parser2 = parser.clone();
            let result = cx
                .background_spawn(async move {
                    let src = std::fs::read_to_string(&p2).ok()?;
                    let tree = parser2(&src).ok()?;
                    let use_gpu = src.len() > 32 * 1024 && gpu::tree_supported(&tree);
                    if use_gpu {
                        if let Some((img, _)) = gpu::render_svg(&tree, 1.0, 64.0) {
                            return Some(img);
                        }
                    }
                    let pixmap = render::render_pixmap(&tree, 1.0, 64.0)?;
                    render::pixmap_to_render_image(pixmap)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let state = match result {
                    Some(img) => ThumbState::Ready(img),
                    None => ThumbState::Failed,
                };
                this.thumbs.insert(p.clone(), state);
                cx.notify();
            });
        })
        .detach();
        ThumbState::Loading
    }

    fn export_combined(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let ids = self.export_ids();
        if ids.is_empty() {
            return;
        }
        let stem = doc
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("out");
        let default_name = format!("{}_combined.svg", stem);
        let folder = self.folder.clone();
        let parser = self.parser.clone();
        self.status = String::from("Choosing save location...");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_spawn(async move {
                    let mut dialog = rfd::FileDialog::new()
                        .add_filter("SVG", &["svg"])
                        .set_file_name(&default_name);
                    if let Some(folder) = folder {
                        dialog = dialog.set_directory(folder);
                    }
                    dialog.save_file()
                })
                .await;
            let Some(out) = picked else {
                let _ = this.update(cx, |this, cx| {
                    this.status = String::from("Export cancelled");
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status = String::from("Exporting merged SVG...");
                cx.notify();
            });
            let result = cx
                .background_spawn(async move {
                    let svg = doc
                        .combined_svg(&ids, parser.as_ref())
                        .ok_or_else(|| anyhow::anyhow!("Could not create SVG"))?;
                    std::fs::write(&out, svg)?;
                    Ok::<_, anyhow::Error>(out)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(out) => format!("Exported {}", out.display()),
                    Err(e) => format!("Error: {}", e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn export_split(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let ids = self.export_ids();
        if ids.is_empty() {
            return;
        }
        let folder = self.folder.clone();
        let stem = doc
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("obj")
            .to_string();
        let parser = self.parser.clone();
        self.status = String::from("Choosing output folder...");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_spawn(async move {
                    let mut dialog = rfd::FileDialog::new();
                    if let Some(folder) = folder {
                        dialog = dialog.set_directory(folder);
                    }
                    dialog.pick_folder()
                })
                .await;
            let Some(out_dir) = picked else {
                let _ = this.update(cx, |this, cx| {
                    this.status = String::from("Export cancelled");
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status = format!("Exporting {} files...", ids.len());
                cx.notify();
            });
            let result = cx
                .background_spawn(async move {
                    let mut written = 0usize;
                    let mut last_err: Option<String> = None;
                    for &id in &ids {
                        if let Some(svg) = doc.single_object_svg(id, parser.as_ref()) {
                            let label = doc.objects[id].label.replace(
                                |c: char| !c.is_alphanumeric() && c != '-' && c != '_',
                                "_",
                            );
                            let fname = format!("{}_{}_{}.svg", stem, id, label);
                            match std::fs::write(out_dir.join(fname), svg) {
                                Ok(_) => written += 1,
                                Err(e) => last_err = Some(e.to_string()),
                            }
                        }
                    }
                    (written, last_err)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    (written, Some(e)) => format!("Exported {} files (error: {})", written, e),
                    (written, None) => format!("Exported {} files", written),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn export_single_object(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let Some(obj) = doc.objects.get(id) else {
            return;
        };
        let stem = doc
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("obj");
        let label = obj.label.replace(
            |c: char| !c.is_alphanumeric() && c != '-' && c != '_',
            "_",
        );
        let default_name = format!("{}_{}_{}.svg", stem, id, label);
        let folder = self.folder.clone();
        let parser = self.parser.clone();
        self.status = String::from("Choosing save location...");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_spawn(async move {
                    let mut dialog = rfd::FileDialog::new()
                        .add_filter("SVG", &["svg"])
                        .set_file_name(&default_name);
                    if let Some(folder) = folder {
                        dialog = dialog.set_directory(folder);
                    }
                    dialog.save_file()
                })
                .await;
            let Some(out) = picked else {
                let _ = this.update(cx, |this, cx| {
                    this.status = String::from("Export cancelled");
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status = String::from("Exporting object...");
                cx.notify();
            });
            let result = cx
                .background_spawn(async move {
                    let svg = doc
                        .single_object_svg(id, parser.as_ref())
                        .ok_or_else(|| anyhow::anyhow!("Could not create SVG"))?;
                    std::fs::write(&out, svg)?;
                    Ok::<_, anyhow::Error>(out)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(out) => format!("Exported {}", out.display()),
                    Err(e) => format!("Error: {}", e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn merge_checked_files(&mut self, cx: &mut Context<Self>) {
        let mut paths: Vec<PathBuf> = self.merge_checked.iter().cloned().collect();
        paths.sort();
        if paths.is_empty() {
            return;
        }
        let folder = self.folder.clone();
        self.status = String::from("Choosing save location...");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_spawn(async move {
                    let mut dialog = rfd::FileDialog::new()
                        .add_filter("SVG", &["svg"])
                        .set_file_name("merged.svg");
                    if let Some(folder) = folder {
                        dialog = dialog.set_directory(folder);
                    }
                    dialog.save_file()
                })
                .await;
            let Some(out) = picked else {
                let _ = this.update(cx, |this, cx| {
                    this.status = String::from("Merge cancelled");
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status = format!("Merging {} files...", paths.len());
                cx.notify();
            });
            let result = cx
                .background_spawn(async move {
                    let mut docs = Vec::new();
                    for p in &paths {
                        if let Ok(src) = std::fs::read_to_string(p) {
                            if let Ok(d) = SvgDoc::from_source(p.clone(), src) {
                                docs.push(d);
                            }
                        }
                    }
                    if docs.is_empty() {
                        anyhow::bail!("Could not read any file to merge");
                    }
                    let n = docs.len();
                    crate::export::merge_docs(&docs, &out)?;
                    Ok::<_, anyhow::Error>((n, out))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok((n, out)) => format!("Merged {} files -> {}", n, out.display()),
                    Err(e) => format!("Error: {}", e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn render_top_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let folder_text = self
            .folder
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| String::from("No folder selected"));
        let merge_n = self.merge_checked.len();
        let dark = cx.theme().is_dark();

        h_flex()
            .h(px(44.))
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("open-folder")
                    .primary()
                    .icon(IconName::FolderOpen)
                    .label("Open folder")
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                        this.left_menu = None;
                        cx.spawn(async move |this, cx| {
                            let picked = cx
                                .background_spawn(async move {
                                    rfd::FileDialog::new().pick_folder()
                                })
                                .await;
                            if let Some(dir) = picked {
                                let _ = this.update(cx, |this, cx| {
                                    this.open_folder(dir, cx);
                                });
                            }
                        })
                        .detach();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(folder_text),
            )
            .child(
                div().w(px(220.)).child(
                    Input::new(&self.filter_input)
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small()),
                ),
            )
            .child(
                Button::new("reset-view")
                    .outline()
                    .icon(IconName::Maximize2)
                    .label("Fit")
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                        if this.editor_open {
                            this.editor_zoom = 1.0;
                            this.editor_pan_x = 0.0;
                            this.editor_pan_y = 0.0;
                        } else {
                            this.zoom = 1.0;
                            this.pan_x = 0.0;
                            this.pan_y = 0.0;
                        }
                        cx.notify();
                    })),
            )
            .when(self.editor_open, |bar| {
                bar.child(
                    Button::new("editor-bg-settings")
                        .outline()
                        .icon(IconName::Palette)
                        .label("Background")
                        .tooltip("Editor & export background settings")
                        .accessibility_label("Background settings")
                        .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                            this.editor_layer_drag = None;
                            this.editor_layer_drag_undo_pushed = false;
                            this.editor_modal = Some(EditorModal::Background);
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("undo-btn")
                    .ghost()
                    .label("Undo")
                    .tooltip(format!("Undo ({})", self.shortcuts.get(ShortcutAction::Undo)))
                    .disabled(if self.editor_open {
                        self.editor.undo_stack.is_empty()
                    } else {
                        self.file_undo_stack.is_empty()
                    })
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                        this.undo(cx);
                    })),
            )
            .child(
                Button::new("redo-btn")
                    .ghost()
                    .label("Redo")
                    .tooltip(format!("Redo ({})", self.shortcuts.get(ShortcutAction::Redo)))
                    .disabled(if self.editor_open {
                        self.editor.redo_stack.is_empty()
                    } else {
                        self.file_redo_stack.is_empty()
                    })
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                        this.redo(cx);
                    })),
            )
            .child({
                let ed_count = self.editor.items.len();
                let label = if ed_count > 0 {
                    format!("Editor ({})", ed_count)
                } else {
                    String::from("Editor")
                };
                Button::new("toggle-editor")
                    .map(|b| if self.editor_open { b.primary() } else { b.outline() })
                    .icon(IconName::Layers)
                    .label(label)
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                        this.editor_open = !this.editor_open;
                        this.save_editor_open_flag();
                        this.settings_open = false;
                        this.context_menu = None;
                        this.left_menu = None;
                        if this.editor_open {
                            this.sync_editor_tree(cx);
                        }
                        cx.notify();
                    }))
            })
            .child(
                Button::new("merge-files")
                    .outline()
                    .icon(IconName::Layers)
                    .label(format!("Merge {} files", merge_n))
                    .disabled(merge_n == 0)
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                        this.merge_checked_files(cx);
                    })),
            )
            .child(
                Button::new("open-settings")
                    .ghost()
                    .icon(IconName::Settings)
                    .label("Settings")
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                        this.context_menu = None;
                        this.left_menu = None;
                        this.settings_open = true;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("toggle-theme")
                    .ghost()
                    .icon(if dark { IconName::Sun } else { IconName::Moon })
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                        let next = if cx.theme().is_dark() {
                            ThemeMode::Light
                        } else {
                            ThemeMode::Dark
                        };
                        Theme::change(next, None, cx);
                        if let Some(store) = &this.store {
                            store.set(
                                "theme_mode",
                                if matches!(next, ThemeMode::Dark) {
                                    "dark"
                                } else {
                                    "light"
                                },
                            );
                        }
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_file_row(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(path) = self.filtered_files.get(i).cloned() else {
            return div().into_any_element();
        };
        let is_sel = self.selected_file.as_deref() == Some(path.as_path());
        let checked = self.merge_checked.contains(&path);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let thumb = self.thumb_for(&path, cx);
        let thumb_el: AnyElement = match thumb {
            ThumbState::Ready(image) => img(image)
                .w(px(24.))
                .h(px(24.))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            ThumbState::Loading => div()
                .w(px(24.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .child(Spinner::new().small())
                .into_any_element(),
            ThumbState::Failed => div()
                .w(px(24.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(IconName::Image)
                        .small()
                        .text_color(cx.theme().muted_foreground),
                )
                .into_any_element(),
        };
        let p_click = path.clone();
        let p_check = path.clone();
        let p_right = path.clone();
        let p_right2 = path.clone();

        h_flex()
            .id(("file-row", i))
            .w_full()
            .h(px(32.))
            .gap_2()
            .px_2()
            .rounded(cx.theme().radius)
            .when(is_sel, |r| r.bg(cx.theme().accent))
            .hover(|s| s.bg(cx.theme().secondary))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                    this.context_menu = None;
                    this.left_menu = Some(LeftMenuState {
                        pos: (f32::from(ev.position.x), f32::from(ev.position.y)),
                        path: p_right.clone(),
                        is_dir: false,
                    });
                    cx.notify();
                }),
            )
            .child(
                Checkbox::new(("file-merge", i))
                    .checked(checked)
                    .accessibility_label("Select file")
                    .on_change(cx.listener(move |this, checked, _w, cx| {
                        if *checked {
                            this.merge_checked.insert(p_check.clone());
                        } else {
                            this.merge_checked.remove(&p_check);
                        }
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .id(("file-open", i))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                        this.editor_open = false;
                        this.save_editor_open_flag();
                        this.open_file(p_click.clone(), cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                            this.context_menu = None;
                            this.left_menu = Some(LeftMenuState {
                                pos: (f32::from(ev.position.x), f32::from(ev.position.y)),
                                path: p_right2.clone(),
                                is_dir: false,
                            });
                            cx.notify();
                        }),
                    )
                    .child(thumb_el)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(name),
                    ),
            )
            .into_any_element()
    }

    fn render_left_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.filtered_files.len();
        let scanning = self.scanning;
        let muted = cx.theme().muted_foreground;
        let has_folder = self.folder.is_some();
        let parent_dir = self
            .folder
            .as_ref()
            .and_then(|f| f.parent().map(|p| p.to_path_buf()))
            .filter(|p| !p.as_os_str().is_empty());
        let subfolders = self.subfolders.clone();
        let selected_files_count = self
            .merge_checked
            .iter()
            .filter(|p| self.files.contains(p))
            .count();
        let selected_dirs_count = self
            .checked_folders
            .iter()
            .filter(|p| self.subfolders.contains(p))
            .count();
        let selected_total = selected_files_count + selected_dirs_count;
        let has_items = !self.filtered_files.is_empty() || !self.subfolders.is_empty();
        let all_selected = has_items
            && self
                .filtered_files
                .iter()
                .all(|p| self.merge_checked.contains(p))
            && self
                .subfolders
                .iter()
                .all(|d| self.checked_folders.contains(d));

        let list = v_virtual_list(
            cx.entity().clone(),
            "files-list",
            self.file_sizes.clone(),
            |this, range, _window, cx| {
                range
                    .map(|i| this.render_file_row(i, cx))
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.file_scroll);

        let mut col = v_flex()
            .size_full()
            .min_h_0()
            .p_3()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(div().text_base().child("SVG Library"))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .when(scanning, |h| h.child(Spinner::new().small()))
                            .child(
                                Button::new("lib-select-all")
                                    .small()
                                    .ghost()
                                    .icon(IconName::ListChecks)
                                    .tooltip(if all_selected {
                                        "Deselect all"
                                    } else {
                                        "Select all"
                                    })
                                    .accessibility_label("Select all")
                                    .disabled(!has_items)
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                        let all_sel = {
                                            let has = !this.filtered_files.is_empty()
                                                || !this.subfolders.is_empty();
                                            has && this
                                                .filtered_files
                                                .iter()
                                                .all(|p| this.merge_checked.contains(p))
                                                && this
                                                    .subfolders
                                                    .iter()
                                                    .all(|d| this.checked_folders.contains(d))
                                        };
                                        if all_sel {
                                            for p in this.filtered_files.iter() {
                                                this.merge_checked.remove(p);
                                            }
                                            for d in this.subfolders.iter() {
                                                this.checked_folders.remove(d);
                                            }
                                        } else {
                                            let files: Vec<PathBuf> =
                                                this.filtered_files.iter().cloned().collect();
                                            let dirs: Vec<PathBuf> = this.subfolders.clone();
                                            this.merge_checked.extend(files);
                                            this.checked_folders.extend(dirs);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("lib-delete-selected")
                                    .small()
                                    .ghost()
                                    .icon(IconName::Trash)
                                    .tooltip(format!("Delete {} selected items", selected_total))
                                    .accessibility_label("Delete selected items")
                                    .disabled(selected_total == 0)
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                        this.confirm_delete_selected(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.folder_name_input)),
                    )
                    .child(
                        Button::new("create-folder")
                            .small()
                            .outline()
                            .icon(IconName::FolderPlus)
                            .label("Create")
                            .disabled(!has_folder || scanning)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.create_subfolder(cx);
                            })),
                    ),
            );

        if parent_dir.is_some() || !subfolders.is_empty() {
            let mut folders_ui = v_flex().gap_1();
            if let Some(parent) = parent_dir {
                folders_ui = folders_ui.child(
                    h_flex()
                        .id("folder-parent")
                        .w_full()
                        .h(px(26.))
                        .gap_2()
                        .px_2()
                        .rounded(cx.theme().radius)
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().secondary))
                        .child(div().w(px(16.)))
                        .child(Icon::new(IconName::ArrowUp).small().text_color(muted))
                        .child(div().text_sm().child(".."))
                        .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                            this.open_folder(parent.clone(), cx);
                        })),
                );
            }
            for (fi, dir) in subfolders.into_iter().enumerate() {
                let name = dir
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let checked = self.checked_folders.contains(&dir);
                let check_path = dir.clone();
                let right_path = dir.clone();
                let right_path2 = dir.clone();
                let open_path = dir;
                folders_ui = folders_ui.child(
                    h_flex()
                        .id(("subfolder", fi))
                        .w_full()
                        .h(px(26.))
                        .gap_2()
                        .px_2()
                        .rounded(cx.theme().radius)
                        .hover(|s| s.bg(cx.theme().secondary))
                        .child(
                            Checkbox::new(("folder-check", fi))
                                .checked(checked)
                                .accessibility_label(format!("Select folder {}", name))
                                .on_change(cx.listener(move |this, checked, _w, cx| {
                                    if *checked {
                                        this.checked_folders.insert(check_path.clone());
                                    } else {
                                        this.checked_folders.remove(&check_path);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            h_flex()
                                .id(("subfolder-open", fi))
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .gap_2()
                                .items_center()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                        this.context_menu = None;
                                        this.left_menu = Some(LeftMenuState {
                                            pos: (
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                            ),
                                            path: right_path2.clone(),
                                            is_dir: true,
                                        });
                                        cx.notify();
                                    }),
                                )
                                .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                                    this.open_folder(open_path.clone(), cx);
                                }))
                                .child(Icon::new(IconName::Folder).small().text_color(muted))
                                .child(div().flex_1().min_w_0().truncate().text_sm().child(name)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                this.context_menu = None;
                                this.left_menu = Some(LeftMenuState {
                                    pos: (f32::from(ev.position.x), f32::from(ev.position.y)),
                                    path: right_path.clone(),
                                    is_dir: true,
                                });
                                cx.notify();
                            }),
                        ),
                );
            }
            col = col.child(
                div()
                    .id("folder-list")
                    .max_h(px(170.))
                    .overflow_y_scrollbar()
                    .child(folders_ui),
            );
        }

        col.child(
            div()
                .text_xs()
                .text_color(muted)
                .child(if selected_total > 0 {
                    format!("{} files • {} selected", count, selected_total)
                } else {
                    format!("{} file", count)
                }),
        )
        .child(div().flex_1().min_h_0().child(list))
        .into_any_element()
    }

    fn render_center(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let canvas_bg = cx.theme().secondary;
        let muted = cx.theme().muted_foreground;
        let primary = cx.theme().primary;

        let entity = cx.entity().clone();
        let mut area = div()
            .id("preview-area")
            .relative()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(canvas_bg)
            .on_prepaint(move |bounds, window, cx| {
                let changed = entity.update(cx, |this, _| {
                    let old = this.canvas_bounds;
                    this.canvas_bounds = Some(bounds);
                    match old {
                        Some(b) => b.size != bounds.size,
                        None => true,
                    }
                });
                if changed {
                    let weak = entity.downgrade();
                    window.on_next_frame(move |_, cx| {
                        if let Some(e) = weak.upgrade() {
                            e.update(cx, |_, cx| cx.notify());
                        }
                    });
                }
            })
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _w, cx| {
                let dy: f32 = match ev.delta {
                    ScrollDelta::Pixels(p) => f32::from(p.y),
                    ScrollDelta::Lines(p) => p.y * 24.0,
                };
                if dy.abs() <= 0.01 {
                    return;
                }
                let Some((bw, bh)) = this.canvas_size() else {
                    return;
                };
                let Some(local) =
                    this.local_from_window(f32::from(ev.position.x), f32::from(ev.position.y))
                else {
                    return;
                };
                let Some((old_scale, dcx, dcy)) = this.view_scale(bw, bh) else {
                    return;
                };
                let factor = (1.0 + dy * 0.0018).clamp(0.5, 1.6);
                let new_zoom = (this.zoom * factor).clamp(0.1, 40.0);
                if (new_zoom - this.zoom).abs() < f32::EPSILON {
                    return;
                }
                let new_scale = old_scale * (new_zoom / this.zoom);
                let ux = dcx + (local.0 - bw / 2.0 - this.pan_x) / old_scale;
                let uy = dcy + (local.1 - bh / 2.0 - this.pan_y) / old_scale;
                this.pan_x = local.0 - bw / 2.0 - (ux - dcx) * new_scale;
                this.pan_y = local.1 - bh / 2.0 - (uy - dcy) * new_scale;
                this.zoom = new_zoom;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                    let Some((bw, bh)) = this.canvas_size() else {
                        return;
                    };
                    let Some(local) =
                        this.local_from_window(f32::from(ev.position.x), f32::from(ev.position.y))
                    else {
                        return;
                    };
                    this.context_menu = None;
                    this.left_menu = None;
                    let add = ev.modifiers.control || ev.modifiers.shift;
                    if let Some(id) = this.hit_test(local, bw, bh) {
                        if add {
                            if !this.selected_objects.insert(id) {
                                this.selected_objects.remove(&id);
                            } else {
                                this.reveal_in_tree(id, cx);
                            }
                        } else {
                            this.selected_objects.clear();
                            this.selected_objects.insert(id);
                            this.reveal_in_tree(id, cx);
                        }
                        this.marquee = None;
                    } else {
                        this.marquee_additive = add;
                        this.marquee = Some((local, local));
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                    let Some(local) =
                        this.local_from_window(f32::from(ev.position.x), f32::from(ev.position.y))
                    else {
                        return;
                    };
                    this.panning = true;
                    this.pan_last = Some(local);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                    let Some((bw, bh)) = this.canvas_size() else {
                        return;
                    };
                    let Some(local) =
                        this.local_from_window(f32::from(ev.position.x), f32::from(ev.position.y))
                    else {
                        return;
                    };
                    this.left_menu = None;
                    match this.hit_test(local, bw, bh) {
                        Some(id) => {
                            if !this.selected_objects.contains(&id) {
                                this.selected_objects.clear();
                                this.selected_objects.insert(id);
                            }
                            this.reveal_in_tree(id, cx);
                            this.context_menu = Some(ContextMenuState {
                                pos: (f32::from(ev.position.x), f32::from(ev.position.y)),
                                object: id,
                            });
                        }
                        None => {
                            this.context_menu = None;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| {
                let Some(local) =
                    this.local_from_window(f32::from(ev.position.x), f32::from(ev.position.y))
                else {
                    return;
                };
                if this.panning && !middle_mouse_down() {
                    this.panning = false;
                    this.pan_last = None;
                    cx.notify();
                    return;
                }
                if this.panning {
                    if let Some((lx, ly)) = this.pan_last {
                        this.pan_x += local.0 - lx;
                        this.pan_y += local.1 - ly;
                        this.pan_last = Some(local);
                        cx.notify();
                    }
                    return;
                }
                if this.marquee.is_some() && !left_mouse_down() {
                    this.marquee = None;
                    this.marquee_additive = false;
                    cx.notify();
                    return;
                }
                if let Some((start, _)) = this.marquee {
                    this.marquee = Some((start, local));
                    cx.notify();
                    return;
                }
                let Some((bw, bh)) = this.canvas_size() else {
                    return;
                };
                let hovered = this.hit_test(local, bw, bh);
                if hovered != this.hovered_object {
                    this.hovered_object = hovered;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _w, cx| {
                    let Some((start, mut end)) = this.marquee.take() else {
                        return;
                    };
                    if let Some(local) =
                        this.local_from_window(f32::from(ev.position.x), f32::from(ev.position.y))
                    {
                        end = local;
                    }
                    let additive = this.marquee_additive;
                    this.marquee_additive = false;
                    let Some((bw, bh)) = this.canvas_size() else {
                        cx.notify();
                        return;
                    };
                    let moved = (end.0 - start.0).abs() + (end.1 - start.1).abs();
                    if moved < 3.0 {
                        if !additive {
                            this.selected_objects.clear();
                        }
                    } else {
                        let hits = this.objects_in_local_rect(start, end, bw, bh);
                        if !additive {
                            this.selected_objects.clear();
                        }
                        if let Some(&target) = hits.last() {
                            this.reveal_in_tree(target, cx);
                        }
                        this.selected_objects.extend(hits);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _ev: &MouseUpEvent, _w, cx| {
                    this.panning = false;
                    this.pan_last = None;
                    cx.notify();
                }),
            )
            .when(self.panning, |a| a.cursor_grabbing())
            .when(
                !self.panning && self.hovered_object.is_some(),
                |a| a.cursor_pointer(),
            );

        if self.doc_loading.is_some() {
            let name = self
                .doc_loading
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            area = area.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .items_center()
                    .justify_center()
                    .child(Spinner::new().large())
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(format!("Loading {}...", name)),
                    ),
            );
        } else if let (Some(image), Some(bounds)) = (self.preview_image.clone(), self.canvas_bounds) {
            let bw = f32::from(bounds.size.width);
            let bh = f32::from(bounds.size.height);
            let (mut img_left, mut img_top, mut img_w, mut img_h) = (0.0_f32, 0.0_f32, bw, bh);
            if let (Some(pk), Some(doc)) = (self.preview_key.as_ref(), self.doc.as_ref()) {
                if pk.tree_gen == self.tree_gen
                    && self.selected_file.as_ref() == Some(&pk.path)
                {
                    let bw_old = (pk.bw as f32) / 10.0;
                    let bh_old = (pk.bh as f32) / 10.0;
                    let zoom_old = (pk.zoom as f32) / 1000.0;
                    let pan_x_old = (pk.pan_x as f32) / 10.0;
                    let pan_y_old = (pk.pan_y as f32) / 10.0;
                    let fit_old = (bw_old / doc.width.max(1.0))
                        .min(bh_old / doc.height.max(1.0))
                        * 0.92;
                    let scale_old = (fit_old * zoom_old).max(0.001);
                    let fit_new = (bw / doc.width.max(1.0))
                        .min(bh / doc.height.max(1.0))
                        * 0.92;
                    let scale_new = (fit_new * self.zoom).max(0.001);
                    let ratio = scale_new / scale_old;
                    let l = (bw / 2.0 + self.pan_x) - (bw_old / 2.0 + pan_x_old) * ratio;
                    let t = (bh / 2.0 + self.pan_y) - (bh_old / 2.0 + pan_y_old) * ratio;
                    let w = bw_old * ratio;
                    let h = bh_old * ratio;
                    if (ratio - 1.0).abs() > 1e-4
                        || l.abs() > 0.05
                        || t.abs() > 0.05
                        || (w - bw).abs() > 0.1
                        || (h - bh).abs() > 0.1
                    {
                        img_left = l;
                        img_top = t;
                        img_w = w;
                        img_h = h;
                    }
                }
            }
            area = area.child(
                img(image)
                    .absolute()
                    .left(px(img_left))
                    .top(px(img_top))
                    .w(px(img_w))
                    .h(px(img_h))
                    .object_fit(ObjectFit::Fill),
            );
            if self.preview_in_flight.is_some() {
                area = area.child(
                    h_flex()
                        .absolute()
                        .bottom(px(8.))
                        .left(px(8.))
                        .gap_1()
                        .items_center()
                        .child(Spinner::new().small())
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("Building preview..."),
                        ),
                );
            }
        } else if self.doc.is_some() {
            if self.preview_in_flight.is_some() || self.preview_key.is_none() {
                area = area.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .items_center()
                        .justify_center()
                        .child(Spinner::new().large())
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child("Building preview..."),
                        ),
                );
            } else {
                area = area.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .text_color(muted)
                        .child("Could not build preview"),
                );
            }
        } else {
            area = area.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(muted)
                    .child("Select an SVG file on the left to preview"),
            );
        }

        if let (Some(doc), Some(_)) = (self.doc.as_ref(), self.canvas_bounds) {
            if let (Some(overlay_image), Some(key)) =
                (self.highlight_image.clone(), self.highlight_key.as_ref())
            {
                let preview_synced = self.preview_image.is_some()
                    && self
                        .preview_key
                        .as_ref()
                        .map_or(false, |pk| key.matches_preview(pk));
                let show = preview_synced
                    && match self.highlight_want.as_ref() {
                        Some(want) => key == want || key.same_view(want),
                        None => false,
                    };
                if show {
                    let sf = (key.sf as f32 / 1000.0).max(0.01);
                    let [rx, ry, rw, rh] = self.highlight_rect;
                    area = area.child(
                        img(overlay_image)
                            .absolute()
                            .left(px(rx as f32 / sf))
                            .top(px(ry as f32 / sf))
                            .w(px(rw as f32 / sf))
                            .h(px(rh as f32 / sf))
                            .object_fit(ObjectFit::Fill),
                    );
                }
            }
            if let Some((start, end)) = self.marquee {
                let left = start.0.min(end.0);
                let top = start.1.min(end.1);
                let w = (start.0 - end.0).abs().max(1.0);
                let h = (start.1 - end.1).abs().max(1.0);
                area = area.child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(w))
                        .h(px(h))
                        .border_1()
                        .border_color(primary)
                        .bg(gpui_kit::rgba(0x3b82f633)),
                );
            }
            let overlay_info = match self.file_bytes {
                Some(bytes) => format!(
                    "{}×{} px • {} • zoom {:.0}%",
                    fmt_dim(doc.width),
                    fmt_dim(doc.height),
                    fmt_bytes(bytes),
                    self.zoom * 100.0
                ),
                None => format!(
                    "{}×{} px • zoom {:.0}%",
                    fmt_dim(doc.width),
                    fmt_dim(doc.height),
                    self.zoom * 100.0
                ),
            };
            area = area.child(
                div()
                    .absolute()
                    .top(px(8.))
                    .left(px(8.))
                    .text_xs()
                    .text_color(muted)
                    .child(overlay_info),
            );
            area = area.child(
                div()
                    .absolute()
                    .bottom(px(8.))
                    .right(px(8.))
                    .text_xs()
                    .text_color(muted)
                    .child("Scroll: zoom at cursor • Middle drag: pan • Left drag: marquee select • Right click: export"),
            );
        }

        area.into_any_element()
    }

    fn render_object_row(&mut self, pos: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(doc) = self.doc.clone() else {
            return div().into_any_element();
        };
        let Some(&id) = self.visible_objects.get(pos) else {
            return div().into_any_element();
        };
        let Some(obj) = doc.objects.get(id) else {
            return div().into_any_element();
        };
        let label = obj.label.clone();
        let tag = obj.tag.clone();
        let depth = obj.depth;
        let is_group = !obj.children.is_empty();
        let collapsed = self.collapsed.contains(&id);
        let checked = self.selected_objects.contains(&id);
        let hidden_effective = self.is_hidden(id);
        let soft_deleted_effective = self.is_soft_deleted(id);
        let text = if soft_deleted_effective {
            format!("[deleted] {} [{}]", label, tag)
        } else {
            format!("{} [{}]", label, tag)
        };

        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let toggle: AnyElement = if is_group {
            Button::new(("obj-toggle", id))
                .ghost()
                .small()
                .icon(if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                })
                .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                    this.toggle_collapse(id, cx);
                }))
                .into_any_element()
        } else {
            div().w(px(22.)).into_any_element()
        };
        let hide_btn = Button::new(("obj-hide", id))
            .ghost()
            .small()
            .icon(if hidden_effective {
                IconName::EyeOff
            } else {
                IconName::Eye
            })
            .tooltip(if hidden_effective {
                "Show object"
            } else {
                "Hide object"
            })
            .accessibility_label(if hidden_effective {
                "Show object"
            } else {
                "Hide object"
            })
            .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                this.toggle_visibility(id, cx);
            }));

        let soft_del_btn = Button::new(("obj-soft-del", id))
            .ghost()
            .small()
            .icon(if soft_deleted_effective {
                IconName::Close
            } else {
                IconName::Trash
            })
            .tooltip(if soft_deleted_effective {
                "Restore object"
            } else {
                "Soft-delete object"
            })
            .accessibility_label(if soft_deleted_effective {
                "Restore object"
            } else {
                "Soft-delete object"
            })
            .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                this.toggle_soft_delete(id, cx);
            }));

        h_flex()
            .id(("obj-row", id))
            .w_full()
            .h(px(26.))
            .gap_1()
            .pr_1()
            .pl(px(depth as f32 * 14.0 + 4.0))
            .rounded(cx.theme().radius)
            .when(checked, |r| r.bg(cx.theme().accent))
            .hover(|s| s.bg(cx.theme().secondary))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                    this.left_menu = None;
                    if !this.selected_objects.contains(&id) {
                        this.selected_objects.clear();
                        this.selected_objects.insert(id);
                        this.last_selected_object = Some(id);
                    }
                    this.context_menu = Some(ContextMenuState {
                        pos: (f32::from(ev.position.x), f32::from(ev.position.y)),
                        object: id,
                    });
                    cx.notify();
                }),
            )
            .child(toggle)
            .child(
                Checkbox::new(("obj-check", id))
                    .checked(checked)
                    .accessibility_label(format!("Select {}", text))
                    .on_change(cx.listener(move |this, checked, _w, cx| {
                        if *checked {
                            this.selected_objects.insert(id);
                        } else {
                            this.selected_objects.remove(&id);
                        }
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id(("obj-label", id))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .text_sm()
                    .when(soft_deleted_effective, |d| d.text_color(danger))
                    .when(!soft_deleted_effective && hidden_effective, |d| {
                        d.text_color(muted)
                    })
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _w, cx| {
                        this.select_object_in_tree(
                            id,
                            ev.modifiers().shift,
                            ev.modifiers().control || ev.modifiers().platform,
                            cx,
                        );
                    }))
                    .child(text),
            )
            .child(hide_btn)
            .child(soft_del_btn)
            .into_any_element()
    }

    fn render_right_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (dims_line, count) = match &self.doc {
            Some(d) => {
                let dims = format!("{}×{} px", fmt_dim(d.width), fmt_dim(d.height));
                let dims = match self.file_bytes {
                    Some(bytes) => format!("{} • {}", dims, fmt_bytes(bytes)),
                    None => dims,
                };
                (dims, d.objects.len())
            }
            None => (String::new(), 0),
        };
        let visible_count = self.visible_objects.len();
        let selected_count = self.selected_objects.len();
        let soft_del_count = self.soft_deleted_objects.len();
        let has_sel = selected_count > 0;
        let muted = cx.theme().muted_foreground;

        let mut col = v_flex()
            .size_full()
            .min_h_0()
            .p_3()
            .gap_2()
            .child(div().text_sm().child("Objects"));

        if self.doc.is_none() {
            let loading = self.doc_loading.is_some();
            col = col
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(if loading {
                            "Loading file..."
                        } else {
                            "No SVG file open"
                        }),
                )
                .when(loading, |c| c.child(Spinner::new().small()));
            return col.into_any_element();
        }

        col = col
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_size(px(10.)).text_color(muted).child(dims_line))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(if soft_del_count > 0 {
                                format!(
                                    "{} objects · {} visible · {} selected · {} pending delete",
                                    count, visible_count, selected_count, soft_del_count
                                )
                            } else {
                                format!(
                                    "{} objects · {} visible · {} selected",
                                    count, visible_count, selected_count
                                )
                            }),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("select-all")
                            .small()
                            .outline()
                            .icon(IconName::ListChecks)
                            .tooltip("Select all")
                            .accessibility_label("Select all")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                if let Some(d) = &this.doc {
                                    this.selected_objects = (0..d.objects.len()).collect();
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("clear-selection")
                            .small()
                            .outline()
                            .icon(IconName::ListX)
                            .tooltip("Deselect")
                            .accessibility_label("Deselect")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.selected_objects.clear();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("collapse-all")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronsDownUp)
                            .tooltip("Collapse all")
                            .accessibility_label("Collapse all")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.collapse_all_nodes(cx);
                            })),
                    )
                    .child(
                        Button::new("expand-all")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronsUpDown)
                            .tooltip("Expand all")
                            .accessibility_label("Expand all")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.expand_all_nodes(cx);
                            })),
                    )
                    .child(
                        Button::new("export-combined")
                            .small()
                            .primary()
                            .icon(IconName::Layers)
                            .tooltip("Export selected objects merged")
                            .accessibility_label("Export merged")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.export_combined(cx);
                            })),
                    )
                    .child(
                        Button::new("export-split")
                            .small()
                            .outline()
                            .icon(IconName::Scissors)
                            .tooltip("Split selected objects into separate files")
                            .accessibility_label("Split files")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.export_split(cx);
                            })),
                    )
                    .child(
                        Button::new("soft-delete-selected")
                            .small()
                            .outline()
                            .icon(IconName::Trash)
                            .tooltip("Mark selected objects for soft delete")
                            .accessibility_label("Soft-delete selected objects")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.soft_delete_selected(cx);
                            })),
                    )
                    .child(
                        Button::new("commit-soft-delete")
                            .small()
                            .danger()
                            .icon(IconName::Trash)
                            .label(if soft_del_count > 0 {
                                format!("Delete ({})", soft_del_count)
                            } else {
                                String::from("Delete")
                            })
                            .tooltip("Permanently delete marked objects from the SVG file")
                            .accessibility_label("Delete from file")
                            .disabled(soft_del_count == 0)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.commit_soft_deleted(cx);
                            })),
                    ),
            );

        let list = v_virtual_list(
            cx.entity().clone(),
            "objects-list",
            self.object_sizes.clone(),
            |this, range, _window, cx| {
                range
                    .map(|i| this.render_object_row(i, cx))
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.object_scroll);

        col.child(div().flex_1().min_h_0().child(list))
            .into_any_element()
    }

    fn editor_view_scale(&self, bw: f32, bh: f32) -> (f32, f32, f32) {
        let cw = self.editor.canvas_w.max(1.0);
        let ch = self.editor.canvas_h.max(1.0);
        let fit = (bw / cw).min(bh / ch) * 0.90;
        let scale = (fit * self.editor_zoom).max(0.001);
        (scale, cw / 2.0, ch / 2.0)
    }

    fn editor_local_from_window(&self, wx: f32, wy: f32) -> Option<(f32, f32)> {
        let b = self.editor_canvas_bounds?;
        Some((wx - f32::from(b.origin.x), wy - f32::from(b.origin.y)))
    }

    fn editor_doc_from_local(&self, lx: f32, ly: f32, bw: f32, bh: f32) -> (f32, f32) {
        let (scale, dcx, dcy) = self.editor_view_scale(bw, bh);
        (
            dcx + (lx - bw / 2.0 - self.editor_pan_x) / scale,
            dcy + (ly - bh / 2.0 - self.editor_pan_y) / scale,
        )
    }

    fn render_editor_center(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let canvas_bg = cx.theme().secondary;
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let entity = cx.entity().clone();

        let mut area = div()
            .id("editor-area")
            .relative()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(canvas_bg)
            .cursor(if self.editor_dragging {
                CursorStyle::ClosedHand
            } else if self.editor_hover_item.is_some() {
                CursorStyle::OpenHand
            } else {
                CursorStyle::Arrow
            })
            .on_prepaint(move |bounds, window, cx| {
                let changed = entity.update(cx, |this, _| {
                    let old = this.editor_canvas_bounds;
                    this.editor_canvas_bounds = Some(bounds);
                    match old {
                        Some(b) => b.size != bounds.size,
                        None => true,
                    }
                });
                if changed {
                    let weak = entity.downgrade();
                    window.on_next_frame(move |_, cx| {
                        if let Some(e) = weak.upgrade() {
                            e.update(cx, |_, cx| cx.notify());
                        }
                    });
                }
            })
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _w, cx| {
                let dy: f32 = match ev.delta {
                    ScrollDelta::Pixels(p) => f32::from(p.y),
                    ScrollDelta::Lines(p) => p.y * 24.0,
                };
                if dy.abs() <= 0.01 {
                    return;
                }
                let Some(b) = this.editor_canvas_bounds else {
                    return;
                };
                let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
                let Some(local) =
                    this.editor_local_from_window(f32::from(ev.position.x), f32::from(ev.position.y))
                else {
                    return;
                };
                let (old_scale, dcx, dcy) = this.editor_view_scale(bw, bh);
                let factor = (1.0 + dy * 0.0018).clamp(0.5, 1.6);
                let new_zoom = (this.editor_zoom * factor).clamp(0.1, 40.0);
                if (new_zoom - this.editor_zoom).abs() < f32::EPSILON {
                    return;
                }
                let new_scale = old_scale * (new_zoom / this.editor_zoom);
                let ux = dcx + (local.0 - bw / 2.0 - this.editor_pan_x) / old_scale;
                let uy = dcy + (local.1 - bh / 2.0 - this.editor_pan_y) / old_scale;
                this.editor_pan_x = local.0 - bw / 2.0 - (ux - dcx) * new_scale;
                this.editor_pan_y = local.1 - bh / 2.0 - (uy - dcy) * new_scale;
                this.editor_zoom = new_zoom;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                    let Some(b) = this.editor_canvas_bounds else {
                        return;
                    };
                    let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
                    let Some(local) = this.editor_local_from_window(
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                    ) else {
                        return;
                    };
                    let (dx, dy) = this.editor_doc_from_local(local.0, local.1, bw, bh);
                    let add = ev.modifiers.control || ev.modifiers.shift;
                    if let Some(hit_id) = this.editor.hit_test(dx, dy) {
                        this.editor_bg_selected = false;
                        if add {
                            if !this.editor.selected.insert(hit_id) {
                                this.editor.selected.remove(&hit_id);
                            } else {
                                this.editor.last_selected = Some(hit_id);
                            }
                        } else if !this.editor.selected.contains(&hit_id) {
                            this.editor.selected.clear();
                            this.editor.selected.insert(hit_id);
                            this.editor.last_selected = Some(hit_id);
                        }
                        if this.editor.selected.contains(&hit_id) {
                            this.editor_dragging = true;
                            this.editor_drag_last = Some((dx, dy));
                            this.editor_drag_start = Some((dx, dy));
                            this.editor_drag_start_bounds = this.editor.selection_bounds();
                            this.editor_drag_undo_pushed = false;
                        }
                    } else if !add {
                        let rect = this.editor_bg_rect;
                        let can_select_bg = this.editor_bg_mode == EditorBgMode::Image
                            && this.editor_bg_image.is_some()
                            && dx >= rect[0]
                            && dx <= rect[0] + rect[2]
                            && dy >= rect[1]
                            && dy <= rect[1] + rect[3];
                        this.editor.selected.clear();
                        if can_select_bg {
                            this.editor_bg_selected = true;
                            this.editor_bg_dragging = true;
                            this.editor_bg_drag_start = Some((dx, dy));
                            this.editor_bg_drag_rect = Some(rect);
                            this.editor_bg_resizing = None;
                        } else {
                            this.editor_bg_selected = false;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                    let Some(local) = this.editor_local_from_window(
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                    ) else {
                        return;
                    };
                    this.editor_panning = true;
                    this.editor_pan_last = Some(local);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| {
                let Some(local) = this.editor_local_from_window(
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                ) else {
                    return;
                };
                if (this.editor_dragging
                    || this.editor_resizing.is_some()
                    || this.editor_bg_dragging
                    || this.editor_bg_resizing.is_some())
                    && !left_mouse_down()
                {
                    this.cancel_pointer_drags();
                    cx.notify();
                    return;
                }
                if this.editor_panning && !middle_mouse_down() {
                    this.cancel_pointer_drags();
                    cx.notify();
                    return;
                }
                if this.editor_panning {
                    if let Some(last) = this.editor_pan_last {
                        this.editor_pan_x += local.0 - last.0;
                        this.editor_pan_y += local.1 - last.1;
                        this.editor_pan_last = Some(local);
                        cx.notify();
                    }
                    return;
                }
                let Some(b) = this.editor_canvas_bounds else {
                    return;
                };
                let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
                let (dx, dy) = this.editor_doc_from_local(local.0, local.1, bw, bh);
                if let Some((handle, orig)) = this.editor_bg_resizing {
                    let target = if this.editor_bg_aspect_lock {
                        compute_resized_rect_aspect(orig, handle, dx, dy, ev.modifiers.shift)
                    } else {
                        compute_resized_rect(orig, handle, dx, dy, ev.modifiers.shift)
                    };
                    this.editor_bg_rect = [
                        target[0],
                        target[1],
                        target[2].max(8.0),
                        target[3].max(8.0),
                    ];
                    this.schedule_editor_save(cx);
                    cx.notify();
                    return;
                }
                if this.editor_bg_dragging {
                    if let (Some(start), Some(orig)) =
                        (this.editor_bg_drag_start, this.editor_bg_drag_rect)
                    {
                        this.editor_bg_rect = [
                            orig[0] + dx - start.0,
                            orig[1] + dy - start.1,
                            orig[2],
                            orig[3],
                        ];
                        this.schedule_editor_save(cx);
                        cx.notify();
                    }
                    return;
                }
                if let Some((handle, orig, snapshot)) = this.editor_resizing.clone() {
                    let target = compute_resized_rect(orig, handle, dx, dy, ev.modifiers.shift);
                    this.editor.apply_resize_from_snapshot(&snapshot, orig, target);
                    this.sync_editor_tree(cx);
                    cx.notify();
                    return;
                }
                if this.editor_dragging {
                    if let (Some(start), Some(start_bounds)) =
                        (this.editor_drag_start, this.editor_drag_start_bounds)
                    {
                        let total_dx = dx - start.0;
                        let total_dy = dy - start.1;
                        let desired = [
                            start_bounds[0] + total_dx,
                            start_bounds[1] + total_dy,
                            start_bounds[2],
                            start_bounds[3],
                        ];
                        let scale = this.editor_view_scale(bw, bh).0.max(0.001);
                        let threshold = 8.0 / scale;
                        let (snap_dx, snap_dy) =
                            this.editor.snap_rect_delta(desired, threshold);
                        let target_x = desired[0] + snap_dx;
                        let target_y = desired[1] + snap_dy;
                        let cur = this.editor.selection_bounds().unwrap_or(start_bounds);
                        let mx = target_x - cur[0];
                        let my = target_y - cur[1];
                        if mx.abs() > 1e-4 || my.abs() > 1e-4 {
                            if !this.editor_drag_undo_pushed {
                                this.editor.push_undo();
                                this.editor_drag_undo_pushed = true;
                            }
                            this.editor.move_selected(mx, my);
                            this.editor_drag_last = Some((dx, dy));
                            this.sync_editor_tree(cx);
                            cx.notify();
                        }
                    }
                    return;
                }
                let hovered = this.editor.hit_test(dx, dy);
                if hovered != this.editor_hover_item {
                    this.editor_hover_item = hovered;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _w, cx| {
                    let had_bg = this.editor_bg_dragging || this.editor_bg_resizing.is_some();
                    if this.editor_dragging
                        || this.editor_resizing.is_some()
                        || had_bg
                    {
                        this.editor_dragging = false;
                        this.editor_drag_last = None;
                        this.editor_drag_start = None;
                        this.editor_drag_start_bounds = None;
                        this.editor_drag_undo_pushed = false;
                        this.editor_resizing = None;
                        this.editor_bg_dragging = false;
                        this.editor_bg_drag_start = None;
                        this.editor_bg_drag_rect = None;
                        this.editor_bg_resizing = None;
                        if had_bg {
                            this.flush_editor_save();
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _ev: &MouseUpEvent, _w, cx| {
                    this.editor_panning = false;
                    this.editor_pan_last = None;
                    cx.notify();
                }),
            );

        if let Some(bounds) = self.editor_canvas_bounds {
            let bw = f32::from(bounds.size.width);
            let bh = f32::from(bounds.size.height);
            let (scale, dcx, dcy) = self.editor_view_scale(bw, bh);
            let art_x = bw / 2.0 + self.editor_pan_x - dcx * scale;
            let art_y = bh / 2.0 + self.editor_pan_y - dcy * scale;
            let art_w = self.editor.canvas_w * scale;
            let art_h = self.editor.canvas_h * scale;

            let canvas_el = div()
                .absolute()
                .left(px(art_x))
                .top(px(art_y))
                .w(px(art_w))
                .h(px(art_h))
                .overflow_hidden()
                .border_1()
                .border_color(border);
            let canvas_el = match self.editor_bg_mode {
                EditorBgMode::Transparent => {
                    let mut el = canvas_el.bg(gpui_kit::white());
                    if let Some((_, checker)) = self.editor_checkerboard.as_ref() {
                        el = el.child(
                            img(checker.clone())
                                .size_full()
                                .object_fit(ObjectFit::Fill),
                        );
                    }
                    el
                }
                EditorBgMode::Color => {
                    let rgb = parse_hex_color(&self.editor_bg_color_hex)
                        .unwrap_or([255, 255, 255]);
                    canvas_el.bg(gpui_kit::rgb(
                        ((rgb[0] as u32) << 16)
                            | ((rgb[1] as u32) << 8)
                            | (rgb[2] as u32),
                    ))
                }
                EditorBgMode::Image => {
                    let mut el = canvas_el.bg(gpui_kit::white());
                    if let Some(bg) = self.editor_bg_image.clone() {
                        let r = self.editor_bg_rect;
                        el = el.child(
                            img(bg)
                                .absolute()
                                .left(px(r[0] * scale))
                                .top(px(r[1] * scale))
                                .w(px((r[2] * scale).max(1.0)))
                                .h(px((r[3] * scale).max(1.0)))
                                .object_fit(ObjectFit::Fill),
                        );
                    }
                    el
                }
            };
            area = area.child(canvas_el);

            let abs_map = self.editor.abs_rects();
            for frag in &self.editor_render_plan {
                let Some(abs) = abs_map.get(&frag.owner_id).copied() else {
                    continue;
                };
                let Some(layer) = self.editor_layer_images.get(&frag.key) else {
                    continue;
                };
                let lx = art_x + abs[0] * scale;
                let ly = art_y + abs[1] * scale;
                let lw = abs[2] * scale;
                let lh = abs[3] * scale;
                if lw <= 0.05 || lh <= 0.05 {
                    continue;
                }
                area = area.child(
                    img(layer.image.clone())
                        .absolute()
                        .left(px(lx))
                        .top(px(ly))
                        .w(px(lw))
                        .h(px(lh))
                        .object_fit(ObjectFit::Contain),
                );
            }

            let bg_selected = self.editor_bg_selected
                && self.editor_bg_mode == EditorBgMode::Image
                && self.editor_bg_image.is_some();
            let overlay_bounds = if bg_selected {
                Some(self.editor_bg_rect)
            } else {
                self.editor.selection_bounds()
            };
            if let Some(sel_bounds) = overlay_bounds {
                let sx = art_x + sel_bounds[0] * scale;
                let sy = art_y + sel_bounds[1] * scale;
                let sw = (sel_bounds[2] * scale).max(6.0);
                let sh = (sel_bounds[3] * scale).max(6.0);
                let blue = gpui_kit::rgb(0x3b82f6);
                area = area.child(
                    div()
                        .absolute()
                        .left(px(sx))
                        .top(px(sy))
                        .w(px(sw))
                        .h(px(sh))
                        .border_2()
                        .border_color(blue),
                );

                let hs = 8.0_f32;
                let half = hs * 0.5;
                for handle in EditorHandle::ALL {
                    let (hx, hy, cursor) = match handle {
                        EditorHandle::Nw => (sx - half, sy - half, CursorStyle::ResizeUpLeftDownRight),
                        EditorHandle::N => (sx + sw * 0.5 - half, sy - half, CursorStyle::ResizeUpDown),
                        EditorHandle::Ne => (sx + sw - half, sy - half, CursorStyle::ResizeUpRightDownLeft),
                        EditorHandle::E => (sx + sw - half, sy + sh * 0.5 - half, CursorStyle::ResizeLeftRight),
                        EditorHandle::Se => (sx + sw - half, sy + sh - half, CursorStyle::ResizeUpLeftDownRight),
                        EditorHandle::S => (sx + sw * 0.5 - half, sy + sh - half, CursorStyle::ResizeUpDown),
                        EditorHandle::Sw => (sx - half, sy + sh - half, CursorStyle::ResizeUpRightDownLeft),
                        EditorHandle::W => (sx - half, sy + sh * 0.5 - half, CursorStyle::ResizeLeftRight),
                    };
                    area = area.child(
                        div()
                            .id(("ed-handle", handle as usize))
                            .absolute()
                            .left(px(hx))
                            .top(px(hy))
                            .w(px(hs))
                            .h(px(hs))
                            .bg(gpui_kit::white())
                            .border_1()
                            .border_color(blue)
                            .cursor(cursor)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _ev: &MouseDownEvent, _w, cx| {
                                    cx.stop_propagation();
                                    if this.editor_bg_selected
                                        && this.editor_bg_mode == EditorBgMode::Image
                                        && this.editor_bg_image.is_some()
                                    {
                                        let orig = this.editor_bg_rect;
                                        this.editor_bg_resizing = Some((handle, orig));
                                        this.editor_bg_dragging = false;
                                        this.editor_dragging = false;
                                        cx.notify();
                                    } else if let Some(orig) = this.editor.selection_bounds() {
                                        this.editor.push_undo();
                                        let snap = this.editor.items.clone();
                                        this.editor_resizing = Some((handle, orig, snap));
                                        this.editor_dragging = false;
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
                }
                if bg_selected {
                    let locked = self.editor_bg_aspect_lock;
                    let lock_top = (sy - 30.0).max(2.0);
                    area = area.child(
                        div()
                            .absolute()
                            .left(px(sx))
                            .top(px(lock_top))
                            .occlude()
                            .child(
                                Button::new("ed-bg-lock-canvas")
                                    .xsmall()
                                    .map(|b| {
                                        if locked {
                                            b.primary()
                                        } else {
                                            b.outline()
                                        }
                                    })
                                    .icon(if locked {
                                        IconName::Lock
                                    } else {
                                        IconName::LockOpen
                                    })
                                    .label(if locked {
                                        "Ratio locked"
                                    } else {
                                        "Ratio free"
                                    })
                                    .tooltip("Lock/unlock background image aspect ratio")
                                    .on_click(cx.listener(
                                        |this, _ev: &ClickEvent, _w, cx| {
                                            this.editor_bg_aspect_lock =
                                                !this.editor_bg_aspect_lock;
                                            if this.editor_bg_aspect_lock {
                                                this.editor_bg_rect = enforce_bg_aspect(
                                                    this.editor_bg_rect,
                                                    this.editor_bg_image_dims,
                                                );
                                            }
                                            this.schedule_editor_save(cx);
                                            cx.notify();
                                        },
                                    )),
                            ),
                    );
                }
            }

            if self.editor.items.is_empty() {
                area = area.child(
                    div()
                        .absolute()
                        .top(px(34.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .px_4()
                        .child(
                            div()
                                .max_w(px(520.))
                                .px_3()
                                .py_1p5()
                                .rounded(cx.theme().radius)
                                .bg(cx.theme().background)
                                .border_1()
                                .border_color(border)
                                .text_xs()
                                .text_color(muted)
                                .child(format!(
                                    "Editor is empty — select objects in an SVG file ({}), Copy ({}), then Paste ({}) here",
                                    self.shortcuts.get(ShortcutAction::SelectAll),
                                    self.shortcuts.get(ShortcutAction::Copy),
                                    self.shortcuts.get(ShortcutAction::Paste)
                                )),
                        ),
                );
            }

            area = area.child(
                div()
                    .absolute()
                    .top(px(8.))
                    .left(px(8.))
                    .text_xs()
                    .text_color(muted)
                    .child(format!(
                        "Editor {}×{} px • {} objects • zoom {:.0}%",
                        self.editor.canvas_w,
                        self.editor.canvas_h,
                        self.editor.items.len(),
                        self.editor_zoom * 100.0
                    )),
            );
            area = area.child(
                div()
                    .absolute()
                    .bottom(px(8.))
                    .right(px(8.))
                    .text_xs()
                    .text_color(muted)
                    .child("Drag objects to move • Shift+Click multi-select • Shift+drag handle: scale from center • Scroll: zoom • Middle drag: pan"),
            );
        }

        area.into_any_element()
    }

    fn render_editor_right_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let has_sel = !self.editor.selected.is_empty();
        let has_items = !self.editor.items.is_empty();
        let has_clip = !self.clipboard.is_empty();

        let col = v_flex()
            .size_full()
            .min_h_0()
            .p_3()
            .gap_2()
            .child(div().text_sm().font_medium().child("Editor Enviroment"))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("ed-paste")
                            .xsmall()
                            .primary()
                            .icon(IconName::ClipboardPaste)
                            .tooltip(format!("Paste from clipboard ({})", self.shortcuts.get(ShortcutAction::Paste)))
                            .accessibility_label("Paste")
                            .disabled(!has_clip)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.paste_to_editor(cx);
                            })),
                    )
                    .child(
                        Button::new("ed-up")
                            .xsmall()
                            .ghost()
                            .icon(IconName::ArrowUp)
                            .tooltip("Bring forward 1 layer")
                            .accessibility_label("Bring forward")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor.bring_selected_forward();
                                this.sync_editor_tree(cx);
                                this.status = String::from("Brought layer forward");
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-down")
                            .xsmall()
                            .ghost()
                            .icon(IconName::ArrowDown)
                            .tooltip("Send backward 1 layer")
                            .accessibility_label("Send backward")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor.send_selected_backward();
                                this.sync_editor_tree(cx);
                                this.status = String::from("Sent layer backward");
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-fit-sel")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Minimize2)
                            .tooltip("Fit selected objects into canvas")
                            .accessibility_label("Fit to canvas")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                if this.editor.fit_selected_to_canvas() {
                                    this.sync_editor_tree(cx);
                                    this.status = String::from("Fitted objects to canvas");
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-ungroup")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Scissors)
                            .tooltip("Ungroup selected item into independent layers")
                            .accessibility_label("Ungroup")
                            .disabled(self.editor.selected.len() != 1)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                if let Some(&sel_id) = this.editor.selected.iter().next() {
                                    let parser = this.parser.clone();
                                    if let Some(ids) = this.editor.ungroup_item(sel_id, parser.as_ref()) {
                                        this.sync_editor_tree(cx);
                                        this.status = format!("Ungrouped into {} layers", ids.len());
                                    } else {
                                        this.status = String::from("This layer has no sub-groups to ungroup");
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("ed-del")
                            .xsmall()
                            .danger()
                            .icon(IconName::Trash)
                            .tooltip("Delete selected objects from Editor")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                let n = this.editor.delete_selected();
                                if n > 0 {
                                    this.sync_editor_tree(cx);
                                    this.status = format!("Removed {} objects from Editor", n);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-export-open")
                            .xsmall()
                            .outline()
                            .icon(IconName::Download)
                            .tooltip("Export editor (SVG / PNG) and canvas settings")
                            .accessibility_label("Export editor")
                            .disabled(!has_items)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                this.open_editor_export(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ed-new-editor")
                            .xsmall()
                            .ghost()
                            .icon(IconName::FilePlus)
                            .tooltip("New Editor (clears current content after confirmation)")
                            .accessibility_label("New Editor")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor_layer_drag = None;
                                this.editor_layer_drag_undo_pushed = false;
                                this.editor_modal = Some(EditorModal::NewConfirm);
                                cx.notify();
                            })),
                    ),
            );

        let mut rows: Vec<EditorLayerRowData> = Vec::new();
        for item in self.editor.items.iter().rev() {
            collect_editor_layer_rows(item, 0, item.id, &self.editor_expanded, &mut rows);
        }
        let flat_ids: Arc<Vec<u64>> = Arc::new(
            rows.iter()
                .filter_map(|r| match r {
                    EditorLayerRowData::Item { id, .. } => Some(*id),
                    _ => None,
                })
                .collect(),
        );
        let sticky_root: Option<(u64, String, bool, bool)> = {
            let content_top = (-self.editor_layers_scroll.offset().y.as_f32()).max(0.0);
            let mut root_infos: HashMap<u64, (String, bool, bool)> = HashMap::new();
            let mut root_start: HashMap<u64, f32> = HashMap::new();
            let mut active_root: Option<u64> = None;
            let mut y = 0.0_f32;
            for row in &rows {
                let (height, root_id, is_root, row_id) = match row {
                    EditorLayerRowData::Item {
                        id,
                        root_id,
                        depth,
                        label,
                        has_children,
                        expanded,
                    } => {
                        if *depth == 0 {
                            root_infos.insert(*id, (label.clone(), *has_children, *expanded));
                            root_start.insert(*id, y);
                        }
                        (26.0_f32, *root_id, *depth == 0, *id)
                    }
                    EditorLayerRowData::Raw { root_id, .. } => (22.0_f32, *root_id, false, 0),
                };
                if active_root.is_none() && y + height > content_top + 0.5 {
                    active_root = Some(if is_root { row_id } else { root_id });
                }
                y += height + 4.0;
            }
            active_root.and_then(|root_id| {
                let start = root_start.get(&root_id).copied()?;
                if start >= content_top - 0.5 {
                    return None;
                }
                let (label, has_children, expanded) = root_infos.get(&root_id)?.clone();
                Some((root_id, label, has_children, expanded))
            })
        };
        self.editor_layer_row_bounds.clear();
        let mut layers = v_flex()
            .id("editor-layers")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.editor_layers_scroll)
            .gap_1()
            .on_mouse_move(cx.listener(
                |this, ev: &MouseMoveEvent, _w, _cx| {
                    if this.editor_layer_drag.is_some() {
                        this.editor_layer_pointer =
                            Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                    }
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _w, cx| {
                    if this.editor_layer_drag.is_some() {
                        this.editor_layer_drag = None;
                        this.editor_layer_drag_undo_pushed = false;
                        this.editor_layer_pointer = None;
                        cx.notify();
                    }
                }),
            );

        for row in rows {
            match row {
                EditorLayerRowData::Item {
                    id,
                    root_id: _,
                    depth,
                    label,
                    has_children,
                    expanded,
                } => {
                    let item_id = id;
                    let selected = self.editor.selected.contains(&item_id);
                    let is_dragging_this = self.editor_layer_drag == Some(item_id);
                    let toggle_el: AnyElement = if has_children {
                        Button::new(("ed-layer-exp", item_id))
                            .ghost()
                            .xsmall()
                            .icon(if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .tooltip("Show/hide child layers")
                            .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                                this.editor_layer_drag = None;
                                this.editor_layer_drag_undo_pushed = false;
                                if !this.editor_expanded.remove(&item_id) {
                                    this.editor_expanded.insert(item_id);
                                }
                                cx.notify();
                            }))
                            .into_any_element()
                    } else {
                        div().w(px(20.)).into_any_element()
                    };
                    let row_ids = flat_ids.clone();
                    let bounds_key = editor_item_row_key(item_id);
                    let bounds_entity = cx.entity().clone();
                    layers = layers.child(
                        h_flex()
                            .id(("ed-layer-row", item_id))
                            .w_full()
                            .h(px(26.))
                            .pl(px(depth as f32 * 14.0 + 4.0))
                            .pr_3()
                            .gap_1()
                            .items_center()
                            .rounded(cx.theme().radius)
                            .cursor(if self.editor_layer_drag.is_some() {
                                CursorStyle::ClosedHand
                            } else {
                                CursorStyle::OpenHand
                            })
                            .when(selected, |r| r.bg(cx.theme().accent))
                            .when(is_dragging_this, |r| {
                                r.border_1().border_color(gpui_kit::rgb(0x3b82f6))
                            })
                            .hover(|s| s.bg(cx.theme().secondary))
                            .on_prepaint(move |bounds, _window, cx| {
                                let y0 = f32::from(bounds.origin.y);
                                let y1 = y0 + f32::from(bounds.size.height);
                                bounds_entity.update(cx, |this, _| {
                                    this.editor_layer_row_bounds.insert(bounds_key, (y0, y1));
                                });
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                    this.editor_layer_drag = Some(item_id);
                                    this.editor_layer_drag_undo_pushed = false;
                                    this.editor_layer_pointer =
                                        Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                                    this.start_editor_layer_autoscroll(cx);
                                    let ctrl = ev.modifiers.control || ev.modifiers.platform;
                                    let shift = ev.modifiers.shift;
                                    if shift {
                                        if let Some(anchor) = this.editor.last_selected {
                                            let pos_a =
                                                row_ids.iter().position(|x| *x == anchor);
                                            let pos_b =
                                                row_ids.iter().position(|x| *x == item_id);
                                            if let (Some(a), Some(b)) = (pos_a, pos_b) {
                                                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                                                if !ctrl {
                                                    this.editor.selected.clear();
                                                }
                                                for x in &row_ids[lo..=hi] {
                                                    this.editor.selected.insert(*x);
                                                }
                                                cx.notify();
                                                return;
                                            }
                                        }
                                    }
                                    if ctrl {
                                        if !this.editor.selected.insert(item_id) {
                                            this.editor.selected.remove(&item_id);
                                        }
                                    } else {
                                        this.editor.selected.clear();
                                        this.editor.selected.insert(item_id);
                                    }
                                    this.editor.last_selected = Some(item_id);
                                    cx.notify();
                                }),
                            )
                            .on_mouse_move(cx.listener(
                                move |this, ev: &MouseMoveEvent, _w, cx| {
                                    let Some(drag_id) = this.editor_layer_drag else {
                                        return;
                                    };
                                    this.editor_layer_pointer =
                                        Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                                    if drag_id == item_id {
                                        return;
                                    }
                                    let pointer_y = f32::from(ev.position.y);
                                    let visually_before = this
                                        .editor_layer_row_bounds
                                        .get(&bounds_key)
                                        .map(|(y0, y1)| pointer_y < (y0 + y1) * 0.5)
                                        .unwrap_or(true);
                                    if !this.editor_layer_drag_undo_pushed {
                                        this.editor.push_undo();
                                        this.editor_layer_drag_undo_pushed = true;
                                    }
                                    if this.editor.move_item_relative(
                                        drag_id,
                                        item_id,
                                        visually_before,
                                    ) {
                                        this.sync_editor_tree(cx);
                                        let moved_name = this
                                            .editor
                                            .item_name(drag_id)
                                            .unwrap_or_default();
                                        let target_name = this
                                            .editor
                                            .item_name(item_id)
                                            .unwrap_or_default();
                                        this.status = format!(
                                            "Moved layer {} {} {}",
                                            moved_name,
                                            if visually_before { "above" } else { "below" },
                                            target_name
                                        );
                                        cx.notify();
                                    }
                                },
                            ))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _ev: &MouseUpEvent, _w, cx| {
                                    if this.editor_layer_drag.is_some() {
                                        this.editor_layer_drag = None;
                                        this.editor_layer_drag_undo_pushed = false;
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(toggle_el)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(label),
                            )
                            .child(
                                Button::new(("ed-layer-rename", item_id))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Pencil)
                                    .tooltip("Rename layer")
                                    .accessibility_label("Rename")
                                    .on_click(cx.listener(
                                        move |this, _ev: &ClickEvent, window, cx| {
                                            this.open_editor_rename(item_id, window, cx);
                                        },
                                    )),
                            ),
                    );
                }
                EditorLayerRowData::Raw {
                    group_id,
                    obj_id,
                    root_id: _,
                    label,
                    indent,
                } => {
                    let status_label = label.clone();
                    let bounds_key = editor_raw_row_key(group_id, obj_id);
                    let bounds_entity = cx.entity().clone();
                    layers = layers.child(
                        h_flex()
                            .id(("ed-sub-node", bounds_key))
                            .w_full()
                            .h(px(22.))
                            .pl(px(indent))
                            .pr_3()
                            .items_center()
                            .rounded(cx.theme().radius)
                            .hover(|s| s.bg(cx.theme().secondary))
                            .on_prepaint(move |bounds, _window, cx| {
                                let y0 = f32::from(bounds.origin.y);
                                let y1 = y0 + f32::from(bounds.size.height);
                                bounds_entity.update(cx, |this, _| {
                                    this.editor_layer_row_bounds.insert(bounds_key, (y0, y1));
                                });
                            })
                            .on_mouse_move(cx.listener(
                                move |this, ev: &MouseMoveEvent, _w, cx| {
                                    let Some(drag_id) = this.editor_layer_drag else {
                                        return;
                                    };
                                    this.editor_layer_pointer =
                                        Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                                    if drag_id == group_id {
                                        return;
                                    }
                                    let pointer_y = f32::from(ev.position.y);
                                    let place_above = this
                                        .editor_layer_row_bounds
                                        .get(&bounds_key)
                                        .map(|(y0, y1)| pointer_y < (y0 + y1) * 0.5)
                                        .unwrap_or(true);
                                    if !this.editor_layer_drag_undo_pushed {
                                        this.editor.push_undo();
                                        this.editor_layer_drag_undo_pushed = true;
                                    }
                                    if this.editor.insert_item_into_group(
                                        drag_id,
                                        group_id,
                                        Some(obj_id),
                                        place_above,
                                    ) {
                                        this.editor_expanded.insert(group_id);
                                        let group_name = this
                                            .editor
                                            .item_name(group_id)
                                            .unwrap_or_default();
                                        let child_name = this
                                            .editor
                                            .item_name(drag_id)
                                            .unwrap_or_default();
                                        this.status = format!(
                                            "Inserted layer {} into group {} {} {}",
                                            child_name,
                                            group_name,
                                            if place_above { "above" } else { "below" },
                                            status_label
                                        );
                                        this.sync_editor_tree(cx);
                                        cx.notify();
                                    }
                                },
                            ))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _ev: &MouseUpEvent, _w, cx| {
                                    if this.editor_layer_drag.is_some() {
                                        this.editor_layer_drag = None;
                                        this.editor_layer_drag_undo_pushed = false;
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(label),
                            ),
                    );
                }
            }
        }

        let mut tree_wrap = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .child(layers);
        if let Some((root_id, label, _has_children, expanded)) = sticky_root {
            let icon = if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            tree_wrap = tree_wrap.child(
                h_flex()
                    .id("ed-sticky-root")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(26.))
                    .pl_2()
                    .pr_3()
                    .gap_1()
                    .items_center()
                    .bg(cx.theme().background)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .occlude()
                    .child(
                        Button::new(("ed-sticky-exp", root_id))
                            .ghost()
                            .xsmall()
                            .icon(icon)
                            .tooltip("Show/hide child layers")
                            .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                                this.editor_layer_drag = None;
                                this.editor_layer_drag_undo_pushed = false;
                                if !this.editor_expanded.remove(&root_id) {
                                    this.editor_expanded.insert(root_id);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(("ed-sticky-label", root_id))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                                this.editor_layer_drag = None;
                                this.editor_layer_drag_undo_pushed = false;
                                if !this.editor_expanded.remove(&root_id) {
                                    this.editor_expanded.insert(root_id);
                                }
                                cx.notify();
                            }))
                            .child(label),
                    )
                    .child(
                        Button::new(("ed-sticky-rename", root_id))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Pencil)
                            .tooltip("Rename layer")
                            .accessibility_label("Rename")
                            .on_click(cx.listener(move |this, _ev: &ClickEvent, window, cx| {
                                this.open_editor_rename(root_id, window, cx);
                            })),
                    ),
            );
        }
        col.child(tree_wrap).into_any_element()
    }

    fn render_editor_background_controls(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let radius = cx.theme().radius;
        let bg_mode = self.editor_bg_mode;
        let bg_preview = parse_hex_color(&self.editor_bg_color_hex);
        v_flex()
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("bg-mode-transparent")
                            .xsmall()
                            .map(|b| {
                                if bg_mode == EditorBgMode::Transparent {
                                    b.primary()
                                } else {
                                    b.outline()
                                }
                            })
                            .label("Transparent")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor_bg_mode = EditorBgMode::Transparent;
                                this.editor_bg_selected = false;
                                this.schedule_editor_save(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("bg-mode-color")
                            .xsmall()
                            .map(|b| {
                                if bg_mode == EditorBgMode::Color {
                                    b.primary()
                                } else {
                                    b.outline()
                                }
                            })
                            .label("Color")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor_bg_mode = EditorBgMode::Color;
                                this.editor_bg_selected = false;
                                this.schedule_editor_save(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("bg-mode-image")
                            .xsmall()
                            .map(|b| {
                                if bg_mode == EditorBgMode::Image {
                                    b.primary()
                                } else {
                                    b.outline()
                                }
                            })
                            .label("Image")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor_bg_mode = EditorBgMode::Image;
                                this.schedule_editor_save(cx);
                                cx.notify();
                            })),
                    ),
            )
            .when(bg_mode == EditorBgMode::Color, |section| {
                section.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            ColorPicker::new(&self.editor_bg_picker).label("Color"),
                        )
                        .child(
                            Input::new(&self.editor_export_bg_input).w(px(120.)),
                        )
                        .when_some(bg_preview, |row, rgb| {
                            row.child(
                                div()
                                    .w(px(22.))
                                    .h(px(22.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(gpui_kit::rgb(
                                        ((rgb[0] as u32) << 16)
                                            | ((rgb[1] as u32) << 8)
                                            | (rgb[2] as u32),
                                    )),
                            )
                        }),
                )
            })
            .when(bg_mode == EditorBgMode::Image, |section| {
                let image_label = self
                    .editor_bg_image_path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| String::from("No image selected"));
                let has_image = self.editor_bg_image_path.is_some();
                let aspect_locked = self.editor_bg_aspect_lock;
                let thumb: AnyElement = if let Some(image) = self.editor_bg_image.clone() {
                    div()
                        .w(px(104.))
                        .h(px(72.))
                        .flex_shrink_0()
                        .border_1()
                        .border_color(border)
                        .rounded(radius)
                        .overflow_hidden()
                        .child(img(image).size_full().object_fit(ObjectFit::Contain))
                        .into_any_element()
                } else {
                    div()
                        .w(px(104.))
                        .h(px(72.))
                        .flex_shrink_0()
                        .border_1()
                        .border_color(border)
                        .rounded(radius)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(muted)
                        .child("No image")
                        .into_any_element()
                };
                section.child(
                    h_flex()
                        .gap_3()
                        .items_start()
                        .child(thumb)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .truncate()
                                        .child(image_label),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .gap_2()
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            Button::new("ed-bg-choose")
                                                .xsmall()
                                                .outline()
                                                .icon(IconName::Image)
                                                .label("Choose image...")
                                                .on_click(cx.listener(
                                                    |this, _ev: &ClickEvent, _w, cx| {
                                                        this.choose_editor_bg_image(cx);
                                                    },
                                                )),
                                        )
                                        .when(has_image, |row| {
                                            row.child(
                                                Button::new("ed-bg-lock-aspect")
                                                    .xsmall()
                                                    .map(|b| {
                                                        if aspect_locked {
                                                            b.primary()
                                                        } else {
                                                            b.outline()
                                                        }
                                                    })
                                                    .icon(if aspect_locked {
                                                        IconName::Lock
                                                    } else {
                                                        IconName::LockOpen
                                                    })
                                                    .label(if aspect_locked {
                                                        "Ratio locked"
                                                    } else {
                                                        "Ratio free"
                                                    })
                                                    .tooltip("Lock/unlock background image aspect ratio")
                                                    .on_click(cx.listener(
                                                        |this, _ev: &ClickEvent, _w, cx| {
                                                            this.editor_bg_aspect_lock =
                                                                !this.editor_bg_aspect_lock;
                                                            if this.editor_bg_aspect_lock {
                                                                this.editor_bg_rect =
                                                                    enforce_bg_aspect(
                                                                        this.editor_bg_rect,
                                                                        this.editor_bg_image_dims,
                                                                    );
                                                            }
                                                            this.schedule_editor_save(cx);
                                                            cx.notify();
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("ed-bg-select")
                                                    .xsmall()
                                                    .outline()
                                                    .icon(IconName::Move)
                                                    .label("Select on canvas")
                                                    .on_click(cx.listener(
                                                        |this, _ev: &ClickEvent, window, cx| {
                                                            this.editor.selected.clear();
                                                            this.editor.last_selected = None;
                                                            this.editor_bg_selected = true;
                                                            this.editor_modal = None;
                                                            this.focus_handle.focus(window, cx);
                                                            cx.notify();
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("ed-bg-reset-rect")
                                                    .xsmall()
                                                    .outline()
                                                    .icon(IconName::RotateCcw)
                                                    .label("Reset position")
                                                    .on_click(cx.listener(
                                                        |this, _ev: &ClickEvent, _w, cx| {
                                                            this.editor_bg_rect =
                                                                fit_bg_rect_to_canvas(
                                                                    this.editor.canvas_w.max(1.0),
                                                                    this.editor.canvas_h.max(1.0),
                                                                    this.editor_bg_image_dims,
                                                                    this.editor_bg_aspect_lock,
                                                                );
                                                            this.schedule_editor_save(cx);
                                                            cx.notify();
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("ed-bg-clear")
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(IconName::X)
                                                    .label("Clear")
                                                    .on_click(cx.listener(
                                                        |this, _ev: &ClickEvent, _w, cx| {
                                                            this.editor_bg_image = None;
                                                            this.editor_bg_image_path = None;
                                                            this.editor_bg_selected = false;
                                                            this.schedule_editor_save(cx);
                                                            cx.notify();
                                                        },
                                                    )),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(
                                            "Click the background image on the canvas to select it, then drag to move or use the handles to resize.",
                                        ),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_editor_modal(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(modal) = self.editor_modal.clone() else {
            return div().into_any_element();
        };
        let muted = cx.theme().muted_foreground;
        let has_items = !self.editor.items.is_empty();
        let card: AnyElement = match modal {
            EditorModal::Export => {
                let card_bg = cx.theme().background;
                let card_border = cx.theme().border;
                let radius = cx.theme().radius;
                v_flex()
                    .w(px(500.))
                    .p_4()
                    .gap_3()
                    .bg(card_bg)
                    .border_1()
                    .border_color(card_border)
                    .rounded(radius)
                    .shadow_lg()
                    .occlude()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_base().child("Export editor"))
                            .child(
                                Button::new("ed-modal-close-x")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .tooltip("Close")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                        this.editor_modal = None;
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!(
                                "Canvas {} × {} px · {} layers",
                                self.editor.canvas_w,
                                self.editor.canvas_h,
                                self.editor.items.len()
                            )),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(div().text_sm().child("Canvas size"))
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(div().text_xs().text_color(muted).child("Preset"))
                                    .child(
                                        div().w(px(260.)).child(
                                            Select::new(&self.editor_canvas_select)
                                                .placeholder("Select size preset"),
                                        ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Input::new(&self.editor_canvas_w_input)
                                            .w(px(120.))
                                    )
                                    .child(div().text_sm().child("×"))
                                    .child(
                                        Input::new(&self.editor_canvas_h_input)
                                            .w(px(120.))
                                    )
                                    .child(div().text_xs().text_color(muted).child("px"))
                                    .child(
                                        Button::new("ed-size-fit")
                                            .xsmall()
                                            .outline()
                                            .label("Fit content")
                                            .disabled(!has_items)
                                            .on_click(cx.listener(
                                                |this, _ev: &ClickEvent, window, cx| {
                                                    this.editor.fit_canvas_to_items();
                                                    let w_text = format!(
                                                        "{}",
                                                        this.editor.canvas_w.round() as i64
                                                    );
                                                    let h_text = format!(
                                                        "{}",
                                                        this.editor.canvas_h.round() as i64
                                                    );
                                                    this.editor_canvas_w_input.update(
                                                        cx,
                                                        |state, cx| {
                                                            state.set_value(w_text, window, cx);
                                                        },
                                                    );
                                                    this.editor_canvas_h_input.update(
                                                        cx,
                                                        |state, cx| {
                                                            state.set_value(h_text, window, cx);
                                                        },
                                                    );
                                                    this.sync_canvas_select(window, cx);
                                                    this.sync_editor_tree(cx);
                                                    this.status = format!(
                                                        "Canvas fitted to content ({} × {})",
                                                        this.editor.canvas_w,
                                                        this.editor.canvas_h
                                                    );
                                                    cx.notify();
                                                },
                                            )),
                                    ),
                            ),
                    )
                    .child(self.render_editor_background_controls(cx))
                    .child(
                        v_flex()
                            .gap_2()
                            .child(div().text_sm().child("Export"))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Button::new("ed-export-svg")
                                            .small()
                                            .primary()
                                            .icon(IconName::Download)
                                            .label("Export SVG")
                                            .disabled(!has_items)
                                            .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                                this.editor_modal = None;
                                                this.focus_handle.focus(window, cx);
                                                this.export_editor_svg(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("ed-export-png")
                                            .small()
                                            .outline()
                                            .icon(IconName::Image)
                                            .label("Export PNG")
                                            .disabled(!has_items)
                                            .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                                this.editor_modal = None;
                                                this.focus_handle.focus(window, cx);
                                                this.export_editor_png(cx);
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            EditorModal::Background => v_flex()
                .w(px(560.))
                .p_4()
                .gap_3()
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .rounded(cx.theme().radius)
                .shadow_lg()
                .occlude()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_base().child("Editor background"))
                        .child(
                            Button::new("ed-bg-modal-close-x")
                                .ghost()
                                .xsmall()
                                .icon(IconName::X)
                                .tooltip("Close")
                                .on_click(cx.listener(
                                    |this, _ev: &ClickEvent, window, cx| {
                                        this.editor_modal = None;
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    },
                                )),
                        ),
                )
                .child(self.render_editor_background_controls(cx))
                .child(
                    h_flex().justify_end().child(
                        Button::new("ed-bg-done")
                            .small()
                            .primary()
                            .label("Done")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                this.editor_modal = None;
                                this.focus_handle.focus(window, cx);
                                cx.notify();
                            })),
                    ),
                )
                .into_any_element(),
            EditorModal::RenameProfile(profile_id) => {
                let old_name = self
                    .mcp_profiles
                    .iter()
                    .find(|p| p.id == profile_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                v_flex()
                    .w(px(420.))
                    .p_4()
                    .gap_3()
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .shadow_lg()
                    .occlude()
                    .child(div().text_base().child("Rename MCP profile"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("Current name: {}", old_name)),
                    )
                    .child(Input::new(&self.mcp_profile_name_input))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("mcp-profile-rename-cancel")
                                    .small()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                        this.editor_modal = None;
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("mcp-profile-rename-save")
                                    .small()
                                    .primary()
                                    .label("Save name")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                        this.commit_mcp_profile_rename(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            EditorModal::EditMcpConfig(profile_id) => {
                let profile_name = self
                    .mcp_profiles
                    .iter()
                    .find(|p| p.id == profile_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                let is_stdio = self.mcp_config_edit_stdio;
                let id_http = profile_id.clone();
                let id_stdio = profile_id.clone();
                let id_reset = profile_id.clone();
                v_flex()
                    .w(px(720.))
                    .p_4()
                    .gap_3()
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .shadow_lg()
                    .occlude()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Icon::new(IconName::Code)
                                            .small()
                                            .text_color(cx.theme().muted_foreground),
                                    )
                                    .child(
                                        div()
                                            .text_base()
                                            .child(format!("Edit MCP config — {}", profile_name)),
                                    ),
                            )
                            .child(
                                Button::new("mcp-config-close-x")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .tooltip("Close")
                                    .on_click(cx.listener(
                                        |this, _ev: &ClickEvent, window, cx| {
                                            this.editor_modal = None;
                                            this.focus_handle.focus(window, cx);
                                            cx.notify();
                                        },
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("mcp-config-kind-http")
                                    .xsmall()
                                    .map(|b| if !is_stdio { b.primary() } else { b.outline() })
                                    .label("HTTP config")
                                    .on_click(cx.listener(
                                        move |this, _ev: &ClickEvent, window, cx| {
                                            this.mcp_config_edit_stdio = false;
                                            this.load_mcp_config_editor(&id_http, window, cx);
                                        },
                                    )),
                            )
                            .child(
                                Button::new("mcp-config-kind-stdio")
                                    .xsmall()
                                    .map(|b| if is_stdio { b.primary() } else { b.outline() })
                                    .label("stdio config")
                                    .on_click(cx.listener(
                                        move |this, _ev: &ClickEvent, window, cx| {
                                            this.mcp_config_edit_stdio = true;
                                            this.load_mcp_config_editor(&id_stdio, window, cx);
                                        },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .rounded(px(6.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                Editor::new(&self.mcp_config_editor)
                                    .w_full()
                                    .h(px(340.))
                                    .small(),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "Code editor with line numbers, selection, copy/paste and multi-cursor style editing. Use Format JSON to prettify and validate.",
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_2()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Button::new("mcp-config-format")
                                            .small()
                                            .outline()
                                            .icon(IconName::Braces)
                                            .label("Format JSON")
                                            .on_click(cx.listener(
                                                |this, _ev: &ClickEvent, window, cx| {
                                                    this.format_mcp_config_editor(window, cx);
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new("mcp-config-reset")
                                            .small()
                                            .ghost()
                                            .icon(IconName::RotateCcw)
                                            .label("Reset to generated")
                                            .on_click(cx.listener(
                                                move |this, _ev: &ClickEvent, window, cx| {
                                                    let Some(profile) = this
                                                        .mcp_profiles
                                                        .iter()
                                                        .find(|p| p.id == id_reset)
                                                    else {
                                                        return;
                                                    };
                                                    let token = profile.token.clone();
                                                    let port = this.mcp_config_port();
                                                    let text = if this.mcp_config_edit_stdio {
                                                        mcp::config_stdio(port, &token)
                                                    } else {
                                                        mcp::config_http(port, &token)
                                                    };
                                                    this.mcp_config_editor.update(cx, |state, cx| {
                                                        state.set_value(text, window, cx);
                                                    });
                                                    cx.notify();
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("mcp-config-cancel")
                                            .small()
                                            .outline()
                                            .label("Cancel")
                                            .on_click(cx.listener(
                                                |this, _ev: &ClickEvent, window, cx| {
                                                    this.editor_modal = None;
                                                    this.focus_handle.focus(window, cx);
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new("mcp-config-save")
                                            .small()
                                            .primary()
                                            .label("Save config")
                                            .on_click(cx.listener(
                                                |this, _ev: &ClickEvent, window, cx| {
                                                    this.save_mcp_config_editor(window, cx);
                                                },
                                            )),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            EditorModal::NewConfirm => {
                v_flex()
                    .w(px(430.))
                    .p_4()
                    .gap_3()
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .shadow_lg()
                    .occlude()
                    .child(div().text_base().child("Create new Editor?"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(
                                "All content and edits in the current Editor will be cleared to create a new Editor screen. Are you sure?",
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("ed-new-cancel")
                                    .small()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                        this.editor_modal = None;
                                        this.status = String::from("Cancelled creating new Editor");
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ed-new-confirm")
                                    .small()
                                    .danger()
                                    .icon(IconName::FilePlus)
                                    .label("Create new")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                        this.confirm_new_editor(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            EditorModal::Rename(item_id) => {
                let old_name = self.editor.item_name(item_id).unwrap_or_default();
                v_flex()
                    .w(px(420.))
                    .p_4()
                    .gap_3()
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .shadow_lg()
                    .occlude()
                    .child(div().text_base().child("Rename layer"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("Current name: {}", old_name)),
                    )
                    .child(Input::new(&self.editor_rename_input))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("ed-rename-cancel")
                                    .small()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                        this.editor_modal = None;
                                        this.status = String::from("Cancelled rename");
                                        this.focus_handle.focus(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ed-rename-save")
                                    .small()
                                    .primary()
                                    .label("Save name")
                                    .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                                        this.commit_editor_rename(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
        };
        div()
            .id("editor-modal-layer")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("editor-modal-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(gpui_kit::rgba(0x00000088))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev: &MouseDownEvent, window, cx| {
                            this.editor_modal = None;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        }),
                    ),
            )
            .child(card)
            .into_any_element()
    }

    fn render_context_menu_item<F>(
        &mut self,
        id: &'static str,
        icon: IconName,
        label: String,
        cx: &mut Context<Self>,
        on_click: F,
    ) -> AnyElement
    where
        F: Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    {
        let fg = cx.theme().foreground;
        h_flex()
            .id(id)
            .w_full()
            .h(px(32.))
            .px_2()
            .gap_2()
            .items_center()
            .justify_start()
            .rounded(cx.theme().radius)
            .cursor_pointer()
            .hover(|s| s.bg(cx.theme().secondary))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                on_click(this, ev, window, cx);
            }))
            .child(
                div()
                    .w(px(18.))
                    .h(px(18.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(icon).small().text_color(fg)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_left()
                    .text_sm()
                    .text_color(fg)
                    .child(label),
            )
            .into_any_element()
    }

    fn render_context_menu(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(menu) = self.context_menu.clone() else {
            return div().into_any_element();
        };
        let object = menu.object;
        let selected_count = self.export_ids().len();
        let vp = window.viewport_size();
        let left = menu
            .pos
            .0
            .min((f32::from(vp.width) - 260.0).max(8.0))
            .max(8.0);
        let top = menu
            .pos
            .1
            .min((f32::from(vp.height) - 180.0).max(8.0))
            .max(8.0);
        let copy_label = format!(
            "Copy object ({})",
            self.shortcuts.get(ShortcutAction::Copy)
        );
        let mut menu_el = v_flex()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(250.))
            .p_1()
            .gap_1()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .shadow_md()
            .occlude()
            .child(self.render_context_menu_item(
                "ctx-copy-obj",
                IconName::Layers,
                copy_label,
                cx,
                move |this, _ev, _w, cx| {
                    this.context_menu = None;
                    if !this.selected_objects.contains(&object) {
                        this.selected_objects.clear();
                        this.selected_objects.insert(object);
                    }
                    this.copy_selected_objects(cx);
                    cx.notify();
                },
            ))
            .child(self.render_context_menu_item(
                "ctx-export-one",
                IconName::Download,
                String::from("Export object as SVG..."),
                cx,
                move |this, _ev, _w, cx| {
                    this.context_menu = None;
                    this.export_single_object(object, cx);
                    cx.notify();
                },
            ));
        if selected_count > 1 {
            menu_el = menu_el
                .child(self.render_context_menu_item(
                    "ctx-export-selected",
                    IconName::Layers,
                    format!("Export {} selected objects (merged)...", selected_count),
                    cx,
                    |this, _ev, _w, cx| {
                        this.context_menu = None;
                        this.export_combined(cx);
                        cx.notify();
                    },
                ))
                .child(self.render_context_menu_item(
                    "ctx-split-selected",
                    IconName::Scissors,
                    format!("Split {} selected objects...", selected_count),
                    cx,
                    |this, _ev, _w, cx| {
                        this.context_menu = None;
                        this.export_split(cx);
                        cx.notify();
                    },
                ));
        }
        div()
            .id("context-layer")
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("context-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev: &MouseDownEvent, _w, cx| {
                            this.context_menu = None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _ev: &MouseDownEvent, _w, cx| {
                            this.context_menu = None;
                            cx.notify();
                        }),
                    ),
            )
            .child(menu_el)
            .into_any_element()
    }

    fn render_left_context_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(menu) = self.left_menu.clone() else {
            return div().into_any_element();
        };
        let path = menu.path;
        let is_dir = menu.is_dir;
        let mut menu_el = v_flex()
            .absolute()
            .left(px(menu.pos.0))
            .top(px(menu.pos.1))
            .w(px(210.))
            .p_1()
            .gap_1()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .shadow_md()
            .occlude();
        if is_dir {
            let open_path = path.clone();
            menu_el = menu_el.child(self.render_context_menu_item(
                "left-open-folder",
                IconName::FolderOpen,
                String::from("Open folder"),
                cx,
                move |this, _ev, _w, cx| {
                    this.left_menu = None;
                    this.open_folder(open_path.clone(), cx);
                    cx.notify();
                },
            ));
        } else {
            let open_path = path.clone();
            menu_el = menu_el.child(self.render_context_menu_item(
                "left-open-file",
                IconName::Eye,
                String::from("Open file"),
                cx,
                move |this, _ev, _w, cx| {
                    this.left_menu = None;
                    this.open_file(open_path.clone(), cx);
                    cx.notify();
                },
            ));
        }
        let delete_label = if is_dir {
            "Delete folder"
        } else {
            "Delete file"
        };
        menu_el = menu_el.child(self.render_context_menu_item(
            "left-delete",
            IconName::Trash,
            String::from(delete_label),
            cx,
            move |this, _ev, _w, cx| {
                this.left_menu = None;
                this.confirm_delete_entry(path.clone(), is_dir, cx);
                cx.notify();
            },
        ));
        div()
            .id("left-context-layer")
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("left-context-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev: &MouseDownEvent, _w, cx| {
                            this.left_menu = None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _ev: &MouseDownEvent, _w, cx| {
                            this.left_menu = None;
                            cx.notify();
                        }),
                    ),
            )
            .child(menu_el)
            .into_any_element()
    }

    fn render_delete_confirm(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(pending) = self.pending_delete.clone() else {
            return div().into_any_element();
        };
        let muted = cx.theme().muted_foreground;
        let card = v_flex()
            .w(px(430.))
            .p_4()
            .gap_3()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .shadow_lg()
            .occlude()
            .child(div().text_base().child(pending.title))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(pending.desc),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("delete-cancel")
                            .small()
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.pending_delete = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("delete-confirm")
                            .small()
                            .primary()
                            .icon(IconName::Trash)
                            .label("Delete")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                if let Some(pending) = this.pending_delete.take() {
                                    this.delete_paths(pending.files, pending.dirs, cx);
                                }
                                cx.notify();
                            })),
                    ),
            );
        div()
            .id("delete-confirm-layer")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui_kit::rgba(0x00000088))
            .child(card)
            .into_any_element()
    }

    fn render_status_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let status = self.status.clone();
        let detail = match &self.doc {
            Some(d) => format!("{} objects", d.objects.len()),
            None => String::new(),
        };
        let busy = self.doc_loading.is_some()
            || self.scanning
            || self.preview_in_flight.is_some()
            || self.gpu_busy;
        let gpu_label = if self.gpu_busy {
            String::from("Configuring renderer...")
        } else if let Some(name) = &self.gpu_active {
            format!("GPU: {}", name)
        } else if matches!(self.render_choice, gpu::RenderBackendChoice::Cpu) {
            String::from("CPU (resvg)")
        } else if self.gpu_error.is_some() {
            String::from("CPU (GPU error)")
        } else {
            String::from("CPU (no GPU)")
        };

        h_flex()
            .h(px(24.))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .when(busy, |h| h.child(Spinner::new().xsmall()))
                    .child(status),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .when(!detail.is_empty(), |h| h.child(detail))
                    .when(!gpu_label.is_empty(), |h| h.child(gpu_label)),
            )
            .into_any_element()
    }
}

impl Drop for SvgStudioApp {
    fn drop(&mut self) {
        if let Some(store) = &self.store {
            let json = self.editor.to_persisted_json();
            store.set(EDITOR_STATE_KEY, &json);
            store.set(EDITOR_OPEN_KEY, if self.editor_open { "1" } else { "0" });
            self.persist_background_settings(store);
        }
    }
}

impl Render for SvgStudioApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.gpu_config_started {
            self.gpu_config_started = true;
            let choice = self.render_choice.clone();
            self.configure_gpu(choice, cx);
        }

        if let Some(path) = self.pending_initial.take() {
            if path.is_dir() {
                self.open_folder(path, cx);
            } else {
                if let Some(dir) = path.parent().map(|p| p.to_path_buf()) {
                    if !dir.as_os_str().is_empty() {
                        self.folder = Some(dir.clone());
                        self.start_scan(dir, cx);
                    }
                }
                self.open_file(path, cx);
            }
        }

        self.request_preview(window, cx);
        self.request_highlight(window, cx);
        self.prepare_editor_layers(cx);

        let top = self.render_top_bar(cx);
        let bottom = self.render_status_bar(cx);
        let main: AnyElement = if self.settings_open {
            self.render_settings_view(window, cx)
        } else {
            let left = self.render_left_panel(cx);
            let (center, right) = if self.editor_open {
                (
                    self.render_editor_center(window, cx),
                    self.render_editor_right_panel(cx),
                )
            } else {
                (
                    self.render_center(window, cx),
                    self.render_right_panel(cx),
                )
            };
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    h_resizable("main-layout")
                        .child(
                            resizable_panel()
                                .size(px(280.))
                                .size_range(px(200.)..px(480.))
                                .child(left),
                        )
                        .child(resizable_panel().child(center))
                        .child(
                            resizable_panel()
                                .size(px(340.))
                                .size_range(px(240.)..px(520.))
                                .child(right),
                        ),
                )
                .into_any_element()
        };

        let title_bar = TitleBar::new().child(
            div()
                .text_xs()
                .font_medium()
                .text_color(cx.theme().muted_foreground)
                .child("SVG Studio"),
        );
        let content = v_flex()
            .size_full()
            .child(title_bar)
            .child(top)
            .child(main)
            .child(bottom);
        let mut root = div()
            .id("app-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .relative()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(content);
        if self.left_menu.is_some() {
            let menu = self.render_left_context_menu(cx);
            root = root.child(menu);
        } else if self.context_menu.is_some() {
            let menu = self.render_context_menu(window, cx);
            root = root.child(menu);
        }
        if self.pending_delete.is_some() {
            let modal = self.render_delete_confirm(cx);
            root = root.child(modal);
        }
        if self.editor_modal.is_some() {
            let modal = self.render_editor_modal(cx);
            root = root.child(modal);
        }
        let ai_overlay = self.render_ai_overlay(window, cx);
        root = root.child(ai_overlay);
        root
    }
}

const AUTO_RENDER_LABEL: &str = "Auto (prefer GPU)";
const CPU_RENDER_LABEL: &str = "CPU (resvg) — always available";

fn render_adapter_label(a: &gpu::GpuAdapterChoice) -> String {
    format!("GPU: {} • {} ({})", a.name, a.device_type, a.backend)
}

fn render_option_labels(adapters: &[gpu::GpuAdapterChoice]) -> Vec<String> {
    let mut options = vec![
        AUTO_RENDER_LABEL.to_string(),
        CPU_RENDER_LABEL.to_string(),
    ];
    for a in adapters {
        options.push(render_adapter_label(a));
    }
    options
}

fn render_option_index(
    choice: &gpu::RenderBackendChoice,
    adapters: &[gpu::GpuAdapterChoice],
) -> Option<IndexPath> {
    match choice {
        gpu::RenderBackendChoice::Auto => Some(IndexPath::new(0)),
        gpu::RenderBackendChoice::Cpu => Some(IndexPath::new(1)),
        gpu::RenderBackendChoice::Adapter { name, backend } => adapters
            .iter()
            .position(|a| &a.name == name && &a.backend == backend)
            .map(|i| IndexPath::new(i + 2)),
    }
}

fn build_highlight(
    doc: &SvgDoc,
    parser: &render::Parser,
    selected: &[usize],
    hovered: Option<usize>,
    region: [u32; 4],
    s_dev: f32,
    tx: f32,
    ty: f32,
) -> Option<(Arc<RenderImage>, [u32; 4])> {
    let [rx, ry, rw, rh] = region;
    if rw == 0 || rh == 0 {
        return None;
    }
    let mut out = vec![0u8; (rw as usize) * (rh as usize) * 4];
    let transform = tiny_skia::Transform::from_row(
        s_dev,
        0.0,
        0.0,
        s_dev,
        tx - rx as f32,
        ty - ry as f32,
    );
    if let Some(h) = hovered {
        draw_outline(
            doc,
            parser,
            &[h],
            transform,
            rw,
            rh,
            [125, 145, 170],
            &mut out,
        );
    }
    if !selected.is_empty() {
        draw_outline(
            doc,
            parser,
            selected,
            transform,
            rw,
            rh,
            [37, 99, 235],
            &mut out,
        );
    }
    let image = render::premul_rgba_to_render_image(out, rw, rh)?;
    Some((image, region))
}

fn draw_outline(
    doc: &SvgDoc,
    parser: &render::Parser,
    ids: &[usize],
    transform: tiny_skia::Transform,
    w: u32,
    h: u32,
    color: [u8; 3],
    out: &mut [u8],
) {
    let Some(svg) = doc.selection_svg(ids) else {
        return;
    };
    let Ok(tree) = (parser)(&svg) else {
        return;
    };
    let Some(mut mask) = tiny_skia::Pixmap::new(w, h) else {
        return;
    };
    resvg::render(&tree, transform, &mut mask.as_mut());
    let data = mask.data();
    let wi = w as i32;
    let hi = h as i32;
    let alpha = |x: i32, y: i32| -> bool {
        if x < 0 || y < 0 || x >= wi || y >= hi {
            false
        } else {
            data[((y as u32 * w + x as u32) * 4 + 3) as usize] > 16
        }
    };
    let n = (w as usize) * (h as usize);
    let wu = w as usize;
    let mut edge = vec![false; n];
    for y in 0..hi {
        for x in 0..wi {
            if alpha(x, y)
                && (!alpha(x - 1, y) || !alpha(x + 1, y) || !alpha(x, y - 1) || !alpha(x, y + 1))
            {
                edge[(y as u32 * w + x as u32) as usize] = true;
            }
        }
    }
    let mut edge2 = edge.clone();
    for y in 0..hi {
        for x in 0..wi {
            let idx = (y as u32 * w + x as u32) as usize;
            if !edge[idx] && alpha(x, y) {
                let near = (x > 0 && edge[idx - 1])
                    || (x + 1 < wi && edge[idx + 1])
                    || (y > 0 && edge[idx - wu])
                    || (y + 1 < hi && edge[idx + wu]);
                if near {
                    edge2[idx] = true;
                }
            }
        }
    }
    for (i, e) in edge2.iter().enumerate() {
        if *e {
            let o = i * 4;
            out[o] = color[0];
            out[o + 1] = color[1];
            out[o + 2] = color[2];
            out[o + 3] = 255;
        }
    }
}

fn file_sig(path: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((meta.len(), modified))
}

fn dir_signature(dir: &Path) -> Vec<(String, bool, u64, u128)> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            let Ok(meta) = e.metadata() else {
                continue;
            };
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            out.push((
                p.to_string_lossy().to_string(),
                meta.is_dir(),
                meta.len(),
                modified,
            ));
        }
    }
    out.sort();
    out
}

fn fmt_dim(v: f32) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{}", v.round() as i64)
    } else {
        format!("{:.1}", v)
    }
}

fn fmt_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

fn is_drawable_tag(tag: &str) -> bool {
    matches!(
        tag,
        "path"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
            | "text"
            | "image"
            | "use"
            | "foreignObject"
    )
}

fn rebuild_visible(doc: &SvgDoc, collapsed: &HashSet<usize>) -> Vec<usize> {
    fn walk(doc: &SvgDoc, id: usize, collapsed: &HashSet<usize>, out: &mut Vec<usize>) {
        out.push(id);
        let obj = &doc.objects[id];
        if obj.children.is_empty() || collapsed.contains(&id) {
            return;
        }
        for &child in &obj.children {
            walk(doc, child, collapsed, out);
        }
    }
    let mut out = Vec::new();
    for (id, obj) in doc.objects.iter().enumerate() {
        if obj.parent.is_none() {
            walk(doc, id, collapsed, &mut out);
        }
    }
    out
}

fn editor_layer_px_size(abs: [f32; 4], vb: [f32; 4]) -> (u32, u32) {
    let vw = vb[2].abs().max(1e-6);
    let vh = vb[3].abs().max(1e-6);
    let aw = abs[2].abs().max(1e-6);
    let ah = abs[3].abs().max(1e-6);
    let fit = (aw / vw).min(ah / vh);
    let mut scale = (fit * 2.0).max(1e-4);
    let max_px = vw.max(vh) * scale;
    if max_px > 2048.0 {
        scale *= 2048.0 / max_px;
    }
    let pw = ((vw * scale).ceil() as u32).clamp(1, 2048);
    let ph = ((vh * scale).ceil() as u32).clamp(1, 2048);
    (pw, ph)
}

fn render_editor_fragment(
    parser: &render::Parser,
    body: &str,
    view_box: [f32; 4],
    pw: u32,
    ph: u32,
) -> Option<Arc<RenderImage>> {
    let [vx, vy, vw, vh] = view_box;
    let svg = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{vx} {vy} {vw} {vh}" width="{pw}" height="{ph}">{body}</svg>"#
    );
    let tree = (parser)(&svg).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    render::pixmap_to_render_image(pixmap)
}

fn compute_resized_rect_aspect(
    orig: [f32; 4],
    handle: EditorHandle,
    dx: f32,
    dy: f32,
    from_center: bool,
) -> [f32; 4] {
    if from_center {
        return compute_resized_rect(orig, handle, dx, dy, true);
    }
    let min_sz = 8.0_f32;
    let [ox, oy, ow, oh] = orig;
    let right = ox + ow;
    let bottom = oy + oh;
    let scale = match handle {
        EditorHandle::Se => ((dx - ox) / ow.max(1.0)).max((dy - oy) / oh.max(1.0)),
        EditorHandle::Sw => ((right - dx) / ow.max(1.0)).max((dy - oy) / oh.max(1.0)),
        EditorHandle::Ne => ((dx - ox) / ow.max(1.0)).max((bottom - dy) / oh.max(1.0)),
        EditorHandle::Nw => ((right - dx) / ow.max(1.0)).max((bottom - dy) / oh.max(1.0)),
        EditorHandle::E => (dx - ox) / ow.max(1.0),
        EditorHandle::W => (right - dx) / ow.max(1.0),
        EditorHandle::S => (dy - oy) / oh.max(1.0),
        EditorHandle::N => (bottom - dy) / oh.max(1.0),
    };
    let scale = scale
        .max(min_sz / ow.max(1.0))
        .max(min_sz / oh.max(1.0));
    let w = (ow * scale).max(min_sz);
    let h = (oh * scale).max(min_sz);
    match handle {
        EditorHandle::Se => [ox, oy, w, h],
        EditorHandle::Sw => [right - w, oy, w, h],
        EditorHandle::Ne => [ox, bottom - h, w, h],
        EditorHandle::Nw => [right - w, bottom - h, w, h],
        EditorHandle::E => [ox, oy + (oh - h) * 0.5, w, h],
        EditorHandle::W => [right - w, oy + (oh - h) * 0.5, w, h],
        EditorHandle::S => [ox + (ow - w) * 0.5, oy, w, h],
        EditorHandle::N => [ox + (ow - w) * 0.5, bottom - h, w, h],
    }
}

fn compute_resized_rect(
    orig: [f32; 4],
    handle: EditorHandle,
    dx: f32,
    dy: f32,
    from_center: bool,
) -> [f32; 4] {
    let min_sz = 8.0_f32;
    let [ox, oy, ow, oh] = orig;
    let right = ox + ow;
    let bottom = oy + oh;

    if from_center {
        let cx = ox + ow * 0.5;
        let cy = oy + oh * 0.5;
        let nw = ((dx - cx).abs() * 2.0).max(min_sz);
        let nh = ((dy - cy).abs() * 2.0).max(min_sz);
        let scale = match handle {
            EditorHandle::E | EditorHandle::W => nw / ow.max(1.0),
            EditorHandle::N | EditorHandle::S => nh / oh.max(1.0),
            _ => (nw / ow.max(1.0)).max(nh / oh.max(1.0)),
        };
        let scale = scale
            .max(min_sz / ow.max(1.0))
            .max(min_sz / oh.max(1.0));
        let w = (ow * scale).max(min_sz);
        let h = (oh * scale).max(min_sz);
        return [cx - w * 0.5, cy - h * 0.5, w, h];
    }

    match handle {
        EditorHandle::E => [ox, oy, (dx - ox).max(min_sz), oh],
        EditorHandle::W => {
            let nx = dx.min(right - min_sz);
            [nx, oy, (right - nx).max(min_sz), oh]
        }
        EditorHandle::S => [ox, oy, ow, (dy - oy).max(min_sz)],
        EditorHandle::N => {
            let ny = dy.min(bottom - min_sz);
            [ox, ny, ow, (bottom - ny).max(min_sz)]
        }
        EditorHandle::Se => {
            let w = (dx - ox).max(min_sz);
            let h = (dy - oy).max(min_sz);
            [ox, oy, w, h]
        }
        EditorHandle::Sw => {
            let w = (right - dx).max(min_sz);
            let h = (dy - oy).max(min_sz);
            [right - w, oy, w, h]
        }
        EditorHandle::Ne => {
            let w = (dx - ox).max(min_sz);
            let h = (bottom - dy).max(min_sz);
            [ox, bottom - h, w, h]
        }
        EditorHandle::Nw => {
            let w = (right - dx).max(min_sz);
            let h = (bottom - dy).max(min_sz);
            [right - w, bottom - h, w, h]
        }
    }
}
