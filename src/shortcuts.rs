use crate::store::AppStore;
use gpui_kit::Keystroke;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutAction {
    Copy,
    Cut,
    Paste,
    Duplicate,
    SelectAll,
    Undo,
    Redo,
    Delete,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Export,
}

impl ShortcutAction {
    pub const ALL: [ShortcutAction; 12] = [
        ShortcutAction::Copy,
        ShortcutAction::Cut,
        ShortcutAction::Paste,
        ShortcutAction::Duplicate,
        ShortcutAction::SelectAll,
        ShortcutAction::Undo,
        ShortcutAction::Redo,
        ShortcutAction::Delete,
        ShortcutAction::ZoomIn,
        ShortcutAction::ZoomOut,
        ShortcutAction::ZoomReset,
        ShortcutAction::Export,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy",
            Self::Cut => "Cut",
            Self::Paste => "Paste",
            Self::Duplicate => "Duplicate",
            Self::SelectAll => "Select all",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::Delete => "Delete",
            Self::ZoomIn => "Zoom in",
            Self::ZoomOut => "Zoom out",
            Self::ZoomReset => "Reset zoom",
            Self::Export => "Export editor",
        }
    }

    pub fn store_key(self) -> &'static str {
        match self {
            Self::Copy => "shortcut_copy",
            Self::Cut => "shortcut_cut",
            Self::Paste => "shortcut_paste",
            Self::Duplicate => "shortcut_duplicate",
            Self::SelectAll => "shortcut_select_all",
            Self::Undo => "shortcut_undo",
            Self::Redo => "shortcut_redo",
            Self::Delete => "shortcut_delete",
            Self::ZoomIn => "shortcut_zoom_in",
            Self::ZoomOut => "shortcut_zoom_out",
            Self::ZoomReset => "shortcut_zoom_reset",
            Self::Export => "shortcut_export",
        }
    }

    pub fn default_combo(self) -> &'static str {
        match self {
            Self::Copy => "Ctrl+C",
            Self::Cut => "Ctrl+X",
            Self::Paste => "Ctrl+V",
            Self::Duplicate => "Ctrl+D",
            Self::SelectAll => "Ctrl+A",
            Self::Undo => "Ctrl+Z",
            Self::Redo => "Ctrl+Shift+Z",
            Self::Delete => "Delete",
            Self::ZoomIn => "Ctrl+=",
            Self::ZoomOut => "Ctrl+-",
            Self::ZoomReset => "Ctrl+0",
            Self::Export => "Ctrl+E",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ShortcutConfig {
    pub copy: String,
    pub cut: String,
    pub paste: String,
    pub duplicate: String,
    pub select_all: String,
    pub undo: String,
    pub redo: String,
    pub delete: String,
    pub zoom_in: String,
    pub zoom_out: String,
    pub zoom_reset: String,
    pub export: String,
}

impl Default for ShortcutConfig {
    fn default() -> Self {
        Self {
            copy: ShortcutAction::Copy.default_combo().to_string(),
            cut: ShortcutAction::Cut.default_combo().to_string(),
            paste: ShortcutAction::Paste.default_combo().to_string(),
            duplicate: ShortcutAction::Duplicate.default_combo().to_string(),
            select_all: ShortcutAction::SelectAll.default_combo().to_string(),
            undo: ShortcutAction::Undo.default_combo().to_string(),
            redo: ShortcutAction::Redo.default_combo().to_string(),
            delete: ShortcutAction::Delete.default_combo().to_string(),
            zoom_in: ShortcutAction::ZoomIn.default_combo().to_string(),
            zoom_out: ShortcutAction::ZoomOut.default_combo().to_string(),
            zoom_reset: ShortcutAction::ZoomReset.default_combo().to_string(),
            export: ShortcutAction::Export.default_combo().to_string(),
        }
    }
}

impl ShortcutConfig {
    pub fn load(store: Option<&AppStore>) -> Self {
        let mut cfg = Self::default();
        let Some(s) = store else {
            return cfg;
        };
        for action in ShortcutAction::ALL {
            if let Some(val) = s.get(action.store_key()) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    cfg.set(action, trimmed.to_string());
                }
            }
        }
        cfg
    }

    pub fn get(&self, action: ShortcutAction) -> &str {
        match action {
            ShortcutAction::Copy => &self.copy,
            ShortcutAction::Cut => &self.cut,
            ShortcutAction::Paste => &self.paste,
            ShortcutAction::Duplicate => &self.duplicate,
            ShortcutAction::SelectAll => &self.select_all,
            ShortcutAction::Undo => &self.undo,
            ShortcutAction::Redo => &self.redo,
            ShortcutAction::Delete => &self.delete,
            ShortcutAction::ZoomIn => &self.zoom_in,
            ShortcutAction::ZoomOut => &self.zoom_out,
            ShortcutAction::ZoomReset => &self.zoom_reset,
            ShortcutAction::Export => &self.export,
        }
    }

    pub fn set(&mut self, action: ShortcutAction, combo: String) {
        match action {
            ShortcutAction::Copy => self.copy = combo,
            ShortcutAction::Cut => self.cut = combo,
            ShortcutAction::Paste => self.paste = combo,
            ShortcutAction::Duplicate => self.duplicate = combo,
            ShortcutAction::SelectAll => self.select_all = combo,
            ShortcutAction::Undo => self.undo = combo,
            ShortcutAction::Redo => self.redo = combo,
            ShortcutAction::Delete => self.delete = combo,
            ShortcutAction::ZoomIn => self.zoom_in = combo,
            ShortcutAction::ZoomOut => self.zoom_out = combo,
            ShortcutAction::ZoomReset => self.zoom_reset = combo,
            ShortcutAction::Export => self.export = combo,
        }
    }

    pub fn reset(&mut self, action: ShortcutAction) {
        self.set(action, action.default_combo().to_string());
    }

    pub fn save(&self, store: Option<&AppStore>, action: ShortcutAction) {
        if let Some(s) = store {
            s.set(action.store_key(), self.get(action));
        }
    }

    pub fn match_keystroke(&self, keystroke: &Keystroke) -> Option<ShortcutAction> {
        let formatted = format_keystroke(keystroke)?;
        for action in ShortcutAction::ALL {
            if self.get(action).eq_ignore_ascii_case(&formatted) {
                return Some(action);
            }
        }
        None
    }
}

pub fn format_keystroke(keystroke: &Keystroke) -> Option<String> {
    let raw = keystroke.key.trim();
    if raw.is_empty() {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "control" | "shift" | "alt" | "platform" | "super" | "meta" | "capslock"
    ) {
        return None;
    }

    let mut parts: Vec<&str> = Vec::new();
    if keystroke.modifiers.control || keystroke.modifiers.platform {
        parts.push("Ctrl");
    }
    if keystroke.modifiers.shift {
        parts.push("Shift");
    }
    if keystroke.modifiers.alt {
        parts.push("Alt");
    }

    let key_name = match lower.as_str() {
        "delete" => String::from("Delete"),
        "backspace" => String::from("Backspace"),
        "enter" | "return" => String::from("Enter"),
        "escape" | "esc" => String::from("Escape"),
        "space" | " " => String::from("Space"),
        "tab" => String::from("Tab"),
        "left" => String::from("Left"),
        "right" => String::from("Right"),
        "up" => String::from("Up"),
        "down" => String::from("Down"),
        "=" | "plus" => String::from("="),
        "-" | "minus" => String::from("-"),
        "0" => String::from("0"),
        _ if raw.len() == 1 => raw.to_ascii_uppercase(),
        _ => {
            let mut chars = raw.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => return None,
            }
        }
    };

    if parts.is_empty() {
        Some(key_name)
    } else {
        Some(format!("{}+{}", parts.join("+"), key_name))
    }
}
