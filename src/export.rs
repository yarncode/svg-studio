use crate::svg_doc::SvgDoc;
use anyhow::{anyhow, Result};
use std::path::Path;

pub fn merge_docs(docs: &[SvgDoc], out_path: &Path) -> Result<()> {
    let n = docs.len();
    if n == 0 {
        return Err(anyhow!("Không có file nào để gộp"));
    }
    let cols = (n as f32).sqrt().ceil() as usize;
    let rows = (n + cols - 1) / cols;
    let cell_w = docs.iter().map(|d| d.width).fold(0.0_f32, f32::max).max(1.0);
    let cell_h = docs.iter().map(|d| d.height).fold(0.0_f32, f32::max).max(1.0);
    let gap = 8.0;
    let total_w = cols as f32 * cell_w + (cols as f32 + 1.0) * gap;
    let total_h = rows as f32 * cell_h + (rows as f32 + 1.0) * gap;

    let mut body = String::new();
    for (i, d) in docs.iter().enumerate() {
        let c = i % cols;
        let r = i / cols;
        let x = gap + c as f32 * (cell_w + gap);
        let y = gap + r as f32 * (cell_h + gap);
        let [vx, vy, vw, vh] = d.view_box;
        body.push_str(&format!(
            r#"<svg x="{x}" y="{y}" width="{cell_w}" height="{cell_h}" viewBox="{vx} {vy} {vw} {vh}" preserveAspectRatio="xMidYMid meet">{}</svg>"#,
            d.inner_content()
        ));
    }

    let svg = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {total_w} {total_h}" width="{total_w}" height="{total_h}">{body}</svg>"#
    );
    std::fs::write(out_path, svg)?;
    Ok(())
}
