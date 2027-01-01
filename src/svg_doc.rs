use anyhow::{anyhow, Result};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone, Debug)]
pub struct ObjectNode {
    pub label: String,
    pub tag: String,
    pub depth: usize,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub range: Range<usize>,
}

pub struct SvgDoc {
    pub path: PathBuf,
    pub source: String,
    pub objects: Vec<ObjectNode>,
    pub defs_ranges: Vec<Range<usize>>,
    pub view_box: [f32; 4],
    pub width: f32,
    pub height: f32,
    pub bboxes: Mutex<Vec<Option<[f32; 4]>>>,
}

pub type Parser<'a> = &'a (dyn Fn(&str) -> anyhow::Result<usvg::Tree> + Send + Sync);

impl SvgDoc {
    pub fn from_source(path: PathBuf, source: String) -> Result<Self> {
        let doc = roxmltree::Document::parse(&source)?;
        let root = doc.root_element();
        if root.tag_name().name() != "svg" {
            return Err(anyhow!("{} is not an SVG file", path.display()));
        }

        let (view_box, width, height) = parse_view_box(root);

        let mut defs_ranges = Vec::new();
        collect_defs(root, &mut defs_ranges);

        let mut objects = Vec::new();
        let mut counter = 0usize;
        for child in root.children() {
            collect_objects(child, None, 0, &mut objects, &mut counter);
        }

        let bboxes = Mutex::new(vec![None; objects.len()]);
        Ok(SvgDoc {
            path,
            source,
            objects,
            defs_ranges,
            view_box,
            width,
            height,
            bboxes,
        })
    }

    fn defs_block_excluding(&self, ranges: &[Range<usize>]) -> String {
        let mut s = String::new();
        for r in &self.defs_ranges {
            let already_inside = ranges
                .iter()
                .any(|ex| r.start >= ex.start && r.end <= ex.end);
            if already_inside {
                continue;
            }
            s.push_str(&self.source[r.start..r.end]);
        }
        s
    }

    pub fn object_inner(&self, obj_id: usize) -> Option<String> {
        let obj = self.objects.get(obj_id)?;

        let mut ancestors: Vec<(String, String)> = Vec::new();
        let mut cur = obj.parent;
        while let Some(pid) = cur {
            let p = self.objects.get(pid)?;
            ancestors.push((opening_tag_at(&self.source, p.range.start), p.tag.clone()));
            cur = p.parent;
        }
        ancestors.reverse();

        let obj_src = &self.source[obj.range.start..obj.range.end];
        let mut s = String::new();
        for (open, _) in &ancestors {
            s.push_str(open);
        }
        s.push_str(obj_src);
        for (_, tag) in ancestors.iter().rev() {
            s.push_str("</");
            s.push_str(tag);
            s.push('>');
        }
        Some(s)
    }

    pub fn cached_bbox(&self, obj_id: usize) -> Option<[f32; 4]> {
        self.bboxes.lock().ok()?.get(obj_id).copied().flatten()
    }

    pub fn set_bbox(&self, obj_id: usize, bbox: Option<[f32; 4]>) {
        if let Ok(mut guard) = self.bboxes.lock() {
            if let Some(slot) = guard.get_mut(obj_id) {
                *slot = bbox;
            }
        }
    }

    /// Bounding box (including defs / clip paths) used for hit-testing and
    /// highlighting regions.
    pub fn compute_bbox_simple(&self, obj_id: usize, parser: Parser<'_>) -> Option<[f32; 4]> {
        if let Some(b) = self.cached_bbox(obj_id) {
            return Some(b);
        }
        let snippet = self.object_snippet(obj_id)?;
        let tree = parser(&snippet).ok()?;
        let bbox = crate::render::tree_bbox(&tree)?;
        self.set_bbox(obj_id, Some(bbox));
        Some(bbox)
    }

    pub fn object_snippet(&self, obj_id: usize) -> Option<String> {
        let range = self.objects.get(obj_id)?.range.clone();
        let inner = self.object_inner(obj_id)?;
        let defs = self.defs_block_excluding(std::slice::from_ref(&range));
        let [vx, vy, vw, vh] = self.view_box;
        Some(format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{vx} {vy} {vw} {vh}">{defs}{inner}</svg>"#
        ))
    }

    fn object_bbox(&self, obj_id: usize, parser: Parser<'_>) -> Option<[f32; 4]> {
        if let Some(b) = self.cached_bbox(obj_id) {
            return Some(b);
        }
        let snippet = self.object_snippet(obj_id)?;
        let tree = parser(&snippet).ok()?;
        let bbox = crate::render::tree_bbox(&tree)?;
        self.set_bbox(obj_id, Some(bbox));
        Some(bbox)
    }

    /// SVG preserving the document's original coordinate system, containing
    /// only the selected objects plus all definitions (used to rasterize
    /// exact outlines for selection/hover highlighting).
    pub fn selection_svg(&self, ids: &[usize]) -> Option<String> {
        if ids.is_empty() {
            return None;
        }
        let mut inner = String::new();
        let mut ranges = Vec::with_capacity(ids.len());
        for &id in ids {
            ranges.push(self.objects.get(id)?.range.clone());
            inner.push_str(&self.object_inner(id)?);
        }
        let defs = self.defs_block_excluding(&ranges);
        let [vx, vy, vw, vh] = self.view_box;
        Some(format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{vx} {vy} {vw} {vh}">{defs}{inner}</svg>"#
        ))
    }

    pub fn single_object_svg(&self, obj_id: usize, parser: Parser<'_>) -> Option<String> {
        let range = self.objects.get(obj_id)?.range.clone();
        // `object_bbox` is measured in viewport coordinates (viewBox origin
        // normalized to 0), while `object_inner` keeps the original user-space
        // coordinates. Add the viewBox origin back before using it as viewBox.
        let [ox, oy, _, _] = self.view_box;
        let bbox = self
            .object_bbox(obj_id, parser)
            .map(|b| [b[0] + ox, b[1] + oy, b[2], b[3]])
            .unwrap_or(self.view_box);
        let inner = self.object_inner(obj_id)?;
        let defs = self.defs_block_excluding(std::slice::from_ref(&range));
        let [x, y, w, h] = bbox;
        let w = w.max(0.001);
        let h = h.max(0.001);
        Some(format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{x} {y} {w} {h}" width="{w}" height="{h}">{defs}{inner}</svg>"#
        ))
    }

    pub fn combined_svg(&self, ids: &[usize], parser: Parser<'_>) -> Option<String> {
        if ids.is_empty() {
            return None;
        }
        let [ox, oy, _, _] = self.view_box;
        let mut inners = Vec::new();
        let mut ranges = Vec::with_capacity(ids.len());
        let mut minx = f32::INFINITY;
        let mut miny = f32::INFINITY;
        let mut maxx = f32::NEG_INFINITY;
        let mut maxy = f32::NEG_INFINITY;

        for &id in ids {
            ranges.push(self.objects.get(id)?.range.clone());
            let b = self
                .object_bbox(id, parser)
                .map(|b| [b[0] + ox, b[1] + oy, b[2], b[3]])
                .unwrap_or(self.view_box);
            minx = minx.min(b[0]);
            miny = miny.min(b[1]);
            maxx = maxx.max(b[0] + b[2]);
            maxy = maxy.max(b[1] + b[3]);
            inners.push(self.object_inner(id)?);
        }

        let w = (maxx - minx).max(0.001);
        let h = (maxy - miny).max(0.001);
        let defs = self.defs_block_excluding(&ranges);
        let body = inners.join("");
        Some(format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{minx} {miny} {w} {h}" width="{w}" height="{h}">{defs}{body}</svg>"#
        ))
    }

    pub fn source_without_hidden(
        &self,
        hidden: &std::collections::HashSet<usize>,
    ) -> String {
        if hidden.is_empty() {
            return self.source.clone();
        }
        let mut ranges: Vec<Range<usize>> = hidden
            .iter()
            .filter_map(|&id| self.objects.get(id).map(|o| o.range.clone()))
            .collect();
        if ranges.is_empty() {
            return self.source.clone();
        }
        ranges.sort_by_key(|r| r.start);
        let mut merged: Vec<Range<usize>> = Vec::new();
        for r in ranges {
            if let Some(last) = merged.last_mut() {
                if r.start <= last.end {
                    last.end = last.end.max(r.end);
                    continue;
                }
            }
            merged.push(r);
        }
        let mut out = String::with_capacity(self.source.len());
        let mut pos = 0usize;
        for r in merged {
            if r.start > pos {
                out.push_str(&self.source[pos..r.start]);
            }
            pos = pos.max(r.end);
        }
        if pos < self.source.len() {
            out.push_str(&self.source[pos..]);
        }
        out
    }

    pub fn inner_content(&self) -> String {
        let doc = match roxmltree::Document::parse(&self.source) {
            Ok(d) => d,
            Err(_) => return String::new(),
        };
        let root = doc.root_element();
        let r = root.range();
        let slice = &self.source[r.start..r.end];
        let open_end = slice.find('>').map(|i| i + 1).unwrap_or(0);
        let close_start = slice.rfind("</svg>").unwrap_or(slice.len());
        if open_end <= close_start {
            slice[open_end..close_start].to_string()
        } else {
            String::new()
        }
    }
}

fn collect_objects(
    node: roxmltree::Node<'_, '_>,
    parent: Option<usize>,
    depth: usize,
    out: &mut Vec<ObjectNode>,
    counter: &mut usize,
) {
    if !node.is_element() {
        return;
    }
    let tag = node.tag_name().name();
    let skip = matches!(
        tag,
        "defs"
            | "style"
            | "metadata"
            | "title"
            | "desc"
            | "linearGradient"
            | "radialGradient"
            | "clipPath"
            | "mask"
            | "pattern"
            | "filter"
            | "symbol"
            | "marker"
            | "script"
    );
    if skip {
        return;
    }

    let is_group = matches!(tag, "g" | "a" | "switch");
    let is_drawable = matches!(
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
    );

    if !is_group && !is_drawable {
        for c in node.children() {
            collect_objects(c, parent, depth, out, counter);
        }
        return;
    }

    *counter += 1;
    let id = out.len();
    let label = node
        .attribute("id")
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{} #{}", tag, *counter));
    out.push(ObjectNode {
        label,
        tag: tag.to_string(),
        depth,
        parent,
        children: Vec::new(),
        range: node.range(),
    });
    if let Some(p) = parent {
        out[p].children.push(id);
    }

    if is_group {
        for c in node.children() {
            collect_objects(c, Some(id), depth + 1, out, counter);
        }
    }
}

fn opening_tag_at(src: &str, start: usize) -> String {
    let slice = &src[start..];
    match slice.find('>') {
        Some(i) => slice[..=i].to_string(),
        None => String::new(),
    }
}

fn is_definition_tag(tag: &str) -> bool {
    matches!(
        tag,
        "defs"
            | "style"
            | "linearGradient"
            | "radialGradient"
            | "clipPath"
            | "mask"
            | "pattern"
            | "filter"
            | "symbol"
            | "marker"
            | "script"
    )
}

fn collect_defs(node: roxmltree::Node<'_, '_>, ranges: &mut Vec<std::ops::Range<usize>>) {
    for child in node.children() {
        if !child.is_element() {
            continue;
        }
        let tag = child.tag_name().name();
        if matches!(tag, "metadata" | "title" | "desc") {
            continue;
        }
        if is_definition_tag(tag) {
            ranges.push(child.range());
        } else {
            collect_defs(child, ranges);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_object_range() {
        let Ok(path) = std::env::var("SVG_PROBE_RANGE") else {
            return;
        };
        let range: Vec<usize> = std::env::var("SVG_PROBE_IDS")
            .unwrap_or_default()
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        let src = std::fs::read_to_string(&path).unwrap();
        let doc = SvgDoc::from_source(PathBuf::from(&path), src).unwrap();
        let parser = crate::render::make_parser();
        for id in range {
            if let Some(o) = doc.objects.get(id) {
                let bbox = doc.compute_bbox_simple(id, parser.as_ref());
                println!(
                    "{id}: {} [{}] parent={:?} children={} bbox={:?}",
                    o.label,
                    o.tag,
                    o.parent,
                    o.children.len(),
                    bbox
                );
            }
        }
    }

    #[test]
    fn probe_bbox_speed() {
        let Ok(path) = std::env::var("SVG_PROBE_BBOX") else {
            return;
        };
        let src = std::fs::read_to_string(&path).unwrap();
        let doc = SvgDoc::from_source(PathBuf::from(&path), src).unwrap();
        let parser = crate::render::make_parser();
        let t0 = std::time::Instant::now();
        let mut ok = 0usize;
        for id in 0..doc.objects.len() {
            if doc.compute_bbox_simple(id, parser.as_ref()).is_some() {
                ok += 1;
            }
        }
        println!(
            "bbox {} objects in {:?} (ok {})",
            doc.objects.len(),
            t0.elapsed(),
            ok
        );
    }
}

fn parse_view_box(root: roxmltree::Node<'_, '_>) -> ([f32; 4], f32, f32) {
    if let Some(vb) = root.attribute("viewBox") {
        let nums: Vec<f32> = vb
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        if nums.len() == 4 {
            return ([nums[0], nums[1], nums[2], nums[3]], nums[2], nums[3]);
        }
    }
    let w = parse_len(root.attribute("width")).unwrap_or(300.0);
    let h = parse_len(root.attribute("height")).unwrap_or(150.0);
    ([0.0, 0.0, w, h], w, h)
}

fn parse_len(s: Option<&str>) -> Option<f32> {
    let s = s?;
    let num: String = s
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
        .collect();
    num.parse::<f32>().ok()
}
