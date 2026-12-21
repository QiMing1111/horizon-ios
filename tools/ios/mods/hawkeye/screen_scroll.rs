fn hawkeye_screen_scroll(
    game: &crate::game::Game<'_>,
    view: &horizon_client::mod_api::NativeScreenView<'_>,
    scroll: [f64; 2],
) {
    crate::game::hawkeye::screen_scrolled(game, view, scroll);
}
