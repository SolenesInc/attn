use attn_foundation::command::{Then, VentArgs, VentWithdrawArgs};

use crate::prelude::*;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("vent", |d, _, caller, args: VentArgs| async move {
        let vent = d.vent(&caller.session, &args.about, &args.text).await?;
        Then::answer(&vent)
    });
    f.catalog_legacy(
        "vent withdraw",
        |d, _, caller, args: VentWithdrawArgs| async move {
            let withdrawn = d.withdraw_vent(&caller.session, &args.vent).await?;
            Then::answer(&withdrawn)
        },
    );
}
