fn hawkeye_screen_release(
    game: &crate::game::Game<'_>,
    view: &horizon_client::mod_api::NativeScreenView<'_>,
    button: i32,
) {
    crate::game::hawkeye::screen_released(game, view, button);
}
