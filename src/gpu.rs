use crate::render;
use std::sync::{Arc, Mutex, OnceLock, Weak};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderBackendChoice {
    Auto,
    Cpu,
    Adapter { name: String, backend: String },
}

#[derive(Clone, Debug)]
pub struct GpuAdapterChoice {
    pub name: String,
    pub backend: String,
    pub device_type: &'static str,
}

pub struct GpuReport {
    pub adapters: Vec<GpuAdapterChoice>,
    pub active: Option<String>,
    pub error: Option<String>,
}

struct CachedScene {
    tree_ptr: usize,
    tree_weak: Weak<usvg::Tree>,
    scene: Arc<vello::Scene>,
}

struct GpuState {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Mutex<vello::Renderer>,
    scene_cache: Mutex<Option<CachedScene>>,
    adapter_name: String,
}

struct GpuRuntime {
    adapters: Vec<wgpu::Adapter>,
    choices: Vec<GpuAdapterChoice>,
    state: Option<Arc<GpuState>>,
    active: Option<String>,
    last_error: Option<String>,
    desired_gen: u64,
}

static GPU_RT: OnceLock<Mutex<GpuRuntime>> = OnceLock::new();

fn runtime() -> &'static Mutex<GpuRuntime> {
    GPU_RT.get_or_init(|| {
        Mutex::new(GpuRuntime {
            adapters: Vec::new(),
            choices: Vec::new(),
            state: None,
            active: None,
            last_error: None,
            desired_gen: 0,
        })
    })
}

fn device_type_label(dt: wgpu::DeviceType) -> &'static str {
    match dt {
        wgpu::DeviceType::DiscreteGpu => "Discrete GPU",
        wgpu::DeviceType::IntegratedGpu => "Integrated GPU",
        wgpu::DeviceType::VirtualGpu => "Virtual GPU",
        wgpu::DeviceType::Cpu => "CPU/software",
        wgpu::DeviceType::Other => "Other",
    }
}

fn device_priority(dt: wgpu::DeviceType) -> u8 {
    match dt {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        _ => 3,
    }
}

fn backend_priority(backend: wgpu::Backend) -> u8 {
    match backend {
        wgpu::Backend::Metal => 0,
        wgpu::Backend::Vulkan => 1,
        wgpu::Backend::Dx12 => 2,
        wgpu::Backend::Gl => 3,
        _ => 4,
    }
}

/// Enumerate available hardware GPU adapters, try to build the selected backend,
/// and install it as the active renderer. Runs on a background thread.
pub fn configure(choice: RenderBackendChoice) -> GpuReport {
    let instance = wgpu::Instance::default();
    let enumerated = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    let mut adapters = Vec::new();
    let mut choices = Vec::new();
    for adapter in enumerated {
        let info = adapter.get_info();
        if info.device_type == wgpu::DeviceType::Cpu {
            continue;
        }
        choices.push(GpuAdapterChoice {
            name: info.name.clone(),
            backend: info.backend.to_string(),
            device_type: device_type_label(info.device_type),
        });
        adapters.push(adapter);
    }

    let gen = {
        let mut rt = runtime().lock().unwrap_or_else(|e| e.into_inner());
        rt.desired_gen = rt.desired_gen.wrapping_add(1);
        rt.adapters = adapters.clone();
        rt.choices = choices.clone();
        rt.desired_gen
    };

    let mut candidates: Vec<wgpu::Adapter> = Vec::new();
    match &choice {
        RenderBackendChoice::Cpu => {}
        RenderBackendChoice::Auto => {
            let mut ranked: Vec<(u8, u8, wgpu::Adapter)> = adapters
                .iter()
                .cloned()
                .map(|a| {
                    let info = a.get_info();
                    (
                        device_priority(info.device_type),
                        backend_priority(info.backend),
                        a,
                    )
                })
                .collect();
            ranked.sort_by_key(|(dp, bp, _)| (*dp, *bp));
            candidates = ranked.into_iter().map(|(_, _, a)| a).collect();
        }
        RenderBackendChoice::Adapter { name, backend } => {
            if let Some(a) = adapters.iter().find(|a| {
                let info = a.get_info();
                &info.name == name && &info.backend.to_string() == backend
            }) {
                candidates.push(a.clone());
            }
        }
    }

    let mut new_state: Option<Arc<GpuState>> = None;
    let mut active: Option<String> = None;
    let mut error: Option<String> = None;
    for adapter in candidates {
        let info = adapter.get_info();
        match pollster::block_on(GpuState::from_adapter(adapter)) {
            Ok(state) => {
                active = Some(state.adapter_name.clone());
                new_state = Some(Arc::new(state));
                error = None;
                break;
            }
            Err(e) => {
                error = Some(format!("{} ({}): {}", info.name, info.backend, e));
            }
        }
    }
    if matches!(choice, RenderBackendChoice::Adapter { .. })
        && new_state.is_none()
        && error.is_none()
    {
        error = Some(String::from("Selected GPU not found"));
    }

    let (installed_active, installed_error) = {
        let mut rt = runtime().lock().unwrap_or_else(|e| e.into_inner());
        if rt.desired_gen == gen {
            rt.state = new_state;
            rt.active = active;
            rt.last_error = error;
        }
        (rt.active.clone(), rt.last_error.clone())
    };

    GpuReport {
        adapters: choices,
        active: installed_active,
        error: installed_error,
    }
}

/// Render a full SVG image (scaled to fit `max_dim`) with the active GPU backend.
pub fn render_svg(
    tree: &usvg::Tree,
    scale: f32,
    max_dim: f32,
) -> Option<(Arc<gpui_kit::RenderImage>, [u32; 2])> {
    let state = {
        let rt = runtime().lock().ok()?;
        rt.state.clone()
    }?;
    state.render_to_image(tree, scale, max_dim)
}

/// Render a viewport of the SVG with the active GPU backend. `scale` maps user
/// units to device pixels and `(tx, ty)` is the translation in device pixels.
pub fn render_svg_view(
    tree: &Arc<usvg::Tree>,
    target_w: u32,
    target_h: u32,
    scale: f32,
    tx: f32,
    ty: f32,
) -> Option<(Arc<gpui_kit::RenderImage>, [u32; 2])> {
    let state = {
        let rt = runtime().lock().ok()?;
        rt.state.clone()
    }?;
    let base_scene = state.get_or_build_scene(tree);
    state.render_view_with_scene(tree, &base_scene, target_w, target_h, scale, tx, ty)
}

pub fn choice_to_str(choice: &RenderBackendChoice) -> String {
    match choice {
        RenderBackendChoice::Auto => String::from("auto"),
        RenderBackendChoice::Cpu => String::from("cpu"),
        RenderBackendChoice::Adapter { name, backend } => {
            format!("adapter\t{}\t{}", name, backend)
        }
    }
}

pub fn choice_from_str(value: &str) -> RenderBackendChoice {
    let mut parts = value.split('\t');
    match parts.next() {
        Some("cpu") => RenderBackendChoice::Cpu,
        Some("adapter") => {
            let name = parts.next().unwrap_or("").to_string();
            let backend = parts.next().unwrap_or("").to_string();
            if name.is_empty() {
                RenderBackendChoice::Auto
            } else {
                RenderBackendChoice::Adapter { name, backend }
            }
        }
        _ => RenderBackendChoice::Auto,
    }
}

impl GpuState {
    async fn from_adapter(adapter: wgpu::Adapter) -> anyhow::Result<Self> {
        let info = adapter.get_info();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("svg-studio-vello"),
                ..Default::default()
            })
            .await?;
        device.on_uncaptured_error(Arc::new(|err| {
            eprintln!("[wgpu] uncaptured error: {err}");
        }));
        let options = vello::RendererOptions {
            antialiasing_support: vello::AaSupport::area_only(),
            ..Default::default()
        };
        let renderer = vello::Renderer::new(&device, options)?;
        Ok(Self {
            device,
            queue,
            renderer: Mutex::new(renderer),
            scene_cache: Mutex::new(None),
            adapter_name: format!("{} ({})", info.name, info.backend),
        })
    }

    fn get_or_build_scene(&self, tree: &Arc<usvg::Tree>) -> Arc<vello::Scene> {
        let ptr = Arc::as_ptr(tree) as usize;
        if let Ok(guard) = self.scene_cache.lock() {
            if let Some(cached) = guard.as_ref() {
                if cached.tree_ptr == ptr && cached.tree_weak.strong_count() > 0 {
                    return cached.scene.clone();
                }
            }
        }
        let mut scene = vello::Scene::new();
        render_group(&mut scene, tree.root(), vello_svg::kurbo::Affine::IDENTITY);
        let scene = Arc::new(scene);
        if let Ok(mut guard) = self.scene_cache.lock() {
            *guard = Some(CachedScene {
                tree_ptr: ptr,
                tree_weak: Arc::downgrade(tree),
                scene: scene.clone(),
            });
        }
        scene
    }

    fn render_to_image(
        &self,
        tree: &usvg::Tree,
        scale: f32,
        max_dim: f32,
    ) -> Option<(Arc<gpui_kit::RenderImage>, [u32; 2])> {
        let sz = tree.size();
        let w = sz.width();
        let h = sz.height();
        if !(w > 0.0 && h > 0.0) {
            return None;
        }

        let mut s = scale.max(0.001);
        let max_px = w.max(h) * s;
        if max_px > max_dim {
            s *= max_dim / max_px;
        }
        let pw = (w * s).ceil().max(1.0) as u32;
        let ph = (h * s).ceil().max(1.0) as u32;
        if pw == 0 || ph == 0 || pw > 8192 || ph > 8192 {
            return None;
        }
        let mut base_scene = vello::Scene::new();
        render_group(&mut base_scene, tree.root(), vello_svg::kurbo::Affine::IDENTITY);
        self.render_view_with_scene(tree, &base_scene, pw, ph, s, 0.0, 0.0)
    }

    fn render_view_with_scene(
        &self,
        tree: &usvg::Tree,
        base_scene: &vello::Scene,
        pw: u32,
        ph: u32,
        scale: f32,
        tx: f32,
        ty: f32,
    ) -> Option<(Arc<gpui_kit::RenderImage>, [u32; 2])> {
        if pw == 0 || ph == 0 || pw > 8192 || ph > 8192 {
            return None;
        }

        // Vello silently drops paths when a single target exceeds an internal
        // fixed buffer budget that depends on scene complexity. Rendering in
        // small tiles keeps every target well within bounds; if a tile still
        // comes back blank even though the SVG content overlaps it, that tile
        // is re-rendered on CPU so zooming never shows transparent holes.
        let mut pixels: Vec<u8> = vec![0; (pw as usize) * (ph as usize) * 4];
        let content_bounds = render::tree_bbox(tree).map(|b| {
            (
                b[0] * scale + tx,
                b[1] * scale + ty,
                (b[0] + b[2]) * scale + tx,
                (b[1] + b[3]) * scale + ty,
            )
        });
        let tile: u32 = 512;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;

        struct TileJob {
            x0: u32,
            y0: u32,
            tw: u32,
            th: u32,
            unpadded: u32,
            padded: u32,
            buffer: wgpu::Buffer,
        }

        let mut jobs: Vec<TileJob> = Vec::new();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vello-tiles-copy"),
            });

        {
            let mut renderer = self.renderer.lock().ok()?;
            let mut y0 = 0u32;
            while y0 < ph {
                let th = (ph - y0).min(tile);
                let mut x0 = 0u32;
                while x0 < pw {
                    let tw = (pw - x0).min(tile);
                    let overlaps_content = content_bounds.map_or(true, |(bx0, by0, bx1, by1)| {
                        let tx0 = x0 as f32;
                        let ty0 = y0 as f32;
                        let tx1 = tx0 + tw as f32;
                        let ty1 = ty0 + th as f32;
                        tx1 > bx0 && tx0 < bx1 && ty1 > by0 && ty0 < by1
                    });
                    if overlaps_content {
                        let mut scene = vello::Scene::new();
                        let affine = vello_svg::kurbo::Affine::new([
                            scale as f64,
                            0.0,
                            0.0,
                            scale as f64,
                            (tx - x0 as f32) as f64,
                            (ty - y0 as f32) as f64,
                        ]);
                        scene.append(base_scene, Some(affine));

                        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("vello-tile"),
                            size: wgpu::Extent3d {
                                width: tw,
                                height: th,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            usage: wgpu::TextureUsages::STORAGE_BINDING
                                | wgpu::TextureUsages::COPY_SRC
                                | wgpu::TextureUsages::RENDER_ATTACHMENT,
                            view_formats: &[],
                        });
                        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

                        let params = vello::RenderParams {
                            base_color: vello::peniko::Color::TRANSPARENT,
                            width: tw,
                            height: th,
                            antialiasing_method: vello::AaConfig::Area,
                        };
                        renderer
                            .render_to_texture(&self.device, &self.queue, &scene, &view, &params)
                            .ok()?;

                        let unpadded = tw * 4;
                        let padded = unpadded.div_ceil(align) * align;
                        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("vello-tile-readback"),
                            size: padded as u64 * th as u64,
                            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                            mapped_at_creation: false,
                        });
                        encoder.copy_texture_to_buffer(
                            wgpu::TexelCopyTextureInfo {
                                texture: &texture,
                                mip_level: 0,
                                origin: wgpu::Origin3d { x: 0, y: 0, z: 0 },
                                aspect: wgpu::TextureAspect::All,
                            },
                            wgpu::TexelCopyBufferInfo {
                                buffer: &buffer,
                                layout: wgpu::TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(padded),
                                    rows_per_image: Some(th),
                                },
                            },
                            wgpu::Extent3d {
                                width: tw,
                                height: th,
                                depth_or_array_layers: 1,
                            },
                        );
                        jobs.push(TileJob {
                            x0,
                            y0,
                            tw,
                            th,
                            unpadded,
                            padded,
                            buffer,
                        });
                    }
                    x0 += tw;
                }
                y0 += th;
            }
        }

        if jobs.is_empty() {
            return None;
        }

        self.queue.submit(Some(encoder.finish()));

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        for job in &jobs {
            let tx_i = done_tx.clone();
            job.buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |res| {
                    let _ = tx_i.send(res);
                });
        }
        drop(done_tx);
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        for _ in 0..jobs.len() {
            done_rx.recv().ok()?.ok()?;
        }

        for job in jobs {
            let mut tile_has_alpha = false;
            {
                let data = job.buffer.slice(..).get_mapped_range().ok()?;
                let row_len = job.unpadded as usize;
                let stride = job.padded as usize;
                for row in 0..job.th as usize {
                    let src_start = row * stride;
                    let dst_start =
                        (((job.y0 as usize + row) * pw as usize) + job.x0 as usize) * 4;
                    let row_data = &data[src_start..src_start + row_len];
                    pixels[dst_start..dst_start + row_len].copy_from_slice(row_data);
                    if !tile_has_alpha && row_data.chunks_exact(4).any(|px| px[3] != 0) {
                        tile_has_alpha = true;
                    }
                }
            }
            job.buffer.unmap();

            if !tile_has_alpha {
                if let Some(pm) = render::render_view(
                    tree,
                    job.tw,
                    job.th,
                    scale,
                    tx - job.x0 as f32,
                    ty - job.y0 as f32,
                ) {
                    if pm.width() == job.tw && pm.height() == job.th {
                        let row_len = (job.tw * 4) as usize;
                        let data = pm.data();
                        for row in 0..job.th as usize {
                            let src_start = row * row_len;
                            let dst_start =
                                (((job.y0 as usize + row) * pw as usize) + job.x0 as usize) * 4;
                            pixels[dst_start..dst_start + row_len]
                                .copy_from_slice(&data[src_start..src_start + row_len]);
                        }
                    }
                }
            }
        }

        if !pixels.chunks_exact(4).any(|px| px[3] != 0) {
            return None;
        }

        let image = render::premul_rgba_to_render_image(pixels, pw, ph)?;
        Some((image, [pw, ph]))
    }
}

fn find_single_clip_path(
    group: &usvg::Group,
) -> Option<(&usvg::Path, vello_svg::kurbo::Affine)> {
    fn walk<'a>(
        g: &'a usvg::Group,
        acc: vello_svg::kurbo::Affine,
        found: &mut Option<(&'a usvg::Path, vello_svg::kurbo::Affine)>,
    ) -> bool {
        for node in g.children() {
            match node {
                usvg::Node::Path(p) => {
                    if found.is_some() {
                        return false;
                    }
                    *found = Some((p, acc));
                }
                usvg::Node::Group(child) => {
                    let next = acc * vello_svg::util::to_affine(&child.transform());
                    if !walk(child, next, found) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        true
    }
    let mut found = None;
    if walk(group, vello_svg::kurbo::Affine::IDENTITY, &mut found) {
        found
    } else {
        None
    }
}

fn render_group<S: vello_svg::RenderSink>(
    scene: &mut S,
    group: &usvg::Group,
    base: vello_svg::kurbo::Affine,
) {
    use vello_svg::peniko::{BlendMode, Mix};

    scene.begin_group(group);
    for node in group.children() {
        let transform = base * vello_svg::util::to_affine(&node.abs_transform());
        match node {
            usvg::Node::Group(g) => {
                let alpha = g.opacity().get();
                let blend_mode: BlendMode = match g.blend_mode() {
                    usvg::BlendMode::Normal => Mix::Normal.into(),
                    usvg::BlendMode::Multiply => Mix::Multiply.into(),
                    usvg::BlendMode::Screen => Mix::Screen.into(),
                    usvg::BlendMode::Overlay => Mix::Overlay.into(),
                    usvg::BlendMode::Darken => Mix::Darken.into(),
                    usvg::BlendMode::Lighten => Mix::Lighten.into(),
                    usvg::BlendMode::ColorDodge => Mix::ColorDodge.into(),
                    usvg::BlendMode::ColorBurn => Mix::ColorBurn.into(),
                    usvg::BlendMode::HardLight => Mix::HardLight.into(),
                    usvg::BlendMode::SoftLight => Mix::SoftLight.into(),
                    usvg::BlendMode::Difference => Mix::Difference.into(),
                    usvg::BlendMode::Exclusion => Mix::Exclusion.into(),
                    usvg::BlendMode::Hue => Mix::Hue.into(),
                    usvg::BlendMode::Saturation => Mix::Saturation.into(),
                    usvg::BlendMode::Color => Mix::Color.into(),
                    usvg::BlendMode::Luminosity => Mix::Luminosity.into(),
                };

                match g.clip_path().and_then(|clip| {
                    find_single_clip_path(clip.root()).map(|(clip_path, clip_local)| {
                        let clip_affine =
                            vello_svg::util::to_affine(&clip.transform()) * clip_local;
                        (clip_path, clip_affine)
                    })
                }) {
                    Some((clip_path, clip_local)) => {
                        let local_path = vello_svg::util::to_bez_path(clip_path);
                        let clip_transform = base
                            * vello_svg::util::to_affine(&g.abs_transform())
                            * clip_local;
                        scene.push_layer(blend_mode, alpha, clip_transform, &local_path);
                    }
                    None => {
                        let bb = g.layer_bounding_box();
                        let rect = vello_svg::kurbo::Rect::from_origin_size(
                            (bb.x(), bb.y()),
                            (bb.width() as f64, bb.height() as f64),
                        );
                        scene.push_layer(blend_mode, alpha, transform, &rect);
                    }
                }

                render_group(scene, g, base);
                scene.pop_layer();
            }
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }
                let local_path = vello_svg::util::to_bez_path(path);

                let do_fill = |scene: &mut S| {
                    if let Some(fill) = path.fill() {
                        if let Some((brush, brush_transform)) =
                            vello_svg::util::to_brush(fill.paint(), fill.opacity())
                        {
                            let rule = match fill.rule() {
                                usvg::FillRule::NonZero => vello_svg::peniko::Fill::NonZero,
                                usvg::FillRule::EvenOdd => vello_svg::peniko::Fill::EvenOdd,
                            };
                            scene.fill(rule, transform, &brush, brush_transform, &local_path);
                        }
                    }
                };
                let do_stroke = |scene: &mut S| {
                    if let Some(stroke) = path.stroke() {
                        if let Some((brush, brush_transform)) =
                            vello_svg::util::to_brush(stroke.paint(), stroke.opacity())
                        {
                            let conv_stroke = vello_svg::util::to_stroke(stroke);
                            scene.stroke(
                                &conv_stroke,
                                transform,
                                &brush,
                                brush_transform,
                                &local_path,
                            );
                        }
                    }
                };
                match path.paint_order() {
                    usvg::PaintOrder::FillAndStroke => {
                        do_fill(scene);
                        do_stroke(scene);
                    }
                    usvg::PaintOrder::StrokeAndFill => {
                        do_stroke(scene);
                        do_fill(scene);
                    }
                }
            }
            usvg::Node::Image(_) => {}
            usvg::Node::Text(text) => render_group(scene, text.flattened(), base),
        }
    }
    scene.end_group();
}

/// Check whether the custom GPU renderer can faithfully render this tree.
/// Unsupported: masks, filters, patterns, raster images and multi-path clips.
pub fn tree_supported(tree: &usvg::Tree) -> bool {
    group_supported(tree.root())
}

fn group_supported(group: &usvg::Group) -> bool {
    if group.mask().is_some() || !group.filters().is_empty() {
        return false;
    }
    if let Some(clip) = group.clip_path() {
        if find_single_clip_path(clip.root()).is_none() {
            return false;
        }
    }
    group.children().iter().all(node_supported)
}

fn node_supported(node: &usvg::Node) -> bool {
    match node {
        usvg::Node::Group(g) => group_supported(g),
        usvg::Node::Path(p) => {
            let fill_ok = p
                .fill()
                .map(|f| !matches!(f.paint(), usvg::Paint::Pattern(_)))
                .unwrap_or(true);
            let stroke_ok = p
                .stroke()
                .map(|s| !matches!(s.paint(), usvg::Paint::Pattern(_)))
                .unwrap_or(true);
            fill_ok && stroke_ok
        }
        usvg::Node::Image(_) => false,
        usvg::Node::Text(t) => group_supported(t.flattened()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn probe_clip_info() {
        let Ok(path) = std::env::var("SVG_PROBE_CLIP") else {
            return;
        };
        let src = std::fs::read_to_string(path).unwrap();
        let tree = usvg::Tree::from_str(&src, &usvg::Options::default()).unwrap();
        println!(
            "tree size={:?} root_abs={:?}",
            tree.size(),
            tree.root().abs_transform()
        );
        fn walk(g: &usvg::Group, depth: usize) {
            if let Some(clip) = g.clip_path() {
                let root = clip.root();
                println!(
                    "group depth={} abs={:?} clip_root_children={} clip_root_abs={:?}",
                    depth,
                    g.abs_transform(),
                    root.children().len(),
                    root.abs_transform()
                );
                fn dump_clip(g: &usvg::Group, depth: usize) {
                    for n in g.children() {
                        match n {
                            usvg::Node::Path(p) => println!(
                                "{}clip path bbox={:?} abs={:?} visible={}",
                                "  ".repeat(depth),
                                p.bounding_box(),
                                p.abs_transform(),
                                p.is_visible()
                            ),
                            usvg::Node::Group(c) => {
                                println!(
                                    "{}clip group children={} abs={:?} transform={:?}",
                                    "  ".repeat(depth),
                                    c.children().len(),
                                    c.abs_transform(),
                                    c.transform()
                                );
                                dump_clip(c, depth + 1);
                            }
                            _ => println!("{}clip other", "  ".repeat(depth)),
                        }
                    }
                }
                dump_clip(root, 1);
            }
            for n in g.children() {
                if let usvg::Node::Group(c) = n {
                    walk(c, depth + 1);
                } else if let usvg::Node::Path(p) = n {
                    if p.fill()
                        .and_then(|f| match f.paint() {
                            usvg::Paint::Color(c) => Some((c.red, c.green, c.blue)),
                            _ => None,
                        })
                        .map_or(false, |(r, g, b)| r == 135 && g == 142 && b == 4)
                    {
                        println!(
                            "sample polygon depth={} abs={:?} bbox={:?}",
                            depth,
                            p.abs_transform(),
                            p.bounding_box()
                        );
                    }
                }
            }
        }
        walk(tree.root(), 0);
    }

    #[test]
    fn probe_gpu_svg() {
        let Ok(path) = std::env::var("SVG_PROBE") else {
            return;
        };
        let src = std::fs::read_to_string(path).expect("read svg");
        let opt = usvg::Options::default();
        let tree = usvg::Tree::from_str(&src, &opt).expect("parse svg");
        let tc = std::time::Instant::now();
        let report = super::configure(super::RenderBackendChoice::Auto);
        println!(
            "configure_auto took {:?} adapters={} active={:?} error={:?}",
            tc.elapsed(),
            report.adapters.len(),
            report.active,
            report.error
        );
        if let Ok(backend) = std::env::var("SVG_PROBE_BACKEND") {
            if let Some(a) = report.adapters.iter().find(|a| a.backend == backend) {
                let t = std::time::Instant::now();
                let r = super::configure(super::RenderBackendChoice::Adapter {
                    name: a.name.clone(),
                    backend: a.backend.clone(),
                });
                println!(
                    "configure_{} took {:?} active={:?} error={:?}",
                    backend,
                    t.elapsed(),
                    r.active,
                    r.error
                );
            }
        }
        println!("tree_supported={}", super::tree_supported(&tree));
        let scale: f32 = std::env::var("SVG_PROBE_SCALE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1.5);
        let t0 = std::time::Instant::now();
        let gpu = super::render_svg(&tree, scale, 2048.0);
        println!("gpu_render_ok={} in {:?}", gpu.is_some(), t0.elapsed());
        if let Some((img, [pw, ph])) = gpu.as_ref() {
            if let Some(bytes) = img.as_bytes(0) {
                let opaque = bytes.chunks_exact(4).filter(|px| px[3] > 0).count();
                println!(
                    "gpu_size={}x{} opaque_px={} px={}",
                    pw,
                    ph,
                    opaque,
                    pw * ph
                );
            }
        }
        let t1 = std::time::Instant::now();
        let cpu_pixmap = crate::render::render_pixmap(&tree, scale, 2048.0);
        println!("cpu_render_ok={} in {:?}", cpu_pixmap.is_some(), t1.elapsed());

        if let Ok(dir) = std::env::var("SVG_PROBE_OUT") {
            let dir = std::path::Path::new(&dir);
            std::fs::create_dir_all(dir).ok();
            if let Some((img, [pw, ph])) = gpu.as_ref() {
                if let Some(bytes) = img.as_bytes(0) {
                    let mut rgba = bytes.to_vec();
                    for px in rgba.chunks_exact_mut(4) {
                        px.swap(0, 2);
                    }
                    if let Some(buf) = image::RgbaImage::from_raw(*pw, *ph, rgba) {
                        println!("saved gpu.png: {:?}", buf.save(dir.join("gpu.png")));
                    }
                }
            }
            if let Some(pm) = cpu_pixmap {
                let (w, h) = (pm.width(), pm.height());
                let rgba = pm.take_demultiplied();
                if let Some(buf) = image::RgbaImage::from_raw(w, h, rgba) {
                    println!("saved cpu.png: {:?}", buf.save(dir.join("cpu.png")));
                }
            }
        }
    }
}
