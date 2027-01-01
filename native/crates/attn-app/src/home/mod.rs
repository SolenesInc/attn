pub(crate) mod pull_requests;

use rune::Tx;

use crate::{Action, State};

pub(crate) fn go(state: &mut State, following: bool, tx: &mut Tx) {
    let Some(home) = state.facts.home_desktop().map(|d| d.id.clone()) else {
        return;
    };
    crate::dispatch::dispatch(state, Action::GoToDesktop { desktop: home }, tx);
    state.window.leave_for_home(following);
}

pub(crate) fn shown(state: &State) -> bool {
    state.facts.current_desktop().is_some_and(|d| d.is_home())
}

fn module_screen(leaf: &attn_client::layout::Leaf) -> Option<(String, String)> {
    let (kind, params) = leaf.tile()?;
    if kind != crate::module::KIND {
        return None;
    }
    let parsed = serde_json::from_str::<serde_json::Value>(params).ok()?;
    let named = |field: &str| Some(parsed.get(field)?.as_str()?.to_owned());
    Some((named("module")?, named("screen")?))
}

pub(crate) fn is_about_module(leaf: &attn_client::layout::Leaf) -> bool {
    module_screen(leaf)
        .is_some_and(|(module, screen)| (module.as_str(), screen.as_str()) == ("about", "attn"))
}

pub(crate) fn is_home_module(leaf: &attn_client::layout::Leaf) -> bool {
    module_screen(leaf).is_some_and(|(module, screen)| {
        matches!(
            (module.as_str(), screen.as_str()),
            ("about", "attn") | ("sessions", "home") | ("pull-requests", "pull-requests")
        )
    })
}

pub(crate) fn shows_sessions(desktop: Option<&attn_client::Desktop>) -> bool {
    desktop.is_some_and(|desktop| {
        desktop
            .leaves()
            .into_iter()
            .filter_map(module_screen)
            .any(|(module, screen)| (module.as_str(), screen.as_str()) == ("sessions", "home"))
    })
}
