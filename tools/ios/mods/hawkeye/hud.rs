fn hawkeye_hud(
    game: &crate::game::Game<'_>,
    layer: &str,
    batch: &mut horizon_client::hud::HudBatch,
) {
    if layer == "minecraft:player_health" {
        crate::game::hawkeye::draw(game, batch);
    }
}
