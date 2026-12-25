//! Host for injected Horizon plugin dylibs (Jade and later mods).
//!
//! The app loads `HorizonPlugin-*.dylib` from the app bundle's `Frameworks`
//! directory (the signing tool's injection directory) and calls each plugin's
//! `horizon_plugin_draw` once per frame while the crosshair HUD layer draws.
#![allow(unsafe_code)]

use crate::game::Game;
use horizon_client::hud::HudBatch;
use horizon_plugin_api::{
    HorizonApi, HorizonEffect, HorizonPluginDraw, HorizonPluginInit, HorizonTargetInfo,
    HORIZON_PLUGIN_API_VERSION, HORIZON_PLUGIN_PREFIX,
};
use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};

thread_local! {
    static HOST: RefCell<Option<Host>> = RefCell::new(None);
}

struct Host {
    _libs: Vec<*mut c_void>,
    draws: Vec<HorizonPluginDraw>,
    /// The rows Options > Mods shows for these plugins.
    mods: Vec<horizon_client::mod_api::NativeMod>,
}

struct FrameCtx {
    game: *const c_void,
    batch: *mut c_void,
}

fn put_str(dst: &mut [u8], s: &str) {
    if dst.is_empty() {
        return;
    }
    let bytes = s.as_bytes();
    let n = bytes.len().min(dst.len() - 1);
    dst[..n].copy_from_slice(&bytes[..n]);
    dst[n] = 0;
}

fn is_equine(id: &str) -> bool {
    matches!(
        id.strip_prefix("minecraft:").unwrap_or(id),
        "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse"
    )
}

fn is_chicken(id: &str) -> bool {
    id.strip_prefix("minecraft:").unwrap_or(id) == "chicken"
}

fn mob_name(m: &horizon_client::mobs::Mob) -> String {
    if let Some(name) = &m.custom_name
        && !name.trim().is_empty()
    {
        return name.clone();
    }
    let path = m.kind.id.strip_prefix("minecraft:").unwrap_or(&m.kind.id);
    horizon_client::lang::get_or(&format!("entity.minecraft.{path}"), path)
}

fn effect_name(id: &str) -> String {
    let path = id.strip_prefix("minecraft:").unwrap_or(id);
    horizon_client::lang::get_or(&format!("effect.minecraft.{path}"), path)
}

fn target_mob<'a>(game: &'a Game<'static>) -> Option<&'a horizon_client::mobs::Mob> {
    if game.player.is_none() {
        return None;
    }
    let (eye, _dir) = game.aim()?;
    let (index, distance) = game.mob_hit()?;
    if let Some(hit) = game.pick() {
        let mut d = [0.0f64; 3];
        for i in 0..3 {
            d[i] = hit.point[i] - eye[i];
        }
        let block_distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if block_distance <= distance {
            return None;
        }
    }
    game.mobs.get(index)
}

fn fill_target(game: &Game<'static>, out: &mut HorizonTargetInfo) -> bool {
    let Some(mob) = target_mob(game) else {
        return false;
    };
    if mob.removed || mob.death_time > 0 {
        return false;
    }
    out.present = 1;
    out.is_equine = u8::from(is_equine(&mob.kind.id));
    out.is_chicken = u8::from(is_chicken(&mob.kind.id));
    put_str(&mut out.kind, &mob.kind.id);
    put_str(&mut out.name, &mob_name(mob));
    out.health = mob.health.max(0.0);
    out.max_health = mob.attrs.max_health.max(1.0);
    out.armor = mob.worn_armor().0;
    out.absorption = mob.absorption.max(0.0);
    out.movement_speed = mob.movement_speed();
    out.jump_strength = mob.attrs.jump_strength;
    out.egg_time = mob.extra.egg_time;
    out.breed_cooldown = mob.extra.age.max(0);
    let mut count = 0usize;
    for (id, ticks, amplifier) in &mob.extra.effects {
        if count >= out.effects.len() {
            break;
        }
        let mut effect = HorizonEffect {
            name: [0; 48],
            ticks: *ticks,
            amplifier: *amplifier,
        };
        put_str(&mut effect.name, &effect_name(id));
        out.effects[count] = effect;
        count += 1;
    }
    out.effect_count = count as u32;
    true
}

fn frame_parts<'a>(frame: *const c_void) -> Option<(&'a Game<'static>, &'a mut HudBatch)> {
    if frame.is_null() {
        return None;
    }
    let ctx = unsafe { &*(frame as *const FrameCtx) };
    if ctx.game.is_null() || ctx.batch.is_null() {
        return None;
    }
    let game = unsafe { &*(ctx.game as *const Game<'static>) };
    let batch = unsafe { &mut *(ctx.batch as *mut HudBatch) };
    Some((game, batch))
}

unsafe extern "C" fn api_target_info(
    frame: *const c_void,
    out: *mut HorizonTargetInfo,
) -> i32 {
    if out.is_null() {
        return 0;
    }
    let Some((game, _batch)) = frame_parts(frame) else {
        return 0;
    };
    let out = unsafe { &mut *out };
    unsafe { std::ptr::write_bytes(out, 0, 1) };
    if fill_target(game, out) { 1 } else { 0 }
}

unsafe extern "C" fn api_screen_size(
    frame: *const c_void,
    width: *mut f32,
    height: *mut f32,
) {
    let Some((_game, batch)) = frame_parts(frame) else {
        return;
    };
    if !width.is_null() {
        unsafe { *width = batch.width };
    }
    if !height.is_null() {
        unsafe { *height = batch.height };
    }
}

unsafe extern "C" fn api_text_width(frame: *const c_void, text: *const c_char) -> f32 {
    let Some((game, _batch)) = frame_parts(frame) else {
        return 0.0;
    };
    if text.is_null() {
        return 0.0;
    }
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    game.native_text_width(&text)
}

unsafe extern "C" fn api_fill(
    frame: *mut c_void,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    argb: u32,
) {
    let Some((game, batch)) = frame_parts(frame as *const c_void) else {
        return;
    };
    game.native_fill(batch, [x, y, w, h], argb);
}

unsafe extern "C" fn api_text(
    frame: *mut c_void,
    text: *const c_char,
    x: f32,
    y: f32,
    rgb: u32,
    shadow: bool,
) {
    let Some((game, batch)) = frame_parts(frame as *const c_void) else {
        return;
    };
    if text.is_null() {
        return;
    }
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    game.native_text(batch, &text, [x, y], rgb, shadow);
}

static API: HorizonApi = HorizonApi {
    size: std::mem::size_of::<HorizonApi>() as u32,
    version: HORIZON_PLUGIN_API_VERSION,
    target_info: api_target_info,
    screen_size: api_screen_size,
    text_width: api_text_width,
    fill: api_fill,
    text: api_text,
};

fn plugin_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("Frameworks"));
            dirs.push(parent.to_path_buf());
        }
    }
    dirs
}

fn c_path(path: &Path) -> Option<CString> {
    use std::os::unix::ffi::OsStrExt;
    CString::new(path.as_os_str().as_bytes()).ok()
}

fn load_host() -> Host {
    let mut host = Host {
        _libs: Vec::new(),
        draws: Vec::new(),
        mods: Vec::new(),
    };
    let mut paths = Vec::new();
    for dir in plugin_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with(HORIZON_PLUGIN_PREFIX) && name.ends_with(".dylib") {
                paths.push(path);
            }
        }
    }
    paths.sort();
    for path in paths {
        let Some(cpath) = c_path(&path) else {
            continue;
        };
        let handle = unsafe {
            libc::dlopen(
                cpath.as_ptr() as *const c_char,
                libc::RTLD_NOW | libc::RTLD_LOCAL,
            )
        };
        if handle.is_null() {
            continue;
        }
        let init_sym = unsafe {
            libc::dlsym(handle, b"horizon_plugin_init\0".as_ptr() as *const c_char)
        };
        let draw_sym = unsafe {
            libc::dlsym(handle, b"horizon_plugin_draw\0".as_ptr() as *const c_char)
        };
        if init_sym.is_null() || draw_sym.is_null() {
            unsafe { libc::dlclose(handle) };
            continue;
        }
        let init: HorizonPluginInit = unsafe { std::mem::transmute(init_sym) };
        let draw: HorizonPluginDraw = unsafe { std::mem::transmute(draw_sym) };
        if unsafe { init(&API) } != 0 {
            unsafe { libc::dlclose(handle) };
            continue;
        }
        host._libs.push(handle);
        host.draws.push(draw);
        // The plugin's name, version and description are optional exports; without them the
        // row still shows, named after its file.
        let file_id = path
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .trim_start_matches(HORIZON_PLUGIN_PREFIX)
            .to_ascii_lowercase();
        let name = plugin_text(handle, b"horizon_plugin_name\0").unwrap_or_else(|| file_id.clone());
        let version = plugin_text(handle, b"horizon_plugin_version\0").unwrap_or_default();
        let description = plugin_text(handle, b"horizon_plugin_description\0").unwrap_or_default();
        let title = if version.is_empty() {
            name
        } else {
            format!("{name} {version}")
        };
        host.mods.push(horizon_client::mod_api::NativeMod {
            id: file_id,
            title,
            description,
            keys: Vec::new(),
        });
    }
    host
}

/// A plugin's optional text export (`horizon_plugin_name` and the like): `None` when the
/// plugin does not export it or exports an empty string.
fn plugin_text(handle: *mut c_void, name: &[u8]) -> Option<String> {
    let sym = unsafe { libc::dlsym(handle, name.as_ptr() as *const c_char) };
    if sym.is_null() {
        return None;
    }
    let fun: unsafe extern "C" fn() -> *const c_char = unsafe { std::mem::transmute(sym) };
    let text = unsafe { fun() };
    if text.is_null() {
        return None;
    }
    let value = unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .trim()
        .to_owned();
    (!value.is_empty()).then_some(value)
}

fn ensure_host() {
    HOST.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(load_host());
        }
    });
}

/// The Options > Mods rows of the injected plugin dylibs (Jade and later plugins): the file
/// name's id, then the name, version and description the plugin exports. Loads the plugins
/// if the first frame has not yet, so the list has them on the title screen too.
pub fn native_mods() -> Vec<horizon_client::mod_api::NativeMod> {
    ensure_host();
    HOST.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|host| host.mods.clone())
            .unwrap_or_default()
    })
}

/// Called once per frame while the crosshair HUD layer is drawn.
pub fn draw(game: &Game<'_>, batch: &mut HudBatch) {
    ensure_host();
    HOST.with(|slot| {
        let slot = slot.borrow();
        let Some(host) = slot.as_ref() else {
            return;
        };
        if host.draws.is_empty() {
            return;
        }
        let mut ctx = FrameCtx {
            game: game as *const Game<'_> as *const c_void,
            batch: batch as *mut HudBatch as *mut c_void,
        };
        for draw in &host.draws {
            unsafe { draw(&mut ctx as *mut FrameCtx as *mut c_void) };
        }
    });
}
