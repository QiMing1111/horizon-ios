// 鹰眼 (hawkeye): entity ESP and block ESP — 2D outlines in screen space.
//
// Both ESPs project the target's bounding box (an entity's AABB, a block's
// 1x1x1 cube) through the camera's view and projection matrices and draw the
// bounding rectangle's outline over the HUD layer, through walls.
//
// Settings live in Options -> Mods (hawkeye): a master switch for each ESP, a
// render distance of 4 to 64 chunks, category switches and per-type lists for
// mobs, other entities and blocks.

use crate::game::Game;
use horizon_client::mobs::Mob;
use horizon_client::hud::HudBatch;
use horizon_client::mod_api::NativeCamera;
use horizon_world::registry::BlockStateId;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub const ID: &str = "hawkeye";
pub const NAME: &str = "鹰眼";
pub const VERSION: &str = "0.1.0";
pub const DESCRIPTION: &str = "实体透视与方块透视：屏幕空间 2D 描边（Options → Mods 里设置）。";

const PAGE_SIZE: usize = 8;
const MAX_BLOCKS: usize = 40000;
const MAX_DRAWN: usize = 800;

/// (setting key, label, default on)
const LIVING_CATS: [(&str, &str, bool); 4] = [
    ("player", "玩家", true),
    ("friendly", "友好生物", true),
    ("neutral", "中立生物", true),
    ("hostile", "敌对生物", true),
];

/// (setting key, label, default on)
const NONLIVING_CATS: [(&str, &str, bool); 6] = [
    ("item", "掉落物", false),
    ("projectile", "弹射物", false),
    ("vehicle", "载具", false),
    ("explosive", "爆炸物", false),
    ("orb", "经验球", false),
    ("other", "其他", false),
];

/// (setting key, label, default on, outline colour)
const BLOCK_CATS: [(&str, &str, bool, u32); 5] = [
    ("building", "建筑方块", false, 0xFFC0_C0FF),
    ("ore", "矿物", true, 0xFF00_FFFF),
    ("plant", "植物", false, 0xFF80_FF80),
    ("rock", "岩石", false, 0xFFC0_C0C0),
    ("other", "其他", false, 0xFFFF_D080),
];

/// The colours a category's outline may be set to (name, RGB).
const PALETTE: [(&str, u32); 15] = [
    ("白", 0xFF_FFFF),
    ("红", 0xFF_5555),
    ("橙", 0xFF_AA00),
    ("黄", 0xFF_FF55),
    ("绿", 0x55_FF55),
    ("青", 0x00_FFFF),
    ("天蓝", 0x55_CCFF),
    ("蓝", 0x55_A0FF),
    ("紫", 0xC0_60FF),
    ("粉", 0xFF_88CC),
    ("灰", 0xC8_C8C8),
    ("亮绿", 0x80_FF20),
    ("金", 0xFF_C040),
    ("淡紫", 0xC0_C0FF),
    ("淡橙", 0xFF_D080),
];
/// Palette indexes a category starts with.
const LIVING_DEFAULT_COLOR: [usize; 4] = [0, 4, 3, 1];
const NONLIVING_DEFAULT_COLOR: [usize; 6] = [12, 0, 7, 1, 11, 13];
const BLOCK_DEFAULT_COLOR: [usize; 5] = [13, 5, 4, 10, 14];

/// (setting key, row label, default palette index)
const COLOUR_ROWS: [(&str, &str, usize); 15] = [
    ("color.living.player", "玩家", 0),
    ("color.living.friendly", "友好生物", 4),
    ("color.living.neutral", "中立生物", 3),
    ("color.living.hostile", "敌对生物", 1),
    ("color.nonliving.item", "掉落物", 12),
    ("color.nonliving.projectile", "弹射物", 0),
    ("color.nonliving.vehicle", "载具", 7),
    ("color.nonliving.explosive", "爆炸物", 1),
    ("color.nonliving.orb", "经验球", 11),
    ("color.nonliving.other", "其他实体", 13),
    ("color.block.building", "建筑方块", 13),
    ("color.block.ore", "矿物", 5),
    ("color.block.plant", "植物", 4),
    ("color.block.rock", "岩石", 10),
    ("color.block.other", "其他方块", 14),
];

fn palette_colour(index: usize) -> u32 {
    let (_, rgb) = PALETTE[index % PALETTE.len()];
    0xFF00_0000 | rgb
}

fn colour_index(game: &Game<'_>, key: &str, default: usize) -> usize {
    game.native_setting(ID, key)
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map(|v| v % PALETTE.len())
        .unwrap_or(default)
}

fn line_width(game: &Game<'_>) -> f32 {
    game.native_setting(ID, "width")
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(1.0)
        .clamp(1.0, 4.0)
}

fn next_width(w: f32) -> f32 {
    let n = w.round() as i32;
    match n {
        1 => 2.0,
        2 => 3.0,
        3 => 4.0,
        _ => 1.0,
    }
}

/// Mob ids (without `minecraft:`) that are neutral, not hostile.
const NEUTRAL: &[&str] = &[
    "iron_golem",
    "snow_golem",
    "bee",
    "zombie_piglin",
    "zombified_piglin",
    "piglin",
    "enderman",
    "wolf",
    "polar_bear",
    "panda",
    "dolphin",
    "llama",
    "trader_llama",
    "wandering_trader",
    "goat",
    "spider",
    "cave_spider",
    "pufferfish",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Main,
    Living,
    NonLiving,
    BlockCat,
    MobList,
    BlockList,
    Colours,
}

struct Ui {
    page: Page,
    list: usize,
}

static UI: Mutex<Ui> = Mutex::new(Ui {
    page: Page::Main,
    list: 0,
});
/// Bumped whenever a setting that changes what is scanned (or its colours) is changed.
static GEN: AtomicU64 = AtomicU64::new(1);
/// Every block state name, once (the registry never changes while the game runs).
static BLOCK_NAMES: Mutex<Option<Vec<String>>> = Mutex::new(None);

struct Cache {
    generation: u64,
    wanted: HashMap<u32, u8>,
    blocks: Vec<([i32; 3], u8)>,
    when: Instant,
    dist: i32,
    dimension: String,
    cx: i32,
    cz: i32,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn setting(game: &Game<'_>, key: &str) -> Option<String> {
    game.native_setting(ID, key)
}

fn flag(game: &Game<'_>, key: &str, default: bool) -> bool {
    match setting(game, key).as_deref() {
        Some("on") => true,
        Some("off") => false,
        _ => default,
    }
}

fn put(game: &Game<'_>, key: &str, on: bool) {
    game.native_set_setting(ID, key, if on { "on" } else { "off" });
    GEN.fetch_add(1, Ordering::Relaxed);
}

fn onoff(on: bool) -> &'static str {
    if on { "开" } else { "关" }
}

fn distance(game: &Game<'_>) -> i32 {
    setting(game, "distance")
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or(12)
        .clamp(4, 64)
}

fn next_distance(d: i32) -> i32 {
    match d {
        4 => 8,
        8 => 12,
        12 => 16,
        16 => 24,
        24 => 32,
        32 => 48,
        48 => 64,
        _ => 4,
    }
}

fn living_class(id: &str, category: &str) -> usize {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    if name == "player" {
        0
    } else if NEUTRAL.contains(&name) {
        2
    } else if category == "monster" {
        3
    } else {
        1
    }
}

/// The settings the draw path reads, kept in memory: `native_setting` reads a
/// file, and a file read per entity and per block per frame costs the frames.
/// Reloaded whenever a setting changes (GEN).
#[derive(Default)]
struct Config {
    entity_on: bool,
    block_on: bool,
    dist: i32,
    living: [bool; 4],
    nonliving: [bool; 6],
    block_cat: [bool; 5],
    width: f32,
    living_colors: [u32; 4],
    nonliving_colors: [u32; 6],
    block_colors: [u32; 5],
    mob_off: std::collections::HashSet<String>,
    block_off: std::collections::HashSet<String>,
}

static CONFIG: Mutex<Option<(u64, std::sync::Arc<Config>)>> = Mutex::new(None);

fn config(game: &Game<'_>) -> std::sync::Arc<Config> {
    let generation = GEN.load(Ordering::Relaxed);
    {
        let cached = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((g, cfg)) = cached.as_ref() {
            if *g == generation {
                return cfg.clone();
            }
        }
    }
    let cfg = std::sync::Arc::new(load_config(game));
    *CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, cfg.clone()));
    cfg
}

fn load_config(game: &Game<'_>) -> Config {
    let mut cfg = Config {
        entity_on: flag(game, "esp.entity", true),
        block_on: flag(game, "esp.block", false),
        dist: distance(game),
        width: line_width(game),
        ..Config::default()
    };
    for i in 0..4 {
        let (key, _, default) = COLOUR_ROWS[i];
        cfg.living_colors[i] = palette_colour(colour_index(game, key, default));
    }
    for i in 0..6 {
        let (key, _, default) = COLOUR_ROWS[4 + i];
        cfg.nonliving_colors[i] = palette_colour(colour_index(game, key, default));
    }
    for i in 0..5 {
        let (key, _, default) = COLOUR_ROWS[10 + i];
        cfg.block_colors[i] = palette_colour(colour_index(game, key, default));
    }
    for (i, (key, _, default)) in LIVING_CATS.iter().enumerate() {
        cfg.living[i] = flag(game, &format!("cat.{key}"), *default);
    }
    for (i, (key, _, default)) in NONLIVING_CATS.iter().enumerate() {
        cfg.nonliving[i] = flag(game, &format!("cat.{key}"), *default);
    }
    for (i, (key, _, default, _)) in BLOCK_CATS.iter().enumerate() {
        cfg.block_cat[i] = flag(game, &format!("bcat.{key}"), *default);
    }
    // The per-type switches are files in the mod's data folder: read them all at once.
    if let Ok(entries) = std::fs::read_dir(game.native_data_dir(ID)) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let on = std::fs::read_to_string(entry.path())
                .is_ok_and(|v| v.trim() != "off");
            if let Some(id) = name.strip_prefix("mob.") {
                if !on {
                    cfg.mob_off.insert(id.to_owned());
                }
            } else if let Some(block) = name.strip_prefix("blk.") {
                if !on {
                    cfg.block_off.insert(block.to_owned());
                }
            }
        }
    }
    cfg
}

// ---------------------------------------------------------------------------
// Block classification (by block id, without the `minecraft:` namespace)

const PLANT_WORDS: &[&str] = &[
    "sapling", "leaves", "log", "wood", "flower", "tulip", "poppy", "dandelion", "daisy",
    "cornflower", "lily", "orchid", "allium", "bluet", "oxeye", "sunflower", "lilac", "peony",
    "rose", "bamboo", "cactus", "sugar_cane", "kelp", "seagrass", "sea_pickle", "vine", "mushroom",
    "moss", "wheat", "carrot", "potato", "beetroot", "melon", "pumpkin", "azalea", "fern", "grass",
    "sprout", "roots", "fungus", "wart", "shoot", "cocoa", "berry", "bush", "stem", "hyphae",
    "coral", "sponge", "leaves", "reed",
];
const ROCK_WORDS: &[&str] = &[
    "stone", "cobble", "deepslate", "granite", "diorite", "andesite", "tuff", "calcite", "basalt",
    "blackstone", "sand", "gravel", "dirt", "mud", "clay", "netherrack", "end_stone", "prismarine",
    "obsidian", "bedrock", "dripstone", "magma", "soul_soil", "soul_sand", "ice", "snow",
];
const BUILDING_WORDS: &[&str] = &[
    "planks", "brick", "concrete", "terracotta", "glass", "wool", "carpet", "stairs", "slab",
    "wall", "fence", "door", "trapdoor", "pane", "gate", "ladder", "scaffolding", "bars", "chain",
    "purpur", "quartz", "copper", "tile", "shingle", "plaster", "steel", "panel", "frame",
];
const ORE_BLOCKS: &[&str] = &[
    "coal_block", "iron_block", "gold_block", "diamond_block", "emerald_block", "lapis_block",
    "redstone_block", "copper_block", "netherite_block", "quartz_block", "amethyst_block",
    "budding_amethyst", "ancient_debris",
];

/// 0 building, 1 ore, 2 plant, 3 rock, 4 other.
fn block_class(name: &str) -> usize {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    if n.ends_with("_ore")
        || n.contains("_ore_")
        || n.starts_with("raw_")
        || ORE_BLOCKS.contains(&n)
    {
        return 1;
    }
    if PLANT_WORDS.iter().any(|w| n.contains(w)) {
        return 2;
    }
    if ROCK_WORDS.iter().any(|w| n.contains(w)) {
        return 3;
    }
    if BUILDING_WORDS.iter().any(|w| n.contains(w)) {
        return 0;
    }
    4
}

fn block_enabled(cfg: &Config, name: &str, class: usize) -> bool {
    cfg.block_cat[class] && !cfg.block_off.contains(name)
}

fn block_names(game: &Game<'_>) -> Vec<String> {
    let mut names = BLOCK_NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if names.is_none() {
        let registry = game.pack.assets.registry;
        let mut list = Vec::new();
        for i in 0..registry.len() {
            if let Some(state) = registry.state(BlockStateId(i as u32)) {
                list.push(state.name.clone());
            }
        }
        list.sort();
        list.dedup();
        *names = Some(list);
    }
    names.clone().unwrap_or_default()
}

fn build_wanted(game: &Game<'_>, cfg: &Config) -> HashMap<u32, u8> {
    let registry = game.pack.assets.registry;
    let mut wanted = HashMap::new();
    for i in 0..registry.len() {
        let Some(state) = registry.state(BlockStateId(i as u32)) else {
            continue;
        };
        let class = block_class(&state.name);
        if block_enabled(cfg, &state.name, class) {
            wanted.insert(i as u32, class as u8);
        }
    }
    wanted
}

fn scan(
    game: &Game<'_>,
    dist: i32,
    wanted: &HashMap<u32, u8>,
    cx0: i32,
    cz0: i32,
    at: [f64; 3],
) -> Vec<([i32; 3], u8)> {
    let mut out: Vec<([i32; 3], u8)> = Vec::new();
    let mut full = false;
    for (&(cx, cz), chunk) in &game.world.chunks {
        if full {
            break;
        }
        if (cx - cx0).abs() > dist || (cz - cz0).abs() > dist {
            continue;
        }
        let mut y = chunk.min_y();
        let top = chunk.max_y();
        while y < top {
            if let Ok(section) = chunk.section_at(y) {
                if section.blocks.maybe_has(|id| wanted.contains_key(&id)) {
                    let mut buf = [0u32; 4096];
                    section.unpack(&mut buf);
                    for (i, &id) in buf.iter().enumerate() {
                        if let Some(&class) = wanted.get(&id) {
                            let lx = (i & 15) as i32;
                            let lz = ((i >> 4) & 15) as i32;
                            let ly = ((i >> 8) & 15) as i32;
                            out.push(([cx * 16 + lx, y + ly, cz * 16 + lz], class));
                            if out.len() >= MAX_BLOCKS {
                                full = true;
                                break;
                            }
                        }
                    }
                }
            }
            if full {
                break;
            }
            y += 16;
        }
    }
    // Nearest first, so the draw limit keeps what is close when there are too many.
    out.sort_by_key(|([x, y, z], _)| {
        let dx = f64::from(*x) + 0.5 - at[0];
        let dy = f64::from(*y) + 0.5 - at[1];
        let dz = f64::from(*z) + 0.5 - at[2];
        (dx * dx + dy * dy + dz * dz) as u64
    });
    out
}

// ---------------------------------------------------------------------------
// Drawing

fn screen_rect(
    cam: &NativeCamera,
    min: [f64; 3],
    max: [f64; 3],
    w: f32,
    h: f32,
) -> Option<[f32; 4]> {
    let view = glam::Mat4::from_cols_array(&cam.view);
    let projection = glam::Mat4::from_cols_array(&cam.projection);
    let m = projection * view;
    let mut x0 = f32::INFINITY;
    let mut y0 = f32::INFINITY;
    let mut x1 = f32::NEG_INFINITY;
    let mut y1 = f32::NEG_INFINITY;
    for i in 0..8u8 {
        let p = [
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ];
        let rel = glam::Vec3::new(
            (p[0] - cam.position[0]) as f32,
            (p[1] - cam.position[1]) as f32,
            (p[2] - cam.position[2]) as f32,
        );
        let clip = m * rel.extend(1.0);
        if clip.w <= cam.near {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        let sx = (ndc.x * 0.5 + 0.5) * w;
        let sy = (0.5 - ndc.y * 0.5) * h;
        x0 = x0.min(sx);
        y0 = y0.min(sy);
        x1 = x1.max(sx);
        y1 = y1.max(sy);
    }
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return None;
    }
    let x0 = x0.max(-4000.0);
    let y0 = y0.max(-4000.0);
    let x1 = x1.min(w + 4000.0);
    let y1 = y1.min(h + 4000.0);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some([x0, y0, x1 - x0, y1 - y0])
}

fn project(cam: &NativeCamera, p: [f64; 3], w: f32, h: f32) -> Option<[f32; 2]> {
    let rel = glam::Vec3::new(
        (p[0] - cam.position[0]) as f32,
        (p[1] - cam.position[1]) as f32,
        (p[2] - cam.position[2]) as f32,
    );
    let view = glam::Mat4::from_cols_array(&cam.view);
    let projection = glam::Mat4::from_cols_array(&cam.projection);
    let clip = (projection * view) * rel.extend(1.0);
    if clip.w <= cam.near {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    Some([(ndc.x * 0.5 + 0.5) * w, (0.5 - ndc.y * 0.5) * h])
}

fn line_quad(a: [f32; 2], b: [f32; 2], t: f32) -> [[f32; 2]; 4] {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let half = t * 0.5;
    let (nx, ny) = match dx * dx + dy * dy {
        d if d > 1e-8 => {
            let len = d.sqrt();
            (-dy / len * half, dx / len * half)
        }
        _ => (half, half),
    };
    [
        [a[0] + nx, a[1] + ny],
        [b[0] + nx, b[1] + ny],
        [b[0] - nx, b[1] - ny],
        [a[0] - nx, a[1] - ny],
    ]
}

/// The twelve edges of a unit cube, by corner: bit 0 x, bit 1 y, bit 2 z.
const CUBE_EDGES: [(u8, u8); 12] = [
    (0, 1), (2, 3), (4, 5), (6, 7),
    (0, 2), (1, 3), (4, 6), (5, 7),
    (0, 4), (1, 5), (2, 6), (3, 7),
];

fn outline(game: &Game<'_>, batch: &mut HudBatch, rect: [f32; 4], color: u32, t: f32) {
    let [x, y, w, h] = rect;
    game.native_fill(batch, [x, y, w.max(t), t], color);
    game.native_fill(batch, [x, y + h - t, w.max(t), t], color);
    game.native_fill(batch, [x, y, t, h.max(t)], color);
    game.native_fill(batch, [x + w - t, y, t, h.max(t)], color);
}

fn lerp3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn too_far(p: [f64; 3], cam: [f64; 3], maxd2: f64) -> bool {
    let dx = p[0] - cam[0];
    let dz = p[2] - cam[2];
    dx * dx + dz * dz > maxd2
}

fn draw_blocks(game: &Game<'_>, batch: &mut HudBatch, cam: &NativeCamera, cfg: &Config) {
    let dist = cfg.dist;
    let (w, h) = (batch.width, batch.height);
    let now = Instant::now();
    let generation = GEN.load(Ordering::Relaxed);
    let px = (cam.position[0] / 16.0).floor() as i32;
    let pz = (cam.position[2] / 16.0).floor() as i32;
    let stale = {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        match cache.as_ref() {
            None => true,
            Some(c) => {
                c.generation != generation
                    || c.dist != dist
                    || c.dimension != cam.dimension
                    || c.cx != px
                    || c.cz != pz
                    || now.duration_since(c.when) > Duration::from_millis(1500)
            }
        }
    };
    if stale {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let need_wanted = cache.as_ref().is_none_or(|c| c.generation != generation);
        if need_wanted {
            let wanted = build_wanted(game, cfg);
            match cache.as_mut() {
                Some(c) => {
                    c.generation = generation;
                    c.wanted = wanted;
                }
                None => {
                    *cache = Some(Cache {
                        generation,
                        wanted,
                        blocks: Vec::new(),
                        when: now,
                        dist,
                        dimension: cam.dimension.clone(),
                        cx: px,
                        cz: pz,
                    });
                }
            }
        }
        if let Some(c) = cache.as_mut() {
            c.blocks = scan(game, dist, &c.wanted, px, pz, cam.position);
            c.when = now;
            c.dist = dist;
            c.dimension = cam.dimension.clone();
            c.cx = px;
            c.cz = pz;
        }
    }
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(c) = cache.as_ref() else {
        return;
    };
    let atlas = &game.gui.atlas;
    let mut drawn = 0usize;
    for &(pos, class) in &c.blocks {
        let colour = cfg.block_colors[usize::from(class).min(4)];
        let [a, r, g, b] = colour.to_be_bytes();
        let color = horizon_client::hud::rgba(r, g, b, a);
        let mut pts = [[0.0f32; 2]; 8];
        let mut ok = true;
        for (i, slot) in pts.iter_mut().enumerate() {
            let p = [
                f64::from(pos[0]) + (i & 1) as f64,
                f64::from(pos[1]) + ((i >> 1) & 1) as f64,
                f64::from(pos[2]) + ((i >> 2) & 1) as f64,
            ];
            match project(cam, p, w, h) {
                Some(q) => *slot = q,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        // Skip cubes too small to read on screen: far blocks would flood the view.
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for q in &pts {
            x0 = x0.min(q[0]);
            y0 = y0.min(q[1]);
            x1 = x1.max(q[0]);
            y1 = y1.max(q[1]);
        }
        if x1 - x0 < 4.0 && y1 - y0 < 4.0 {
            continue;
        }
        for &(i, j) in &CUBE_EDGES {
            let quad = line_quad(pts[usize::from(i)], pts[usize::from(j)], cfg.width.max(1.0));
            batch.fill_quad(atlas, quad, color);
        }
        drawn += 1;
        if drawn >= MAX_DRAWN {
            break;
        }
    }
}

fn draw_entities(game: &Game<'_>, batch: &mut HudBatch, cam: &NativeCamera, cfg: &Config) {
    let dist = cfg.dist;
    let (w, h) = (batch.width, batch.height);
    let maxd2 = (f64::from(dist) * 16.0).powi(2);
    let t = f64::from(cam.partial_tick);
    let cams = cam.position;
    // Dropped items.
    if cfg.nonliving[0] {
        for item in game.dropped.iter() {
            let from = [item.previous.x, item.previous.y, item.previous.z];
            let to = [item.position.x, item.position.y, item.position.z];
            let p = lerp3(from, to, t);
            if too_far(p, cams, maxd2) {
                continue;
            }
            let min = [p[0] - 0.125, p[1], p[2] - 0.125];
            let max = [p[0] + 0.125, p[1] + 0.25, p[2] + 0.125];
            if let Some(rect) = screen_rect(cam, min, max, w, h) {
                outline(game, batch, rect, cfg.nonliving_colors[0], cfg.width);
            }
        }
    }
    // Experience orbs.
    if cfg.nonliving[4] {
        for orb in game.orbs.iter() {
            let from = [orb.previous.x, orb.previous.y, orb.previous.z];
            let to = [orb.position.x, orb.position.y, orb.position.z];
            let p = lerp3(from, to, t);
            if too_far(p, cams, maxd2) {
                continue;
            }
            let min = [p[0] - 0.15, p[1], p[2] - 0.15];
            let max = [p[0] + 0.15, p[1] + 0.3, p[2] + 0.15];
            if let Some(rect) = screen_rect(cam, min, max, w, h) {
                outline(game, batch, rect, cfg.nonliving_colors[4], cfg.width);
            }
        }
    }
    // Projectiles: arrows, snowballs, ender pearls, potions, fireballs...
    if cfg.nonliving[1] {
        for projectile in game.creatures.projectiles.iter() {
            let from = [
                projectile.previous.x,
                projectile.previous.y,
                projectile.previous.z,
            ];
            let to = [projectile.position.x, projectile.position.y, projectile.position.z];
            let p = lerp3(from, to, t);
            if too_far(p, cams, maxd2) {
                continue;
            }
            let min = [p[0] - 0.2, p[1] - 0.05, p[2] - 0.2];
            let max = [p[0] + 0.2, p[1] + 0.35, p[2] + 0.2];
            if let Some(rect) = screen_rect(cam, min, max, w, h) {
                outline(game, batch, rect, cfg.nonliving_colors[1], cfg.width);
            }
        }
    }
    // Explosives: primed TNT.
    if cfg.nonliving[3] {
        for tnt in game.tnts.iter() {
            let from = [tnt.previous.x, tnt.previous.y, tnt.previous.z];
            let to = [tnt.position.x, tnt.position.y, tnt.position.z];
            let p = lerp3(from, to, t);
            if too_far(p, cams, maxd2) {
                continue;
            }
            let half = 0.49;
            let min = [p[0] - half, p[1], p[2] - half];
            let max = [p[0] + half, p[1] + 0.98, p[2] + half];
            if let Some(rect) = screen_rect(cam, min, max, w, h) {
                outline(game, batch, rect, cfg.nonliving_colors[3], cfg.width);
            }
        }
    }
    // Vehicles: boats and minecarts.
    if cfg.nonliving[2] {
        {
            for boat in game.boats.iter() {
                let from = [boat.previous.x, boat.previous.y, boat.previous.z];
                let to = [boat.position.x, boat.position.y, boat.position.z];
                let p = lerp3(from, to, t);
                if too_far(p, cams, maxd2) {
                    continue;
                }
                let min = [p[0] - 0.7, p[1], p[2] - 0.7];
                let max = [p[0] + 0.7, p[1] + 0.6, p[2] + 0.7];
                if let Some(rect) = screen_rect(cam, min, max, w, h) {
                    outline(game, batch, rect, cfg.nonliving_colors[2], cfg.width);
                }
            }
        }
        {
            for cart in game.carts.iter() {
                let from = [cart.previous.x, cart.previous.y, cart.previous.z];
                let to = [cart.position.x, cart.position.y, cart.position.z];
                let p = lerp3(from, to, t);
                if too_far(p, cams, maxd2) {
                    continue;
                }
                let min = [p[0] - 0.49, p[1], p[2] - 0.49];
                let max = [p[0] + 0.49, p[1] + 0.7, p[2] + 0.49];
                if let Some(rect) = screen_rect(cam, min, max, w, h) {
                    outline(game, batch, rect, cfg.nonliving_colors[2], cfg.width);
                }
            }
        }
    }
    // Other entities: item frames, paintings and falling blocks.
    if cfg.nonliving[5] {
        for frame in &game.item_frames {
            let p = frame.pos;
            let min = [p[0] as f64, p[1] as f64, p[2] as f64];
            let max = [min[0] + 1.0, min[1] + 1.0, min[2] + 1.0];
            if let Some(rect) = screen_rect(cam, min, max, w, h) {
                outline(game, batch, rect, cfg.nonliving_colors[5], cfg.width);
            }
        }
        for painting in &game.paintings {
            let (min, max) = painting.bounds();
            if let Some(rect) = screen_rect(cam, min, max, w, h) {
                outline(game, batch, rect, cfg.nonliving_colors[5], cfg.width);
            }
        }
        for falling in game.falling.iter() {
            let from = [falling.previous.x, falling.previous.y, falling.previous.z];
            let to = [falling.position.x, falling.position.y, falling.position.z];
            let p = lerp3(from, to, t);
            if too_far(p, cams, maxd2) {
                continue;
            }
            let min = [p[0] - 0.49, p[1], p[2] - 0.49];
            let max = [p[0] + 0.49, p[1] + 0.98, p[2] + 0.49];
            if let Some(rect) = screen_rect(cam, min, max, w, h) {
                outline(game, batch, rect, cfg.nonliving_colors[5], cfg.width);
            }
        }
    }
}

/// The silhouette colour the engine's glowing pass gives a mob hawkeye's entity ESP
/// covers (`glowing.rs`'s `mob_outline` asks this before the team colour).
pub fn glow_colour(game: &Game<'_>, mob: &Mob) -> Option<u32> {
    if !game.native_on(ID) {
        return None;
    }
    let cfg = config(game);
    if !cfg.entity_on || mob.removed || mob.death_time > 0 {
        return None;
    }
    let id = mob.kind.id.as_str();
    let class = living_class(id, &mob.kind.category);
    (cfg.living[class] && !cfg.mob_off.contains(id)).then(|| cfg.living_colors[class])
}

static MARKED: Mutex<Option<std::collections::HashSet<u32>>> = Mutex::new(None);

/// Once a tick: turns the engine's glowing flag on for the living entities the entity
/// ESP covers (so its outline pass draws their silhouettes) and off again for the ones
/// it stops covering. Only ids we set are cleared, so a real glow effect stays.
pub fn tick(game: &mut Game<'_>) {
    let cfg = config(game);
    let on = game.native_on(ID) && cfg.entity_on;
    let mut slot = MARKED.lock().unwrap_or_else(|e| e.into_inner());
    let marked = slot.get_or_insert_with(std::collections::HashSet::new);
    if !on {
        if !marked.is_empty() {
            for mob in game.mobs.iter_mut() {
                if marked.remove(&mob.id) {
                    mob.glowing = false;
                }
            }
            marked.clear();
        }
        return;
    }
    let mut wanted: std::collections::HashSet<u32> = std::collections::HashSet::new();
    for mob in game.mobs.iter() {
        if mob.removed || mob.death_time > 0 {
            continue;
        }
        let id = mob.kind.id.as_str();
        let class = living_class(id, &mob.kind.category);
        if cfg.living[class] && !cfg.mob_off.contains(id) {
            wanted.insert(mob.id);
        }
    }
    for mob in game.mobs.iter_mut() {
        if wanted.contains(&mob.id) {
            if marked.insert(mob.id) {
                mob.glowing = true;
            }
        } else if marked.remove(&mob.id) {
            mob.glowing = false;
        }
    }
    marked.retain(|id| wanted.contains(id));
}

/// Draws both ESPs for this frame's HUD layer.
pub fn draw(game: &Game<'_>, batch: &mut HudBatch) {
    if !game.native_on(ID) {
        return;
    }
    let Some(cam) = game.native_camera() else {
        return;
    };
    if batch.width <= 0.0 || batch.height <= 0.0 {
        return;
    }
    let cfg = config(game);
    if cfg.block_on {
        draw_blocks(game, batch, &cam, &cfg);
    }
    if cfg.entity_on {
        draw_entities(game, batch, &cam, &cfg);
    }
}

// ---------------------------------------------------------------------------
// Settings page (Options -> Mods -> 鹰眼)

fn mob_ids(game: &Game<'_>) -> Vec<String> {
    let mut ids: Vec<String> = game.res.mob_types().keys().cloned().collect();
    ids.sort();
    ids
}

fn set_page(page: Page) {
    let mut ui = UI.lock().unwrap_or_else(|e| e.into_inner());
    ui.page = page;
    ui.list = 0;
}

fn page_state() -> (Page, usize) {
    let ui = UI.lock().unwrap_or_else(|e| e.into_inner());
    (ui.page, ui.list)
}

fn list_page(ui: &mut Ui, count: usize, forward: bool) {
    let pages = count.div_ceil(PAGE_SIZE).max(1);
    ui.list = if forward {
        (ui.list + 1) % pages
    } else {
        (ui.list + pages - 1) % pages
    };
}

pub fn settings(game: &Game<'_>) -> Vec<String> {
    let (page, lp) = page_state();
    match page {
        Page::Main => vec![
            format!("实体透视：{}", onoff(flag(game, "esp.entity", true))),
            format!("方块透视：{}", onoff(flag(game, "esp.block", false))),
            format!("渲染距离：{} 区块", distance(game)),
            format!("线条粗细：{} px", line_width(game) as i32),
            "生物类别 ▸".into(),
            "其他实体类别 ▸".into(),
            "方块类别 ▸".into(),
            "生物类型 ▸".into(),
            "方块类型 ▸".into(),
            "颜色 ▸".into(),
        ],
        Page::Colours => {
            let mut out = vec!["◂ 返回".to_owned()];
            for (key, label, default) in COLOUR_ROWS {
                let (name, _) = PALETTE[colour_index(game, key, default)];
                out.push(format!("{label}：{name}"));
            }
            out
        }
        Page::Living => {
            let mut out = vec!["◂ 返回".to_owned()];
            for (key, label, default) in LIVING_CATS {
                out.push(format!(
                    "{label}：{}",
                    onoff(flag(game, &format!("cat.{key}"), default))
                ));
            }
            out
        }
        Page::NonLiving => {
            let mut out = vec!["◂ 返回".to_owned()];
            for (key, label, default) in NONLIVING_CATS {
                out.push(format!(
                    "{label}：{}",
                    onoff(flag(game, &format!("cat.{key}"), default))
                ));
            }
            out
        }
        Page::BlockCat => {
            let mut out = vec!["◂ 返回".to_owned()];
            for (key, label, default, _) in BLOCK_CATS {
                out.push(format!(
                    "{label}：{}",
                    onoff(flag(game, &format!("bcat.{key}"), default))
                ));
            }
            out
        }
        Page::MobList => {
            let ids = mob_ids(game);
            let pages = ids.len().div_ceil(PAGE_SIZE).max(1);
            let lp = lp.min(pages - 1);
            let mut out = vec![
                "◂ 返回".to_owned(),
                format!("上一页 ({}/{pages})", lp + 1),
                "下一页 ▸".to_owned(),
            ];
            for id in ids.iter().skip(lp * PAGE_SIZE).take(PAGE_SIZE) {
                let on = flag(game, &format!("mob.{id}"), true);
                out.push(format!("[{}] {id}", onoff(on)));
            }
            out
        }
        Page::BlockList => {
            let names = block_names(game);
            let pages = names.len().div_ceil(PAGE_SIZE).max(1);
            let lp = lp.min(pages - 1);
            let mut out = vec![
                "◂ 返回".to_owned(),
                format!("上一页 ({}/{pages})", lp + 1),
                "下一页 ▸".to_owned(),
            ];
            for name in names.iter().skip(lp * PAGE_SIZE).take(PAGE_SIZE) {
                let on = flag(game, &format!("blk.{name}"), true);
                out.push(format!("[{}] {name}", onoff(on)));
            }
            out
        }
    }
}

pub fn click(game: &mut Game<'_>, button: usize) {
    let (page, lp) = page_state();
    match page {
        Page::Main => match button {
            0 => {
                let on = flag(game, "esp.entity", true);
                put(game, "esp.entity", !on);
            }
            1 => {
                let on = flag(game, "esp.block", false);
                put(game, "esp.block", !on);
            }
            2 => {
                let next = next_distance(distance(game));
                game.native_set_setting(ID, "distance", &next.to_string());
                GEN.fetch_add(1, Ordering::Relaxed);
            }
            3 => {
                let next = next_width(line_width(game));
                game.native_set_setting(ID, "width", &format!("{next}"));
                GEN.fetch_add(1, Ordering::Relaxed);
            }
            4 => set_page(Page::Living),
            5 => set_page(Page::NonLiving),
            6 => set_page(Page::BlockCat),
            7 => set_page(Page::MobList),
            8 => set_page(Page::BlockList),
            9 => set_page(Page::Colours),
            _ => {}
        },
        Page::Colours => {
            if button == 0 {
                set_page(Page::Main);
                return;
            }
            if let Some((key, _, default)) = COLOUR_ROWS.get(button - 1) {
                let next = (colour_index(game, key, *default) + 1) % PALETTE.len();
                game.native_set_setting(ID, key, &next.to_string());
                GEN.fetch_add(1, Ordering::Relaxed);
            }
        }
        Page::Living => {
            if button == 0 {
                set_page(Page::Main);
                return;
            }
            if let Some((key, _, default)) = LIVING_CATS.get(button - 1) {
                let on = flag(game, &format!("cat.{key}"), *default);
                put(game, &format!("cat.{key}"), !on);
            }
        }
        Page::NonLiving => {
            if button == 0 {
                set_page(Page::Main);
                return;
            }
            if let Some((key, _, default)) = NONLIVING_CATS.get(button - 1) {
                let on = flag(game, &format!("cat.{key}"), *default);
                put(game, &format!("cat.{key}"), !on);
            }
        }
        Page::BlockCat => {
            if button == 0 {
                set_page(Page::Main);
                return;
            }
            if let Some((key, _, default, _)) = BLOCK_CATS.get(button - 1) {
                let on = flag(game, &format!("bcat.{key}"), *default);
                put(game, &format!("bcat.{key}"), !on);
            }
        }
        Page::MobList => {
            let ids = mob_ids(game);
            let pages = ids.len().div_ceil(PAGE_SIZE).max(1);
            match button {
                0 => set_page(Page::Main),
                1 => {
                    let mut ui = UI.lock().unwrap_or_else(|e| e.into_inner());
                    ui.list = (lp + pages - 1) % pages;
                }
                2 => {
                    let mut ui = UI.lock().unwrap_or_else(|e| e.into_inner());
                    ui.list = (lp + 1) % pages;
                }
                n => {
                    if let Some(id) = ids.get(lp * PAGE_SIZE + (n - 3)) {
                        let on = flag(game, &format!("mob.{id}"), true);
                        put(game, &format!("mob.{id}"), !on);
                    }
                }
            }
        }
        Page::BlockList => {
            let names = block_names(game);
            let pages = names.len().div_ceil(PAGE_SIZE).max(1);
            match button {
                0 => set_page(Page::Main),
                1 => {
                    let mut ui = UI.lock().unwrap_or_else(|e| e.into_inner());
                    ui.list = (lp + pages - 1) % pages;
                }
                2 => {
                    let mut ui = UI.lock().unwrap_or_else(|e| e.into_inner());
                    ui.list = (lp + 1) % pages;
                }
                n => {
                    if let Some(name) = names.get(lp * PAGE_SIZE + (n - 3)) {
                        let on = flag(game, &format!("blk.{name}"), true);
                        put(game, &format!("blk.{name}"), !on);
                    }
                }
            }
        }
    }
}
