use crate::svg_doc::SvgDoc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Deserialize)]
struct PersistedEditor {
    canvas_w: f32,
    canvas_h: f32,
    items: Vec<EditorItem>,
    next_id: u64,
}

/// A single transparent image layer produced from an item's raw SVG content.
/// Fragments are emitted in exact z-order, including nested child layers
/// interleaved at their anchor positions.
pub struct EditorRenderFragment {
    pub key: u64,
    pub owner_id: u64,
    pub view_box: [f32; 4],
    pub body: String,
}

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
    pub inner_svg: String,
    pub view_box: [f32; 4],
    pub width: f32,
    pub height: f32,
    pub origin_x: f32,
    pub origin_y: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EditorSubNode {
    pub obj_id: usize,
    pub label: String,
    pub tag: String,
    pub depth: usize,
    /// Parent raw object id (`SvgDoc::objects` index), if any.
    pub parent_obj: Option<usize>,
    /// Byte range of this raw node inside the owning item's `inner_svg`.
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EditorItem {
    pub id: u64,
    pub name: String,
    pub inner_svg: String,
    pub view_box: [f32; 4],
    /// For top-level items: position/size in canvas pixels.
    /// For nested items: position/size in the parent item's viewBox coordinates.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(skip)]
    pub sub_nodes: Vec<EditorSubNode>,
    /// Layers pasted/dragged inside this layer, rendered as nested `<svg>` nodes.
    pub children: Vec<EditorItem>,
    /// Insertion byte offset in the parent's `inner_svg` (`None` = append inside wrapper).
    #[serde(default)]
    pub anchor: Option<usize>,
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
        let valid: HashSet<u64> = self.collect_all_ids().into_iter().collect();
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
        let valid: HashSet<u64> = self.collect_all_ids().into_iter().collect();
        self.selected.retain(|id| valid.contains(id));
        if self.last_selected.map_or(false, |id| !valid.contains(&id)) {
            self.last_selected = None;
        }
        self.gen = self.gen.wrapping_add(1);
        true
    }

    pub fn to_persisted_json(&self) -> String {
        let persisted = PersistedEditor {
            canvas_w: self.canvas_w,
            canvas_h: self.canvas_h,
            items: self.items.clone(),
            next_id: self.next_id,
        };
        serde_json::to_string(&persisted).unwrap_or_default()
    }

    pub fn from_persisted_json(json: &str) -> Option<Self> {
        if json.trim().is_empty() {
            return None;
        }
        let persisted: PersistedEditor = serde_json::from_str(json).ok()?;
        let mut state = EditorState::default();
        state.canvas_w = persisted.canvas_w.max(1.0);
        state.canvas_h = persisted.canvas_h.max(1.0);
        state.items = persisted.items;
        fn refresh(item: &mut EditorItem) {
            item.sub_nodes = extract_sub_nodes(&item.inner_svg, item.view_box);
            for child in &mut item.children {
                refresh(child);
            }
        }
        for item in &mut state.items {
            refresh(item);
        }
        let max_id = state
            .collect_all_ids()
            .into_iter()
            .max()
            .unwrap_or(0);
        state.next_id = persisted.next_id.max(max_id + 1);
        Some(state)
    }

    pub fn render_plan_signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        fn rec(list: &[EditorItem], h: &mut impl Hasher) {
            for it in list {
                it.id.hash(h);
                it.inner_svg.len().hash(h);
                for v in it.view_box {
                    v.to_bits().hash(h);
                }
                it.children.len().hash(h);
                for c in &it.children {
                    c.id.hash(h);
                    c.anchor.unwrap_or(usize::MAX).hash(h);
                }
                rec(&it.children, h);
            }
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        rec(&self.items, &mut h);
        h.finish()
    }

    pub fn abs_rects(&self) -> HashMap<u64, [f32; 4]> {
        let mut map = HashMap::new();
        Self::collect_abs_rec(&self.items, None, &mut map);
        map
    }

    pub fn render_fragments(&self) -> Vec<EditorRenderFragment> {
        let mut out = Vec::new();
        for item in &self.items {
            collect_render_fragments(item, &mut out);
        }
        out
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
            // Auto-generated hash name, unique among current items; wrap in a
            // group so the pasted layer behaves as a real, renameable group.
            let mut salt = id;
            let mut hash = format!("g{:08x}", fnv1a(&scoped_svg, salt) as u32);
            while self.find_by_name(&hash) {
                salt = salt.wrapping_add(0x9e3779b97f4a7c15);
                hash = format!("g{:08x}", fnv1a(&scoped_svg, salt) as u32);
            }
            let wrapped_svg = format!(r#"<g id="{hash}">{scoped_svg}</g>"#);
            let sub_nodes = extract_sub_nodes(&wrapped_svg, c.view_box);
            let x = target_x + (c.origin_x - min_x);
            let y = target_y + (c.origin_y - min_y);
            self.items.push(EditorItem {
                id,
                name: hash,
                inner_svg: wrapped_svg,
                view_box: c.view_box,
                x,
                y,
                w: c.width.max(1.0),
                h: c.height.max(1.0),
                sub_nodes,
                children: Vec::new(),
                anchor: None,
            });
            self.selected.insert(id);
            self.last_selected = Some(id);
            new_ids.push(id);
        }
        self.gen = self.gen.wrapping_add(1);
        new_ids
    }

    pub fn item_name(&self, item_id: u64) -> Option<String> {
        Self::find_ref(&self.items, item_id).map(|i| i.name.clone())
    }

    pub fn rename_item(&mut self, item_id: u64, new_name: &str) -> bool {
        let new_name = new_name.trim();
        if new_name.is_empty() {
            return false;
        }
        let Some(existing) = Self::find_ref(&self.items, item_id) else {
            return false;
        };
        if existing.name == new_name {
            return false;
        }
        self.push_undo();
        let new_id = sanitize_xml_id(new_name);
        let Some(item) = Self::find_item_mut(&mut self.items, item_id) else {
            return false;
        };
        item.name = new_name.to_string();
        // Keep the wrapper `<g id="...">` consistent with the display name.
        if let Some(rest) = item.inner_svg.strip_prefix("<g id=\"") {
            if let Some(end) = rest.find('"') {
                let mut updated = String::with_capacity(item.inner_svg.len() + 8);
                updated.push_str("<g id=\"");
                updated.push_str(&new_id);
                updated.push_str(&rest[end..]);
                item.inner_svg = updated;
            }
        }
        let view_box = item.view_box;
        item.sub_nodes = extract_sub_nodes(&item.inner_svg, view_box);
        self.gen = self.gen.wrapping_add(1);
        true
    }

    /// Move `drag_id` inside the group `group_id` as a nested editable layer.
    /// `target_obj_id` is a raw SVG node of the group (from its `sub_nodes`):
    /// the layer is placed just before that node, or as the last child when the
    /// target is a group. With `None` the layer is appended at the top.
    /// The caller is responsible for pushing undo once per drag gesture.
    pub fn insert_item_into_group(
        &mut self,
        drag_id: u64,
        group_id: u64,
        target_obj_id: Option<usize>,
        place_above: bool,
    ) -> bool {
        if drag_id == group_id {
            return false;
        }
        let mut abs_map = HashMap::new();
        Self::collect_abs_rec(&self.items, None, &mut abs_map);
        let (Some(drag_abs), Some(group_abs)) = (
            abs_map.get(&drag_id).copied(),
            abs_map.get(&group_id).copied(),
        ) else {
            return false;
        };
        let Some(drag_ref) = Self::find_ref(&self.items, drag_id) else {
            return false;
        };
        if Self::contains_id(drag_ref, group_id) {
            return false;
        }
        let Some(group_ref) = Self::find_ref(&self.items, group_id) else {
            return false;
        };
        let group_vb = group_ref.view_box;
        let inner_svg = group_ref.inner_svg.clone();
        let anchor = match target_obj_id {
            Some(obj_id) => raw_insert_offset(&inner_svg, group_vb, obj_id, place_above),
            None => Some(default_anchor(&inner_svg)),
        };
        let Some(anchor) = anchor else {
            return false;
        };
        if Self::find_parent_id(&self.items, drag_id, None) == Some(Some(group_id)) {
            if let Some(drag_ref) = Self::find_ref(&self.items, drag_id) {
                if drag_ref.anchor == Some(anchor) {
                    return false;
                }
            }
        }

        let sx = (group_abs[2] / group_vb[2].max(1e-6)).max(1e-6);
        let sy = (group_abs[3] / group_vb[3].max(1e-6)).max(1e-6);
        let Some(mut drag) = Self::remove_item_rec(&mut self.items, drag_id) else {
            return false;
        };
        drag.x = group_vb[0] + (drag_abs[0] - group_abs[0]) / sx;
        drag.y = group_vb[1] + (drag_abs[1] - group_abs[1]) / sy;
        drag.w = (drag_abs[2] / sx).max(1e-3);
        drag.h = (drag_abs[3] / sy).max(1e-3);
        drag.anchor = Some(anchor);

        let Some(group) = Self::find_item_mut(&mut self.items, group_id) else {
            return false;
        };
        group.children.push(drag);
        self.selected.clear();
        self.selected.insert(drag_id);
        self.last_selected = Some(drag_id);
        self.gen = self.gen.wrapping_add(1);
        true
    }

    /// Move `drag_id` next to `target_id` in the target's sibling list.
    /// `visually_before` means above the target row in the layer tree
    /// (drawn later / higher z-order). Works for top-level reordering as well
    /// as moving layers into/out of groups. The caller is responsible for
    /// pushing undo once per drag gesture.
    pub fn move_item_relative(
        &mut self,
        drag_id: u64,
        target_id: u64,
        visually_before: bool,
    ) -> bool {
        if drag_id == target_id {
            return false;
        }
        let mut abs_map = HashMap::new();
        Self::collect_abs_rec(&self.items, None, &mut abs_map);
        let (Some(drag_abs), Some(_)) = (
            abs_map.get(&drag_id).copied(),
            abs_map.get(&target_id).copied(),
        ) else {
            return false;
        };
        let Some(drag_ref) = Self::find_ref(&self.items, drag_id) else {
            return false;
        };
        if Self::contains_id(drag_ref, target_id) {
            return false;
        }
        let Some(target_ref) = Self::find_ref(&self.items, target_id) else {
            return false;
        };
        let target_anchor = target_ref.anchor;
        let Some(parent_id_opt) = Self::find_parent_id(&self.items, target_id, None) else {
            return false;
        };
        let drag_parent_opt = Self::find_parent_id(&self.items, drag_id, None);
        let same_parent = drag_parent_opt == Some(parent_id_opt);

        // Avoid redundant moves (and status spam) when already adjacent on
        // the requested side.
        if same_parent {
            let positions = match parent_id_opt {
                None => Some((
                    self.items.iter().position(|i| i.id == drag_id),
                    self.items.iter().position(|i| i.id == target_id),
                )),
                Some(pid) => Self::find_ref(&self.items, pid).map(|p| {
                    (
                        p.children.iter().position(|i| i.id == drag_id),
                        p.children.iter().position(|i| i.id == target_id),
                    )
                }),
            };
            if let Some((Some(di), Some(ti))) = positions {
                let anchor_same = match parent_id_opt {
                    None => true,
                    Some(_) => {
                        let d_anchor = drag_ref.anchor;
                        d_anchor == target_anchor
                    }
                };
                if anchor_same {
                    // Vec order is bottom-to-top; display order is reversed.
                    let already_before = di == ti + 1;
                    let already_after = di + 1 == ti;
                    if (visually_before && already_before)
                        || (!visually_before && already_after)
                    {
                        return false;
                    }
                }
            }
        }

        let Some(mut drag) = Self::remove_item_rec(&mut self.items, drag_id) else {
            return false;
        };
        let inserted = match parent_id_opt {
            None => {
                drag.x = drag_abs[0];
                drag.y = drag_abs[1];
                drag.w = drag_abs[2].max(1.0);
                drag.h = drag_abs[3].max(1.0);
                drag.anchor = None;
                if visually_before {
                    Self::insert_after_rec(&mut self.items, target_id, drag).is_ok()
                } else {
                    Self::insert_before_rec(&mut self.items, target_id, drag).is_ok()
                }
            }
            Some(parent_id) => {
                let Some(parent_ref) = Self::find_ref(&self.items, parent_id) else {
                    return false;
                };
                let parent_vb = parent_ref.view_box;
                let parent_abs = abs_map
                    .get(&parent_id)
                    .copied()
                    .unwrap_or([0.0, 0.0, 1.0, 1.0]);
                let sx = (parent_abs[2] / parent_vb[2].max(1e-6)).max(1e-6);
                let sy = (parent_abs[3] / parent_vb[3].max(1e-6)).max(1e-6);
                drag.x = parent_vb[0] + (drag_abs[0] - parent_abs[0]) / sx;
                drag.y = parent_vb[1] + (drag_abs[1] - parent_abs[1]) / sy;
                drag.w = (drag_abs[2] / sx).max(1e-3);
                drag.h = (drag_abs[3] / sy).max(1e-3);
                drag.anchor = target_anchor;
                let Some(parent) = Self::find_item_mut(&mut self.items, parent_id) else {
                    return false;
                };
                if visually_before {
                    Self::insert_after_rec(&mut parent.children, target_id, drag).is_ok()
                } else {
                    Self::insert_before_rec(&mut parent.children, target_id, drag).is_ok()
                }
            }
        };
        if !inserted {
            return false;
        }
        self.selected.clear();
        self.selected.insert(drag_id);
        self.last_selected = Some(drag_id);
        self.gen = self.gen.wrapping_add(1);
        true
    }

    pub fn hit_test(&self, doc_x: f32, doc_y: f32) -> Option<u64> {
        for item in self.items.iter().rev() {
            if let Some(hit) = hit_item(item, None, doc_x, doc_y) {
                return Some(hit);
            }
        }
        None
    }

    pub fn move_selected(&mut self, dx: f32, dy: f32) {
        if self.selected.is_empty() || (dx.abs() < 1e-4 && dy.abs() < 1e-4) {
            return;
        }
        Self::move_list(&mut self.items, &self.selected, dx, dy, 1.0, 1.0);
        self.gen = self.gen.wrapping_add(1);
    }

    fn move_list(
        list: &mut [EditorItem],
        selected: &HashSet<u64>,
        dx: f32,
        dy: f32,
        parent_scale_x: f32,
        parent_scale_y: f32,
    ) {
        for it in list {
            if selected.contains(&it.id) {
                it.x += dx / parent_scale_x.max(1e-6);
                it.y += dy / parent_scale_y.max(1e-6);
                continue;
            }
            let item_abs_w = it.w * parent_scale_x;
            let item_abs_h = it.h * parent_scale_y;
            let child_scale_x = item_abs_w / it.view_box[2].max(1e-6);
            let child_scale_y = item_abs_h / it.view_box[3].max(1e-6);
            Self::move_list(
                &mut it.children,
                selected,
                dx,
                dy,
                child_scale_x,
                child_scale_y,
            );
        }
    }

    /// Return the extra offset needed to snap `rect`'s edges/center to canvas
    /// edges/center and other layers' edges/center when within `threshold`.
    pub fn snap_rect_delta(&self, rect: [f32; 4], threshold: f32) -> (f32, f32) {
        if threshold <= 0.0 {
            return (0.0, 0.0);
        }
        let sel = rect;
        let mut excluded: HashSet<u64> = HashSet::new();
        fn mark_subtree(item: &EditorItem, out: &mut HashSet<u64>) {
            out.insert(item.id);
            for child in &item.children {
                mark_subtree(child, out);
            }
        }
        fn mark_selected(list: &[EditorItem], selected: &HashSet<u64>, out: &mut HashSet<u64>) {
            for it in list {
                if selected.contains(&it.id) {
                    mark_subtree(it, out);
                } else {
                    mark_selected(&it.children, selected, out);
                }
            }
        }
        mark_selected(&self.items, &self.selected, &mut excluded);
        let mut x_targets = vec![0.0_f32, self.canvas_w * 0.5, self.canvas_w];
        let mut y_targets = vec![0.0_f32, self.canvas_h * 0.5, self.canvas_h];
        let mut abs = HashMap::new();
        Self::collect_abs_rec(&self.items, None, &mut abs);
        for (id, rect) in &abs {
            if excluded.contains(id) {
                continue;
            }
            x_targets.push(rect[0]);
            x_targets.push(rect[0] + rect[2] * 0.5);
            x_targets.push(rect[0] + rect[2]);
            y_targets.push(rect[1]);
            y_targets.push(rect[1] + rect[3] * 0.5);
            y_targets.push(rect[1] + rect[3]);
        }
        let sx = sel[0];
        let sy = sel[1];
        let x_edges = [sx, sx + sel[2] * 0.5, sx + sel[2]];
        let y_edges = [sy, sy + sel[3] * 0.5, sy + sel[3]];
        let mut best_x: Option<f32> = None;
        for moving in x_edges {
            for &target in &x_targets {
                let diff = target - moving;
                if diff.abs() <= threshold
                    && best_x.map_or(true, |cur| diff.abs() < cur.abs())
                {
                    best_x = Some(diff);
                }
            }
        }
        let mut best_y: Option<f32> = None;
        for moving in y_edges {
            for &target in &y_targets {
                let diff = target - moving;
                if diff.abs() <= threshold
                    && best_y.map_or(true, |cur| diff.abs() < cur.abs())
                {
                    best_y = Some(diff);
                }
            }
        }
        (best_x.unwrap_or(0.0), best_y.unwrap_or(0.0))
    }

    pub fn copy_selected_as_items(&self) -> Vec<CopiedItem> {
        if self.selected.is_empty() {
            return Vec::new();
        }
        let mut abs = HashMap::new();
        Self::collect_abs_rec(&self.items, None, &mut abs);
        fn rec(
            list: &[EditorItem],
            selected: &HashSet<u64>,
            abs: &HashMap<u64, [f32; 4]>,
            out: &mut Vec<CopiedItem>,
        ) {
            for item in list {
                if selected.contains(&item.id) {
                    if let Some(rect) = abs.get(&item.id).copied() {
                        out.push(CopiedItem {
                            inner_svg: effective_inner_svg(item),
                            view_box: item.view_box,
                            width: rect[2].max(1.0),
                            height: rect[3].max(1.0),
                            origin_x: rect[0],
                            origin_y: rect[1],
                        });
                    }
                } else {
                    rec(&item.children, selected, abs, out);
                }
            }
        }
        let mut out = Vec::new();
        rec(&self.items, &self.selected, &abs, &mut out);
        out
    }

    pub fn duplicate_selected(&mut self, offset: f32) -> Vec<u64> {
        if self.selected.is_empty() || self.items.is_empty() {
            return Vec::new();
        }
        self.push_undo();
        let selected = self.selected.clone();
        let mut new_ids = Vec::new();
        Self::dup_list(
            &mut self.items,
            &selected,
            offset,
            1.0,
            1.0,
            &mut self.next_id,
            &mut new_ids,
        );
        if !new_ids.is_empty() {
            self.selected = new_ids.iter().copied().collect();
            self.last_selected = new_ids.last().copied();
            self.gen = self.gen.wrapping_add(1);
        }
        new_ids
    }

    #[allow(clippy::too_many_arguments)]
    fn dup_list(
        list: &mut Vec<EditorItem>,
        selected: &HashSet<u64>,
        offset: f32,
        parent_scale_x: f32,
        parent_scale_y: f32,
        next_id: &mut u64,
        out: &mut Vec<u64>,
    ) {
        let mut additions = Vec::new();
        for item in list.iter_mut() {
            if selected.contains(&item.id) {
                let mut clone = item.clone();
                clone.x += offset / parent_scale_x.max(1e-6);
                clone.y += offset / parent_scale_y.max(1e-6);
                clone.name = format!("{} copy", item.name);
                Self::reassign_ids(&mut clone, next_id, out);
                additions.push(clone);
            } else {
                let child_scale_x =
                    parent_scale_x * (item.w / item.view_box[2].max(1e-6));
                let child_scale_y =
                    parent_scale_y * (item.h / item.view_box[3].max(1e-6));
                Self::dup_list(
                    &mut item.children,
                    selected,
                    offset,
                    child_scale_x,
                    child_scale_y,
                    next_id,
                    out,
                );
            }
        }
        list.extend(additions);
    }

    fn reassign_ids(item: &mut EditorItem, next_id: &mut u64, out: &mut Vec<u64>) {
        let id = *next_id;
        *next_id += 1;
        item.id = id;
        out.push(id);
        if let Some(rest) = item.inner_svg.strip_prefix("<g id=\"") {
            if let Some(end) = rest.find('"') {
                let unique_id = format!("{}_{}", sanitize_xml_id(&item.name), id);
                let mut updated = String::with_capacity(item.inner_svg.len() + 8);
                updated.push_str("<g id=\"");
                updated.push_str(&unique_id);
                updated.push_str(&rest[end..]);
                item.inner_svg = updated;
            }
        }
        for child in &mut item.children {
            Self::reassign_ids(child, next_id, out);
        }
        let view_box = item.view_box;
        item.sub_nodes = extract_sub_nodes(&item.inner_svg, view_box);
    }

    pub fn add_copied_item_at(
        &mut self,
        copied: &CopiedItem,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        name: Option<String>,
    ) -> u64 {
        self.push_undo();
        let id = self.next_id;
        self.next_id += 1;
        let scoped = scope_svg_ids(&copied.inner_svg, id);
        let mut display_name = name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_default();
        if display_name.is_empty() {
            let mut salt = id;
            display_name = format!("g{:08x}", fnv1a(&scoped, salt) as u32);
            while self.find_by_name(&display_name) {
                salt = salt.wrapping_add(0x9e3779b97f4a7c15);
                display_name = format!("g{:08x}", fnv1a(&scoped, salt) as u32);
            }
        }
        let xml_id = format!("{}_{}", sanitize_xml_id(&display_name), id);
        let wrapped = format!(r#"<g id="{xml_id}">{scoped}</g>"#);
        let sub_nodes = extract_sub_nodes(&wrapped, copied.view_box);
        self.items.push(EditorItem {
            id,
            name: display_name,
            inner_svg: wrapped,
            view_box: copied.view_box,
            x,
            y,
            w: w.max(1.0),
            h: h.max(1.0),
            sub_nodes,
            children: Vec::new(),
            anchor: None,
        });
        self.selected.clear();
        self.selected.insert(id);
        self.last_selected = Some(id);
        self.gen = self.gen.wrapping_add(1);
        id
    }

    pub fn add_generated_svg(
        &mut self,
        name: &str,
        body: &str,
        view_box: [f32; 4],
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) -> u64 {
        self.push_undo();
        let id = self.next_id;
        self.next_id += 1;
        let scoped = scope_svg_ids(body, id);
        let display_name = if name.trim().is_empty() {
            format!("shape-{}", id)
        } else {
            name.trim().to_string()
        };
        let xml_id = format!("{}_{}", sanitize_xml_id(&display_name), id);
        let wrapped = format!(r#"<g id="{xml_id}">{scoped}</g>"#);
        let sub_nodes = extract_sub_nodes(&wrapped, view_box);
        self.items.push(EditorItem {
            id,
            name: display_name,
            inner_svg: wrapped,
            view_box,
            x,
            y,
            w: w.max(1.0),
            h: h.max(1.0),
            sub_nodes,
            children: Vec::new(),
            anchor: None,
        });
        self.selected.clear();
        self.selected.insert(id);
        self.last_selected = Some(id);
        self.gen = self.gen.wrapping_add(1);
        id
    }

    pub fn group_selected(&mut self, name: Option<String>) -> Option<u64> {
        let mut indices: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| self.selected.contains(&it.id))
            .map(|(i, _)| i)
            .collect();
        if indices.is_empty() {
            return None;
        }
        indices.sort_unstable();
        self.push_undo();
        let insert_at = indices[0];
        let mut kids = Vec::new();
        for &idx in indices.iter().rev() {
            let child = self.items.remove(idx);
            kids.push(child);
        }
        kids.reverse();
        let id = self.next_id;
        self.next_id += 1;
        let group_name = name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("group-{id}"));
        let xml_id = format!("{}_{}", sanitize_xml_id(&group_name), id);
        let inner = format!(r#"<g id="{xml_id}"></g>"#);
        let anchor = Some(default_anchor(&inner));
        for child in &mut kids {
            child.anchor = anchor;
        }
        let view_box = [0.0, 0.0, self.canvas_w, self.canvas_h];
        let sub_nodes = extract_sub_nodes(&inner, view_box);
        let group = EditorItem {
            id,
            name: group_name,
            inner_svg: inner,
            view_box,
            x: 0.0,
            y: 0.0,
            w: self.canvas_w,
            h: self.canvas_h,
            sub_nodes,
            children: kids,
            anchor: None,
        };
        self.items.insert(insert_at, group);
        self.selected.clear();
        self.selected.insert(id);
        self.last_selected = Some(id);
        self.gen = self.gen.wrapping_add(1);
        Some(id)
    }

    pub fn ungroup_group_children(&mut self, group_id: u64) -> Vec<u64> {
        let Some(idx) = self.items.iter().position(|i| i.id == group_id) else {
            return Vec::new();
        };
        if self.items[idx].children.is_empty() {
            return Vec::new();
        }
        self.push_undo();
        let group = self.items.remove(idx);
        let group_abs = [group.x, group.y, group.w, group.h];
        let mut new_ids = Vec::new();
        for mut child in group.children {
            let abs = child_abs_rect(group_abs, group.view_box, [child.x, child.y, child.w, child.h]);
            child.x = abs[0];
            child.y = abs[1];
            child.w = abs[2].max(1.0);
            child.h = abs[3].max(1.0);
            child.anchor = None;
            new_ids.push(child.id);
            self.items.push(child);
        }
        // Move newly appended top-level items into the group's old position.
        let added_start = self.items.len() - new_ids.len();
        let added: Vec<EditorItem> = self.items.drain(added_start..).collect();
        for (offset, item) in added.into_iter().enumerate() {
            self.items.insert(idx + offset, item);
        }
        self.selected = new_ids.iter().copied().collect();
        self.last_selected = new_ids.last().copied();
        self.gen = self.gen.wrapping_add(1);
        new_ids
    }

    pub fn align_selected(&mut self, mode: &str) -> bool {
        let selected_items: Vec<&EditorItem> = self
            .items
            .iter()
            .filter(|it| self.selected.contains(&it.id))
            .collect();
        if selected_items.is_empty() {
            return false;
        }
        let target = if selected_items.len() == 1 {
            [0.0, 0.0, self.canvas_w, self.canvas_h]
        } else {
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for it in &selected_items {
                min_x = min_x.min(it.x);
                min_y = min_y.min(it.y);
                max_x = max_x.max(it.x + it.w);
                max_y = max_y.max(it.y + it.h);
            }
            [min_x, min_y, max_x - min_x, max_y - min_y]
        };
        self.push_undo();
        let mut changed = false;
        for item in &mut self.items {
            if !self.selected.contains(&item.id) {
                continue;
            }
            match mode {
                "left" => { item.x = target[0]; changed = true; }
                "center_x" | "center" => { item.x = target[0] + (target[2] - item.w) * 0.5; changed = true; }
                "right" => { item.x = target[0] + target[2] - item.w; changed = true; }
                "top" => { item.y = target[1]; changed = true; }
                "center_y" | "middle" => { item.y = target[1] + (target[3] - item.h) * 0.5; changed = true; }
                "bottom" => { item.y = target[1] + target[3] - item.h; changed = true; }
                _ => {}
            }
        }
        if changed {
            self.gen = self.gen.wrapping_add(1);
        }
        changed
    }

    pub fn distribute_selected(&mut self, horizontal: bool) -> bool {
        let mut ids: Vec<(u64, [f32; 4])> = self
            .items
            .iter()
            .filter(|it| self.selected.contains(&it.id))
            .map(|it| (it.id, [it.x, it.y, it.w, it.h]))
            .collect();
        if ids.len() < 3 {
            return false;
        }
        ids.sort_by(|a, b| {
            if horizontal {
                a.1[0].partial_cmp(&b.1[0]).unwrap_or(std::cmp::Ordering::Equal)
            } else {
                a.1[1].partial_cmp(&b.1[1]).unwrap_or(std::cmp::Ordering::Equal)
            }
        });
        let first = ids[0].1;
        let last = ids[ids.len() - 1].1;
        let span = if horizontal {
            (last[0] + last[2]) - first[0]
        } else {
            (last[1] + last[3]) - first[1]
        };
        let sum_sizes: f32 = ids
            .iter()
            .map(|(_, r)| if horizontal { r[2] } else { r[3] })
            .sum();
        let gap = (span - sum_sizes) / (ids.len() - 1) as f32;
        self.push_undo();
        let mut cursor = if horizontal { first[0] } else { first[1] };
        for (id, rect) in &ids {
            if let Some(item) = self.items.iter_mut().find(|i| i.id == *id) {
                if horizontal {
                    item.x = cursor;
                    cursor += rect[2] + gap;
                } else {
                    item.y = cursor;
                    cursor += rect[3] + gap;
                }
            }
        }
        self.gen = self.gen.wrapping_add(1);
        true
    }

    pub fn bring_selected_to_front(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        self.push_undo();
        fn reorder(list: &mut Vec<EditorItem>, selected: &HashSet<u64>, to_front: bool) {
            let mut picked = Vec::new();
            let mut rest = Vec::new();
            for item in list.drain(..) {
                if selected.contains(&item.id) {
                    picked.push(item);
                } else {
                    rest.push(item);
                }
            }
            *list = if to_front {
                rest.extend(picked);
                rest
            } else {
                picked.extend(rest);
                picked
            };
            for item in list.iter_mut() {
                reorder(&mut item.children, selected, to_front);
            }
        }
        reorder(&mut self.items, &self.selected, true);
        self.gen = self.gen.wrapping_add(1);
    }

    pub fn send_selected_to_back(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        self.push_undo();
        fn reorder(list: &mut Vec<EditorItem>, selected: &HashSet<u64>, to_front: bool) {
            let mut picked = Vec::new();
            let mut rest = Vec::new();
            for item in list.drain(..) {
                if selected.contains(&item.id) {
                    picked.push(item);
                } else {
                    rest.push(item);
                }
            }
            *list = if to_front {
                rest.extend(picked);
                rest
            } else {
                picked.extend(rest);
                picked
            };
            for item in list.iter_mut() {
                reorder(&mut item.children, selected, to_front);
            }
        }
        reorder(&mut self.items, &self.selected, false);
        self.gen = self.gen.wrapping_add(1);
    }

    pub fn set_selected_opacity(&mut self, opacity: f32) -> usize {
        let opacity = opacity.clamp(0.0, 1.0);
        fn apply(item: &mut EditorItem, selected: &HashSet<u64>, opacity: f32, count: &mut usize) {
            if selected.contains(&item.id) {
                let val = format!("{:.3}", opacity);
                if let Some(tag_end) = item.inner_svg.find('>') {
                    let head = &item.inner_svg[..tag_end];
                    if head.starts_with("<g") {
                        if let Some(pos) = head.find("opacity=\"") {
                            let start = pos + 9;
                            if let Some(end_rel) = item.inner_svg[start..].find('"') {
                                let end = start + end_rel;
                                item.inner_svg.replace_range(start..end, &val);
                            }
                        } else {
                            item.inner_svg.insert_str(tag_end, &format!(" opacity=\"{}\"", val));
                        }
                    } else {
                        item.inner_svg = format!(r#"<g opacity="{}">{}</g>"#, val, item.inner_svg);
                    }
                } else {
                    item.inner_svg = format!(r#"<g opacity="{}">{}</g>"#, val, item.inner_svg);
                }
                let vb = item.view_box;
                item.sub_nodes = extract_sub_nodes(&item.inner_svg, vb);
                *count += 1;
            }
            for child in &mut item.children {
                apply(child, selected, opacity, count);
            }
        }
        let selected = self.selected.clone();
        let mut count = 0usize;
        if count == 0 && selected.is_empty() {
            return 0;
        }
        self.push_undo();
        for item in &mut self.items {
            apply(item, &selected, opacity, &mut count);
        }
        if count > 0 {
            self.gen = self.gen.wrapping_add(1);
        }
        count
    }

    pub fn delete_selected(&mut self) -> usize {
        if self.selected.is_empty() {
            return 0;
        }
        self.push_undo();
        let removed = Self::delete_list(&mut self.items, &self.selected);
        self.selected.clear();
        self.last_selected = None;
        self.gen = self.gen.wrapping_add(1);
        removed
    }

    fn delete_list(list: &mut Vec<EditorItem>, selected: &HashSet<u64>) -> usize {
        let before = list.len();
        list.retain(|i| !selected.contains(&i.id));
        let mut removed = before - list.len();
        for it in list.iter_mut() {
            removed += Self::delete_list(&mut it.children, selected);
        }
        removed
    }

    pub fn bring_selected_forward(&mut self) {
        if self.selected.is_empty() || self.items.is_empty() {
            return;
        }
        self.push_undo();
        Self::swap_forward(&mut self.items, &self.selected);
        self.gen = self.gen.wrapping_add(1);
    }

    fn swap_forward(list: &mut [EditorItem], selected: &HashSet<u64>) {
        if list.len() >= 2 {
            for i in (0..list.len() - 1).rev() {
                if selected.contains(&list[i].id) && !selected.contains(&list[i + 1].id) {
                    list.swap(i, i + 1);
                }
            }
        }
        for it in list.iter_mut() {
            Self::swap_forward(&mut it.children, selected);
        }
    }

    pub fn send_selected_backward(&mut self) {
        if self.selected.is_empty() || self.items.is_empty() {
            return;
        }
        self.push_undo();
        Self::swap_backward(&mut self.items, &self.selected);
        self.gen = self.gen.wrapping_add(1);
    }

    fn swap_backward(list: &mut [EditorItem], selected: &HashSet<u64>) {
        if list.len() >= 2 {
            for i in 1..list.len() {
                if selected.contains(&list[i].id) && !selected.contains(&list[i - 1].id) {
                    list.swap(i, i - 1);
                }
            }
        }
        for it in list.iter_mut() {
            Self::swap_backward(&mut it.children, selected);
        }
    }

    pub fn collect_all_ids(&self) -> Vec<u64> {
        fn rec(list: &[EditorItem], out: &mut Vec<u64>) {
            for it in list {
                out.push(it.id);
                rec(&it.children, out);
            }
        }
        let mut out = Vec::new();
        rec(&self.items, &mut out);
        out
    }

    fn find_by_name(&self, name: &str) -> bool {
        fn rec(list: &[EditorItem], name: &str) -> bool {
            list.iter()
                .any(|it| it.name == name || rec(&it.children, name))
        }
        rec(&self.items, name)
    }

    fn find_ref(list: &[EditorItem], id: u64) -> Option<&EditorItem> {
        for it in list {
            if it.id == id {
                return Some(it);
            }
            if let Some(found) = Self::find_ref(&it.children, id) {
                return Some(found);
            }
        }
        None
    }

    fn find_item_mut(list: &mut [EditorItem], id: u64) -> Option<&mut EditorItem> {
        for it in list {
            if it.id == id {
                return Some(it);
            }
            if let Some(found) = Self::find_item_mut(&mut it.children, id) {
                return Some(found);
            }
        }
        None
    }

    fn contains_id(item: &EditorItem, id: u64) -> bool {
        item.id == id || item.children.iter().any(|c| Self::contains_id(c, id))
    }

    fn remove_item_rec(list: &mut Vec<EditorItem>, id: u64) -> Option<EditorItem> {
        if let Some(pos) = list.iter().position(|i| i.id == id) {
            return Some(list.remove(pos));
        }
        for it in list.iter_mut() {
            if let Some(found) = Self::remove_item_rec(&mut it.children, id) {
                return Some(found);
            }
        }
        None
    }

    fn insert_before_rec(
        list: &mut Vec<EditorItem>,
        target_id: u64,
        item: EditorItem,
    ) -> Result<(), EditorItem> {
        if let Some(pos) = list.iter().position(|i| i.id == target_id) {
            list.insert(pos, item);
            return Ok(());
        }
        let mut item = item;
        for e in list.iter_mut() {
            match Self::insert_before_rec(&mut e.children, target_id, item) {
                Ok(()) => return Ok(()),
                Err(back) => item = back,
            }
        }
        Err(item)
    }

    fn insert_after_rec(
        list: &mut Vec<EditorItem>,
        target_id: u64,
        item: EditorItem,
    ) -> Result<(), EditorItem> {
        if let Some(pos) = list.iter().position(|i| i.id == target_id) {
            list.insert(pos + 1, item);
            return Ok(());
        }
        let mut item = item;
        for e in list.iter_mut() {
            match Self::insert_after_rec(&mut e.children, target_id, item) {
                Ok(()) => return Ok(()),
                Err(back) => item = back,
            }
        }
        Err(item)
    }

    fn find_parent_id(list: &[EditorItem], id: u64, parent: Option<u64>) -> Option<Option<u64>> {
        for it in list {
            if it.id == id {
                return Some(parent);
            }
            if let Some(r) = Self::find_parent_id(&it.children, id, Some(it.id)) {
                return Some(r);
            }
        }
        None
    }

    fn collect_abs_rec(
        list: &[EditorItem],
        parent: Option<([f32; 4], [f32; 4])>,
        out: &mut HashMap<u64, [f32; 4]>,
    ) {
        for it in list {
            let abs = match parent {
                None => [it.x, it.y, it.w, it.h],
                Some((p_abs, p_vb)) => child_abs_rect(p_abs, p_vb, [it.x, it.y, it.w, it.h]),
            };
            out.insert(it.id, abs);
            Self::collect_abs_rec(&it.children, Some((abs, it.view_box)), out);
        }
    }

    pub fn ungroup_item(
        &mut self,
        item_id: u64,
        parser: crate::svg_doc::Parser<'_>,
    ) -> Option<Vec<u64>> {
        let idx = self.items.iter().position(|i| i.id == item_id)?;
        let item = self.items[idx].clone();
        if !item.children.is_empty() {
            return None;
        }
        let [vx, vy, vw, vh] = item.view_box;
        let full_svg = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{vx} {vy} {vw} {vh}" width="{vw}" height="{vh}">{}</svg>"#,
            item.inner_svg
        );
        let sub_doc =
            SvgDoc::from_source(std::path::PathBuf::from("__ungroup__.svg"), full_svg).ok()?;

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
                children: Vec::new(),
                anchor: None,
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

    pub fn selection_bounds(&self) -> Option<[f32; 4]> {
        let mut abs_map = HashMap::new();
        Self::collect_abs_rec(&self.items, None, &mut abs_map);
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut any = false;
        for (id, rect) in &abs_map {
            if self.selected.contains(id) {
                any = true;
                min_x = min_x.min(rect[0]);
                min_y = min_y.min(rect[1]);
                max_x = max_x.max(rect[0] + rect[2]);
                max_y = max_y.max(rect[1] + rect[3]);
            }
        }
        if !any {
            return None;
        }
        Some([
            min_x,
            min_y,
            (max_x - min_x).max(1.0),
            (max_y - min_y).max(1.0),
        ])
    }

    pub fn apply_resize_from_snapshot(
        &mut self,
        snapshot: &[EditorItem],
        orig: [f32; 4],
        target: [f32; 4],
    ) {
        let sx = target[2].max(4.0) / orig[2].max(1.0);
        let sy = target[3].max(4.0) / orig[3].max(1.0);
        let mut old_abs = HashMap::new();
        Self::collect_abs_rec(snapshot, None, &mut old_abs);
        Self::resize_list(
            &mut self.items,
            &old_abs,
            &self.selected,
            orig,
            target,
            sx,
            sy,
            None,
        );
        self.gen = self.gen.wrapping_add(1);
    }

    #[allow(clippy::too_many_arguments)]
    fn resize_list(
        list: &mut [EditorItem],
        old_abs: &HashMap<u64, [f32; 4]>,
        selected: &HashSet<u64>,
        orig: [f32; 4],
        target: [f32; 4],
        sx: f32,
        sy: f32,
        parent_map: Option<([f32; 4], [f32; 4])>,
    ) {
        for it in list {
            let old = old_abs
                .get(&it.id)
                .copied()
                .unwrap_or([it.x, it.y, it.w, it.h]);
            if selected.contains(&it.id) {
                let new_abs = [
                    target[0] + (old[0] - orig[0]) * sx,
                    target[1] + (old[1] - orig[1]) * sy,
                    old[2] * sx,
                    old[3] * sy,
                ];
                match parent_map {
                    None => {
                        it.x = new_abs[0];
                        it.y = new_abs[1];
                        it.w = new_abs[2].max(4.0);
                        it.h = new_abs[3].max(4.0);
                    }
                    Some((p_abs, p_vb)) => {
                        let px_scale = (p_abs[2] / p_vb[2].max(1e-6)).max(1e-6);
                        let py_scale = (p_abs[3] / p_vb[3].max(1e-6)).max(1e-6);
                        it.x = p_vb[0] + (new_abs[0] - p_abs[0]) / px_scale;
                        it.y = p_vb[1] + (new_abs[1] - p_abs[1]) / py_scale;
                        it.w = (new_abs[2] / px_scale).max(1e-3);
                        it.h = (new_abs[3] / py_scale).max(1e-3);
                    }
                }
                // Children scale automatically with this item's width/height.
                continue;
            }
            let cur_abs = match parent_map {
                None => [it.x, it.y, it.w, it.h],
                Some((p_abs, p_vb)) => child_abs_rect(p_abs, p_vb, [it.x, it.y, it.w, it.h]),
            };
            Self::resize_list(
                &mut it.children,
                old_abs,
                selected,
                orig,
                target,
                sx,
                sy,
                Some((cur_abs, it.view_box)),
            );
        }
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
        let mut abs_map = HashMap::new();
        Self::collect_abs_rec(&self.items, None, &mut abs_map);
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for rect in abs_map.values() {
            min_x = min_x.min(rect[0]);
            min_y = min_y.min(rect[1]);
            max_x = max_x.max(rect[0] + rect[2]);
            max_y = max_y.max(rect[1] + rect[3]);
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

    pub fn to_svg_string_with_bg(&self, background: Option<&str>) -> String {
        self.to_svg_string_full(background, None)
    }

    pub fn to_svg_string_full(
        &self,
        background: Option<&str>,
        background_image: Option<(&str, [f32; 4])>,
    ) -> String {
        let mut body = String::new();
        if let Some((href, rect)) = background_image {
            body.push_str(&format!(
                r#"<image x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}" preserveAspectRatio="none" href="{}"/>"#,
                rect[0], rect[1], rect[2], rect[3], href
            ));
        }
        if let Some(color) = background {
            body.push_str(&format!(
                r#"<rect x="0" y="0" width="{}" height="{}" fill="{}"/>"#,
                self.canvas_w, self.canvas_h, color
            ));
        }
        for item in &self.items {
            let [vx, vy, vw, vh] = item.view_box;
            body.push_str(&format!(
                r#"<svg x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}" viewBox="{vx} {vy} {vw} {vh}" overflow="visible">{}</svg>"#,
                item.x,
                item.y,
                item.w,
                item.h,
                effective_inner_svg(item)
            ));
        }
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 {} {}" width="{}" height="{}">{}</svg>"#,
            self.canvas_w, self.canvas_h, self.canvas_w, self.canvas_h, body
        )
    }
}

fn child_abs_rect(parent_abs: [f32; 4], parent_vb: [f32; 4], rect: [f32; 4]) -> [f32; 4] {
    let sx = parent_abs[2] / parent_vb[2].max(1e-6);
    let sy = parent_abs[3] / parent_vb[3].max(1e-6);
    [
        parent_abs[0] + (rect[0] - parent_vb[0]) * sx,
        parent_abs[1] + (rect[1] - parent_vb[1]) * sy,
        rect[2] * sx,
        rect[3] * sy,
    ]
}

fn hit_item(
    item: &EditorItem,
    parent: Option<([f32; 4], [f32; 4])>,
    x: f32,
    y: f32,
) -> Option<u64> {
    let abs = match parent {
        None => [item.x, item.y, item.w, item.h],
        Some((p_abs, p_vb)) => child_abs_rect(p_abs, p_vb, [item.x, item.y, item.w, item.h]),
    };
    let mut kids: Vec<&EditorItem> = item.children.iter().collect();
    kids.sort_by_key(|c| c.anchor.unwrap_or(usize::MAX));
    for c in kids.into_iter().rev() {
        if let Some(hit) = hit_item(c, Some((abs, item.view_box)), x, y) {
            return Some(hit);
        }
    }
    if x >= abs[0] && x <= abs[0] + abs[2] && y >= abs[1] && y <= abs[1] + abs[3] {
        return Some(item.id);
    }
    None
}

fn default_anchor(inner_svg: &str) -> usize {
    let trimmed_end = inner_svg.trim_end().len();
    let start = inner_svg.len() - inner_svg.trim_start().len();
    let body = &inner_svg[..trimmed_end];
    if inner_svg.trim_start().starts_with("<g id=\"") && body.ends_with("</g>") {
        if let Some(pos) = body.rfind("</") {
            if pos > start {
                return pos;
            }
        }
    }
    trimmed_end
}

fn effective_inner_svg(item: &EditorItem) -> String {
    if item.children.is_empty() {
        return item.inner_svg.clone();
    }
    let mut children: Vec<(&EditorItem, usize)> = item
        .children
        .iter()
        .map(|c| {
            let off = c
                .anchor
                .unwrap_or_else(|| default_anchor(&item.inner_svg))
                .min(item.inner_svg.len());
            (c, off)
        })
        .collect();
    children.sort_by_key(|(_, off)| *off);
    let mut out = String::with_capacity(item.inner_svg.len() + 256);
    let mut pos = 0usize;
    for (child, off) in children {
        let mut cut = off.max(pos).min(item.inner_svg.len());
        while cut > pos && !item.inner_svg.is_char_boundary(cut) {
            cut -= 1;
        }
        out.push_str(&item.inner_svg[pos..cut]);
        pos = cut;
        let [vx, vy, vw, vh] = child.view_box;
        out.push_str(&format!(
            r#"<svg x="{:.4}" y="{:.4}" width="{:.4}" height="{:.4}" viewBox="{vx} {vy} {vw} {vh}" overflow="visible">{}</svg>"#,
            child.x,
            child.y,
            child.w,
            child.h,
            effective_inner_svg(child)
        ));
    }
    out.push_str(&item.inner_svg[pos..]);
    out
}

fn collect_render_fragments(item: &EditorItem, out: &mut Vec<EditorRenderFragment>) {
    enum Step<'a> {
        Frag(usize, usize),
        Child(&'a EditorItem),
    }
    let mut kids: Vec<(usize, &EditorItem, usize)> = item
        .children
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let anchor = c
                .anchor
                .unwrap_or_else(|| default_anchor(&item.inner_svg))
                .min(item.inner_svg.len());
            (anchor, c, i)
        })
        .collect();
    kids.sort_by_key(|(anchor, _, idx)| (*anchor, *idx));

    let mut steps: Vec<Step> = Vec::new();
    let mut pos = 0usize;
    for (anchor, child, _) in kids {
        let mut a = anchor.max(pos).min(item.inner_svg.len());
        while a < item.inner_svg.len() && !item.inner_svg.is_char_boundary(a) {
            a += 1;
        }
        if a > pos {
            steps.push(Step::Frag(pos, a));
            pos = a;
        }
        steps.push(Step::Child(child));
    }
    if pos < item.inner_svg.len() {
        steps.push(Step::Frag(pos, item.inner_svg.len()));
    }
    if steps.is_empty() && !item.inner_svg.is_empty() {
        steps.push(Step::Frag(0, item.inner_svg.len()));
    }
    let ranges: Vec<(usize, usize)> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Frag(a, b) => Some((*a, *b)),
            _ => None,
        })
        .collect();
    let mut bodies = build_fragment_bodies(&item.inner_svg, item.view_box, &ranges).into_iter();
    let mut frag_index = 0usize;
    for step in steps {
        match step {
            Step::Frag(_, _) => {
                let body = bodies.next().unwrap_or_default();
                let idx = frag_index;
                frag_index += 1;
                if body.is_empty() {
                    continue;
                }
                let mut salt = item.id ^ ((idx as u64).rotate_left(32));
                for v in item.view_box {
                    salt = salt.rotate_left(13) ^ (v.to_bits() as u64);
                }
                let key = fnv1a(&body, salt) ^ item.id.rotate_left(17) ^ (idx as u64);
                out.push(EditorRenderFragment {
                    key,
                    owner_id: item.id,
                    view_box: item.view_box,
                    body,
                });
            }
            Step::Child(child) => collect_render_fragments(child, out),
        }
    }
}

fn is_render_def_tag(tag: &str) -> bool {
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

fn opening_tag_slice(src: &str, start: usize) -> String {
    let bytes = src.as_bytes();
    let mut quote = 0u8;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'>' {
            return src[start..=i].to_string();
        }
        i += 1;
    }
    src[start..].to_string()
}

fn build_fragment_bodies(
    inner_svg: &str,
    view_box: [f32; 4],
    ranges: &[(usize, usize)],
) -> Vec<String> {
    if ranges.is_empty() {
        return Vec::new();
    }
    let prefix = svg_wrap_prefix(view_box);
    let prefix_len = prefix.len();
    let full = format!("{prefix}{inner_svg}</svg>");
    let Ok(doc) = roxmltree::Document::parse(&full) else {
        return ranges.iter().map(|_| String::new()).collect();
    };
    let root = doc.root_element();
    let inner_len = inner_svg.len();

    let mut defs: Vec<(usize, usize)> = Vec::new();
    fn collect_defs(
        node: roxmltree::Node<'_, '_>,
        prefix_len: usize,
        inner_len: usize,
        out: &mut Vec<(usize, usize)>,
    ) {
        for child in node.children() {
            if !child.is_element() {
                continue;
            }
            let tag = child.tag_name().name();
            if matches!(tag, "metadata" | "title" | "desc") {
                continue;
            }
            if is_render_def_tag(tag) {
                let r = child.range();
                let s = r.start.saturating_sub(prefix_len);
                let e = r.end.saturating_sub(prefix_len).min(inner_len);
                if s < e {
                    out.push((s, e));
                }
            } else {
                collect_defs(child, prefix_len, inner_len, out);
            }
        }
    }
    collect_defs(root, prefix_len, inner_len, &mut defs);

    let mut elements: Vec<(usize, usize, String, String)> = Vec::new();
    for node in root.descendants() {
        if node == root || !node.is_element() {
            continue;
        }
        let r = node.range();
        elements.push((
            r.start,
            r.end,
            node.tag_name().name().to_string(),
            opening_tag_slice(&full, r.start),
        ));
    }

    let mut out = Vec::with_capacity(ranges.len());
    for &(start, end) in ranges {
        let slice_start = start.min(inner_len);
        let slice_end = end.min(inner_len);
        if slice_start >= slice_end {
            out.push(String::new());
            continue;
        }
        let raw = &inner_svg[slice_start..slice_end];
        if raw.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let abs_start = prefix_len + slice_start;
        let abs_end = prefix_len + slice_end;
        let mut opens: Vec<(usize, &str)> = Vec::new();
        let mut closes: Vec<(usize, String)> = Vec::new();
        for (ns, ne, tag, open) in &elements {
            if *ns < abs_start && abs_start < *ne {
                opens.push((*ns, open.as_str()));
            }
            if *ns < abs_end && abs_end < *ne {
                closes.push((*ns, tag.clone()));
            }
        }
        opens.sort_by_key(|(start_pos, _)| *start_pos);
        closes.sort_by_key(|(start_pos, _)| std::cmp::Reverse(*start_pos));

        let mut body = String::new();
        for &(ds, de) in &defs {
            let inside = ds >= slice_start && de <= slice_end;
            if !inside && ds < de && de <= inner_len {
                body.push_str(&inner_svg[ds..de]);
            }
        }
        for (_, open) in opens {
            body.push_str(open);
        }
        body.push_str(raw);
        for (_, tag) in closes {
            body.push_str("</");
            body.push_str(&tag);
            body.push('>');
        }
        out.push(body);
    }
    out
}

fn svg_wrap_prefix(view_box: [f32; 4]) -> String {
    let [vx, vy, vw, vh] = view_box;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{vx} {vy} {vw} {vh}" width="{vw}" height="{vh}">"#
    )
}

fn raw_insert_offset(
    inner_svg: &str,
    view_box: [f32; 4],
    target_obj_id: usize,
    place_above: bool,
) -> Option<usize> {
    let prefix = svg_wrap_prefix(view_box);
    let full_svg = format!("{prefix}{inner_svg}</svg>");
    let sub_doc =
        SvgDoc::from_source(std::path::PathBuf::from("__insert_group__.svg"), full_svg).ok()?;
    let target = sub_doc.objects.get(target_obj_id)?;
    let prefix_len = prefix.len();
    let is_group = matches!(target.tag.as_str(), "g" | "a" | "switch");
    let abs_pos = if is_group {
        // Dropping onto a group row inserts inside it, as the top-most child.
        let slice = &sub_doc.source[target.range.clone()];
        if let Some(close) = slice.rfind("</") {
            target.range.start + close
        } else {
            target.range.end
        }
    } else if place_above {
        target.range.end
    } else {
        target.range.start
    };
    let off = abs_pos.saturating_sub(prefix_len).min(inner_svg.len());
    if !inner_svg.is_char_boundary(off) {
        return None;
    }
    Some(off)
}

pub fn copy_objects_from_doc(
    doc: &SvgDoc,
    ids: &[usize],
    parser: crate::svg_doc::Parser<'_>,
) -> Vec<CopiedItem> {
    if ids.is_empty() {
        return Vec::new();
    }
    let svg_str = if ids.len() == 1 {
        let id = ids[0];
        if doc.objects.get(id).is_none() {
            return Vec::new();
        }
        let Some(s) = doc.single_object_svg(id, parser) else {
            return Vec::new();
        };
        s
    } else {
        let Some(s) = doc.combined_svg(ids, parser) else {
            return Vec::new();
        };
        s
    };
    let Ok(sub_doc) = SvgDoc::from_source(doc.path.clone(), svg_str.clone()) else {
        return Vec::new();
    };
    let inner_svg = sub_doc.inner_content();
    if inner_svg.trim().is_empty() {
        return Vec::new();
    }
    let view_box = tight_copied_view_box(&svg_str, sub_doc.view_box, parser);
    let [vx, vy, vw, vh] = view_box;
    vec![CopiedItem {
        inner_svg,
        view_box,
        width: vw.max(1.0),
        height: vh.max(1.0),
        origin_x: vx,
        origin_y: vy,
    }]
}

/// Rasterize the copied SVG once and measure the tight alpha bounding box so
/// pasted layers wrap closely around their visible artwork.
fn tight_copied_view_box(
    svg_str: &str,
    view_box: [f32; 4],
    parser: crate::svg_doc::Parser<'_>,
) -> [f32; 4] {
    let Ok(tree) = parser(svg_str) else {
        return view_box;
    };
    let [vx, vy, vw, vh] = view_box;
    let w = vw.abs().max(1e-6);
    let h = vh.abs().max(1e-6);
    let max_dim = w.max(h);
    let mut scale = (1024.0 / max_dim).clamp(0.05, 4.0);
    let pw = ((w * scale).ceil() as u32).clamp(1, 2048);
    let ph = ((h * scale).ceil() as u32).clamp(1, 2048);
    // Recompute scale if clamping changed the pixel size.
    scale = scale.min(pw as f32 / w).min(ph as f32 / h);
    let Some(mut pixmap) = tiny_skia::Pixmap::new(pw, ph) else {
        return view_box;
    };
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let data = pixmap.data();
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;
    for y in 0..ph {
        for x in 0..pw {
            let alpha = data[((y * pw + x) * 4 + 3) as usize];
            if alpha > 4 {
                found = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if !found {
        return view_box;
    }
    let inv = 1.0 / scale.max(1e-6);
    let tight_w = ((max_x + 1 - min_x) as f32) * inv;
    let tight_h = ((max_y + 1 - min_y) as f32) * inv;
    [
        vx + min_x as f32 * inv,
        vy + min_y as f32 * inv,
        tight_w.max(0.01),
        tight_h.max(0.01),
    ]
}

fn fnv1a(s: &str, salt: u64) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^= salt;
    h = h.wrapping_mul(0x100000001b3);
    h ^ (h >> 32)
}

pub fn sanitize_xml_id(name: &str) -> String {
    let mut out = String::new();
    for (i, ch) in name.chars().enumerate() {
        let valid = if i == 0 {
            ch.is_ascii_alphabetic() || ch == '_'
        } else {
            ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
        };
        if valid {
            out.push(ch);
        } else if i == 0 {
            out.push('_');
            if ch.is_ascii_alphanumeric() {
                out.push(ch);
            }
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("layer");
    }
    out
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
    const MAX_SUB_NODES: usize = 200;
    let prefix = svg_wrap_prefix(view_box);
    let full_svg = format!("{prefix}{inner_svg}</svg>");
    let prefix_len = prefix.len();
    let Ok(doc) = SvgDoc::from_source(std::path::PathBuf::from("__sub__.svg"), full_svg) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, obj) in doc.objects.iter().enumerate() {
        if out.len() >= MAX_SUB_NODES {
            break;
        }
        if obj.depth > 5 {
            continue;
        }
        let start = obj
            .range
            .start
            .saturating_sub(prefix_len)
            .min(inner_svg.len());
        let end = obj
            .range
            .end
            .saturating_sub(prefix_len)
            .min(inner_svg.len());
        out.push(EditorSubNode {
            obj_id: id,
            label: obj.label.clone(),
            tag: obj.tag.clone(),
            depth: obj.depth + 1,
            parent_obj: obj.parent,
            start,
            end,
        });
    }
    out
}
