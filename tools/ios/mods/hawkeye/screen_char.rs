fn hawkeye_screen_char(
    game: &crate::game::Game<'_>,
    view: &horizon_client::mod_api::NativeScreenView<'_>,
    c: char,
) {
    crate::game::hawkeye::screen_char(game, view, c);
}
