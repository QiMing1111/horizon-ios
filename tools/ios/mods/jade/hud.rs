fn jade_hud(
    game: &crate::game::Game<'_>,
    layer: &str,
    batch: &mut horizon_client::hud::HudBatch,
) {
    if layer == "minecraft:crosshair" {
        crate::game::jade::draw(game, batch);
    }
}
