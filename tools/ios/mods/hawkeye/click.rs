fn hawkeye_click(game: &mut crate::game::Game<'_>, mod_id: &str, button: usize) {
    use crate::game::hawkeye as hk;
    if mod_id != hk::ID {
        return;
    }
    hk::click(game, button);
}
