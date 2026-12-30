//! What `attnd registered-features` prints, for `tests/features.rs`. Only a debug build has it.

use std::collections::BTreeMap;
use std::sync::Weak;

use attn_foundation::setting;

use attnd_daemon::features::FeaturesMethods as _;
use attnd_daemon::features::registered::{Registered, Written};
use attnd_daemon::steps;

pub fn answer(question: &str) -> Result<String, serde_json::Error> {
    let written: BTreeMap<String, Written> = serde_json::from_str(question)?;
    let mut features = super::all();
    let commands = &features.commands;
    let machine_commands: Vec<_> = commands.parts().collect();
    let reread = written
        .into_iter()
        .filter(|(cmd, _)| machine_commands.contains(&cmd.as_str()))
        .map(|(cmd, Written { call, answer })| {
            let pairs = call.iter().zip(&answer);
            let again = pairs.map(|(call, answer)| {
                commands
                    .reread_part(&cmd, &call.to_string(), &answer.to_string())
                    .map_err(|err| err.to_string())
            });
            let again = again.collect();
            (cmd, again)
        })
        .collect();
    let steps = steps::all().map(|step| (format!("{step:?}"), features.steps.contains_key(&step)));
    let steps = steps.collect();
    let checked = setting::all().filter(|setting| setting.kind == setting::Kind::Checked);
    let checked_settings = checked.map(|setting| {
        let has_check = features.setting_checks.contains_key(&*setting.key);
        (setting.to_string(), has_check)
    });
    let checked_settings = checked_settings.collect();
    let legacy_catalog_commands = features.legacy_catalog_commands.iter().copied().collect();
    serde_json::to_string(&Registered {
        machine_commands,
        reread,
        steps,
        checked_settings,
        catalog_problems: features.layer(&Weak::new()).err(),
        legacy_catalog_commands,
    })
}
