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
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IndexPath, Sizable as _, TitleBar,
    VirtualListScrollHandle, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Bounds, ClickEvent, Context, CursorStyle, Entity, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, Pixels, Render, RenderImage,
    ScrollDelta, ScrollEvent, ScrollStrategy, Size, StatefulInteractiveElement as _, Styled,
    StyledImage as _, Subscription, Window, div, img, px, size,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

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
    editor_tree: Option<Arc<usvg::Tree>>,
    editor_tree_gen: u64,
    editor_gpu_ok: bool,
    editor_zoom: f32,
    editor_pan_x: f32,
    editor_pan_y: f32,
    editor_canvas_bounds: Option<Bounds<Pixels>>,
    editor_preview_image: Option<Arc<RenderImage>>,
    editor_preview_key: Option<PreviewKey>,
    editor_preview_in_flight: Option<PreviewKey>,
    editor_dragging: bool,
    editor_drag_last: Option<(f32, f32)>,
    editor_drag_undo_pushed: bool,
    editor_resizing: Option<(EditorHandle, [f32; 4], Vec<EditorItem>)>,
    editor_hover_item: Option<u64>,
    editor_expanded: HashSet<u64>,
    editor_layer_drag: Option<u64>,
    editor_layer_drag_undo_pushed: bool,
    editor_panning: bool,
    editor_pan_last: Option<(f32, f32)>,
    editor_png_scale: f32,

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
            cx.new(|cx| InputState::new(window, cx).placeholder("Tìm theo tên file..."));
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
            cx.new(|cx| InputState::new(window, cx).placeholder("Tên thư mục con..."));

        let store = AppStore::open();
        let shortcuts = ShortcutConfig::load(store.as_ref());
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
            editor_open: false,
            editor: EditorState::default(),
            editor_tree: None,
            editor_tree_gen: 0,
            editor_gpu_ok: false,
            editor_zoom: 1.0,
            editor_pan_x: 0.0,
            editor_pan_y: 0.0,
            editor_canvas_bounds: None,
            editor_preview_image: None,
            editor_preview_key: None,
            editor_preview_in_flight: None,
            editor_dragging: false,
            editor_drag_last: None,
            editor_drag_undo_pushed: false,
            editor_resizing: None,
            editor_hover_item: None,
            editor_expanded: HashSet::new(),
            editor_layer_drag: None,
            editor_layer_drag_undo_pushed: false,
            editor_panning: false,
            editor_pan_last: None,
            editor_png_scale: 2.0,
            scan_gen: 0,
            watch_gen: 0,
            scanning: false,
            pending_initial,
            status: String::from("Mở một thư mục để bắt đầu"),
            _subscriptions: vec![subscription, select_subscription],
        }
    }

    fn configure_gpu(&mut self, choice: gpu::RenderBackendChoice, cx: &mut Context<Self>) {
        self.render_choice = choice.clone();
        self.gpu_config_gen = self.gpu_config_gen.wrapping_add(1);
        let gen = self.gpu_config_gen;
        self.gpu_busy = true;
        self.status = String::from("Đang cấu hình renderer...");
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
                .child(div().text_sm().child("Đang khởi tạo renderer..."));
        } else if let Some(name) = &self.gpu_active {
            row = row.child(div().text_sm().child(format!("Đang dùng: GPU — {}", name)));
        } else if let Some(err) = &self.gpu_error {
            row = row.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(format!("Lỗi GPU: {}. Đang dùng CPU (resvg).", err)),
            );
        } else if matches!(self.render_choice, gpu::RenderBackendChoice::Cpu) {
            row = row.child(div().text_sm().child("Đang dùng: CPU (resvg)"));
        } else {
            row = row.child(
                div()
                    .text_sm()
                    .child("Đang dùng: CPU (resvg) — không phát hiện GPU phần cứng"),
            );
        }
        row.into_any_element()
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
                            .label("Quay lại")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.settings_open = false;
                                cx.notify();
                            })),
                    )
                    .child(div().text_lg().child("Cài đặt")),
            )
            .child(
                v_flex()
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
                                "Chọn nơi dựng preview và thumbnail. Tự động ưu tiên GPU rời → GPU tích hợp → CPU. Khi không có GPU hoặc GPU lỗi, app tự dùng CPU (resvg).",
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().child("Chế độ render"))
                            .child(
                                div().w(px(480.)).child(
                                    Select::new(&self.render_select)
                                        .placeholder("Chọn chế độ render"),
                                ),
                            ),
                    )
                    .child(self.render_gpu_status_line(cx))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Lựa chọn được lưu tự động; áp dụng cho preview và thumbnail file lớn."),
                    ),
            )
            .child(self.render_shortcuts_settings(cx))
            .into_any_element()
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
            .child(div().text_base().child("Phím tắt (Shortcuts)"))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("Nhấn vào nút phím tắt rồi bấm tổ hợp phím mới để thay đổi (Esc để hủy). Cấu hình được lưu tự động."),
            );

        for action in ShortcutAction::ALL {
            let capturing = self.capturing_shortcut == Some(action);
            let combo = if capturing {
                String::from("Nhấn phím mới...")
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
                                .label("Mặc định")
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
        self.status = format!("Đang quét {}...", dir.display());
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
                    "Đã mở {} ({} file, {} thư mục con)",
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
            self.status = String::from("Nhập tên thư mục con trước");
            cx.notify();
            return;
        }
        if name.contains('/') || name.contains('\\') || name == "." || name == ".." {
            self.status = String::from("Tên thư mục không hợp lệ");
            cx.notify();
            return;
        }
        let target = folder.join(&name);
        match std::fs::create_dir_all(&target) {
            Ok(_) => {
                self.status = format!("Đã tạo thư mục {}", target.display());
                self.start_scan(folder, cx);
            }
            Err(e) => {
                self.status = format!("Lỗi tạo thư mục: {}", e);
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
            title: String::from("Xoá mục đã chọn"),
            desc: format!(
                "Xoá {} mục đã chọn ({} file, {} thư mục)?\nCác thư mục sẽ bị xoá toàn bộ nội dung.",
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
            format!("Xoá thư mục {} và toàn bộ nội dung?", path.display())
        } else {
            format!("Xoá file {}?", path.display())
        };
        self.pending_delete = Some(PendingDelete {
            title: String::from("Xoá"),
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
            format!("Đã xoá {} mục", deleted)
        } else {
            format!("Đã xoá {} mục; lỗi: {}", deleted, errors.join("; "))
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
        self.status = format!("Đang tải {}...", name);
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
                        this.status = format!("Đã mở {} ({} đối tượng)", display_path, n);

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
                        this.status = format!("Lỗi: {}", e);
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
        self.status = String::from("Chưa mở file SVG nào");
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
                            (0, 0) => String::from("Hiển thị tất cả đối tượng"),
                            (h, 0) => format!("Đang ẩn {} đối tượng", h),
                            (0, d) => format!("Đang đánh dấu xóa mềm {} đối tượng", d),
                            (h, d) => format!("Đang ẩn {} · chờ xóa {} đối tượng", h, d),
                        };
                    }
                    Err(e) => {
                        this.status = format!("Lỗi cập nhật hiển thị: {}", e);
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
            desc: format!("Xóa {} đối tượng", removed_count),
        });
        self.apply_file_source_edit(
            path,
            new_src,
            format!("Đã xóa {} đối tượng khỏi file", removed_count),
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
        self.status = String::from("Đang cập nhật file SVG...");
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
                        this.status = format!("Lỗi cập nhật file: {}", e);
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
                self.status = String::from("Hoàn tác trong Editor");
            } else {
                self.status = String::from("Không có thao tác để hoàn tác");
            }
            cx.notify();
            return;
        }
        let Some(entry) = self.file_undo_stack.pop() else {
            self.status = String::from("Không có thao tác file để hoàn tác");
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
                    self.status = String::from("Đã hoàn tác đánh dấu xóa mềm");
                    cx.notify();
                }
            }
            FileHistoryEntry::FileContent {
                path, before, desc, ..
            } => {
                self.apply_file_source_edit(path, before, format!("Hoàn tác: {}", desc), cx);
            }
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if self.editor_open {
            if self.editor.redo() {
                self.sync_editor_tree(cx);
                self.status = String::from("Làm lại trong Editor");
            } else {
                self.status = String::from("Không có thao tác để làm lại");
            }
            cx.notify();
            return;
        }
        let Some(entry) = self.file_redo_stack.pop() else {
            self.status = String::from("Không có thao tác file để làm lại");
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
                    self.status = String::from("Đã làm lại đánh dấu xóa mềm");
                    cx.notify();
                }
            }
            FileHistoryEntry::FileContent {
                path, after, desc, ..
            } => {
                self.apply_file_source_edit(path, after, format!("Làm lại: {}", desc), cx);
            }
        }
    }

    fn copy_selected_objects(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let ids = self.export_ids();
        if ids.is_empty() {
            self.status = String::from("Chưa chọn đối tượng để copy");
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
                    this.status = String::from("Không copy được đối tượng đã chọn");
                } else {
                    let n = copied.len();
                    this.clipboard = copied;
                    this.status = format!(
                        "Đã copy {} đối tượng (nhấn {} để paste vào Editor)",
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
            self.status = String::from("Clipboard trống — hãy Copy đối tượng từ file SVG trước");
            cx.notify();
            return;
        }
        self.editor_open = true;
        self.settings_open = false;
        self.context_menu = None;
        self.left_menu = None;
        let pasted = self.editor.paste_items(&self.clipboard);
        self.sync_editor_tree(cx);
        self.status = format!("Đã paste {} đối tượng vào Editor", pasted.len());
        cx.notify();
    }

    fn sync_editor_tree(&mut self, cx: &mut Context<Self>) {
        let gen = self.editor.gen;
        if self.editor.items.is_empty() {
            self.editor_tree = None;
            self.editor_tree_gen = gen;
            self.editor_preview_image = None;
            self.editor_preview_key = None;
            return;
        }
        let svg_src = self.editor.to_svg_string();
        let parser = self.parser.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let tree = (parser)(&svg_src)?;
                    let gpu_ok = gpu::tree_supported(&tree);
                    Ok::<_, anyhow::Error>((tree, gpu_ok))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.editor.gen != gen {
                    return;
                }
                match res {
                    Ok((tree, gpu_ok)) => {
                        this.editor_tree = Some(Arc::new(tree));
                        this.editor_gpu_ok = gpu_ok;
                        this.editor_tree_gen = gen;
                        this.editor_preview_key = None;
                    }
                    Err(e) => {
                        this.status = format!("Lỗi dựng Editor SVG: {}", e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request_editor_preview(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.editor_open {
            return;
        }
        let Some(tree) = self.editor_tree.as_ref() else {
            return;
        };
        let Some(bounds) = self.editor_canvas_bounds else {
            return;
        };
        let bw = f32::from(bounds.size.width);
        let bh = f32::from(bounds.size.height);
        if bw < 4.0 || bh < 4.0 {
            return;
        }
        let cw = self.editor.canvas_w.max(1.0);
        let ch = self.editor.canvas_h.max(1.0);
        let fit = (bw / cw).min(bh / ch) * 0.90;
        let scale = (fit * self.editor_zoom).max(0.001);
        let sf = window.scale_factor();
        let s_dev = (scale * sf).max(0.001);
        let pw = ((bw * sf).ceil() as u32).max(1);
        let ph = ((bh * sf).ceil() as u32).max(1);
        let tx = (bw / 2.0 + self.editor_pan_x - (cw / 2.0) * scale) * sf;
        let ty = (bh / 2.0 + self.editor_pan_y - (ch / 2.0) * scale) * sf;
        let key = PreviewKey {
            path: PathBuf::from("__editor__"),
            bw: (bw * 10.0).round() as i32,
            bh: (bh * 10.0).round() as i32,
            zoom: (self.editor_zoom * 1000.0).round() as i32,
            pan_x: (self.editor_pan_x * 10.0).round() as i32,
            pan_y: (self.editor_pan_y * 10.0).round() as i32,
            sf: (sf * 1000.0).round() as i32,
            tree_gen: self.editor_tree_gen,
        };
        if self.editor_preview_key.as_ref() == Some(&key) {
            return;
        }
        if self.editor_preview_in_flight.is_some() {
            return;
        }

        let tree = tree.clone();
        let use_gpu = self.editor_gpu_ok;
        self.editor_preview_in_flight = Some(key.clone());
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
                if key2.tree_gen != this.editor_tree_gen {
                    this.editor_preview_in_flight = None;
                    cx.notify();
                    return;
                }
                this.editor_preview_in_flight = None;
                if let Some((img, _)) = result {
                    this.editor_preview_image = Some(img);
                    this.editor_preview_key = Some(key2);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn export_editor_svg(&mut self, cx: &mut Context<Self>) {
        if self.editor.items.is_empty() {
            self.status = String::from("Editor đang trống");
            cx.notify();
            return;
        }
        let svg_str = self.editor.to_svg_string();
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
                        this.status = format!("Đã xuất SVG -> {}", p.display());
                    }
                    Ok(None) => {}
                    Err(e) => {
                        this.status = format!("Lỗi xuất SVG: {}", e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn export_editor_png(&mut self, cx: &mut Context<Self>) {
        if self.editor.items.is_empty() {
            self.status = String::from("Editor đang trống");
            cx.notify();
            return;
        }
        let svg_str = self.editor.to_svg_string();
        let cw = self.editor.canvas_w;
        let ch = self.editor.canvas_h;
        let scale = self.editor_png_scale;
        let parser = self.parser.clone();
        let default_dir = self.folder.clone();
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
                    let tree = (parser)(&svg_str)?;
                    let max_dim = (cw.max(ch) * scale).clamp(64.0, 8192.0);
                    let pixmap = render::render_pixmap(&tree, scale, max_dim)
                        .ok_or_else(|| anyhow::anyhow!("Không thể rasterize PNG"))?;
                    pixmap
                        .save_png(&path)
                        .map_err(|e| anyhow::anyhow!("Lỗi lưu PNG: {}", e))?;
                    Ok(Some(path))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match out {
                    Ok(Some(p)) => {
                        this.status = format!("Đã xuất PNG ({}x) -> {}", scale, p.display());
                    }
                    Ok(None) => {}
                    Err(e) => {
                        this.status = format!("Lỗi xuất PNG: {}", e);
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
        {
            return;
        }

        match self.shortcuts.match_keystroke(&ev.keystroke) {
            Some(ShortcutAction::Copy) => {
                if !self.editor_open && !self.settings_open {
                    self.copy_selected_objects(cx);
                }
            }
            Some(ShortcutAction::Paste) => {
                if !self.settings_open {
                    self.paste_to_editor(cx);
                }
            }
            Some(ShortcutAction::SelectAll) => {
                if self.settings_open {
                    return;
                }
                if self.editor_open {
                    self.editor.selected = self.editor.items.iter().map(|i| i.id).collect();
                    self.editor.last_selected = self.editor.items.last().map(|i| i.id);
                    self.status = format!("Đã chọn tất cả {} đối tượng trong Editor", self.editor.selected.len());
                    cx.notify();
                } else if let Some(d) = &self.doc {
                    self.selected_objects = (0..d.objects.len())
                        .filter(|&id| !self.is_excluded(id))
                        .collect();
                    self.status = format!("Đã chọn tất cả {} đối tượng", self.selected_objects.len());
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
                        self.status = format!("Đã xóa {} đối tượng khỏi Editor", n);
                        cx.notify();
                    }
                } else if !self.selected_objects.is_empty() {
                    self.soft_delete_selected(cx);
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
                        this.status = String::from("Không dựng được preview");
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
        self.status = String::from("Đang chọn nơi lưu...");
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
                    this.status = String::from("Đã huỷ xuất");
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status = String::from("Đang xuất SVG gộp...");
                cx.notify();
            });
            let result = cx
                .background_spawn(async move {
                    let svg = doc
                        .combined_svg(&ids, parser.as_ref())
                        .ok_or_else(|| anyhow::anyhow!("Không tạo được SVG"))?;
                    std::fs::write(&out, svg)?;
                    Ok::<_, anyhow::Error>(out)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(out) => format!("Đã xuất {}", out.display()),
                    Err(e) => format!("Lỗi: {}", e),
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
        self.status = String::from("Đang chọn thư mục lưu...");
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
                    this.status = String::from("Đã huỷ xuất");
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status = format!("Đang xuất {} file...", ids.len());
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
                    (written, Some(e)) => format!("Đã xuất {} file (lỗi: {})", written, e),
                    (written, None) => format!("Đã xuất {} file", written),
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
        self.status = String::from("Đang chọn nơi lưu...");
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
                    this.status = String::from("Đã huỷ xuất");
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status = String::from("Đang xuất đối tượng...");
                cx.notify();
            });
            let result = cx
                .background_spawn(async move {
                    let svg = doc
                        .single_object_svg(id, parser.as_ref())
                        .ok_or_else(|| anyhow::anyhow!("Không tạo được SVG"))?;
                    std::fs::write(&out, svg)?;
                    Ok::<_, anyhow::Error>(out)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(out) => format!("Đã xuất {}", out.display()),
                    Err(e) => format!("Lỗi: {}", e),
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
        self.status = String::from("Đang chọn nơi lưu...");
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
                    this.status = String::from("Đã huỷ gộp");
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status = format!("Đang gộp {} file...", paths.len());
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
                        anyhow::bail!("Không đọc được file nào để gộp");
                    }
                    let n = docs.len();
                    crate::export::merge_docs(&docs, &out)?;
                    Ok::<_, anyhow::Error>((n, out))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok((n, out)) => format!("Đã gộp {} file -> {}", n, out.display()),
                    Err(e) => format!("Lỗi: {}", e),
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
            .unwrap_or_else(|| String::from("Chưa chọn thư mục"));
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
                    .label("Mở thư mục")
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
            .child(
                Button::new("undo-btn")
                    .ghost()
                    .label("Undo")
                    .tooltip(format!("Hoàn tác ({})", self.shortcuts.get(ShortcutAction::Undo)))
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
                    .tooltip(format!("Làm lại ({})", self.shortcuts.get(ShortcutAction::Redo)))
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
                    .label(format!("Gộp {} file", merge_n))
                    .disabled(merge_n == 0)
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                        this.merge_checked_files(cx);
                    })),
            )
            .child(
                Button::new("open-settings")
                    .ghost()
                    .icon(IconName::Settings)
                    .label("Cài đặt")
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
                    .accessibility_label("Chọn file")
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
                    .child(div().text_base().child("Thư viện SVG"))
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
                                        "Bỏ chọn tất cả"
                                    } else {
                                        "Chọn tất cả"
                                    })
                                    .accessibility_label("Chọn tất cả")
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
                                    .tooltip(format!("Xoá {} mục đã chọn", selected_total))
                                    .accessibility_label("Xoá mục đã chọn")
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
                            .label("Tạo")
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
                                .accessibility_label(format!("Chọn thư mục {}", name))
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
                    format!("{} file • {} đã chọn", count, selected_total)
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
                if this.panning {
                    if let Some((lx, ly)) = this.pan_last {
                        this.pan_x += local.0 - lx;
                        this.pan_y += local.1 - ly;
                        this.pan_last = Some(local);
                        cx.notify();
                    }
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
                            .child(format!("Đang tải {}...", name)),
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
                                .child("Đang dựng preview..."),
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
                                .child("Đang dựng preview..."),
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
                        .child("Không dựng được preview"),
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
                    .child("Chọn một file SVG ở cột bên trái để xem trước"),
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
                    .child("Cuộn: zoom theo trỏ • Giữ chuột giữa: kéo • Kéo trái: chọn vùng • Chuột phải: xuất"),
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
            format!("[xóa] {} [{}]", label, tag)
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
                "Hiện đối tượng"
            } else {
                "Ẩn đối tượng"
            })
            .accessibility_label(if hidden_effective {
                "Hiện đối tượng"
            } else {
                "Ẩn đối tượng"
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
                "Khôi phục đối tượng"
            } else {
                "Xóa mềm đối tượng"
            })
            .accessibility_label(if soft_deleted_effective {
                "Khôi phục đối tượng"
            } else {
                "Xóa mềm đối tượng"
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
                    .accessibility_label(format!("Chọn {}", text))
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
            .child(div().text_sm().child("Đối tượng"));

        if self.doc.is_none() {
            let loading = self.doc_loading.is_some();
            col = col
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(if loading {
                            "Đang tải file..."
                        } else {
                            "Chưa mở file SVG nào"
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
                                    "{} đối tượng · {} hiển thị · {} chọn · {} chờ xóa",
                                    count, visible_count, selected_count, soft_del_count
                                )
                            } else {
                                format!(
                                    "{} đối tượng · {} hiển thị · {} chọn",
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
                            .tooltip("Chọn tất cả")
                            .accessibility_label("Chọn tất cả")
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
                            .tooltip("Bỏ chọn")
                            .accessibility_label("Bỏ chọn")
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
                            .tooltip("Thu gọn tất cả")
                            .accessibility_label("Thu gọn tất cả")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.collapse_all_nodes(cx);
                            })),
                    )
                    .child(
                        Button::new("expand-all")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronsUpDown)
                            .tooltip("Mở rộng tất cả")
                            .accessibility_label("Mở rộng tất cả")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.expand_all_nodes(cx);
                            })),
                    )
                    .child(
                        Button::new("export-combined")
                            .small()
                            .primary()
                            .icon(IconName::Layers)
                            .tooltip("Xuất gộp đối tượng đã chọn")
                            .accessibility_label("Xuất gộp")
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
                            .tooltip("Tách đối tượng đã chọn thành file riêng")
                            .accessibility_label("Tách file riêng")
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
                            .tooltip("Đánh dấu xóa mềm các đối tượng đã chọn")
                            .accessibility_label("Xóa mềm đối tượng đã chọn")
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
                                format!("Xóa ({})", soft_del_count)
                            } else {
                                String::from("Xóa")
                            })
                            .tooltip("Xóa vĩnh viễn các đối tượng đã đánh dấu khỏi file SVG")
                            .accessibility_label("Xóa khỏi file")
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
                            this.editor_drag_undo_pushed = false;
                        }
                    } else if !add {
                        this.editor.selected.clear();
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
                if let Some((handle, orig, snapshot)) = this.editor_resizing.clone() {
                    let target = compute_resized_rect(orig, handle, dx, dy);
                    this.editor.apply_resize_from_snapshot(&snapshot, orig, target);
                    this.sync_editor_tree(cx);
                    cx.notify();
                    return;
                }
                if this.editor_dragging {
                    if let Some(last) = this.editor_drag_last {
                        let mx = dx - last.0;
                        let my = dy - last.1;
                        if mx.abs() > 1e-3 || my.abs() > 1e-3 {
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
                    if this.editor_dragging || this.editor_resizing.is_some() {
                        this.editor_dragging = false;
                        this.editor_drag_last = None;
                        this.editor_drag_undo_pushed = false;
                        this.editor_resizing = None;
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

            area = area.child(
                div()
                    .absolute()
                    .left(px(art_x))
                    .top(px(art_y))
                    .w(px(art_w))
                    .h(px(art_h))
                    .bg(gpui_kit::white())
                    .border_1()
                    .border_color(border),
            );

            if let Some(image) = self.editor_preview_image.clone() {
                let (mut img_left, mut img_top, mut img_w, mut img_h) =
                    (0.0_f32, 0.0_f32, bw, bh);
                if let Some(pk) = self.editor_preview_key.as_ref() {
                    let bw_old = (pk.bw as f32) / 10.0;
                    let bh_old = (pk.bh as f32) / 10.0;
                    let zoom_old = (pk.zoom as f32) / 1000.0;
                    let pan_x_old = (pk.pan_x as f32) / 10.0;
                    let pan_y_old = (pk.pan_y as f32) / 10.0;
                    let cw = self.editor.canvas_w.max(1.0);
                    let ch = self.editor.canvas_h.max(1.0);
                    let fit_old = (bw_old / cw).min(bh_old / ch) * 0.90;
                    let scale_old = (fit_old * zoom_old).max(0.001);
                    let ratio = scale / scale_old;
                    let l = (bw / 2.0 + self.editor_pan_x) - (bw_old / 2.0 + pan_x_old) * ratio;
                    let t = (bh / 2.0 + self.editor_pan_y) - (bh_old / 2.0 + pan_y_old) * ratio;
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
                area = area.child(
                    img(image)
                        .absolute()
                        .left(px(img_left))
                        .top(px(img_top))
                        .w(px(img_w))
                        .h(px(img_h))
                        .object_fit(ObjectFit::Fill),
                );
            }

            if let Some(sel_bounds) = self.editor.selection_bounds() {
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
                                    if let Some(orig) = this.editor.selection_bounds() {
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
                                    "Editor trống — Chọn đối tượng ở file SVG ({}), Copy ({}) rồi Paste ({}) vào đây",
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
                        "Editor {}×{} px • {} đối tượng • zoom {:.0}%",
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
                    .child("Kéo đối tượng để di chuyển • Shift+Click chọn nhiều • Cuộn: zoom • Chuột giữa: kéo"),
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
            .child(div().text_sm().child("Editor — Lớp & Xuất file"))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(format!(
                        "{} đối tượng · {} đã chọn · Canvas {}×{}",
                        self.editor.items.len(),
                        self.editor.selected.len(),
                        self.editor.canvas_w,
                        self.editor.canvas_h
                    )),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("ed-paste")
                            .small()
                            .primary()
                            .icon(IconName::ClipboardPaste)
                            .tooltip(format!("Paste từ clipboard ({})", self.shortcuts.get(ShortcutAction::Paste)))
                            .accessibility_label("Paste")
                            .disabled(!has_clip)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.paste_to_editor(cx);
                            })),
                    )
                    .child(
                        Button::new("ed-up")
                            .small()
                            .outline()
                            .icon(IconName::ArrowUp)
                            .tooltip("Đưa lên trên 1 lớp")
                            .accessibility_label("Đưa lên")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor.bring_selected_forward();
                                this.sync_editor_tree(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-down")
                            .small()
                            .outline()
                            .icon(IconName::ArrowDown)
                            .tooltip("Đưa xuống dưới 1 lớp")
                            .accessibility_label("Đưa xuống")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor.send_selected_backward();
                                this.sync_editor_tree(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-fit-sel")
                            .small()
                            .outline()
                            .icon(IconName::Minimize2)
                            .tooltip("Thu gọn/căn giữa đối tượng đang chọn vào vừa khung Canvas")
                            .accessibility_label("Vừa Canvas")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                if this.editor.fit_selected_to_canvas() {
                                    this.sync_editor_tree(cx);
                                    this.status = String::from("Đã thu vừa đối tượng vào Canvas");
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-ungroup")
                            .small()
                            .outline()
                            .icon(IconName::Scissors)
                            .tooltip("Tách nhóm đang chọn thành các lớp con độc lập để xếp trước/sau")
                            .accessibility_label("Tách lớp")
                            .disabled(self.editor.selected.len() != 1)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                if let Some(&sel_id) = this.editor.selected.iter().next() {
                                    let parser = this.parser.clone();
                                    if let Some(ids) = this.editor.ungroup_item(sel_id, parser.as_ref()) {
                                        this.sync_editor_tree(cx);
                                        this.status = format!("Đã tách thành {} lớp riêng", ids.len());
                                    } else {
                                        this.status = String::from("Lớp này không có nhóm con để tách");
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("ed-del")
                            .small()
                            .danger()
                            .icon(IconName::Trash)
                            .tooltip("Xóa đối tượng đã chọn khỏi Editor")
                            .disabled(!has_sel)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                let n = this.editor.delete_selected();
                                if n > 0 {
                                    this.sync_editor_tree(cx);
                                    this.status = format!("Đã xóa {} đối tượng khỏi Editor", n);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(div().text_xs().text_color(muted).child("Canvas:"))
                    .child(
                        Button::new("ed-size-800")
                            .xsmall()
                            .outline()
                            .label("800×600")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor.canvas_w = 800.0;
                                this.editor.canvas_h = 600.0;
                                this.editor_preview_key = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-size-1200")
                            .xsmall()
                            .outline()
                            .label("1200×800")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor.canvas_w = 1200.0;
                                this.editor.canvas_h = 800.0;
                                this.editor_preview_key = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-size-1920")
                            .xsmall()
                            .outline()
                            .label("1920×1080")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor.canvas_w = 1920.0;
                                this.editor.canvas_h = 1080.0;
                                this.editor_preview_key = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ed-size-fit")
                            .xsmall()
                            .outline()
                            .label("Khớp nội dung")
                            .disabled(!has_items)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor.fit_canvas_to_items();
                                this.sync_editor_tree(cx);
                                this.status = format!(
                                    "Đã chỉnh Canvas khớp nội dung ({}×{})",
                                    this.editor.canvas_w, this.editor.canvas_h
                                );
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("ed-export-svg")
                            .small()
                            .primary()
                            .icon(IconName::Download)
                            .label("Xuất SVG")
                            .disabled(!has_items)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.export_editor_svg(cx);
                            })),
                    )
                    .child(
                        Button::new("ed-export-png")
                            .small()
                            .outline()
                            .icon(IconName::Image)
                            .label(format!("Xuất PNG ({}x)", self.editor_png_scale))
                            .disabled(!has_items)
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.export_editor_png(cx);
                            })),
                    )
                    .child(
                        Button::new("ed-png-scale")
                            .small()
                            .ghost()
                            .label("Đổi tỉ lệ PNG")
                            .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                                this.editor_png_scale = match this.editor_png_scale as i32 {
                                    1 => 2.0,
                                    2 => 4.0,
                                    _ => 1.0,
                                };
                                cx.notify();
                            })),
                    ),
            );

        let mut layers = v_flex()
            .id("editor-layers")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .gap_1()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _w, cx| {
                    if this.editor_layer_drag.is_some() {
                        this.editor_layer_drag = None;
                        this.editor_layer_drag_undo_pushed = false;
                        cx.notify();
                    }
                }),
            );
        let item_count = self.editor.items.len();
        for rev_pos in 0..item_count {
            let item_idx = item_count - 1 - rev_pos;
            let item = &self.editor.items[item_idx];
            let item_id = item.id;
            let selected = self.editor.selected.contains(&item_id);
            let is_dragging_this = self.editor_layer_drag == Some(item_id);
            let has_subs = !item.sub_nodes.is_empty();
            let expanded = self.editor_expanded.contains(&item_id);
            let label = format!(
                "{} ({:.0},{:.0} · {:.0}×{:.0})",
                item.name, item.x, item.y, item.w, item.h
            );
            let sub_nodes = if expanded {
                item.sub_nodes.clone()
            } else {
                Vec::new()
            };

            let toggle_el: AnyElement = if has_subs {
                Button::new(("ed-layer-exp", item_id))
                    .ghost()
                    .xsmall()
                    .icon(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                        if !this.editor_expanded.remove(&item_id) {
                            this.editor_expanded.insert(item_id);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                div().w(px(20.)).into_any_element()
            };

            layers = layers.child(
                h_flex()
                    .id(("ed-layer-row", item_id))
                    .w_full()
                    .h(px(26.))
                    .px_1()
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                            this.editor_layer_drag = Some(item_id);
                            this.editor_layer_drag_undo_pushed = false;
                            let ctrl = ev.modifiers.control || ev.modifiers.platform;
                            let shift = ev.modifiers.shift;
                            if shift {
                                if let Some(anchor) = this.editor.last_selected {
                                    let pos_a = this.editor.items.iter().position(|x| x.id == anchor);
                                    let pos_b = this.editor.items.iter().position(|x| x.id == item_id);
                                    if let (Some(a), Some(b)) = (pos_a, pos_b) {
                                        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                                        if !ctrl {
                                            this.editor.selected.clear();
                                        }
                                        for it in &this.editor.items[lo..=hi] {
                                            this.editor.selected.insert(it.id);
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
                    .on_mouse_move(cx.listener(move |this, _ev: &MouseMoveEvent, _w, cx| {
                        let Some(drag_id) = this.editor_layer_drag else {
                            return;
                        };
                        if drag_id == item_id {
                            return;
                        }
                        if !this.editor_layer_drag_undo_pushed {
                            this.editor.push_undo();
                            this.editor_layer_drag_undo_pushed = true;
                        }
                        if this.editor.move_item_to_index(drag_id, item_idx) {
                            this.sync_editor_tree(cx);
                            cx.notify();
                        }
                    }))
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
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(label)),
            );

            for (sub_i, sub) in sub_nodes.into_iter().enumerate() {
                let sub_obj_id = sub.obj_id;
                layers = layers.child(
                    h_flex()
                        .id(("ed-sub-node", item_id * 1000 + sub_i as u64))
                        .w_full()
                        .h(px(22.))
                        .pl(px(sub.depth as f32 * 12.0 + 14.0))
                        .pr_2()
                        .items_center()
                        .rounded(cx.theme().radius)
                        .hover(|s| s.bg(cx.theme().secondary))
                        .on_mouse_move(cx.listener(move |this, _ev: &MouseMoveEvent, _w, cx| {
                            let Some(drag_id) = this.editor_layer_drag else {
                                return;
                            };
                            if drag_id == item_id {
                                return;
                            }
                            if !this.editor_layer_drag_undo_pushed {
                                this.editor.push_undo();
                                this.editor_layer_drag_undo_pushed = true;
                            }
                            let parser = this.parser.clone();
                            if let Some(target_idx) =
                                this.editor
                                    .ungroup_item_at_subnode(item_id, sub_obj_id, parser.as_ref())
                            {
                                this.editor.move_item_to_index(drag_id, target_idx);
                                this.sync_editor_tree(cx);
                                cx.notify();
                            }
                        }))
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
                                .child(format!("{} [{}]", sub.label, sub.tag)),
                        ),
                );
            }
        }

        col.child(layers).into_any_element()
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
            .child(
                Button::new("ctx-copy-obj")
                    .ghost()
                    .small()
                    .w_full()
                    .icon(IconName::Layers)
                    .label(format!(
                        "Copy đối tượng ({})",
                        self.shortcuts.get(ShortcutAction::Copy)
                    ))
                    .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                        this.context_menu = None;
                        if !this.selected_objects.contains(&object) {
                            this.selected_objects.clear();
                            this.selected_objects.insert(object);
                        }
                        this.copy_selected_objects(cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("ctx-export-one")
                    .ghost()
                    .small()
                    .w_full()
                    .icon(IconName::Download)
                    .label("Xuất đối tượng thành SVG...")
                    .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                        this.context_menu = None;
                        this.export_single_object(object, cx);
                        cx.notify();
                    })),
            );
        if selected_count > 1 {
            menu_el = menu_el
                .child(
                    Button::new("ctx-export-selected")
                        .ghost()
                        .small()
                        .w_full()
                        .icon(IconName::Layers)
                        .label(format!(
                            "Xuất {} đối tượng đã chọn (gộp)...",
                            selected_count
                        ))
                        .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                            this.context_menu = None;
                            this.export_combined(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("ctx-split-selected")
                        .ghost()
                        .small()
                        .w_full()
                        .icon(IconName::Scissors)
                        .label(format!("Tách {} đối tượng đã chọn...", selected_count))
                        .on_click(cx.listener(|this, _ev: &ClickEvent, _w, cx| {
                            this.context_menu = None;
                            this.export_split(cx);
                            cx.notify();
                        })),
                );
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
            menu_el = menu_el.child(
                Button::new("left-open-folder")
                    .ghost()
                    .small()
                    .w_full()
                    .icon(IconName::FolderOpen)
                    .label("Mở thư mục")
                    .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                        this.left_menu = None;
                        this.open_folder(open_path.clone(), cx);
                        cx.notify();
                    })),
            );
        } else {
            let open_path = path.clone();
            menu_el = menu_el.child(
                Button::new("left-open-file")
                    .ghost()
                    .small()
                    .w_full()
                    .icon(IconName::Eye)
                    .label("Mở file")
                    .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                        this.left_menu = None;
                        this.open_file(open_path.clone(), cx);
                        cx.notify();
                    })),
            );
        }
        menu_el = menu_el.child(
            Button::new("left-delete")
                .ghost()
                .small()
                .w_full()
                .icon(IconName::Trash)
                .label(if is_dir {
                    "Xoá thư mục"
                } else {
                    "Xoá file"
                })
                .on_click(cx.listener(move |this, _ev: &ClickEvent, _w, cx| {
                    this.left_menu = None;
                    this.confirm_delete_entry(path.clone(), is_dir, cx);
                    cx.notify();
                })),
        );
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
                            .label("Huỷ")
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
                            .label("Xoá")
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
            Some(d) => format!("{} đối tượng", d.objects.len()),
            None => String::new(),
        };
        let busy = self.doc_loading.is_some()
            || self.scanning
            || self.preview_in_flight.is_some()
            || self.gpu_busy;
        let gpu_label = if self.gpu_busy {
            String::from("Đang cấu hình renderer...")
        } else if let Some(name) = &self.gpu_active {
            format!("GPU: {}", name)
        } else if matches!(self.render_choice, gpu::RenderBackendChoice::Cpu) {
            String::from("CPU (resvg)")
        } else if self.gpu_error.is_some() {
            String::from("CPU (GPU lỗi)")
        } else {
            String::from("CPU (không có GPU)")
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
        self.request_editor_preview(window, cx);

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
        root
    }
}

const AUTO_RENDER_LABEL: &str = "Tự động (ưu tiên GPU)";
const CPU_RENDER_LABEL: &str = "CPU (resvg) — luôn khả dụng";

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

fn compute_resized_rect(orig: [f32; 4], handle: EditorHandle, dx: f32, dy: f32) -> [f32; 4] {
    let min_sz = 8.0_f32;
    let [ox, oy, ow, oh] = orig;
    let right = ox + ow;
    let bottom = oy + oh;
    let aspect = (ow / oh.max(1.0)).max(0.01);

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
            let nw = (dx - ox).max(min_sz);
            let nh = (dy - oy).max(min_sz);
            let scale = (nw / ow.max(1.0)).max(nh / oh.max(1.0));
            let w = (ow * scale).max(min_sz);
            let h = (w / aspect).max(min_sz);
            [ox, oy, w, h]
        }
        EditorHandle::Sw => {
            let nw = (right - dx).max(min_sz);
            let nh = (dy - oy).max(min_sz);
            let scale = (nw / ow.max(1.0)).max(nh / oh.max(1.0));
            let w = (ow * scale).max(min_sz);
            let h = (w / aspect).max(min_sz);
            [right - w, oy, w, h]
        }
        EditorHandle::Ne => {
            let nw = (dx - ox).max(min_sz);
            let nh = (bottom - dy).max(min_sz);
            let scale = (nw / ow.max(1.0)).max(nh / oh.max(1.0));
            let w = (ow * scale).max(min_sz);
            let h = (w / aspect).max(min_sz);
            [ox, bottom - h, w, h]
        }
        EditorHandle::Nw => {
            let nw = (right - dx).max(min_sz);
            let nh = (bottom - dy).max(min_sz);
            let scale = (nw / ow.max(1.0)).max(nh / oh.max(1.0));
            let w = (ow * scale).max(min_sz);
            let h = (w / aspect).max(min_sz);
            [right - w, bottom - h, w, h]
        }
    }
}
