fn hawkeye_screen_press(
    game: &crate::game::Game<'_>,
    view: &horizon_client::mod_api::NativeScreenView<'_>,
    button: i32,
) {
    crate::game::hawkeye::screen_pressed(game, view, button);
}
