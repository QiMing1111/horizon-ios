//! C ABI shared by Horizon and its injected plugin dylibs.
#![allow(non_camel_case_types)]
use core::ffi::{c_char, c_void};

pub const HORIZON_PLUGIN_API_VERSION: u32 = 2;
pub const HORIZON_PLUGIN_PREFIX: &str = "HorizonPlugin-";

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HorizonEffect {
    pub name: [u8; 48],
    pub ticks: i32,
    pub amplifier: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HorizonTargetInfo {
    /// 1 when the crosshair hits an entity, 0 otherwise.
    pub present: u8,
    /// 1 for horse, donkey, mule, skeleton horse and zombie horse.
    pub is_equine: u8,
    /// 1 for a chicken.
    pub is_chicken: u8,
    pub _pad: [u8; 5],
    pub kind: [u8; 64],
    pub name: [u8; 128],
    pub health: f32,
    pub max_health: f32,
    pub armor: f32,
    pub absorption: f32,
    pub movement_speed: f64,
    pub jump_strength: f64,
    pub egg_time: i32,
    /// Breeding cooldown in ticks (`AgeableMob`'s positive age); 0 when ready.
    pub breed_cooldown: i32,
    pub effect_count: u32,
    pub effects: [HorizonEffect; 8],
}

pub type HorizonPluginInit = unsafe extern "C" fn(api: *const HorizonApi) -> i32;
pub type HorizonPluginDraw = unsafe extern "C" fn(frame: *mut c_void);

#[repr(C)]
pub struct HorizonApi {
    pub size: u32,
    pub version: u32,
    pub target_info: unsafe extern "C" fn(frame: *const c_void, out: *mut HorizonTargetInfo) -> i32,
    pub screen_size: unsafe extern "C" fn(frame: *const c_void, width: *mut f32, height: *mut f32),
    pub text_width: unsafe extern "C" fn(frame: *const c_void, text: *const c_char) -> f32,
    pub fill: unsafe extern "C" fn(frame: *mut c_void, x: f32, y: f32, w: f32, h: f32, argb: u32),
    pub text: unsafe extern "C" fn(
        frame: *mut c_void,
        text: *const c_char,
        x: f32,
        y: f32,
        rgb: u32,
        shadow: bool,
    ),
}

/// Optional text exports of a plugin dylib, read when it is loaded for its row in
/// Options > Mods: `extern "C" fn() -> *const c_char` (UTF-8, or null/empty for none).
/// `horizon_plugin_name`, `horizon_plugin_version` and `horizon_plugin_description`.
pub const HORIZON_PLUGIN_NAME: &str = "horizon_plugin_name";
pub const HORIZON_PLUGIN_VERSION: &str = "horizon_plugin_version";
pub const HORIZON_PLUGIN_DESCRIPTION: &str = "horizon_plugin_description";
