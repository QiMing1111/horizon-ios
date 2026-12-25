//! Jade-style entity panel, loaded as a Horizon plugin dylib.
#![allow(unsafe_code)]

use core::ffi::{c_char, c_void};
use horizon_plugin_api::*;
use std::ffi::CString;
use std::sync::atomic::{AtomicPtr, Ordering};

static API: AtomicPtr<HorizonApi> = AtomicPtr::new(std::ptr::null_mut());

fn cstr(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

fn jump_height(x: f64) -> f64 {
    -0.1817584952 * x * x * x + 3.689713992 * x * x + 2.128599134 * x - 0.343930367
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn horizon_plugin_init(api: *const HorizonApi) -> i32 {
    if api.is_null() {
        return 1;
    }
    if (*api).version != HORIZON_PLUGIN_API_VERSION || (*api).size as usize != std::mem::size_of::<HorizonApi>() {
        return 1;
    }
    API.store(api as *mut HorizonApi, Ordering::Relaxed);
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn horizon_plugin_draw(frame: *mut c_void) {
    let api = API.load(Ordering::Relaxed);
    if api.is_null() || frame.is_null() {
        return;
    }
    let api = &*api;
    let mut info: HorizonTargetInfo = std::mem::zeroed();
    if (api.target_info)(frame as *const c_void, &mut info) == 0 || info.present == 0 {
        return;
    }

    let mut rows: Vec<(String, u32)> = Vec::new();
    rows.push((cstr(&info.name), 0xFFFF_FFFF));
    rows.push((
        format!("生命: {:.0}/{:.0}", info.health.max(0.0), info.max_health.max(1.0)),
        0xFFFF_6060,
    ));
    if info.armor > 0.0 {
        rows.push((format!("护甲: {:.0}", info.armor), 0xFFB0_B0B0));
    }
    if info.absorption > 0.0 {
        rows.push((format!("吸收: {:.0}", info.absorption), 0xFFFF_D080));
    }
    if info.is_equine != 0 {
        rows.push((format!("速度: {:.2}", info.movement_speed * 43.17), 0xFFFF_D080));
        rows.push((format!("跳跃高度: {:.2}", jump_height(info.jump_strength).max(0.0)), 0xFFFF_D080));
    }
    if info.is_chicken != 0 {
        rows.push((format!("产蛋冷却: {:.0}秒", info.egg_time.max(0) as f32 / 20.0), 0xFFFF_D080));
    }
    if info.breed_cooldown > 0 {
        rows.push((
            format!("交配冷却: {:.0}秒", info.breed_cooldown as f32 / 20.0),
            0xFFFF_D080,
        ));
    }
    for effect in &info.effects[..info.effect_count.min(8) as usize] {
        let seconds = effect.ticks.max(0) / 20;
        let level = if effect.amplifier > 0 {
            format!(" {}", effect.amplifier + 1)
        } else {
            String::new()
        };
        rows.push((
            format!("{}{} ({:02}:{:02})", cstr(&effect.name), level, seconds / 60, seconds % 60),
            0xFF80_FF80,
        ));
    }

    let (mut width, mut height) = (0.0f32, 0.0f32);
    (api.screen_size)(frame as *const c_void, &mut width, &mut height);
    let cstrings: Vec<CString> = rows
        .iter()
        .map(|(line, _)| CString::new(line.as_str()).unwrap_or_else(|_| CString::new("").unwrap()))
        .collect();
    let mut text_width = 0.0f32;
    for c in &cstrings {
        text_width = text_width.max((api.text_width)(frame as *const c_void, c.as_ptr() as *const c_char));
    }
    let pad = 4.0f32;
    let line_height = 9.0f32;
    let panel_width = text_width + pad * 2.0;
    let panel_height = rows.len() as f32 * line_height + pad * 2.0;
    let x = ((width - panel_width) * 0.5).max(2.0);
    let y = 6.0f32;

    (api.fill)(frame, x, y, panel_width, panel_height, 0x9000_0000);
    let border = 0xFF3A3A50u32;
    (api.fill)(frame, x, y, panel_width, 1.0, border);
    (api.fill)(frame, x, y + panel_height - 1.0, panel_width, 1.0, border);
    (api.fill)(frame, x, y, 1.0, panel_height, border);
    (api.fill)(frame, x + panel_width - 1.0, y, 1.0, panel_height, border);

    for (i, ((_, colour), c)) in rows.iter().zip(cstrings.iter()).enumerate() {
        (api.text)(
            frame,
            c.as_ptr() as *const c_char,
            x + pad,
            y + pad + i as f32 * line_height,
            *colour,
            true,
        );
    }
}

// Options > Mods reads these when the dylib is loaded (optional).
#[unsafe(no_mangle)]
pub extern "C" fn horizon_plugin_name() -> *const c_char {
    c"Jade".as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_plugin_version() -> *const c_char {
    c"0.1.0".as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_plugin_description() -> *const c_char {
    c"目标实体面板：名字、血量、护甲、效果、坐骑速度与跳跃、产蛋冷却".as_ptr()
}
