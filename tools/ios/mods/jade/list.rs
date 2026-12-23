fn jade_listed(mods: &mut Vec<crate::game::native_hooks::NativeMod>) {
    use crate::game::jade as jd;
    mods.push(crate::game::native_hooks::NativeMod {
        id: jd::ID.into(),
        title: format!("{} {}", jd::NAME, jd::VERSION),
        description: jd::DESCRIPTION.into(),
        keys: Vec::new(),
    });
}
