//! Touch Studio: the iOS touch layout editor (long-press menu, per-button inspector, layouts,
//! import/export).
//!
//! The logic is plain data in and out, as in touch.rs: `Editor::touch` takes a finger in window
//! pixels and returns the signals the game acts on; `touch.rs` draws it and saves the file.

use super::touch::{ACTIONS, HudLayout, Key, LAYOUTS, Placed, find_action};
use std::time::{Duration, Instant};
use winit::event::TouchPhase;

/// The keys a button can be mapped to (names `horizon-ctl key` understands).
pub(super) const KEY_CHOICES: &[&str] = &[
    "w", "a", "s", "d", "e", "q", "r", "f", "g", "h", "b", "c", "m", "t", "n", "v", "1", "2",
    "3", "4", "5", "6", "7", "8", "9", "0", "space", "shift", "ctrl", "tab", "enter", "esc",
    "f1", "f2", "f3", "f4", "f5", "f6", "f11", "left", "right", "up", "down", "slash",
    "backspace", "pageup", "pagedown",
];

/// The reference short side (points) the inspector's width/height numbers are shown in.
pub(super) const SCREEN_SHORT: f32 = 390.0;

/// A visibility preset for the selected button (Amethyst's Always / In game / In menu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Vis {
    Always,
    InGame,
    InMenu,
}

/// A context action shown for the selected button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ctx {
    Edit,
    Copy,
    Delete,
}

/// The long-press menu's items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuItem {
    Exit,
    Save,
    Load,
    SafeArea,
    Add,
    More,
}

pub(super) const MENU_ITEMS: [MenuItem; 6] = [
    MenuItem::Exit,
    MenuItem::Save,
    MenuItem::Load,
    MenuItem::SafeArea,
    MenuItem::Add,
    MenuItem::More,
];

/// The "More" row's items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MoreItem {
    ImportFile,
    ExportFile,
    CopyCode,
    PasteCode,
    Layouts,
    Undo,
    Redo,
}

pub(super) const MORE_ITEMS: [MoreItem; 7] = [
    MoreItem::ImportFile,
    MoreItem::ExportFile,
    MoreItem::CopyCode,
    MoreItem::PasteCode,
    MoreItem::Layouts,
    MoreItem::Undo,
    MoreItem::Redo,
];

/// What the editor asks the game to do beside editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Signal {
    /// Exit the editor, saving the layouts.
    Close,
    /// Save now and keep editing.
    Save,
    /// Reload the layouts from the file.
    Load,
    /// Toggle Extra Settings' Safe Area.
    SafeArea,
}

/// What is selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sel {
    Button(usize),
    Stick,
    Esc,
}

/// The name being typed: for the selected button or for the active layout.
pub(super) struct Rename {
    pub text: String,
    pub layout: bool,
}

/// A button's custom name follows it in the inspector.
/// What a drag does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    Move,
    Resize,
}

/// A snapshot for Undo/Redo.
struct Snap {
    layouts: Vec<HudLayout>,
    names: Vec<String>,
    active: usize,
}

/// The floating property inspector's pieces, in window pixels.
pub(super) struct PanelGeom {
    pub rect: [f32; 4],
    pub header: [f32; 4],
    pub close: [f32; 4],
    pub confirm: [f32; 4],
    pub name: [f32; 4],
    /// width and height steppers: minus / value / plus, index 0 = width, 1 = height.
    pub size_minus: [[f32; 4]; 2],
    pub size_val: [[f32; 4]; 2],
    pub size_plus: [[f32; 4]; 2],
    pub slots: [[f32; 4]; 4],
    pub toggle_rows: [[f32; 4]; 3],
    pub toggle_box: [[f32; 4]; 3],
    pub bg_swatch: [[f32; 4]; 8],
    pub border_minus: [f32; 4],
    pub border_val: [f32; 4],
    pub border_plus: [f32; 4],
    pub bcol_swatch: [[f32; 4]; 8],
    pub radius_minus: [f32; 4],
    pub radius_val: [f32; 4],
    pub radius_plus: [f32; 4],
    pub slider: [f32; 4],
    pub vis: [(Vis, [f32; 4]); 3],
}

/// The layouts manager's pieces.
pub(super) struct LayoutsGeom {
    pub panel: [f32; 4],
    /// index, row rect, rename button, delete button, set-default button.
    pub rows: Vec<(usize, [f32; 4], [f32; 4], [f32; 4], [f32; 4])>,
    pub new_btn: [f32; 4],
    pub copy_btn: [f32; 4],
    pub close_btn: [f32; 4],
}

/// The unit the editor's own parts are measured in: a share of the short side.
fn unit([w, h]: [f32; 2]) -> f32 {
    w.min(h) * 0.15
}

fn inside([x, y, w, h]: [f32; 4], [px, py]: [f32; 2]) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

pub(super) fn tr4(en: &str, zh: &str, ru: &str, ja: &str) -> String {
    let code = crate::lang::code();
    if code.starts_with("zh") {
        zh.to_owned()
    } else if code.starts_with("ru") {
        ru.to_owned()
    } else if code.starts_with("ja") {
        ja.to_owned()
    } else {
        en.to_owned()
    }
}

/// The long-press menu's capsule, along the bottom.
pub(super) fn menu_items(size: [f32; 2]) -> [(MenuItem, [f32; 4]); 6] {
    let u = unit(size);
    let [w, h] = size;
    let bw = u * 1.02;
    let bh = u * 0.46;
    let gap = u * 0.08;
    let total = bw * 6.0 + gap * 5.0;
    let x0 = (w - total) / 2.0;
    let y = h - u * 0.95;
    let mut out = [(MenuItem::Exit, [0.0; 4]); 6];
    for (i, item) in MENU_ITEMS.iter().enumerate() {
        out[i] = (*item, [x0 + i as f32 * (bw + gap), y, bw, bh]);
    }
    out
}

/// The "More" row, just above the capsule.
pub(super) fn more_items(size: [f32; 2]) -> [(MoreItem, [f32; 4]); 7] {
    let u = unit(size);
    let [w, h] = size;
    let bw = u * 0.92;
    let bh = u * 0.44;
    let gap = u * 0.08;
    let total = bw * 7.0 + gap * 6.0;
    let x0 = (w - total) / 2.0;
    let y = h - u * 0.95 - (bh + gap);
    let mut out = [(MoreItem::ImportFile, [0.0; 4]); 7];
    for (i, item) in MORE_ITEMS.iter().enumerate() {
        out[i] = (*item, [x0 + i as f32 * (bw + gap), y, bw, bh]);
    }
    out
}

/// The three action buttons over the selected control: Edit, Copy, Delete.
pub(super) fn context_menu(size: [f32; 2]) -> [(Ctx, [f32; 4]); 3] {
    let u = unit(size);
    let bw = u * 1.15;
    let bh = u * 0.42;
    let gap = u * 0.10;
    let total = bw * 3.0 + gap * 2.0;
    let left = (size[0] - total) / 2.0;
    let y = u * 0.30;
    [
        (Ctx::Edit, [left, y, bw, bh]),
        (Ctx::Copy, [left + bw + gap, y, bw, bh]),
        (Ctx::Delete, [left + (bw + gap) * 2.0, y, bw, bh]),
    ]
}

/// The Add panel and its tiles: every action not on the screen yet.
pub(super) fn picker(size: [f32; 2], placed: &[Placed]) -> ([f32; 4], Vec<(usize, [f32; 4])>) {
    let [w, h] = size;
    let u = unit(size);
    let panel = [w * 0.12, h * 0.08, w * 0.76, h * 0.86];
    let (tw, gap) = (u * 1.65, u * 0.08);
    let columns = (((panel[2] - gap) / (tw + gap)).floor() as usize).max(1);
    let left = panel[0] + (panel[2] - (columns as f32 * (tw + gap) - gap)) / 2.0;
    let missing: Vec<usize> = ACTIONS
        .iter()
        .enumerate()
        .filter(|(_, a)| !placed.iter().any(|p| p.id == a.id))
        .map(|(i, _)| i)
        .collect();
    let top = panel[1] + gap * 3.0 + u * 0.3;
    let rows = missing.len().div_ceil(columns).max(1) as f32;
    let room = panel[1] + panel[3] - gap - top;
    let th = (u * 0.42).min((room - (rows - 1.0) * gap) / rows);
    let tiles = missing
        .into_iter()
        .enumerate()
        .map(|(n, i)| {
            let (col, row) = (n % columns, n / columns);
            let rect = [
                left + col as f32 * (tw + gap),
                top + row as f32 * (th + gap),
                tw,
                th,
            ];
            (i, rect)
        })
        .collect();
    (panel, tiles)
}

/// The key-mapping picker: its panel and tiles (first tile is NONE, then `KEY_CHOICES`).
pub(super) fn key_picker(size: [f32; 2]) -> ([f32; 4], Vec<(Option<&'static str>, [f32; 4])>) {
    let [w, h] = size;
    let u = unit(size);
    let panel = [w * 0.08, h * 0.06, w * 0.84, h * 0.88];
    let cols = 8usize;
    let gap = u * 0.07;
    let count = KEY_CHOICES.len() + 1;
    let rows = count.div_ceil(cols);
    let cell_w = (panel[2] - gap * 2.0 - gap * (cols as f32 - 1.0)) / cols as f32;
    let top = panel[1] + gap * 2.6;
    let cell_h = ((panel[1] + panel[3] - gap * 1.2 - top - gap * (rows as f32 - 1.0))
        / rows as f32)
        .min(u * 0.40);
    let mut out = Vec::with_capacity(count);
    for n in 0..count {
        let col = n % cols;
        let row = n / cols;
        let rect = [
            panel[0] + gap + col as f32 * (cell_w + gap),
            top + row as f32 * (cell_h + gap),
            cell_w,
            cell_h,
        ];
        let key = if n == 0 { None } else { Some(KEY_CHOICES[n - 1]) };
        out.push((key, rect));
    }
    (panel, out)
}

/// The layouts manager panel.
pub(super) fn layouts_panel(size: [f32; 2], count: usize) -> LayoutsGeom {
    let [w, h] = size;
    let u = unit(size);
    let pw = (w * 0.72).min(u * 6.6).max(u * 4.8);
    let row_h = u * 0.42;
    let gap = u * 0.08;
    let n = count.max(1);
    let btn_h = u * 0.42;
    let pad = u * 0.16;
    let head_h = u * 0.40;
    let ph = pad * 2.0
        + head_h
        + gap
        + row_h * n as f32
        + gap * (n as f32 - 1.0)
        + gap
        + btn_h;
    let px = (w - pw) / 2.0;
    let py = (h - ph) / 2.0;
    let panel = [px, py, pw, ph];
    let row_x = px + pad;
    let row_w = pw - pad * 2.0;
    let mut y = py + pad + head_h + gap;
    let b = u * 0.34;
    let mut rows = Vec::new();
    for i in 0..count {
        let row = [row_x, y, row_w, row_h];
        let del = [row_x + row_w - b, y + (row_h - b) / 2.0, b, b];
        let ren = [row_x + row_w - b * 2.0 - gap, y + (row_h - b) / 2.0, b, b];
        let def = [
            row_x + row_w - b * 3.0 - gap * 2.0,
            y + (row_h - b) / 2.0,
            b,
            b,
        ];
        rows.push((i, row, ren, del, def));
        y += row_h + gap;
    }
    let by = y + gap * 0.5;
    let bw = (row_w - gap * 2.0) / 3.0;
    let new_btn = [row_x, by, bw, btn_h];
    let copy_btn = [row_x + bw + gap, by, bw, btn_h];
    let close_btn = [row_x + (bw + gap) * 2.0, by, bw, btn_h];
    LayoutsGeom {
        panel,
        rows,
        new_btn,
        copy_btn,
        close_btn,
    }
}

/// The rename overlay: its text field, Cancel button and Save button.
pub(super) fn rename_panel(size: [f32; 2]) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let u = unit(size);
    let [w, h] = size;
    let box_w = (w * 0.62).min(u * 8.0).max(u * 4.0);
    let left = (w - box_w) / 2.0;
    let field_h = u * 0.6;
    let top = h * 0.30;
    let field = [left, top, box_w, field_h];
    let gap = u * 0.16;
    let bw = (box_w - gap) / 2.0;
    let button_y = top + field_h + gap;
    let cancel = [left, button_y, bw, u * 0.42];
    let save = [left + bw + gap, button_y, bw, u * 0.42];
    (field, cancel, save)
}

fn inspector_origin(size: [f32; 2], pos: Option<[f32; 2]>, w: f32, h: f32) -> [f32; 2] {
    let home = [(size[0] - w) * 0.62, (size[1] - h) * 0.5];
    let [x, y] = pos.unwrap_or(home);
    [
        x.clamp(0.0, (size[0] - w).max(0.0)),
        y.clamp(0.0, (size[1] - h).max(0.0)),
    ]
}

/// Where the draggable property inspector sits for a given top-left position.
pub(super) fn panel(size: [f32; 2], pos: Option<[f32; 2]>) -> PanelGeom {
    let u = unit(size);
    let pad = u * 0.16;
    let gap = u * 0.07;
    let bw = (size[0] * 0.46).min(u * 6.2).max(u * 4.8).min(size[0] - u * 0.2);
    let h_header = u * 0.40;
    let h_name = u * 0.30;
    let h_size = u * 0.30;
    let h_slot = u * 0.34;
    let h_tog = u * 0.26;
    let h_bg = u * 0.32;
    let h_bord = u * 0.28;
    let h_bcol = u * 0.30;
    let h_rad = u * 0.28;
    let h_slider = u * 0.56;
    let h_vis = u * 0.32;
    let bh = pad * 2.0
        + h_header
        + h_name
        + h_size
        + h_slot
        + h_tog * 3.0
        + h_bg
        + h_bord
        + h_bcol
        + h_rad
        + h_slider
        + h_vis
        + gap * 10.0;
    let [x, y] = inspector_origin(size, pos, bw, bh);
    let rect = [x, y, bw, bh];
    let header = [x, y, bw, h_header];
    let btn = h_header * 0.72;
    let close = [x + pad * 0.5, y + (h_header - btn) / 2.0, btn, btn];
    let confirm = [x + bw - pad * 0.5 - btn, y + (h_header - btn) / 2.0, btn, btn];
    let ix = x + pad;
    let iw = bw - pad * 2.0;
    let mut cy = y + pad + h_header + gap;
    let name = [ix, cy, iw, h_name];
    cy += h_name + gap;
    // Size steppers.
    let step = u * 0.24;
    let val_w = u * 0.46;
    let group = step * 2.0 + val_w;
    let gy = cy + (h_size - step) * 0.5;
    let hx = ix + iw - group;
    let wx = hx - group - gap;
    let size_minus = [[wx, gy, step, step], [hx, gy, step, step]];
    let size_val = [[wx + step, gy, val_w, step], [hx + step, gy, val_w, step]];
    let size_plus = [
        [wx + step + val_w, gy, step, step],
        [hx + step + val_w, gy, step, step],
    ];
    cy += h_size + gap;
    // Key slots.
    let slot_w = (iw - gap * 3.0) / 4.0;
    let slots = [
        [ix, cy, slot_w, h_slot],
        [ix + slot_w + gap, cy, slot_w, h_slot],
        [ix + (slot_w + gap) * 2.0, cy, slot_w, h_slot],
        [ix + (slot_w + gap) * 3.0, cy, slot_w, h_slot],
    ];
    cy += h_slot + gap;
    // Toggles.
    let mut toggle_rows = [[0.0; 4]; 3];
    let mut toggle_box = [[0.0; 4]; 3];
    let sw_w = u * 0.46;
    let sw_h = u * 0.24;
    for i in 0..3 {
        toggle_rows[i] = [ix, cy, iw, h_tog];
        toggle_box[i] = [ix + iw - sw_w, cy + (h_tog - sw_h) / 2.0, sw_w, sw_h];
        cy += h_tog;
    }
    cy += gap;
    // Background swatches.
    let sw = u * 0.24;
    let sw_gap = (iw - sw * 8.0) / 7.0;
    let sw_y = cy + (h_bg - sw) / 2.0;
    let mut bg_swatch = [[0.0; 4]; 8];
    for (i, r) in bg_swatch.iter_mut().enumerate() {
        *r = [ix + i as f32 * (sw + sw_gap), sw_y, sw, sw];
    }
    cy += h_bg + gap;
    // Border width stepper.
    let bx = ix + iw - group;
    let by = cy + (h_bord - step) * 0.5;
    let border_minus = [bx, by, step, step];
    let border_val = [bx + step, by, val_w, step];
    let border_plus = [bx + step + val_w, by, step, step];
    cy += h_bord + gap;
    // Border color swatches.
    let bcy = cy + (h_bcol - sw) / 2.0;
    let mut bcol_swatch = [[0.0; 4]; 8];
    for (i, r) in bcol_swatch.iter_mut().enumerate() {
        *r = [ix + i as f32 * (sw + sw_gap), bcy, sw, sw];
    }
    cy += h_bcol + gap;
    // Radius stepper.
    let ry = cy + (h_rad - step) * 0.5;
    let radius_minus = [bx, ry, step, step];
    let radius_val = [bx + step, ry, val_w, step];
    let radius_plus = [bx + step + val_w, ry, step, step];
    cy += h_rad + gap;
    // Opacity slider.
    let slider = [ix, cy + u * 0.36, iw, u * 0.14];
    cy += h_slider + gap;
    // Visibility.
    let vw = (iw - gap * 2.0) / 3.0;
    let vis = [
        (Vis::Always, [ix, cy, vw, h_vis]),
        (Vis::InGame, [ix + vw + gap, cy, vw, h_vis]),
        (Vis::InMenu, [ix + (vw + gap) * 2.0, cy, vw, h_vis]),
    ];
    PanelGeom {
        rect,
        header,
        close,
        confirm,
        name,
        size_minus,
        size_val,
        size_plus,
        slots,
        toggle_rows,
        toggle_box,
        bg_swatch,
        border_minus,
        border_val,
        border_plus,
        bcol_swatch,
        radius_minus,
        radius_val,
        radius_plus,
        slider,
        vis,
    }
}

fn new_button(action: usize) -> Placed {
    Placed {
        id: ACTIONS[action].id.to_owned(),
        x: 0.5,
        y: 0.5,
        size: 0.11,
        aspect: 1.0,
        menu: matches!(ACTIONS[action].key, Key::Wheel(_)),
        label: None,
        opacity: 1.0,
        ingame: true,
        keys: [None, None, None, None],
        toggleable: false,
        pass_through: false,
        swipeable: false,
        bg: 0,
        border: 0.0,
        border_color: 0,
        radius: 0.0,
    }
}

/// The layouts to edit: the saved ones, and the defaults in the empty slots.
pub(super) fn slots(
    saved: &[Option<HudLayout>],
    names: &[String],
    defaults: &HudLayout,
) -> (Vec<HudLayout>, Vec<String>) {
    let layouts = (0..LAYOUTS)
        .map(|i| saved.get(i).cloned().flatten().unwrap_or_else(|| defaults.clone()))
        .collect();
    let names = (0..LAYOUTS)
        .map(|i| names.get(i).cloned().unwrap_or_default())
        .collect();
    (layouts, names)
}

/// The layouts being edited.
pub(super) struct Editor {
    /// Every layout (the defaults where none was saved).
    pub layouts: Vec<HudLayout>,
    /// The layouts' own names (empty: "Layout N").
    pub names: Vec<String>,
    pub active: usize,
    pub selected: Option<Sel>,
    /// The Add panel is open.
    pub picking: bool,
    /// The long-press menu and its More row are open.
    pub menu_open: bool,
    pub more_open: bool,
    /// The layouts manager is open.
    pub layouts_open: bool,
    /// The floating property inspector is open.
    pub inspector_open: bool,
    /// Its top-left, in window pixels, once the player has dragged it.
    pub panel_pos: Option<[f32; 2]>,
    /// The selected button is being renamed, or the active layout.
    pub renaming: Option<Rename>,
    /// The key-mapping picker is open for this slot.
    pub picking_key: Option<usize>,
    /// A short notice under the layout, with when it went up.
    pub toast: Option<(String, Instant)>,
    /// The finger moving the selection, with where it holds it and what it does.
    drag: Option<(u64, Drag, [f32; 2])>,
    /// The finger dragging the inspector's header, with where it took it.
    panel_drag: Option<(u64, [f32; 2])>,
    /// The finger dragging the opacity slider.
    slider: Option<u64>,
    /// A finger on blank space, waiting to become a long press.
    long_press: Option<(u64, [f32; 2], Instant)>,
    /// The selected button as it was before the inspector opened; Cancel puts it back.
    snapshot: Option<(usize, Placed)>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
}

impl Editor {
    pub(super) fn new(layouts: Vec<HudLayout>, names: Vec<String>, active: usize) -> Self {
        let active = active.min(layouts.len().saturating_sub(1));
        let mut names = names;
        names.resize(layouts.len(), String::new());
        Self {
            layouts,
            names,
            active,
            selected: None,
            picking: false,
            menu_open: false,
            more_open: false,
            layouts_open: false,
            inspector_open: false,
            panel_pos: None,
            renaming: None,
            picking_key: None,
            toast: None,
            drag: None,
            panel_drag: None,
            slider: None,
            long_press: None,
            snapshot: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// The layout on the screen.
    pub(super) fn current(&self) -> &HudLayout {
        &self.layouts[self.active]
    }

    fn current_mut(&mut self) -> &mut HudLayout {
        &mut self.layouts[self.active]
    }

    /// Whether a name is being typed in the editor.
    pub(super) fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }

    /// Appends committed text to the name being typed (up to 16 characters).
    pub(super) fn rename_text(&mut self, text: &str) {
        if let Some(rename) = &mut self.renaming {
            let max = if rename.layout { 24 } else { 16 };
            for ch in text.chars().filter(|c| !c.is_control()) {
                if rename.text.chars().count() >= max {
                    break;
                }
                rename.text.push(ch);
            }
        }
    }

    pub(super) fn rename_backspace(&mut self) {
        if let Some(rename) = &mut self.renaming {
            rename.text.pop();
        }
    }

    pub(super) fn rename_cancel(&mut self) {
        self.renaming = None;
    }

    /// Keeps the typed name (empty: back to the button's own name / the layout's default name).
    pub(super) fn rename_confirm(&mut self) {
        let Some(rename) = self.renaming.take() else {
            return;
        };
        let text: String = rename.text.trim().chars().take(24).collect();
        if rename.layout {
            if let Some(slot) = self.names.get_mut(self.active) {
                *slot = text;
            }
            return;
        }
        let Some(Sel::Button(i)) = self.selected else {
            return;
        };
        if let Some(button) = self.current_mut().buttons.get_mut(i) {
            button.label = (!text.is_empty()).then_some(text);
        }
    }

    /// The label the selected button shows now (its own, else its action's).
    pub(super) fn selected_label(&self) -> Option<String> {
        let Some(Sel::Button(i)) = self.selected else {
            return None;
        };
        let button = self.current().buttons.get(i)?;
        Some(
            button
                .label
                .clone()
                .unwrap_or_else(|| find_action(&button.id).map_or("?", |a| a.label).to_owned()),
        )
    }

    fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    fn push_undo(&mut self) {
        self.undo.push(Snap {
            layouts: self.layouts.clone(),
            names: self.names.clone(),
            active: self.active,
        });
        if self.undo.len() > 40 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn restore(&mut self, snap: Snap) {
        self.layouts = snap.layouts;
        self.names = snap.names;
        self.active = snap.active.min(self.layouts.len().saturating_sub(1));
        self.selected = None;
        self.inspector_open = false;
        self.snapshot = None;
        self.drag = None;
        self.slider = None;
        self.picking = false;
        self.picking_key = None;
    }

    fn undo(&mut self) {
        if let Some(snap) = self.undo.pop() {
            let current = Snap {
                layouts: self.layouts.clone(),
                names: self.names.clone(),
                active: self.active,
            };
            self.redo.push(current);
            self.restore(snap);
            self.toast(tr4("Undone", "已撤销", "Отменено", "元に戻した"));
        }
    }

    fn redo(&mut self) {
        if let Some(snap) = self.redo.pop() {
            let current = Snap {
                layouts: self.layouts.clone(),
                names: self.names.clone(),
                active: self.active,
            };
            self.undo.push(current);
            self.restore(snap);
            self.toast(tr4("Redone", "已重做", "Повторено", "やり直した"));
        }
    }

    fn close_inspector(&mut self, keep: bool) {
        if !keep
            && let Some((i, b)) = self.snapshot.take()
            && let Some(slot) = self.current_mut().buttons.get_mut(i)
        {
            *slot = b;
        }
        self.snapshot = None;
        self.inspector_open = false;
        self.panel_drag = None;
        self.slider = None;
    }

    fn set_vis(&mut self, vis: Vis) {
        if let Some(Sel::Button(i)) = self.selected
            && let Some(b) = self.current_mut().buttons.get_mut(i)
        {
            match vis {
                Vis::Always => {
                    b.ingame = true;
                    b.menu = true;
                }
                Vis::InGame => {
                    b.ingame = true;
                    b.menu = false;
                }
                Vis::InMenu => {
                    b.ingame = false;
                    b.menu = true;
                }
            }
        }
    }

    /// Advances timers: a finger held on blank space becomes the long-press menu, a toast goes
    /// away after a few seconds.
    pub(super) fn tick(&mut self, now: Instant) {
        if let Some((_, _, began)) = self.long_press
            && now.duration_since(began) >= Duration::from_millis(450)
        {
            self.long_press = None;
            self.menu_open = true;
            self.more_open = false;
            self.selected = None;
        }
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, at)| now.duration_since(*at) > Duration::from_secs(3))
        {
            self.toast = None;
        }
    }

    /// One finger.
    pub(super) fn touch(
        &mut self,
        id: u64,
        phase: TouchPhase,
        at: [f32; 2],
        size: [f32; 2],
        now: Instant,
        defaults: &HudLayout,
    ) -> Vec<Signal> {
        self.tick(now);
        let mut signals = Vec::new();
        match phase {
            TouchPhase::Started => self.press(id, at, size, now, defaults, &mut signals),
            TouchPhase::Moved => self.moved(id, at, size),
            TouchPhase::Ended | TouchPhase::Cancelled => self.ended(id),
        }
        signals
    }

    fn ended(&mut self, id: u64) {
        if self.long_press.is_some_and(|(f, _, _)| f == id) {
            self.long_press = None;
        }
        if self.panel_drag.is_some_and(|(f, _)| f == id) {
            self.panel_drag = None;
        }
        if self.slider == Some(id) {
            self.slider = None;
        }
        if self.drag.is_some_and(|(f, _, _)| f == id) {
            self.drag = None;
        }
    }

    fn moved(&mut self, id: u64, at: [f32; 2], size: [f32; 2]) {
        if let Some((f, start, _)) = self.long_press
            && f == id
        {
            let d = (at[0] - start[0]).hypot(at[1] - start[1]);
            if d > unit(size) * 0.25 {
                self.long_press = None;
            }
        }
        if let Some((f, offset)) = self.panel_drag
            && f == id
        {
            self.panel_pos = Some([at[0] + offset[0], at[1] + offset[1]]);
            return;
        }
        if self.slider == Some(id) {
            if let Some(Sel::Button(i)) = self.selected {
                let track = panel(size, self.panel_pos).slider;
                let v = ((at[0] - track[0]) / track[2].max(1.0)).clamp(0.0, 1.0);
                if let Some(b) = self.current_mut().buttons.get_mut(i) {
                    b.opacity = (v * 100.0).round() / 100.0;
                }
            }
            return;
        }
        let Some((f, drag, offset)) = self.drag else {
            return;
        };
        if f != id {
            return;
        }
        let [w, h] = size;
        let short = w.min(h);
        let selected = self.selected;
        let layout = self.current_mut();
        match (drag, selected) {
            (Drag::Move, Some(Sel::Button(i))) => {
                let (mut x, mut y) = ((at[0] + offset[0]) / w, (at[1] + offset[1]) / h);
                // Snap to the screen's centre and to the other buttons' centres.
                let snap = 0.012;
                let mut xs: Vec<f32> = vec![0.5];
                let mut ys: Vec<f32> = vec![0.5];
                for (j, b) in layout.buttons.iter().enumerate() {
                    if j != i {
                        xs.push(b.x);
                        ys.push(b.y);
                    }
                }
                if let Some(c) = xs.iter().copied().find(|c| (x - c).abs() <= snap) {
                    x = c;
                }
                if let Some(c) = ys.iter().copied().find(|c| (y - c).abs() <= snap) {
                    y = c;
                }
                if let Some(b) = layout.buttons.get_mut(i) {
                    b.x = x.clamp(0.0, 1.0);
                    b.y = y.clamp(0.0, 1.0);
                }
            }
            (Drag::Move, Some(Sel::Stick)) => {
                let (x, y) = ((at[0] + offset[0]) / w, (at[1] + offset[1]) / h);
                let [_, _, sw, sh] = layout.stick;
                layout.stick[0] = x.clamp(0.0, 1.0 - sw);
                layout.stick[1] = y.clamp(0.0, 1.0 - sh);
            }
            (Drag::Move, Some(Sel::Esc)) => {
                let (x, y) = ((at[0] + offset[0]) / w, (at[1] + offset[1]) / h);
                layout.esc = [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)];
            }
            (Drag::Resize, Some(Sel::Button(i))) => {
                if let Some(b) = layout.buttons.get_mut(i) {
                    let [bx, by, _, _] = b.rect(size);
                    let nw = (at[0] - bx).max(short * 0.06);
                    let nh = (at[1] - by).max(short * 0.06);
                    b.size = (nh / short).clamp(0.02, 0.5);
                    b.aspect = (nw / nh).clamp(0.2, 6.0);
                    b.x = ((bx + nw / 2.0) / w).clamp(0.0, 1.0);
                    b.y = ((by + nh / 2.0) / h).clamp(0.0, 1.0);
                }
            }
            _ => {}
        }
    }

    fn press(
        &mut self,
        id: u64,
        at: [f32; 2],
        size: [f32; 2],
        now: Instant,
        defaults: &HudLayout,
        signals: &mut Vec<Signal>,
    ) {
        if self.renaming.is_some() {
            let (_, cancel, save) = rename_panel(size);
            if inside(cancel, at) {
                self.rename_cancel();
            } else if inside(save, at) {
                self.rename_confirm();
            }
            return;
        }
        if self.picking_key.is_some() {
            let (p, tiles) = key_picker(size);
            if let Some(&(key, _)) = tiles.iter().find(|(_, r)| inside(*r, at)) {
                if let Some(slot) = self.picking_key.take()
                    && let Some(Sel::Button(i)) = self.selected
                    && let Some(b) = self.current_mut().buttons.get_mut(i)
                {
                    b.keys[slot] = key.map(str::to_owned);
                }
            } else {
                self.picking_key = None;
            }
            if !inside(p, at) {
                self.picking_key = None;
            }
            return;
        }
        if self.menu_open {
            if self.more_open {
                if let Some(&(item, _)) = more_items(size).iter().find(|(_, r)| inside(*r, at)) {
                    match item {
                        MoreItem::ImportFile => {
                            // iOS: the system file picker; the file picked is copied over
                            // layout-import.json and imported once the picker closes.
                            #[cfg(target_os = "ios")]
                            {
                                if horizon_threads::ios_picker::pick_layout() {
                                    self.toast(tr4(
                                        "Choose a layout file",
                                        "选择键位文件",
                                        "Выберите файл раскладки",
                                        "レイアウトファイルを選択",
                                    ));
                                    return;
                                }
                            }
                            self.import_file(defaults);
                        }
                        MoreItem::ExportFile => {
                            let text = super::touch::export_layouts_json(
                                &self.layouts,
                                self.active,
                                &self.names,
                            );
                            if std::fs::write("layout-export.json", text).is_ok() {
                                self.toast(tr4(
                                    "Exported to layout-export.json",
                                    "已导出到 layout-export.json",
                                    "Сохранено в layout-export.json",
                                    "layout-export.json に書き出しました",
                                ));
                            } else {
                                self.toast(tr4(
                                    "Export failed",
                                    "导出失败",
                                    "Ошибка экспорта",
                                    "書き出しに失敗",
                                ));
                            }
                        }
                        MoreItem::CopyCode => {
                            let text = super::touch::export_layouts_json(
                                &self.layouts,
                                self.active,
                                &self.names,
                            );
                            let code = super::touch::encode_code(&text);
                            super::touch::copy_text(&code);
                            self.toast(tr4(
                                "Share code copied",
                                "分享码已复制",
                                "Код скопирован",
                                "共有コードをコピーしました",
                            ));
                        }
                        MoreItem::PasteCode => {
                            if let Some(code) = super::touch::paste_text()
                                && let Some(text) = super::touch::decode_code(&code)
                                && let Some((layouts, active, names)) =
                                    super::touch::import_layouts_json(&text, defaults)
                            {
                                self.push_undo();
                                self.apply_import(layouts, active, names, defaults);
                                self.toast(tr4(
                                    "Imported from clipboard",
                                    "已从剪贴板导入",
                                    "Импортировано из буфера",
                                    "クリップボードから読み込みました",
                                ));
                            } else {
                                self.toast(tr4(
                                    "No valid layout code on the clipboard",
                                    "剪贴板里没有有效的分享码",
                                    "В буфере нет кода",
                                    "クリップボードに有効なコードがありません",
                                ));
                            }
                        }
                        MoreItem::Layouts => {
                            self.layouts_open = true;
                            self.menu_open = false;
                            self.more_open = false;
                        }
                        MoreItem::Undo => self.undo(),
                        MoreItem::Redo => self.redo(),
                    }
                    return;
                }
            }
            if let Some(&(item, _)) = menu_items(size).iter().find(|(_, r)| inside(*r, at)) {
                match item {
                    MenuItem::Exit => {
                        signals.push(Signal::Close);
                        self.menu_open = false;
                        self.more_open = false;
                    }
                    MenuItem::Save => {
                        signals.push(Signal::Save);
                        self.menu_open = false;
                        self.more_open = false;
                    }
                    MenuItem::Load => {
                        signals.push(Signal::Load);
                        self.menu_open = false;
                        self.more_open = false;
                    }
                    MenuItem::SafeArea => {
                        signals.push(Signal::SafeArea);
                        self.menu_open = false;
                        self.more_open = false;
                    }
                    MenuItem::Add => {
                        self.picking = true;
                        self.menu_open = false;
                        self.more_open = false;
                    }
                    MenuItem::More => self.more_open = true,
                }
                return;
            }
            self.menu_open = false;
            self.more_open = false;
            return;
        }
        if self.layouts_open {
            let g = layouts_panel(size, self.layouts.len());
            if !inside(g.panel, at) {
                self.layouts_open = false;
                return;
            }
            if inside(g.new_btn, at) {
                if self.layouts.len() < LAYOUTS {
                    self.push_undo();
                    self.layouts.push(defaults.clone());
                    self.names.push(String::new());
                    self.active = self.layouts.len() - 1;
                    self.selected = None;
                } else {
                    self.toast(tr4(
                        "All layout slots are in use",
                        "布局槽位已满",
                        "Все слоты заняты",
                        "レイアウト枠がいっぱいです",
                    ));
                }
                return;
            }
            if inside(g.copy_btn, at) {
                if self.layouts.len() < LAYOUTS {
                    self.push_undo();
                    let copy = self.current().clone();
                    let name = self.names[self.active].clone();
                    self.layouts.push(copy);
                    self.names.push(name);
                    self.active = self.layouts.len() - 1;
                    self.selected = None;
                } else {
                    self.toast(tr4(
                        "All layout slots are in use",
                        "布局槽位已满",
                        "Все слоты заняты",
                        "レイアウト枠がいっぱいです",
                    ));
                }
                return;
            }
            if inside(g.close_btn, at) {
                self.layouts_open = false;
                return;
            }
            if let Some(&(i, _, ren, del, def)) =
                g.rows.iter().find(|(_, row, _, _, _)| inside(*row, at))
            {
                if inside(del, at) {
                    if self.layouts.len() > 1 {
                        self.push_undo();
                        self.layouts.remove(i);
                        self.names.remove(i);
                        self.active = self.active.min(self.layouts.len() - 1);
                        self.selected = None;
                    } else {
                        self.toast(tr4(
                            "Keep at least one layout",
                            "至少保留一个布局",
                            "Нужен хотя бы один вариант",
                            "レイアウトは1つ以上必要です",
                        ));
                    }
                    return;
                }
                if inside(ren, at) {
                    self.renaming = Some(Rename {
                        text: self.names.get(i).cloned().unwrap_or_default(),
                        layout: true,
                    });
                    self.active = i;
                    return;
                }
                if inside(def, at) {
                    self.push_undo();
                    self.active = i;
                    self.toast(tr4(
                        "Set as the layout in use",
                        "已设为当前默认布局",
                        "Выбран для игры",
                        "使用中のレイアウトにしました",
                    ));
                    return;
                }
                self.active = i;
                self.selected = None;
                return;
            }
            return;
        }
        if self.picking {
            let (p, tiles) = picker(size, &self.current().buttons);
            if let Some(&(action, _)) = tiles.iter().find(|(_, r)| inside(*r, at)) {
                self.push_undo();
                let buttons = &mut self.current_mut().buttons;
                buttons.push(new_button(action));
                self.selected = Some(Sel::Button(buttons.len() - 1));
                self.picking = false;
            } else if !inside(p, at) {
                self.picking = false;
            }
            return;
        }
        if self.inspector_open {
            self.press_inspector(id, at, size);
            return;
        }
        if let Some(Sel::Button(i)) = self.selected
            && let Some(&(action, _)) = context_menu(size).iter().find(|(_, r)| inside(*r, at))
        {
            match action {
                Ctx::Edit => self.open_inspector(),
                Ctx::Copy => {
                    if let Some(mut copy) = self.current().buttons.get(i).cloned() {
                        self.push_undo();
                        copy.x = (copy.x + 0.04).min(1.0);
                        copy.y = (copy.y + 0.04).min(1.0);
                        let buttons = &mut self.current_mut().buttons;
                        buttons.push(copy);
                        self.selected = Some(Sel::Button(buttons.len() - 1));
                    }
                }
                Ctx::Delete => {
                    self.push_undo();
                    self.current_mut().buttons.remove(i);
                    self.selected = None;
                }
            }
            return;
        }
        // The resize handle of the selected button.
        if let Some(Sel::Button(i)) = self.selected
            && let Some(b) = self.current().buttons.get(i)
        {
            let [bx, by, bw, bh] = b.rect(size);
            let r = unit(size) * 0.36;
            let handle = [bx + bw - r * 0.5, by + bh - r * 0.5, r, r];
            if inside(handle, at) {
                self.push_undo();
                self.drag = Some((id, Drag::Resize, [0.0, 0.0]));
                return;
            }
        }
        let [w, h] = size;
        let layout = self.current();
        let hit = if inside(layout.esc_rect(size), at) {
            Some(Sel::Esc)
        } else if let Some(i) = layout.buttons.iter().rposition(|b| inside(b.rect(size), at)) {
            Some(Sel::Button(i))
        } else if inside(layout.stick_rect(size), at) {
            Some(Sel::Stick)
        } else {
            None
        };
        if let Some(sel) = hit {
            let grip = match sel {
                Sel::Button(i) => {
                    let [x, y, bw, bh] = layout.buttons[i].rect(size);
                    [x + bw / 2.0 - at[0], y + bh / 2.0 - at[1]]
                }
                Sel::Esc => [layout.esc[0] * w - at[0], layout.esc[1] * h - at[1]],
                Sel::Stick => [
                    layout.stick[0] * w - at[0],
                    layout.stick[1] * h - at[1],
                ],
            };
            self.push_undo();
            self.selected = Some(sel);
            self.drag = Some((id, Drag::Move, grip));
            self.picking = false;
        } else {
            self.selected = None;
            self.long_press = Some((id, at, now));
        }
    }

    fn press_inspector(&mut self, id: u64, at: [f32; 2], size: [f32; 2]) {
        let pg = panel(size, self.panel_pos);
        if inside(pg.close, at) {
            self.close_inspector(false);
            return;
        }
        if inside(pg.confirm, at) {
            self.close_inspector(true);
            return;
        }
        if inside(pg.header, at) {
            self.panel_drag = Some((id, [pg.rect[0] - at[0], pg.rect[1] - at[1]]));
            return;
        }
        let Some(Sel::Button(i)) = self.selected else {
            self.close_inspector(true);
            return;
        };
        if inside(pg.name, at) {
            let label = self.selected_label().unwrap_or_default();
            self.renaming = Some(Rename {
                text: label,
                layout: false,
            });
            return;
        }
        for k in 0..2 {
            if inside(pg.size_minus[k], at) || inside(pg.size_plus[k], at) {
                let plus = inside(pg.size_plus[k], at);
                let f = if plus { 1.08 } else { 1.0 / 1.08 };
                if let Some(b) = self.current_mut().buttons.get_mut(i) {
                    if k == 0 {
                        b.aspect = (b.aspect * f).clamp(0.2, 6.0);
                    } else {
                        b.size = (b.size * f).clamp(0.02, 0.5);
                    }
                }
                return;
            }
        }
        for slot in 0..4 {
            if inside(pg.slots[slot], at) {
                self.picking_key = Some(slot);
                return;
            }
        }
        for k in 0..3 {
            if inside(pg.toggle_rows[k], at) {
                if let Some(b) = self.current_mut().buttons.get_mut(i) {
                    match k {
                        0 => b.toggleable = !b.toggleable,
                        1 => b.pass_through = !b.pass_through,
                        _ => b.swipeable = !b.swipeable,
                    }
                }
                return;
            }
        }
        for (k, r) in pg.bg_swatch.iter().enumerate() {
            if inside(*r, at) {
                if let Some(b) = self.current_mut().buttons.get_mut(i) {
                    b.bg = super::touch::BG_COLORS[k];
                }
                return;
            }
        }
        for (k, r) in pg.bcol_swatch.iter().enumerate() {
            if inside(*r, at) {
                if let Some(b) = self.current_mut().buttons.get_mut(i) {
                    b.border_color = super::touch::BG_COLORS[k];
                }
                return;
            }
        }
        if inside(pg.border_minus, at) || inside(pg.border_plus, at) {
            let plus = inside(pg.border_plus, at);
            if let Some(b) = self.current_mut().buttons.get_mut(i) {
                b.border = (b.border + if plus { 1.0 } else { -1.0 }).clamp(0.0, 12.0);
            }
            return;
        }
        if inside(pg.radius_minus, at) || inside(pg.radius_plus, at) {
            let plus = inside(pg.radius_plus, at);
            if let Some(b) = self.current_mut().buttons.get_mut(i) {
                b.radius = (b.radius + if plus { 0.05 } else { -0.05 }).clamp(0.0, 0.5);
            }
            return;
        }
        let u = unit(size);
        let hit = [
            pg.slider[0],
            pg.slider[1] - u * 0.16,
            pg.slider[2],
            pg.slider[3] + u * 0.32,
        ];
        if inside(hit, at) {
            self.slider = Some(id);
            let v = ((at[0] - pg.slider[0]) / pg.slider[2].max(1.0)).clamp(0.0, 1.0);
            if let Some(b) = self.current_mut().buttons.get_mut(i) {
                b.opacity = (v * 100.0).round() / 100.0;
            }
            return;
        }
        if let Some(&(vis, _)) = pg.vis.iter().find(|(_, r)| inside(*r, at)) {
            self.set_vis(vis);
            return;
        }
        if inside(pg.rect, at) {
            return;
        }
        // Tapping outside the inspector keeps what was changed and closes it.
        self.close_inspector(true);
    }

    fn open_inspector(&mut self) {
        if let Some(Sel::Button(i)) = self.selected
            && let Some(b) = self.current().buttons.get(i).cloned()
        {
            self.push_undo();
            self.snapshot = Some((i, b));
            self.inspector_open = true;
            self.panel_pos = None;
        }
    }

    /// "Import File": the layouts in `layout-import.json` (in the game folder), when it reads.
    fn import_file(&mut self, defaults: &HudLayout) {
        if let Ok(text) = std::fs::read_to_string("layout-import.json")
            && let Some((layouts, active, names)) = super::touch::import_layouts_json(&text, defaults)
        {
            self.push_undo();
            self.apply_import(layouts, active, names, defaults);
            self.toast(tr4(
                "Imported",
                "已导入",
                "Импортировано",
                "インポートしました",
            ));
        } else {
            self.toast(tr4(
                "layout-import.json not found or invalid",
                "找不到 layout-import.json 或格式不对",
                "layout-import.json не найден или неверен",
                "layout-import.json がないか壊れています",
            ));
        }
    }

    /// iOS: a layout file was chosen in the system file picker (the picker's delegate copied
    /// it over `layout-import.json`): import it, as Import File does.
    #[cfg(target_os = "ios")]
    pub(super) fn poll_picked_file(&mut self, defaults: &HudLayout) {
        if horizon_threads::ios_picker::take_picked() {
            self.import_file(defaults);
        }
    }

    fn apply_import(
        &mut self,
        mut layouts: Vec<HudLayout>,
        active: usize,
        mut names: Vec<String>,
        defaults: &HudLayout,
    ) {
        while layouts.len() < LAYOUTS {
            layouts.push(defaults.clone());
        }
        layouts.truncate(LAYOUTS);
        while names.len() < layouts.len() {
            names.push(String::new());
        }
        names.truncate(layouts.len());
        self.active = active.min(layouts.len().saturating_sub(1));
        self.layouts = layouts;
        self.names = names;
        self.selected = None;
    }
}
