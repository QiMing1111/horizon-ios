fn hawkeye_hud(
    game: &crate::game::Game<'_>,
    layer: &str,
    batch: &mut horizon_client::hud::HudBatch,
) {
    // The first HUD layer: draw under the crosshair, hotbar and health.
    if layer == "minecraft:crosshair" {
        crate::game::hawkeye::draw(game, batch);
    }
}
