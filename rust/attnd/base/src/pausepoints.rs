pub const ENV_POINTS: &str = "ATTN_PAUSE_AT";

pub const ENV_SOCKET: &str = "ATTN_PAUSE_SOCK";

pub const RELEASE: &str = "go";

pub const FAILED: &str = "failed";

pub const EVERY: &str = "*";

pub const ANALYTICS_FORWARDED: &str = "analytics-forwarded";

pub const ANALYTICS_FORWARD_READ: &str = "analytics-forward-read";

pub const ANALYTICS_FORWARD_IMPORTING: &str = "analytics-forward-importing";

pub const PTY_STREAM_READ: &str = "pty-stream-read";

pub const PTY_HOST_WATCH_ALL: &str = "pty-host-watch-all";

pub const PTY_HOST_PROMOTED: &str = "pty-host-promoted";

pub const PTY_WAIT_BLOCK: &str = "pty-wait-block";

pub const SETTING_COMMITTED: &str = "setting-committed";

pub const GARDEN_COMMIT_ANNOUNCING: &str = "garden-commit-announcing";

pub const GARDEN_SEEDS_READING: &str = "garden-seeds-reading";

pub const SEED_ROLLBACK_READ: &str = "seed-rollback-read";

pub const DOC_BLOCK_OPENING: &str = "doc-block-opening";

pub const DOC_BLOCK_CLOSING: &str = "doc-block-closing";

pub const DOC_BLOCK_WRITTEN: &str = "doc-block-written";

pub const DOC_CONVERSION_SAVED: &str = "doc-conversion-saved";

pub const DOC_CONVERSION_WRITTEN: &str = "doc-conversion-written";

pub const DOC_CONVERSION_REPLACED: &str = "doc-conversion-replaced";

pub const TILE_DOCUMENT_READ_STAT_DONE: &str = "tile-document-read-stat-done";

pub const SEED_BODIES_ADOPTING: &str = "seed-bodies-adopting";

pub const SEED_WAIT_READ: &str = "seed-wait-read";

pub const SEED_WAIT_SAVING: &str = "seed-wait-saving";

pub const SAVED_CHECKOUT_BEGUN: &str = "saved-checkout-begun";

pub const SAVED_CHECKOUT_RECORDED: &str = "saved-checkout-recorded";

pub const SAVED_CHECKOUT_REMOVED: &str = "saved-checkout-removed";

pub const SAVED_CHECKOUT_RESTORING: &str = "saved-checkout-restoring";

pub const SAVED_CHECKOUT_RESTORED: &str = "saved-checkout-restored";

pub const SAVED_CHECKOUT_RELEASED: &str = "saved-checkout-released";

pub const SAVED_CHECKOUTS_SETTLED: &str = "saved-checkouts-settled";

pub const SAVED_CHECKOUT_PUTTING_BACK: &str = "saved-checkout-putting-back";

pub const WORKTREE_SESSIONS_CLOSED: &str = "worktree-sessions-closed";

pub const CREW_MEMBER_RETIRED: &str = "crew-member-retired";

pub const CREW_CLAIM_RELEASING: &str = "crew-claim-releasing";

pub const CREW_CLOSE_REQUESTED: &str = "crew-close-requested";

pub const CREW_HOME_MOVED: &str = "crew-home-moved";

pub const AUTOMATION_OUTCOME_RECORDED: &str = "automation-outcome-recorded";

pub const WORKTREE_RETURN_CLAIMING: &str = "worktree-return-claiming";

pub const WORKTREE_RETURN_STARTING: &str = "worktree-return-starting";

pub const WORKTREE_RETURN_FINISHED: &str = "worktree-return-finished";

pub const WORKTREE_CONTENTS_READ: &str = "worktree-contents-read";

pub const NATIVE_BUILD_CACHE_PRUNED: &str = "native-build-cache-pruned";

pub const TENDER_WORKTREE_RETURN_ENDED: &str = "tender-worktree-return-ended";

pub const PID_LOCK_TAKEN: &str = "pid-lock-taken";

pub const DAEMON_ENROLLMENT_LOADED: &str = "daemon-enrollment-loaded";

pub const PR_POLL_SAVING: &str = "pr-poll-saving";

pub const DAEMON_STARTUP_RECOVERY: &str = "daemon-startup-recovery";

pub const DAEMON_TERMINALS_FOUND: &str = "daemon-terminals-found";

pub const DAEMON_TERMINAL_HOST_SILENT: &str = "daemon-terminal-host-silent";

pub const MODULE_PROGRAMS_STARTING: &str = "module-programs-starting";

pub const MODULE_PROGRAM_LAUNCHED: &str = "module-program-launched";

pub const MODULE_PROGRAM_ENDED: &str = "module-program-ended";

pub const MODULE_CALL_AWAITS_END: &str = "module-call-awaits-end";

pub const DAEMON_GIT_HUB_HOST_DISCOVERY: &str = "daemon-github-host-discovery";

pub const DAEMON_GIT_HUB_HOST_REGISTERED: &str = "daemon-github-host-registered";

pub const AUTOMATION_RECOVERY_AWAITS_GIT_HUB: &str = "automation-recovery-awaits-github";

pub const RECOVERABLE_AGENTS_REVIVING: &str = "recoverable-agents-reviving";

pub const ATTACH_REVIVE_PENDING: &str = "attach-revive-pending";

pub const LAUNCH_AWAITS_PLUGIN_HARNESS: &str = "launch-awaits-plugin-harness";

pub const LAUNCH_SESSION_STORED: &str = "launch-session-stored";

pub const LAUNCH_STEP_RUNNING: &str = "launch-step-running";

pub const LAUNCH_TERMINAL_STARTED: &str = "launch-terminal-started";

pub const DAEMON_INITIAL_STATE_BUILT: &str = "daemon-initial-state-built";

pub const SESSION_INPUT_PLACING: &str = "session-input-placing";

pub const SESSION_INPUT_PASTE_GAP: &str = "session-input-paste-gap";

pub const SESSION_INPUT_HANDED: &str = "session-input-handed";

pub const SESSION_INPUT_DELIVERING: &str = "session-input-delivering";

pub const RETURNED_INPUT_WAITS: &str = "returned-input-waits";

pub const CLAUDE_MOD_ENQUEUING: &str = "claude-mod-enqueuing";

pub const MODEL_CALL_REPORT_KEPT: &str = "model-call-report-kept";

pub const NOTICE_RUN_REPORT_KEPT: &str = "notice-run-report-kept";

pub const RING_PLACEMENT_ANSWERING: &str = "ring-placement-answering";

pub const CHAT_SEND_ANSWERING: &str = "chat-send-answering";

pub const PEER_MESSAGE_SAVED: &str = "peer-message-saved";

pub const INBOX_RING_RECORDED: &str = "inbox-ring-recorded";

pub const INBOX_RING_SETTLED: &str = "inbox-ring-settled";

pub const TENDER_DIRECTORY_INSPECTING: &str = "tender-directory-inspecting";

pub const SESSION_INPUT_LANE_CONTENDED: &str = "session-input-lane-contended";

pub const CODEX_REPLY_DELIVERING: &str = "codex-reply-delivering";

pub const COMPACTING_CLOSE_PLACING: &str = "compacting-close-placing";

pub const COMPACTING_CLOSE_FINISHING: &str = "compacting-close-finishing";

/// attn refused to close the session of an agent that its harness had ended.
pub const ENDED_AGENT_STAYS_OPEN: &str = "ended-agent-stays-open";

pub const SESSION_SNOOZE_ARRIVED: &str = "session-snooze-arrived";

pub const SESSION_SNOOZE_DECIDED: &str = "session-snooze-decided";

pub const SESSION_TEARDOWN_PREPARED: &str = "session-teardown-prepared";

pub const SESSION_CLOSE_FORGETTING_MONITOR: &str = "session-close-forgetting-monitor";

pub const SESSION_CLOSE_AWAITED: &str = "session-close-awaited";

pub const SESSION_RELEASE_AWAITED: &str = "session-release-awaited";

pub const SESSION_TEARDOWN_KILLING: &str = "session-teardown-killing";

pub const SESSION_TEARDOWN_FINISHED: &str = "session-teardown-finished";

pub const AGENT_CLOSE_DRAINED: &str = "agent-close-drained";

pub const SESSION_CLOSE_RELEASING: &str = "session-close-releasing";

pub const CONVERSATION_SEARCH_SAVING: &str = "conversation-search-saving";

pub const SESSION_MESSAGE_SENT_HOME: &str = "session-message-sent-home";

pub const SESSION_CLOSE_RELEASED: &str = "session-close-released";

pub const SESSION_EXIT_OBSERVED: &str = "session-process-exit-observed";

pub const AGENT_TERMINAL_STARTED: &str = "agent-terminal-started";

pub const SESSION_RESPAWNED: &str = "session-respawned";

pub const SERVER_FEED_BASELINED: &str = "server-feed-baselined";

pub const SERVER_SUBAGENT_FEED_BASELINED: &str = "server-subagent-feed-baselined";

pub const TERMINAL_STARTING: &str = "terminal-starting";

pub const TERMINAL_OPEN_COMMAND_AT_PROMPT: &str = "terminal-open-command-at-prompt";

pub const TERMINAL_OPEN_COMMAND_TYPED: &str = "terminal-open-command-typed";

pub const TERMINAL_RUNTIME_ENDING: &str = "terminal-runtime-ending";

pub const SESSION_AGENT_RELOAD_ATTEMPTED: &str = "session-agent-reload-attempted";

pub const AGENT_LAUNCH_COMMIT_REPORTING: &str = "agent-launch-commit-reporting";

pub const AGENT_LAUNCH_ACTIVATING: &str = "agent-launch-activating";

pub const MONITOR_START_BINDING: &str = "monitor-start-binding";

pub const CONVERSATION_READINESS_PROBED: &str = "conversation-readiness-probed";

pub const CONVERSATION_CANDIDATE_TURN: &str = "conversation-candidate-turn";

pub const MONITOR_VIEW_APPLYING: &str = "monitor-view-applying";

pub const MONITOR_RUNTIME_SAVING: &str = "monitor-runtime-saving";

pub const MONITOR_RUNTIME_SAVED: &str = "monitor-runtime-saved";

pub const MONITOR_VIEW_REACTING: &str = "monitor-view-reacting";

pub const CONVERSATION_DECISION: &str = "conversation-decision";

pub const CONVERSATION_OWNER_RESOLVED: &str = "conversation-owner-resolved";

pub const CONVERSATION_OBSERVED: &str = "conversation-observed";

pub const CONVERSATION_MOVE_SAVED: &str = "conversation-move-saved";

pub const CONVERSATION_INPUT_LOOKUP: &str = "conversation-input-lookup";

pub const CONVERSATION_CANDIDATE_BOUND: &str = "conversation-candidate-bound";

pub const CONVERSATION_CANDIDATE_START: &str = "conversation-candidate-start";

pub const TRANSCRIPT_USAGE_READ: &str = "transcript-usage-read";

pub const TRANSCRIPT_USAGE_DRAINING: &str = "transcript-usage-draining";

pub const TRANSCRIPT_PAGE_RESOLVED: &str = "transcript-page-resolved";

pub const MEMBER_RETIRED_CLEAR_CLOSE: &str = "member-retired-clear-close";

pub const CONVERSATION_DROPPED: &str = "conversation-dropped";

pub const CONVERSATION_REPORT_READY: &str = "conversation-report-ready";

pub const CONVERSATION_SETTLED: &str = "conversation-settled";

pub const INPUT_PLACEMENT_AWAITED: &str = "input-placement-awaited";

pub const OUTPOST_CONVERSATION_APPLIED: &str = "outpost-conversation-applied";

pub const PTY_EXIT_ACCEPTED: &str = "pty-exit-accepted";

pub const ADAPTER_TERMINAL_STARTING: &str = "adapter-terminal-starting";

pub const PTY_EXIT_OWNER_RESOLVED: &str = "pty-exit-owner-resolved";

pub const PTY_EXIT_RUNTIME_REMOVED: &str = "pty-exit-runtime-removed";

/// The trial's own point: Go has none here.
pub const SOCKET_COMMAND_READ: &str = "socket-command-read";

pub const PTY_EXIT_HANDLED: &str = "pty-exit-handled";

pub const DELEGATION_LAUNCH_RECOVERING: &str = "delegation-launch-recovering";

pub const DELEGATION_SPAWNING: &str = "delegation-spawning";

pub const DELEGATION_FAILING: &str = "delegation-failing";

pub const BOT_ROW_KEPT: &str = "bot-row-kept";

pub const DELEGATION_FAILED: &str = "delegation-failed";

pub const DELEGATION_CLAIM_RESTORED: &str = "delegation-claim-restored";

pub const DELEGATION_TELLING_AWAITED: &str = "delegation-telling-awaited";

pub const DELEGATION_WORKTREE_MADE: &str = "delegation-worktree-made";

pub const CODEX_SERVER_EXIT_HANDLED: &str = "codex-server-exit-handled";

pub const CODEX_INITIAL_RESTART_READ: &str = "codex-initial-restart-read";

pub const CODEX_TURN_STARTING: &str = "codex-turn-starting";

pub const TERMINAL_EXIT_RECONCILED: &str = "terminal-exit-reconciled";

pub const COPY_BATCH_STAGED: &str = "copy-batch-staged";

pub const COPY_BATCH_APPLIED: &str = "copy-batch-applied";

pub const OUTBOX_SESSION_READ: &str = "outbox-session-read";

pub const FILE_STAGED: &str = "file-staged";

pub const FILES_FORGOTTEN: &str = "files-forgotten";

pub const FILE_COPY_KEPT: &str = "file-copy-kept";

pub const OUTBOX_SESSION_APPLIED: &str = "outbox-session-applied";

pub const OUTBOX_APPROVAL_RULES_APPLIED: &str = "outbox-approval-rules-applied";

pub const SESSION_LINK_SETTING: &str = "session-link-setting";

pub const TERMINAL_COPY_APPLIED: &str = "terminal-copy-applied";

pub const NOTEBOOK_STREAM_OPEN: &str = "notebook-stream-open";

pub const NOTEBOOK_REPORT_SENT: &str = "notebook-report-sent";

pub const MACHINE_VITALS_DISKS_READING: &str = "machine-vitals-disks-reading";

pub const REPOSITORY_CLONE_STARTING: &str = "repository-clone-starting";

pub const OUTPOSTS_LIST_BUILT: &str = "outposts-list-built";

pub const SESSIONS_LIST_BUILT: &str = "sessions-list-built";

pub const OUTPOST_BRIDGE_ACCEPT: &str = "outpost-bridge-accept";

pub const OUTPOST_BRIDGE_LOST: &str = "outpost-bridge-lost";

pub const OUTPOST_REMOVE_CLOSING_SESSION: &str = "outpost-remove-closing-session";

pub const HOME_MOVE_FINISHED: &str = "home-move-finished";

pub const HOME_MOVE_CHECKING: &str = "home-move-checking";

pub const HOME_MOVE_NOTEBOOK_FREEZING: &str = "home-move-notebook-freezing";

pub const HOME_MOVE_TARGET_INSTALLING_UNIT: &str = "home-move-target-installing-unit";

pub const OUTPOST_START_DEFERRED: &str = "outpost-start-deferred";

pub const OUTPOST_VIEWS_SENDING: &str = "outpost-views-sending";

pub const OUTPOST_BRIDGE_DIALED: &str = "outpost-bridge-dialed";

pub const NOTEBOOK_STREAM_ERROR: &str = "notebook-stream-error";

pub const NOTEBOOK_STREAM_ERROR_HANDLED: &str = "notebook-stream-error-handled";

pub const NOTEBOOK_ERROR_SHOWN: &str = "notebook-error-shown";

pub const BRIDGE_CONNECTION_CLOSED: &str = "bridge-connection-closed";

pub const BRIDGE_CHANNEL_OPENING: &str = "bridge-channel-opening";

pub const FORWARD_CHANNEL_OPENING: &str = "forward-channel-opening";

pub const REMOTE_INPUT_ANSWERED: &str = "remote-input-answered";

pub const BRIDGE_SEND_QUEUED: &str = "bridge-send-queued";

pub const HOME_FORWARD_FAILED: &str = "home-forward-failed";

pub const OUTPOST_MACHINE_READ: &str = "outpost-machine-read";

pub const CLASSIFIER_VERDICT_REACHED: &str = "classifier-verdict-reached";

pub const CLASSIFIER_VERDICT_APPLIED: &str = "classifier-verdict-applied";

pub const RECOVERED_TERMINAL_READ: &str = "recovered-terminal-read";

pub const PROGRAM_SETTLED_RECORDED: &str = "program-settled-recorded";

pub const ENSURE_FOUND_NO_LISTENER: &str = "ensure-found-no-listener";

pub const UPDATE_APPLY_FINISHED: &str = "update-apply-finished";

pub const UPDATE_OUTPOSTS_STAGED: &str = "update-outposts-staged";

pub const HOME_UPDATE_SWITCHED: &str = "home-update-switched";

pub const HOME_UPDATE_STAGING: &str = "home-update-staging";

pub const HOME_UPDATE_STAGED: &str = "home-update-staged";

pub const HOME_BRIDGED: &str = "home-bridged";

pub const OUTPOST_UPDATE_SWITCHED: &str = "outpost-update-switched";

pub const OUTPOST_UPDATE_SHOWN: &str = "outpost-update-shown";

pub const UPDATE_RUN_FINISHED: &str = "update-run-finished";

pub const OUTPOST_RECOVERY_REPORTED: &str = "outpost-recovery-reported";

pub const OUTPOST_RECOVERY_STARTED: &str = "outpost-recovery-started";

pub const OUTPOST_RECOVERY_APPLIED: &str = "outpost-recovery-applied";

pub const ASK_TERMINALS_SETTLING: &str = "ask-terminals-settling";

pub const ASK_TERMINALS_SETTLED: &str = "ask-terminals-settled";

pub const FORWARD_SOCKET_CREATED: &str = "forward-socket-created";

pub const ARRANGEMENT_PROJECTION: &str = "arrangement-projection";

pub const PROFILE_ACTION_RAN: &str = "profile-action-ran";

pub const DATABASE_BACKUP_STARTING: &str = "database-backup-starting";

pub const DATABASE_BACKUP_COPIED: &str = "database-backup-copied";

pub const AGENT_LIMITS_APPLIED: &str = "agent-limits-applied";

pub const AUTOMATION_RUN_RESERVED: &str = "automation-run-reserved";

pub const ROUTINE_PROMPT_PLACED: &str = "routine-prompt-placed";

pub const ROUTINE_RESULT_HANDING: &str = "routine-result-handing";

pub const BOT_MESSAGE_HANDING: &str = "bot-message-handing";

pub const WORKER_QUESTION_HANDING: &str = "worker-question-handing";

pub const WORKER_QUESTION_PASSED: &str = "worker-question-passed";

pub const ROUTINE_RESULT_PLACED: &str = "routine-result-placed";

pub const ROUTINE_RUN_FAILING: &str = "routine-run-failing";

pub const ROUTINE_RUN_ANNOUNCED: &str = "routine-run-announced";

pub const AUTOMATION_REVIEW_BATCH_SETTLED: &str = "automation-review-batch-settled";

pub const AUTOMATION_AGENT_STARTED: &str = "automation-agent-started";

pub const AUTOMATION_RUN_FINALIZING: &str = "automation-run-finalizing";

pub const REMOTE_RECENT_RECORDED: &str = "remote-recent-recorded";

pub const KITTY_IMAGE_REQUESTED: &str = "kitty-image-requested";

pub const PTY_SIZE_OWNER_CHECKED: &str = "pty-size-owner-checked";

pub const PTY_SIZES_RELEASED: &str = "pty-sizes-released";

pub const HOME_GATEWAY_SCREEN_CAPTURED: &str = "home-gateway-screen-captured";

pub const HOME_GATEWAY_PHONE_BEHIND: &str = "home-gateway-phone-behind";

pub const RETIRED_SKILL_CHECKED: &str = "retired-skill-checked";

pub const ATTACHMENT_ROW_READ: &str = "attachment-row-read";

pub const ATTACHMENT_OWNER_CHECKED: &str = "attachment-owner-checked";

pub const ASK_FILES_DISCARDING: &str = "ask-files-discarding";

pub const ASK_AMENDMENT_IMAGES_WRITTEN: &str = "ask-amendment-images-written";

pub const CHAT_WATCH_CARRIED: &str = "chat-watch-carried";

pub const CHAT_ROWS_READ: &str = "chat-rows-read";

pub const CHAT_PICTURE_COPYING: &str = "chat-picture-copying";

pub const CHAT_BATCH_COMMITTING: &str = "chat-batch-committing";

pub const CHAT_BATCH_COMMITTED: &str = "chat-batch-committed";

pub const CHAT_LINE_WRITTEN: &str = "chat-line-written";

pub const STREAM_JSON_BATCH_COMMITTING: &str = "stream-json-batch-committing";

pub const STREAM_JSON_BATCH_COMMITTED: &str = "stream-json-batch-committed";

pub const STREAM_JSON_MODEL_NOTED: &str = "stream-json-model-noted";

pub const ATTNX_SESSION_LOST: &str = "attnx-session-lost";

pub const ACP_PROMPT_OWED: &str = "acp-prompt-owed";

pub const OPEN_CODE_SERVER_ASKING: &str = "opencode-server-asking";

pub const OPEN_CODE_SERVER_IDLE: &str = "opencode-server-idle";

pub const CHAT_RUN_END_REPORTED: &str = "chat-run-end-reported";

pub const CHAT_AGENT_ENDED: &str = "chat-agent-ended";

pub const CHAT_AGENT_STOPPING: &str = "chat-agent-stopping";

pub const CHAT_AGENT_END_HANDLED: &str = "chat-agent-end-handled";

pub const CHAT_FILES_WENT_BACK: &str = "chat-files-went-back";

pub const CHAT_COMING_BACK: &str = "chat-coming-back";

pub const CHAT_GOING_BACK: &str = "chat-going-back";

pub const CHAT_WENT_BACK: &str = "chat-went-back";

pub const CHAT_SWITCH_LEAVING: &str = "chat-switch-leaving";

pub const CHAT_SWITCH_PARKED: &str = "chat-switch-parked";

pub const CHAT_SWITCH_LEFT: &str = "chat-switch-left";

pub const CHAT_SWITCH_SAVED: &str = "chat-switch-saved";

pub const CHAT_SWITCH_HELD: &str = "chat-switch-held";

pub const CHAT_SWITCH_DONE: &str = "chat-switch-done";

pub const CHAT_SWITCH_AWAITS_INPUT: &str = "chat-switch-awaits-input";

pub const PHONE_PUSH_SENT: &str = "phone-push-sent";

pub const MACHINE_ANSWERED: &str = "machine-answered";

pub const MODULE_AWAITS_TURN: &str = "module-awaits-turn";

pub const CLIENT_COMMAND_AWAITS_ROOM: &str = "client-command-awaits-room";
