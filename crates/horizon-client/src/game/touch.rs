//! Touch controls (Horizon's own; the iOS build, docs/ios.md): fingers on the glass become the
//! inputs the game already takes.
//!
//! - **In a screen** (title, menus, inventories) a finger is the mouse. A tap is a left click
//!   where it lands. A quick vertical swipe scrolls. A sideways drag, or a drag after holding
//!   still for a moment, is a left button drag (sliders, scroll bars). A second finger tapped
//!   while the first rests is a right click at the first finger.
//! - **In the world** the left of the screen is a floating move stick, the buttons are the
//!   controller's (pad.rs merges them as one more pad), and a finger anywhere else turns the view
//!   like a grabbed mouse. A finger on a button turns the view too, so mining follows the thumb.
//!
//! The logic here is plain data in and out (`Controls::touch` returns what the game should do),
//! so it is tested without a window.

use super::event_loop::EventLoopCtl;
use super::{Game, Screen, input_trace};
use horizon_client::gamepad::{Button, PadState};
use horizon_client::hud::{HudAtlas, HudBatch, rgba};
use std::time::{Duration, Instant};
use winit::event::{
    DeviceId, ElementState, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent,
};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

/// A press held this long without moving becomes a drag instead of a scroll.
const HOLD: Duration = Duration::from_millis(220);
/// Finger travel per degree-ish of turn, against a mouse's counts.
const LOOK_SCALE: f64 = 0.55;
/// The move stick past this many radii holds sprint.
const SPRINT_AT: f32 = 1.6;

/// What a button on the glass does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Key {
    Pad(Button),
    /// 0 is the left trigger (use), 1 the right (attack).
    Trigger(usize),
    /// Keyboard keys (`horizon-ctl key`'s names), held in order while the finger stays: F1, F3,
    /// or a debug combination such as F3 then G.
    Keys(&'static [&'static str]),
    /// A mouse button held while the finger stays (MouseHandler).
    Mouse(MouseButton),
    /// A wheel notch, sent when the finger goes down.
    Wheel(f32),
    /// Turns the virtual mouse (a visible pointer moved by a finger) on or off.
    VirtualMouse,
    /// Hides the buttons; the button that does it stays to bring them back.
    HideControls,
    /// Shows or puts away the system keyboard.
    Keyboard,
}

/// One action a touch button can have.
pub(super) struct Action {
    /// Its name in `touch-controls.json`.
    pub id: &'static str,
    /// On the button.
    pub label: &'static str,
    /// In Edit HUD's Add list.
    pub name: &'static str,
    pub key: Key,
}

const fn action(id: &'static str, label: &'static str, name: &'static str, key: Key) -> Action {
    Action {
        id,
        label,
        name,
        key,
    }
}

/// Every action, in Edit HUD's order. The controller's buttons go through the virtual pad (their
/// bindings: docs/controllers.md); the others press keyboard keys.
pub(super) const ACTIONS: &[Action] = &[
    action("jump", "Jump", "Jump", Key::Pad(Button::South)),
    action("sneak", "Sneak", "Sneak", Key::Pad(Button::RightStick)),
    action("use", "Use", "Use / place", Key::Trigger(0)),
    action("hit", "Hit", "Attack / mine", Key::Trigger(1)),
    action("inventory", "Inv", "Inventory", Key::Pad(Button::North)),
    action("chat", "Chat", "Chat", Key::Pad(Button::DPadRight)),
    action("drop", "Drop", "Drop item", Key::Pad(Button::East)),
    action("camera", "Cam", "Camera (F5)", Key::Pad(Button::DPadUp)),
    action("hotbar_previous", "<", "Hotbar left", Key::Pad(Button::LeftBumper)),
    action("hotbar_next", ">", "Hotbar right", Key::Pad(Button::RightBumper)),
    action("sprint", "Run", "Sprint", Key::Pad(Button::LeftStick)),
    action("swap_hands", "Swap", "Swap hands", Key::Pad(Button::West)),
    action("pick_block", "Pick", "Pick block", Key::Pad(Button::DPadLeft)),
    action("advancements", "Adv", "Advancements", Key::Pad(Button::DPadDown)),
    action("player_list", "List", "Player list", Key::Pad(Button::Select)),
    action("command", "/", "Command (/)", Key::Keys(&["slash"])),
    action("hotbar_1", "1", "Hotbar slot 1", Key::Keys(&["1"])),
    action("hotbar_2", "2", "Hotbar slot 2", Key::Keys(&["2"])),
    action("hotbar_3", "3", "Hotbar slot 3", Key::Keys(&["3"])),
    action("hotbar_4", "4", "Hotbar slot 4", Key::Keys(&["4"])),
    action("hotbar_5", "5", "Hotbar slot 5", Key::Keys(&["5"])),
    action("hotbar_6", "6", "Hotbar slot 6", Key::Keys(&["6"])),
    action("hotbar_7", "7", "Hotbar slot 7", Key::Keys(&["7"])),
    action("hotbar_8", "8", "Hotbar slot 8", Key::Keys(&["8"])),
    action("hotbar_9", "9", "Hotbar slot 9", Key::Keys(&["9"])),
    action("f1", "F1", "F1 Hide HUD", Key::Keys(&["f1"])),
    action("f2", "F2", "F2 Screenshot", Key::Keys(&["f2"])),
    action("f3", "F3", "F3 Debug", Key::Keys(&["f3"])),
    action("f3_b", "F3+B", "F3+B Hitboxes", Key::Keys(&["f3", "b"])),
    action("f3_g", "F3+G", "F3+G Chunks", Key::Keys(&["f3", "g"])),
    action("f3_h", "F3+H", "F3+H Tooltips", Key::Keys(&["f3", "h"])),
    action("f3_n", "F3+N", "F3+N Spectator", Key::Keys(&["f3", "n"])),
    action("f3_t", "F3+T", "F3+T Packs", Key::Keys(&["f3", "t"])),
    action("f3_f4", "F3+F4", "F3+F4 Modes", Key::Keys(&["f3", "f4"])),
    // Simple Voice Chat (voice_chat.rs): its menu, push to talk while held, and mute.
    action("voice_menu", "VC", "VC menu", Key::Keys(&[super::voice_chat::TOUCH_MENU])),
    action("voice_talk", "Talk", "VC talk (hold)", Key::Keys(&[super::voice_chat::TOUCH_TALK])),
    action("voice_mute", "Mic", "VC mute", Key::Keys(&[super::voice_chat::TOUCH_MUTE])),
    // Keyboard keys for native mods' keys (Options > Mods > a mod's keys): the ones the mods
    // built into the iOS app use by default. A button holds its key while the finger stays.
    action("key_b", "B", "Key B (mods)", Key::Keys(&["b"])),
    action("key_c", "C", "Key C (mods)", Key::Keys(&["c"])),
    action("key_e", "E", "Key E (mods)", Key::Keys(&["e"])),
    action("key_g", "G", "Key G (mods)", Key::Keys(&["g"])),
    action("key_h", "H", "Key H (mods)", Key::Keys(&["h"])),
    action("key_i", "I", "Key I (mods)", Key::Keys(&["i"])),
    action("key_j", "J", "Key J (mods)", Key::Keys(&["j"])),
    action("key_k", "K", "Key K (mods)", Key::Keys(&["k"])),
    action("key_m", "M", "Key M (mods)", Key::Keys(&["m"])),
    action("key_n", "N", "Key N (mods)", Key::Keys(&["n"])),
    action("key_o", "O", "Key O (mods)", Key::Keys(&["o"])),
    action("key_p", "P", "Key P (mods)", Key::Keys(&["p"])),
    action("key_r", "R", "Key R (mods)", Key::Keys(&["r"])),
    action("key_u", "U", "Key U (mods)", Key::Keys(&["u"])),
    action("key_v", "V", "Key V (mods)", Key::Keys(&["v"])),
    action("key_x", "X", "Key X (mods)", Key::Keys(&["x"])),
    action("key_y", "Y", "Key Y (mods)", Key::Keys(&["y"])),
    action("key_z", "Z", "Key Z (mods)", Key::Keys(&["z"])),
    action("key_tab", "Tab", "Key Tab (mods)", Key::Keys(&["tab"])),
    // The key-mouse preset (touch_preset.json): movement and the missing keyboard keys.
    action("key_w", "W", "Key W", Key::Keys(&["w"])),
    action("key_a", "A", "Key A", Key::Keys(&["a"])),
    action("key_s", "S", "Key S", Key::Keys(&["s"])),
    action("key_d", "D", "Key D", Key::Keys(&["d"])),
    action("key_f", "F", "Key F (mods)", Key::Keys(&["f"])),
    action("key_t", "T", "Key T (chat)", Key::Keys(&["t"])),
    action("key_0", "0", "Key 0", Key::Keys(&["0"])),
    action("key_space", "Space", "Key Space", Key::Keys(&["space"])),
    action("key_shift", "Shift", "Key Shift", Key::Keys(&["shift"])),
    action("key_esc", "Esc", "Key Escape", Key::Keys(&["escape"])),
    action("f4", "F4", "F4", Key::Keys(&["key.keyboard.f4"])),
    action("f5", "F5", "F5", Key::Keys(&["key.keyboard.f5"])),
    action("f6", "F6", "F6", Key::Keys(&["key.keyboard.f6"])),
    action("f7", "F7", "F7", Key::Keys(&["key.keyboard.f7"])),
    action("f8", "F8", "F8", Key::Keys(&["key.keyboard.f8"])),
    action("f9", "F9", "F9", Key::Keys(&["key.keyboard.f9"])),
    action("f10", "F10", "F10", Key::Keys(&["key.keyboard.f10"])),
    action("f11", "F11", "F11", Key::Keys(&["key.keyboard.f11"])),
    action("f12", "F12", "F12", Key::Keys(&["key.keyboard.f12"])),
    action("keypad_6", "Num6", "Keypad 6", Key::Keys(&["key.keyboard.keypad.6"])),
    action("keypad_7", "Num7", "Keypad 7", Key::Keys(&["key.keyboard.keypad.7"])),
    action("keypad_8", "Num8", "Keypad 8", Key::Keys(&["key.keyboard.keypad.8"])),
    action("keypad_9", "Num9", "Keypad 9", Key::Keys(&["key.keyboard.keypad.9"])),
    action("keypad_decimal", "Num.", "Keypad decimal", Key::Keys(&["key.keyboard.keypad.decimal"])),
    action("mouse_left", "LMB", "Left click", Key::Mouse(MouseButton::Left)),
    action("mouse_right", "RMB", "Right click", Key::Mouse(MouseButton::Right)),
    action("mouse_middle", "MMB", "Middle click", Key::Mouse(MouseButton::Middle)),
    action("scroll_up", "Wheel+", "Scroll up", Key::Wheel(1.0)),
    action("scroll_down", "Wheel-", "Scroll down", Key::Wheel(-1.0)),
    action("virtual_mouse", "Mouse", "Virtual mouse on/off", Key::VirtualMouse),
    action("hide_controls", "GUI", "Hide/show controls", Key::HideControls),
    action("soft_keyboard", "KB", "System keyboard", Key::Keyboard),
];

/// The action named `id`.
pub(super) fn find_action(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// A button the player placed (Edit HUD): its action, its centre as shares of the screen's width
/// and height, and its side as a share of the short side.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Placed {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    /// Width against height (1 is a square).
    pub aspect: f32,
    /// Shown and usable in screens (menus, inventories), not only in the world.
    pub menu: bool,
    /// Its own name on the button (none: the action's default label).
    pub label: Option<String>,
    /// Its own opacity, 0 to 1 (multiplied by the layout's).
    pub opacity: f32,
    /// Shown and usable in the world.
    pub ingame: bool,
    /// Custom keyboard mapping: up to four key names; all empty: the action's own key.
    pub keys: [Option<String>; 4],
    /// Tap once to toggle the key on, again to toggle it off.
    pub toggleable: bool,
    /// A finger on the button still turns the view / moves the virtual pointer.
    pub pass_through: bool,
    /// A finger sliding off the button keeps it held.
    pub swipeable: bool,
    /// Background colour (0: the theme's), border width in logical pixels, border colour
    /// (0: the theme's) and corner radius as a share of the button's short side.
    pub bg: u32,
    pub border: f32,
    pub border_color: u32,
    pub radius: f32,
}

impl Placed {
    /// Its rectangle in window pixels.
    pub(super) fn rect(&self, [w, h]: [f32; 2]) -> [f32; 4] {
        let height = self.size * w.min(h);
        let width = height * self.aspect;
        [self.x * w - width / 2.0, self.y * h - height / 2.0, width, height]
    }
}

/// One Edit HUD layout: the buttons, the move stick's area, the Esc button and how opaque they
/// are. Positions are shares of the screen, so a layout fits any screen of the same shape.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct HudLayout {
    pub buttons: Vec<Placed>,
    /// The move stick's area: x, y, width and height.
    pub stick: [f32; 4],
    /// The Esc button's centre.
    pub esc: [f32; 2],
    /// The Esc button's size, against its default.
    pub esc_scale: f32,
    /// 0.2 to 1.
    pub opacity: f32,
}

impl HudLayout {
    pub(super) fn stick_rect(&self, [w, h]: [f32; 2]) -> [f32; 4] {
        let [x, y, sw, sh] = self.stick;
        [x * w, y * h, sw * w, sh * h]
    }
    pub(super) fn esc_rect(&self, [w, h]: [f32; 2]) -> [f32; 4] {
        let u = w.min(h) * 0.15 * self.esc_scale;
        let [cx, cy] = self.esc;
        [cx * w - u * 0.4, cy * h - u * 0.25, u * 0.8, u * 0.5]
    }
}

/// How many layouts Edit HUD keeps.
pub(super) const LAYOUTS: usize = 6;

/// `touch-controls.json`: the layouts the player saved (none: the defaults) and the one in use.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct HudFile {
    pub active: usize,
    pub layouts: Vec<Option<HudLayout>>,
    /// The layouts' own names (empty: "Layout N").
    pub names: Vec<String>,
}

impl HudFile {
    fn current(&self) -> Option<&HudLayout> {
        self.layouts.get(self.active)?.as_ref()
    }
}

/// The file the layouts are kept in, in the game folder.
const LAYOUT_FILE: &str = "touch-controls.json";
const VIRTUAL_MOUSE_FILE: &str = "virtual-mouse.txt";

fn parse_buttons(value: &serde_json::Value) -> Vec<Placed> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|b| {
                    let id = b.get("id")?.as_str()?;
                    find_action(id)?;
                    let n = |k: &str| b.get(k).and_then(serde_json::Value::as_f64).map(|v| v as f32);
                    let mut keys = [None, None, None, None];
                    if let Some(list) = b.get("keys").and_then(serde_json::Value::as_array) {
                        for (slot, v) in keys.iter_mut().zip(list).take(4) {
                            *slot = v
                                .as_str()
                                .map(|s| s.trim().to_ascii_lowercase())
                                .filter(|s| !s.is_empty())
                                .map(|s| s.chars().take(24).collect::<String>());
                        }
                    }
                    Some(Placed {
                        id: id.to_owned(),
                        x: n("x")?.clamp(0.0, 1.0),
                        y: n("y")?.clamp(0.0, 1.0),
                        size: n("size")?.clamp(0.02, 0.4),
                        aspect: b.get("aspect").and_then(serde_json::Value::as_f64).map_or(1.0, |v| (v as f32).clamp(0.15, 8.0)),
                        menu: b.get("menu").and_then(serde_json::Value::as_bool).unwrap_or(false),
                        label: b.get("label").and_then(serde_json::Value::as_str).map(|s| s.chars().take(32).collect()),
                        opacity: b.get("opacity").and_then(serde_json::Value::as_f64).map_or(0.5, |v| (v as f32).clamp(0.0, 1.0)),
                        ingame: b.get("ingame").and_then(serde_json::Value::as_bool).unwrap_or(true),
                        keys,
                        toggleable: b.get("toggleable").and_then(serde_json::Value::as_bool).unwrap_or(false),
                        pass_through: b.get("pass_through").and_then(serde_json::Value::as_bool).unwrap_or(false),
                        swipeable: b.get("swipeable").and_then(serde_json::Value::as_bool).unwrap_or(false),
                        bg: b.get("bg").and_then(serde_json::Value::as_u64).map_or(0, |v| v as u32),
                        border: b.get("border").and_then(serde_json::Value::as_f64).map_or(0.0, |v| (v as f32).clamp(0.0, 12.0)),
                        border_color: b.get("border_color").and_then(serde_json::Value::as_u64).map_or(0, |v| v as u32),
                        radius: b.get("radius").and_then(serde_json::Value::as_f64).map_or(0.0, |v| (v as f32).clamp(0.0, 0.5)),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn numbers<const N: usize>(value: &serde_json::Value) -> Option<[f32; N]> {
    let list = value.as_array()?;
    let mut out = [0.0; N];
    for (slot, v) in out.iter_mut().zip(list) {
        *slot = (v.as_f64()? as f32).clamp(0.0, 1.0);
    }
    (list.len() == N).then_some(out)
}

fn parse_layout(value: &serde_json::Value, defaults: &HudLayout) -> Option<HudLayout> {
    if value.is_null() {
        return None;
    }
    Some(HudLayout {
        buttons: parse_buttons(&value["buttons"]),
        stick: numbers(&value["stick"]).unwrap_or(defaults.stick),
        esc: numbers(&value["esc"]).unwrap_or(defaults.esc),
        esc_scale: value["esc_scale"]
            .as_f64()
            .map_or(defaults.esc_scale, |v| (v as f32).clamp(0.0, 2.5)),
        // Edit HUD no longer sets it (its Fainter and Bolder took the screen): full, whatever an
        // earlier build saved.
        opacity: defaults.opacity,
    })
}

/// The file, read against the default layout (for what it leaves out). The first Edit HUD kept
/// one layout of buttons only: it is the first layout.
fn load_layouts(defaults: &HudLayout) -> HudFile {
    // Fresh installs and new layouts use Horizon's own default layout. A player's saved layout
    // (including one imported from the old key-mouse preset) lives in touch-controls.json.
    let Some(value) = std::fs::read_to_string(LAYOUT_FILE)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    else {
        return HudFile::default();
    };
    let names: Vec<String> = value["names"]
        .as_array()
        .map(|list| {
            list.iter()
                .take(LAYOUTS)
                .map(|n| n.as_str().unwrap_or("").chars().take(24).collect())
                .collect()
        })
        .unwrap_or_default();
    if let Some(list) = value["layouts"].as_array() {
        return HudFile {
            active: value["active"].as_u64().unwrap_or(0) as usize,
            layouts: list.iter().take(LAYOUTS).map(|l| parse_layout(l, defaults)).collect(),
            names,
        };
    }
    HudFile {
        active: 0,
        layouts: vec![parse_layout(&value, defaults)],
        names,
    }
}

fn layout_to_json(l: &HudLayout) -> serde_json::Value {
    serde_json::json!({
        "buttons": l.buttons.iter().map(|b| serde_json::json!({
            "id": b.id, "x": b.x, "y": b.y, "size": b.size, "aspect": b.aspect, "menu": b.menu,
            "label": b.label, "opacity": b.opacity, "ingame": b.ingame,
            "keys": b.keys, "toggleable": b.toggleable, "pass_through": b.pass_through,
            "swipeable": b.swipeable, "bg": b.bg, "border": b.border,
            "border_color": b.border_color, "radius": b.radius,
        })).collect::<Vec<_>>(),
        "stick": l.stick,
        "esc": l.esc,
        "esc_scale": l.esc_scale,
        "opacity": l.opacity,
    })
}

fn save_layouts(file: &HudFile) {
    let layout = |l: &Option<HudLayout>| match l {
        None => serde_json::Value::Null,
        Some(l) => layout_to_json(l),
    };
    let text = serde_json::json!({
        "active": file.active,
        "names": file.names,
        "layouts": file.layouts.iter().map(layout).collect::<Vec<_>>(),
    })
    .to_string();
    if let Err(e) = std::fs::write(LAYOUT_FILE, text) {
        log::warn!("Horizon: the touch layout could not be saved: {e}");
    }
}

/// The layouts as the JSON file (and the share code) carry them.
pub(super) fn export_layouts_json(layouts: &[HudLayout], active: usize, names: &[String]) -> String {
    let text = serde_json::json!({
        "active": active,
        "names": names,
        "layouts": layouts.iter().map(layout_to_json).collect::<Vec<_>>(),
    });
    text.to_string()
}

/// Reads a layout JSON (the file's format, or a single layout object). Returns the layouts, the
/// active index and the names.
pub(super) fn import_layouts_json(
    text: &str,
    defaults: &HudLayout,
) -> Option<(Vec<HudLayout>, usize, Vec<String>)> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let names: Vec<String> = value
        .get("names")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .take(LAYOUTS)
                .map(|n| n.as_str().unwrap_or("").chars().take(24).collect())
                .collect()
        })
        .unwrap_or_default();
    if let Some(list) = value.get("layouts").and_then(|v| v.as_array()) {
        let layouts: Vec<HudLayout> = list
            .iter()
            .take(LAYOUTS)
            .map(|l| parse_layout(l, defaults).unwrap_or_else(|| defaults.clone()))
            .collect();
        if layouts.is_empty() {
            return None;
        }
        let active = value
            .get("active")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        return Some((layouts, active, names));
    }
    let l = parse_layout(&value, defaults)?;
    Some((vec![l], 0, names))
}

const CODE_PREFIX: &str = "ferrite-layout:";

fn b64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn b64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let v = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

/// A layout JSON as a clipboard share code.
pub(super) fn encode_code(text: &str) -> String {
    format!("{CODE_PREFIX}{}", b64_encode(text.as_bytes()))
}

/// The layout JSON in a clipboard share code.
pub(super) fn decode_code(code: &str) -> Option<String> {
    let rest = code.trim().strip_prefix(CODE_PREFIX)?;
    let bytes = b64_decode(rest)?;
    String::from_utf8(bytes).ok()
}

/// Copies text to the system clipboard where there is a bridge (iOS).
pub(super) fn copy_text(text: &str) {
    #[cfg(target_os = "ios")]
    horizon_threads::ios_pasteboard::set(text);
    #[cfg(not(target_os = "ios"))]
    {
        let _ = text;
    }
}

/// The system clipboard's text where there is a bridge (iOS).
pub(super) fn paste_text() -> Option<String> {
    #[cfg(target_os = "ios")]
    {
        horizon_threads::ios_pasteboard::get()
    }
    #[cfg(not(target_os = "ios"))]
    {
        None
    }
}

/// The background and border colour palette (0 is the theme's default).
pub(super) const BG_COLORS: [u32; 8] = [
    0,
    0xF5_34_2D_2A,
    0xFA_7E_66_56,
    0xFF_3C_8A_F0,
    0xF0_D2_78_46,
    0xF0_46_96_3C,
    0xF0_3C_3C_BE,
    0xF0_F5_F0_F0,
];

/// A static slice of key names for a custom mapping (leaked once per unique mapping).
fn mapped_keys(keys: &[String]) -> &'static [&'static str] {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, &'static [&'static str]>>> = OnceLock::new();
    let id = keys.join("\u{1f}");
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slice) = guard.get(&id) {
        return *slice;
    }
    let leaked: Vec<&'static str> = keys
        .iter()
        .map(|k| {
            let s: &'static str = Box::leak(k.clone().into_boxed_str());
            s
        })
        .collect();
    let slice: &'static [&'static str] = Box::leak(leaked.into_boxed_slice());
    guard.insert(id, slice);
    slice
}

/// A button over the chat screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChatKey {
    /// Completes the command or name being typed.
    Tab,
    /// The clipboard's text into the line.
    Paste,
    /// Sends the line.
    Enter,
}

/// A button: its rectangle in window pixels, what it does and what it shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pad {
    pub rect: [f32; 4],
    pub key: Key,
    pub label: String,
    /// The action's name (`ACTIONS`).
    pub id: &'static str,
    /// Shown and usable in screens as well as in the world.
    pub menu: bool,
    /// Shown and usable in the world.
    pub ingame: bool,
    /// Its own opacity, 0 to 1.
    pub opacity: f32,
    /// Custom key mapping (empty: the action's own key).
    pub keys: [Option<String>; 4],
    pub toggleable: bool,
    pub pass_through: bool,
    pub swipeable: bool,
    pub bg: u32,
    pub border: f32,
    pub border_color: u32,
    pub radius: f32,
}

/// Where everything sits for a window of `size` pixels whose GUI is drawn at `gui_scale`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Layout {
    pub keys: Vec<Pad>,
    /// The move stick's area: a finger landing here that hits no button starts the stick.
    pub stick_zone: [f32; 4],
    pub stick_radius: f32,
    /// The slop a finger may move and still be a tap.
    pub slop: f32,
    /// Finger travel per scrolled line in a screen.
    pub line: f32,
    /// The Esc button, top centre: shown in the world and in every screen.
    pub escape: [f32; 4],
    /// How opaque the buttons are.
    pub opacity: f32,
    /// Over the chat screen, top right.
    pub chat_keys: Vec<(ChatKey, &'static str, [f32; 4])>,
    /// The window's pixels, for the virtual mouse's pointer.
    pub size: [f32; 2],
}

impl Layout {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn new(size: [f32; 2], gui_scale: f32) -> Self {
        Self::new_in(size, gui_scale, [0.0; 4])
    }

    /// The default layout clear of the safe area's `insets` (left, top, right, bottom pixels),
    /// with Extra Settings' Safe Area on.
    pub(super) fn new_in(size: [f32; 2], gui_scale: f32, insets: [f32; 4]) -> Self {
        let [w, h] = size;
        let [inset_left, inset_top, inset_right, inset_bottom] = insets;
        let short = w.min(h);
        // A thumb-sized button: about 9 mm on a phone held sideways.
        let u = short * 0.15;
        let gap = u * 0.2;
        // Clear of the rounded corners, the camera housing and the home indicator.
        let side = (w * 0.055).max(u * 0.5).max(inset_right + u * 0.12);
        let bottom = u * 0.35 + inset_bottom;
        let top = (u * 0.18).max(inset_top + u * 0.08);
        let col = |i: f32| w - side - u * (i + 1.0) - gap * i;
        let row = |i: f32| h - bottom - u * (i + 1.0) - gap * i;
        let small = u * 0.72;
        let top_col = |i: f32| w - side - small * (i + 1.0) - gap * i;
        // Over the ends of the hotbar (182 GUI pixels wide, centred), clear of the bars above it
        // (39 GUI pixels from the bottom): beside it they met the buttons on a small phone.
        let hotbar_half = 91.0 * gui_scale;
        // The GUI is centred in the safe area (hud::SAFE_INSETS).
        let gui_centre = inset_left + (w - inset_left - inset_right) / 2.0;
        let hot_y = h - inset_bottom - 39.0 * gui_scale - gap - small;
        let key = |x: f32, y: f32, s: f32, key: Key, label: &'static str| Pad {
            rect: [x, y, s, s],
            key,
            label: label.to_owned(),
            id: ACTIONS
                .iter()
                .find(|a| a.key == key)
                .map_or("", |a| a.id),
            menu: false,
            ingame: true,
            opacity: 0.5,
            keys: [None, None, None, None],
            toggleable: false,
            pass_through: false,
            swipeable: false,
            bg: 0,
            border: 0.0,
            border_color: 0,
            radius: 0.0,
        };
        let keys = vec![
            key(col(0.0), row(0.0), u, Key::Pad(Button::South), "Jump"),
            key(col(1.0), row(0.0), u, Key::Pad(Button::RightStick), "Sneak"),
            key(col(0.0), row(1.0), u, Key::Trigger(0), "Use"),
            key(col(1.0), row(1.0), u, Key::Trigger(1), "Hit"),
            key(top_col(0.0), top, small, Key::Pad(Button::North), "Inv"),
            key(top_col(1.0), top, small, Key::Pad(Button::DPadRight), "Chat"),
            key(top_col(2.0), top, small, Key::Pad(Button::East), "Drop"),
            key(top_col(3.0), top, small, Key::Pad(Button::DPadUp), "Cam"),
            key(
                gui_centre - hotbar_half,
                hot_y,
                small,
                Key::Pad(Button::LeftBumper),
                "<",
            ),
            key(
                gui_centre + hotbar_half - small,
                hot_y,
                small,
                Key::Pad(Button::RightBumper),
                ">",
            ),
        ];
        let esc_y = u * 0.12 + inset_top;
        let (cw, ch) = (u * 0.95, u * 0.5);
        let chat_keys = [(ChatKey::Tab, "Tab"), (ChatKey::Paste, "Paste"), (ChatKey::Enter, "Enter")]
            .iter()
            .enumerate()
            .map(|(i, &(k, label))| {
                let x = w - side - (3 - i) as f32 * (cw + gap) + gap;
                (k, label, [x, esc_y, cw, ch])
            })
            .collect();
        Self {
            keys,
            stick_zone: [inset_left, h * 0.28, w * 0.40 - inset_left, h * 0.72 - inset_bottom],
            stick_radius: u * 0.8,
            slop: u * 0.14,
            line: u * 0.35,
            escape: [w / 2.0 - u * 0.4, esc_y, u * 0.8, u * 0.5],
            opacity: 1.0,
            chat_keys,
            size,
        }
    }
    /// The layout with the player's own (Edit HUD) in place of the defaults.
    pub(super) fn with(
        size: [f32; 2],
        gui_scale: f32,
        insets: [f32; 4],
        custom: Option<&HudLayout>,
    ) -> Self {
        let mut layout = Self::new_in(size, gui_scale, insets);
        if let Some(custom) = custom {
            layout.stick_zone = custom.stick_rect(size);
            layout.escape = custom.esc_rect(size);
            layout.opacity = custom.opacity;
            layout.keys = custom
                .buttons
                .iter()
                .filter_map(|p| {
                    let a = find_action(&p.id)?;
                    let mapping: Vec<String> = p.keys.iter().flatten().cloned().collect();
                    let key = if mapping.is_empty() {
                        a.key
                    } else {
                        Key::Keys(mapped_keys(&mapping))
                    };
                    Some(Pad {
                        rect: p.rect(size),
                        key,
                        label: p.label.clone().unwrap_or_else(|| a.label.to_owned()),
                        id: a.id,
                        menu: p.menu,
                        ingame: p.ingame,
                        opacity: p.opacity,
                        keys: p.keys.clone(),
                        toggleable: p.toggleable,
                        pass_through: p.pass_through,
                        swipeable: p.swipeable,
                        bg: p.bg,
                        border: p.border,
                        border_color: p.border_color,
                        radius: p.radius,
                    })
                })
                .collect();
        }
        layout
    }

    /// The whole layout as Edit HUD keeps it.
    pub(super) fn hud(&self, size: [f32; 2]) -> HudLayout {
        let [w, h] = size;
        let [x, y, sw, sh] = self.stick_zone;
        let [ex, ey, ew, eh] = self.escape;
        HudLayout {
            buttons: self.placed(size),
            stick: [x / w, y / h, sw / w, sh / h],
            esc: [(ex + ew / 2.0) / w, (ey + eh / 2.0) / h],
            esc_scale: ew / (w.min(h) * 0.15 * 0.8),
            opacity: self.opacity,
        }
    }

    /// The buttons as Edit HUD keeps them.
    pub(super) fn placed(&self, [w, h]: [f32; 2]) -> Vec<Placed> {
        let short = w.min(h);
        self.keys
            .iter()
            .map(|k| Placed {
                id: k.id.to_owned(),
                x: (k.rect[0] + k.rect[2] / 2.0) / w,
                y: (k.rect[1] + k.rect[3] / 2.0) / h,
                size: k.rect[3] / short,
                aspect: k.rect[2] / k.rect[3].max(1.0),
                menu: k.menu,
                label: (k.label.as_str() != find_action(&k.id).map_or("", |a| a.label))
                    .then(|| k.label.clone()),
                opacity: k.opacity,
                ingame: k.ingame,
                keys: k.keys.clone(),
                toggleable: k.toggleable,
                pass_through: k.pass_through,
                swipeable: k.swipeable,
                bg: k.bg,
                border: k.border,
                border_color: k.border_color,
                radius: k.radius,
            })
            .collect()
    }

    fn key_at(&self, at: [f32; 2]) -> Option<usize> {
        self.keys.iter().position(|k| inside(k.rect, at))
    }
}

fn inside([x, y, w, h]: [f32; 4], [px, py]: [f32; 2]) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

/// What the game should do about a touch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Out {
    /// The pointer is here now (window pixels).
    Cursor([f64; 2]),
    /// A mouse button went down or up.
    Mouse(MouseButton, bool),
    /// Scroll by this many lines (positive moves the content down).
    Wheel(f32),
    /// Turn the view by this much grabbed-mouse motion.
    Look(f64, f64),
    /// The Esc button: what Escape does where the player is (`pad_back`).
    Escape,
    /// Keyboard keys go down (in order) or up (in reverse).
    Keys(&'static [&'static str], bool),
    /// Shows or puts away the system keyboard.
    Keyboard,
}

impl Out {
    /// The event a mouse would have made; `None` for a turn of the view, which is no event.
    pub(super) fn window_event(self) -> Option<WindowEvent> {
        let device_id = DeviceId::dummy();
        Some(match self {
            Out::Cursor([x, y]) => WindowEvent::CursorMoved {
                device_id,
                position: winit::dpi::PhysicalPosition::new(x, y),
            },
            Out::Mouse(button, down) => WindowEvent::MouseInput {
                device_id,
                state: if down {
                    ElementState::Pressed
                } else {
                    ElementState::Released
                },
                button,
            },
            Out::Wheel(lines) => WindowEvent::MouseWheel {
                device_id,
                delta: MouseScrollDelta::LineDelta(0.0, lines),
                phase: TouchPhase::Moved,
            },
            Out::Look(..) | Out::Escape | Out::Keys(..) | Out::Keyboard => return None,
        })
    }
}

/// A touch in the renderer's pixels. winit scales a touch by the view's content scale and the
/// window's size by the screen's (iOS): where the two differ, a tap landed away from the button
/// drawn under it. Elsewhere a touch is in the window's pixels already.
pub(super) fn touch_pixels(window: &Window, surface: [u32; 2], touch: &Touch) -> [f64; 2] {
    let at = [touch.location.x, touch.location.y];
    if !cfg!(target_os = "ios") {
        return at;
    }
    let outer = window.outer_size();
    let ratio = |s: u32, o: u32| if o == 0 || s == 0 { 1.0 } else { f64::from(s) / f64::from(o) };
    let (fx, fy) = (ratio(surface[0], outer.width), ratio(surface[1], outer.height));
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log::info!(
            "Horizon iOS: touches scaled by {fx:.3} x {fy:.3} (view scale {}, window {}x{}, \
             frame {}x{}); the first at {:.0}, {:.0}",
            window.scale_factor(),
            outer.width,
            outer.height,
            surface[0],
            surface[1],
            at[0],
            at[1],
        );
    }
    [at[0] * fx, at[1] * fy]
}

/// The default layout for a window of `size` pixels, at the GUI scale the HUD draws it with.
pub(super) fn layout_for(size: [u32; 2]) -> Layout {
    custom_layout_for(size, [0.0; 4], None)
}

fn custom_layout_for(size: [u32; 2], insets: [f32; 4], custom: Option<&HudLayout>) -> Layout {
    let scale = HudBatch::new(size).scale;
    Layout::with([size[0] as f32, size[1] as f32], scale, insets, custom)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    /// A screen's pointer, before it is known to be a tap, a scroll or a drag.
    Pending,
    Scroll,
    Drag,
    /// A second finger in a screen: a right click when it lifts.
    Second,
    /// The virtual mouse's pointer being moved (screen with virtual mouse on).
    Pointer,
    Stick,
    Look,
    Key(usize),
    /// On the Esc button: nothing more until it lifts.
    Escape,
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u64,
    role: Role,
    start: [f64; 2],
    last: [f64; 2],
    began: Instant,
}

/// The fingers down and what they hold.
#[derive(Default)]
pub(super) struct Controls {
    fingers: Vec<Finger>,
    /// The fingers were last read in the world (true) or in a screen.
    world: bool,
    /// What the fingers hold now.
    held: PadState,
    /// Buttons that went down since the last poll: a tap shorter than a frame still counts.
    pulse: PadState,
    /// A finger has touched the glass in this run.
    pub(super) used: bool,
    /// iOS: the system keyboard was put away (its return key, or a tap off any text field)
    /// while a field keeps the focus, as the game's fields do.
    pub(super) keyboard_hidden: bool,
    /// A text field had the focus at the last `sync_ime`.
    pub(super) field_focused: bool,
    /// The screen is kept on (Extra Settings' Keep Screen On).
    awake: bool,
    /// The player's own layouts (Edit HUD), once `touch-controls.json` was read.
    hud: HudFile,
    loaded: bool,
    /// Edit HUD, while it is open.
    pub(super) editor: Option<super::touch_editor::Editor>,
    /// The virtual mouse: a visible pointer moved by dragging, clicks at the pointer.
    virtual_mouse: bool,
    /// The virtual pointer, in window pixels.
    pointer: [f64; 2],
    pointer_set: bool,
    /// The pointer was last drawn in the world (it hides there and comes back centred).
    pointer_world: bool,
    /// All controls hidden but the one that hid them.
    controls_hidden: bool,
    /// Buttons switched on by a tap (toggleable); cleared when the world/screen changes.
    toggled: Vec<bool>,
    /// A finger that went down on the hotbar's HUD in the world: its touch id, the slot under
    /// it and where it started. A tap (ended without a drag) picks that slot, as Bedrock does.
    hotbar_tap: Option<(u64, usize, [f64; 2])>,
}

impl Controls {
    /// Whether touches are read at all: always on iOS; `HORIZON_TOUCH=1` elsewhere (a
    /// touchscreen laptop's fingers already arrive as a mouse).
    pub(super) fn enabled() -> bool {
        cfg!(target_os = "ios") || std::env::var_os("HORIZON_TOUCH").is_some_and(|v| v == "1")
    }

    /// Reads `touch-controls.json` once, against the default layout for `size`.
    fn load(&mut self, size: [u32; 2]) {
        if !self.loaded {
            self.loaded = true;
            let defaults = layout_for(size).hud([size[0] as f32, size[1] as f32]);
            self.hud = load_layouts(&defaults);
            self.virtual_mouse = std::fs::read_to_string(VIRTUAL_MOUSE_FILE)
                .map(|t| t.trim() == "on")
                .unwrap_or(true);
        }
    }

    /// The virtual pad for this poll.
    pub(super) fn poll(&mut self) -> PadState {
        let state = self.held.merge(&std::mem::take(&mut self.pulse));
        // `merge` adds sticks: the pulse carries none.
        PadState {
            left: self.held.left,
            right: [0.0, 0.0],
            ..state
        }
    }

    /// The move stick's base and knob, in window pixels, while a finger holds it.
    pub(super) fn stick(&self) -> Option<([f64; 2], [f64; 2])> {
        self.fingers
            .iter()
            .find(|f| f.role == Role::Stick)
            .map(|f| (f.start, f.last))
    }

    /// Whether a finger is on the Esc button.
    pub(super) fn escape_held(&self) -> bool {
        self.fingers.iter().any(|f| f.role == Role::Escape)
    }

    /// Whether the button at `index` of the layout is held.
    pub(super) fn key_held(&self, index: usize) -> bool {
        self.fingers.iter().any(|f| f.role == Role::Key(index))
            || self.toggled.get(index).copied().unwrap_or(false)
    }

    /// Lets go of everything: the mode changed under the fingers (a screen opened or closed).
    fn release(&mut self, layout: &Layout, out: &mut Vec<Out>) {
        for f in self.fingers.drain(..) {
            match f.role {
                Role::Drag => out.push(Out::Mouse(MouseButton::Left, false)),
                Role::Key(i) => {
                    if let Some(key) = layout.keys.get(i).map(|k| k.key) {
                        match key {
                            Key::Keys(keys) => out.push(Out::Keys(keys, false)),
                            Key::Mouse(button) => out.push(Out::Mouse(button, false)),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        for (i, &on) in self.toggled.iter().enumerate() {
            if on
                && let Some(Key::Keys(keys)) = layout.keys.get(i).map(|k| k.key)
            {
                out.push(Out::Keys(keys, false));
            }
        }
        self.toggled.clear();
        self.held = PadState::default();
    }

    /// One touch event. `world` is whether the game holds the pointer (the player is in the
    /// world with no screen open).
    /// The button at `at` that may be pressed now.
    fn key_at_visible(&self, at: [f32; 2], layout: &Layout, world: bool) -> Option<usize> {
        let i = layout.key_at(at)?;
        let key = layout.keys.get(i)?.key;
        if self.controls_hidden && !matches!(key, Key::HideControls) {
            return None;
        }
        if world && !layout.keys[i].ingame {
            return None;
        }
        if !world && !layout.keys[i].menu {
            return None;
        }
        if !world && matches!(key, Key::Pad(_) | Key::Trigger(_)) {
            return None;
        }
        Some(i)
    }

    /// Moves the virtual pointer by this much, kept on the screen.
    fn pointer_to(&mut self, dx: f64, dy: f64, size: [f32; 2]) {
        let [w, h] = [f64::from(size[0]), f64::from(size[1])];
        let speed = f64::from(horizon_client::ios_extras::mouse_speed());
        self.pointer[0] = (self.pointer[0] + dx * speed).clamp(0.0, w.max(0.0));
        self.pointer[1] = (self.pointer[1] + dy * speed).clamp(0.0, h.max(0.0));
    }

    /// Puts the pointer back in the middle of the screen.
    fn center_pointer(&mut self, size: [f32; 2]) {
        self.pointer = [f64::from(size[0]) / 2.0, f64::from(size[1]) / 2.0];
        self.pointer_set = true;
    }

    /// Where a mouse button sent by a button acts: the virtual pointer (or the finger when the
    /// virtual mouse is off), in a screen; none in the world, where the mouse is grabbed.
    fn click_cursor(&self, world: bool, at: [f64; 2], out: &mut Vec<Out>) {
        if !world {
            out.push(Out::Cursor(if self.virtual_mouse { self.pointer } else { at }));
        }
    }

    /// Lets go of the key a button sends (keyboard keys or a mouse button).
    fn release_key(&mut self, i: usize, layout: &Layout, out: &mut Vec<Out>) {
        if let Some(key) = layout.keys.get(i).map(|k| k.key) {
            match key {
                Key::Keys(keys) => out.push(Out::Keys(keys, false)),
                Key::Mouse(button) => out.push(Out::Mouse(button, false)),
                _ => {}
            }
        }
    }

    fn press_key(
        &mut self,
        i: usize,
        world: bool,
        at: [f64; 2],
        layout: &Layout,
        out: &mut Vec<Out>,
    ) {
        if !world && matches!(layout.keys[i].key, Key::Pad(_) | Key::Trigger(_)) {
            return;
        }
        match layout.keys[i].key {
            Key::Keys(keys) => out.push(Out::Keys(keys, true)),
            Key::Pad(button) => self.pulse.set(button, true),
            Key::Trigger(t) => self.pulse.triggers[t] = 1.0,
            Key::Mouse(button) => {
                self.click_cursor(world, at, out);
                out.push(Out::Mouse(button, true));
            }
            Key::Wheel(lines) => {
                self.click_cursor(world, at, out);
                out.push(Out::Wheel(lines));
            }
            Key::VirtualMouse => {
                self.virtual_mouse = !self.virtual_mouse;
                let _ = std::fs::write(
                    VIRTUAL_MOUSE_FILE,
                    if self.virtual_mouse { "on\n" } else { "off\n" },
                );
            }
            Key::HideControls => self.controls_hidden = !self.controls_hidden,
            Key::Keyboard => out.push(Out::Keyboard),
        }
    }

    /// Whether a finger at `at` (window pixels) would press a button of `layout` (or Esc) now.
    pub(super) fn on_a_button(&self, at: [f64; 2], layout: &Layout, world: bool) -> bool {
        if self.controls_hidden {
            return false;
        }
        let p = [at[0] as f32, at[1] as f32];
        inside(layout.escape, p) || self.key_at_visible(p, layout, world).is_some()
    }

    /// One touch event. `world` is whether the game holds the pointer (the player is in the
    /// world with no screen open).
    pub(super) fn touch(
        &mut self,
        id: u64,
        phase: TouchPhase,
        at: [f64; 2],
        now: Instant,
        world: bool,
        layout: &Layout,
    ) -> Vec<Out> {
        let mut out = Vec::new();
        self.used = true;
        if !self.pointer_set {
            self.pointer = [f64::from(layout.size[0]) / 2.0, f64::from(layout.size[1]) / 2.0];
            self.pointer_set = true;
        }
        if world != self.world {
            self.release(layout, &mut out);
            self.world = world;
        }
        let known = self.fingers.iter().position(|f| f.id == id);
        match (phase, known) {
            (TouchPhase::Started, _) => {
                // A finger the system never ended.
                if let Some(i) = known {
                    self.lift(i, at, false, layout, &mut out);
                }
                let p = [at[0] as f32, at[1] as f32];
                let role = if !self.controls_hidden && inside(layout.escape, p) {
                    out.push(Out::Escape);
                    Role::Escape
                } else if let Some(i) = self.key_at_visible(p, layout, world) {
                    Role::Key(i)
                } else if world {
                    self.world_role(at, layout)
                } else if self.virtual_mouse {
                    Role::Pointer
                } else if self.fingers.is_empty() {
                    out.push(Out::Cursor(at));
                    Role::Pending
                } else {
                    Role::Second
                };
                self.fingers.push(Finger {
                    id,
                    role,
                    start: at,
                    last: at,
                    began: now,
                });
                if let Role::Key(i) = role {
                    if layout.keys.get(i).is_some_and(|k| k.toggleable) {
                        if self.toggled.len() < layout.keys.len() {
                            self.toggled.resize(layout.keys.len(), false);
                        }
                        let now_on = !self.toggled.get(i).copied().unwrap_or(false);
                        if let Some(slot) = self.toggled.get_mut(i) {
                            *slot = now_on;
                        }
                        if now_on {
                            self.press_key(i, world, at, layout, &mut out);
                        } else {
                            self.release_key(i, layout, &mut out);
                        }
                    } else {
                        self.press_key(i, world, at, layout, &mut out);
                    }
                }
            }
            (TouchPhase::Moved, Some(i)) => self.moved(i, at, now, layout, &mut out),
            (TouchPhase::Ended, Some(i)) => self.lift(i, at, true, layout, &mut out),
            (TouchPhase::Cancelled, Some(i)) => self.lift(i, at, false, layout, &mut out),
            _ => {}
        }
        self.hold(layout);
        out
    }

    fn world_role(&self, at: [f64; 2], layout: &Layout) -> Role {
        let p = [at[0] as f32, at[1] as f32];
        let stick_free = !self.fingers.iter().any(|f| f.role == Role::Stick);
        if !self.controls_hidden && stick_free && inside(layout.stick_zone, p) {
            return Role::Stick;
        }
        Role::Look
    }

    fn moved(&mut self, finger: usize, at: [f64; 2], now: Instant, layout: &Layout, out: &mut Vec<Out>) {
        let f = self.fingers[finger];
        let (dx, dy) = (at[0] - f.last[0], at[1] - f.last[1]);
        self.fingers[finger].last = at;
        match f.role {
            Role::Pending => {
                let (tx, ty) = (at[0] - f.start[0], at[1] - f.start[1]);
                if tx.hypot(ty) <= f64::from(layout.slop) {
                    return;
                }
                if tx.abs() > ty.abs() || now.duration_since(f.began) >= HOLD {
                    self.fingers[finger].role = Role::Drag;
                    out.push(Out::Cursor(f.start));
                    out.push(Out::Mouse(MouseButton::Left, true));
                    out.push(Out::Cursor(at));
                } else {
                    self.fingers[finger].role = Role::Scroll;
                    out.push(Out::Wheel(ty as f32 / layout.line));
                }
            }
            Role::Pointer => {
                self.pointer_to(dx, dy, layout.size);
                out.push(Out::Cursor(self.pointer));
            }
            Role::Scroll => out.push(Out::Wheel(dy as f32 / layout.line)),
            Role::Drag => out.push(Out::Cursor(at)),
            Role::Look => {
                if dx != 0.0 || dy != 0.0 {
                    if self.virtual_mouse {
                        self.pointer_to(dx, dy, layout.size);
                        if !self.world {
                            out.push(Out::Cursor(self.pointer));
                        }
                    }
                    if self.world || !self.virtual_mouse {
                        let speed = if self.virtual_mouse {
                            f64::from(horizon_client::ios_extras::mouse_speed())
                        } else {
                            1.0
                        };
                        out.push(Out::Look(dx * LOOK_SCALE * speed, dy * LOOK_SCALE * speed));
                    }
                }
            }
            // A finger on a button keeps it: sliding it never turns the view or moves the
            // pointer, unless the button passes touches through. A button that is not swipeable
            // lets go once the finger leaves it.
            Role::Key(key) => {
                let Some(pad) = layout.keys.get(key) else {
                    return;
                };
                if pad.pass_through && (dx != 0.0 || dy != 0.0) {
                    if self.virtual_mouse {
                        self.pointer_to(dx, dy, layout.size);
                        if !self.world {
                            out.push(Out::Cursor(self.pointer));
                        }
                    }
                    if self.world || !self.virtual_mouse {
                        let speed = if self.virtual_mouse {
                            f64::from(horizon_client::ios_extras::mouse_speed())
                        } else {
                            1.0
                        };
                        out.push(Out::Look(dx * LOOK_SCALE * speed, dy * LOOK_SCALE * speed));
                    }
                }
                if !pad.swipeable {
                    let p = [at[0] as f32, at[1] as f32];
                    if !inside(pad.rect, p) {
                        // The finger's own place in `fingers`, not the key's index: the old
                        // pattern variable `i` shadowed the parameter here and lifted the
                        // wrong finger (or none), which panicked with `removal index ...`.
                        self.lift(finger, at, true, layout, out);
                    }
                }
            }
            Role::Stick | Role::Second | Role::Escape => {}
        }
    }

    fn lift(&mut self, i: usize, at: [f64; 2], ended: bool, layout: &Layout, out: &mut Vec<Out>) {
        let f = self.fingers.remove(i);
        match f.role {
            Role::Pending if ended => {
                out.push(Out::Cursor(at));
                out.push(Out::Mouse(MouseButton::Left, true));
                out.push(Out::Mouse(MouseButton::Left, false));
            }
            Role::Pointer if ended => {
                let moved = (at[0] - f.start[0]).hypot(at[1] - f.start[1]);
                if moved <= f64::from(layout.slop) {
                    out.push(Out::Cursor(self.pointer));
                    out.push(Out::Mouse(MouseButton::Left, true));
                    out.push(Out::Mouse(MouseButton::Left, false));
                }
            }
            Role::Drag => {
                out.push(Out::Cursor(at));
                out.push(Out::Mouse(MouseButton::Left, false));
            }
            // A right click where the first finger rests; that finger is no longer a tap.
            Role::Second if ended => {
                if let Some(first) = self.fingers.iter_mut().find(|f| f.role == Role::Pending) {
                    first.role = Role::Scroll;
                    out.push(Out::Cursor(first.last));
                    out.push(Out::Mouse(MouseButton::Right, true));
                    out.push(Out::Mouse(MouseButton::Right, false));
                }
            }
            Role::Key(i) => {
                if !layout.keys.get(i).is_some_and(|k| k.toggleable) {
                    if let Some(Key::Mouse(button)) = layout.keys.get(i).map(|k| k.key) {
                        self.click_cursor(self.world, at, out);
                        out.push(Out::Mouse(button, false));
                    } else {
                        self.release_key(i, layout, out);
                    }
                }
            }
            _ => {}
        }
    }

    /// What the fingers hold, from scratch.
    fn hold(&mut self, layout: &Layout) {
        let mut held = PadState::default();
        for f in &self.fingers {
            match f.role {
                Role::Key(i) => {
                    if self.world {
                        match layout.keys.get(i).map(|k| k.key) {
                            Some(Key::Pad(button)) => held.set(button, true),
                            Some(Key::Trigger(t)) => held.triggers[t] = 1.0,
                            _ => {}
                        }
                    }
                }
                Role::Stick => {
                    let r = f64::from(layout.stick_radius);
                    let x = ((f.last[0] - f.start[0]) / r) as f32;
                    // Up is positive on a pad, down on the glass.
                    let y = ((f.start[1] - f.last[1]) / r) as f32;
                    let length = x.hypot(y);
                    if length > SPRINT_AT {
                        held.set(Button::LeftStick, true);
                    }
                    let shrink = if length > 1.0 { 1.0 / length } else { 1.0 };
                    held.left = [x * shrink, y * shrink];
                }
                _ => {}
            }
        }
        for (i, &on) in self.toggled.iter().enumerate() {
            if !on {
                continue;
            }
            match layout.keys.get(i).map(|k| k.key) {
                Some(Key::Pad(button)) => held.set(button, true),
                Some(Key::Trigger(t)) => held.triggers[t] = 1.0,
                _ => {}
            }
        }
        self.held = held;
    }
}

/// The hotbar slot (0..8) at GUI-pixel point `(x, y)` of a `w` by `h` GUI: the HUD's hotbar
/// is 182 wide and 22 high at the bottom centre of the screen, its nine slots 20 wide.
fn hotbar_slot_at(x: f32, y: f32, w: f32, h: f32) -> Option<usize> {
    let left = (w / 2.0).floor() - 91.0;
    let top = h - 22.0;
    if x < left || x >= left + 182.0 || y < top || y > h {
        return None;
    }
    Some((((x - left) / 20.0).floor() as i32).clamp(0, 8) as usize)
}

impl Game<'_> {
    /// A tap on the hotbar's `slot` (0..8): the same as its number key, in the world.
    fn pick_hotbar(&mut self, slot: usize) {
        if self.screen != Screen::Playing || self.title.is_some() {
            return;
        }
        if self.spectator() {
            self.spectator_hotbar_key(slot as i32);
        } else {
            self.hotbar_presses.push(slot);
        }
    }

    /// Whether the fingers play the world (the game holds the pointer) or work a screen.
    fn touch_world(&self) -> bool {
        self.captured && self.title.is_none() && self.screen == Screen::Playing
    }

    fn touch_size(&self) -> Option<[u32; 2]> {
        let window = self.window.as_ref()?;
        Some(self.renderer.as_ref().map_or_else(
            || horizon_client::gfx::surface_size(window).into(),
            |r| [r.config.width, r.config.height],
        ))
    }

    /// iOS with Extra Settings' Safe Area on: the safe area's insets in the frame's pixels
    /// (left, top, right, bottom), from winit's safe area, in the view's scale, turned into the
    /// frame's. Zero otherwise.
    pub(super) fn safe_insets(&self) -> [f32; 4] {
        if !cfg!(target_os = "ios") || !horizon_client::ios_extras::safe_area() {
            return [0.0; 4];
        }
        let (Some(window), Some(size)) = (self.window.as_ref(), self.touch_size()) else {
            return [0.0; 4];
        };
        let (outer, inner) = (window.outer_size(), window.inner_size());
        let Ok(origin) = window.inner_position() else {
            return [0.0; 4];
        };
        if outer.width == 0 || outer.height == 0 {
            return [0.0; 4];
        }
        let fx = size[0] as f32 / outer.width as f32;
        let fy = size[1] as f32 / outer.height as f32;
        let (ox, oy) = (origin.x.max(0) as f32, origin.y.max(0) as f32);
        let left = (ox * fx).round();
        let top = (oy * fy).round();
        let right = ((outer.width as f32 - ox - inner.width as f32) * fx).max(0.0).round();
        let bottom = ((outer.height as f32 - oy - inner.height as f32) * fy).max(0.0).round();
        [left, top, right, bottom]
    }

    fn touch_layout(&self) -> Option<Layout> {
        Some(custom_layout_for(
            self.touch_size()?,
            self.safe_insets(),
            self.touch.hud.current(),
        ))
    }

    /// The default layout of this screen, clear of its safe area when that is on.
    fn default_hud(&self, size: [u32; 2]) -> HudLayout {
        custom_layout_for(size, self.safe_insets(), None).hud([size[0] as f32, size[1] as f32])
    }

    /// Edit HUD (the title's button in Quit Game's place on iOS).
    pub(super) fn open_touch_editor(&mut self) {
        let Some(size) = self.touch_size() else {
            return;
        };
        self.touch.load(size);
        self.touch.toggled.clear();
        let defaults = self.default_hud(size);
        let (layouts, names) = super::touch_editor::slots(
            &self.touch.hud.layouts,
            &self.touch.hud.names,
            &defaults,
        );
        self.touch.editor = Some(super::touch_editor::Editor::new(
            layouts,
            names,
            self.touch.hud.active,
        ));
    }

    /// Keeps the editor's layouts in the saved file's shape.
    fn save_editor(&mut self, defaults: &HudLayout) {
        let Some(editor) = &self.touch.editor else {
            return;
        };
        let layouts: Vec<Option<HudLayout>> = editor
            .layouts
            .iter()
            .map(|l| (l != defaults).then(|| l.clone()))
            .collect();
        let names = editor.names.clone();
        let active = editor.active;
        self.touch.hud = HudFile {
            active,
            layouts,
            names,
        };
        if self.touch.hud.layouts.iter().all(Option::is_none) && active == 0 {
            let _ = std::fs::remove_file(LAYOUT_FILE);
        } else {
            save_layouts(&self.touch.hud);
        }
    }

    /// A finger in Touch Studio.
    fn touch_editor_event(&mut self, touch: &Touch, at: [f64; 2], size: [u32; 2]) {
        let fsize = [size[0] as f32, size[1] as f32];
        let defaults = self.default_hud(size);
        let was_renaming = self.touch.editor.as_ref().is_some_and(|e| e.is_renaming());
        let mut signals = Vec::new();
        if let Some(editor) = &mut self.touch.editor {
            let at = [at[0] as f32, at[1] as f32];
            signals = editor.touch(touch.id, touch.phase, at, fsize, Instant::now(), &defaults);
        }
        let mut close = false;
        for signal in signals {
            match signal {
                super::touch_editor::Signal::Close => close = true,
                super::touch_editor::Signal::Save => self.save_editor(&defaults),
                super::touch_editor::Signal::Load => {
                    let file = load_layouts(&defaults);
                    let (layouts, names) =
                        super::touch_editor::slots(&file.layouts, &file.names, &defaults);
                    let active = file.active;
                    self.touch.hud = file;
                    if let Some(editor) = &mut self.touch.editor {
                        *editor = super::touch_editor::Editor::new(layouts, names, active);
                    }
                }
                super::touch_editor::Signal::SafeArea => {
                    horizon_client::ios_extras::cycle(
                        horizon_client::ios_extras::Item::SafeArea,
                        false,
                    );
                }
            }
        }
        if close {
            self.save_editor(&defaults);
            self.touch.editor = None;
        }
        let renaming = self.touch.editor.as_ref().is_some_and(|e| e.is_renaming());
        if renaming && !was_renaming {
            self.touch.keyboard_hidden = false;
        }
        self.sync_ime();
    }

    /// While a button's name is being typed, the keyboard and IME type into that name and
    /// nothing else reaches the game. Returns whether the event was used this way.
    pub(super) fn editor_rename_event(&mut self, event: &WindowEvent) -> bool {
        if !self.touch.editor.as_ref().is_some_and(|e| e.is_renaming()) {
            return false;
        }
        let mut used = true;
        match event {
            WindowEvent::Ime(winit::event::Ime::Commit(text)) => {
                if let Some(editor) = self.touch.editor.as_mut() {
                    editor.rename_text(text);
                }
            }
            WindowEvent::Ime(winit::event::Ime::Preedit(..) | winit::event::Ime::Disabled) => {}
            WindowEvent::KeyboardInput { event: key, .. } => {
                if key.state == ElementState::Pressed {
                    match key.physical_key {
                        PhysicalKey::Code(KeyCode::Backspace) => {
                            if let Some(editor) = self.touch.editor.as_mut() {
                                editor.rename_backspace();
                            }
                        }
                        PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) => {
                            if let Some(editor) = self.touch.editor.as_mut() {
                                editor.rename_confirm();
                            }
                        }
                        PhysicalKey::Code(KeyCode::Escape) => {
                            if let Some(editor) = self.touch.editor.as_mut() {
                                editor.rename_cancel();
                            }
                        }
                        _ => {
                            let newline = matches!(
                                &key.logical_key,
                                winit::keyboard::Key::Character(c) if c == "\n" || c == "\r"
                            );
                            if newline {
                                if let Some(editor) = self.touch.editor.as_mut() {
                                    editor.rename_confirm();
                                }
                            } else if let Some(text) = key.text.as_deref() {
                                if let Some(editor) = self.touch.editor.as_mut() {
                                    editor.rename_text(text);
                                }
                            } else {
                                used = false;
                            }
                        }
                    }
                }
            }
            _ => used = false,
        }
        if used {
            self.sync_ime();
        }
        used
    }

    /// Whether the chat screen is open (its buttons show).
    fn chat_open(&self) -> bool {
        self.title.is_none() && self.screen == Screen::Chat
    }

    /// iOS: how far up, in GUI pixels, the chat screen and its lines go so the keyboard doesn't
    /// cover what you type. 0 without the keyboard or the chat.
    pub(super) fn chat_lift(&self, size: [u32; 2]) -> f32 {
        if !self.chat_open() {
            return 0.0;
        }
        #[cfg(target_os = "ios")]
        let covered = horizon_threads::ios_keyboard::covered();
        #[cfg(not(target_os = "ios"))]
        let covered = 0.0f32;
        if covered <= 0.0 {
            return 0.0;
        }
        // The GUI ends at the safe area's bottom when that is on.
        let [_, _, _, inset_bottom] = self.safe_insets();
        let pixels = (covered * size[1] as f32 - inset_bottom).max(0.0);
        (pixels / HudBatch::new(size).scale).ceil()
    }

    /// A chat button: Tab, Paste or Enter.
    fn touch_chat_key(&mut self, key: ChatKey, event_loop: &dyn EventLoopCtl) {
        match key {
            ChatKey::Tab => self.replay_line("key tab tap", event_loop),
            ChatKey::Enter => self.keyboard_return(event_loop),
            ChatKey::Paste => {
                #[cfg(target_os = "ios")]
                if let Some(text) = horizon_threads::ios_pasteboard::get() {
                    self.ime_commit(&text.replace(['\r', '\n'], " "));
                }
            }
        }
    }

    /// A finger on the glass (`WindowEvent::Touch`).
    pub(super) fn touch_event(&mut self, event_loop: &dyn EventLoopCtl, id: WindowId, touch: Touch) {
        if !Controls::enabled() {
            return;
        }
        let Some(size) = self.touch_size() else {
            return;
        };
        self.touch.load(size);
        let Some(layout) = self.touch_layout() else {
            return;
        };
        let layout = self.chrome_wheel_only(layout);
        let Some(window) = self.window.clone() else {
            return;
        };
        let size = self.renderer.as_ref().map_or_else(
            || horizon_client::gfx::surface_size(&window).into(),
            |r| [r.config.width, r.config.height],
        );
        let at = touch_pixels(&window, size, &touch);
        if self.touch.editor.is_some() {
            self.last_input = Instant::now();
            return self.touch_editor_event(&touch, at, size);
        }
        let world = self.touch_world();
        // The GUI is drawn in the safe area (hud::SAFE_INSETS) when that is on: the pointer is
        // in its pixels.
        let [inset_left, inset_top, _, _] = self.safe_insets();
        // The chat is drawn higher while the keyboard is up (`chat_lift`): so is the pointer.
        let inset_top = inset_top - self.chat_lift(size) * HudBatch::new(size).scale;
        // The chat screen's own buttons.
        if self.chat_open() && touch.phase == TouchPhase::Started {
            let p = [at[0] as f32, at[1] as f32];
            if let Some(&(key, _, _)) = layout.chat_keys.iter().find(|(_, _, r)| inside(*r, p)) {
                self.last_input = Instant::now();
                return self.touch_chat_key(key, event_loop);
            }
        }
        // The system keyboard covers half the screen and the game's fields keep the focus: a tap
        // on a text field brings it up, a tap anywhere else puts it away. Chat's line is the
        // screen's bottom 16 GUI pixels.
        if !world && touch.phase == TouchPhase::Started {
            let batch = HudBatch::new(size);
            let gui = (
                (at[0] as f32 - inset_left) / batch.scale,
                (at[1] as f32 - inset_top) / batch.scale,
            );
            let chat_line = self.chat_open() && gui.1 >= batch.height - 16.0;
            self.touch.keyboard_hidden =
                !(chat_line || super::pad_menu::field_at(&self.pad_visible_targets(), gui));
        }
        // Bedrock's hotbar: a tap on a slot picks it. Only a finger that went down on the bar
        // and stayed put: a drag from there turns the view as ever, and a finger on a touch
        // button is the button's. In the world only: a screen's pointer or a menu takes it.
        if world && !self.ui.hide_gui {
            let batch = HudBatch::new(size);
            let gui = [
                (at[0] as f32 - inset_left) / batch.scale,
                (at[1] as f32 - inset_top) / batch.scale,
            ];
            match touch.phase {
                TouchPhase::Started => {
                    if let Some(slot) = hotbar_slot_at(gui[0], gui[1], batch.width, batch.height)
                        && !self.touch.on_a_button(at, &layout, world)
                    {
                        self.touch.hotbar_tap = Some((touch.id, slot, at));
                    }
                }
                TouchPhase::Moved => {
                    if let Some((id, _, start)) = self.touch.hotbar_tap
                        && id == touch.id
                        && (at[0] - start[0]).hypot(at[1] - start[1])
                            > f64::from(batch.scale) * 6.0
                    {
                        self.touch.hotbar_tap = None;
                    }
                }
                TouchPhase::Ended => {
                    if let Some((id, slot, _)) = self.touch.hotbar_tap.take()
                        && id == touch.id
                    {
                        self.pick_hotbar(slot);
                    }
                }
                TouchPhase::Cancelled => {
                    if self.touch.hotbar_tap.is_some_and(|(id, ..)| id == touch.id) {
                        self.touch.hotbar_tap = None;
                    }
                }
                _ => {}
            }
        }
        let outs = self
            .touch
            .touch(touch.id, touch.phase, at, Instant::now(), world, &layout);
        self.last_input = Instant::now();
        for out in outs {
            let out = match out {
                Out::Cursor([x, y]) => {
                    Out::Cursor([x - f64::from(inset_left), y - f64::from(inset_top)])
                }
                out => out,
            };
            match (out, out.window_event()) {
                (_, Some(event)) => {
                    self.handle_window_event(event_loop, id, event, input_trace::InputOrigin::User);
                }
                // MouseHandler.onMove with the pointer grabbed, as `device_event` does.
                (Out::Look(x, y), None) => {
                    if self.pending_save.is_none() && self.touch_world() {
                        let speed = f64::from(horizon_client::ios_extras::look_speed());
                        self.mouse.add_motion(x * speed, y * speed);
                    }
                }
                (Out::Escape, None) => {
                    if let Err(e) = self.pad_back() {
                        log::warn!("Horizon: Esc: {e}");
                    }
                }
                // The control socket's own key path: F3 combinations, F2's screenshot and the
                // rest behave as on a keyboard.
                (Out::Keyboard, None) => {
                    self.touch.keyboard_hidden = !self.touch.keyboard_hidden;
                    self.sync_ime();
                }
                (Out::Keys(keys, down), None) => {
                    let names: Vec<&str> = if down {
                        keys.to_vec()
                    } else {
                        keys.iter().rev().copied().collect()
                    };
                    for name in names {
                        if self.vc_touch(name, down) {
                            continue;
                        }
                        let action = if down { "down" } else { "up" };
                        self.replay_line(&format!("key {name} {action}"), event_loop);
                    }
                }
                _ => {}
            }
        }
    }

    /// iOS: the system keyboard's return key, which types a line break the game's fields don't
    /// take: Enter, as the keyboard's would be (it sends a chat line, runs a command, confirms a
    /// sign or a screen), and the keyboard goes away. Over the title, with no world, the screens
    /// have their Done buttons: the keyboard goes away only.
    pub(super) fn keyboard_return(&mut self, event_loop: &dyn EventLoopCtl) {
        self.touch.keyboard_hidden = true;
        if self.title.is_none() && self.player.is_some() {
            self.replay_line("key enter tap", event_loop);
        }
        self.sync_ime();
    }

    /// iOS: the app stopped being the active one (the app switcher, a call, the lock screen) or
    /// is active again. The window's focus says so to the game: it pauses, which saves the
    /// world, and lets go of what was held.
    pub(super) fn app_active(&mut self, event_loop: &dyn EventLoopCtl, active: bool) {
        let Some(id) = self.window.as_ref().map(|w| w.id()) else {
            return;
        };
        if self.focused != active {
            self.handle_window_event(
                event_loop,
                id,
                WindowEvent::Focused(active),
                input_trace::InputOrigin::User,
            );
        }
        if !active {
            // Now, not after the half second a desktop window waits: the app may be off the
            // screen and stopped before then, and the pause is what saves the world.
            let now = Instant::now();
            self.focus_lost = Some(now.checked_sub(Duration::from_secs(1)).unwrap_or(now));
            self.pause_if_inactive();
        }
    }

    /// Edit HUD over the title: the layout where it would be in the world, the tools and the Add
    /// list.
    fn draw_touch_editor(&mut self, batch: &mut HudBatch) {
        use super::touch_editor::{Ctx, MenuItem, MoreItem, Sel, Vis};
        if let Some(editor) = &mut self.touch.editor {
            editor.tick(Instant::now());
        }
        // iOS: a layout file chosen in the system file picker imports as soon as it is back.
        #[cfg(target_os = "ios")]
        {
            if let Some(size) = self.touch_size() {
                let defaults = self.default_hud(size);
                if let Some(editor) = &mut self.touch.editor {
                    editor.poll_picked_file(&defaults);
                }
            }
        }
        let Some(size) = self.touch_size() else {
            return;
        };
        let Some(layout) = self.touch.editor.as_ref().map(|e| e.current().clone()) else {
            return;
        };
        let Some(editor) = self.touch.editor.as_ref() else {
            return;
        };
        let fsize = [size[0] as f32, size[1] as f32];
        let s = batch.scale;
        let atlas = &self.gui.atlas;
        let white = rgba(255, 255, 255, 230);
        let selected = rgba(90, 160, 255, 170);
        // 100% on the slider is 50% real opacity: buttons should never cover the view completely.
        let opacity = layout.opacity * horizon_client::ios_extras::opacity() * 0.5;
        let fade = |a: u8| (f32::from(a) * opacity).round() as u8;
        batch.fill(atlas, 0.0, 0.0, fsize[0] / s, fsize[1] / s, rgba(0, 0, 0, 150));
        let stick = layout.stick_rect(fsize);
        let [zx, zy, zw, zh] = stick.map(|v| v / s);
        let zone = if editor.selected == Some(Sel::Stick) {
            rgba(90, 160, 255, 60)
        } else {
            rgba(255, 255, 255, 18)
        };
        batch.fill(atlas, zx, zy, zw, zh, zone);
        let note = super::touch_editor::tr4(
            "Move stick area",
            "移动摇杆区",
            "Зона стика",
            "移動スティック領域",
        );
        batch.text(atlas, &note, zx + 6.0, zy + 6.0, rgba(255, 255, 255, 140), true);
        let esc_fill = if editor.selected == Some(Sel::Esc) {
            selected
        } else {
            rgba(0, 0, 0, fade(160))
        };
        ed_plate(
            batch,
            atlas,
            layout.esc_rect(fsize).map(|v| v / s),
            esc_fill,
            "Esc",
        );
        for (i, b) in layout.buttons.iter().enumerate() {
            let label = b
                .label
                .as_deref()
                .or_else(|| find_action(&b.id).map(|a| a.label))
                .unwrap_or("?");
            let rect = b.rect(fsize).map(|v| v / s);
            let is_sel = editor.selected == Some(Sel::Button(i));
            let radius = b.radius * rect[2].min(rect[3]);
            let fill = if is_sel {
                selected
            } else if b.bg != 0 {
                with_alpha(b.bg, opacity * b.opacity * 0.5)
            } else {
                rgba(255, 255, 255, fade((25.0 * b.opacity) as u8))
            };
            if b.border > 0.0 {
                let bw = b.border / s;
                let bc = if b.border_color != 0 {
                    with_alpha(b.border_color, opacity * b.opacity * 0.5)
                } else {
                    rgba(0, 0, 0, fade(235))
                };
                ed_rrect(
                    batch,
                    atlas,
                    rect[0] - bw,
                    rect[1] - bw,
                    rect[2] + bw * 2.0,
                    rect[3] + bw * 2.0,
                    radius + bw,
                    bc,
                );
            } else {
                batch.fill(
                    atlas,
                    rect[0] - 1.0,
                    rect[1] - 1.0,
                    rect[2] + 2.0,
                    rect[3] + 2.0,
                    with_alpha(rgba(0, 0, 0, fade(235)), b.opacity * 0.5),
                );
            }
            ed_rrect(batch, atlas, rect[0], rect[1], rect[2], rect[3], radius, fill);
            ed_label(batch, atlas, rect, label, white);
            if is_sel {
                // Selection outline and the resize handle.
                let blue = rgba(90, 160, 255, 230);
                batch.fill(atlas, rect[0] - 1.0, rect[1] - 1.0, rect[2] + 2.0, 1.5, blue);
                batch.fill(
                    atlas,
                    rect[0] - 1.0,
                    rect[1] + rect[3] - 0.5,
                    rect[2] + 2.0,
                    1.5,
                    blue,
                );
                batch.fill(atlas, rect[0] - 1.0, rect[1] - 1.0, 1.5, rect[3] + 2.0, blue);
                batch.fill(
                    atlas,
                    rect[0] + rect[2] - 0.5,
                    rect[1] - 1.0,
                    1.5,
                    rect[3] + 2.0,
                    blue,
                );
                let r = fsize[0].min(fsize[1]) * 0.15 * 0.36 / s;
                let h = [
                    rect[0] + rect[2] - r * 0.5,
                    rect[1] + rect[3] - r * 0.5,
                    r,
                    r,
                ];
                batch.fill(atlas, h[0], h[1], h[2], h[3], rgba(255, 255, 255, 240));
                batch.fill(
                    atlas,
                    h[0] + 1.0,
                    h[1] + 1.0,
                    h[2] - 2.0,
                    h[3] - 2.0,
                    rgba(90, 160, 255, 240),
                );
            }
        }
        // Alignment guides: a centre line when the selected button sits on the centre or
        // another button's centre.
        if let Some(Sel::Button(i)) = editor.selected
            && let Some(b) = layout.buttons.get(i)
        {
            let eps = 0.012;
            let mut xs: Vec<f32> = vec![0.5];
            let mut ys: Vec<f32> = vec![0.5];
            for (j, o) in layout.buttons.iter().enumerate() {
                if j != i {
                    xs.push(o.x);
                    ys.push(o.y);
                }
            }
            let guide = rgba(90, 160, 255, 170);
            let sw = fsize[0] / s;
            let sh = fsize[1] / s;
            if xs.iter().any(|c| (b.x - c).abs() <= eps) {
                batch.fill(atlas, sw * b.x - 0.5, 0.0, 1.0, sh, guide);
            }
            if ys.iter().any(|c| (b.y - c).abs() <= eps) {
                batch.fill(atlas, 0.0, sh * b.y - 0.5, sw, 1.0, guide);
            }
        }
        let clean = editor.renaming.is_none()
            && editor.picking_key.is_none()
            && !editor.picking
            && !editor.menu_open
            && !editor.layouts_open
            && !editor.inspector_open;
        if clean {
            let hint = super::touch_editor::tr4(
                "Long-press blank space for more options",
                "长按屏幕空白处显示更多选项",
                "Долгое нажатие на пустое место — меню",
                "空白を長押しでメニュー",
            );
            let tw = HudBatch::text_width(atlas, &hint);
            batch.text(
                atlas,
                &hint,
                (fsize[0] / s - tw) / 2.0,
                fsize[1] / s * 0.5,
                rgba(255, 255, 255, 170),
                true,
            );
        }
        let show_ctx = !editor.inspector_open
            && !editor.picking
            && !editor.menu_open
            && !editor.layouts_open
            && editor.renaming.is_none()
            && editor.picking_key.is_none();
        if show_ctx
            && let Some(Sel::Button(i)) = editor.selected
            && layout.buttons.get(i).is_some()
        {
            for &(action, r) in &super::touch_editor::context_menu(fsize) {
                let (label, fill) = match action {
                    Ctx::Edit => (
                        super::touch_editor::tr4("Edit", "修改", "Изменить", "編集"),
                        rgba(70, 70, 70, 240),
                    ),
                    Ctx::Copy => (
                        super::touch_editor::tr4("Copy", "复制", "Копировать", "コピー"),
                        rgba(70, 70, 70, 240),
                    ),
                    Ctx::Delete => (
                        super::touch_editor::tr4("Delete", "删除", "Удалить", "削除"),
                        rgba(125, 50, 50, 240),
                    ),
                };
                ed_plate(batch, atlas, r.map(|v| v / s), fill, &label);
            }
        }
        if editor.menu_open {
            if editor.more_open {
                for &(item, r) in &super::touch_editor::more_items(fsize) {
                    let (label, fill) = match item {
                        MoreItem::ImportFile => (
                            super::touch_editor::tr4(
                                "Import File",
                                "导入文件",
                                "Импорт",
                                "ファイル読込",
                            ),
                            rgba(70, 70, 70, 240),
                        ),
                        MoreItem::ExportFile => (
                            super::touch_editor::tr4(
                                "Export File",
                                "导出文件",
                                "Экспорт",
                                "ファイル保存",
                            ),
                            rgba(70, 70, 70, 240),
                        ),
                        MoreItem::CopyCode => (
                            super::touch_editor::tr4(
                                "Copy Code",
                                "复制分享码",
                                "Код",
                                "コードコピー",
                            ),
                            rgba(70, 70, 70, 240),
                        ),
                        MoreItem::PasteCode => (
                            super::touch_editor::tr4(
                                "Paste Code",
                                "导入分享码",
                                "Вставить код",
                                "コード読込",
                            ),
                            rgba(70, 70, 70, 240),
                        ),
                        MoreItem::Layouts => (
                            super::touch_editor::tr4(
                                "Layouts",
                                "布局管理",
                                "Схемы",
                                "レイアウト",
                            ),
                            rgba(70, 118, 190, 245),
                        ),
                        MoreItem::Undo => (
                            super::touch_editor::tr4("Undo", "撤销", "Отменить", "元に戻す"),
                            rgba(70, 70, 70, 240),
                        ),
                        MoreItem::Redo => (
                            super::touch_editor::tr4(
                                "Redo",
                                "重做",
                                "Повторить",
                                "やり直し",
                            ),
                            rgba(70, 70, 70, 240),
                        ),
                    };
                    ed_plate(batch, atlas, r.map(|v| v / s), fill, &label);
                }
            }
            for &(item, r) in &super::touch_editor::menu_items(fsize) {
                let (label, fill) = match item {
                    MenuItem::Exit => (
                        super::touch_editor::tr4("Exit", "退出", "Выход", "終了"),
                        rgba(125, 50, 50, 240),
                    ),
                    MenuItem::Save => (
                        super::touch_editor::tr4("Save", "储存", "Сохранить", "保存"),
                        rgba(60, 130, 90, 240),
                    ),
                    MenuItem::Load => (
                        super::touch_editor::tr4("Load", "载入", "Загрузить", "読み込み"),
                        rgba(70, 90, 130, 240),
                    ),
                    MenuItem::SafeArea => (
                        super::touch_editor::tr4(
                            "Safe Area",
                            "安全区",
                            "Безопасная зона",
                            "セーフエリア",
                        ),
                        rgba(70, 70, 70, 240),
                    ),
                    MenuItem::Add => (
                        super::touch_editor::tr4(
                            "Add Button",
                            "添加按钮",
                            "Добавить",
                            "追加",
                        ),
                        rgba(70, 118, 190, 245),
                    ),
                    MenuItem::More => (
                        super::touch_editor::tr4("More", "更多", "Ещё", "その他"),
                        rgba(70, 70, 70, 240),
                    ),
                };
                ed_plate(batch, atlas, r.map(|v| v / s), fill, &label);
            }
        }
        if editor.picking {
            let (panel, tiles) = super::touch_editor::picker(fsize, &layout.buttons);
            let [px, py, pw, ph] = panel.map(|v| v / s);
            batch.fill(atlas, px - 1.0, py - 1.0, pw + 2.0, ph + 2.0, rgba(255, 255, 255, 90));
            batch.fill(atlas, px, py, pw, ph, rgba(20, 20, 20, 235));
            let title = super::touch_editor::tr4(
                "Add a button",
                "添加按钮",
                "Добавить кнопку",
                "ボタンを追加",
            );
            let tw = HudBatch::text_width(atlas, &title);
            batch.text(atlas, &title, px + (pw - tw) / 2.0, py + 6.0, white, true);
            for (action, r) in tiles {
                ed_plate(
                    batch,
                    atlas,
                    r.map(|v| v / s),
                    rgba(70, 70, 70, 230),
                    ACTIONS[action].name,
                );
            }
        }
        if let Some(slot) = editor.picking_key {
            let (panel, tiles) = super::touch_editor::key_picker(fsize);
            let [px, py, pw, ph] = panel.map(|v| v / s);
            batch.fill(atlas, px - 1.0, py - 1.0, pw + 2.0, ph + 2.0, rgba(255, 255, 255, 90));
            batch.fill(atlas, px, py, pw, ph, rgba(20, 20, 20, 240));
            let title = super::touch_editor::tr4(
                "Pick a key for this slot",
                "为这个槽位选择按键",
                "Выберите клавишу",
                "この枠にキーを割り当て",
            );
            let t = format!("{title} {}", slot + 1);
            let tw = HudBatch::text_width(atlas, &t);
            batch.text(atlas, &t, px + (pw - tw) / 2.0, py + 6.0, white, true);
            for (key, r) in tiles {
                let label = key.unwrap_or("NONE");
                let fill = if key.is_none() {
                    rgba(125, 50, 50, 230)
                } else {
                    rgba(70, 70, 70, 230)
                };
                ed_plate(batch, atlas, r.map(|v| v / s), fill, label);
            }
        }
        if editor.layouts_open {
            let g = super::touch_editor::layouts_panel(fsize, editor.layouts.len());
            let [px, py, pw, ph] = g.panel.map(|v| v / s);
            batch.fill(atlas, px - 1.0, py - 1.0, pw + 2.0, ph + 2.0, rgba(255, 255, 255, 70));
            batch.fill(atlas, px, py, pw, ph, rgba(20, 22, 28, 240));
            let title = super::touch_editor::tr4(
                "Layouts",
                "布局管理",
                "Схемы управления",
                "レイアウト",
            );
            batch.text(atlas, &title, px + 8.0, py + 8.0, white, true);
            for (i, row, ren, del, def) in &g.rows {
                let is_active = *i == editor.active;
                let fill = if is_active {
                    rgba(50, 70, 110, 240)
                } else {
                    rgba(48, 52, 60, 230)
                };
                let r = row.map(|v| v / s);
                batch.fill(atlas, r[0], r[1], r[2], r[3], fill);
                let name = editor
                    .names
                    .get(*i)
                    .filter(|n| !n.is_empty())
                    .cloned()
                    .unwrap_or_else(|| {
                        format!(
                            "{} {}",
                            super::touch_editor::tr4("Layout", "布局", "Схема", "レイアウト"),
                            i + 1
                        )
                    });
                batch.text(atlas, &name, r[0] + 6.0, r[1] + (r[3] - 8.0) / 2.0, white, true);
                ed_plate(
                    batch,
                    atlas,
                    def.map(|v| v / s),
                    rgba(70, 118, 190, 240),
                    "*",
                );
                ed_plate(
                    batch,
                    atlas,
                    ren.map(|v| v / s),
                    rgba(70, 70, 70, 240),
                    "E",
                );
                ed_plate(
                    batch,
                    atlas,
                    del.map(|v| v / s),
                    rgba(125, 50, 50, 240),
                    "X",
                );
            }
            ed_plate(
                batch,
                atlas,
                g.new_btn.map(|v| v / s),
                rgba(70, 70, 70, 240),
                &super::touch_editor::tr4("New", "新建", "Новая", "新規"),
            );
            ed_plate(
                batch,
                atlas,
                g.copy_btn.map(|v| v / s),
                rgba(70, 70, 70, 240),
                &super::touch_editor::tr4("Copy", "复制", "Копия", "複製"),
            );
            ed_plate(
                batch,
                atlas,
                g.close_btn.map(|v| v / s),
                rgba(70, 118, 190, 245),
                &super::touch_editor::tr4("Close", "关闭", "Закрыть", "閉じる"),
            );
        }
        if editor.inspector_open
            && let Some(Sel::Button(i)) = editor.selected
            && let Some(b) = layout.buttons.get(i)
        {
            let pg = super::touch_editor::panel(fsize, editor.panel_pos);
            let [px, py, pw, ph] = pg.rect.map(|v| v / s);
            batch.fill(atlas, px + 3.0, py + 3.0, pw, ph, rgba(0, 0, 0, 90));
            batch.fill(atlas, px - 1.0, py - 1.0, pw + 2.0, ph + 2.0, rgba(255, 255, 255, 60));
            batch.fill(atlas, px, py, pw, ph, rgba(24, 26, 31, 232));
            let [hx, hy, hw, hh] = pg.header.map(|v| v / s);
            batch.fill(atlas, hx, hy + hh - 1.0, hw, 1.0, rgba(240, 138, 60, 220));
            let label = b
                .label
                .as_deref()
                .or_else(|| find_action(&b.id).map(|a| a.label))
                .unwrap_or("?");
            let title = format!(
                "{}: {label}",
                super::touch_editor::tr4("Properties", "属性", "Свойства", "プロパティ")
            );
            let title_x = (pg.close[0] + pg.close[2]) / s + 6.0;
            batch.text(atlas, &title, title_x, hy + (hh - 8.0) / 2.0, white, true);
            ed_plate(batch, atlas, pg.close.map(|v| v / s), rgba(125, 50, 50, 240), "X");
            ed_plate(batch, atlas, pg.confirm.map(|v| v / s), rgba(50, 130, 70, 240), "OK");
            let name = format!(
                "{}: {label}",
                super::touch_editor::tr4("Name", "名称", "Имя", "名前")
            );
            ed_plate(batch, atlas, pg.name.map(|v| v / s), rgba(58, 62, 70, 235), &name);
            let ix = pg.name[0] / s;
            let size_y = pg.size_val[0][1] / s + (pg.size_val[0][3] / s - 8.0) / 2.0;
            let size_label = super::touch_editor::tr4("Size", "大小", "Размер", "サイズ");
            batch.text(atlas, &size_label, ix, size_y, rgba(235, 235, 240, 230), true);
            for k in 0..2 {
                ed_plate(batch, atlas, pg.size_minus[k].map(|v| v / s), rgba(58, 62, 70, 235), "-");
                ed_plate(batch, atlas, pg.size_plus[k].map(|v| v / s), rgba(58, 62, 70, 235), "+");
                let val = if k == 0 {
                    (b.size * b.aspect * super::touch_editor::SCREEN_SHORT).round()
                } else {
                    (b.size * super::touch_editor::SCREEN_SHORT).round()
                };
                ed_plate(
                    batch,
                    atlas,
                    pg.size_val[k].map(|v| v / s),
                    rgba(34, 37, 44, 235),
                    &format!("{val:.0}"),
                );
            }
            for slot in 0..4 {
                let key = b.keys[slot].as_deref().unwrap_or("NONE");
                let text = format!("{}: {}", slot + 1, key);
                ed_plate(
                    batch,
                    atlas,
                    pg.slots[slot].map(|v| v / s),
                    rgba(58, 62, 70, 235),
                    &text,
                );
            }
            let toggle_names = [
                super::touch_editor::tr4("Toggleable", "可切换", "Переключение", "切替"),
                super::touch_editor::tr4("Pass-through", "鼠标传入", "Пропуск", "パススルー"),
                super::touch_editor::tr4("Swipeable", "可滑动", "Свайп", "スワイプ"),
            ];
            let toggles = [b.toggleable, b.pass_through, b.swipeable];
            for k in 0..3 {
                let r = pg.toggle_rows[k];
                let y = r[1] / s + (r[3] / s - 8.0) / 2.0;
                batch.text(atlas, &toggle_names[k], r[0] / s, y, rgba(235, 235, 240, 230), true);
                let bx = pg.toggle_box[k].map(|v| v / s);
                batch.fill(
                    atlas,
                    bx[0],
                    bx[1],
                    bx[2],
                    bx[3],
                    if toggles[k] {
                        rgba(70, 150, 90, 240)
                    } else {
                        rgba(60, 64, 74, 240)
                    },
                );
                let knob = (bx[3] * 0.8).max(3.0);
                let kx = if toggles[k] {
                    bx[0] + bx[2] - knob - 2.0
                } else {
                    bx[0] + 2.0
                };
                batch.fill(
                    atlas,
                    kx,
                    bx[1] + (bx[3] - knob) / 2.0,
                    knob,
                    knob,
                    rgba(255, 255, 255, 240),
                );
            }
            let bg_y = pg.bg_swatch[0][1] / s + (pg.bg_swatch[0][3] / s - 8.0) / 2.0;
            batch.text(
                atlas,
                &super::touch_editor::tr4("Background", "背景色", "Фон", "背景色"),
                ix,
                bg_y,
                rgba(235, 235, 240, 230),
                true,
            );
            for (k, r) in pg.bg_swatch.iter().enumerate() {
                let c = BG_COLORS[k];
                let rr = r.map(|v| v / s);
                if c == 0 {
                    batch.fill(atlas, rr[0], rr[1], rr[2], rr[3], rgba(40, 43, 50, 240));
                    batch.fill(atlas, rr[0], rr[1], rr[2], 1.0, rgba(200, 200, 205, 230));
                    batch.fill(atlas, rr[0], rr[1], 1.0, rr[3], rgba(200, 200, 205, 230));
                } else {
                    batch.fill(atlas, rr[0], rr[1], rr[2], rr[3], c);
                }
                if b.bg == c {
                    batch.fill(
                        atlas,
                        rr[0] - 1.0,
                        rr[1] - 1.0,
                        rr[2] + 2.0,
                        1.5,
                        rgba(240, 138, 60, 255),
                    );
                    batch.fill(
                        atlas,
                        rr[0] - 1.0,
                        rr[1] + rr[3] - 0.5,
                        rr[2] + 2.0,
                        1.5,
                        rgba(240, 138, 60, 255),
                    );
                }
            }
            let border_y = pg.border_val[1] / s + (pg.border_val[3] / s - 8.0) / 2.0;
            batch.text(
                atlas,
                &super::touch_editor::tr4("Border", "边框", "Рамка", "枠線"),
                ix,
                border_y,
                rgba(235, 235, 240, 230),
                true,
            );
            ed_plate(
                batch,
                atlas,
                pg.border_minus.map(|v| v / s),
                rgba(58, 62, 70, 235),
                "-",
            );
            ed_plate(
                batch,
                atlas,
                pg.border_plus.map(|v| v / s),
                rgba(58, 62, 70, 235),
                "+",
            );
            ed_plate(
                batch,
                atlas,
                pg.border_val.map(|v| v / s),
                rgba(34, 37, 44, 235),
                &format!("{:.0}", b.border),
            );
            let bcol_y = pg.bcol_swatch[0][1] / s + (pg.bcol_swatch[0][3] / s - 8.0) / 2.0;
            batch.text(
                atlas,
                &super::touch_editor::tr4("Border color", "边框色", "Цвет рамки", "枠線色"),
                ix,
                bcol_y,
                rgba(235, 235, 240, 230),
                true,
            );
            for (k, r) in pg.bcol_swatch.iter().enumerate() {
                let c = BG_COLORS[k];
                let rr = r.map(|v| v / s);
                if c == 0 {
                    batch.fill(atlas, rr[0], rr[1], rr[2], rr[3], rgba(40, 43, 50, 240));
                    batch.fill(atlas, rr[0], rr[1], rr[2], 1.0, rgba(200, 200, 205, 230));
                    batch.fill(atlas, rr[0], rr[1], 1.0, rr[3], rgba(200, 200, 205, 230));
                } else {
                    batch.fill(atlas, rr[0], rr[1], rr[2], rr[3], c);
                }
                if b.border_color == c {
                    batch.fill(
                        atlas,
                        rr[0] - 1.0,
                        rr[1] - 1.0,
                        rr[2] + 2.0,
                        1.5,
                        rgba(240, 138, 60, 255),
                    );
                    batch.fill(
                        atlas,
                        rr[0] - 1.0,
                        rr[1] + rr[3] - 0.5,
                        rr[2] + 2.0,
                        1.5,
                        rgba(240, 138, 60, 255),
                    );
                }
            }
            let radius_y = pg.radius_val[1] / s + (pg.radius_val[3] / s - 8.0) / 2.0;
            batch.text(
                atlas,
                &super::touch_editor::tr4("Corner radius", "圆角", "Угол", "角丸"),
                ix,
                radius_y,
                rgba(235, 235, 240, 230),
                true,
            );
            ed_plate(
                batch,
                atlas,
                pg.radius_minus.map(|v| v / s),
                rgba(58, 62, 70, 235),
                "-",
            );
            ed_plate(
                batch,
                atlas,
                pg.radius_plus.map(|v| v / s),
                rgba(58, 62, 70, 235),
                "+",
            );
            ed_plate(
                batch,
                atlas,
                pg.radius_val.map(|v| v / s),
                rgba(34, 37, 44, 235),
                &format!("{:.0}%", b.radius * 100.0),
            );
            let [sx, sy, sw, sh] = pg.slider.map(|v| v / s);
            let caption = format!(
                "{}: {:.0}%",
                super::touch_editor::tr4("Opacity", "不透明度", "Прозрачность", "不透明度"),
                b.opacity * 100.0
            );
            batch.text(atlas, &caption, sx, sy - 11.0, rgba(255, 255, 255, 220), true);
            batch.fill(atlas, sx, sy, sw, sh, rgba(255, 255, 255, 55));
            let fill_w = sw * b.opacity;
            batch.fill(atlas, sx, sy, fill_w, sh, rgba(240, 138, 60, 240));
            let knob = (sh * 1.8).max(7.0);
            batch.fill(
                atlas,
                sx + fill_w - knob / 2.0,
                sy + sh / 2.0 - knob / 2.0,
                knob,
                knob,
                rgba(255, 255, 255, 250),
            );
            let active = if b.ingame && b.menu {
                Some(Vis::Always)
            } else if b.ingame {
                Some(Vis::InGame)
            } else if b.menu {
                Some(Vis::InMenu)
            } else {
                None
            };
            for &(vis, r) in &pg.vis {
                let label = match vis {
                    Vis::Always => super::touch_editor::tr4("Always", "始终", "Всегда", "常に"),
                    Vis::InGame => super::touch_editor::tr4("In game", "游戏内", "В игре", "ゲーム内"),
                    Vis::InMenu => super::touch_editor::tr4("In menu", "菜单内", "В меню", "メニュー内"),
                };
                let fill = if active == Some(vis) {
                    rgba(70, 118, 190, 245)
                } else {
                    rgba(58, 62, 70, 230)
                };
                ed_plate(batch, atlas, r.map(|v| v / s), fill, &label);
            }
        }
        if let Some(rename) = &editor.renaming {
            let (field, cancel, save) = super::touch_editor::rename_panel(fsize);
            batch.fill(atlas, 0.0, 0.0, fsize[0] / s, fsize[1] / s, rgba(0, 0, 0, 170));
            let [fx, fy, fw, fh] = field.map(|v| v / s);
            batch.fill(atlas, fx - 1.0, fy - 1.0, fw + 2.0, fh + 2.0, rgba(255, 255, 255, 140));
            batch.fill(atlas, fx, fy, fw, fh, rgba(15, 15, 15, 245));
            let cursor = format!("{}_", rename.text);
            let tw = HudBatch::text_width(atlas, &cursor);
            let fit = ((fw - 12.0) / tw.max(1.0)).min(1.0);
            let (lx, ly) = (fx + 6.0, fy + (fh - 8.0) / 2.0);
            let start = batch.vertices.len();
            batch.text(atlas, &cursor, 0.0, 0.0, white, true);
            for v in &mut batch.vertices[start..] {
                v.pos = [lx + v.pos[0] * fit, ly + v.pos[1] * fit];
            }
            let hint = if rename.layout {
                super::touch_editor::tr4(
                    "Type the layout's name, then Save",
                    "输入布局名称后点保存",
                    "Введите имя схемы и нажмите Сохранить",
                    "レイアウト名を入力して保存",
                )
            } else {
                super::touch_editor::tr4(
                    "Type the button's name, then Save",
                    "输入按钮名称后点保存",
                    "Введите имя кнопки и нажмите Сохранить",
                    "ボタン名を入力して保存",
                )
            };
            let hw = HudBatch::text_width(atlas, &hint);
            batch.text(
                atlas,
                &hint,
                fx + (fw - hw) / 2.0,
                fy - 14.0,
                rgba(255, 255, 255, 200),
                true,
            );
            ed_plate(
                batch,
                atlas,
                cancel.map(|v| v / s),
                rgba(120, 50, 50, 240),
                &super::touch_editor::tr4("Cancel", "取消", "Отмена", "キャンセル"),
            );
            ed_plate(
                batch,
                atlas,
                save.map(|v| v / s),
                rgba(50, 130, 70, 240),
                &super::touch_editor::tr4("Save", "保存", "Сохранить", "保存"),
            );
        }
        if let Some((msg, _)) = &editor.toast {
            let tw = HudBatch::text_width(atlas, msg);
            let bx = (fsize[0] / s - tw) / 2.0 - 8.0;
            let by = fsize[1] / s * 0.40;
            batch.fill(atlas, bx, by, tw + 16.0, 20.0, rgba(0, 0, 0, 200));
            batch.text(atlas, msg, bx + 8.0, by + 6.0, rgba(255, 255, 255, 235), true);
        }
    }

    /// On the launcher's own pages only the scroll wheel buttons stay (the rest is chrome UI).
    fn chrome_wheel_only(&self, mut layout: Layout) -> Layout {
        if self.title.as_ref().is_some_and(|title| {
            matches!(
                title.mode,
                horizon_client::title::Mode::Launcher | horizon_client::title::Mode::LauncherHelp
            )
        }) {
            // The scroll wheel buttons and the virtual mouse's switch stay: with the mouse
            // off on these pages nothing would show the pointer, and the switch would hide
            // with the rest of the layout.
            layout.keys.retain(|k| {
                k.menu && matches!(k.key, Key::Wheel(_) | Key::VirtualMouse)
            });
            layout.escape = [0.0, 0.0, 0.0, 0.0];
            layout.chat_keys.clear();
        }
        layout
    }

    /// The buttons and the stick over the HUD, while the fingers play the world.
    pub(super) fn draw_touch_controls(&mut self, batch: &mut HudBatch) {
        if !Controls::enabled() {
            return;
        }
        // Extra Settings' Keep Screen On, followed each frame.
        let awake = horizon_client::ios_extras::keep_awake();
        if awake != self.touch.awake {
            self.touch.awake = awake;
            #[cfg(target_os = "ios")]
            horizon_threads::ios_display::keep_awake(awake);
        }
        let Some(size) = self.touch_size() else {
            return;
        };
        self.touch.load(size);
        let Some(layout) = self.touch_layout() else {
            return;
        };
        if self.touch.editor.is_some() {
            return self.draw_touch_editor(batch);
        }
        // The launcher home and its help page are chrome: only the scroll wheel buttons stay.
        let layout = self.chrome_wheel_only(layout);
        let s = batch.scale;
        let atlas = &self.gui.atlas;
        // 100% on the slider is 50% real opacity: buttons should never cover the view completely.
        let opacity = layout.opacity * horizon_client::ios_extras::opacity() * 0.5;
        let fade = |a: u8| (f32::from(a) * opacity).round() as u8;
        // Full strength at 100%: the opacity controls below only scale these down.
        let idle = rgba(42, 45, 52, fade(245));
        let down = rgba(86, 102, 126, fade(250));
        let edge = rgba(0, 0, 0, fade(235));
        let ink = rgba(255, 255, 255, fade(250));
        if layout.escape[2] > 0.5 && layout.escape[3] > 0.5 {
            let [x, y, w, h] = layout.escape.map(|v| v / s);
            batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, edge);
            let plate = if self.touch.escape_held() {
                down
            } else {
                rgba(0, 0, 0, fade(90))
            };
            batch.fill(atlas, x, y, w, h, plate);
            let tw = HudBatch::text_width(atlas, "Esc");
            batch.text(
                atlas,
                "Esc",
                x + (w - tw) / 2.0,
                y + (h - 8.0) / 2.0,
                rgba(255, 255, 255, fade(220).max(60)),
                true,
            );
        }
        if self.chat_open() {
            for &(_, label, r) in &layout.chat_keys {
                let [x, y, w, h] = r.map(|v| v / s);
                batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, rgba(0, 0, 0, 90));
                batch.fill(atlas, x, y, w, h, rgba(0, 0, 0, 150));
                let tw = HudBatch::text_width(atlas, label);
                let white = rgba(255, 255, 255, 230);
                batch.text(atlas, label, x + (w - tw) / 2.0, y + (h - 8.0) / 2.0, white, true);
            }
        }
        let world = self.touch_world();
        if !(world && self.ui.hide_gui) {
            for (i, key) in layout.keys.iter().enumerate() {
                let visible = if self.touch.controls_hidden {
                    matches!(key.key, Key::HideControls)
                } else if world {
                    key.ingame
                } else {
                    key.menu && !matches!(key.key, Key::Pad(_) | Key::Trigger(_))
                };
                if !visible {
                    continue;
                }
                let rect = key.rect.map(|v| v / s);
                let [x, y, w, h] = rect;
                // The slider dims the box's background only and to at most half of what
                // the layout's own opacity allows: the label stays at its full strength,
                // so it reads clearly over a fainter box.
                let alpha = |c: u32| with_alpha(c, key.opacity * 0.5);
                let radius = key.radius * w.min(h);
                let held = self.touch.key_held(i);
                let fill = if key.bg != 0 {
                    with_alpha(key.bg, key.opacity * opacity * 0.5)
                } else {
                    let colour = if held { down } else { idle };
                    alpha(colour)
                };
                if key.border > 0.0 {
                    let bw = key.border / s;
                    let bc = if key.border_color != 0 {
                        with_alpha(key.border_color, key.opacity * opacity * 0.5)
                    } else {
                        alpha(edge)
                    };
                    ed_rrect(
                        batch,
                        atlas,
                        x - bw,
                        y - bw,
                        w + bw * 2.0,
                        h + bw * 2.0,
                        radius + bw,
                        bc,
                    );
                } else {
                    batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, alpha(edge));
                }
                ed_rrect(batch, atlas, x, y, w, h, radius, fill);
                ed_label(batch, atlas, rect, &key.label, ink);
            }
            if world && let Some((base, knob)) = self.touch.stick() {
                let r = layout.stick_radius / s;
                let [bx, by] = base.map(|v| v as f32 / s);
                batch.fill(atlas, bx - r - 1.0, by - r - 1.0, r * 2.0 + 2.0, r * 2.0 + 2.0, edge);
                batch.fill(atlas, bx - r, by - r, r * 2.0, r * 2.0, idle);
                let (dx, dy) = (knob[0] as f32 / s - bx, knob[1] as f32 / s - by);
                let length = dx.hypot(dy).max(0.001);
                let reach = length.min(r) / length;
                let k = r * 0.45;
                batch.fill(
                    atlas,
                    bx + dx * reach - k,
                    by + dy * reach - k,
                    k * 2.0,
                    k * 2.0,
                    down,
                );
            }
        }
        self.draw_touch_pointer(batch);
    }

    /// The virtual mouse's arrow, over everything else: the standard computer pointer
    /// (black outline, white fill), traced from the user's reference image.
    fn draw_touch_pointer(&mut self, batch: &mut HudBatch) {
        let Some(size) = self.touch_size() else {
            return;
        };
        let size = [size[0] as f32, size[1] as f32];
        if self.touch_world() {
            self.touch.pointer_world = true;
            return;
        }
        if self.touch.pointer_world || !self.touch.pointer_set {
            self.touch.center_pointer(size);
            self.touch.pointer_world = false;
        }
        if !self.touch.virtual_mouse {
            return;
        }
        const ARROW: [&str; 26] = [
            "o               ",
            "oo              ",
            "ooo             ",
            "o#oo            ",
            "o##oo           ",
            "o###o           ",
            "o####o          ",
            "o#####o         ",
            "o######o        ",
            "o######oo       ",
            "o#######oo      ",
            "o########oo     ",
            "o#########oo    ",
            "o##########oo   ",
            "o###########oo  ",
            "o############o  ",
            "o#######ooooooo ",
            "o#######oooooooo",
            "o####o###o      ",
            "o###ooo##o      ",
            "o##oo o##o      ",
            "o#oo  o###o     ",
            "ooo    o##o     ",
            "oo     o##oo    ",
            "o      oooo     ",
            "        oo      ",
        ];
        const PIXEL: f32 = 0.18;
        let s = batch.scale;
        let x = self.touch.pointer[0] as f32 / s;
        let y = self.touch.pointer[1] as f32 / s;
        let atlas = &self.gui.atlas;
        let outline = rgba(45, 45, 45, 235);
        let white = rgba(255, 255, 255, 250);
        let gray = rgba(120, 120, 120, 230);
        let dark_soft = rgba(40, 40, 40, 110);
        let light_soft = rgba(255, 255, 255, 90);
        for (row, line) in ARROW.iter().enumerate() {
            for (col, ch) in line.bytes().enumerate() {
                let colour = match ch {
                    b'o' => outline,
                    b'#' => white,
                    b'g' => gray,
                    b'.' => dark_soft,
                    b's' => light_soft,
                    _ => continue,
                };
                batch.fill(
                    atlas,
                    x + col as f32 * PIXEL,
                    y + row as f32 * PIXEL,
                    PIXEL * 1.04,
                    PIXEL * 1.04,
                    colour,
                );
            }
        }
    }
}

/// A plate with a dark outline, a fill and a centred label.
fn ed_plate(batch: &mut HudBatch, atlas: &HudAtlas, r: [f32; 4], fill: u32, label: &str) {
    let [x, y, w, h] = r;
    batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, rgba(0, 0, 0, 120));
    batch.fill(atlas, x, y, w, h, fill);
    ed_label(batch, atlas, r, label, rgba(255, 255, 255, 235));
}

/// Centred text that shrinks to stay inside `r`.
fn ed_label(batch: &mut HudBatch, atlas: &HudAtlas, r: [f32; 4], label: &str, color: u32) {
    let [x, y, w, h] = r;
    let tw = HudBatch::text_width(atlas, label);
    let fit = ((w - 4.0) / tw.max(1.0)).min(1.0);
    if fit >= 1.0 {
        batch.text(atlas, label, x + (w - tw) / 2.0, y + (h - 8.0) / 2.0, color, true);
    } else {
        let (lx, ly) = (x + (w - tw * fit) / 2.0, y + (h - 8.0 * fit) / 2.0);
        let start = batch.vertices.len();
        batch.text(atlas, label, 0.0, 0.0, color, true);
        for v in &mut batch.vertices[start..] {
            v.pos = [lx + v.pos[0] * fit, ly + v.pos[1] * fit];
        }
    }
}

/// A filled rounded rectangle (triangular corners approximate the radius).
fn ed_rrect(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    color: u32,
) {
    let r = r.clamp(0.0, w.min(h) / 2.0);
    if r <= 0.25 {
        batch.fill(atlas, x, y, w, h, color);
        return;
    }
    batch.fill(atlas, x + r, y, w - 2.0 * r, h, color);
    batch.fill(atlas, x, y + r, r, h - 2.0 * r, color);
    batch.fill(atlas, x + w - r, y + r, r, h - 2.0 * r, color);
    batch.fill_quad(
        atlas,
        [
            [x, y + r],
            [x + r, y],
            [x + r, y + r],
            [x + r, y + r],
        ],
        color,
    );
    batch.fill_quad(
        atlas,
        [
            [x + w - r, y],
            [x + w, y + r],
            [x + w - r, y + r],
            [x + w - r, y + r],
        ],
        color,
    );
    batch.fill_quad(
        atlas,
        [
            [x, y + h - r],
            [x + r, y + h],
            [x + r, y + h - r],
            [x + r, y + h - r],
        ],
        color,
    );
    batch.fill_quad(
        atlas,
        [
            [x + w - r, y + h],
            [x + w, y + h - r],
            [x + w - r, y + h - r],
            [x + w - r, y + h - r],
        ],
        color,
    );
}

fn tr4(en: &str, zh: &str, ru: &str, ja: &str) -> String {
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

/// The colour with its alpha scaled by `factor` (a button's own opacity).
fn with_alpha(color: u32, factor: f32) -> u32 {
    let a = ((color >> 24) & 0xff) as f32;
    let na = (a * factor).round().clamp(0.0, 255.0) as u32;
    (color & 0x00ff_ffff) | (na << 24)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [2556.0, 1179.0];

    fn layout() -> Layout {
        Layout::new(SIZE, 4.0)
    }
    fn centre(l: &Layout, label: &str) -> [f64; 2] {
        let k = l.keys.iter().find(|k| k.label == label).unwrap();
        [
            f64::from(k.rect[0] + k.rect[2] / 2.0),
            f64::from(k.rect[1] + k.rect[3] / 2.0),
        ]
    }

    #[test]
    fn the_buttons_fit_the_screen_and_do_not_overlap() {
        for size in [SIZE, [1334.0, 750.0], [2796.0, 1290.0], [2048.0, 1536.0]] {
            let l = Layout::new(size, 3.0);
            for (i, a) in l.keys.iter().enumerate() {
                let [x, y, w, h] = a.rect;
                assert!(x >= 0.0 && y >= 0.0 && x + w <= size[0] && y + h <= size[1], "{a:?}");
                for b in &l.keys[i + 1..] {
                    let [bx, by, bw, bh] = b.rect;
                    let apart = x + w <= bx || bx + bw <= x || y + h <= by || by + bh <= y;
                    assert!(apart, "{a:?} overlaps {b:?} at {size:?}");
                }
                let [ex, ey, ew, eh] = l.escape;
                let clear = x + w <= ex || ex + ew <= x || y + h <= ey || ey + eh <= y;
                assert!(clear, "{a:?} overlaps Esc at {size:?}");
                // The stick's area holds no button but the hotbar's, which a finger meets first.
                assert!(!inside(l.stick_zone, [x + w / 2.0, y + h / 2.0]) || a.label == "<");
            }
        }
    }

    #[test]
    fn the_default_buttons_keep_clear_of_the_safe_area() {
        // An iPhone held sideways: the Dynamic Island's side, the other side and the home
        // indicator (59, 59 and 21 points at 3x).
        let insets = [177.0, 0.0, 177.0, 63.0];
        let l = Layout::new_in(SIZE, 4.0, insets);
        let inside_safe = |[x, y, w, h]: [f32; 4]| {
            x >= insets[0] && y >= insets[1] && x + w <= SIZE[0] - insets[2] && y + h <= SIZE[1] - insets[3]
        };
        for k in &l.keys {
            assert!(inside_safe(k.rect), "{k:?}");
        }
        assert!(inside_safe(l.escape));
        for (_, _, r) in &l.chat_keys {
            assert!(inside_safe(*r), "{r:?}");
        }
        assert!(l.stick_zone[0] >= insets[0]);
    }

    #[test]
    fn esc_works_in_the_world_and_in_screens_and_does_nothing_else() {
        let (l, t0) = (layout(), Instant::now());
        let [x, y, w, h] = l.escape;
        let esc = [f64::from(x + w / 2.0), f64::from(y + h / 2.0)];
        for world in [true, false] {
            let mut c = Controls::default();
            assert_eq!(c.touch(1, TouchPhase::Started, esc, t0, world, &l), [Out::Escape]);
            assert!(c.escape_held());
            let away = [esc[0] + 200.0, esc[1] + 200.0];
            assert!(c.touch(1, TouchPhase::Moved, away, t0, world, &l).is_empty());
            assert!(c.touch(1, TouchPhase::Ended, away, t0, world, &l).is_empty());
            assert_eq!(c.poll(), PadState::default());
        }
    }

    #[test]
    fn a_tap_in_a_screen_is_a_click_where_it_lands() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        assert_eq!(
            c.touch(1, TouchPhase::Started, [300.0, 200.0], t0, false, &l),
            [Out::Cursor([300.0, 200.0])]
        );
        assert_eq!(
            c.touch(1, TouchPhase::Ended, [302.0, 201.0], t0, false, &l),
            [
                Out::Cursor([302.0, 201.0]),
                Out::Mouse(MouseButton::Left, true),
                Out::Mouse(MouseButton::Left, false)
            ]
        );
    }

    #[test]
    fn a_quick_vertical_swipe_scrolls_and_never_clicks() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        let moved = c.touch(1, TouchPhase::Moved, [305.0, 600.0 + f64::from(l.line) * 2.0], t0, false, &l);
        assert_eq!(moved, [Out::Wheel(2.0)]);
        assert!(c.touch(1, TouchPhase::Ended, [305.0, 900.0], t0, false, &l).is_empty());
    }

    #[test]
    fn a_sideways_or_held_drag_is_a_button_drag() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        assert_eq!(
            c.touch(1, TouchPhase::Moved, [500.0, 610.0], t0, false, &l),
            [
                Out::Cursor([300.0, 600.0]),
                Out::Mouse(MouseButton::Left, true),
                Out::Cursor([500.0, 610.0])
            ]
        );
        assert_eq!(
            c.touch(1, TouchPhase::Ended, [520.0, 610.0], t0, false, &l),
            [Out::Cursor([520.0, 610.0]), Out::Mouse(MouseButton::Left, false)]
        );
        // Held still first, then moved down: a drag too.
        c.touch(2, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        let later = t0 + HOLD;
        let moved = c.touch(2, TouchPhase::Moved, [300.0, 800.0], later, false, &l);
        assert_eq!(moved[1], Out::Mouse(MouseButton::Left, true));
    }

    #[test]
    fn a_second_finger_right_clicks_at_the_first() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        assert!(c.touch(2, TouchPhase::Started, [900.0, 600.0], t0, false, &l).is_empty());
        assert_eq!(
            c.touch(2, TouchPhase::Ended, [900.0, 600.0], t0, false, &l),
            [
                Out::Cursor([300.0, 600.0]),
                Out::Mouse(MouseButton::Right, true),
                Out::Mouse(MouseButton::Right, false)
            ]
        );
        // The first finger lifting afterwards does not left click.
        assert!(c.touch(1, TouchPhase::Ended, [300.0, 600.0], t0, false, &l).is_empty());
    }

    #[test]
    fn the_stick_moves_and_sprints_past_its_edge() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        let base = [400.0, 900.0];
        c.touch(1, TouchPhase::Started, base, t0, true, &l);
        let r = f64::from(l.stick_radius);
        c.touch(1, TouchPhase::Moved, [base[0], base[1] - r / 2.0], t0, true, &l);
        let pad = c.poll();
        assert!((pad.left[1] - 0.5).abs() < 1e-4 && pad.left[0] == 0.0, "{pad:?}");
        assert!(!pad.held(Button::LeftStick));
        c.touch(1, TouchPhase::Moved, [base[0], base[1] - r * 2.0], t0, true, &l);
        let pad = c.poll();
        assert!((pad.left[1] - 1.0).abs() < 1e-4);
        assert!(pad.held(Button::LeftStick));
        c.touch(1, TouchPhase::Ended, base, t0, true, &l);
        assert_eq!(c.poll(), PadState::default());
    }

    #[test]
    fn a_button_tapped_between_two_polls_still_counts_once() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        let jump = centre(&l, "Jump");
        c.touch(1, TouchPhase::Started, jump, t0, true, &l);
        c.touch(1, TouchPhase::Ended, jump, t0, true, &l);
        assert!(c.poll().held(Button::South));
        assert!(!c.poll().held(Button::South));
        // The triggers too.
        let hit = centre(&l, "Hit");
        c.touch(1, TouchPhase::Started, hit, t0, true, &l);
        assert_eq!(c.poll().triggers, [0.0, 1.0]);
        assert_eq!(c.poll().triggers, [0.0, 1.0]);
        c.touch(1, TouchPhase::Ended, hit, t0, true, &l);
        assert_eq!(c.poll().triggers, [0.0, 0.0]);
    }

    #[test]
    fn fingers_off_the_stick_and_on_buttons_turn_the_view() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [1500.0, 500.0], t0, true, &l);
        assert_eq!(
            c.touch(1, TouchPhase::Moved, [1510.0, 480.0], t0, true, &l),
            [Out::Look(10.0 * LOOK_SCALE, -20.0 * LOOK_SCALE)]
        );
        let hit = centre(&l, "Hit");
        c.touch(2, TouchPhase::Started, hit, t0, true, &l);
        let moved = c.touch(2, TouchPhase::Moved, [hit[0] + 4.0, hit[1]], t0, true, &l);
        assert_eq!(moved, [Out::Look(4.0 * LOOK_SCALE, 0.0)]);
        // Still held after sliding off the button.
        assert_eq!(c.poll().triggers[1], 1.0);
    }

    #[test]
    fn a_screen_opening_lets_go_of_everything() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [400.0, 900.0], t0, true, &l);
        c.touch(1, TouchPhase::Moved, [400.0, 700.0], t0, true, &l);
        c.poll();
        // The inventory opened: the next touch is a screen's.
        let out = c.touch(2, TouchPhase::Started, [800.0, 400.0], t0, false, &l);
        assert_eq!(out, [Out::Cursor([800.0, 400.0])]);
        assert_eq!(c.poll(), PadState::default());
        // The old stick finger lifting does nothing.
        assert!(c.touch(1, TouchPhase::Ended, [400.0, 700.0], t0, false, &l).is_empty());
    }
}
