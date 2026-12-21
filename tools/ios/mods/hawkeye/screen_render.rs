fn hawkeye_screen_render(
    game: &crate::game::Game<'_>,
    batch: &mut horizon_client::hud::HudBatch,
    view: &horizon_client::mod_api::NativeScreenView<'_>,
) {
    crate::game::hawkeye::screen_draw(game, batch, view);
}
