// Jade-like target information (entity) for Horizon.

use crate::game::Game;
use horizon_client::hud::HudBatch;
use horizon_client::mobs::Mob;

pub const ID: &str = "jade";
pub const NAME: &str = "玉";
pub const VERSION: &str = "0.1.0";
pub const DESCRIPTION: &str = "准星指向生物时显示生命、护甲、速度等简短信息。";

const WHITE: u32 = 0xFFFF_FFFF;
const RED: u32 = 0xFFFF_6060;
const GREY: u32 = 0xFFB0_B0B0;
const GOLD: u32 = 0xFFFF_D080;
const GREEN: u32 = 0xFF80_FF80;

fn is_equine(id: &str) -> bool {
    matches!(
        id.strip_prefix("minecraft:").unwrap_or(id),
        "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse"
    )
}

fn is_chicken(id: &str) -> bool {
    id.strip_prefix("minecraft:").unwrap_or(id) == "chicken"
}

/// Minecraft's horse jump height formula for the jump-strength attribute.
fn jump_height(strength: f64) -> f64 {
    let x = strength;
    -0.1817584952 * x * x * x + 3.689713992 * x * x + 2.128599134 * x - 0.343930367
}

fn mob_name(m: &Mob) -> String {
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

fn target_mob(game: &Game<'_>) -> Option<&Mob> {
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

/// Draws the small target panel above the crosshair. The box is sized from the
/// widest line, so no text can leave it.
pub fn draw(game: &Game<'_>, batch: &mut HudBatch) {
    if !game.native_on(ID) {
        return;
    }
    let Some(mob) = target_mob(game) else {
        return;
    };
    if mob.removed || mob.death_time > 0 {
        return;
    }

    let mut rows: Vec<(String, u32)> = Vec::new();
    rows.push((mob_name(mob), WHITE));

    let max_health = f64::from(mob.attrs.max_health.max(1.0));
    let health = f64::from(mob.health.clamp(0.0, max_health as f32));
    rows.push((format!("生命: {:.0}/{:.0}", health, max_health), RED));

    let armor = mob.worn_armor().0;
    if armor > 0.0 {
        rows.push((format!("护甲: {:.0}", armor), GREY));
    }
    if mob.absorption > 0.0 {
        rows.push((format!("吸收: {:.0}", mob.absorption), GOLD));
    }

    if is_equine(&mob.kind.id) {
        rows.push((format!("速度: {:.2}", mob.movement_speed() * 43.17), GOLD));
        rows.push((format!("跳跃高度: {:.2}", jump_height(mob.attrs.jump_strength).max(0.0)), GOLD));
    }
    if is_chicken(&mob.kind.id) {
        rows.push((format!("产蛋冷却: {:.0}秒", mob.extra.egg_time.max(0) as f32 / 20.0), GOLD));
    }
    for (id, ticks, amplifier) in &mob.extra.effects {
        let seconds = (*ticks).max(0) / 20;
        let level = if *amplifier > 0 {
            format!(" {}", *amplifier + 1)
        } else {
            String::new()
        };
        rows.push((
            format!("{}{} ({:02}:{:02})", effect_name(id), level, seconds / 60, seconds % 60),
            GREEN,
        ));
    }

    let mut text_width = 0.0f32;
    for (line, _) in &rows {
        text_width = text_width.max(game.native_text_width(line));
    }
    let pad = 4.0f32;
    let line_height = 9.0f32;
    let panel_width = text_width + pad * 2.0;
    let panel_height = rows.len() as f32 * line_height + pad * 2.0;
    let x = ((batch.width - panel_width) * 0.5).max(2.0);
    let y = 6.0f32;

    game.native_fill(batch, [x, y, panel_width, panel_height], 0x9000_0000);
    let border = 0xFF3A3A50u32;
    game.native_fill(batch, [x, y, panel_width, 1.0], border);
    game.native_fill(batch, [x, y + panel_height - 1.0, panel_width, 1.0], border);
    game.native_fill(batch, [x, y, 1.0, panel_height], border);
    game.native_fill(batch, [x + panel_width - 1.0, y, 1.0, panel_height], border);

    for (i, (line, colour)) in rows.iter().enumerate() {
        game.native_text(
            batch,
            line,
            [x + pad, y + pad + i as f32 * line_height],
            *colour,
            true,
        );
    }
}
