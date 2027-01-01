use std::sync::Arc;

pub type Parser = std::sync::Arc<dyn Fn(&str) -> anyhow::Result<usvg::Tree> + Send + Sync>;

pub fn make_parser() -> Parser {
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    std::sync::Arc::new(move |data: &str| {
        Ok(usvg::Tree::from_data(data.as_bytes(), &opt)?)
    })
}

pub fn render_pixmap(tree: &usvg::Tree, scale: f32, max_dim: f32) -> Option<tiny_skia::Pixmap> {
    render_pixmap_bg(tree, scale, max_dim, None)
}

pub fn render_pixmap_bg(
    tree: &usvg::Tree,
    scale: f32,
    max_dim: f32,
    background: Option<tiny_skia::Color>,
) -> Option<tiny_skia::Pixmap> {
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
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph)?;
    if let Some(color) = background {
        pixmap.fill(color);
    }
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(s, s),
        &mut pixmap.as_mut(),
    );
    Some(pixmap)
}

/// Render a viewport of the SVG. `scale` maps user units to device pixels and
/// `(tx, ty)` is the translation in device pixels.
pub fn render_view(
    tree: &usvg::Tree,
    pw: u32,
    ph: u32,
    scale: f32,
    tx: f32,
    ty: f32,
) -> Option<tiny_skia::Pixmap> {
    if pw == 0 || ph == 0 {
        return None;
    }
    let max_side = 4096.0_f32;
    let factor = if (pw.max(ph) as f32) > max_side {
        max_side / pw.max(ph) as f32
    } else {
        1.0
    };
    let out_w = ((pw as f32 * factor).ceil() as u32).max(1);
    let out_h = ((ph as f32 * factor).ceil() as u32).max(1);
    let mut pixmap = tiny_skia::Pixmap::new(out_w, out_h)?;
    let transform = tiny_skia::Transform::from_row(
        scale * factor,
        0.0,
        0.0,
        scale * factor,
        tx * factor,
        ty * factor,
    );
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Some(pixmap)
}

/// Convert premultiplied RGBA pixel bytes into GPUI's RenderImage
/// (which expects straight BGRA).
pub fn premul_rgba_to_render_image(
    mut data: Vec<u8>,
    w: u32,
    h: u32,
) -> Option<Arc<gpui_kit::RenderImage>> {
    if data.len() != (w as usize) * (h as usize) * 4 {
        return None;
    }
    for px in data.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            let inv = 255.0 / a as f32;
            px[0] = (px[0] as f32 * inv).round().min(255.0) as u8;
            px[1] = (px[1] as f32 * inv).round().min(255.0) as u8;
            px[2] = (px[2] as f32 * inv).round().min(255.0) as u8;
        }
        px.swap(0, 2);
    }

    let rgba = image::RgbaImage::from_raw(w, h, data)?;
    let frame = image::Frame::new(rgba);
    let mut frames: smallvec::SmallVec<[image::Frame; 1]> = smallvec::SmallVec::new();
    frames.push(frame);
    Some(Arc::new(gpui_kit::RenderImage::new(frames)))
}

pub fn pixmap_to_render_image(
    pixmap: tiny_skia::Pixmap,
) -> Option<Arc<gpui_kit::RenderImage>> {
    let w = pixmap.width();
    let h = pixmap.height();
    premul_rgba_to_render_image(pixmap.take(), w, h)
}

pub fn tree_bbox(tree: &usvg::Tree) -> Option<[f32; 4]> {
    let r = tree.root().abs_bounding_box();
    if r.width() <= 0.0 && r.height() <= 0.0 {
        return None;
    }
    Some([r.x(), r.y(), r.width(), r.height()])
}
