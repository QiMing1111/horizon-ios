fn hawkeye_listed(mods: &mut Vec<crate::game::native_hooks::NativeMod>) {
    use crate::game::hawkeye as hk;
    mods.push(crate::game::native_hooks::NativeMod {
        id: hk::ID.into(),
        title: format!("{} {}", hk::NAME, hk::VERSION),
        description: hk::DESCRIPTION.into(),
        keys: Vec::new(),
    });
}
