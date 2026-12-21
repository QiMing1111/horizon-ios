fn hawkeye_settings(game: &mut crate::game::Game<'_>, mod_id: &str, buttons: &mut Vec<String>) {
    use crate::game::hawkeye as hk;
    if mod_id != hk::ID {
        return;
    }
    buttons.extend(hk::settings(game));
}
