fn hawkeye_screen_drag(
    game: &crate::game::Game<'_>,
    view: &horizon_client::mod_api::NativeScreenView<'_>,
    button: i32,
    delta: [f32; 2],
) {
    crate::game::hawkeye::screen_dragged(game, view, button, delta);
}
