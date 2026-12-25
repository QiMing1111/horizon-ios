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
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, RwLock};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

pub const ID: &str = "hawkeye";
pub const NAME: &str = "鹰眼";
pub const VERSION: &str = "0.1.0";
pub const DESCRIPTION: &str = "实体透视与方块透视：屏幕空间 2D 描边（Options → Mods 里设置）。";

const PAGE_SIZE: usize = 8;

/// (setting key, label, default on)
const LIVING_CATS: [(&str, &str, bool); 5] = [
    ("player", "玩家", true),
    ("land", "陆地动物", true),
    ("water", "水生动物", true),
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
    ("mineral", "矿石", true, 0xFF00_FFFF),
    ("natural", "自然方块", false, 0xFF80_FF80),
    ("building", "建筑方块", false, 0xFFC0_C0FF),
    ("functional", "功能方块", false, 0xFFFF_FF60),
    ("other", "其他方块", false, 0xFFFF_D080),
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
const LIVING_DEFAULT_COLOR: [usize; 5] = [0, 4, 6, 3, 1];
const NONLIVING_DEFAULT_COLOR: [usize; 6] = [12, 0, 7, 1, 11, 13];
const BLOCK_DEFAULT_COLOR: [usize; 5] = [5, 4, 13, 12, 14];

/// (setting key, row label, default palette index)
const COLOUR_ROWS: [(&str, &str, usize); 16] = [
    ("color.living.player", "玩家", 0),
    ("color.living.land", "陆地动物", 4),
    ("color.living.water", "水生动物", 6),
    ("color.living.neutral", "中立生物", 3),
    ("color.living.hostile", "敌对生物", 1),
    ("color.nonliving.item", "掉落物", 12),
    ("color.nonliving.projectile", "弹射物", 0),
    ("color.nonliving.vehicle", "载具", 7),
    ("color.nonliving.explosive", "爆炸物", 1),
    ("color.nonliving.orb", "经验球", 11),
    ("color.nonliving.other", "其他实体", 13),
    ("color.block.mineral", "矿石", 5),
    ("color.block.natural", "自然方块", 4),
    ("color.block.building", "建筑方块", 13),
    ("color.block.functional", "功能方块", 12),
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

/// The line widths the setting steps through, in screen pixels (1 = one pixel on
/// the screen, whatever the GUI scale): thin first. The default (3) is the old
/// one-GUI-pixel line at the usual GUI scale of 3.
const WIDTHS: [f32; 9] = [1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0];

fn line_width(game: &Game<'_>) -> f32 {
    game.native_setting(ID, "width")
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(3.0)
        .clamp(1.0, 32.0)
}

fn next_width(w: f32) -> f32 {
    WIDTHS
        .iter()
        .copied()
        .find(|&v| v > w + 0.01)
        .unwrap_or(WIDTHS[0])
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
    wanted: Vec<u8>,
    blocks: Vec<([i32; 3], u8)>,
    dist: i32,
    dimension: String,
    revision: u64,
    membership: u64,
    /// The settings cover no block type at all: do not scan and do not
    /// rescan when the world or chunk membership changes.
    empty: bool,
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

/// 0 player, 1 land animal, 2 water animal, 3 neutral, 4 hostile.
fn living_class(id: &str, category: &str) -> usize {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    if name == "player" {
        0
    } else if NEUTRAL.contains(&name) {
        3
    } else if category == "monster" {
        4
    } else if matches!(
        category,
        "water_creature" | "water_ambient" | "axolotls" | "underground_water_creature"
    ) {
        2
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
    living: [bool; 5],
    nonliving: [bool; 6],
    block_cat: [bool; 5],
    width: f32,
    living_colors: [u32; 5],
    nonliving_colors: [u32; 6],
    block_colors: [u32; 5],
    mob_off: std::collections::HashSet<String>,
    block_off: std::collections::HashSet<String>,
}

static CONFIG: Mutex<Option<(u64, std::sync::Arc<Config>)>> = Mutex::new(None);
/// A mirror of `Config::entity_on` for the outline callbacks: the engine asks
/// `glow_colour` / `nonliving_colour` for every entity every frame, and with
/// the ESP off they must not lock the config or hash the mod list each time.
static ENTITY_ON: AtomicBool = AtomicBool::new(false);
/// Whether the mod itself is on in Options > Mods, mirrored so the per-entity
/// callbacks do not read the settings store every frame.
static MOD_ON: AtomicBool = AtomicBool::new(false);
/// Bits 0/1: dropped items and projectiles are covered by the entity ESP.
static NONLIVING_MASK: AtomicU8 = AtomicU8::new(0);
static ITEM_COLOUR: AtomicU32 = AtomicU32::new(0);
static PROJECTILE_COLOUR: AtomicU32 = AtomicU32::new(0);

/// The colour each mob kind gets, or None when the ESP leaves it out. Built
/// once per settings generation: `glow_colour` is called for every rendered
/// mob every frame and must not lock the config or classify strings there.
struct KindCache {
    generation: u64,
    colours: HashMap<String, Option<u32>>,
}
static KIND_COLORS: RwLock<Option<KindCache>> = RwLock::new(None);

/// Entity ids covered by the dropped-item / projectile switches, refreshed
/// once a tick. `nonliving_colour` is called for every such entity every
/// frame, so it does O(1) lookups instead of scanning the whole list.
static DROPPED_IDS: RwLock<Option<HashSet<u32>>> = RwLock::new(None);
static PROJECTILE_IDS: RwLock<Option<HashSet<u32>>> = RwLock::new(None);

/// Chunk membership revision last cleaned of NBT-saved `Glowing` flags.
static CLEAN_MEMBERSHIP: AtomicU64 = AtomicU64::new(u64::MAX);

fn id_set_contains(set: &RwLock<Option<HashSet<u32>>>, id: u32) -> bool {
    set.read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|s| s.contains(&id))
}

fn refresh_entity_ids(game: &Game<'_>) {
    let mask = NONLIVING_MASK.load(Ordering::Relaxed);
    {
        let mut guard = DROPPED_IDS.write().unwrap_or_else(|e| e.into_inner());
        let set = guard.get_or_insert_with(HashSet::new);
        set.clear();
        if mask & 1 != 0 {
            set.extend(game.dropped.iter().map(|i| i.id));
        }
    }
    {
        let mut guard = PROJECTILE_IDS.write().unwrap_or_else(|e| e.into_inner());
        let set = guard.get_or_insert_with(HashSet::new);
        set.clear();
        if mask & 2 != 0 {
            set.extend(game.creatures.projectiles.iter().map(|p| p.id));
        }
    }
}

/// The colour this mob kind gets under the current settings, or None when
/// the entity ESP does not cover it.
fn mob_colour(game: &Game<'_>, mob: &Mob) -> Option<u32> {
    let generation = GEN.load(Ordering::Relaxed);
    {
        let cache = KIND_COLORS.read().unwrap_or_else(|e| e.into_inner());
        if let Some(cache) = cache.as_ref()
            && cache.generation == generation
            && let Some(&colour) = cache.colours.get(mob.kind.id.as_str())
        {
            return colour;
        }
    }
    let cfg = config(game);
    let class = living_class(&mob.kind.id, &mob.kind.category);
    let category_on = class != 0 || cfg.living[0];
    let colour = (category_on && !cfg.mob_off.contains(&mob.kind.id))
        .then(|| cfg.living_colors[class]);
    let mut cache = KIND_COLORS.write().unwrap_or_else(|e| e.into_inner());
    let now = GEN.load(Ordering::Relaxed);
    let entry = cache.get_or_insert_with(|| KindCache {
        generation: now,
        colours: HashMap::new(),
    });
    if entry.generation != now {
        entry.generation = now;
        entry.colours.clear();
    }
    entry.colours.insert(mob.kind.id.clone(), colour);
    colour
}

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
    ENTITY_ON.store(cfg.entity_on, Ordering::Relaxed);
    NONLIVING_MASK.store(
        u8::from(cfg.nonliving[0]) | (u8::from(cfg.nonliving[1]) << 1),
        Ordering::Relaxed,
    );
    ITEM_COLOUR.store(cfg.nonliving_colors[0], Ordering::Relaxed);
    PROJECTILE_COLOUR.store(cfg.nonliving_colors[1], Ordering::Relaxed);
    // The glowing outline takes its width from the same setting, so mobs and
    // the wireframes stay the same thickness at every step.
    horizon_client::gfx::set_entity_outline_width(cfg.width);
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
    for i in 0..5 {
        let (key, _, default) = COLOUR_ROWS[i];
        cfg.living_colors[i] = palette_colour(colour_index(game, key, default));
    }
    for i in 0..6 {
        let (key, _, default) = COLOUR_ROWS[5 + i];
        cfg.nonliving_colors[i] = palette_colour(colour_index(game, key, default));
    }
    for i in 0..5 {
        let (key, _, default) = COLOUR_ROWS[11 + i];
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

const FUNCTIONAL_WORDS: &[&str] = &[
    "_door", "_trapdoor", "_button", "_sign", "lever", "pressure_plate", "redstone", "repeater",
    "comparator", "observer", "piston", "dispenser", "dropper", "hopper", "chest", "barrel",
    "shulker_box", "furnace", "smoker", "crafting_table", "anvil", "grindstone", "loom",
    "cartography_table", "fletching_table", "smithing_table", "stonecutter", "composter",
    "cauldron", "brewing_stand", "enchanting_table", "beacon", "lectern", "jukebox", "note_block",
    "bell", "campfire", "respawn_anchor", "conduit", "lodestone", "beehive", "daylight_detector",
    "tripwire_hook", "lightning_rod", "sculk_sensor", "sculk_shrieker", "rail", "_bed", "candle",
    "flower_pot", "target", "cake", "cocoa",
];
const NATURAL_WORDS: &[&str] = &[
    "stone", "granite", "diorite", "andesite", "deepslate", "tuff", "calcite", "dirt", "grass",
    "sand", "gravel", "clay", "mud", "soul_sand", "soul_soil", "netherrack", "end_stone",
    "basalt", "blackstone", "obsidian", "bedrock", "magma", "dripstone", "ice", "snow", "moss",
    "mycelium", "podzol", "rooted", "prismarine", "sponge", "leaves", "log", "wood", "stem",
    "hyphae", "sapling", "flower", "tulip", "poppy", "dandelion", "daisy", "cornflower", "lily",
    "orchid", "allium", "bluet", "oxeye", "sunflower", "lilac", "peony", "rose", "bamboo",
    "cactus", "sugar_cane", "kelp", "seagrass", "sea_pickle", "vine", "mushroom", "wheat",
    "carrot", "potato", "beetroot", "melon", "pumpkin", "azalea", "fern", "sprout", "roots",
    "fungus", "wart", "shoot", "berry", "bush", "reed", "coral", "water", "lava", "glowstone",
    "shroomlight", "amethyst", "sculk", "sculk_vein", "glow_lichen", "pale_moss", "dry_grass",
];
const BUILDING_WORDS: &[&str] = &[
    "planks", "brick", "concrete", "terracotta", "glass", "wool", "carpet", "stairs", "slab",
    "wall", "fence", "gate", "pane", "bars", "ladder", "scaffolding", "purpur", "quartz",
    "copper", "tile", "shingle", "chiseled", "polished", "cut_", "smooth", "pillar", "mosaic",
    "grate", "waxed", "oxidized", "weathered", "exposed", "bricks",
];
const ORE_BLOCKS: &[&str] = &[
    "coal_block", "raw_iron_block", "raw_gold_block", "raw_copper_block", "iron_block",
    "gold_block", "diamond_block", "emerald_block", "lapis_block", "redstone_block",
    "copper_block", "netherite_block", "quartz_block", "amethyst_block", "budding_amethyst",
    "ancient_debris", "nether_gold_ore", "nether_quartz_ore",
];

/// 0 mineral (ores, raw ore blocks, blocks of metal/gem: gold_block, iron_block...),
/// 1 natural (soil, rock, plants...), 2 building (shaped variants: planks, bricks,
/// stairs, glass, copper...), 3 functional (doors, crafting tables, furnaces...),
/// 4 other.
fn block_class(name: &str) -> usize {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    if ORE_BLOCKS.contains(&n) || n.ends_with("_ore") || n.contains("_ore_") || n.starts_with("raw_")
    {
        return 0;
    }
    if FUNCTIONAL_WORDS.iter().any(|w| n.contains(w))
        || (n.contains("torch") && !n.contains("torchflower"))
    {
        return 3;
    }
    if BUILDING_WORDS.iter().any(|w| n.contains(w)) {
        return 2;
    }
    if NATURAL_WORDS.iter().any(|w| n.contains(w)) {
        return 1;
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

/// 0 = not wanted, otherwise the block class + 1. A flat table indexed by
/// `BlockStateId` keeps the inner scan loop away from hashing.
fn build_wanted(game: &Game<'_>, cfg: &Config) -> Vec<u8> {
    let registry = game.pack.assets.registry;
    let mut wanted = vec![0u8; registry.len()];
    for i in 0..registry.len() {
        let Some(state) = registry.state(BlockStateId(i as u32)) else {
            continue;
        };
        let class = block_class(&state.name);
        if block_enabled(cfg, &state.name, class) {
            wanted[i] = class as u8 + 1;
        }
    }
    wanted
}

fn scan(
    game: &Game<'_>,
    dist: i32,
    wanted: &[u8],
    cx0: i32,
    cz0: i32,
    at: [f64; 3],
) -> Vec<([i32; 3], u8)> {
    let mut out: Vec<([i32; 3], u8)> = Vec::new();
    for (&(cx, cz), chunk) in &game.world.chunks {
        if (cx - cx0).abs() > dist || (cz - cz0).abs() > dist {
            continue;
        }
        let mut y = chunk.min_y();
        let top = chunk.max_y();
        while y < top {
            if let Ok(section) = chunk.section_at(y) {
                if section.blocks.maybe_has(|id| wanted.get(id as usize).is_some_and(|&v| v != 0)) {
                    let mut buf = [0u32; 4096];
                    section.unpack(&mut buf);
                    for (i, &id) in buf.iter().enumerate() {
                        if let Some(&w) = wanted.get(id as usize)
                            && w != 0
                        {
                            let lx = (i & 15) as i32;
                            let lz = ((i >> 4) & 15) as i32;
                            let ly = ((i >> 8) & 15) as i32;
                            out.push(([cx * 16 + lx, y + ly, cz * 16 + lz], w - 1));
                        }
                    }
                }
            }
            y += 16;
        }
    }
    // Nearest first: when there are more than can be drawn smoothly the near ones stay.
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

fn view_proj(cam: &NativeCamera) -> glam::Mat4 {
    glam::Mat4::from_cols_array(&cam.projection) * glam::Mat4::from_cols_array(&cam.view)
}

fn project(cam: &NativeCamera, vp: &glam::Mat4, p: [f64; 3], w: f32, h: f32) -> Option<[f32; 2]> {
    let rel = glam::Vec3::new(
        (p[0] - cam.position[0]) as f32,
        (p[1] - cam.position[1]) as f32,
        (p[2] - cam.position[2]) as f32,
    );
    let clip = *vp * rel.extend(1.0);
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

/// One box's twelve edges in the air, as thin screen-space quads (the block and
/// entity outline both): corners of `min`..`max` projected, the cube edges drawn.
fn draw_box(
    game: &Game<'_>,
    batch: &mut HudBatch,
    cam: &NativeCamera,
    vp: &glam::Mat4,
    min: [f64; 3],
    max: [f64; 3],
    colour: u32,
    width: f32,
) {
    let (w, h) = (batch.width, batch.height);
    let mut pts = [[0.0f32; 2]; 8];
    for (i, slot) in pts.iter_mut().enumerate() {
        let p = [
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ];
        match project(cam, vp, p, w, h) {
            Some(q) => *slot = q,
            None => return,
        }
    }
    // Fully off screen: skip the twelve quads.
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for q in &pts {
        min_x = min_x.min(q[0]);
        max_x = max_x.max(q[0]);
        min_y = min_y.min(q[1]);
        max_y = max_y.max(q[1]);
    }
    if max_x < 0.0 || min_x > w || max_y < 0.0 || min_y > h {
        return;
    }
    let [a, r, g, b] = colour.to_be_bytes();
    let color = horizon_client::hud::rgba(r, g, b, a);
    let atlas = &game.gui.atlas;
    // The setting is in screen pixels; the quads are in GUI pixels. No floor
    // beyond one screen pixel, so the line is as thin as the setting says.
    let scale = batch.scale.max(1.0);
    let t = width.max(1.0) / scale;
    for &(i, j) in &CUBE_EDGES {
        let quad = line_quad(pts[usize::from(i)], pts[usize::from(j)], t);
        batch.fill_quad(atlas, quad, color);
    }
}

/// The twelve edges of a unit cube, by corner: bit 0 x, bit 1 y, bit 2 z.
const CUBE_EDGES: [(u8, u8); 12] = [
    (0, 1), (2, 3), (4, 5), (6, 7),
    (0, 2), (1, 3), (4, 6), (5, 7),
    (0, 4), (1, 5), (2, 6), (3, 7),
];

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
    let vp = view_proj(cam);
    let dist = cfg.dist;
    let generation = GEN.load(Ordering::Relaxed);
    let px = (cam.position[0] / 16.0).floor() as i32;
    let pz = (cam.position[2] / 16.0).floor() as i32;
    // Rescan only when a block changed (world.revision) or a chunk came or went
    // (membership_revision), or when the settings, the distance or the dimension did.
    let revision = game.world.revision;
    let membership = game.world.chunks.membership_revision();
    let stale = {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        match cache.as_ref() {
            None => true,
            Some(c) => {
                c.generation != generation
                    || c.dist != dist
                    || c.dimension != cam.dimension
                    || (!c.empty && (c.revision != revision || c.membership != membership))
            }
        }
    };
    if stale {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let need_wanted = cache.as_ref().is_none_or(|c| c.generation != generation);
        if need_wanted {
            let wanted = build_wanted(game, cfg);
            let empty = wanted.iter().all(|&v| v == 0);
            match cache.as_mut() {
                Some(c) => {
                    c.generation = generation;
                    c.wanted = wanted;
                    c.empty = empty;
                }
                None => {
                    *cache = Some(Cache {
                        generation,
                        wanted,
                        blocks: Vec::new(),
                        dist,
                        dimension: cam.dimension.clone(),
                        revision,
                        membership,
                        empty,
                    });
                }
            }
        }
        if let Some(c) = cache.as_mut() {
            c.blocks = if c.empty {
                Vec::new()
            } else {
                scan(game, dist, &c.wanted, px, pz, cam.position)
            };
            c.dist = dist;
            c.dimension = cam.dimension.clone();
            c.revision = revision;
            c.membership = membership;
        }
    }
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(c) = cache.as_ref() else {
        return;
    };
    let maxd2 = (f64::from(dist) * 16.0).powi(2);
    for &(pos, class) in &c.blocks {
        let dx = f64::from(pos[0]) + 0.5 - cam.position[0];
        let dz = f64::from(pos[2]) + 0.5 - cam.position[2];
        if dx * dx + dz * dz > maxd2 {
            continue;
        }
        let colour = cfg.block_colors[usize::from(class).min(4)];
        let min = [
            f64::from(pos[0]),
            f64::from(pos[1]),
            f64::from(pos[2]),
        ];
        let max = [min[0] + 1.0, min[1] + 1.0, min[2] + 1.0];
        draw_box(game, batch, cam, &vp, min, max, colour, cfg.width);
    }
}

fn draw_entities(game: &Game<'_>, batch: &mut HudBatch, cam: &NativeCamera, cfg: &Config) {
    let vp = view_proj(cam);
    let dist = cfg.dist;
    let maxd2 = (f64::from(dist) * 16.0).powi(2);
    let t = f64::from(cam.partial_tick);
    let cams = cam.position;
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
            draw_box(game, batch, cam, &vp, min, max, cfg.nonliving_colors[4], cfg.width);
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
            draw_box(game, batch, cam, &vp, min, max, cfg.nonliving_colors[3], cfg.width);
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
                draw_box(game, batch, cam, &vp, min, max, cfg.nonliving_colors[2], cfg.width);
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
                draw_box(game, batch, cam, &vp, min, max, cfg.nonliving_colors[2], cfg.width);
            }
        }
    }
    // Other entities: item frames, paintings and falling blocks.
    if cfg.nonliving[5] {
        for frame in &game.item_frames {
            let p = frame.pos;
            if too_far([p[0] as f64, p[1] as f64, p[2] as f64], cams, maxd2) {
                continue;
            }
            let min = [p[0] as f64, p[1] as f64, p[2] as f64];
            let max = [min[0] + 1.0, min[1] + 1.0, min[2] + 1.0];
            draw_box(game, batch, cam, &vp, min, max, cfg.nonliving_colors[5], cfg.width);
        }
        for painting in &game.paintings {
            let (min, max) = painting.bounds();
            if too_far(
                [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5, (min[2] + max[2]) * 0.5],
                cams,
                maxd2,
            ) {
                continue;
            }
            draw_box(game, batch, cam, &vp, min, max, cfg.nonliving_colors[5], cfg.width);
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
            draw_box(game, batch, cam, &vp, min, max, cfg.nonliving_colors[5], cfg.width);
        }
    }
}

/// The silhouette colour the engine's glowing pass gives a mob hawkeye's entity ESP
/// covers (`glowing.rs`'s `mob_outline` asks this before the team colour).
pub fn glow_colour(game: &Game<'_>, mob: &Mob) -> Option<u32> {
    if !ENTITY_ON.load(Ordering::Relaxed) || !MOD_ON.load(Ordering::Relaxed) {
        return None;
    }
    if mob.removed || mob.death_time > 0 {
        return None;
    }
    mob_colour(game, mob)
}

/// The outline colour of a non-living entity the entity ESP covers, for the engine's
/// glowing pass (`glowing.rs`'s `entity_glowing` and the item/arrow outline colour):
/// dropped items and projectiles, which the engine can outline like the mobs.
pub fn nonliving_colour(_game: &Game<'_>, id: u32) -> Option<u32> {
    if id == 0 || !ENTITY_ON.load(Ordering::Relaxed) || !MOD_ON.load(Ordering::Relaxed) {
        return None;
    }
    let mask = NONLIVING_MASK.load(Ordering::Relaxed);
    if mask & 1 != 0 && id_set_contains(&DROPPED_IDS, id) {
        return Some(ITEM_COLOUR.load(Ordering::Relaxed));
    }
    if mask & 2 != 0 && id_set_contains(&PROJECTILE_IDS, id) {
        return Some(PROJECTILE_COLOUR.load(Ordering::Relaxed));
    }
    None
}

/// Once a tick. The outlines themselves are decided every frame (`glow_colour`,
/// asked by `glowing.rs`); this only repairs what older builds left behind.
pub fn tick(game: &mut Game<'_>) {
    let on = game.native_on(ID);
    MOD_ON.store(on, Ordering::Relaxed);
    if !on {
        return;
    }
    // Keeps the config and its atomic mirrors fresh even while the HUD,
    // which asks for it every frame, is hidden.
    let _ = config(game);
    // Up to v80 the ESP marked every mob it covered by setting `Mob::glowing`.
    // That field is saved with the entity (`Glowing` NBT), so those mobs came
    // back glowing when their chunk loads. Only chunks that just entered do
    // this; a glow from the effect is real (`has_effect`).
    let membership = game.world.chunks.membership_revision();
    if CLEAN_MEMBERSHIP.load(Ordering::Relaxed) != membership {
        for mob in game.mobs.iter_mut() {
            if mob.glowing && !mob.has_effect("minecraft:glowing") {
                mob.glowing = false;
            }
        }
        CLEAN_MEMBERSHIP.store(membership, Ordering::Relaxed);
    }
    if ENTITY_ON.load(Ordering::Relaxed) && NONLIVING_MASK.load(Ordering::Relaxed) != 0 {
        refresh_entity_ids(game);
    }
}

/// Draws both ESPs for this frame's HUD layer.
pub fn draw(game: &Game<'_>, batch: &mut HudBatch) {
    let on = game.native_on(ID);
    MOD_ON.store(on, Ordering::Relaxed);
    if !on {
        return;
    }
    let cfg = config(game);
    if !cfg.entity_on && !cfg.block_on {
        return;
    }
    let Some(cam) = game.native_camera() else {
        return;
    };
    if batch.width <= 0.0 || batch.height <= 0.0 {
        return;
    }
    if cfg.block_on && cfg.block_cat.iter().any(|&on| on) {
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
            "搜索 ▸".into(),
            format!("实体透视：{}", onoff(flag(game, "esp.entity", true))),
            "── 实体列表（开关）▸".into(),
            format!("方块透视：{}", onoff(flag(game, "esp.block", false))),
            "── 方块列表（开关）▸".into(),
            format!("渲染距离：{} 区块", distance(game)),
            format!("线条粗细：{} px", line_width(game)),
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
                out.push(format!("[{}] {}", onoff(on), mob_label(id)));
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
                out.push(format!("[{}] {}", onoff(on), block_label(name)));
            }
            out
        }
    }
}

fn open_view_screen(game: &mut Game<'_>, view: View) {
    {
        let mut st = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.view = view;
        st.scroll = 0.0;
        st.drag = None;
        st.focus = view == View::Search;
        SEARCH_TYPING.store(st.focus, Ordering::Relaxed);
    }
    // A mod screen only opens over gameplay (`native_mod_screen_open`): close
    // Options first, and the pause menu it returns to when it was opened there.
    let _ = game.handle_option_events(vec![horizon_client::options_ui::Event::Close]);
    if game.screen == crate::game::Screen::Paused {
        game.close_container();
        game.pause_focus = None;
        game.screen = crate::game::Screen::Playing;
        game.pause_menu = true;
        game.capture(true);
    }
    game.native_mod_screen_open(ID);
}

pub fn click(game: &mut Game<'_>, button: usize) {
    let (page, lp) = page_state();
    match page {
        Page::Main => match button {
            0 => open_view_screen(game, View::Search),
            1 => {
                let on = flag(game, "esp.entity", true);
                put(game, "esp.entity", !on);
            }
            2 => open_view_screen(game, View::Mobs),
            3 => {
                let on = flag(game, "esp.block", false);
                put(game, "esp.block", !on);
            }
            4 => open_view_screen(game, View::Blocks),
            5 => {
                let next = next_distance(distance(game));
                game.native_set_setting(ID, "distance", &next.to_string());
                GEN.fetch_add(1, Ordering::Relaxed);
            }
            6 => {
                let next = next_width(line_width(game));
                game.native_set_setting(ID, "width", &format!("{next}"));
                GEN.fetch_add(1, Ordering::Relaxed);
            }
            7 => set_page(Page::Colours),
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

// ---------------------------------------------------------------------------
// The list screen (native_mod_screen_open): category rows that fold open into
// their items (each with a switch, the box on the right of a category turning
// the whole category), a search tab with a text box, and a scrollbar.

use horizon_client::mod_api::NativeScreenView;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Mobs,
    Blocks,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Mobs,
    Blocks,
    Search,
}

struct ScreenState {
    view: View,
    scroll: f32,
    drag: Option<f32>,
    /// One bit per category: set while that category is folded open.
    expanded: u32,
    /// The search box's text.
    query: String,
    /// The search box has the keyboard.
    focus: bool,
}

static SCREEN_STATE: Mutex<ScreenState> = Mutex::new(ScreenState {
    view: View::Mobs,
    scroll: 0.0,
    drag: None,
    expanded: 0,
    query: String::new(),
    focus: false,
});
static SCREEN_SIZE: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));
/// Mirrors `ScreenState::focus` for the game's IME check, which reads it
/// without taking the state's lock.
static SEARCH_TYPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const PANEL_W: f32 = 300.0;
const ROW_H: f32 = 12.0;
const HEAD_H: f32 = 14.0;
const TITLE_H: f32 = 18.0;
const FIELD_H: f32 = 14.0;
const SEARCH_MAX: usize = 48;

enum Row {
    /// A category, closed until it is clicked; `all_on` is the switch at its right.
    Category {
        class: usize,
        open: bool,
        all_on: bool,
    },
    Item {
        label: String,
        key: String,
        on: bool,
    },
}

fn row_height(row: &Row) -> f32 {
    match row {
        Row::Category { .. } => HEAD_H,
        Row::Item { .. } => ROW_H,
    }
}

fn total_height(rows: &[Row]) -> f32 {
    rows.iter().map(row_height).sum()
}

fn mob_label(id: &str) -> String {
    let bare = id.strip_prefix("minecraft:").unwrap_or(id);
    if let Some(name) = crate::game::hawkeye_names::entity_zh(bare) {
        return name.to_owned();
    }
    // Not in the built-in zh_cn table: the game's own language file (official names).
    let fallback = bare.replace('_', " ");
    horizon_client::lang::get_or(&format!("entity.minecraft.{bare}"), &fallback)
}

fn block_label(name: &str) -> String {
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    if let Some(name) = crate::game::hawkeye_names::block_zh(bare) {
        return name.to_owned();
    }
    let fallback = bare.replace('_', " ");
    horizon_client::lang::get_or(&format!("block.minecraft.{bare}"), &fallback)
}

/// The category after the five living ones in the entity list: the player
/// and the non-living entities together ("其他实体类别").
const OTHER_CAT: usize = 5;

/// What the "其他实体类别" group holds: the player, then the non-living entity
/// categories, each one switch: (label, setting key, on).
fn other_items(cfg: &Config) -> Vec<(String, String, bool)> {
    let mut items = vec![(
        LIVING_CATS[0].1.to_owned(),
        format!("cat.{}", LIVING_CATS[0].0),
        cfg.living[0],
    )];
    for (i, (key, label, _)) in NONLIVING_CATS.iter().enumerate() {
        items.push(((*label).to_owned(), format!("cat.{key}"), cfg.nonliving[i]));
    }
    items
}

/// The list's items, grouped by category: (label, setting key, on).
fn type_items(game: &Game<'_>, cfg: &Config, list: ListKind) -> Vec<Vec<(String, String, bool)>> {
    let mut out: Vec<Vec<(String, String, bool)>> = (0..5).map(|_| Vec::new()).collect();
    match list {
        ListKind::Mobs => {
            for (id, kind) in game.res.mob_types() {
                let class = living_class(id, &kind.category);
                out[class].push((
                    mob_label(id),
                    format!("mob.{id}"),
                    !cfg.mob_off.contains(id.as_str()),
                ));
            }
        }
        ListKind::Blocks => {
            for name in block_names(game) {
                let class = block_class(&name);
                out[class].push((
                    block_label(&name),
                    format!("blk.{name}"),
                    !cfg.block_off.contains(name.as_str()),
                ));
            }
        }
    }
    for items in &mut out {
        items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    }
    if list == ListKind::Mobs {
        out.push(other_items(cfg));
    }
    out
}

fn cat_label(view: View, class: usize) -> &'static str {
    match view {
        View::Mobs if class == OTHER_CAT => "其他实体类别",
        View::Mobs => LIVING_CATS.get(class).map_or("", |c| c.1),
        View::Blocks => BLOCK_CATS.get(class).map_or("", |c| c.1),
        View::Search => "",
    }
}

static ROWS_CACHE: Mutex<Option<(u64, View, u32, String, std::sync::Arc<Vec<Row>>)>> =
    Mutex::new(None);

/// The screen's rows, built once per setting, view, fold and search change (the
/// scroll redraws them every frame: building 1,800 block rows a frame is what
/// made it stutter).
fn cached_rows(
    game: &Game<'_>,
    cfg: &Config,
    view: View,
    expanded: u32,
    query: &str,
) -> std::sync::Arc<Vec<Row>> {
    let generation = GEN.load(Ordering::Relaxed);
    {
        let cache = ROWS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((g, v, e, q, rows)) = cache.as_ref() {
            if *g == generation && *v == view && *e == expanded && q.as_str() == query {
                return rows.clone();
            }
        }
    }
    let rows = std::sync::Arc::new(screen_rows(game, cfg, view, expanded, query));
    *ROWS_CACHE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((generation, view, expanded, query.to_owned(), rows.clone()));
    rows
}

fn item_label(row: &Row) -> &str {
    match row {
        Row::Item { label, .. } => label,
        Row::Category { .. } => "",
    }
}

fn screen_rows(game: &Game<'_>, cfg: &Config, view: View, expanded: u32, query: &str) -> Vec<Row> {
    match view {
        View::Mobs | View::Blocks => {
            let list = if view == View::Mobs {
                ListKind::Mobs
            } else {
                ListKind::Blocks
            };
            let groups = type_items(game, cfg, list);
            let mut rows = Vec::new();
            for (class, items) in groups.iter().enumerate() {
                if items.is_empty() || (view == View::Mobs && class == 0) {
                    continue;
                }
                let open = expanded & (1 << class) != 0;
                let all_on = items.iter().all(|(_, _, on)| *on);
                rows.push(Row::Category {
                    class,
                    open,
                    all_on,
                });
                if open {
                    for (label, key, on) in items {
                        rows.push(Row::Item {
                            label: label.clone(),
                            key: key.clone(),
                            on: *on,
                        });
                    }
                }
            }
            rows
        }
        View::Search => {
            let needle = query.trim().to_lowercase();
            if needle.is_empty() {
                return Vec::new();
            }
            let mut rows = Vec::new();
            for name in block_names(game) {
                let label = block_label(&name);
                let bare = name.strip_prefix("minecraft:").unwrap_or(&name);
                if label.to_lowercase().contains(needle.as_str()) || bare.to_lowercase().contains(needle.as_str()) {
                    rows.push(Row::Item {
                        label: format!("方块 · {label}"),
                        key: format!("blk.{name}"),
                        on: !cfg.block_off.contains(name.as_str()),
                    });
                }
            }
            for (id, _) in game.res.mob_types() {
                let label = mob_label(id);
                let bare = id.strip_prefix("minecraft:").unwrap_or(id.as_str());
                if label.to_lowercase().contains(needle.as_str()) || bare.to_lowercase().contains(needle.as_str()) {
                    rows.push(Row::Item {
                        label: format!("实体 · {label}"),
                        key: format!("mob.{id}"),
                        on: !cfg.mob_off.contains(id.as_str()),
                    });
                }
            }
            for (label, key, on) in other_items(cfg) {
                if label.contains(needle.as_str()) {
                    rows.push(Row::Item {
                        label: format!("实体 · {label}"),
                        key,
                        on,
                    });
                }
            }
            rows.sort_by(|a, b| item_label(a).cmp(item_label(b)));
            rows
        }
    }
}

struct Panel {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    list_y: f32,
    list_h: f32,
}

fn panel_for(w: f32, h: f32) -> Panel {
    let pw = PANEL_W.min((w - 20.0).max(120.0));
    let ph = (h - 40.0).min(420.0);
    let x = (w - pw) * 0.5;
    let y = (h - ph) * 0.5;
    Panel {
        x,
        y,
        w: pw,
        h: ph,
        list_y: y + TITLE_H + 4.0,
        list_h: ph - TITLE_H - 8.0,
    }
}

/// The rows' area: the search view puts its text box above them.
fn body_for(p: &Panel, view: View) -> (f32, f32) {
    if view == View::Search {
        (p.list_y + FIELD_H + 4.0, p.list_h - FIELD_H - 4.0)
    } else {
        (p.list_y, p.list_h)
    }
}

fn field_rect(p: &Panel) -> [f32; 4] {
    [p.x + 6.0, p.list_y, p.w - 62.0, FIELD_H]
}

/// The Clear button beside the search box.
fn clear_rect(p: &Panel) -> [f32; 4] {
    [p.x + p.w - 52.0, p.list_y, 44.0, FIELD_H]
}

/// The tabs at the top right of the title bar: (rect, view).
fn tab_rects(p: &Panel) -> [([f32; 4], View); 3] {
    let tw = 44.0;
    let th = TITLE_H - 4.0;
    let views = [View::Mobs, View::Blocks, View::Search];
    std::array::from_fn(|i| {
        (
            [p.x + p.w - (3 - i) as f32 * tw - 6.0, p.y + 3.0, tw, th],
            views[i],
        )
    })
}

fn hit(rect: [f32; 4], at: [f32; 2]) -> bool {
    at[0] >= rect[0]
        && at[0] <= rect[0] + rect[2]
        && at[1] >= rect[1]
        && at[1] <= rect[1] + rect[3]
}

fn in_our_screen(game: &Game<'_>, view: &NativeScreenView<'_>) -> bool {
    view.id == "mod" && game.native_mod_screen() == Some(ID)
}

/// (track x, track y, track h, thumb y, thumb h) of the scrollbar.
fn scrollbar_geom(
    p: &Panel,
    body_y: f32,
    body_h: f32,
    total: f32,
    scroll: f32,
) -> (f32, f32, f32, f32, f32) {
    let tx = p.x + p.w - 9.0;
    let ty = body_y;
    let th = body_h;
    let frac = if total > th { th / total } else { 1.0 };
    let thumb_h = (th * frac).max(18.0).min(th);
    let max = (total - th).max(0.0);
    let pos = if max > 0.0 {
        (scroll / max).clamp(0.0, 1.0) * (th - thumb_h)
    } else {
        0.0
    };
    (tx, ty, th, ty + pos, thumb_h)
}

fn clamp_scroll(st: &mut ScreenState, view_h: f32, total: f32) {
    let max = (total - view_h).max(0.0);
    st.scroll = st.scroll.clamp(0.0, max);
}

/// `text`, cut with `…` when wider than `max_w` GUI pixels: no row runs into its switch.
fn fit_text(game: &Game<'_>, text: &str, max_w: f32) -> String {
    if game.native_text_width(text) <= max_w {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let mut s: String = chars.iter().collect();
        s.push('…');
        if game.native_text_width(&s) <= max_w {
            return s;
        }
    }
    "…".to_owned()
}

pub fn screen_draw(game: &Game<'_>, batch: &mut HudBatch, view: &NativeScreenView<'_>) {
    if !in_our_screen(game, view) {
        return;
    }
    let (w, h) = (batch.width, batch.height);
    *SCREEN_SIZE.lock().unwrap_or_else(|e| e.into_inner()) = (w, h);
    let cfg = config(game);
    let mut slot = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = &mut *slot;
    let p = panel_for(w, h);
    let rows = cached_rows(game, &cfg, st.view, st.expanded, &st.query);
    let (body_y, body_h) = body_for(&p, st.view);
    let total = total_height(&rows);
    clamp_scroll(st, body_h, total);

    // Dim the world behind, then the panel.
    game.native_fill(batch, [0.0, 0.0, w, h], 0x6600_0000);
    game.native_fill(batch, [p.x, p.y, p.w, p.h], 0xE610_1010);
    game.native_fill(batch, [p.x, p.y, p.w, 1.0], 0xFF80_80FF);
    game.native_fill(batch, [p.x, p.y + p.h - 1.0, p.w, 1.0], 0xFF80_80FF);

    let title = match st.view {
        View::Mobs => "鹰眼 · 实体选择",
        View::Blocks => "鹰眼 · 方块选择",
        View::Search => "鹰眼 · 搜索",
    };
    let title = fit_text(game, title, p.w - 150.0);
    game.native_text(batch, &title, [p.x + 6.0, p.y + 5.0], 0xFFFF_FFFF, true);
    for (rect, v) in tab_rects(&p) {
        let active = st.view == v;
        game.native_fill(batch, rect, if active { 0xFF40_60C0 } else { 0x8030_3030 });
        let text = match v {
            View::Mobs => "实体",
            View::Blocks => "方块",
            View::Search => "搜索",
        };
        game.native_text(batch, text, [rect[0] + 7.0, rect[1] + 2.0], 0xFFFF_FFFF, true);
    }

    if st.view == View::Search {
        let f = field_rect(&p);
        game.native_fill(batch, f, 0xFF18_1818);
        game.native_fill(batch, [f[0], f[1], f[2], 1.0], 0xFF60_60A0);
        game.native_fill(batch, [f[0], f[1] + f[3] - 1.0, f[2], 1.0], 0xFF60_60A0);
        game.native_fill(batch, [f[0], f[1], 1.0, f[3]], 0xFF60_60A0);
        game.native_fill(batch, [f[0] + f[2] - 1.0, f[1], 1.0, f[3]], 0xFF60_60A0);
        if st.query.is_empty() {
            let hint = fit_text(game, "输入名称搜索方块或实体", f[2] - 8.0);
            game.native_text(batch, &hint, [f[0] + 4.0, f[1] + 3.0], 0xFF80_8080, true);
        } else {
            let shown = fit_text(game, &st.query, f[2] - 10.0);
            game.native_text(batch, &shown, [f[0] + 4.0, f[1] + 3.0], 0xFFFF_FFFF, true);
            if st.focus {
                let tw = game.native_text_width(&shown);
                game.native_fill(batch, [f[0] + 5.0 + tw, f[1] + 3.0, 1.0, 8.0], 0xFFFF_FFFF);
            }
        }
        let c = clear_rect(&p);
        game.native_fill(batch, c, if st.query.is_empty() { 0xFF18_1818 } else { 0xFF40_4040 });
        game.native_fill(batch, [c[0], c[1], c[2], 1.0], 0xFF60_60A0);
        game.native_fill(batch, [c[0], c[1] + c[3] - 1.0, c[2], 1.0], 0xFF60_60A0);
        game.native_fill(batch, [c[0], c[1], 1.0, c[3]], 0xFF60_60A0);
        game.native_fill(batch, [c[0] + c[2] - 1.0, c[1], 1.0, c[3]], 0xFF60_60A0);
        let clear = "清空";
        let cw = game.native_text_width(clear);
        game.native_text(
            batch,
            clear,
            [c[0] + (c[2] - cw) * 0.5, c[1] + 3.0],
            if st.query.is_empty() { 0xFF70_7070 } else { 0xFFFF_FFFF },
            true,
        );
    }

    let mouse = view.mouse;
    let mut y = body_y - st.scroll;
    for row in rows.iter() {
        let rh = row_height(row);
        if y + rh > body_y && y < body_y + body_h {
            match row {
                Row::Category {
                    class,
                    open,
                    all_on,
                } => {
                    let rect = [p.x + 2.0, y, p.w - 16.0, rh];
                    if hit(rect, mouse) {
                        game.native_fill(batch, rect, 0x30FF_FFFF);
                    }
                    let name = format!(
                        "{} {}",
                        if *open { "▾" } else { "▸" },
                        cat_label(st.view, *class)
                    );
                    let label = fit_text(game, &name, p.w - 48.0);
                    game.native_text(batch, &label, [p.x + 8.0, y + 2.0], 0xFFFF_FF80, true);
                    let bx = p.x + p.w - 22.0;
                    if *all_on {
                        game.native_fill(batch, [bx, y + 2.0, 8.0, 8.0], 0xFFFF_FF60);
                    } else {
                        game.native_fill(batch, [bx, y + 2.0, 8.0, 1.0], 0xFFFF_FF60);
                        game.native_fill(batch, [bx, y + 9.0, 8.0, 1.0], 0xFFFF_FF60);
                        game.native_fill(batch, [bx, y + 2.0, 1.0, 8.0], 0xFFFF_FF60);
                        game.native_fill(batch, [bx + 7.0, y + 2.0, 1.0, 8.0], 0xFFFF_FF60);
                    }
                }
                Row::Item { label, on, .. } => {
                    let rect = [p.x + 2.0, y, p.w - 16.0, rh];
                    if hit(rect, mouse) {
                        game.native_fill(batch, rect, 0x30FF_FFFF);
                    }
                    let label = fit_text(game, label, p.w - 46.0);
                    game.native_text(batch, &label, [p.x + 8.0, y + 2.0], 0xFFFF_FFFF, true);
                    let bx = p.x + p.w - 22.0;
                    if *on {
                        game.native_fill(batch, [bx, y + 2.0, 8.0, 8.0], 0xFF40_C040);
                    } else {
                        game.native_fill(batch, [bx, y + 2.0, 8.0, 1.0], 0xFFA0_A0A0);
                        game.native_fill(batch, [bx, y + 9.0, 8.0, 1.0], 0xFFA0_A0A0);
                        game.native_fill(batch, [bx, y + 2.0, 1.0, 8.0], 0xFFA0_A0A0);
                        game.native_fill(batch, [bx + 7.0, y + 2.0, 1.0, 8.0], 0xFFA0_A0A0);
                    }
                }
            }
        }
        y += rh;
    }

    // The scrollbar: track and thumb.
    let (tx, ty, th, thumb_y, thumb_h) = scrollbar_geom(&p, body_y, body_h, total, st.scroll);
    game.native_fill(batch, [tx, ty, 4.0, th], 0x6040_4040);
    game.native_fill(batch, [tx, thumb_y, 4.0, thumb_h], 0xFFB0_B0B0);

    let hint = match st.view {
        View::Search => "点输入框打字 · 搜到后点一行开关 · 点标签换页 · Esc 关闭",
        _ => "点类别展开/收起 · 黄色框整类开关 · 点标签换页 · Esc 关闭",
    };
    let hint = fit_text(game, hint, w - 12.0);
    game.native_text(batch, &hint, [p.x + 6.0, p.y + p.h + 4.0], 0xFFC0_C0C0, true);
}

enum Act {
    Toggle(String, bool),
    Section(ListKind, usize),
    Fold(usize),
}

pub fn screen_pressed(game: &Game<'_>, view: &NativeScreenView<'_>, button: i32) {
    if button != 0 || !in_our_screen(game, view) {
        return;
    }
    let (w, h) = *SCREEN_SIZE.lock().unwrap_or_else(|e| e.into_inner());
    if w <= 0.0 {
        return;
    }
    let cfg = config(game);
    let p = panel_for(w, h);
    let mouse = view.mouse;
    for (rect, v) in tab_rects(&p) {
        if hit(rect, mouse) {
            let mut st = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.view = v;
            st.scroll = 0.0;
            st.focus = v == View::Search;
            SEARCH_TYPING.store(st.focus, Ordering::Relaxed);
            return;
        }
    }
    let mut slot = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = &mut *slot;
    if st.view == View::Search && hit(field_rect(&p), mouse) {
        if !st.focus {
            st.focus = true;
            SEARCH_TYPING.store(true, Ordering::Relaxed);
        }
        return;
    }
    if st.view == View::Search && hit(clear_rect(&p), mouse) {
        st.query.clear();
        st.scroll = 0.0;
        return;
    }
    let (body_y, body_h) = body_for(&p, st.view);
    let rows = cached_rows(game, &cfg, st.view, st.expanded, &st.query);
    let total = total_height(&rows);
    clamp_scroll(st, body_h, total);
    let (tx, ty, th, thumb_y, thumb_h) = scrollbar_geom(&p, body_y, body_h, total, st.scroll);
    if mouse[0] >= tx - 4.0 && mouse[0] <= tx + 8.0 && mouse[1] >= ty && mouse[1] <= ty + th {
        if mouse[1] >= thumb_y && mouse[1] <= thumb_y + thumb_h {
            st.drag = Some(mouse[1] - thumb_y);
        }
        return;
    }
    let mut y = body_y - st.scroll;
    let mut clicked: Option<(usize, f32)> = None;
    for (idx, row) in rows.iter().enumerate() {
        let rh = row_height(row);
        if y + rh > body_y
            && y < body_y + body_h
            && mouse[0] >= p.x
            && mouse[0] <= p.x + p.w
            && mouse[1] >= y
            && mouse[1] < y + rh
        {
            clicked = Some((idx, y));
        }
        y += rh;
    }
    let mut act: Option<Act> = None;
    if let Some((idx, row_y)) = clicked {
        match &rows[idx] {
            Row::Item { key, on, .. } => act = Some(Act::Toggle(key.clone(), !*on)),
            Row::Category { class, .. } => {
                // The box at the right is the category's own switch; the
                // rest of the row folds it open or shut.
                let bx = p.x + p.w - 22.0;
                if mouse[0] >= bx - 2.0
                    && mouse[0] <= bx + 10.0
                    && mouse[1] >= row_y + 2.0
                    && mouse[1] <= row_y + 10.0
                {
                    let list = if st.view == View::Mobs {
                        ListKind::Mobs
                    } else {
                        ListKind::Blocks
                    };
                    act = Some(Act::Section(list, *class));
                } else {
                    act = Some(Act::Fold(*class));
                }
            }
        }
    }
    drop(slot);
    match act {
        Some(Act::Toggle(key, on)) => put(game, &key, on),
        Some(Act::Section(list, class)) => {
            let groups = type_items(game, &cfg, list);
            if let Some(items) = groups.get(class) {
                // The category's switch: all on when any is off, else all off.
                let all_on = items.iter().all(|(_, _, on)| *on);
                for (_, key, _) in items {
                    put(game, key, !all_on);
                }
            }
        }
        Some(Act::Fold(class)) => {
            let mut st = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
            let bit = 1u32 << class;
            if st.expanded & bit != 0 {
                st.expanded &= !bit;
            } else {
                st.expanded |= bit;
            }
        }
        None => {}
    }
}

pub fn screen_released(game: &Game<'_>, view: &NativeScreenView<'_>, button: i32) {
    if button != 0 || !in_our_screen(game, view) {
        return;
    }
    let mut st = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.drag = None;
}

pub fn screen_dragged(
    game: &Game<'_>,
    view: &NativeScreenView<'_>,
    button: i32,
    delta: [f32; 2],
) {
    if button != 0 || !in_our_screen(game, view) {
        return;
    }
    let (w, h) = *SCREEN_SIZE.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = config(game);
    let mut slot = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = &mut *slot;
    let Some(grab) = st.drag else {
        // Dragging elsewhere scrolls the list like a touch screen.
        st.scroll -= delta[1] * 2.0;
        return;
    };
    let p = panel_for(w, h);
    let (body_y, body_h) = body_for(&p, st.view);
    let rows = cached_rows(game, &cfg, st.view, st.expanded, &st.query);
    let total = total_height(&rows);
    let (_tx, _ty, th, _thumb_y, thumb_h) = scrollbar_geom(&p, body_y, body_h, total, st.scroll);
    let travel = (th - thumb_h).max(1.0);
    let f = ((view.mouse[1] - grab - body_y) / travel).clamp(0.0, 1.0);
    st.scroll = f * (total - body_h).max(0.0);
}

pub fn screen_scrolled(game: &Game<'_>, view: &NativeScreenView<'_>, scroll: [f64; 2]) {
    if !in_our_screen(game, view) {
        return;
    }
    let mut st = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.scroll -= scroll[1] as f32 * ROW_H * 3.0;
}

/// Whether the search box has the keyboard: the game opens the input method
/// while this is true (`text_field_focused`).
pub fn typing() -> bool {
    SEARCH_TYPING.load(Ordering::Relaxed)
}

/// A typed character: goes into the search box while it has the focus.
pub fn screen_char(game: &Game<'_>, view: &NativeScreenView<'_>, c: char) {
    if !in_our_screen(game, view) {
        return;
    }
    let mut st = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if st.view != View::Search || !st.focus || c.is_control() {
        return;
    }
    if st.query.chars().count() < SEARCH_MAX {
        st.query.push(c);
        st.scroll = 0.0;
    }
}

/// A key: backspace edits the search box, Enter puts the keyboard away. Both
/// are consumed; Escape and the rest stay the game's (it closes the screen).
pub fn screen_key(
    game: &Game<'_>,
    view: &NativeScreenView<'_>,
    key: &str,
    _repeat: bool,
    canceled: &mut bool,
) {
    if !in_our_screen(game, view) {
        return;
    }
    let mut st = SCREEN_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if st.view != View::Search || !st.focus {
        return;
    }
    match key {
        "key.keyboard.backspace" => {
            st.query.pop();
            st.scroll = 0.0;
            *canceled = true;
        }
        "key.keyboard.enter" | "key.keyboard.keypad.enter" => {
            st.focus = false;
            SEARCH_TYPING.store(false, Ordering::Relaxed);
            *canceled = true;
        }
        _ => {}
    }
}
