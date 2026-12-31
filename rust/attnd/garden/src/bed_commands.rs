//! The `attn seed bed` and `attn seed pulse` commands.

use std::sync::Arc;

use attn_foundation::command::{
    CODE_BED_AND_CLEAR, CODE_NEEDS_BED, CODE_NEEDS_PULSE, CODE_NOTE_AND_CLEAR,
    CODE_NOTHING_TO_CHANGE, CODE_REPOS_AND_CLEAR, CODE_TEXT_AND_CLEAR, Caller, SeedBedAddArgs,
    SeedBedAssignArgs, SeedBedLsArgs, SeedBedRmArgs, SeedBedSetArgs, SeedPulseArgs, Then, refuse,
};
use attn_rt::CancelCtx;

use crate::beds::BedPatch;
use crate::commands::Answer;
use crate::error::failure;
use crate::places::Asker;
use crate::prelude::*;
use attnd_base::garden::scope::Scope;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

fn asker(caller: &Caller, origin: String) -> Asker {
    Asker {
        session: caller.session.clone(),
        directory: caller.directory.clone(),
        origin,
    }
}

#[methods]
impl Daemon {
    pub async fn seed_bed_ls_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: SeedBedLsArgs,
    ) -> Answer {
        let scope = self.command_scope(&caller, Scope::default()).await?;
        let listed = self.list_beds(scope.profile.as_str()).await;
        Then::answer(&listed.map_err(failure("bed ls"))?)
    }

    pub async fn seed_bed_add_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedBedAddArgs,
    ) -> Answer {
        let scope = self.command_scope(&caller, Scope::default()).await?;
        let asker = asker(&caller, self.origin_host(&ctx));
        let adding = self.add_bed(
            &asker,
            scope.profile.as_str(),
            &args.name,
            &args.note,
            &args.repos,
        );
        Then::answer(&adding.await.map_err(failure("bed add"))?)
    }

    pub async fn seed_bed_set_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedBedSetArgs,
    ) -> Answer {
        let has_note = !args.note.trim().is_empty();
        if args.clear_note && has_note {
            let text = "pass {note} or {clear_note}, not both";
            return Err(refuse(CODE_NOTE_AND_CLEAR, text).into());
        }
        if args.clear_repos && !args.repos.is_empty() {
            let text = "pass {repos} or {clear_repos}, not both";
            return Err(refuse(CODE_REPOS_AND_CLEAR, text).into());
        }
        let patch = BedPatch {
            name: Some(args.name).filter(|name| !name.trim().is_empty()),
            note: match args.clear_note {
                true => Some(String::new()),
                false => has_note.then_some(args.note),
            },
            repos: Some(args.repos).filter(|repos| args.clear_repos || !repos.is_empty()),
        };
        if patch.name.is_none() && patch.note.is_none() && patch.repos.is_none() {
            let text =
                "pass at least one of {name}, {note}, {clear_note}, {repos} or {clear_repos}";
            return Err(refuse(CODE_NOTHING_TO_CHANGE, text).into());
        }
        let scope = self.command_scope(&caller, Scope::default()).await?;
        let asker = asker(&caller, self.origin_host(&ctx));
        let setting = self.set_bed(&asker, scope.profile.as_str(), &args.bed, patch);
        Then::answer(&setting.await.map_err(failure("bed set"))?)
    }

    pub async fn seed_bed_rm_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedBedRmArgs,
    ) -> Answer {
        let scope = self.command_scope(&caller, Scope::default()).await?;
        let removed = self.remove_bed(scope.profile.as_str(), &args.bed).await;
        Then::answer(&removed.map_err(failure("bed rm"))?)
    }

    pub async fn seed_bed_assign_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedBedAssignArgs,
    ) -> Answer {
        let bed = args.bed.trim();
        if !bed.is_empty() && args.clear {
            return Err(refuse(CODE_BED_AND_CLEAR, "pass a bed or {clear}, not both").into());
        }
        if bed.is_empty() && !args.clear {
            return Err(refuse(CODE_NEEDS_BED, "pass an existing bed or {clear}").into());
        }
        let asked = Scope {
            seed: args.seed,
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let by = self.caller_actor(&caller).await;
        let bed = (!args.clear).then_some(bed);
        let assigning = self.assign_bed(
            scope.profile.as_str(),
            &scope.seed,
            bed,
            by.as_ref(),
            &caller.session,
        );
        Then::answer(&assigning.await.map_err(failure("bed assign"))?)
    }

    pub async fn seed_pulse_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedPulseArgs,
    ) -> Answer {
        let pulse = args.pulse.trim();
        if !pulse.is_empty() && args.clear {
            return Err(refuse(CODE_TEXT_AND_CLEAR, "pass {pulse} or {clear}, not both").into());
        }
        if pulse.is_empty() && !args.clear {
            let text = "pass a one-line status in {pulse}, or {clear}";
            return Err(refuse(CODE_NEEDS_PULSE, text).into());
        }
        let asked = Scope {
            seed: args.seed,
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let by = self.caller_actor(&caller).await;
        let text = (!args.clear).then_some(&args.pulse[..]);
        let setting = self.set_pulse(&scope.seed, text, by.as_ref(), &caller.session);
        Then::answer(&setting.await.map_err(failure("pulse"))?)
    }
}
