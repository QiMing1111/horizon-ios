fn hawkeye_screen_key(
    game: &crate::game::Game<'_>,
    view: &horizon_client::mod_api::NativeScreenView<'_>,
    key: &str,
    repeat: bool,
    canceled: &mut bool,
) {
    crate::game::hawkeye::screen_key(game, view, key, repeat, canceled);
}
