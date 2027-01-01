//! The migrations that SQL cannot express, one for each internal/store/migration_*.go.

use super::{Body, Migration};

pub(super) const WRITTEN_IN_CODE: &[Migration] = &[
    Migration {
        version: 1791667794877795,
        desc: "remove crew restart",
        body: Body::Code(super::migration_1791667794877795_remove_crew_restart::apply),
    },
    Migration {
        version: 1791676859283008,
        desc: "remove outposts",
        body: Body::Code(super::migration_1791676859283008_remove_outposts::apply),
    },
    Migration {
        version: 1792096233604386,
        desc: "crew member file names",
        body: Body::Code(super::migration_1792096233604386_crew_member_file_names::apply),
    },
    Migration {
        version: 1792371295625260,
        desc: "split session labels",
        body: Body::Code(super::migration_1792371295625260_split_session_labels::apply),
    },
    Migration {
        version: 1792435339090792,
        desc: "per source session cost",
        body: Body::Code(super::migration_1792435339090792_per_source_session_cost::apply),
    },
    Migration {
        version: 1793388869817139,
        desc: "answer entry kind",
        body: Body::Code(super::migration_1793388869817139_answer_entry_kind::apply),
    },
    Migration {
        version: 1793408289794144,
        desc: "crew members",
        body: Body::Logged(super::migration_1793408289794144_crew_members::apply),
    },
    Migration {
        version: 1793418267734801,
        desc: "garden parties",
        body: Body::Code(super::migration_1793418267734801_garden_parties::apply),
    },
    Migration {
        version: 1793534250941634,
        desc: "fold role stopping points",
        body: Body::Code(super::migration_1793534250941634_fold_role_stopping_points::apply),
    },
    Migration {
        version: 1793536610325282,
        desc: "fold pending delegation stopping points",
        body: Body::Code(super::migration_1793536610325282_fold_pending_delegation_stopping_points::apply),
    },
    Migration {
        version: 1793553319459747,
        desc: "drop codex cost observations",
        body: Body::Code(super::migration_1793553319459747_drop_codex_cost_observations::apply),
    },
    Migration {
        version: 1793572036186130,
        desc: "name paused seeds parked",
        body: Body::Code(super::migration_1793572036186130_name_paused_seeds_parked::apply),
    },
    Migration {
        version: 1793603673200737,
        desc: "index parked seeds",
        body: Body::Code(super::migration_1793603673200737_index_parked_seeds::apply),
    },
    Migration {
        version: 1793828999085389,
        desc: "move seed reminders out of seed documents",
        body: Body::Code(super::migration_1793828999085389_move_seed_reminders_out_of_seed_documents::apply),
    },
    Migration {
        version: 1794152733866139,
        desc: "move seed bodies out of seed documents",
        body: Body::Code(super::migration_1794152733866139_move_seed_bodies_out_of_seed_documents::apply),
    },
    Migration {
        version: 1795338125260106,
        desc: "name the harness stored crew and the advisor run",
        body: Body::Code(super::migration_1795338125260106_name_the_harness_stored_crew_and_the_advisor_run::apply),
    },
    Migration {
        version: 1795345861187375,
        desc: "backfill codex adapter terminals",
        body: Body::Code(super::migration_1795345861187375_backfill_codex_adapter_terminals::apply),
    },
    Migration {
        version: 1795348015053781,
        desc: "name the harness new sessions ran on",
        body: Body::Sql(super::migration_1795348015053781_name_the_harness_new_sessions_ran_on::SQL),
    },
    Migration {
        version: 1795434433082663,
        desc: "name models by their catalog id",
        body: Body::Code(super::migration_1795434433082663_name_models_by_their_catalog_id::apply),
    },
    Migration {
        version: 1795466678307445,
        desc: "backfill dispatch machine",
        body: Body::Code(super::migration_1795466678307445_backfill_dispatch_machine::apply),
    },
    Migration {
        version: 1795485089532374,
        desc: "backfill seed automation id",
        body: Body::Code(super::migration_1795485089532374_backfill_seed_automation_id::apply),
    },
    Migration {
        version: 1795743017234424,
        desc: "machine ids in stored data",
        body: Body::Code(super::migration_1795743017234424_machine_ids_in_stored_data::apply),
    },
    Migration {
        version: 1795791471971587,
        desc: "self machine takes the hostname",
        body: Body::Logged(super::migration_1795791471971587_self_machine_takes_the_hostname::apply),
    },
    Migration {
        version: 1795810551524491,
        desc: "notebook folders keep their copy name",
        body: Body::Code(super::migration_1795810551524491_notebook_folders_keep_their_copy_name::apply),
    },
    Migration {
        version: 1795819946755585,
        desc: "home desktop",
        body: Body::Code(super::migration_1795819946755585_home_desktop::apply),
    },
    Migration {
        version: 1795955813372625,
        desc: "seed waits",
        body: Body::Code(super::migration_1795955813372625_seed_waits::apply),
    },
    Migration {
        version: 1796389275955653,
        desc: "backfill join queue",
        body: Body::Code(super::migration_1796389275955653_backfill_join_queue::apply),
    },
    Migration {
        version: 1796682782768354,
        desc: "seed file rename",
        body: Body::Code(super::migration_1796682782768354_seed_file_rename::apply),
    },
    Migration {
        version: 1796690550440126,
        desc: "file activity profile id",
        body: Body::Code(super::migration_1796690550440126_file_activity_profile_id::apply),
    },
    Migration {
        version: 1797820455296654,
        desc: "align outpost self machine id from copied sessions",
        body: Body::Code(super::migration_1797820455296654_align_outpost_self_machine_id_from_copied_sessions::apply),
    },
    Migration {
        version: 1797823533331608,
        desc: "recent locations profile id",
        body: Body::Code(super::migration_1797823533331608_recent_locations_profile_id::apply),
    },
    Migration {
        version: 1797838018224678,
        desc: "split home machine mirror storage",
        body: Body::Code(super::migration_1797838018224678_split_home_machine_mirror_storage::apply),
    },
    Migration {
        version: 1797979572636696,
        desc: "view tiles leave desktops",
        body: Body::Code(super::migration_1797979572636696_view_tiles_leave_desktops::apply),
    },
    Migration {
        version: 1797985168201440,
        desc: "drop stored views",
        body: Body::Logged(super::migration_1797985168201440_drop_stored_views::apply),
    },
    Migration {
        version: 1798072600544583,
        desc: "drafts hold ask answers and annotations",
        body: Body::Logged(super::migration_1798072600544583_drafts_hold_ask_answers_and_annotations::apply),
    },
    Migration {
        version: 1798473130733771,
        desc: "exact model names",
        body: Body::Code(super::migration_1798473130733771_exact_model_names::apply),
    },
    Migration {
        version: 1798680000262946,
        desc: "session runtime standing verdict and proposal",
        body: Body::Code(
            super::migration_1798680000262946_session_runtime_standing_verdict_and_proposal::apply,
        ),
    },
    Migration {
        version: 1798760292110343,
        desc: "retire modules enabled setting",
        body: Body::Code(super::migration_1798760292110343_retire_modules_enabled_setting::apply),
    },
];
