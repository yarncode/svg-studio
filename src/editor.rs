use crate::svg_doc::SvgDoc;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorHandle {
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
}

impl EditorHandle {
    pub const ALL: [EditorHandle; 8] = [
        EditorHandle::Nw,
        EditorHandle::N,
        EditorHandle::Ne,
        EditorHandle::E,
        EditorHandle::Se,
        EditorHandle::S,
        EditorHandle::Sw,
        EditorHandle::W,
    ];
}

#[derive(Clone, Debug)]
pub struct CopiedItem {
    pub name: String,
    pub inner_svg: String,
    pub view_box: [f32; 4],
    pub width: f32,
    pub height: f32,
    pub origin_x: f32,
    pub origin_y: f32,
}

#[derive(Clone, Debug)]
pub struct EditorSubNode {
    pub obj_id: usize,
    pub label: String,
    pub tag: String,
    pub depth: usize,
}

#[derive(Clone, Debug)]
pub struct EditorItem {
    pub id: u64,
    pub name: String,
    pub inner_svg: String,
    pub view_box: [f32; 4],
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub sub_nodes: Vec<EditorSubNode>,
}

pub struct EditorState {
    pub canvas_w: f32,
    pub canvas_h: f32,
    pub items: Vec<EditorItem>,
    pub selected: HashSet<u64>,
    pub last_selected: Option<u64>,
    pub undo_stack: Vec<Vec<EditorItem>>,
    pub redo_stack: Vec<Vec<EditorItem>>,
    pub next_id: u64,
    pub gen: u64,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            canvas_w: 800.0,
            canvas_h: 600.0,
            items: Vec::new(),
            selected: HashSet::new(),
            last_selected: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            next_id: 1,
            gen: 0,
        }
    }
}

impl EditorState {
    pub fn push_undo(&mut self) {
        self.undo_stack.push(self.items.clone());
        if self.undo_stack.len() > 60 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(self.items.clone());
        self.items = prev;
        let valid: HashSet<u64> = self.items.iter().map(|i| i.id).collect();
        self.selected.retain(|id| valid.contains(id));
        if self.last_selected.map_or(false, |id| !valid.contains(&id)) {
            self.last_selected = None;
        }
        self.gen = self.gen.wrapping_add(1);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(self.items.clone());
        self.items = next;
        let valid: HashSet<u64> = self.items.iter().map(|i| i.id).collect();
        self.selected.retain(|id| valid.contains(id));
        if self.last_selected.map_or(false, |id| !valid.contains(&id)) {
            self.last_selected = None;
        }
        self.gen = self.gen.wrapping_add(1);
        true
    }

    pub fn paste_items(&mut self, copied: &[CopiedItem]) -> Vec<u64> {
        if copied.is_empty() {
            return Vec::new();
        }
        self.push_undo();

        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for c in copied {
            min_x = min_x.min(c.origin_x);
            min_y = min_y.min(c.origin_y);
            max_x = max_x.max(c.origin_x + c.width);
            max_y = max_y.max(c.origin_y + c.height);
        }
        let group_w = (max_x - min_x).max(1.0);
        let group_h = (max_y - min_y).max(1.0);
        let offset_step = ((self.items.len() % 6) as f32) * 16.0;
        let target_x = (self.canvas_w - group_w) * 0.5 + offset_step;
        let target_y = (self.canvas_h - group_h) * 0.5 + offset_step;

        self.selected.clear();
        let mut new_ids = Vec::with_capacity(copied.len());
        for c in copied {
            let id = self.next_id;
            self.next_id += 1;
            let scoped_svg = scope_svg_ids(&c.inner_svg, id);
            let sub_nodes = extract_sub_nodes(&scoped_svg, c.view_box);
            let x = target_x + (c.origin_x - min_x);
            let y = target_y + (c.origin_y - min_y);
            self.items.push(EditorItem {
                id,
                name: c.name.clone(),
                inner_svg: scoped_svg,
                view_box: c.view_box,
                x,
                y,
                w: c.width.max(1.0),
                h: c.height.max(1.0),
                sub_nodes,
            });
            self.selected.insert(id);
            self.last_selected = Some(id);
            new_ids.push(id);
        }
        self.gen = self.gen.wrapping_add(1);
        new_ids
    }

    pub fn hit_test(&self, doc_x: f32, doc_y: f32) -> Option<u64> {
        for item in self.items.iter().rev() {
            if doc_x >= item.x
                && doc_x <= item.x + item.w
                && doc_y >= item.y
                && doc_y <= item.y + item.h
            {
                return Some(item.id);
            }
        }
        None
    }

    pub fn move_selected(&mut self, dx: f32, dy: f32) {
        if self.selected.is_empty() || (dx.abs() < 1e-4 && dy.abs() < 1e-4) {
            return;
        }
        for item in &mut self.items {
            if self.selected.contains(&item.id) {
                item.x += dx;
                item.y += dy;
            }
        }
        self.gen = self.gen.wrapping_add(1);
    }

    pub fn delete_selected(&mut self) -> usize {
        if self.selected.is_empty() {
            return 0;
        }
        self.push_undo();
        let before = self.items.len();
        self.items.retain(|i| !self.selected.contains(&i.id));
        let removed = before - self.items.len();
        self.selected.clear();
        self.last_selected = None;
        self.gen = self.gen.wrapping_add(1);
        removed
    }

    pub fn bring_selected_forward(&mut self) {
        if self.selected.is_empty() || self.items.len() < 2 {
            return;
        }
        self.push_undo();
        for i in (0..self.items.len() - 1).rev() {
            if self.selected.contains(&self.items[i].id)
                && !self.selected.contains(&self.items[i + 1].id)
            {
                self.items.swap(i, i + 1);
            }
        }
        self.gen = self.gen.wrapping_add(1);
    }

    pub fn send_selected_backward(&mut self) {
        if self.selected.is_empty() || self.items.len() < 2 {
            return;
        }
        self.push_undo();
        for i in 1..self.items.len() {
            if self.selected.contains(&self.items[i].id)
                && !self.selected.contains(&self.items[i - 1].id)
            {
                self.items.swap(i, i - 1);
            }
        }
        self.gen = self.gen.wrapping_add(1);
    }

    pub fn move_item_to_index(&mut self, item_id: u64, target_idx: usize) -> bool {
        let Some(cur_idx) = self.items.iter().position(|i| i.id == item_id) else {
            return false;
        };
        let target_idx = target_idx.min(self.items.len().saturating_sub(1));
        if cur_idx == target_idx {
            return false;
        }
        let item = self.items.remove(cur_idx);
        self.items.insert(target_idx, item);
        self.gen = self.gen.wrapping_add(1);
        true
    }

    pub fn ungroup_item(
        &mut self,
        item_id: u64,
        parser: crate::svg_doc::Parser<'_>,
    ) -> Option<Vec<u64>> {
        let idx = self.items.iter().position(|i| i.id == item_id)?;
        let item = self.items[idx].clone();
        let [vx, vy, vw, vh] = item.view_box;
        let full_svg = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{vx} {vy} {vw} {vh}" width="{vw}" height="{vh}">{}</svg>"#,
            item.inner_svg
        );
        let sub_doc = SvgDoc::from_source(std::path::PathBuf::from("__ungroup__.svg"), full_svg).ok()?;

        // Find top-level drawable nodes; if there is a single wrapper <g> (e.g. Objects),
        // descend into its direct children so the user gets its sub-layers.
        let mut child_ids: Vec<usize> = sub_doc
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.parent.is_none())
            .map(|(i, _)| i)
            .collect();
        while child_ids.len() == 1 {
            let only = child_ids[0];
            let kids = &sub_doc.objects[only].children;
            if kids.is_empty() {
                break;
            }
            child_ids = kids.clone();
        }
        if child_ids.len() <= 1 {
            return None;
        }

        let sx = item.w / vw.max(1.0);
        let sy = item.h / vh.max(1.0);
        let mut new_items = Vec::new();
        for cid in child_ids {
            let Some(single) = sub_doc.single_object_svg(cid, parser) else {
                continue;
            };
            let Ok(child_doc) = SvgDoc::from_source(sub_doc.path.clone(), single) else {
                continue;
            };
            let inner = child_doc.inner_content();
            if inner.trim().is_empty() {
                continue;
            }
            let new_id = self.next_id;
            self.next_id += 1;
            let scoped = scope_svg_ids(&inner, new_id);
            let sub_nodes = extract_sub_nodes(&scoped, child_doc.view_box);
            let [cvx, cvy, cvw, cvh] = child_doc.view_box;
            new_items.push(EditorItem {
                id: new_id,
                name: sub_doc.objects[cid].label.clone(),
                inner_svg: scoped,
                view_box: child_doc.view_box,
                x: item.x + (cvx - vx) * sx,
                y: item.y + (cvy - vy) * sy,
                w: (cvw * sx).max(1.0),
                h: (cvh * sy).max(1.0),
                sub_nodes,
            });
        }
        if new_items.len() <= 1 {
            return None;
        }

        self.push_undo();
        self.items.remove(idx);
        let mut inserted_ids = Vec::with_capacity(new_items.len());
        self.selected.clear();
        for (offset, ni) in new_items.into_iter().enumerate() {
            inserted_ids.push(ni.id);
            self.selected.insert(ni.id);
            self.last_selected = Some(ni.id);
            self.items.insert(idx + offset, ni);
        }
        self.gen = self.gen.wrapping_add(1);
        Some(inserted_ids)
    }

    /// Split `item_id` along the ancestor chain down to `target_obj_id` so that
    /// `target_obj_id` becomes an independent `EditorItem`, returning its new index.
    pub fn ungroup_item_at_subnode(
        &mut self,
        item_id: u64,
        target_obj_id: usize,
        parser: crate::svg_doc::Parser<'_>,
    ) -> Option<usize> {
        let idx = self.items.iter().position(|i| i.id == item_id)?;
        let item = self.items[idx].clone();
        let [vx, vy, vw, vh] = item.view_box;
        let full_svg = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{vx} {vy} {vw} {vh}" width="{vw}" height="{vh}">{}</svg>"#,
            item.inner_svg
        );
        let sub_doc =
            SvgDoc::from_source(std::path::PathBuf::from("__ungroup_sub__.svg"), full_svg).ok()?;
        if target_obj_id >= sub_doc.objects.len() {
            return None;
        }

        // Build ancestor chain from root down to target_obj_id.
        let mut chain = Vec::new();
        let mut cur = Some(target_obj_id);
        while let Some(id) = cur {
            chain.push(id);
            cur = sub_doc.objects[id].parent;
        }
        chain.reverse();

        // Collect flattened sibling nodes in exact Z-order around the chain.
        let mut flat_ids: Vec<usize> = Vec::new();
        fn collect_around(
            doc: &SvgDoc,
            siblings: &[usize],
            chain: &[usize],
            depth: usize,
            out: &mut Vec<usize>,
        ) {
            let on_chain = chain.get(depth).copied();
            for &sid in siblings {
                if Some(sid) == on_chain && depth + 1 < chain.len() {
                    collect_around(doc, &doc.objects[sid].children, chain, depth + 1, out);
                } else {
                    out.push(sid);
                }
            }
        }
        let roots: Vec<usize> = sub_doc
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.parent.is_none())
            .map(|(i, _)| i)
            .collect();
        collect_around(&sub_doc, &roots, &chain, 0, &mut flat_ids);
        if flat_ids.len() <= 1 {
            return None;
        }

        let sx = item.w / vw.max(1.0);
        let sy = item.h / vh.max(1.0);
        let mut new_items = Vec::new();
        let mut target_pos_in_new = None;
        for cid in flat_ids {
            let Some(single) = sub_doc.single_object_svg(cid, parser) else {
                continue;
            };
            let Ok(child_doc) = SvgDoc::from_source(sub_doc.path.clone(), single) else {
                continue;
            };
            let inner = child_doc.inner_content();
            if inner.trim().is_empty() {
                continue;
            }
            if cid == target_obj_id {
                target_pos_in_new = Some(new_items.len());
            }
            let new_id = self.next_id;
            self.next_id += 1;
            let scoped = scope_svg_ids(&inner, new_id);
            let sub_nodes = extract_sub_nodes(&scoped, child_doc.view_box);
            let [cvx, cvy, cvw, cvh] = child_doc.view_box;
            new_items.push(EditorItem {
                id: new_id,
                name: sub_doc.objects[cid].label.clone(),
                inner_svg: scoped,
                view_box: child_doc.view_box,
                x: item.x + (cvx - vx) * sx,
                y: item.y + (cvy - vy) * sy,
                w: (cvw * sx).max(1.0),
                h: (cvh * sy).max(1.0),
                sub_nodes,
            });
        }
        let target_offset = target_pos_in_new?;
        if new_items.len() <= 1 {
            return None;
        }

        self.items.remove(idx);
        for (offset, ni) in new_items.into_iter().enumerate() {
            self.items.insert(idx + offset, ni);
        }
        self.gen = self.gen.wrapping_add(1);
        Some(idx + target_offset)
    }

    pub fn selection_bounds(&self) -> Option<[f32; 4]> {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut any = false;
        for item in &self.items {
            if self.selected.contains(&item.id) {
                any = true;
                min_x = min_x.min(item.x);
                min_y = min_y.min(item.y);
                max_x = max_x.max(item.x + item.w);
                max_y = max_y.max(item.y + item.h);
            }
        }
        if !any {
            return None;
        }
        Some([min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0)])
    }

    pub fn apply_resize_from_snapshot(
        &mut self,
        snapshot: &[EditorItem],
        orig: [f32; 4],
        target: [f32; 4],
    ) {
        let sx = target[2].max(4.0) / orig[2].max(1.0);
        let sy = target[3].max(4.0) / orig[3].max(1.0);
        for (item, base) in self.items.iter_mut().zip(snapshot.iter()) {
            if self.selected.contains(&item.id) && item.id == base.id {
                item.x = target[0] + (base.x - orig[0]) * sx;
                item.y = target[1] + (base.y - orig[1]) * sy;
                item.w = (base.w * sx).max(4.0);
                item.h = (base.h * sy).max(4.0);
            }
        }
        self.gen = self.gen.wrapping_add(1);
    }

    pub fn fit_selected_to_canvas(&mut self) -> bool {
        let Some(orig) = self.selection_bounds() else {
            return false;
        };
        self.push_undo();
        let pad = 0.90_f32;
        let scale = ((self.canvas_w * pad) / orig[2].max(1.0))
            .min((self.canvas_h * pad) / orig[3].max(1.0))
            .min(1.0);
        let nw = orig[2] * scale;
        let nh = orig[3] * scale;
        let nx = (self.canvas_w - nw) * 0.5;
        let ny = (self.canvas_h - nh) * 0.5;
        let snapshot = self.items.clone();
        self.apply_resize_from_snapshot(&snapshot, orig, [nx, ny, nw, nh]);
        true
    }

    pub fn fit_canvas_to_items(&mut self) {
        if self.items.is_empty() {
            return;
        }
        self.push_undo();
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for item in &self.items {
            min_x = min_x.min(item.x);
            min_y = min_y.min(item.y);
            max_x = max_x.max(item.x + item.w);
            max_y = max_y.max(item.y + item.h);
        }
        let margin = 32.0_f32;
        let dx = margin - min_x;
        let dy = margin - min_y;
        for item in &mut self.items {
            item.x += dx;
            item.y += dy;
        }
        self.canvas_w = ((max_x - min_x) + margin * 2.0).ceil().max(64.0);
        self.canvas_h = ((max_y - min_y) + margin * 2.0).ceil().max(64.0);
        self.gen = self.gen.wrapping_add(1);
    }

    pub fn to_svg_string(&self) -> String {
        let mut body = String::new();
        for item in &self.items {
            let [vx, vy, vw, vh] = item.view_box;
            body.push_str(&format!(
                r#"<svg x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}" viewBox="{vx} {vy} {vw} {vh}" overflow="visible">{}</svg>"#,
                item.x, item.y, item.w, item.h, item.inner_svg
            ));
        }
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 {} {}" width="{}" height="{}">{}</svg>"#,
            self.canvas_w, self.canvas_h, self.canvas_w, self.canvas_h, body
        )
    }
}

pub fn copy_objects_from_doc(
    doc: &SvgDoc,
    ids: &[usize],
    parser: crate::svg_doc::Parser<'_>,
) -> Vec<CopiedItem> {
    if ids.is_empty() {
        return Vec::new();
    }
    let (name, svg_str) = if ids.len() == 1 {
        let id = ids[0];
        let Some(obj) = doc.objects.get(id) else {
            return Vec::new();
        };
        let Some(s) = doc.single_object_svg(id, parser) else {
            return Vec::new();
        };
        (obj.label.clone(), s)
    } else {
        let Some(s) = doc.combined_svg(ids, parser) else {
            return Vec::new();
        };
        (format!("Nhóm {} đối tượng", ids.len()), s)
    };
    let Ok(sub_doc) = SvgDoc::from_source(doc.path.clone(), svg_str) else {
        return Vec::new();
    };
    let inner_svg = sub_doc.inner_content();
    if inner_svg.trim().is_empty() {
        return Vec::new();
    }
    let [vx, vy, vw, vh] = sub_doc.view_box;
    vec![CopiedItem {
        name,
        inner_svg,
        view_box: sub_doc.view_box,
        width: vw.max(1.0),
        height: vh.max(1.0),
        origin_x: vx,
        origin_y: vy,
    }]
}

/// Prefix SVG `id` attributes and `#id` references so assets pasted from
/// different files do not collide in `<defs>`.
fn scope_svg_ids(svg: &str, item_id: u64) -> String {
    let wrapped = format!(
        r#"<g xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">{}</g>"#,
        svg
    );
    let Ok(doc) = roxmltree::Document::parse(&wrapped) else {
        return svg.to_string();
    };
    let mut ids: Vec<String> = Vec::new();
    for node in doc.descendants() {
        if let Some(id) = node.attribute("id") {
            if !id.is_empty() && !ids.iter().any(|x| x == id) {
                ids.push(id.to_string());
            }
        }
    }
    if ids.is_empty() {
        return svg.to_string();
    }
    let prefix = format!("ed{}_", item_id);
    let mut out = svg.to_string();
    // Replace longer IDs first to avoid partial prefix collisions.
    ids.sort_by_key(|b| std::cmp::Reverse(b.len()));
    for id in ids {
        let new_id = format!("{}{}", prefix, id);
        out = out.replace(&format!("id=\"{}\"", id), &format!("id=\"{}\"", new_id));
        out = out.replace(&format!("id='{}'", id), &format!("id='{}'", new_id));
        out = out.replace(&format!("url(#{})", id), &format!("url(#{})", new_id));
        out = out.replace(&format!("href=\"#{}\"", id), &format!("href=\"#{}\"", new_id));
        out = out.replace(&format!("href='#{}'", id), &format!("href='#{}'", new_id));
        out = out.replace(
            &format!("xlink:href=\"#{}\"", id),
            &format!("xlink:href=\"#{}\"", new_id),
        );
        out = out.replace(
            &format!("xlink:href='#{}'", id),
            &format!("xlink:href='#{}'", new_id),
        );
    }
    out
}

fn extract_sub_nodes(inner_svg: &str, view_box: [f32; 4]) -> Vec<EditorSubNode> {
    let [vx, vy, vw, vh] = view_box;
    let full_svg = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{vx} {vy} {vw} {vh}" width="{vw}" height="{vh}">{}</svg>"#,
        inner_svg
    );
    let Ok(doc) = SvgDoc::from_source(std::path::PathBuf::from("__sub__.svg"), full_svg) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, obj) in doc.objects.iter().enumerate() {
        if out.len() >= 80 {
            break;
        }
        if obj.depth > 5 {
            continue;
        }
        out.push(EditorSubNode {
            obj_id: id,
            label: obj.label.clone(),
            tag: obj.tag.clone(),
            depth: obj.depth + 1,
        });
    }
    out
}
