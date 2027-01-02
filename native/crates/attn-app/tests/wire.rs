#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod wire {
    pub(crate) fn mac() -> bool {
        attn_testkit::mac()
    }

    pub(crate) fn this_machine() -> &'static str {
        if mac() { "this Mac" } else { "this machine" }
    }

    pub(crate) fn this_machine_title() -> &'static str {
        if mac() { "This Mac" } else { "This machine" }
    }

    /// The words the window draws inside the element keyed `key`, in tree order, whether or
    /// not the accessibility tree holds them; `None` when nothing is keyed so.
    pub(crate) fn drawn_words(world: &attn_testkit::World, key: &str) -> Option<String> {
        drawn_words_in(world.runtime(), key)
    }

    /// `drawn_words` of the window that `runtime` draws.
    pub(crate) fn drawn_words_in(
        runtime: &rune::Runtime<attn_app::State>,
        key: &str,
    ) -> Option<String> {
        let all = runtime.elements();
        let outer = all.iter().find(|e| e.key.as_deref() == Some(key))?;
        let inside = |e: &rune::ElementInfo| {
            std::iter::successors(Some(e), |e| e.parent.map(|p| &all[p]))
                .any(|a| a.path == outer.path)
        };
        Some(
            all.iter()
                .filter(|e| inside(e))
                .filter_map(|e| e.text.clone())
                .collect::<Vec<_>>()
                .join(" "),
        )
    }

    /// Asserts that the element keyed `key`, mounted by the recorded cause, is opaque and
    /// unclipped on the first frame it is drawn: a refusal the person caused is seen at once.
    pub(crate) fn whole_on_its_first_frame(rec: &rune::motion_gate::Recording, key: &str) {
        let suffix = format!("/{key}");
        let track = rec
            .tracks
            .iter()
            .find(|t| t.path.ends_with(&suffix))
            .unwrap_or_else(|| panic!("{key} is never drawn"));
        let (frame, first) = &track.frames[0];
        assert!(
            first.op > 0.99 && first.rect[3] > 0.0 && (first.vis[3] - first.rect[3]).abs() < 0.5,
            "{key} on its first frame ({frame}): opacity {}, {} of its {} points show",
            first.op,
            first.vis[3],
            first.rect[3]
        );
    }

    mod app_actions;
    mod artifact_tile;
    mod artifacts;
    mod ask_drafts;
    mod ask_files;
    mod ask_links;
    mod ask_parts;
    mod ask_screens;
    mod ask_terminals;
    mod asks;
    mod audio;
    mod automation;
    mod automations;
    mod block_width;
    mod bot_change_cards;
    mod bot_exchange_line;
    mod bot_memory;
    mod bot_question_header;
    mod bot_routines;
    mod bot_skills;
    mod bot_workers_line;
    mod bot_workers_tab;
    mod bots;
    mod bots_outside_their_list;
    mod browser;
    mod browser_engine;
    mod browser_find;
    mod browser_suggestions;
    mod callouts;
    mod chat;
    mod chat_approval;
    mod chat_attn;
    mod chat_cards;
    mod chat_drafts;
    mod chat_failure;
    mod chat_keyboard;
    mod chat_permission;
    mod chat_pictures;
    mod chat_programs;
    mod chat_sign_in;
    mod chat_tile;
    mod chat_tree;
    mod chief;
    mod chrome_import;
    mod chromium_key;
    mod connection;
    mod copy_ids;
    mod covered;
    mod crew;
    mod crew_start;
    mod daemon_warnings;
    mod deep_link;
    mod delegation_routing;
    mod desktop_close;
    mod desktop_order;
    mod desktops;
    mod diagnostic_report;
    mod dialogs;
    mod document_places;
    mod drafts;
    mod dropped_files;
    mod field_keys;
    mod file_links;
    mod file_openers;
    mod garden;
    mod home_desktop;
    mod keys;
    mod launch_tile;
    mod launcher;
    mod launcher_outposts;
    mod launcher_routed;
    mod ledger;
    mod machine_terminals;
    mod machines;
    mod markdown;
    mod markdown_annotations;
    mod markdown_ids;
    mod mentions;
    mod migration_failure;
    mod module_about;
    mod module_agent_presses;
    mod module_commands;
    mod module_controls;
    mod module_data;
    mod module_draw;
    mod module_draw_launcher;
    mod module_drops;
    mod module_editors;
    mod module_escape;
    mod module_fills_window;
    mod module_ids;
    mod module_kept_data;
    mod module_menus;
    mod module_menus_shown;
    mod module_messages;
    mod module_palette;
    mod module_pictures;
    mod module_problems;
    mod module_programs;
    mod module_pull_requests;
    mod module_reads;
    mod module_refresh;
    mod module_screens;
    mod module_seeds;
    mod module_sessions_home;
    mod module_shots;
    mod module_sidebar_actions;
    mod module_sidebar_bots;
    mod module_sidebar_parts;
    mod module_subjects;
    mod module_surfaces;
    mod module_title_bar;
    mod module_titled;
    mod module_unseen;
    mod module_videos;
    mod module_whole_seed;
    mod modules;
    mod new_agent;
    mod notebook;
    mod notifications;
    mod one_picker;
    mod opener;
    mod outpost_paths;
    mod outpost_updates;
    mod overview;
    mod palette;
    mod performance;
    mod presence;
    mod profile;
    mod queue;
    mod queue_v2;
    mod quick_capture;
    mod reach;
    mod remote_agents;
    mod remote_shell;
    mod review;
    mod sender_pairing;
    mod settings;
    mod shared_codex;
    mod shelf_drags;
    mod shelf_layout;
    mod shelf_peek;
    mod shortcut_editor;
    mod sidebar;
    mod sidebar_automation;
    mod terminal;
    mod terminal_annotations;
    mod terminal_blocks;
    mod terminal_filter;
    mod terminal_find;
    mod terminal_ids;
    mod terminal_input_latency;
    mod terminal_kitty;
    mod terminal_labels;
    mod terminal_links;
    mod terminal_references;
    mod terminal_view;
    mod tile_header;
    mod tile_shots;
    mod title_bar_gives_way;
    mod title_bar_shelf;
    mod update_run;
    mod video_player;
    mod vim_reading;
    mod whats_new;
}
