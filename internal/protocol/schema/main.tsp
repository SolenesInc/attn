import "@typespec/json-schema";

using TypeSpec.JsonSchema;

@jsonSchema
namespace Protocol;

const MODULE_API_OLDEST = 1;
const MODULE_API_NEWEST = 5;

scalar SessionID extends string;
scalar TerminalID extends string;
scalar ProfileID extends string;
scalar ProfileRef extends string;
scalar SavedPath extends string;
// session:<id> or member:<key>.
scalar PartyRef extends string;
model PartyView { ref: PartyRef; name: string; session_id?: SessionID; }
// Actor: Party text, user, attn, supervisor or client:<id>.
scalar ActorRef extends string;
scalar DisplayReason extends string;
model ActorView { ref: ActorRef; name: string; }

// ============================================================================
// Enums
// ============================================================================

enum SessionState {
  launching,
  working,
  waiting_input,
  idle,
  pending_approval,
  scheduled,
  recoverable,
  state_unknown: "unknown",
}

enum PRRole {
  author,
  reviewer,
}

enum SessionKind {
  terminal, // The harness draws its own UI in a terminal; a shell is one too
  chat,     // attn draws a timeline from the chat's log
}

enum LayoutPaneKind {
  agent,
  chat, // A session that is a chat; the pane holds no terminal
}

// Every profile has one desktop of kind home, listed first.
enum DesktopKind {
  desktop,
  home,
}

enum LayoutSplitDirection {
  vertical,
  horizontal,
}

// Which side of the anchor pane a docked tile lands on.
enum LayoutDockEdge {
  left,
  right,
  top,
  bottom,
}

enum HeatState {
  cold,
  warm,
  hot,
}

enum AttachPolicy {
  fresh_spawn,
  relaunch_restore,
  same_app_remount,
  revive,
}

enum GitOperationKind {
  delete_worktree,
  // The background worktree sweep: one for a repository's worktree list, one
  // for its integration branch and its stash and tree probes.
  refresh_repository,
}

// Why a git operation failed. The first that applies, in this order, names
// it: what ended the operation around git, then the step attn was taking,
// then git's own exit.
enum GitFailure {
  cancelled,                   // the caller stopped waiting: a preempted sweep, daemon stop
  queue_full,                  // attn's git queue was saturated
  missing_directory,           // the working directory does not exist
  git_unavailable,             // the git binary could not start
  timeout,                     // git, or the caller, ran past its deadline
  integration_ref_unresolved,  // the repository's integration branch did not resolve
  stash_unreadable,            // the stash list could not be read
  dirty_worktree,              // the worktree has local changes
  worktree_not_found,          // no worktree at that path
  provider_error,              // the checkout provider refused the removal
  exited,                      // git exited non-zero; exit_code says how
  unclassified,                // none of the above: a new failure to name
}

enum GitOperationStatus {
  running,
  succeeded,
  failed,
}

// Why the daemon refused a request, from a fixed set so a refused command can
// be counted by cause. A refusal the daemon has not classified carries none,
// and a client reads that as `unclassified`.
enum Refusal {
  invalid_input,
  limit,
  not_found,
  wrong_state,
  not_tender,
  conflict,
  unclassified,
}

// ============================================================================
// Core Entities
// ============================================================================

// PullRequestProvenance is the validated identity of a GitHub pull request
// that caused an automation run. Title is provider-authored display data; the
// other fields have passed PullRequestInput's identity checks.
model PullRequestProvenance {
  repository: string;           // host/owner/repository
  number: int32;
  url: string;
  title?: string;
  head_sha: string;
}

// SessionPullRequest is a pull request an agent opened from inside a session,
// reported by the tool-use hook or `attn pr record`. Status fields stay absent
// until the refresh job has fetched them from GitHub once.
enum PullRequestWatchMode {
  green,
  codex,
  formal_review: "formal-review",
}

model SessionPullRequest {
  repository: string;           // host/owner/repository, same convention as PullRequestProvenance
  number: int32;
  url: string;
  title?: string;
  created_at: string;           // ISO timestamp the session reported it
  state: string;                // draft | open | merged | closed
  ci_status?: string;           // success, failure, pending, none — the PR vocabulary
  review_status?: string;       // approved, changes_requested, pending, none
  mergeable_state?: string;     // clean, blocked, dirty, unstable
  status_fetched_at?: string;   // ISO timestamp of the last GitHub fetch; absent until the first one
  watching?: boolean;
  watch_mode?: PullRequestWatchMode;
  watch_reviewer?: string;
  readiness_state?: string;     // ready | waiting | blocked | merged | closed | unknown
  readiness_reason?: string;
  settling_until?: string;
  watch_health?: string;        // current | delayed
  watch_error?: string;
  watch_last_checked_at?: string;
}

// The result of pr record, pr forget and pr unwatch. seed is the seed
// reference the call named, when it named one.
model PullRequestResult {
  session_id: SessionID;
  url: string;
  seed?: string;
}

model PullRequestWatchResult {
  session_id: SessionID;
  url: string;
  mode: PullRequestWatchMode;
  reviewer?: string;
  seed?: string;
}

// The result of pr ls and pr status: with seed, the pull requests watched for
// that seed's tender; without it, the session's own.
model PullRequestListResult {
  session_id: SessionID;
  seed?: string;
  pull_requests: SessionPullRequest[];
}

model AutomationProvenance {
  run_id: string;
  definition_id: safeint;
  definition_name: string;
  trigger_type: string;
  superseded?: boolean;
  pull_request?: PullRequestProvenance;
}

model SessionUsageModel {
  `model`: string;
  purpose: string;              // Whose work this row is: "agent" for the session's own turns, "guardian" for the auto-review reviewer Codex runs beside it. Rows written before purposes existed read as "agent".
  input_tokens: safeint;
  output_tokens: safeint;
  cache_read_tokens: safeint;
  cache_write_5m_tokens: safeint;
  cache_write_1h_tokens: safeint;
  cache_write_unclassified_tokens: safeint;
  total_tokens: safeint;
  cost_usd?: float64;
  has_unpriced_usage: boolean;
  unpriced_reason?: string;
}

model SessionUsage {
  total_tokens: safeint;
  cost_usd?: float64;
  has_unpriced_usage: boolean;
  measurement_incomplete?: boolean;
  models: SessionUsageModel[];
}

model SessionDelegationRole {
  name: string;
  builtin?: BuiltinDelegationRole;
  icon?: string;
}

// What the user owes a session. since: when the wait began, as the earlier of
// its owed turn and its oldest open ask. asks: the open asks whose answer this
// session takes, and its open tells, oldest first.
model NeedsYou {
  since: string;
  asks?: string[];
}

// What waits for the user in the profile, in the order to take it: first what the
// user gave priority, then branch by branch, and last what is on an outpost out
// of reach. A branch is an agent with those it started, however they began; an
// agent that a pinned one started begins a branch of its own. Apps show this
// order and work out none. revision grows with every change, also over a restart
// of the home, so an app ignores an order with a smaller one than it has.
model QueueOrder {
  revision: safeint;
  places: QueuePlace[];
}

// An agent that needs_you names, or an open ask that no agent holds: one of
// session_id and ask_id. A bot's chat stands for its workers and routines.
// next: where in places the one is that comes after this one, once the user is
// done here. Absent when nothing else waits within reach.
model QueuePlace {
  session_id?: SessionID;
  ask_id?: string;
  next?: int32;
}

model Session {
  command_terminal?: boolean;
  title?: string;
  id: SessionID;
  label: string;
  agent: string;                // Built-in ID or registered plugin driver ID
  `model`?: string;             // The exact model a terminal session launched with, by its HarnessModel id. Absent while the harness has not named one, and for a chat, which names its model in its own rows.
  kind: SessionKind;            // What draws the session, set by the launch that creates it and never changed
  directory: SavedPath;
  profile_id: ProfileID;           // The profile this agent belongs to; set at creation for life
  branch?: string;              // Optional: might not be in git repo
  is_worktree?: boolean;        // Optional: false if not worktree
  main_repo?: string;           // Optional: only set if worktree
  repository?: string;          // Local path of the repository the session ran in: the main repository for a worktree, the checkout itself otherwise
  repository_origin?: string;   // The repository's origin remote, normalized to name it across machines; read once at launch
  state: SessionState;
  state_since: string;          // ISO timestamp, always set
  state_updated_at: string;     // ISO timestamp, always set
  last_model_request_at?: string; // ISO timestamp of the newest positively observed model request. Unlike state_updated_at, evidence refreshes and classifications never move it.
  state_reason?: string;        // Why the resolver reached this state (e.g. "stuck", "classifier_verdict"); absent for states it does not own
  failure?: ChatFailureKind;    // Why the newest run of this chat failed; absent once another run starts, and for a session that is no chat
  pick_failure?: ChatFailureKind; // Why the newest model, harness, effort or mode pick failed; independent of failure, absent once dismissed or superseded by a newer pick
  chief_of_staff?: boolean;     // True when this session holds the instance-wide coordinator role
  crew_member?: string;         // The crew member whose active binding this session is — "this session is trellis today". Stamped by the daemon at launch, judged live at broadcast, absent for every unbound session.
  crew_member_name?: string;    // That member's name, present with crew_member.
  bot?: string;                 // The bot whose bot chat this session is. Read from the bot's record at broadcast; absent for every other session.
  routine?: int32;              // The routine whose routine chat this session is, by its automation's id. Such a session has no bot, and no list shows it.
  worker_of?: string;           // The bot whose worker this session is: that bot, or another worker of it, started the session. Read from the delegation chain at broadcast; absent for every other session.
  delegated_from_chief?: boolean; // True when this session was delegated from the chief of staff (recorded by the Garden dispatch)
  seed_id?: string;             // The seed this session reports to: the crown a delegation was dispatched at, or the seed planted for it. Read from the session's dispatch record at broadcast, never stored on the session — the record is the single answer to what a session reports to. Absent for a session no delegation bound.
  dispatcher_session_id?: SessionID; // The session for this session's dispatcher, resolved from its dispatch record at broadcast and never stored on the session: the live session, the closed session while that dispatcher is a waiting tender, or the first of closed_dispatchers. Absent when nothing resolves.
  closed_dispatchers?: ClosedDispatcher[]; // The closed sessions above this one in its delegation chain, nearest first, up to a dispatcher that is live, a waiting tender, or no session. Absent while the dispatcher is live.
  dispatcher?: ActorView;       // Who dispatched this session, read from the dispatch record; present even when no live session resolves.
  delegation_role?: SessionDelegationRole;
  turn_owed?: boolean;          // True when the user owes this session a turn. Derived at broadcast from the turn stamps plus the queue's exclusions (shell, chief); never stored, and never recomputed by a client.
  turn_opened_at?: string;      // ISO timestamp the outstanding turn opened; the queue's sort key. Absent when nothing is owed.
  priority?: boolean;
  turn_settled_at?: string;     // ISO timestamp of the newest settle of this session's turn, whether one is owed now or not. Absent when none was settled yet.
  turn_by_agent?: boolean;      // True when the agent made the latest change to its turn: it opened the turn with `attn turn open`, settled it with `attn turn settle`, or went back to work on a notification, which settles a turn that opened on its own. The user answering the agent's ask also settles its turn this way: the answer hands the turn back to the agent. A notification run does not settle a turn the agent opened, and the app does not move the user when the turn they are looking at closes this way. Absent once the user or the session's state changes the turn.
  needs_you?: NeedsYou;         // Why the queue shows this session, with queue_v2_enabled on. Derived at broadcast from the turn and the open asks; absent when nothing waits for the user, while the turn is snoozed, and always with the setting off.
  turn_snoozed_until?: string;  // ISO timestamp a live snooze runs to. Present only while the deferral holds; its presence is what puts the row in the sidebar's snoozed section, and while it is set no state can open a turn for this session except one that breaks through.
  auto_settle_fires_at?: string; // ISO timestamp the auto-settle countdown will close this session's turn. Present only while the countdown is running, which is the whole contract: it is what the terminal tile animates against, and its absence is what says nothing is pending. Absent during the arm delay, when auto-settle is off, and after a cancel.
  auto_settle_held?: boolean;   // True while the auto-settle countdown is frozen because the user is typing or moving the pointer in this session. Mutually exclusive with auto_settle_fires_at by construction: a frozen countdown has no deadline to animate against, so the tile draws a full paused bar and waits. It clears on its own five quiet seconds after the last interaction, when a fresh deadline replaces it.
  auto_settle_dismiss_armed?: boolean; // True while a standing dismissal covers this session's next auto-settle, whether the user armed it during a countdown or ahead of one. Excludes the other two by construction: arming is what stops a pending timer. It is spent at the end of the `working` stretch it covers, and pressing the cancel-countdown shortcut again while nothing is counting down disarms it.
  context_window_cap?: int32;   // Per-session context-window cap in tokens, set by the user on this one session. Absent means no pin — the launch falls back to the chief or per-agent default settings. A pin outranks both, and takes effect at the next launch of the agent (the daemon reloads a live session in place when the pin changes).
  parent_session_id?: SessionID;   // The agent session a shell was split from. Spawn-time provenance resolved by the daemon, always an agent id and never another shell's, so there is no chain to walk. Whether the link is live is judged at read (parent present on the same desktop), so the field itself is never cleared.
  activity?: string;            // One short present-tense line saying what the agent is doing right now, generated from its transcript by a headless agent. Display only — it never feeds attention, the queue, or state classification. Absent when the feature is off or nothing has been generated for this session yet.
  activity_at?: string;         // ISO timestamp the activity line was generated. Present whenever activity is, so a client can age out a line the generator has stopped refreshing rather than showing it as current.
  usage?: SessionUsage;         // Primary native conversation plus native subagents. Visible attn delegations remain separate sessions.
  delegates_to?: SessionDelegatesTo; // Where this session's delegations go when the session or a dispatcher above it set a routing. Derived at broadcast from the stored routings and the chain of dispatchers; absent when delegation.routing decides.
  automation?: AutomationProvenance; // Present when this session was launched by an automation; latest run wins for a continuity thread.
  automations_queue?: boolean; // True when this agent is in the automations queue: a run of an automation whose join_queue is false, or an agent delegated from one down the dispatcher chain. Derived at broadcast; never stored.
  pull_requests?: SessionPullRequest[]; // Pull requests this session's agent opened, newest first. Joined at broadcast from the session_pull_requests table, never stored on the session row.
  terminal_build_stale?: boolean; // True when the terminal host running this session was built against a different libghostty-vt than the daemon, which happens when the app updates under a running session and the terminal stays on its old host build. The two then hold different terminal implementations and stop agreeing about the grid, so the app offers a reload. Derived at broadcast from the format tag the host reports at its handshake; never stored, and absent for every same-build session, which is all of them outside an upgrade window.
  terminal_exit?: TerminalExit; // How the agent last exited while the session keeps its final screen; absent while it runs and after Resume. Joined at broadcast from the session_exit_screens table.
  succeeds?: SessionID;            // The session this one replaced in its terminal, when the harness there moved to another conversation; that session closed into the ledger, unless it is a shared Codex session, which stays open. Durable: it stays set after the predecessor is reopened.
  hidden?: boolean;             // True while this open session is on no tile: a shared Codex session whose terminal moved to another conversation, or a chat no pane shows. It keeps its state and takes input; desktop_show_session gives it a tile again. Derived at broadcast; absent otherwise.
  fork_offer?: SessionID;       // The session this one was forked from, while attn offers to open it beside this one. Derived at broadcast from the daemon's memory; absent after fork_offer_open, fork_offer_dismiss, this session's close or a daemon restart.
  conversation_started?: boolean; // True once the session's agent has named the transcript of its conversation: the agent has started a conversation in the session's folder. The agent may name the transcript before it writes the file, so the transcript can still be unreadable. Absent until the agent names one.
  conversation_shared_with?: SessionID[]; // The other open sessions whose live process has this session's conversation open while this one's does too. Only for a harness that lets several processes write one conversation (Claude Code), where each process keeps its own history and the transcript splits. Derived at broadcast; absent while one process holds the conversation.
  host?: string;                // The id of the outpost this terminal runs on; absent when it runs on the home's machine. Set once at spawn and never changed.
  attention?: SessionAttention; // The attention supervisor's verdict while attn acts on it: an open verdict while the turn it opened is owed. Absent otherwise; attn state explain prints every session's latest verdict.
  launch?: SessionLaunch;       // The daemon's run of this session's start, from placement until its terminal starts. Present from placement; absent once the terminal runs. A client does not attach to a session that has a launch.
  push_bell?: SessionPushBell;  // Active all-phones push notification override for this session. Derived at broadcast; absent when no override is active.
  last_seen: string;            // ISO timestamp, always set
}

// A routing set on a session or on a dispatcher above it.
model SessionDelegatesTo {
  routing: string;     // here, auto, a machine or a group
  set_on: SessionID;   // The session it was set on: this session, or a dispatcher above it
}

// A session's start: its steps in run order, and what its spawn asked for, so a
// failed launch can start again with changes. The list is fixed when the launch
// starts. A failed step stays failed until retry_launch or a close.
model SessionLaunch {
  steps: LaunchStep[];
  cwd?: SavedPath;            // The folder the spawn asked for: for a new worktree, the repository it is made from
  worktree?: LaunchWorktree;  // The worktree the spawn asked for
  repository?: string;        // The repository the spawn named, host/owner/name
  made_worktree?: string;     // The worktree this launch made on this machine, which closing the unfinished launch removes
}

enum LaunchStepKind {
  machine,        // reach the outpost the session runs on
  harness,        // the harness is installed and ready on its machine
  notebook,       // the Notebook is synced to the outpost
  repository,     // read the repository and its default branch
  worktree_hook,  // one plugin's handler of a worktree hook surface
  worktree,       // fetch and check out, or a worktree provider plugin
  terminal,       // start the terminal and the agent in it
  conversation,   // start a chat's conversation with its agent
}

enum LaunchStepState {
  pending,
  running,
  done,
  failed,
}

model LaunchStep {
  kind: LaunchStepKind;
  label: string;                // Shown as is, such as "Start Claude Code".
  state: LaunchStepState;
  started_at?: string;          // ISO timestamp the step's latest run started.
  finished_at?: string;         // ISO timestamp the step's latest run ended, done or failed.
  error?: string;               // Why the step failed; present only while state is failed.
}

// The attention supervisor's verdict on one agent at one moment: open (the user is
// needed now), quiet (something registered will move the agent) or finished
// (nothing is left for anyone). decider names what produced it, such as
// "rule:<name>" or "headless/<model>"; reason is one line for the user.
model SessionAttention {
  verdict: "open" | "quiet" | "finished";
  decider: string;
  reason: string;
  label?: string;               // Two words for the reason, such as "unread report", which the tile's chip shows. Absent or empty, the chip says "needs you" for open and "finished" for finished.
  fallback?: string;            // Why TypeSafe gave no answer when the supervisor asked it and fell back: unavailable, rejected or unusable_answer.
  fallback_reason?: string;     // TypeSafe's error behind the fallback, such as its status and message.
  at: string;
}

model PR {
  // Core identity - always present
  // ID format: "host:owner/repo#number" (e.g. github.com:acme/widget#42)
  id: string;
  host: string;
  repo: string;
  number: int32;
  title: string;
  url: string;
  author: string;               // GitHub username of PR author
  role: PRRole;
  state: string;
  reason: string;               // Why it needs attention
  muted: boolean;

  // Detailed status (fetched on-demand via gh api)
  details_fetched: boolean;     // Always has value
  details_fetched_at?: string;  // ISO timestamp, only set if fetched
  mergeable?: boolean;          // nil=unknown, true/false
  mergeable_state?: string;     // clean, blocked, dirty, unstable
  ci_status?: string;           // success, failure, pending, none
  review_status?: string;       // approved, changes_requested, pending, none
  merge_queue_state?: string;   // GitHub's merge queue entry state (QUEUED, AWAITING_CHECKS, MERGEABLE, UNMERGEABLE, LOCKED); absent when not queued
  merge_queue_position?: int32; // 1-based place in the queue; set with merge_queue_state

  // Interaction tracking
  head_sha?: string;
  head_branch?: string;
  comment_count?: int32;
  approved_by_me: boolean;      // Always has value
  has_new_changes: boolean;     // Always has value

  // Heat state for detail refresh scheduling
  heat_state?: HeatState;
  last_heat_activity_at?: string; // ISO timestamp
}

model Worktree {
  path: string;
  branch: string;
  main_repo: string;
  created_at?: string; // ISO timestamp
  // "attn" | "git" | "" — written at creation from now on; rows adopted before
  // the column existed read empty and stay that way. Displayed, never a rule.
  origin?: string;
  pinned?: boolean;
  pinned_at?: string;

  // Observed by the background refresh. Absent means never refreshed.
  observed_at?: string;
  head_sha?: string;
  detached?: boolean;
  dirty?: boolean;
  dirty_files?: int32;
  stashes?: int32;
  // Commits on the branch the merge does not account for; 0 when it does.
  unpushed?: int32;
  // "pull_request" | "ancestor" | "tree" — which rung of the merged ladder answered.
  merged_signal?: string;
  // git still lists it but the directory is gone.
  prunable?: boolean;
  last_activity_at?: string;
  refresh_error?: string;

  // "scheduled" | "leaving" | "pinned" | "kept_dirty" | "kept_detached" |
  // "kept_live_session" | "kept_stale" | "kept_unsaveable" | "kept_in_use" | "kept_outside_attn"
  sweep_status?: string;
  sweep_reason?: string;
  // Leaving: cleanup judged that the worktree goes, and waits only for sweep_at.
  // While scheduled, the date the worktree becomes eligible; while kept_dirty or kept_unsaveable,
  // when the sweep reads what it holds again.
  sweep_at?: string;
  // When the sweep next judges the worktree: its next pass, or sweep_at when that is later. Unset while pinned.
  next_check_at?: string;
}

// A worktree attn removed and saved in its repository's Git, which comes back
// at its path. Every profile sees the path, branch and phase, as the removal
// log shows them; recovery is set only for a profile that worked there.
model SavedWorktree {
  path: string;
  generation: string; // Names this save apart from other saves at the same path
  main_repo: string;
  branch: string;
  phase: SavedWorktreePhase;
  saved_at: string; // ISO timestamp
  recovery?: WorktreeRecovery;
}

enum SavedWorktreePhase {
  saving,    // removing it stopped partway; deleting it again finishes
  saved,
  restoring, // attn is putting it back now, or putting it back stopped partway
}

// What a profile that worked in a saved worktree can do about it.
model WorktreeRecovery {
  actions: WorktreeRecoveryAction[];
  // Why it cannot come back as it is, such as its branch having moved.
  problem?: string;
  // The checkout that has its branch checked out now.
  occupied_by?: string;
  // The last restore or removal that failed, and why.
  failure?: string;
}

enum WorktreeRecoveryAction {
  restore,
  finish_removal,
  discard,
}

// The changes a delete would write to local Git before removing a worktree.
// Deleting with save_changes set to token saves them only while the worktree
// still holds exactly these changes.
model WorktreeUnsavedPreview {
  token: string;
  files: WorktreeUnsavedFile[];
  // Files beyond those listed.
  omitted: int32;
  // Bytes the changed and new files hold, which their saved copy adds to the repository.
  bytes: safeint;
}

// What discarding a saved worktree loses for good: the commits no branch,
// remote or tag reaches, and the saved files that differ from the commit it
// was saved at. Discarding with confirm set to token discards only while it
// would lose exactly this.
model WorktreeSavedLoss {
  token: string;
  commits: WorktreeLostCommit[];
  // Commits beyond those listed.
  commits_omitted: int32;
  files: WorktreeUnsavedFile[];
  // Files beyond those listed.
  files_omitted: int32;
  // Bytes the saved files hold.
  bytes: safeint;
}

model WorktreeLostCommit {
  commit: string;
  subject: string;
}

model WorktreeUnsavedFile {
  path: string;
  // git status --porcelain's two letters, such as " M", "A " or "??".
  status: string;
  bytes: safeint;
}

model WorktreeSweepEntry {
  id: string;
  path: string;
  main_repo: string;
  branch?: string;
  // "removed" (the sweep decided) | "deleted" (you did) | "failed" |
  // "forgotten" (the repository folder is gone, so the sweep stopped tracking it)
  action: string;
  reason?: string;
  at: string;
}

enum OutpostState {
  connecting,
  connected,
  stalled,
  lost,
  refused,
}

// Whether the home can send an outpost a terminal's input now, by the rule it
// applies to that input.
enum OutpostReach {
  reachable,
  connecting,
  unreachable,
}

// One row of an outpost's copy: the current columns of a sessions or terminal_bindings row the home holds for a terminal that outpost runs, or its deletion when columns is absent. seq is how far the home's copy changes had reached before it read the row, so an outpost can tell which of two reads of a session is newer.
enum CopyTable {
  sessions,
  terminal_bindings,
  settings,
  approval_rules,
}

model CopyRow {
  table: CopyTable;
  key: string;
  seq: safeint;
  columns?: Record<unknown>;
}

enum OutpostUpdatePhase { connecting, building, downloading, sending, verifying, restarting, done, failed }

model OutpostUpdate {
  phase: OutpostUpdatePhase;
  outcome?: string;
  cause?: string;
}

enum OutpostNotebookState { first_sync, syncing, in_sync, error }

model OutpostNotebook {
  state: OutpostNotebookState;
  need_items?: int32;
  conflicts?: int32;
  error?: string;
  previous_root?: string;
}

// An outpost sends the home its recorded analytics. Each record is the JSON the
// outpost stored, with a stream that names the outpost, so a retried batch stores
// each record once. generation names what the outpost last heard from the home:
// its subject secret and its last off, clear or forget. The home refuses any other.
@extension("x-on", #{ home: true })
model ForwardAnalyticsMessage {
  cmd: "forward_analytics";
  build: AnalyticsBuild;
  records: string[];
  generation: string;
}

// An outpost sends the home one message of a user or an agent, from an event of
// its own log, in the order of its log. It sends the message again until the home
// answers. The home answers also when it drops the message, because it has it, it
// does not know the session or its conversation search is off.
@extension("x-on", #{ home: true })
model SessionMessageDeliverMessage {
  cmd: "session_message_deliver";
  session_id: SessionID;
  cursor: string;
  at: string;
  who: string;
  text: string;
}

@extension("x-on", #{ home: true })
model NotebookSyncReportMessage {
  cmd: "notebook_sync_report";
  report: string;
}

model NotebookSyncFolder {
  id: string;
  key: string;
  name: string;
  epoch: string;
  profiles: ProfileID[];
  own_instructions?: ProfileID[];
}

@extension("x-on", #{ here: true })
model NotebookFoldersMessage {
  cmd: "notebook_folders";
  folders: NotebookSyncFolder[];
}

@extension("x-on", #{ here: true })
model NotebookSyncVerdictMessage {
  cmd: "notebook_sync_verdict";
  notebook: OutpostNotebook;
}

model OutpostInfo {
  connectable?: boolean;
  dials_home?: boolean; // The machine dials this home (attn enrollment join), so the home never reaches it by ssh
  id: string;
  name: string;
  destination: string;
  state: OutpostState;
  reach: OutpostReach;
  state_since: string;
  daemon_id?: string;
  host_key_fingerprint?: string;
  build?: string;
  host_missing?: boolean; // The outpost runs the home's build without attn-pty-host; update_outpost installs it
  home?: string; // The outpost's home directory, which ~ stands for there; absent until it has connected once
  projects_directory?: string; // The outpost's own projects_directory as it last told the home; absent while unset there or before it has connected once
  groups?: string[]; // The groups the person put this machine in, for delegation routing; absent when none
  update?: OutpostUpdate;
  notebook?: OutpostNotebook;
  last_error?: string;
  last_error_at?: string;
}

model PluginInfo {
  name: string;
  version: string;
  description?: string;
  dir: string;
  priority: int32;
  connected: boolean;
  running: boolean;
  runtime_state: string; // "stopped" | "starting" | "connected" | "loaded" | "degraded" | "parked"
  disabled?: boolean;
  surfaces?: string[];
  can_uninstall: boolean;
  // Source checkout a linked plugin points at; absent for copied plugins.
  link_target?: string;
  // Where a copied plugin was installed from, which update fetches again; absent for linked plugins and plugins installed before attn recorded sources.
  source?: string;
  source_kind?: string; // "git" | "path" | "archive"
  // "starting" | "connected" | "backoff" | "stopped". Plain string keeps
  // generated Go/TypeScript consumers aligned with other runtime status fields.
  runtime_phase?: string;
  restart_attempt?: int32;
  next_restart_at?: string;
  last_exit?: string;
  health_status?: string;
  health_message?: string;
  last_health_at?: string;
}

model PluginIssue {
  path: string;
  error: string;
}

model GitOperation {
  id: string;
  kind: GitOperationKind;
  status: GitOperationStatus;
  path?: string;
  started_at: string;   // ISO timestamp
  finished_at?: string; // ISO timestamp
  duration_ms?: int32;
  error?: string;
  failure?: GitFailure; // set exactly when status is failed
  exit_code?: int32;    // set when failure is exited
}

model RepoState {
  repo: string;
  muted: boolean;
  collapsed: boolean;
}

model AuthorState {
  author: string;                // GitHub username
  muted: boolean;
}

model RecentLocation {
  host?: string;        // absent: the home's machine
  path: string;
  repo_root?: string;
  last_seen: string;    // ISO timestamp
  use_count: int32;
}

// One file the user has touched, as recorded in the daemon's file-activity log.
// `source` says how it was touched: "opened" (any route into a reader tile) or
// "edited" (an agent wrote it, reported by the tool-use hook). The log stores a
// row per (path, source); a reply merges them into one row per path, so
// `last_at` is the most recent activity of any source, `count` is the total,
// and `source` names whichever source was most recent.
model FileActivity {
  path: string;         // absolute
  source: string;       // "opened" | "edited"
  last_at: string;      // ISO timestamp
  count: int32;
  session_id?: SessionID;  // the session in play at the time, when known
  host?: string;           // the outpost that holds the file; absent for the home
}

model DirectoryEntry {
  is_repo?: boolean;
  name: string;
  path: string;
  is_dir: boolean;
}

model PathInspection {
  input_path: string;
  resolved_path: string;
  home_path?: string;
  exists: boolean;
  is_directory: boolean;
  repo_root?: string;
}

// Why a profile, desktop or pane command was refused. stale_revision means the
// command named a revision older than the stored one: re-read the broadcast
// state and retry against its revision.
enum ProfileErrorCode {
  invalid,
  not_found,
  stale_revision,
  name_taken,
  slot_taken,
  last_profile,
  last_desktop,
  profile_deleted,
  cross_profile,
  already_placed,
  session_closed,
  unavailable,
  internal,
}

// A profile groups agents and desktops and owns one arrangement shared by every
// client. revision counts changes to its name and to its set of desktops;
// current_desktop_id and last_used_at are selection and never move it.
model Profile {
  id: ProfileID;
  name: string;
  current_desktop_id: string;
  last_used_at?: string;
  revision: safeint;
}

// One session's tile on a desktop: a terminal for an agent pane, the
// conversation for a chat pane. Several tiles may show one session.
model DesktopPane {
  pane_id: string;
  desktop_id: string;
  kind: LayoutPaneKind;
  session_id: SessionID;
  runtime_id: TerminalID; // The terminal an agent pane holds; PTY commands address it. It outlives the session shown in it. Empty for a chat pane, which holds none.
  title: string;
}

// revision counts changes to the desktop's name, order, tree, panes and
// narrowest width. A desktop on a shortcut slot has the id <profile_id>/desktop_<slot> and never changes slot. active_pane_id is selection and never moves it; it names a leaf of
// this desktop, an agent pane or a tile, or is empty when the desktop has no leaves.
model Desktop {
  id: string;
  profile_id: ProfileID;
  name: string;
  kind: DesktopKind;
  shortcut_slot?: int32;        // 1-9; absent for an unnumbered desktop
  ephemeral?: boolean;          // True for a single-owner own launch desktop that reaps once empty
  order_key: string;
  tree_json: string;            // Split tree of pane and tile leaves; empty for an empty desktop
  narrowest_cols?: int32;       // The narrowest tile width this desktop asks for, in terminal columns; absent follows the home's narrowest_tile_cols
  active_pane_id: string;
  panes: DesktopPane[];
  revision: safeint;
}

// ============================================================================
// Command Messages (Client → Daemon)
// ============================================================================

// Sent first thing after a WebSocket connect; the daemon refuses every other
// command until a hello with a valid client token arrives.
//
model ClientHelloMessage {
  cmd: "client_hello";
  // "native-app" for attn's own app; any other kind is a plain client. The
  // daemon trusts an app that proves browser_host_token with no web origin.
  client_kind: string;
  version: string;              // free-form, used for diagnostics
  capabilities: string[];       // see capability docstrings above
  // Per-instance credential from <data-dir>/client-token, minted by the daemon.
  // The WebSocket port has no file permissions of its own, so this is what a
  // local client proves before the daemon records its identity, registers it
  // for broadcasts, or sends it initial_state.
  client_token?: string;
  browser_host_token?: string;  // <data-dir>/browser-host-token, which the app mints and sends
  // Stable for as long as the client process lives, new on every restart. The
  // daemon logs it with the hello so a client's connections can be told apart.
  client_id?: string;
  // The profile this client last selected, remembered by the client alone. The
  // daemon scopes arrangement broadcasts to it; absent, deleted or unknown, the
  // daemon scopes the client to the most recently used profile instead and says
  // which in initial_state.selected_profile_id.
  profile_id?: ProfileID;
  // The app's own version and install channel (source, release, homebrew,
  // cask, dmg). Analytics batches carry them in their build block.
  app_version?: string;
  app_channel?: string;
  // The app's own process id, which roots the daemon's memory sample of the app,
  // by shell, and its WebKit processes while this client stays connected.
  app_pid?: int32;
}

@extension("x-on", #{ home: true })
model UnregisterMessage {
  cmd: "unregister";
  id: SessionID;
  // Set, the home answers with command_outcome once the command has ended.
  request_id?: string;
  // Absent, the close is the user's.
  closed_by?: string;
  close_reason?: string;
}

// Runs a failed launch again from its failed step. Refused unless the
// session's launch exists and its last run failed. Answered by
// retry_launch_result when that run ends, as spawn_result answers a spawn.
@extension("x-on", #{ home: true })
model RetryLaunchMessage {
  cmd: "retry_launch";
  request_id: string;
  session_id: SessionID;
  choices?: LaunchChoices; // Runs the launch again with these instead of the ones it started with, as Change… on the same place does
}

model LaunchChoices {
  agent: string;        // Built-in ID, "shell", or registered plugin driver ID; another harness drops the launch's model, effort and executable
  yolo_mode?: boolean;
}

@extension("x-on", #{ here: true })
model StateMessage {
  cmd: "state";
  id: TerminalID;
  state: string;
  // permission_mode is the agent's *resolved* approval mode at the moment the
  // hook fired ("default", "auto", "acceptEdits", …). attn's own launch flags
  // cannot be trusted for this: a user's global agent settings can put a
  // guardian in the loop for a session attn launched without asking for one,
  // and Shift+Tab changes it mid-session. Absent from agents that do not
  // report it.
  permission_mode?: string;
  // The harness event that produced this state observation. UserPromptSubmit is
  // a request-start receipt; a generic working hook is not.
  hook_event?: string;
  // The exact prompt accepted by UserPromptSubmit when the harness provides it.
  // The daemon correlates it against registered session inputs before assigning
  // origin. It is never parsed for product meaning.
  prompt?: string;
}

// What a harness's notification hook says about the turn. The CLI's file for
// that harness reads the harness's own notification types; the daemon reads
// only the turn. A notification arrives some seconds after what it reports, so
// it corroborates the turn rather than triggering on it.
enum HookTurn {
  approval,
  prompt_idle,
  `unknown`,
}

// detail is the harness's message, or for an unknown turn the harness's own
// notification type.
@extension("x-on", #{ here: true })
model HookNotificationMessage {
  cmd: "hook_notification";
  id: TerminalID;
  turn: HookTurn;
  detail?: string;
}

// HookStopFailureMessage carries Claude's `StopFailure` hook, which replaces
// `Stop` when a turn ends on an API error rather than on an answer. Without it
// an agent that died on a rate limit or an unpaid bill is indistinguishable
// from one that finished quietly, which is the opposite of the truth: the turn
// produced nothing and cannot resume until a person does something.
//
// error_type is the harness's own classification ("rate_limit", "overloaded",
// "billing_error", "authentication_failed", …) and error_message is its
// human-readable form.
@extension("x-on", #{ here: true })
model HookStopFailureMessage {
  cmd: "hook_stop_failure";
  id: TerminalID;
  error_type: string;
  error_message?: string;
}

// HookCompactionMessage carries Claude's `PreCompact`/`PostCompact` pair, which
// bracket the agent rewriting its own context. Compaction is work — measured at
// 26s — but it paints no spinner frames and opens no turn, so between turns it
// reads as a session that went quiet and settles. active is true on PreCompact
// and false on PostCompact; trigger is "manual" or "auto".
@extension("x-on", #{ here: true })
model HookCompactionMessage {
  cmd: "hook_compaction";
  id: TerminalID;
  active: boolean;
  trigger?: string;
}

// The exact model that an agent's terminal runs after a switch made inside it, such
// as Claude's `/model`.
@extension("x-on", #{ home: true })
model HookModelSwitchedMessage {
  cmd: "hook_model_switched";
  id: TerminalID;
  to_model: string;
}

// A path-bearing hook observed the provider-owned conversation currently hosted
// by one stable attn session. The identity and exact live path are stored as one
// durable binding; a pathless observation cannot replace it.
@extension("x-on", #{ here: true })
model SetSessionResumeIDMessage {
  cmd: "set_session_resume_id";
  id: TerminalID;
  resume_session_id: string;
  transcript_path?: SavedPath;
  lifecycle_id?: string; // The run whose hook reports this, from ATTN_RUNTIME_LIFECYCLE
  source?: string; // SessionStart's source as the harness reports it: startup, resume, clear, compact or fork
}

// Reads the session ledger: the durable record of every session that ran.
// Live sessions by default, `closed` for the closed ones alone, `all` for both.
// Newest first, where newest means the close for a closed session and the last
// sighting for a live one.
@extension("x-on", #{ home: true })
model SessionListMessage {
  cmd: "session_list";
  request_id?: string; // set by the WS frontend to correlate the result event
  closed?: boolean;
  all?: boolean;
  // Rows per page. Absent takes the daemon's default.
  limit?: int32;
  // The id of the last row of the previous page; this page starts after it.
  before?: string;
  // Filters combine with AND and apply before paging, so a page is the newest
  // rows that match, not the newest rows filtered. profile_id matches the
  // profile a row belongs to, deleted profiles included.
  profile_id?: ProfileRef;
  repository?: string;
  // Half-open over the row's instant, the close for a closed row and the last
  // sighting for a live one: since inclusive, until exclusive, RFC3339.
  since?: string;
  until?: string;
  // Request reopen eligibility for every closed row of this page, inline in
  // the result.
  reopen?: boolean;
}

// Finds what was said in the conversations of the client's profile. Refused while
// conversation_search_enabled is off.
@extension("x-on", #{ home: true })
model ConversationSearchMessage {
  cmd: "conversation_search";
  request_id: string;
  query: string;
  // The filters mean what they mean in session_list, and apply before the limit and the totals.
  scope: ConversationScope;
  repository?: string;
  since?: string;
  until?: string;
  // The folder that a session ran in, or one above it. A leading ~ is anybody's home folder.
  directory?: string;
  // How many conversations to answer with.
  limit: int32;
}

enum ConversationScope {
  live,
  closed,
  all,
}

// Reads everything that was said in a conversation. With a query, marks its words in the
// messages that conversation_search counts.
@extension("x-on", #{ home: true })
model ConversationReadMessage {
  cmd: "conversation_read";
  request_id: string;
  session_id: SessionID;
  query?: string;
}

// Reports how attn was installed and whether an update is available. The home
// answers, so on an outpost the reply is the home's, naming the outpost.
// run_id names the run the caller follows: a machine that dials its home
// answers that run from itself, since the home holds only its own runs.
@extension("x-on", #{ home: true })
model UpdateStatusMessage {
  cmd: "update_status";
  run_id?: string;
}

model UpdateStatus {
  kind: string;
  channel: string;
  version: string;
  commit: string;
  build_time: string;
  dirty: boolean;
  home_kind?: string;
  outpost?: string;
  refusal?: string;
  available_version?: string;
  available_url?: string;
  checked_at?: string;
  check_error?: string;
  run?: UpdateRun;
  // The home's os/arch, then each os/arch the home's ssh outposts reported
  // when the home last probed them, once each. A machine that dials the home
  // is not listed.
  fleet_platforms?: string[];
}

enum UpdatePhase {
  preparing,
  staging,
  applying,
  home_restarted,
  outposts,
  done,
  failed,
}

// target_build is empty until the build has been made. log_path names the
// build log, and a failed run's outcome names it too. requesters are the
// sessions that receive the final inbox notice. created_at is when the run
// started, in RFC 3339 UTC with milliseconds, so runs of two machines order
// as text.
model UpdateRun {
  id: string;
  created_at?: string;
  target_build: string;
  install_kind: string;
  phase: UpdatePhase;
  outcome?: string;
  log_path: string;
  requesters: string[];
  outposts: UpdateOutpostProgress[];
}

enum UpdateOutpostState {
  staging,
  staged,
  skipped,
  failed,
  switching,
  done,
}

enum UpdateMachineRole {
  home,
  app_machine,
  outpost,
}

// Why a machine is not on the run's build: it could not be built or
// downloaded, or the machine holding the source is away (no_build); it could
// not be reached (unreachable); it rejected the build (refused); it switched
// and did not return (not_back); it is the app machine and the user must
// update it (behind); or attn on the machine that ran the update restarted
// before it finished (interrupted).
enum UpdateFailureReason {
  no_build,
  unreachable,
  refused,
  not_back,
  behind,
  interrupted,
}

// One machine of an update run. detail is the step while staging, or the
// cause in words when reason is set. build is the build the machine runs, and
// action the one thing that moves it on.
model UpdateOutpostProgress {
  id: string;
  name: string;
  role?: UpdateMachineRole;
  state: UpdateOutpostState;
  detail?: string;
  build?: string;
  reason?: UpdateFailureReason;
  action?: string;
}

// An app machine that pushes its build to its home has the home stage that
// build on each of its ssh outposts, over ssh with attn update stage-fleet.
// build is the build's JSON. When the home's outpost build cache lacks a
// platform its outposts run, nothing is staged and the answer names the
// platforms, which the app machine sends and then asks again. Otherwise the
// home opens a fleet run, stages the outposts but those in without_outposts,
// and switches them once it starts on the build.
@extension("x-on", #{ here: true })
model StageFleetMessage {
  cmd: "stage_fleet";
  build: string;
  from_machine: string;
  from_name: string;
  without_outposts?: string[];
}

model StageFleetResult {
  run?: UpdateRun;
  missing_platforms?: string[];
}

// The home asks the machine that holds its build's source to put that build's
// binaries for an outpost platform into the home's outpost build cache.
@extension("x-on", #{ machine: "host" })
model SupplyOutpostBuildMessage {
  cmd: "supply_outpost_build";
  host: string;
  platform: string;
}

// The home asks a machine that dials it, for the user's app that machine
// relays, to update attn from its source: that machine built its own source
// build, and only it can build its app. Its run builds, stages the home and
// the home's outposts, switches the home and installs the build there. The
// reply is that machine's run.
@extension("x-on", #{ machine: "host" })
model UpdateFromSourceMessage {
  cmd: "update_from_source";
  host: string;
  without_outposts?: string[];
}

// The home tells an outpost that an update is under way, just before it
// restarts. The outpost uses it to explain why the home is unreachable. An
// empty target_build withdraws it: the run failed and the home stayed up.
@extension("x-on", #{ machine: "host" })
model HomeUpdateNoticeMessage {
  cmd: "home_update_notice";
  host: string;
  run: string;
  target_build: string;
}

// Asks the user to update attn. The request appears as a notification with
// Update and Decline; while a run is open the request joins it instead.
@extension("x-on", #{ home: true })
model UpdateRequestMessage {
  cmd: "update_request";
  caller_session_id?: string;
  profile_id?: ProfileRef;
  reason?: string;
}

model UpdateRequestResult {
  request_id: string;
  joined_run?: UpdateRun;
}

// The app starts a run that gets its own build. The socket accepts only a run
// with staged_dir, which installs a tree that is already built, as make
// install does, and answers it in update_run.
// update_request_id is empty when the user started the update directly.
// staged_dir names a staged tree, such as a checkout after make build-app.
// without_outposts names outposts by id, or by name in a staged run.
@extension("x-on", #{ here: true })
model StartUpdateMessage {
  cmd: "start_update";
  request_id?: string;
  update_request_id?: string;
  without_outposts?: string[];
  staged_dir?: string;
}

model StartUpdateResultMessage {
  event: "start_update_result";
  request_id?: string;
  success: boolean;
  error?: string;
  run?: UpdateRun;
}

@extension("x-on", #{ here: true })
model DeclineUpdateMessage {
  cmd: "decline_update";
  request_id?: string;
  update_request_id: string;
}

model DeclineUpdateResultMessage {
  event: "decline_update_result";
  request_id?: string;
  success: boolean;
  error?: string;
}

model UpdateChangedMessage {
  event: "update_changed";
  run: UpdateRun;
}

// Reads one ledger row, live or closed, by exact session id.
@extension("x-on", #{ home: true })
model SessionShowMessage {
  cmd: "session_show";
  request_id?: string; // set by the WS frontend to correlate the result event
  session_id: SessionID;
}

// Reads the closed sessions of the app's profile that session references on its screens name:
// short ids, whole ids or prefixes of one.
@extension("x-on", #{ home: true })
model ResolveSessionsMessage {
  cmd: "resolve_sessions";
  request_id?: string;
  refs: string[];
}

// Brings a closed or stopped session back under its own id. Without an action it performs
// the plain reopen, and refuses naming what is offered instead.
@extension("x-on", #{ home: true })
model SessionReopenMessage {
  cmd: "session_reopen";
  request_id?: string; // set by the WS frontend to correlate the result event
  session_id: SessionID;
  action?: SessionReopenAction;

}

// The rule that authorized a close. A refusal names the rules in its message
// instead, so the caller learns which one it needed.
enum AgentCloseRule {
  self,
  dispatcher,
  chief_of_staff,
}

model AgentCloseResult {
  target_session_id: SessionID;
  label: string;
  reason: string;
  rule: AgentCloseRule;
  seed_ids: string[];           // the seeds the closed session tended, each of which got the note
  pending_compact?: boolean;    // the session closes after this turn, once its conversation is compacted
}

model AgentReloadOutcome {
  target: string;
  session_id?: SessionID;
  success: boolean;
  error?: string;
}

model AgentReloadResult {
  outcomes: AgentReloadOutcome[];
}

enum QuickCaptureMailboxKind { crew_member, session }
model QuickCaptureMailbox {
  kind: QuickCaptureMailboxKind;
  member_id?: string;
  session_id?: SessionID;
}
model Attachment {
  id: string;
  name: string;
  media_type: string;
  bytes: safeint;
}
model QuickCaptureRecord {
  id: string;
  mailbox: QuickCaptureMailbox;
  content: string;
  created_at: string;
  attachments: Attachment[];
  read_at?: string;
  module?: string;
}
model QuickCaptureListResult {
  items: QuickCaptureRecord[];
  next_cursor?: string;
}
@extension("x-on", #{ home: true })
model QuickCaptureSendMessage {
  profile_id?: ProfileRef;
  cmd: "quick_capture_send";
  // Required on the command socket: the token of a paired sender.
  sender_token?: string;
  request_id?: string;
  capture_id: string;
  mailbox: QuickCaptureMailbox;
  content: string;
  attachment_ids: string[];
  // The title of the module whose screen the person sent it from. Only the app can name one.
  module?: string;
}
@extension("x-on", #{ home: true })
model QuickCaptureGetMessage {
  profile_id?: ProfileRef;
  cmd: "quick_capture_get";
  request_id?: string;
  capture_id: string;
}
@extension("x-on", #{ home: true })
model QuickCaptureListMessage {
  profile_id?: ProfileRef;
  cmd: "quick_capture_list";
  request_id?: string;
  limit: safeint;
  cursor?: string;
}
model QuickCaptureResult {
  record?: QuickCaptureRecord;
  list?: QuickCaptureListResult;
}
// module: a picture the person pasted into a field of the module's screen, which lands as pasted/<attachment_id>.png in
// the files folder of the module the id names, and stays a day.
// chat: a picture the person pasted into the composer of the chat whose session the id names. It goes when the chat closes.
// terminal: a picture the person pasted into the terminal of the session the id names, on its way to that session's
// machine. The app discards it once it is there, and what is left goes when the session closes.
enum AttachmentOwnerKind { quick_capture, ask, ask_run, module, chat, terminal }
model AttachmentOwner {
  kind: AttachmentOwnerKind;
  id: string;
}
@extension("x-on", #{ home: true })
model AttachmentPutMessage {
  profile_id?: ProfileRef;
  cmd: "attachment_put";
  // Required on the command socket: the token of a paired sender.
  sender_token?: string;
  request_id?: string;
  owner: AttachmentOwner;
  attachment_id: string;
  name: string;
  offset: safeint;
  data_base64: string;
  final: boolean;
}
// Reads a chunk of a file that the person sent, from offset, for `attn agent attachment` on any machine.
// An outpost cannot open the home's files, so its agents fetch such a file through this message.
@extension("x-on", #{ home: true })
model AttachmentGetMessage {
  source_session_id?: SessionID;
  profile_id?: ProfileRef;
  cmd: "attachment_get";
  attachment_id: string;
  offset: safeint;
}
@extension("x-on", #{ home: true })
model AttachmentDiscardMessage {
  profile_id?: ProfileRef;
  cmd: "attachment_discard";
  // Required on the command socket: the token of a paired sender.
  sender_token?: string;
  request_id?: string;
  attachment_id: string;
}
model AttachmentPutResult {
  next_offset: safeint;
  attachment?: Attachment;
}
model AttachmentGetResult {
  data_base64: string;
  next_offset: safeint;
  eof: boolean;
}
model AttachmentResult {
  upload?: AttachmentPutResult;
  download?: AttachmentGetResult;
  discarded?: boolean;
}
model AttachmentResultMessage {
  profile_id: ProfileID;
  event: "attachment_result";
  request_id: string;
  success: boolean;
  error?: string;
  error_code?: string;
  result?: AttachmentResult;
}
model QuickCaptureResultMessage {
  profile_id: ProfileID;
  event: "quick_capture_result";
  request_id: string;
  success: boolean;
  error?: string;
  error_code?: string;
  result?: QuickCaptureResult;
}
model QuickCaptureReadMessage {
  profile_id: ProfileID;
  event: "quick_capture_read";
  capture_id: string;
  read_at: string;
}
model QuickCaptureUnreadMessage {
  profile_id: ProfileID;
  event: "quick_capture_unread";
  capture_id: string;
}

// A Stop is not always terminal: the turn may yield with background work still
// in flight (it auto-resumes on completion) or park on a pending scheduled
// wakeup. The hook reports what the turn left as facts, and the daemon decides
// what they mean, with the chief-of-staff role the hook does not know.
//
// background_tasks holds each piece of work still running, as the harness
// reports it, so a non-terminal stop names what held it.
// scheduled_work counts the scheduled wakeups still pending. Absent, the turn
// left nothing.
@extension("x-on", #{ here: true })
model StopMessage {
  cmd: "stop";
  id: TerminalID;
  transcript_path: SavedPath;
  background_tasks?: BackgroundTask[];
  scheduled_work?: int32;
}

// One piece of work a turn left running. A field the harness does not report
// is absent. wakes says what of the task starts the agent again: "exit" when
// it ends, "each_event" on every event it emits.
model BackgroundTask {
  id?: string;
  kind?: string;
  description?: string;
  command?: string;
  agent_type?: string;
  name?: string;
  server?: string;
  tool?: string;
  wakes?: BackgroundTaskWake;
}

enum BackgroundTaskWake { Exit: "exit", EachEvent: "each_event" }

// A tool call that started a background task, reported by the tool-use hook,
// so the task's age counts from its launch, not from the first stop that
// lists it.
@extension("x-on", #{ here: true })
model BackgroundTaskStartedMessage {
  cmd: "background_task_started";
  id: TerminalID;
  task_id: string;
}

// Files an agent just wrote, reported by the tool-use hook after a completed
// edit. Paths are absolute; the daemon keeps only the ones the ⌘P opener can
// show, so a session reporting source files costs a no-op rather than log rows.
@extension("x-on", #{ here: true })
model FilesEditedMessage {
  cmd: "files_edited";
  id: TerminalID;
  paths: string[];
}

// A pull request the session's agent just opened. The daemon owns validation
// (known host, parseable number) and dedup, so a repeated report is a no-op.
@extension("x-on", #[#{ terminal: "terminal_id" }, #{ home: true }])
model PullRequestCreatedMessage {
  cmd: "pull_request_created";
  id: SessionID;
  url: string;
  terminal_id?: TerminalID;
}

model DelegationSelection {
  harness: string;
  kind?: SessionKind; // Absent: terminal
  `model`: string; // Empty selects the harness default; empty harness is unconfigured.
  effort: string; // Empty preserves the harness default.
}

model DelegationChoice {
  id: string;
  name: string;
  when: string;
  selection: DelegationSelection;
  off?: boolean;
}

model DelegationRole {
  id: string;
  builtin?: BuiltinDelegationRole;
  name: string;
  icon: string;
  enabled: boolean;
  description: string;
  instructions: string;
  default_choice_id: string;
  choices: DelegationChoice[];
}

enum BuiltinDelegationRole {
  pathfinder,
  builder,
  reviewer,
  orchestrator,
  prototyper,
}

model DelegationFallback {
  selection: DelegationSelection;
  instructions: string;
}

model DelegationPreferences {
  enabled: boolean;
  revision: safeint;
  workflow_skill_enabled: boolean;
  roles: DelegationRole[];
  fallback: DelegationFallback;
}

enum ModelCapabilitySupport {
  supported,
  unsupported,
  capability_unknown: "unknown",
}

enum ModelTier { light, standard, deep }
enum ModelTierSource { shipped, override, none }

model TierDefaults {
  light?: string;
  standard?: string;
  deep?: string;
}

model ModelPrice {
  input: float64;
  output: float64;
}

model HarnessModel {
  harness: string;
  provider: string;
  id: string; // The exact version attn launches and calls the model with, unique within the harness. Never a name that moves to a newer version.
  tier_name?: string; // The model's own exact name, which attn's shipped tier rules match; absent, they match the id.
  name: string;
  description: string;
  effort_support: ModelCapabilitySupport;
  effort_levels: string[];
  default_effort?: string; // The effort the model runs at when none is asked, as its harness reports it.
  default?: boolean; // The harness runs this model when attn names none, as its harness reports it.
  access: ModelCapabilitySupport;
  one_shot: ModelCapabilitySupport;
  detail: string;
  tier?: ModelTier;
  tier_source: ModelTierSource;
  shipped_tier?: ModelTier;
  price?: ModelPrice;
  more?: boolean;
  context_window?: safeint;
}

enum HarnessInstallation { installed, missing, checking }

// One harness a session can have, offered or not.
model Harness {
  id: string;
  name: string;
  logo?: string;                       // the logo's content hash, for harness_logo; absent draws the generic mark
  provider?: HarnessProvider;          // the account the harness answers through, when it names one
  terminal?: HarnessAdapter;           // how attn runs the harness in a terminal; absent: it runs in none
  chat?: HarnessAdapter;               // how attn runs the harness in a chat; absent: it runs in none
}

// One adapter of a harness: how attn runs it in one kind of session.
model HarnessAdapter {
  offered: boolean;                    // false: the user turned the adapter off
  installation: HarnessInstallation;
  options: HarnessOptions;
  activity_effort?: string;            // the adapter's default effort for light-tier background tasks, when it sets one
}

// An account a harness answers through, under the id a chat adapter lists
// it by. logo is the hash harness_logo answers with its mark.
model HarnessProvider {
  id: string;
  name: string;
  logo?: string;
}

// What a harness can do, as its adapter states it.
model HarnessOptions {
  resume: boolean;
  yolo: boolean;
  auto_approve: boolean;               // automations can run on it
  auto_approve_unreviewed: boolean;    // its automations accept tool calls without a reviewer
  automation_executable: boolean;      // an automation may name its own executable for this harness
  initial_prompt: boolean;
  launch_instructions: boolean;
  model_pin: boolean;
  effort_pin: boolean;
  discovery: boolean;                  // exposes model discovery
  context_cap: boolean;
  advisor: boolean;                    // a launch can name a second model the agent consults
  executable_setting: boolean;         // the user can name its program in the <id>_<kind>_executable setting
  one_shot: boolean;                   // answers headless tasks and model calls
  activity: boolean;                   // attn reads its conversations for activity lines
  keeps_conversations: boolean;        // attn keeps copies of this harness's conversations at the home
}

// Every harness of the home, sent after initial_state and again when one changes.
model HarnessCatalogMessage {
  event: "harness_catalog";
  harnesses: Harness[];
}

model HarnessLogoMessage {
  cmd: "harness_logo";
  request_id: string;
  hash: string;
}

// An SVG body drawn in currentColor inside a square view box of side view.
model HarnessLogo {
  view: float64;
  body: string;
}

model HarnessLogoResultMessage {
  event: "harness_logo_result";
  request_id: string;
  success: boolean;
  error?: string;
  logo?: HarnessLogo;
}

model DelegationPreferencesGetMessage {
  cmd: "delegation_preferences_get";
  request_id: string;
}

model DelegationPreferencesSaveMessage {
  cmd: "delegation_preferences_save";
  request_id: string;
  preferences: DelegationPreferences;
  install_workflow_skill?: boolean;
}

model DelegationPreferencesResultMessage {
  event: "delegation_preferences_result";
  request_id: string;
  success: boolean;
  error?: string;
  preferences?: DelegationPreferences;
  templates?: DelegationRole[];
  expanded_roles?: DelegationRole[];
  workflow_skill_paths?: string[];
}

model DelegationPreferencesChangedMessage {
  event: "delegation_preferences_changed";
  revision: safeint;
}

model HarnessModelsMessage {
  cmd: "harness_models";
  request_id: string;
  harness: string;
  kind: SessionKind;                   // the adapter whose models to list
  refresh?: boolean;
  renew?: boolean;                     // answer first, then refresh in the background
  machine_models?: boolean;            // list the machine's own models, not the selected profile's, for a setting every profile shares
}

model HarnessModelsChangedMessage {
  event: "harness_models_changed";
  harness: string;
  kind: SessionKind;
}

// An outpost tells the home that the models or connections of one of its
// harnesses changed, so the home's clients read them again.
@extension("x-on", #{ home: true })
model HarnessModelsReportMessage {
  cmd: "harness_models_report";
  harness: string;
  kind: SessionKind;
}

// Reads every machine of the home.
model MachinesReadMessage {
  cmd: "machines_read";
  request_id: string;
}

model MachinesReadResultMessage {
  event: "machines_read_result";
  request_id: string;
  success: boolean;
  error?: string;
  machines: MachineReading[];
}

model MachineProcessesResultMessage {
  event: "machine_processes_result";
  request_id: string;
  success: boolean;
  error?: string;
  processes?: MachineProcesses;
}

model MachineLoadResultMessage {
  event: "machine_load_result";
  request_id: string;
  success: boolean;
  error?: string;
  load?: MachineLoad;
}

model MachineSignalResultMessage {
  event: "machine_signal_result";
  request_id: string;
  success: boolean;
  error?: string;
}

model HarnessModelsResultMessage {
  event: "harness_models_result";
  request_id: string;
  success: boolean;
  error?: string;
  models: HarnessModel[];
  detail: string;
  tier_defaults: TierDefaults;
}

model DelegationRolesResult {
  revision: safeint;
  roles: DelegationRole[];
  fallback?: DelegationFallback;
  guidance: string;
}

enum DelegationPreferencesOrigin {
  settings,
  cli,
}

model DelegationPreferencesRevision {
  preferences: DelegationPreferences;
  restores?: safeint;
  origin?: DelegationPreferencesOrigin;
  message?: string;
  created_at?: string;
  changes: string[];
}

model DelegationPreferencesHistoryResult {
  revisions: DelegationPreferencesRevision[];
}

// DelegateRolesResult answers delegate roles: the roles agents choose from.
// text is the list as the CLI prints it, present when the call asked to render.
model DelegateRolesResult {
  ...DelegationRolesResult;
  text?: string;
}

// DelegateRolesShowResult answers delegate roles show with the saved table,
// which delegate roles apply takes. role is the one role asked for, with a
// maintained role's guidance filled in. text is the table, or that role, as the
// CLI prints it, present when the call asked to render.
model DelegateRolesShowResult {
  ...DelegationPreferences;
  role?: DelegationRole;
  text?: string;
}

// DelegateRolesHistoryResult answers delegate roles history. text is present
// when the call asked to render.
model DelegateRolesHistoryResult {
  ...DelegationPreferencesHistoryResult;
  text?: string;
}

// DelegateRolesChangeResult answers every command that saves a revision of the
// table. installed lists the skill folders delegate roles install wrote. text
// is present when the call asked to render.
model DelegateRolesChangeResult {
  ...DelegationPreferencesRevision;
  installed?: string[];
  text?: string;
}

enum DelegateAssignmentKind {
  new,
  seed,
}

model DelegateHandover {
  note?: string;
}

model DelegateAssignment {
  kind: DelegateAssignmentKind;
  brief?: string;
  seed_id?: string;
  handover?: DelegateHandover;
}

enum DelegateCheckoutKind {
  reuse,
  new_worktree,
  existing_branch_worktree,
}

model DelegateCheckout {
  kind: DelegateCheckoutKind;
  branch: string;
  from?: string;
  path?: string;
}

@extension("x-on", #{ home: true })
model DelegateMessage {
  profile_id?: ProfileRef;
  cmd: "delegate";
  request_id: string; // Stable caller-supplied idempotency key for one logical delegation
  source_session_id?: SessionID;
  host?: string;
  assignment: DelegateAssignment;
  cwd: string; // Empty when repo names the repository
  repo?: string; // host/owner/name or owner/name, found or cloned on the target machine
  cwd_base?: string;
  checkout?: DelegateCheckout;
  agent?: string;
  kind?: SessionKind; // With agent: absent is terminal. With neither: the caller's harness and kind
  label?: string;
  priority?: boolean;
  yolo_mode?: boolean;
  `model`?: string; // Pin the delegated agent's model (alias or full id); empty = agent default
  effort?: string; // Pin the delegated agent's reasoning effort; empty = agent default
  allow_worktree_reuse?: boolean; // Exceptional opt-in to share an existing worktree
  role?: string;
  choice?: string;
  fallback?: boolean;
  desktop?: string; // Desktop of the caller's profile for the delegate: shortcut digit, name or id; empty = beside the caller
  // The user's instructions for this task beyond the project's guidance.
  // Saved on the seed before the opening renders; absent keeps the seed's
  // current authorization.
  authorization?: string;
}

model SeedHandoverRequest {
  seed_id: string;
  handoff?: string;
  expected_rev: safeint;
  note_id?: string; // Reserved recovery identity for a new handoff note.
}

@extension("x-on", #{ home: true })
model DelegateStatusMessage {
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
  cmd: "delegate_status";
  id: string; // Request id or daemon-issued operation id
  wait_past?: string; // The updated_at the caller last saw; the reply waits until the operation changes from it or settles
}

// List the notes whose body links to `path` (root-absolute markdown links).
model NotebookBacklinksMessage {
  cmd: "notebook_backlinks";
  path: string;
  request_id?: string; // set by the WS frontend for result correlation
}

// JournalAppendResult echoes where the entry landed: rel_path is the
// notebook-relative path (journal/<date>.md) and hash is the file's content hash
// after the append.
model JournalAppendResult {
  rel_path: string;
  hash: string;
}

// ArtifactVersionSummary is one published version of an artifact.
model ArtifactVersionSummary {
  version: int32;
  bytes: int32;
  states: string[];
  width?: int32; // the design width the publisher gave
  published_by?: string; // the session that published it
  published_at: string; // ISO timestamp
}

// ArtifactSummary is an artifact as its latest version shows it.
model ArtifactSummary {
  id: string;
  name: string;
  address: string; // attn://artifact/<id>, the link an ask gives
  owner_seed_id?: string;
  owner_session_id?: string;
  version: int32;
  bytes: int32; // the latest version's size
  kept_bytes: int32; // every kept version's size together
  states: string[];
  width?: int32;
}

model ArtifactPublishResult {
  artifact: ArtifactSummary;
  unchanged: boolean; // the bytes were the latest version's, so nothing was added
  warnings: string[];
  url: string; // the artifact on the publishing machine's daemon, for a browser or curl there
}

model ArtifactListResult {
  artifacts: ArtifactSummary[];
}

model ArtifactShowResult {
  artifact: ArtifactSummary;
  versions: ArtifactVersionSummary[];
}

model ArtifactWithdrawResult {
  artifact: ArtifactSummary;
}

// A box in CSS pixels of the window the artifact was seen in.
model ArtifactBox {
  x: int32;
  y: int32;
  width: int32;
  height: int32;
}

model ArtifactWindow {
  width: int32;
  height: int32;
}

// One comment: the picked element's visible text, a short CSS path to it and
// its box, as the artifact's page reported them, and the words the user typed
// in attn's own box.
// The user's words on a spot of the version of an artifact they picked it on.
model ArtifactComment {
  version: int32;
  text: string;
  path: string;
  box: ArtifactBox;
  words: string;
}

// The user sends comments on spots of versions of an artifact, seen in window.
// The home types them as one message into the conversation of whoever tends
// the seed that owns the artifact, else of the session that published its
// latest version, and refuses them when neither can receive them.
model ArtifactCommentMessage {
  cmd: "artifact_comment";
  request_id: string;
  artifact_id: string;
  window: ArtifactWindow;
  comments: ArtifactComment[];
}

model ArtifactCommentResultMessage {
  event: "artifact_comment_result";
  request_id: string;
  success: boolean;
  error?: string;
}

model DocReadResult {
  path: string;
  format: string; // "attndoc" | "markdown"
  content: string;
  stamp: string;
  rev?: int32;
  block_ids?: string[];
}

model DocEditResult {
  path: string;
  outcome: string; // "applied" | "suggested" | "dry_run"
  hash?: string;
  stamp?: string;
  suggestion?: string;
  dry_run?: boolean;
  affected_blocks?: string[];
  preview?: string;
}

model DocPatchResult {
  path: string;
  stamp: string;
  rev?: int32;
  dry_run?: boolean;
  applied_ops: int32;
  affected_blocks?: string[];
  preview?: string;
}

model DocCommentResult {
  path: string;
  thread_id: string;
  anchored: boolean;
}

model DocReplyResult {
  path: string;
  thread_id: string;
  message_id: string;
  resolved: boolean;
}

model DocThreadsResult {
  path: string;
  policy: string;
  collaborators: LiveDocAuthor[];
  threads: LiveDocThread[];
}

// Task status surface: list the durable job queue's records, and retry a
// failed/dead one. state and kind are plain strings (not enums) so the on-disk
// record stays self-describing and a new TypeSpec enum cannot trip the quicktype
// identical-enum-merge that drops a generated export.
model TaskListMessage {
  cmd: "task_list";
  request_id?: string; // set by the WS frontend to correlate the result event
}

// Check whether each of several paths exists under the root, in one round trip,
// so a note asks about all of its links at once.
model FsExistsManyMessage {
  cmd: "fs_exists_many";
  paths: string[];
  root?: string; // Absolute directory to operate under; omitted/empty = the notebook root.
  request_id?: string;
}

model TaskRetryMessage {
  cmd: "task_retry";
  request_id?: string; // set by the WS frontend for result correlation
  task_id: string;
}

// Page the analytics outbox, newest first. before_id is the id of the last row
// already shown; stream filters to one stream.
model ListAnalyticsRecordsMessage {
  cmd: "list_analytics_records";
  request_id?: string;
  stream?: string;
  before_id?: safeint;
  limit: int32;
}

// How much the analytics outbox holds on this machine.
model GetAnalyticsStatusMessage {
  cmd: "get_analytics_status";
  request_id: string;
}

// records and bytes cover every outbox row; bytes counts the stored record
// text. waiting counts rows not yet sent. last_sent_at is when the newest sent
// row still kept went to attn-ingest. last_refusal says why the last upload
// failed, naming the limit when attn-ingest refused it; it clears once a batch
// is accepted. ingest_url is where uploads go; ingest_off_reason says why a
// non-production instance uploads nowhere.
model GetAnalyticsStatusResultMessage {
  event: "get_analytics_status_result";
  request_id: string;
  success: boolean;
  error?: string;
  records: safeint;
  bytes: safeint;
  waiting: safeint;
  last_sent_at?: string;
  last_refusal?: string;
  ingest_url: string;
  ingest_off_reason?: string;
}

// Delete everything attn-ingest holds for this install, then start a new
// install: a new install id, token and subject secret. When attn-ingest cannot
// be reached, nothing changes and the error says so. When this machine's token
// file is damaged, attn-ingest cannot be told which install to delete: a new
// install starts, and server_copy_kept says that the old one's data stays there.
model ForgetAnalyticsInstallMessage {
  cmd: "forget_analytics_install";
  request_id: string;
}

model ForgetAnalyticsInstallResultMessage {
  event: "forget_analytics_install_result";
  request_id: string;
  success: boolean;
  server_copy_kept?: boolean;
  error?: string;
}

// Delete every analytics outbox row on this machine, and the selected
// profile's dismissed vents.
model ClearAnalyticsRecordsMessage {
  cmd: "clear_analytics_records";
  request_id: string;
}

model ClearAnalyticsRecordsResultMessage {
  event: "clear_analytics_records_result";
  request_id: string;
  success: boolean;
  error?: string;
  records: safeint;
  vents: safeint;
}

// Record one app action or CLI outcome in the analytics outbox. No reply; the
// daemon drops it while analytics.enabled is off. props holds code-defined
// values only (ids, kinds, counts), never user text.
@extension("x-on", #{ here: true })
model RecordAnalyticsMessage {
  cmd: "record_analytics";
  stream: string; // app or cli
  name: string;
  props?: Record<unknown>;
  // The session a cli record is about once the caller's terminal no longer
  // names one, as after the session closed itself.
  session_id?: SessionID;
}

// Fields the CLI adds to every frame it writes to the daemon socket.
// caller_id is the caller's ATTN_TERMINAL_ID.
model SocketCaller {
  caller_id?: TerminalID;
}

// Notifications surface: a feed of durable notifications for the client's
// selected profile. A notification belongs to one profile, such as a Notebook
// conflict in a folder that profile uses, or to none, which every profile sees.
// The frontend lists them, marks them read, and re-lists on
// notifications_updated; the unread count drives a sidebar badge.
model NotificationListMessage {
  cmd: "notification_list";
  request_id?: string; // set by the WS frontend to correlate the result event
}

// Mark notifications read. notification_id marks that one; when absent, ALL
// unread notifications are marked read ("mark all read").
model NotificationMarkReadMessage {
  cmd: "notification_mark_read";
  request_id?: string; // set by the WS frontend for result correlation
  notification_id?: string;
}

// ============================================================================
// Generic filesystem surface (fs_*). A plain view over the configurable root
// (the notebook.root setting): list a directory, read a file, write a file with
// a hash-CAS contract. It is NOT .md-aware or PARA-aware: it surfaces files and
// directories as they are on disk, so the UI can render a real folder tree over
// arbitrary content. The exception is another profile's Notebook: fs_list,
// fs_read, fs_write, fs_index and fs_watch refuse a root or path in it,
// fs_exists and fs_exists_many answer that it does not exist, and a list, an
// index or fs_changed of a folder around it leaves it out. This is how the app
// reads and writes the Notebook; notebook_backlinks answers the one question
// that needs the notes' links.
// ============================================================================

// List the immediate children (files and subdirectories) of one directory under
// the root. SHALLOW by design: a tree UI expands lazily, one readdir per node.
model FsListMessage {
  cmd: "fs_list";
  path?: string; // omitted/"" = the root directory itself
  root?: string; // Absolute directory to operate under; omitted/empty = the notebook root.
  request_id?: string; // set by the WS frontend to correlate the result event
}

model FsReadMessage {
  cmd: "fs_read";
  path: string;
  root?: string; // Absolute directory to operate under; omitted/empty = the notebook root.
  request_id?: string; // set by the WS frontend to correlate the result event
}

model FsWriteMessage {
  cmd: "fs_write";
  path: string;
  content: string;
  base_hash?: string; // omitted = create-only; present = hash-CAS edit
  root?: string; // Absolute directory to operate under; omitted/empty = the notebook root.
  // The profile the edit was made in; omitted = the one the client shows. Only the authenticated attn app
  // may name another, so that an edit made just before a profile switch is still saved.
  profile_id?: ProfileID;
  request_id?: string; // set by the WS frontend to correlate the result event
}

// Check whether a path exists under the root, without reading it. Used to flag
// in-notebook markdown links that point at a missing note.
model FsExistsMessage {
  cmd: "fs_exists";
  path: string;
  root?: string; // Absolute directory to operate under; omitted/empty = the notebook root.
  request_id?: string; // set by the WS frontend to correlate the result event
}

// Subscribe this client to fs_changed broadcasts for a root or one direct-child
// file under it. Starts a live watcher on the first subscriber for each
// (root, path) pair (reusing an active recursive watcher on root when present),
// refcounted per client so multiple subscribers or repeat calls share one
// watcher. The notebook root is always watched already, so a valid fs_watch on
// it is a success no-op. Pair with fs_unwatch using the same root and path when
// the client no longer needs live updates.
model FsWatchMessage {
  cmd: "fs_watch";
  root?: string; // Absolute directory to operate under; omitted/empty = the notebook root.
  path?: string; // Direct-child filename within root to watch non-recursively (no "/" or leading "."). Omitted or empty watches root recursively.
  request_id?: string; // set by the WS frontend to correlate the result event
}

// Drop this client's subscription from fs_watch for a (root, path) pair. The
// watcher closes once no client holds it open (including on client disconnect).
// Unwatching a pair this client never watched is a success no-op.
model FsUnwatchMessage {
  cmd: "fs_unwatch";
  root?: string; // Absolute directory to operate under; omitted/empty = the notebook root.
  path?: string; // Direct-child filename passed to fs_watch. Omitted or empty unwatches only a recursive root watch.
  request_id?: string; // set by the WS frontend to correlate the result event
}

// Bounded recursive file index of a root, for the ⌘P finder. No
// client-controlled limit — the entry cap is a server-side constant
// (maxFsIndexEntries). Root resolution goes through the same resolveFsRoot
// chokepoint as every other fs_* command, so an explicit root is gated on the
// authenticated app client.
model FsIndexMessage {
  cmd: "fs_index";
  root?: string; // Absolute directory to operate under; omitted/empty = the notebook root.
  // Restrict the index to these file extensions, without leading dots and
  // case-insensitive (e.g. ["md", "markdown"]). Omitted/empty indexes every
  // file. The entry cap applies AFTER filtering, so a markdown-only index
  // cannot be truncated by unrelated files.
  extensions?: string[];
  request_id?: string; // set by the WS frontend to correlate the result event
}

// ---- Live documents ----
// A live document is a Notebook markdown file the daemon holds open while an
// editor shows it, as text plus who wrote each span. The daemon sequences every
// change into revs and sends each one to the document's clients only, as
// entries of live_doc_ops. The shapes match internal/livedoc's JSON, which the
// app's notebook/live.rs reads.

// Open a Notebook markdown file as a live document. Answered with
// live_doc_snapshot carrying request_id. Opening a document this connection
// already holds answers a fresh snapshot.
model LiveDocOpenMessage {
  cmd: "live_doc_open";
  path: string; // markdown file path: relative to the connection's Notebook root, or absolute (local or on host)
  host?: string; // omitted/empty = home machine; outpost id for a remote file
  request_id?: string;
  since_rev?: int32;
  pending_op_id?: string;
}

model DocCollabGetMessage {
  cmd: "doc_collab_get";
  request_id: string;
  path: string;
  host?: string;
}

model DocCollabSetMessage {
  cmd: "doc_collab_set";
  request_id: string;
  path: string;
  host?: string;
  active: boolean;
  collaborators?: SessionID[];
  policy?: string; // "suggest_on_yours" | "suggest_all" | "apply_all"
}

model DocCollabResultMessage {
  event: "doc_collab_result";
  request_id: string;
  ok: boolean;
  path: string;
  host?: string;
  collab?: LiveDocCollab;
  hash?: string;
  error?: string;
}

model DocCollabChangedMessage {
  event: "doc_collab_changed";
  path: string;
  host?: string;
  collab: LiveDocCollab;
  hash?: string;
}

model DocThreadActMessage {
  cmd: "doc_thread_act";
  request_id: string;
  doc: string;
  client: string;
  act: string; // "open" | "reply" | "resolve" | "publish"
  base?: int32;
  thread_id?: string;
  thread_ids?: string[];
  start?: int32;
  end?: int32;
  quote?: string;
  kind?: string; // "comment" | "question"
  text?: string;
  resolved?: boolean;
  pending?: boolean;
  send_now?: boolean;
}

model DocThreadActResultMessage {
  event: "doc_thread_act_result";
  request_id: string;
  ok: boolean;
  thread_id?: string;
  sequenced?: boolean;
  delivered?: int32;
  error?: string;
}

// Stop showing a live document: client is the id the open's snapshot named.
// The last close, or the drop of the connection of the last client, writes the
// document out and evicts it.
model LiveDocCloseMessage {
  cmd: "live_doc_close";
  doc: string;
  client: string;
}

// The user's typing, from the open whose snapshot named client: each open is
// its own client, so two editors on one connection type independently.
// op.base is the rev the op was made against: at least the rev that confirmed
// this client's previous op, so a client keeps one op in flight. The daemon
// transforms the op over the entries since its base and confirms it with a
// live_doc_ops entry carrying op.id and this client's id.
model LiveDocOpMessage {
  cmd: "live_doc_op";
  doc: string;
  client: string;
  `op`: LiveDocOp;
}

// Mark edits reviewed: each becomes an entry, which drops the edit's removed
// text and keeps its spans.
model LiveDocReviewMessage {
  cmd: "live_doc_review";
  doc: string;
  client: string;
  edits: string[];
}

// Take an unreviewed edit out: its text goes and the text it removed comes
// back with its authors.
model LiveDocRevertMessage {
  cmd: "live_doc_revert";
  doc: string;
  client: string;
  edit: string;
}

model DocBlockOpenMessage {
  cmd: "doc_block_open";
  path: string;
  host?: string;
  seed_id?: string;
  request_id?: string;
  since_rev?: int32;
  pending_op_id?: string;
}

model DocBlockCloseMessage {
  cmd: "doc_block_close";
  doc: string;
  client: string;
}

model DocBlockOpMessage {
  cmd: "doc_block_op";
  doc: string;
  client: string;
  op_id: string;
  base_rev: int32;
  ops_json: string;
}

model DocBlockCommentMessage {
  cmd: "doc_block_comment";
  request_id: string;
  doc: string;
  client: string;
  block_id?: string;
  start?: int32;
  end?: int32;
  quote?: string;
  kind?: string;
  text: string;
}

model DocBlockReplyMessage {
  cmd: "doc_block_reply";
  request_id: string;
  doc: string;
  client: string;
  thread_id: string;
  text: string;
  resolve?: boolean;
}

enum DocConvertTarget {
  attndoc,
  markdown,
}

model DocConvertMessage {
  cmd: "doc_convert";
  request_id: string;
  path: string;
  host?: string;
  target: DocConvertTarget;
}

model DocCopyToNotebookMessage {
  cmd: "doc_copy_to_notebook";
  request_id: string;
  path: string;
  host?: string;
  notebook_path?: string;
}

model DocExportMarkdownMessage {
  cmd: "doc_export_markdown";
  request_id: string;
  path: string;
  host?: string;
}

model DocumentRefineMessage {
  cmd: "document_refine";
  request_id: string;
  action: LiveDocRefineAction;
  ask?: string;
  before: string;
  passage: string;
  after: string;
}

model DocumentRefineResultMessage {
  event: "document_refine_result";
  request_id: string;
  ok: boolean;
  alternatives?: string[];
  error?: string;
}

// Ask a model to refine the passage start..end of the client's text at rev
// base. The daemon adds the suggestion with the id the client chose, pending,
// as a suggest entry, and another suggest entry makes it ready or failed when
// the model answers. Refused with live_doc_refused naming suggestion when the
// running model calls are at attn's limit.
model LiveDocRefineMessage {
  cmd: "live_doc_refine";
  doc: string;
  client: string;
  suggestion: string;
  base: int32;
  start: int32;
  end: int32;
  action: LiveDocRefineAction;
  ask?: string; // the user's words, for action ask or to change the ask
}

enum LiveDocSuggestionAct {
  accept, // a ready suggestion's alternative becomes an edit, already reviewed
  dismiss,
  retry, // ask again for the passage's text now, with ask when given
}

model LiveDocSuggestionMessage {
  cmd: "live_doc_suggestion";
  doc: string;
  client: string;
  suggestion: string;
  act: LiveDocSuggestionAct;
  alternative?: int32; // accept: which alternative, the first when absent
  ask?: string; // retry: the new ask
}

model DelegateWorktreeRequest {
  repo?: string;
  branch: string;
  path?: string;
  starting_from?: string;
  // Attach the saved branch instead of creating it from starting_from.
  existing_branch?: boolean;
}

@extension("x-on", #{ home: true })
model QueryMessage {
  cmd: "query";
  filter?: string;
}

// Names the session the caller's terminal shows in the response's
// caller_session_id, which the reply omits when that terminal shows no session.
@extension("x-on", #{ here: true })
model CallerSessionMessage {
  cmd: "caller_session";
  ...SocketCaller;
}

// SettleTurnMessage is the user closing the turn a session opened. No state
// transition removes a session from the queue: an agent stays there, running or
// not, until the user settles its turn (or auto-settle does it for them), the
// agent settles a turn it opened itself, or, with quiet notifications on, a
// notification starts it working again. Fire-and-forget; the daemon broadcasts
// the session afterwards.
model SettleTurnMessage {
  cmd: "settle_turn";
  session_id: SessionID;
  // Set, the home answers with command_outcome once the command has ended.
  request_id?: string;
}

// An agent opening or settling its own turn (`attn turn`). Open asks for the
// user: called while the agent works, the turn opens when that run stops; called
// while it is stopped, the turn opens now. Settle closes only a turn the agent
// opened itself. With the queue flow off both do nothing.
enum AgentTurnAction {
  open,
  settle,
}

// What an agent turn command did.
enum AgentTurnOutcome {
  opens_at_stop,  // The turn opens when the agent's current run stops.
  opened,         // The turn is open now.
  snoozed,        // The user snoozed the agent; its turn opens once the snooze ends and the agent has stopped.
  settled,        // The turn the agent opened is closed.
  withdrawn,      // The turn was going to open at the stop; it no longer will.
  not_open,       // No turn was open; nothing changed.
  hidden,         // The user sees none of the bot's words from its current turn.
}

model AgentTurnResult {
  outcome: AgentTurnOutcome;
}

// The card chat place placed: its row's id in the chat.
model ChatPlaceResult {
  id: string;
}

@extension("x-on", #{ home: true })
model SetSessionPriorityMessage {
  cmd: "set_session_priority";
  session_id: SessionID;
  priority: boolean;
  // Set, the home answers with command_outcome once the command has ended.
  request_id?: string;
}

// SnoozeTurnMessage defers a session until an instant: it closes any open turn
// and stops the next one from opening before then. Snooze is available on any
// agent, not only one that currently owes a turn, so a run you already know you
// do not want handed back can be deferred before it finishes.
//
// `until` is an absolute ISO instant computed by the client, because "tomorrow"
// and "Monday" are calendar questions that need the user's timezone, which the
// daemon does not have. Fire-and-forget.
@extension("x-on", #{ home: true })
model SnoozeTurnMessage {
  cmd: "snooze_turn";
  caller_session_id?: SessionID;
  session_id: SessionID;
  until: string;
  // Set, the home answers with command_outcome once the command has ended.
  request_id?: string;
}

// WaitSessionMessage asks the session's agent to wait until an instant: the
// daemon types a prompt into the session, and the agent sets a wait on the seed
// it tends with that deadline, which closes the session. `until` is computed
// by the client for the same reason as a snooze's.
model WaitSessionMessage {
  cmd: "wait_session";
  session_id: SessionID;
  until: utcDateTime;
  // Set, the home answers with command_outcome once the command has ended.
  request_id?: string;
}

// WakeTurnMessage ends a snooze early. It clears the deadline; whether a turn
// then opens depends on the state the agent is in at that instant, which is the
// daemon's call. Fire-and-forget.
@extension("x-on", #{ home: true })
model WakeTurnMessage {
  cmd: "wake_turn";
  caller_session_id?: SessionID;
  session_id: SessionID;
  // Set, the home answers with command_outcome once the command has ended.
  request_id?: string;
}

model CancelCountdownMessage {
  cmd: "cancel_countdown";
  session_id: SessionID;
  // Set, the home answers with command_outcome once the command has ended.
  request_id?: string;
}

@extension("x-on", #{ home: true })
model QueryPRsMessage {
  cmd: "query_prs";
  filter?: string;
}

@extension("x-on", #{ home: true })
model MutePRMessage {
  cmd: "mute_pr";
  id: string;
}

@extension("x-on", #{ home: true })
model MuteRepoMessage {
  cmd: "mute_repo";
  repo: string;
}

model MuteAuthorMessage {
  cmd: "mute_author";
  author: string;
}

@extension("x-on", #{ home: true })
model CollapseRepoMessage {
  cmd: "collapse_repo";
  repo: string;
  collapsed: boolean;
}

@extension("x-on", #{ home: true })
model QueryReposMessage {
  cmd: "query_repos";
  filter?: string;
}

@extension("x-on", #{ home: true })
model QueryAuthorsMessage {
  cmd: "query_authors";
}

@extension("x-on", #{ home: true })
model FetchPRDetailsMessage {
  cmd: "fetch_pr_details";
  id: string;
}

model RefreshPRsMessage {
  cmd: "refresh_prs";
}

model ClearWarningsMessage {
  cmd: "clear_warnings";
}

model PRVisitedMessage {
  cmd: "pr_visited";
  id: string;
}

@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model CreateWorktreeMessage {
  cmd: "create_worktree";
  host?: string;
  owner?: DelegationWorktreeOwner;
  main_repo: string;
  branch: string;
  path?: string;
  starting_from?: string;  // Branch to create worktree from (default: current HEAD)
  request_id?: string;
}

@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model DeleteWorktreeMessage {
  cmd: "delete_worktree";
  host?: string;
  path: string;
  // Save the worktree's unfinished changes to local Git first: the token of the preview a refused delete answered.
  save_changes?: string;
  // Close the asking profile's sessions working in it first. Without it, a worktree they work in is refused as in_use. A session of another profile keeps it as kept either way.
  close_sessions?: boolean;
  profile?: ProfileRef; // The profile asking; the caller's session decides when it has one
  by?: ActorRef; // Who deletes it, on the way to its machine. The daemon sets it.
  request_id?: string;
}

// A machine about to remove a worktree asks the home, which owns the Garden,
// which open seeds the worktree serves and whether its branch must stay.
@extension("x-on", #{ home: true })
model WorktreeRemovalPrepareMessage {
  cmd: "worktree_removal_prepare";
  main_repo: string;
  path: string;
  branch: string;
}
model WorktreeRemovalPlan {
  seeds: string[];
  keep_branch: boolean;
}

// A machine reading its worktrees asks the home, which owns the sessions and
// the Garden, where attn worked on that machine: the directories its sessions
// used, the sessions open now, and where seeds last ran. Paths are the
// machine's own, for it to resolve; the answer names no session or seed title.
@extension("x-on", #{ home: true })
model WorktreeWorkMessage {
  cmd: "worktree_work";
}
model WorktreeWork {
  session_uses: WorktreeSessionUse[];
  live_sessions: WorktreeLiveSession[];
  seed_executions: WorktreeSeedExecution[];
}
// A machine's sweep asks the home when it may first remove a worktree there.
// The home tells the user in one notification for each machine, when the
// machine first names worktrees that would go, and answers with the time from
// which they may. `at` is absent while the machine has named none.
@extension("x-on", #{ home: true })
model WorktreeSweepStartMessage {
  cmd: "worktree_sweep_start";
  removable: int32;
}
model WorktreeSweepStart {
  at?: string; // ISO timestamp
}
model WorktreeSessionUse {
  directory: SavedPath;
  profile_id: ProfileID;
  last_at?: string; // ISO timestamp
}
model WorktreeLiveSession {
  id: string;
  directory: SavedPath;
  last_seen?: string; // ISO timestamp
}
model WorktreeSeedExecution {
  cwd: SavedPath;
  repository_root: SavedPath;
  branch: string;
  // False for an execution older than machine records: it may have run on
  // any machine, so its paths are compared as written, never resolved.
  machine_known: boolean;
}

// A machine that removed a worktree tells the home, which owns the sessions,
// to close that machine's sessions under the path and note the removal on
// the seeds the plan named.
@extension("x-on", #{ home: true })
model WorktreeRemovedMessage {
  cmd: "worktree_removed";
  path: string;
  seeds?: string[];
  note?: string;
  by?: ActorRef; // Who deleted it, for the sessions that close with it. Nobody for attn itself.
}

// The Worktrees surface: every worktree of every repository attn tracks, read
// from the registry. Never runs git, so it answers at once however slow the
// repository is.
@extension("x-on", #[#{ machine: "machine" }, #{ here: true }])
model WorktreeListMessage {
  cmd: "worktree_list";
  main_repo?: string;
  limit?: int32;
  profile?: ProfileRef; // The profile asking, which sees the recovery of the saved worktrees it worked in
  machine?: string; // The machine whose worktrees this lists, by id; absent lists those where the request arrives
  request_id?: string; // set by the WS frontend to correlate the result event
}

model WorktreeListResult {
  worktrees: Worktree[];
  repositories: WorktreeRepository[];
  omitted: int32;
  saved?: SavedWorktree[];
}

model WorktreeRepository {
  main_repo: string;
  // The ref the merged ladder measures against, and where it came from.
  integration_branch?: string;
  integration_source?: string;
}

// Keep this worktree forever: the sweep names it pinned and never reclaims it.
@extension("x-on", #[#{ machine: "machine" }, #{ here: true }])
model WorktreeKeepMessage {
  cmd: "worktree_keep";
  path: string;
  keep: boolean;
  machine?: string; // The machine that has the worktree, by id; absent is where the request arrives
  profile?: ProfileRef; // The profile asking, which the home names for the machine that has the worktree
  request_id?: string; // set by the WS frontend to correlate the result event
}

model WorktreeKeepResult {
  worktree: Worktree;
}

@extension("x-on", #{ here: true })
model WorktreeSweepLogMessage {
  cmd: "worktree_sweep_log";
  main_repo?: string;
  limit?: int32;
  request_id?: string; // set by the WS frontend to correlate the result event
}

model WorktreeSweepLogResult {
  entries: WorktreeSweepEntry[];
  omitted: int32;
}

// What an idle or low-space cleanup would do to each tracked worktree now, and
// why it keeps the rest. Reading it changes nothing.
@extension("x-on", #{ here: true })
model WorktreeRemovalPreviewMessage {
  cmd: "worktree_removal_preview";
  request_id?: string; // set by the WS frontend to correlate the result event
}

model WorktreeRemovalPreview {
  decisions: WorktreeRemovalDecision[];
  volumes: WorktreeRemovalVolume[];
  idle_days: int32;
  // Work used this recently stays even while its volume is low on space.
  recent_floor_days: int32;
  // A volume with less free space than this is low on space.
  low_space_bytes: safeint;
}

enum WorktreeRemovalAction {
  keep,
  idle,
  low_space,
}

model WorktreeRemovalDecision {
  path: string;
  main_repo: string;
  branch?: string;
  action: WorktreeRemovalAction;
  reasons: string[];
  last_use_at?: string; // ISO timestamp
  // While kept only for its age, when the idle window ends.
  eligible_at?: string; // ISO timestamp
  // Disk space removing it frees, measured only for a worktree that would go.
  reclaimable_bytes?: safeint;
}

// How far a preview has come in reading the worktrees old enough to go,
// which reads every file in each; it streams before the preview's answer.
model WorktreeRemovalPreviewProgress {
  done: int32;
  total: int32;
  path: string; // The worktree it reads now
}

model WorktreeRemovalVolume {
  path: string;
  free_bytes: safeint;
}

// Put a saved worktree back at its path, without a session. Only a profile
// that worked there may, and only while its branch still points where it did.
@extension("x-on", #{ here: true })
model WorktreeRestoreMessage {
  cmd: "worktree_restore";
  path: string;
  generation?: string; // The save to restore when several name the path
  profile?: ProfileRef; // The profile asking; the caller's session decides when it has one
  request_id?: string;
}

// Drop what attn saved of a worktree, keeping its branch and whatever is at its
// path. Without confirm, or with a confirm that no longer matches, it answers
// with what discarding would lose and changes nothing.
@extension("x-on", #{ here: true })
model WorktreeDiscardMessage {
  cmd: "worktree_discard";
  path: string;
  generation?: string; // The save to discard when several name the path
  confirm?: string; // The token of the loss the person approved
  profile?: ProfileRef; // The profile asking; the caller's session decides when it has one
  request_id?: string;
}

model WorktreeDiscardResult {
  path: string;
  success: boolean;
  error?: string;
  reason_kind?: "needs_consent" | "conflict" | "pending" | "not_found" | "unauthorized" | "failed";
  loss?: WorktreeSavedLoss;
}

model WorktreeRestoreResult {
  path: string;
  success: boolean;
  error?: string;
  reason_kind?: "occupied" | "conflict" | "pending" | "not_found" | "unauthorized" | "failed";
  // The checkout that has the branch checked out, for a profile that worked there.
  occupied_by?: string;
}

// Ask for a refresh now instead of waiting for the tick. Returns as soon as the
// pass is queued; the rows update through worktree_state_changed.
@extension("x-on", #{ here: true })
model WorktreeRefreshMessage {
  cmd: "worktree_refresh";
  request_id?: string; // set by the WS frontend to correlate the result event
}

model WorktreeRefreshResult {
  queued: boolean;
}

@extension("x-on", #[#{ machine: "machine" }, #{ here: true }])
model GetSettingsMessage {
  cmd: "get_settings";
  request_id?: string;
  source_session_id?: SessionID;
  profile_id?: ProfileRef;
  key?: string;
  all?: boolean;
  machine?: string; // The machine whose own settings this reads, by id, answered with settings_read_result; absent reads where the request arrives
}

@extension("x-on", #{ setting: "key" })
model SetSettingMessage {
  cmd: "set_setting";
  source_session_id?: SessionID;
  profile_id?: ProfileRef;
  request_id?: string;
  key: string;
  value: string;
  machine?: string; // The machine whose own machine setting this sets, by id; absent sets it where the request arrives. Refused for a home setting
}

enum BroutFormat { json, toml }
// Replaces the home's brout document: its providers and routing list. A
// secret given as true keeps the stored one, unless the provider's base_url
// or protocol changed. Applying calls no provider.
@extension("x-on", #{ home: true })
model BroutApplyMessage {
  cmd: "brout_apply";
  request_id?: string;
  document: string; // a brout config.toml, or the document as JSON
  format: BroutFormat;
}
// Sends one small question to one model of the home's document.
@extension("x-on", #{ home: true })
model BroutTestMessage {
  cmd: "brout_test";
  request_id?: string;
  "model": string; // a model id such as typesafe/jev-latest
}
model BroutDocument {
  document: string;   // the stored document as JSON, with true for each secret
  toml: string;       // the same document as config.toml text
  ignored?: string[]; // the host fields of a TOML apply, which attn does not keep
}
model BroutTestResult {
  "model": string;
  status: safeint;    // the provider's answer, 200 when the model answered; 0 when none arrived
  error?: string;
  duration_ms: safeint;
}
model BroutTestResults {
  results: BroutTestResult[];
}
model BroutResultMessage {
  event: "brout_result";
  request_id: string;
  success: boolean;
  error?: string;
  field?: string;     // the field a refused apply names, as config.toml spells it, such as routing[1]
  apply?: BroutDocument;
  test?: BroutTestResult;
}

enum SettingScope { daemon, profile }
model SettingEntry {
  key: string;
  scope: SettingScope;
  description: string;
  value?: string;
  read_only?: boolean;
  set_at_home?: boolean; // a home setting on an outpost: reads return the home's copy, and a set goes to the home
  family?: boolean;
  notice?: string; // on a set: what the user should know about a write that succeeded, such as skill folders turning the Attn Stack off could not clean
}
model SettingsListResult {
  entries: SettingEntry[];
  profile?: string; // name of the profile whose values the profile-scoped entries show
  profile_unresolved?: string; // why profile-scoped entries were left out
}

model AddOutpostMessage { cmd: "add_outpost"; name: string; destination: string; }
model RemoveOutpostMessage { cmd: "remove_outpost"; id: string; }
model RepairOutpostMessage { cmd: "repair_outpost"; id: string; }
@extension("x-on", #{ home: true })
model ConnectOutpostInTerminalMessage { cmd: "connect_outpost_in_terminal"; id: string; request_id: string; }
@extension("x-on", #{ home: true })
model UpdateOutpostMessage { cmd: "update_outpost"; id: string; }

// Sent by `attn enrollment leave`: the daemon keeps only the copy from the home it is still enrolled to, stopping the terminals it ran for any other home and closing that home's bridge.
@extension("x-on", #{ here: true })
model DropOutpostCopyMessage { cmd: "drop_outpost_copy"; }

// Sent by `attn enrollment join`: this machine joins the home at the ssh destination by dialing it, under name, or
// this machine's own name when name is absent. The reply waits for the first dial's outcome and carries home_dial.
@extension("x-on", #{ here: true })
model JoinHomeMessage { cmd: "join_home"; destination: string; name?: string; }

// Sent by `attn enrollment status` on a machine that dials its home. The reply carries home_dial.
@extension("x-on", #{ here: true })
model HomeDialStatusMessage { cmd: "home_dial_status"; }

// Sent by the app on a connection that home_unreachable answered: the outpost dials its home at once, then closes
// the connection.
@extension("x-on", #{ here: true })
model RetryHomeMessage { cmd: "retry_home"; }

// Sent by `attn home move` and by Move on a machine's row in Settings: the home checks a move of the home role to
// the connected outpost machine (an id or a name) and, unless check is set, runs it. via is the ssh destination by
// which that machine reaches this one, needed when this machine stays reachable over ssh. The reply carries
// home_move; over the WebSocket it is home_move_result, naming request_id.
@extension("x-on", #{ home: true })
model HomeMoveMessage { cmd: "home_move"; machine: string; via?: string; check?: boolean; request_id?: string; }

// Sent by `attn home status` and by the app: this machine's latest move. The reply carries home_move; over the
// WebSocket it is home_move_result, naming request_id.
@extension("x-on", #{ here: true })
model HomeMoveStatusMessage {
  cmd: "home_move_status";
  request_id?: string;
  // wait answers with how the move this machine runs, or ran last since its daemon started, ended.
  wait?: boolean;
}

// Sent by `attn home rollback` and by Roll back and Cancel move in the app: this machine undoes its side of its
// latest move, restarting when the move had changed its database. A move that is wrapping up is cancelled. The reply carries home_move; over the WebSocket it is
// home_move_result, naming request_id.
@extension("x-on", #{ here: true })
model HomeMoveRollbackMessage { cmd: "home_move_rollback"; request_id?: string; }

// The answer to home_move, home_move_status or home_move_rollback sent over the WebSocket.
model HomeMoveResultMessage {
  event: "home_move_result";
  request_id: string;
  success: boolean;
  error?: string;
  home_move?: HomeMove;
}

// How far the move id has come. step is wrap-up (the home's agents finish), fence (changes stop), copy (the home goes
// to the target), build (the target builds its database) or commit (the two machines switch roles). During copy,
// bytes of the database and files have gone to the target out of total. During wrap-up, waiting lists the agents the
// move waits for, and those it no longer waits for, in the state each is in now.
model HomeMoveProgress {
  id: string;
  step: string;
  bytes?: safeint;
  total?: safeint;
  waiting?: HomeMoveAgent[];
}

// How far the move that request_id asked for has come.
model HomeMoveProgressMessage {
  event: "home_move_progress";
  request_id: string;
  ...HomeMoveProgress;
}

// One machine's side of a move of the home. step is none, checked, refused, checking, wrapping-up, staged, committing,
// committed, applied, done, rolling-back, rolled-back, aborted or cancelled; side is from on the machine that was the
// home and to on the target. agents: on a check, the home's agents that move with it; once the move has wrapped up,
// each in the state the wrap-up left it.
model HomeMove {
  id?: string;
  side?: string;
  step: string;
  from?: string;
  to?: string;
  error?: string;
  checks: HomeMoveCheck[];
  // Every home-bound path, as the move's checks found it on the target.
  paths: HomePath[];
  sleeps?: boolean; // The target is a Mac: while it sleeps, the home is down.
  // The home rolled the move back and runs no home role until the target is its outpost again, or a second
  // rollback stops the wait.
  waits_for_target?: boolean;
  agents?: HomeMoveAgent[];
}

// One of the home's agents a move wraps up: a crew member in session, or an automation's session that is working.
// state is in_session or writing_letter, then closed, for a crew member; running, then finished or stopped, for an
// automation's run. A stopped run's session ended before it settled. since is when the run's session started working.
model HomeMoveAgent {
  kind: HomeMoveAgentKind;
  name: string;
  session_id: SessionID;
  state: HomeMoveAgentState;
  since?: string;
  chief?: boolean; // The crew member is its profile's Chief, which starts again once the move ends.
}

enum HomeMoveAgentKind {
  crew,
  automation,
}

enum HomeMoveAgentState {
  in_session,
  writing_letter,
  closed,
  running,
  finished,
  stopped,
}

// A pre-flight check of a move; detail names the cause when ok is false.
// fix: on a failed check, the command on the target that fixes it, when the daemon knows one.
model HomeMoveCheck { name: string; ok: boolean; detail?: string; fix?: string; }

// A path in the home's own records that means "on the home's machine". record is crew or automation; id is the
// member's id or the automation's id, and name what the user calls it. field names the path in the record, such as
// cwd, awareness_dirs[0] or location.path; path is the path as stored.
// state is follows (the path is inside a Notebook folder, and to is the same path in the target's copy of it), same
// (it exists unchanged on the target) or missing. remote is the git remote of a missing folder, read on the old
// home. effect says what breaks while the path is missing, and fix is the command that changes the record.
model HomePath {
  record: string;
  id: string;
  name: string;
  field: string;
  path: string;
  state: string;
  to?: string;
  remote?: string;
  effect: string;
  fix: string;
}

// The fix list: the home-bound paths that don't exist on the home's machine. fix_seed is the profile's open seed
// attn home fix planted from the list, while it is open.
model HomePathsResult { paths: HomePath[]; fix_seed?: string; }

// What attn home fix did. seed is the profile's fix seed, with its step_slug. tender is who works on it: the crew
// member's name, or the new agent's session for a delegation. open says the seed was already open and tended, so
// nothing was handed off; session_id is the delegation's session.
model HomeFixResult {
  seed: string;
  step_slug: string;
  tender: string;
  open: boolean;
  session_id?: SessionID;
}

// Sent by the app when it reaches the home and on Check again: the home answers with its fix list as
// home_paths_result. The home also sends home_paths_result, without request_id, whenever a crew member, an
// automation or the projects folder changes.
@extension("x-on", #{ home: true })
model HomePathsMessage { cmd: "home_paths"; request_id?: string; }

model HomePathsResultMessage {
  event: "home_paths_result";
  request_id?: string;
  ...HomePathsResult;
}

// Sent by Fix with an agent under the fix list: the home runs attn home fix for the app's profile, handing the fix
// seed to the crew member whose id member names, or to a new agent on the home without it, and answers
// home_fix_result.
@extension("x-on", #{ home: true })
model HomeFixMessage { cmd: "home_fix"; request_id: string; member?: string; }

model HomeFixResultMessage {
  event: "home_fix_result";
  request_id: string;
  success: boolean;
  error?: string;
  result?: HomeFixResult;
}

// Sent by Choose folder… on a row of the fix list: the home saves path as the field of the record through the
// command the row's fix names, and answers home_path_set_result.
@extension("x-on", #{ home: true })
model HomePathSetMessage { cmd: "home_path_set"; request_id: string; record: string; id: string; field: string; path: string; }

model HomePathSetResultMessage {
  event: "home_path_set_result";
  request_id: string;
  success: boolean;
  error?: string;
}

// The dial from this machine to its home. state is dialing, bridged, refused or off.
model HomeDial {
  destination: string;
  state: string;
  last_error?: string;
}

model ListPluginsMessage {
  cmd: "list_plugins";
}

model InstallPluginMessage {
  cmd: "install_plugin";
  source: string;
  // Symlink a local source directory instead of copying it (attn plugin link).
  link?: boolean;
}

model UninstallPluginMessage {
  cmd: "uninstall_plugin";
  name: string;
}

// Restarts an installed plugin from its current files, running bun install first unless skip_install.
model ReloadPluginMessage {
  cmd: "reload_plugin";
  name: string;
  skip_install?: boolean;
}

// Installs a copied plugin again from the source it recorded and restarts it.
model UpdatePluginMessage {
  cmd: "update_plugin";
  name: string;
}

model RemovePluginMessage {
  cmd: "remove_plugin";
  name: string;
}

model SetPluginPriorityMessage {
  cmd: "set_plugin_priority";
  name: string;
  priority: int32;
}

model SetPluginEnabledMessage {
  cmd: "set_plugin_enabled";
  name: string;
  enabled: boolean;
}

model ApprovePRMessage {
  cmd: "approve_pr";
  id: string;
}

model MergePRMessage {
  cmd: "merge_pr";
  id: string;
  method: string; // "squash", "merge", "rebase"
}

@extension("x-on", #{ here: true })
model InjectTestPRMessage {
  cmd: "inject_test_pr";
  pr: PR;
}

@extension("x-on", #{ here: true })
model InjectTestSessionMessage {
  cmd: "inject_test_session";
  session: Session;
  unplaced?: boolean; // Leave it without a pane, as a session no launch placed; its terminal is its id.
}

model GetRecentLocationsMessage {
  cmd: "get_recent_locations";
  limit?: int32;  // Default 20
  home_only?: boolean;  // only the home machine's recents, limited after filtering
  request_id?: string;
}

model CommandUsage {
  command_id: string;
  score: float64;
  last_used_at: string;
}

model GetCommandUsageMessage {
  cmd: "get_command_usage";
  request_id: string;
  profile_id: ProfileID;
}

model RecordCommandUsageMessage {
  cmd: "record_command_usage";
  request_id: string;
  profile_id: ProfileID;
  command_id: string;
}

// Recently touched files, for the ⌘P markdown opener. A file's rank adds its
// use, which every touch raises and time decays, to a boost for its latest
// touch that fades within the hour, so a file an agent just edited comes first.
// Before answering, the home asks each machine whether its files still exist
// and forgets the ones that don't; the files of an outpost it cannot reach come
// back unchecked.
model RecentFilesMessage {
  cmd: "recent_files";
  limit?: int32;  // Per machine; default 20
  request_id?: string;
}

// Lists one directory. Directories are always returned; extensions adds regular
// files with those extensions (no dots, e.g. ["md"]) to the listing. Asking for
// files exposes document names rather than just tree shape, so that variant is
// restricted to the authenticated app client. A directory in another profile's
// Notebook is refused, and a directory around it leaves it out.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model BrowseDirectoryMessage {
  cmd: "browse_directory";
  host?: string;
  profile_id?: ProfileID; // The home sets it to the profile the asking client shows
  input_path: string;
  extensions?: string[];
  request_id?: string;
}

// A command asks the machine its caller runs on to resolve the paths, the
// evidence and the commit the caller named, against the caller's folder.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model InspectCallerPathsMessage {
  cmd: "inspect_caller_paths";
  host?: string;
  folder: string;
  // The folder is the one the caller's session started in, not a working
  // directory the caller named.
  session_folder?: boolean;
  paths?: CallerPath[];
  evidence?: string[];
  commit?: string;
  // The caller's Git variables that select the repository the commit resolves
  // in, as the CLI's run_command carries them.
  @extension("goJSONSchema", #{ type: "map[string]string", nillable: true })
  git_environment?: Record<string>;
}

// A path a command argument names. When the caller's session folder resolves
// it, a destination need not exist but the folder that receives it must.
model CallerPath {
  arg: string;
  value: string;
  destination?: boolean;
}

// What the caller's machine found, in the order asked. paths holds each path
// resolved against the caller's folder; one that is absolute or starts with ~
// comes back as given. evidence holds the resolved path of each local file and
// every other value as given. problems refuse the call. absent lists the
// relative paths that do not exist, which a later refusal adds to its message.
model CallerPaths {
  paths: string[];
  evidence: string[];
  commit?: string;
  problems: string[];
  absent: string[];
}

// Checks that a path on a machine is a readable folder and returns its clean
// absolute path (expanding ~).
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model InspectFolderMessage {
  cmd: "inspect_folder";
  host?: string;
  profile_id: ProfileID;
  path: string;
}

model InspectFolderResult {
  path?: string;
  error?: string;
}

// Asks the machine that holds the paths which of them it can no longer open,
// so the home forgets them from recent files.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model FindMissingFilesMessage {
  cmd: "find_missing_files";
  host?: string;
  paths: string[];
}

// The asked paths whose stat failed or did not answer in time.
model MissingFiles {
  missing: string[];
}

// Says whether a path exists, and whether it is a directory or a repository. A
// path in another profile's Notebook is refused.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model InspectPathMessage {
  cmd: "inspect_path";
  host?: string;
  profile_id?: ProfileID; // The home sets it to the profile the asking client shows
  path: string;
  request_id?: string;
}

@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model CreateWorktreeFromBranchMessage {
  cmd: "create_worktree_from_branch";
  host?: string;
  owner?: DelegationWorktreeOwner;
  main_repo: string;
  branch: string;
  path?: string;
  fetch?: boolean; // Fetch the branch from origin before checking it out
  request_id?: string;
}

model DelegationWorktreeOwner {
  token: string;
  recovering: boolean;
}
model WorktreeCreation {
  path: string;
  branch: string;
  error?: string;
}

@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model GetRepoInfoMessage {
  cmd: "get_repo_info";
  host?: string;
  repo: string;
  request_id?: string;
}

// Dual-surface (unix-socket/CLI `attn automation apply` + WS, the app
// editor's Save): the socket/CLI path applies unconditionally — "last writer
// wins," unchanged by this field addition. The WS path additionally supplies
// expected_id and expected_revision so the daemon can refuse a save that
// would silently fork the definition (an edited id — apply is keyed on the
// id *inside* the YAML) or silently clobber a concurrent apply (a stale
// revision) instead of persisting it; see Daemon.automationApplyWithGuards.
// Both are absent/zero when creating. request_id is optional, used only by
// WS for correlation, like automation_delete's below.
@extension("x-on", #{ home: true })
model AutomationApplyMessage {
  launch_desktop?: string; // own, an empty slot, or a desktop ref of the item's profile
  cmd: "automation_apply";
  definition_yaml: string;
  request_id?: string;
  // Socket requests use the caller session, an explicit profile, or the sole
  // live profile. WebSocket requests use the selected profile.
  profile_id?: ProfileRef;
  expected_id?: safeint;
  expected_revision?: int32;
  launch_desktop_name?: string;
  launch_desktop_setting?: LaunchDesktopSetting;
  source_session_id?: SessionID; // The calling agent; scopes the request to its profile.
}
@extension("x-on", #{ home: true })
model AutomationRunMessage { cmd: "automation_run"; definition_id: safeint; request_id: string; input_json?: string; pr_url?: string; profile_id?: ProfileRef; source_session_id?: SessionID; }

// Dual-surface (unix-socket `attn automation validate` + WS "Validate"
// button): runs exactly the checks automation_apply runs before persisting
// (Daemon.validateAutomationSpec) without writing anything. Deliberately not
// just a thinner call to ParseDefinitionYAML — see AutomationValidateResultMessage
// below for why a validate that skipped one of apply's checks would actively
// lie to the user.
@extension("x-on", #{ home: true })
model AutomationValidateMessage {
  cmd: "automation_validate";
  definition_yaml: string;
  request_id?: string;
}

@extension("x-on", #{ home: true })
model AutomationSchedulePreviewMessage {
  cmd: "automation_schedule_preview";
  request_id?: string;
  cron: string; // Empty when at is given.
  at?: string; // One local date and time in time_zone, such as 2026-12-23T09:00.
  time_zone: string;
}

// Dual-surface (unix-socket/CLI + WS), unlike automation_set_enabled below:
// mirrors automation_apply/automation_run's shape. request_id is optional
// because the WS path uses it for correlation but the socket/CLI path
// doesn't need one.
@extension("x-on", #{ home: true })
model AutomationDeleteMessage {
  cmd: "automation_delete";
  definition_id: safeint;
  request_id?: string;
  profile_id?: ProfileRef;
  source_session_id?: SessionID; // The calling agent; scopes the request to its profile.
}

// Same dual-surface shape as automation_delete above. Unlike delete, cleanup
// is disk-only (worktrees only; never rows or artifacts) and repeatable —
// see AutomationCleanupResultMessage's cleaned/kept_dirty/kept_active fields.
@extension("x-on", #{ home: true })
model AutomationCleanupMessage {
  cmd: "automation_cleanup";
  definition_id: safeint;
  request_id?: string;
  profile_id?: ProfileRef;
  source_session_id?: SessionID; // The calling agent; scopes the request to its profile.
}

// Every automations command sees only one profile's definitions: the connection's
// selected profile over WebSocket; socket callers choose as Garden callers do.
// WS-only automations surface: list definitions, list one definition's runs, and
// toggle enabled. automation_run (above) is reused for WS run-now; it already
// carries request_id for correlation.
@extension("x-on", #{ home: true })
model AutomationDefinitionsGetMessage {
  cmd: "automation_definitions_get";
  request_id?: string;
  profile_id?: ProfileRef;
  source_session_id?: SessionID; // The calling agent; scopes the request to its profile.
}

// WS-only: the editor's load-for-edit and load-for-create-template call, in
// one request. definition_id 0 returns the starter template
// (automation.StarterTemplateYAML) at revision 0, so create and edit share
// one frontend code path and the template can never structurally drift from
// what ParseDefinitionYAML accepts. An unknown nonzero definition_id
// surfaces as success=false with an error, like the other WS lookups above.
@extension("x-on", #{ home: true })
model AutomationDefinitionGetMessage {
  cmd: "automation_definition_get";
  definition_id: safeint;
  request_id?: string;
  profile_id?: ProfileRef;
  source_session_id?: SessionID; // The calling agent; scopes the request to its profile.
}
@extension("x-on", #{ home: true })
model AutomationRunsGetMessage {
  cmd: "automation_runs_get";
  definition_id: safeint;
  request_id?: string;
  profile_id?: ProfileRef;
  source_session_id?: SessionID; // The calling agent; scopes the request to its profile.
}
// Ends the command that the automation runs now.
@extension("x-on", #{ home: true })
model AutomationRunStopMessage {
  cmd: "automation_run_stop";
  definition_id: safeint;
  request_id?: string;
  profile_id?: ProfileRef;
  source_session_id?: SessionID; // The calling agent; scopes the request to its profile.
}
@extension("x-on", #{ home: true })
model AutomationOutputGetMessage {
  cmd: "automation_output_get";
  definition_id: safeint;
  run_id: string;
  request_id?: string;
  profile_id?: ProfileRef;
  source_session_id?: SessionID; // The calling agent; scopes the request to its profile.
}
@extension("x-on", #{ home: true })
model AutomationSetEnabledMessage {
  cmd: "automation_set_enabled";
  definition_id: safeint;
  enabled: boolean;
  request_id?: string;
  profile_id?: ProfileRef;
  source_session_id?: SessionID; // The calling agent; scopes the request to its profile.
}

model SpawnSessionMessage {
  cmd: "spawn_session";
  host?: string;
  id: SessionID;
  cwd: string;
  profile_id: ProfileID;       // The profile the session belongs to; empty over WebSocket means the connection's selected profile. Refused before any side effect when it resolves to nothing or to a deleted profile
  placement?: SessionPlacement; // Absent places a new session on its current desktop and keeps an existing placement
  agent: string;            // Built-in ID, "shell", or registered plugin driver ID
  kind?: SessionKind;       // The kind of session to launch; absent: the session's own, else terminal
  cols: int32;
  rows: int32;
  label?: string;
  resume_session_id?: string;
  resume_picker?: boolean;
  priority?: boolean;
  yolo_mode?: boolean;
  spawned_from?: SessionID;       // The session this one was split from. Consulted only for agent "shell": the daemon resolves it to the owning agent session and stores that as the satellite's parent.
  initial_prompt?: string;
  executable?: string;         // Generic executable override for selected agent
  `model`?: string;            // Pin the launched agent's model; empty = agent default
  effort?: string;             // Pin the launched agent's reasoning effort; empty = agent default
  typed?: string;              // Agent "shell" only: pasted at the shell's first prompt and never submitted; control characters are stripped, except newlines and tabs once the shell turns on bracketed paste
  command?: string;            // Agent "shell" only: typed at the shell's first prompt and submitted, as terminal open does. Refused for a shell that gives no command marks
  worktree?: LaunchWorktree;   // Start a new session in a new worktree of the repository at cwd, made by the launch's repository, worktree hook and worktree steps
  repository?: string;         // A new session in this repository, host/owner/name, with cwd empty. With no host the repository's pin or the least busy machine takes it; the launch's repository step then finds its clone there, or clones it.
}

// The worktree a launch makes before it starts its session there. The launch
// owns it by the session id, so a retry or a resume adopts the worktree an
// earlier run made instead of failing on it.
model LaunchWorktree {
  branch: string;            // The branch to create, or with existing the branch to check out, such as origin/feature
  starting_from?: string;    // The ref a new branch starts from; absent: the repository's default branch, read in the repository step. Refused with existing
  existing?: boolean;        // Check out branch instead of creating it
}

// PTY commands and events address a terminal: their `id` is the pane's
// runtime_id, which can differ from the id of the session the terminal shows.
// Where a spawned session's pane goes, resolved by the daemon when the session
// is committed. The desktop must belong to the spawn's profile.
model SessionPlacement {
  desktop_id?: string;      // Absent: the profile's current desktop
  anchor_pane_id?: string;  // Absent: that desktop's active pane
  direction?: LayoutSplitDirection;
  // An open ask of the profile holds the shell's terminal instead of a pane.
  // Refused beside desktop_id or anchor_pane_id, and for an agent.
  ask_id?: string;
  // Beside ask_id: the ask's command block to run, counted from 1 in reading
  // order across the ask's parts. The daemon starts the block's shell on its
  // machine in its folder, types the block and presses Enter, and tells the
  // asking agent the outcome. The spawn then names no host, cwd or typed.
  ask_command?: int32;
  // The failed check of this name, of a home move to the spawn's host, holds
  // the shell's terminal instead of a pane. Refused beside ask_id, desktop_id
  // or anchor_pane_id, for an agent, and without a host.
  move_check?: string;
  // The sign-in to this provider of agent on the spawn's machine
  // holds the shell's terminal instead of a pane. Refused beside ask_id,
  // move_check, desktop_id or anchor_pane_id, and for an agent.
  chat_sign_in?: ChatSignInPlace;
}

// A sign-in to one provider of a chat harness, on the machine of the
// session whose terminal it holds.
model ChatSignInPlace {
  agent: string;
}

model AttachSessionMessage {
  cmd: "attach_session";
  id: TerminalID; // The terminal (pane runtime_id)
  attach_policy?: AttachPolicy;
  // PTY geometry for revive; required when attach_policy is "revive"
  cols?: int32;
  rows?: int32;
}

model DetachSessionMessage {
  cmd: "detach_session";
  id: TerminalID; // The terminal (pane runtime_id)
}

// Read-only request for a terminal's current rendered screen. Unlike
// attach_session it registers no subscriber and claims no PTY geometry; used to
// seed observers that then dedup live output against last_seq.
@extension("x-on", #{ terminal: "id" })
model GetScreenSnapshotMessage {
  cmd: "get_screen_snapshot";
  id: TerminalID; // The terminal (pane runtime_id)
}

// Pulls the pixels behind a placement. Images are pulled on miss, never pushed:
// a stored image is megabytes of raw pixels and a client usually already has
// it, so kitty_placements describes and this fetches what the cache lacks.
//
// image_id alone identifies the image — a terminal holds one generation per id,
// and the answer states which. Asking is enough: this is answered whether or
// not the client advertised "kitty_images". What decides the shape of the
// answer is "binary_pty_output" — with it the pixels come back as binary frame
// 0x02, without it as base64 in kitty_image_result.
@extension("x-on", #{ terminal: "id" })
model GetKittyImageMessage {
  cmd: "get_kitty_image";
  id: TerminalID;
  image_id: safeint;
}

model PtyInputMessage {
  cmd: "pty_input";
  id: TerminalID; // The terminal (pane runtime_id)
  data: string;
  // Who produced these bytes. Absent or "user" is a keystroke and stamps the
  // daemon's composer clock; "pointer" (mouse reports), "response" (terminal
  // query replies), "automation" and "attach_replay" do not.
  source?: string;
  // Sparse diagnostic correlation. Absent on nearly every input; when present,
  // the daemon acknowledges after the PTY backend accepts this write.
  probe_id?: string;
  // Content-free correlation for the bounded support trace. This rides the
  // existing input frame and never creates a per-input acknowledgement.
  trace_id?: string;
}

// Captures one daemon's allowlisted support data on explicit user request. It
// never contains PTY bytes, logs, environment, prompts, or raw error strings.
model SupportSnapshotMessage {
  cmd: "support_snapshot";
  request_id: string;
  // Restricts the potentially expensive backend inspection to runtimes the
  // requesting app can actually describe in this report.
  runtime_ids?: TerminalID[];
}

model SupportInputTrace {
  sequence: safeint;
  trace_id: string;
  runtime_id: TerminalID;
  received_at_unix_ms: safeint;
  source: string;
  byte_count: safeint;
  write_duration_us: safeint;
  write_result: string;
  error_class?: string;
}

model SupportRuntimeEvidence {
  runtime_id: TerminalID;
  backend: string;
  attached: boolean;
  running?: boolean;
  state?: string;
  cols?: int32;
  rows?: int32;
  pid?: int32;
  last_seq?: int32;
  terminal_build?: string;
  terminal_build_known: boolean;
  info_error_class?: string;
}

@extension("x-on", #{ terminal: "id" })
model TerminalPointerActivityMessage {
  cmd: "terminal_pointer_activity";
  id: TerminalID; // The terminal (pane runtime_id)
}

// The user focused the terminal's tile in this client. The client becomes the
// terminal's size owner, and the size it last asked for with pty_resize applies.
model TerminalFocusMessage {
  cmd: "terminal_focus";
  id: TerminalID; // The terminal (pane runtime_id)
}

// Asks for the durable event bus's operator picture: what the log holds, which
// fact classes write to it and how fast, which consumers read it and how far
// behind they are, and what is wrong with any of it.
//
// Answering costs one aggregate pass over the whole log, so this is asked on
// demand — when the page is opened and on a slow refresh while it is — never on
// a tick that runs whether or not anyone is looking.
model BusStatusGetMessage {
  cmd: "bus_status_get";
  request_id: string;
}

// One fact class's contribution to the log. The rates are means over the
// windows named in the result, already divided out.
model BusProducerStatus {
  // The dotted fact name, e.g. `session.state.changed`.
  name: string;
  events: safeint;
  // Event text these rows hold, not database pages.
  bytes: safeint;
  // Distinct subjects these events describe. Far fewer subjects than events
  // means a producer republishing the same entity rather than describing change.
  subjects: safeint;
  // Fraction of the log's rows, 0..1.
  share: float64;
  recent_per_hour: float64;
  baseline_per_hour: float64;
  sustained_per_hour: float64;
  // The rate crossed the tripwire on one of the sustained windows.
  surging: boolean;
  // Which window tripped, and its rate. Zero when not surging.
  surge_window_seconds: float64;
  surge_per_hour: float64;
}

// One durable consumer's registration, position, and lag.
model BusConsumerStatus {
  name: string;
  cursor: safeint;
  // Events between this cursor and the log head.
  lag: safeint;
  filter: string;
  enabled: boolean;
  // RFC3339; empty when the registration never recorded a write.
  updated_at: string;
  // This daemon owns a delivery loop for it. Meaningful only when the result's
  // `delivering` is set.
  live: boolean;
  // The current failure message when its handler is failing.
  stalled: string;
  // RFC3339 stamp of the oldest event it has not read; empty when caught up.
  // Lag counts events, this says how long they have waited.
  oldest_unread_at: string;
  // Its cursor is the floor retention stops at — it is pinning the log.
  holds_retention_floor: boolean;
  // That pin is past `pin_alarm_seconds`: no longer the system working, but an
  // outage holding the log open. The matching `retention_pinned` health entry
  // carries the sentence to render.
  pin_alarm: boolean;
  // What the backlog above its cursor weighs. Read only for a consumer whose
  // pin is alarming, so `pin_alarm` is what separates "holding nothing" from
  // "not measured".
  pinned_bytes: safeint;
}

// One thing wrong, said in a whole sentence. A client renders `message`; it does
// not re-derive the finding from the numbers. `kind` is for styling and
// filtering only.
model BusHealthEntry {
  // "warn" or "error".
  level: string;
  kind: string;
  // The consumer or fact name the finding is about.
  subject: string;
  message: string;
}

// Result of bus_status_get.
model BusStatusResultMessage {
  event: "bus_status_result";
  request_id: string;
  success: boolean;
  error?: string;
  earliest: safeint;
  head: safeint;
  rows: safeint;
  bytes: safeint;
  // RFC3339 bounds of the log in time; empty on an empty log.
  oldest_at: string;
  newest_at: string;
  // The snapshot came from the process that owns the delivery loops, which is
  // what makes each consumer's `live` field mean anything.
  delivering: boolean;
  retention_seconds: float64;
  recent_window_seconds: float64;
  baseline_window_seconds: float64;
  surge_rate_per_hour: float64;
  // How long an enabled consumer may pin the retention floor before the pin is reported.
  pin_alarm_seconds: float64;
  producers: BusProducerStatus[];
  consumers: BusConsumerStatus[];
  health: BusHealthEntry[];
}

// Flips a durable consumer's kill switch, the same bit `attn bus enable|disable`
// writes. Disabling stops delivery and releases its retention pin.
model BusSetConsumerEnabledMessage {
  cmd: "bus_set_consumer_enabled";
  consumer: string;
  enabled: boolean;
  request_id: string;
}

// Result of bus_set_consumer_enabled.
model BusSetConsumerEnabledResultMessage {
  event: "bus_set_consumer_enabled_result";
  request_id: string;
  consumer: string;
  success: boolean;
  error?: string;
}

// Records the size this client asks for. It applies only while this client is
// the terminal's size owner: the client the user last typed in, pointed at or
// focused (pty_input of the user's keys, terminal_pointer_activity,
// terminal_focus) among the clients that asked for a size. Every other client
// follows pty_resized.
//
// xpixel/ypixel are the pane's TOTAL size in device pixels, the units
// TIOCGWINSZ's ws_xpixel/ws_ypixel and XTWINOPS speak, so image emitters can
// size an image to the space they were given. Absent or 0 means the client has
// no pixel geometry to report; the session then keeps the cell size it already
// derived rather than reporting a lie.
@extension("x-on", #{ terminal: "id" })
model PtyResizeMessage {
  cmd: "pty_resize";
  id: TerminalID; // The terminal (pane runtime_id)
  cols: int32;
  rows: int32;
  xpixel?: int32;
  ypixel?: int32;
}

// Reports when the user last gave this client's computer an input, whether its
// screen is locked, and what they can see of the app. Fire-and-forget: no
// result event.
//
// Only the client knows its computer's idle time, its lock, window visibility
// and which view is rendered; only the daemon decides what to do about it. So
// the client reports facts and never a rate or a tier. The daemon counts the
// user present until the latest input over the unlocked computers plus the idle
// limit, and "watching" while present with Home on screen.
//
// Send it on every change AND periodically: input the app does not see, such as
// input to another app, reaches the daemon only in the next report.
model SetClientPresenceMessage {
  cmd: "set_client_presence";
  visible: boolean; // The app window is on screen and not fully occluded.
  dashboard_visible: boolean; // ...and the view it is rendering is the dashboard.
  idle_seconds?: float64; // Seconds since the last keyboard or pointer input anywhere in this client. Absent means "no input observed yet this connection".
  system_idle_seconds?: float64; // Seconds since the last keyboard or pointer input to any app on this client's computer. Absent when the app cannot read it; the daemon then counts by idle_seconds.
  screen_locked?: boolean; // This client's computer has its screen locked.
}

model ActivityStatusResult {
  presence_tier: string; // "watching" | "present" | "away"
  enabled: boolean;
  error?: string; // Why the feature cannot run — most often that no agent has been chosen.
  sessions: ActivityStatusSession[];
}

model ActivityStatusSession {
  id: SessionID;
  label: string;
  activity?: string;
  activity_at?: string;
  // Why this session's last generation produced nothing. A run that keeps
  // failing is rate limited like a successful one, so without this a feature the
  // user paid to switch on goes quiet and looks identical to one with nothing to
  // say.
  error?: string;
}

// Pushes the app's resolved terminal theme colors to the daemon. Fire-and-forget:
// no result event.
model SetTerminalThemeMessage {
  cmd: "set_terminal_theme";
  foreground: string; // "#rrggbb"
  background: string; // "#rrggbb"
  cursor: string; // "#rrggbb"
  ansi_palette: string[]; // Exactly 16 "#rrggbb" entries, ANSI 0-15.
}

model KillSessionMessage {
  cmd: "kill_session";
  id: SessionID;
  signal?: string; // "SIGTERM", "SIGINT", ...
}

// reload_session: kill and re-spawn a session's agent in place, daemon-owned.
// The daemon rebuilds launch flags from the worker registry or the stored
// launch intent; the client contributes only geometry (used when no live
// worker exists to read geometry from).
model ReloadSessionMessage {
  cmd: "reload_session";
  id: SessionID;
  cols: int32;
  rows: int32;
  // Set, the home answers with command_outcome once the command has ended.
  request_id?: string;
}

// Files an agent handed the user with its send-file tool (Claude's
// SendUserFile), forwarded by the catch-all PostToolUse hook over the unix
// socket. The daemon gates on the open_sent_files_enabled setting and opens
// each path attn can show (markdown today); anything else is dropped
// silently. paths are absolute; session_id docks the tiles beside the sending
// session, falling back to the focused agent.
@extension("x-on", #[#{ terminal: "terminal_id" }, #{ home: true }])
model OpenSentFilesMessage {
  cmd: "open_sent_files";
  paths: string[];
  session_id?: SessionID;
  terminal_id?: TerminalID;
}

// Open a markdown file into a docked, live-reloading tile. Sent by the
// `attn open` CLI over the unix socket and by the frontend over the websocket
// when the user cmd+clicks a markdown path in a session terminal. The tile is
// bound to session_id (the opener); when empty the daemon falls back to the
// currently selected session. host names the outpost that holds the file;
// a call forwarded from an outpost takes the outpost it came from instead.
// request_id correlates the websocket reply (OpenMarkdownResultMessage) and
// is unused on the unix-socket path.
@extension("x-on", #{ home: true })
model OpenMarkdownMessage {
  cmd: "open_markdown";
  host?: string;
  path: string;
  session_id?: SessionID;
  request_id?: string;
}

// Result of a websocket open_markdown command. On success desktop_id and
// tile_id identify the docked (or reused) markdown tile.
model OpenMarkdownResultMessage {
  event: "open_markdown_result";
  request_id?: string;
  success: boolean;
  error?: string;
  path: string;
  desktop_id?: string;
  tile_id?: string;
}

@extension("x-on", #{ home: true })
model OpenSeedMessage {
  "profile_id"?: ProfileRef;
  cmd: "open_seed";
  seed_id: string;
  session_id?: SessionID;
  standalone?: boolean;
  request_id?: string;
}

model OpenSeedResultMessage {
  event: "open_seed_result";
  request_id?: string;
  success: boolean;
  error?: string;
  seed_id: string;
  desktop_id?: string;
  tile_id?: string;
}

// A resilient anchor into a markdown document: block-scoped offsets plus
// enough context (exact/prefix/suffix, content hash) to re-locate the text
// after the file changes. Mirrors the frontend anchoring core's AnchorRecord.
model MarkdownAnnotationAnchor {
  block_id: string;
  start_line: int32;
  end_line: int32;
  exact: string;
  prefix: string;
  suffix: string;
  start: int32;
  end: int32;
  content_hash: string;
  // A mark on a review's code: the file, relative to the review's repository,
  // and its lines at head. block_id is then empty, exact holds the quoted code,
  // and start_line is the document line the mark reads at.
  file?: string;
  file_start_line?: int32;
  file_end_line?: int32;
}

// One markdown annotation draft entry. `anchor` is absent only for
// type "global" (document-wide comments). A quick-label annotation is a
// "comment" carrying quick_label_id (+ tip snapshotted at creation).
model MarkdownAnnotation {
  id: string;
  // "comment" | "deletion" | "global" | "question" | "edit". Plain string so codegen yields string
  // on both sides (a literal union becomes anyOf -> Go interface{}).
  `type`: string;
  text?: string;
  anchor?: MarkdownAnnotationAnchor;
  quick_label_id?: string;
  quick_label_tip?: string;
  // Display text of the quick label snapshotted at creation, e.g.
  // "👍 Looks good" (emoji + label text). Optional: older drafts lack it;
  // the payload formatter falls back to quick_label_id.
  quick_label_text?: string;
  // The agent's answer to a question, set by review_answer.
  answer?: string;
  // An edit the user saved to a review's file: the lines before and after.
  edit_was?: string;
  edit_now?: string;
  // Where the edit stands: between the nearest lines at the review's head
  // above and below it when it was saved, each 0 when there was none.
  edit_after_head?: int32;
  edit_before_head?: int32;
  created_at: safeint; // epoch ms (int64 would codegen as string)
}

// One assistant message from a session's transcript, as the markdown it was
// written in — which is what annotations anchor their offsets to.
model SessionMessage {
  // Stable identity of this message. The transcript entry's own id when the
  // agent's format carries one, otherwise a content hash. Annotations are
  // persisted against it, so it must survive a re-read of the transcript.
  key: string;
  markdown: string;
}

// Fetch the recent assistant messages of a session, so any of them can be
// annotated in place in the terminal — not just the newest, because a turn
// scrolling past is not a reason to lose what the user marked on it. Read-only:
// it resolves the session's transcript and reads it, touching no PTY and no
// session state.
model SessionMessagesGetMessage {
  cmd: "session_messages_get";
  session_id: SessionID;
  request_id: string;
}

enum SessionMessageWindowStatus {
  discovering,
  ready,
  unavailable,
}

// Result of session_messages_get.
model SessionMessagesGetResultMessage {
  event: "session_messages_get_result";
  request_id: string;
  session_id: SessionID;
  success: boolean;
  error?: string;
  // The command succeeded independently of the transcript's domain lifecycle.
  // `unavailable` therefore remains success=true and carries its reason here.
  status: SessionMessageWindowStatus;
  detail?: string;
  // Oldest first, newest last. Empty is valid for every status; under `ready`
  // it means the transcript contains no annotatable assistant prose yet.
  messages: SessionMessage[];
  // Messages were left out of the window: older ones beyond the count/byte
  // budget, or one too large to hand back with offsets that still mean
  // anything. The daemon logs which limit was hit and by how much.
  truncated: boolean;
}

// Invalidation for one session's annotatable message window. Content stays in
// session_messages_get so ordering, stable keys, and size limits have one
// authoritative implementation.
model SessionMessagesChangedMessage {
  event: "session_messages_changed";
  session_id: SessionID;
}

// One persisted terminal annotation. Offsets address `message_key`'s markdown,
// so an annotation outlives the turn scrolling away, the pane unmounting, and
// the app restarting.
model SessionAnnotation {
  // Client-generated and stable for the life of the annotation: it is what a
  // later save addresses when the comment or label changes.
  id: string;
  message_key: string;
  start: int32;
  end: int32;
  // The markdown the offsets covered when the annotation was made. Kept so the
  // panel can list it, and the draft can be submitted, without the message.
  quote: string;
  quick_label_id?: string;
  // Read compatibility for drafts written before labels stored their stable id.
  emoji?: string;
  comment: string;
}

// Deliver composed annotation feedback into a session — the same doorbell
// primitive markdown annotations submit through: bracketed paste, a measured
// gap, then Enter.
//
// The text is composed client-side rather than from the persisted draft: a
// quick label's instruction is UI vocabulary that belongs with the chip that
// offers it, and the client can already write these exact bytes with
// pty_input. What the daemon owns here is the delivery — the approval guard,
// the PTY write fence that keeps a racing keystroke out of the gap, and the
// gap itself, without which the agent folds Enter into the pasted text and
// nothing is ever submitted.
model SessionAnnotationsSubmitMessage {
  cmd: "session_annotations_submit";
  session_id: SessionID;
  // The composed feedback, delivered as one pasted block.
  text: string;
  request_id: string;
}

// Result of session_annotations_submit.
// status: "delivered" — typed into the session and submitted.
//         "skipped_pending_approval" — the session is waiting on an approval
//           prompt, where the submit's Enter would answer it. Nothing was
//           typed; the annotations are kept so the send can be retried once
//           the prompt is resolved.
//         "error" — see error; annotations kept.
model SessionAnnotationsSubmitResultMessage {
  event: "session_annotations_submit_result";
  request_id: string;
  session_id: SessionID;
  success: boolean;
  status: string;
  error?: string;
}

// Fetch the persisted annotation draft for a document. generation counts the
// draft's changes, so a reader can tell a newer reply from an older one.
model MarkdownAnnotationsGetMessage {
  cmd: "markdown_annotations_get";
  // Identity/correlation only. The daemon never parses authority from this.
  document_uri: string;
  // file | seed. Typed fields below are the authority the daemon acts on.
  source_kind: string;
  path?: string;
  // The outpost that holds a file source; absent for the home.
  host?: string;
  seed_id?: string;
  request_id: string;
}

// Result of markdown_annotations_get. annotations may be empty.
model MarkdownAnnotationsGetResultMessage {
  event: "markdown_annotations_get_result";
  request_id: string;
  document_uri: string;
  source_kind: string;
  seed_id?: string;
  success: boolean;
  error?: string;
  path?: string;
  host?: string;
  annotations: MarkdownAnnotation[];
  generation: int32;
}

// Apply one reader's changes to a document's draft, mark by mark, so a reader
// never overwrites a mark it did not change. Retrying a save is harmless: an id
// that is already gone stays gone and an unchanged upsert changes nothing.
model MarkdownAnnotationsSaveMessage {
  cmd: "markdown_annotations_save";
  document_uri: string;
  source_kind: string;
  path?: string;
  host?: string;
  seed_id?: string;
  upserts: MarkdownAnnotation[];
  removed_ids: string[];
  request_id: string;
}

// Result of markdown_annotations_save: the draft as it stands after the changes.
model MarkdownAnnotationsSaveResultMessage {
  event: "markdown_annotations_save_result";
  request_id: string;
  document_uri: string;
  source_kind: string;
  seed_id?: string;
  success: boolean;
  error?: string;
  path?: string;
  host?: string;
  annotations: MarkdownAnnotation[];
  generation: int32;
}

// Format the persisted annotation draft into feedback for one typed
// destination: a session PTY (bracketed paste + Enter) or the source seed's
// log. Sent marks leave the draft only after the destination accepts them.
model MarkdownAnnotationsSubmitMessage {
  cmd: "markdown_annotations_submit";
  document_uri: string;
  source_kind: string;
  path?: string;
  host?: string;
  seed_id?: string;
  // Exactly one typed destination. A seed destination appends the formatted
  // feedback to its log; a session destination delivers it to the agent.
  target_session_id?: string;
  target_seed_id?: string;
  // Annotation ids the client currently shows as orphaned (anchor no longer
  // resolves). Orphanhood is a client-derived, non-persisted property; the
  // formatter labels these "(~line N, moved)".
  orphaned_ids?: string[];
  // Delivers only these marks, at once, and keeps them in the draft: a
  // question is asked before the review is sent.
  only_ids?: string[];
  // approve | request_changes | comment. A review send: the marks, then the
  // verdict, which may come with no marks.
  verdict?: string;
  request_id: string;
}

// Result of markdown_annotations_submit.
// status: "delivered" — payload typed into the session; sent marks removed.
//         "noted" — payload appended to the source seed's log; sent marks removed.
//         "skipped_pending_approval" — target is waiting on an approval
//           prompt; nothing was typed, drafts kept.
//         "error" — see error; drafts kept.
// annotations and generation: the draft after a delivered or noted send removed
// what went. Marks saved or changed while the send was under way stay in it.
model MarkdownAnnotationsSubmitResultMessage {
  event: "markdown_annotations_submit_result";
  request_id: string;
  document_uri: string;
  source_kind: string;
  path?: string;
  host?: string;
  seed_id?: string;
  target_session_id?: SessionID;
  target_seed_id?: string;
  success: boolean;
  status: string;
  error?: string;
  annotations?: MarkdownAnnotation[];
  generation?: int32;
}


model CalloutShowStep { anchor: string; text: string; }
model CalloutShowResult { steps: int32; }
model CalloutAnchorsResult { anchors: CalloutAnchorInfo[]; app_showing_profile: boolean; }
model CalloutAnchorInfo { name: string; description: string; on_screen?: boolean; }

enum CalloutAnchor { sidebar, home, commands, garden, asks, desktops, queue, crew, settings_button: "settings-button", agent, desktop }
model CalloutStep {
  anchor: CalloutAnchor;
  text: string;
  session_id?: SessionID;
  desktop_id?: string;
  label?: string;
}
model CalloutShowRequestMessage { event: "callout_show_request"; request_id: string; profile_id: ProfileID; from: string; steps: CalloutStep[]; }
model CalloutAnchorsRequestMessage { event: "callout_anchors_request"; request_id: string; profile_id: ProfileID; }

model CalloutResultMessage {
  cmd: "callout_result";
  request_id: string;
  on_screen: CalloutAnchor[];
  missing?: CalloutAnchor[];
}

// The daemon asks the native app for its performance when it takes an
// analytics process sample. The app answers with what it measured since it
// last answered, or since it started.
model AppPerformanceRequestMessage { event: "app_performance_request"; request_id: string; }

model AppPerformanceResultMessage {
  cmd: "app_performance_result";
  request_id: string;
  performance: AppPerformance;
}

model AppPerformance {
  period_ms: safeint;
  cpu_ms: safeint;
  frames_drawn: safeint;
  frames_unchanged: safeint;
  frames_skipped: safeint;
  frame_ms?: FrameTimes;
}

// Milliseconds from a drawn frame's start until its commands were submitted.
model FrameTimes { p50: float64; p95: float64; p99: float64; max: float64; }


// What a browser command answered: the host's data for an action.
model BrowserResult { data: string; }
// The URL the browser tile opened.
model BrowserOpenResult { url: string; }
// Where a screenshot or PDF of the page was saved.
model BrowserFileResult { path: string; }

// Return a browser-host action result from the app to the daemon.
model BrowserControlResultMessage {
  cmd: "browser_control_result";
  request_id: string;
  success: boolean;
  data?: string;
  error?: string;
}

// ============================================================================
// Profiles and desktops
// ============================================================================
// Every command answers its sender with one profile_action_result carrying the
// same request_id. Stored changes reach every client through profiles_changed
// and profile_arrangement_changed, the sender included.

model ProfileCreateMessage {
  cmd: "profile_create";
  request_id: string;
  name: string;
}

model ProfileRenameMessage {
  cmd: "profile_rename";
  request_id: string;
  profile_id: ProfileID;
  name: string;
  expected_revision: safeint;
}

// Refuses until the profile has been cleaned up. The last profile cannot be deleted.
model ProfileDeleteMessage {
  cmd: "profile_delete";
  request_id: string;
  profile_id: ProfileID;
  expected_revision: safeint;
}

// Scopes this connection to a profile and records it as the most recently used.
// The result carries the profile and all of its desktops.
model ProfileSelectMessage {
  cmd: "profile_select";
  request_id: string;
  profile_id: ProfileID;
}

model DesktopCreateMessage {
  cmd: "desktop_create";
  request_id: string;
  profile_id: ProfileRef;
  name?: string;
  // Absent, the desktop takes the lowest free slot of 1-9, or none when all are held.
  shortcut_slot?: int32;
}

model DesktopCloseMessage {
  cmd: "desktop_close";
  request_id: string;
  desktop_id: string;
  expected_revision: safeint;
}

model DesktopRenameMessage {
  cmd: "desktop_rename";
  request_id: string;
  desktop_id: string;
  name: string;
}

// Places the desktop between two neighbours of the same profile; an absent
// neighbour means the start or the end.
model DesktopReorderMessage {
  cmd: "desktop_reorder";
  request_id: string;
  desktop_id: string;
  previous_desktop_id?: string;
  next_desktop_id?: string;
}

model DesktopSetOrderMessage {
  cmd: "desktop_set_order";
  request_id: string;
  profile_id: ProfileRef;
  desktop_ids: string[];
}

// Puts the profile's Home desktop back at the top, holding attn above Sessions
// and Pull requests beside them as Home starts, with its other tiles after them.
model DesktopResetHomeMessage {
  cmd: "desktop_reset_home";
  request_id: string;
  profile_id: ProfileRef;
}

// Selection: last writer wins, no revision.
model DesktopSetCurrentMessage {
  cmd: "desktop_set_current";
  request_id: string;
  profile_id: ProfileRef;
  desktop_id: string;
}

// Selection: last writer wins, no revision. pane_id is any leaf of the
// desktop, an agent pane or a tile.
model DesktopSetActivePaneMessage {
  cmd: "desktop_set_active_pane";
  request_id: string;
  desktop_id: string;
  pane_id: string;
}

// Shows an open agent of any live profile in one transaction. Every open
// agent has a pane: it becomes the active leaf, its desktop current, its
// profile the requesting client's. Every client on that profile gets one
// arrangement. An agent that is on no desktop gets a tile first: beside the tile
// of beside_session_id, or beside the active tile of the current desktop. A
// hidden shared Codex session's tile is a terminal whose Codex resumes its
// conversation.
model DesktopShowSessionMessage {
  cmd: "desktop_show_session";
  request_id: string;
  session_id: SessionID;
  beside_session_id?: SessionID;
}

// Opens the session that session_id was forked from beside it: in the column
// right after session_id's newest tile, on that tile's desktop, focused. A hidden
// original gets a new terminal tile, a closed one is reopened, and one a tile
// already shows is focused. The offer ends when the open succeeds. Answers with
// profile_action_result; an offer that is already gone answers success.
model ForkOfferOpenMessage {
  cmd: "fork_offer_open";
  request_id: string;
  session_id: SessionID;
}

// Ends the fork offer of session_id in every window. Dismissing an offer that is
// already gone changes nothing.
model ForkOfferDismissMessage {
  cmd: "fork_offer_dismiss";
  session_id: SessionID;
}

enum TerminalDirection {
  right,
  down
}
enum TerminalReadMode {
  screen,
  scrollback,
  last
}
enum TerminalWaitUntil {
  prompt,
  exit,
  bracketed_paste,
  line
}
model TerminalListResult {
  terminals: TerminalEntry[];
}
model TerminalRunResult {
  terminal_id?: TerminalID;
  last_block_id?: int64;
  block?: TerminalBlock;
  exited?: boolean;
  exit_code?: int32;
}
model TerminalCloseResult {
  terminal_id: TerminalID;
}
model TerminalEntry {
  terminal_id: TerminalID;
  session_id: SessionID;
  short_id: string;
  agent: string;
  name: string;
  state: SessionState;
  desktop_id: string;
  desktop_label: string;
  position?: string;
  opened_by?: SessionID;
}
model TerminalOpenResult {
  terminal_id: TerminalID;
  session_id: SessionID;
  desktop_id: string;
  pane_id: string;
}
model TerminalInputResult {
  terminal_id: TerminalID;
  last_block_id?: int64;
}
model TerminalReadResult {
  text: string;
  block?: TerminalBlock;
}
model TerminalBlock {
  id: int64;
  command?: string;
  exit_code?: int32;
  output: string;
}
model TerminalWaitResult {
  block?: TerminalBlock;
  line?: TerminalLine;
  refused?: boolean;
  exited?: boolean;
  exit_code?: int32;
}

// A line typed at the shell's prompt that ended. Its exit_code is the status
// of the last statement that ran; output holds its last tail_lines lines.
model TerminalLine {
  id: safeint;
  exit_code?: int32;
  duration_ms: safeint;
  output?: string;
}

// Machine parts of terminal commands. The home runs a command's home part and
// reaches its machine part through the router, on the machine its x-on names.

// Launches a terminal on the machine named by host (empty: the home's
// machine). The machine expects the terminal, seeds the session's monitor from
// session and its own read of the branch, and spawns with its own theme and
// login environment. launch is ptybackend.SpawnOptions as encoding/json, as the
// home built it; both sides run one build.
@extension("x-on", #{ machine: "host" })
model TerminalStartMessage {
  cmd: "terminal_start";
  host: string;
  host_name?: string;
  copy?: CopyRow[];
  session: Session;
  terminal_id: TerminalID;
  launch: string;
  agent?: string;
}

// Starts a chat's conversation on the machine named by host (empty: the
// home's machine), as terminal_start launches a terminal, with no terminal:
// the machine seeds the session's monitor and its harness starts the
// conversation on its server.
@extension("x-on", #{ machine: "host" })
model ChatStartMessage {
  cmd: "chat_start";
  host: string;
  host_name?: string;
  copy?: CopyRow[];
  session: Session;
  launch: string;
  agent?: string;
}

// Kills and respawns a running terminal in place with launch
// (ptybackend.SpawnOptions as encoding/json).
@extension("x-on", #{ terminal: "terminal_id" })
model TerminalRestartMessage {
  cmd: "terminal_restart";
  host_name?: string;
  session_id: SessionID;
  terminal_id: TerminalID;
  launch: string;
  agent?: string;
}

@extension("x-on", #{ terminal: "terminal_id" })
model LaunchCommittedMessage {
  cmd: "launch_committed";
  terminal_id: TerminalID;
  committed: boolean;
  profile_id: ProfileID;
  run_id?: string;
}

@extension("x-on", #{ machine: "host" })
model ConversationReadinessMessage {
  cmd: "conversation_readiness";
  host: string;
  agent: string;
  kind: SessionKind;    // the kind of session the conversation runs in
  conversation: string;
  restore: boolean;
  profile: ProfileID;
  lifetime: ConversationLifetime;
}
model ConversationReadinessResult {
  known: boolean;
  ready: boolean;
}

@extension("x-on", #{ machine: "host" })
model AgentCatalogMessage {
  cmd: "agent_catalog";
  host: string;
  models_for?: string;
  models_kind?: SessionKind;           // the adapter of models_for whose models to list; absent: terminal
  refresh_models?: boolean;
  renew_models?: boolean;
  request_id?: string;
  profile_id?: ProfileID;                 // the profile whose models to list, set by the home from its caller; absent: the machine's own
  machine_models?: boolean;            // the home leaves profile_id absent, for a setting every profile shares
}
model AgentCatalogResult {
  machine: string;
  harnesses: Harness[];
  models?: HarnessModel[];
}

model AgentCatalogResultMessage {
  event: "agent_catalog_result";
  request_id?: string;
  host: string;
  catalog?: AgentCatalogResult;
  success: boolean;
  error?: string;
}

model ReopenTarget {
  session_id: SessionID;
  cwd: SavedPath;
  agent: string;
  kind: SessionKind;
  conversation: string;
  branch: string;
  repository: string;
  repository_subdir: string;
}

@extension("x-on", #{ machine: "host" })
model ReopenInspectMessage {
  cmd: "reopen_inspect";
  host: string;
  target: ReopenTarget;
  has_launch_intent: boolean;
  branch_merged: boolean;
}
model ReopenInspection {
  verdict: SessionReopen;
  conversation_gone: boolean;
  recreate_path: string;
  remote: string;
  stale_registration: boolean;
}

@extension("x-on", #{ machine: "host" })
model ReopenWorktreeMessage {
  cmd: "reopen_worktree";
  host: string;
  target: ReopenTarget;
  action: SessionReopenAction;
  recreate_path: string;
  remote: string;
  stale_registration: boolean;
}
model ReopenWorktreeResult {
  path: string;
  cwd: SavedPath;
  refused?: string;
}

@extension("x-on", #{ machine: "host" })
model CheckoutInspectMessage {
  cmd: "checkout_inspect";
  host: string;
  cwd: SavedPath;
  refs?: string[];
  worktree_branch?: string;
  worktree_path?: string;
  directories?: string[];
}
model CheckoutRef {
  ref: string;
  commit: string;
  remote?: boolean; // The ref is a remote-tracking branch, so another clone of the repository can fetch it
}
model CheckoutDirectory {
  path: string;
  repo_root: string;
}
// Lists the clones and worktrees on one machine, from its index of projects_directory and the
// given folders. Read from files, re-checked against the disk on every request.
@extension("x-on", #{ machine: "host" })
model RepositoryScanMessage {
  cmd: "repository_scan";
  host: string;
  paths?: string[]; // Main repositories outside projects_directory that the home's recent locations hold for this machine
}
model RepositoryCheckout {
  path: string;
  main_repo?: string; // Set for a worktree: the clone it belongs to
  origin: string; // Empty when the checkout has no origin remote
  other_remotes?: string[]; // The urls of its other remotes, in config order
  branch: string; // Empty when HEAD is detached
}
model RepositoryScan {
  projects_directory: string; // This machine's own, expanded
  checkouts: RepositoryCheckout[];
}

// Clones a repository into path on one machine, with that machine's own git credentials. Refuses a path that holds
// anything; a failed clone leaves no folder at path.
@extension("x-on", #{ machine: "host" })
model RepositoryCloneMessage {
  cmd: "repository_clone";
  host: string;
  identity: string; // host/owner/name the clone's origin must have
  url: string; // The transport git clones with
  path: string;
}
model RepositoryCloneResult {
  path: string;
}

// Where a repository is, or was cloned, on one machine.
model RepositoryPlacement {
  identity: string;
  host: string; // Machine id
  path: string;
  rule: string; // Why this path, such as the most used of 3 clones
  others: string[]; // The machine's other clones of the identity; --cwd picks one
  cloned_from?: string; // The URL cloned, when the repository was missing
  renamed_from?: string; // The identity the clone's origin still names after a rename
  pinned_to?: string; // The machine's name, when the repository's pin chose the machine
}

// Finds a repository on a machine and, with place, chooses its clone or clones it.
@extension("x-on", #{ home: true })
model RepositoryResolveMessage {
  cmd: "repository_resolve";
  request_id?: string;
  host?: string; // Machine name or id; absent is the home
  repo: string; // host/owner/name or owner/name
  place: boolean; // false identifies only
}
model RepositoryResolveResultMessage {
  event: "repository_resolve_result";
  request_id?: string;
  success: boolean;
  error?: string;
  identity?: string;
  placement?: RepositoryPlacement;
}

// Every repository cloned on a machine of the home, once each, for the routed launcher. Asks every reachable machine
// for its clones at once. Without wait it answers after the routed pick's window and names the machines still listing;
// with wait it answers once their scans finish.
@extension("x-on", #{ home: true })
model RepositoriesReadMessage {
  cmd: "repositories_read";
  request_id: string;
  wait?: boolean; // Answer once every machine's clone scan finished, instead of after the routed pick's window
}
model RepositoriesReadResultMessage {
  event: "repositories_read_result";
  request_id: string;
  success: boolean;
  error?: string;
  repositories: Repository[]; // The most recently used first, then by identity
  listing?: string[]; // Names of the machines whose clone scan was still running; a read with wait waits for them
}
model Repository {
  identity: string; // host/owner/name
  name: string;
  last_used?: string; // ISO timestamp of the latest recent location in one of its checkouts
  pinned_to?: string; // Machine id of its pin
  places: RepositoryPlace[]; // Every machine, the home first; a place with no checkouts can clone it
}
model RepositoryPlace {
  machine: string; // Machine id
  name: string;
  reach: MachineReach;
  checkouts: RepositoryCheckout[]; // The repository's clones on this machine and their worktrees
  default_clone?: string;
  opens?: string; // The clone a start on this machine opens: its default clone, else its most used clone
  unanswered?: string; // Why this machine's checkouts are unknown
}

// Pins a repository to a machine: a start or delegation that names the repository and no machine goes there, busy or
// not. No machine unpins it.
@extension("x-on", #{ home: true })
model RepositoryPinMessage {
  cmd: "repository_pin";
  request_id: string;
  identity: string; // host/owner/name
  machine?: string; // Machine name or id
}

// Makes path the clone a start of the repository uses on machine, while a scan there still lists it. No path clears
// it.
@extension("x-on", #{ home: true })
model RepositoryDefaultCloneMessage {
  cmd: "repository_default_clone";
  request_id: string;
  identity: string; // host/owner/name
  machine: string; // Machine name or id
  path?: string;
}

// Sets where the delegations of a session and of the agents it dispatches go: here, auto, a machine or a group. No
// routing clears it, so the chain above or delegation.routing decides.
@extension("x-on", #{ home: true })
model SetSessionRoutingMessage {
  cmd: "set_session_routing";
  request_id: string;
  session_id: SessionID;
  routing?: string;
}

// Gives one agent a memory limit of its own until it closes: a size such as 60GB, or a percentage of the memory of its
// machine. No limit takes it back.
@extension("x-on", #{ home: true })
model SetSessionMemoryLimitMessage {
  cmd: "set_session_memory_limit";
  request_id: string;
  session_id: SessionID;
  limit?: string;
}

model SessionMemoryLimitResultMessage {
  event: "session_memory_limit_result";
  request_id: string;
  success: boolean;
  error?: string;
}

// Reads how much memory the agents of the machine host names may use.
@extension("x-on", #{ machine: "host" })
model AgentMemoryLimitsMessage {
  cmd: "agent_memory_limits";
  host: string;
}

model AgentMemoryLimits {
  limits?: AgentMemoryLimitsSet; // Absent: this machine limits no agent
}

// In bytes.
model AgentMemoryLimitsSet {
  agent: safeint; // What each agent may use, unless it has a limit of its own
  shared: safeint; // What all agents together may use, and so the most that one can be given
  memory: safeint; // What the machine has
}

// What ran out when the kernel ended a program of an agent.
enum AgentMemoryMet {
  agent, // The agent's limit
  shared, // The limit of all agents together
  machine, // The memory of the machine
}

// Programs of one agent that were ended for their memory within a few seconds.
model AgentMemoryHit {
  session_ids: SessionID[]; // The agents to tell: more than one where they share a server
  on_server: boolean; // Their programs run on a server that several agents share, with one limit
  terminal?: SessionID; // The terminal that the agent opened, where the programs ran; absent when the agent ran them itself
  by_attn?: boolean; // attn ended them, on a machine whose kernel limits no agent; absent when the kernel did
  met: AgentMemoryMet;
  count: int32;
  limit?: safeint; // The agent's or the terminal's own; absent when it has none
  shared_limit?: safeint; // Absent when the machine limits no agent any more
  program?: string; // The largest that ended; absent when the kernel's log cannot be read
  program_memory?: safeint;
  memory_disks: safeint; // What the agent's files on memory disks hold
}

// An outpost tells the home that the kernel ended programs of an agent there. id names the report: the home tells an
// agent once however often its report arrives.
@extension("x-on", #{ home: true })
model AgentMemoryHitMessage {
  cmd: "agent_memory_hit";
  id: string;
  hit: AgentMemoryHit;
}

// Replaces the groups of a machine, by its name or id. A group shares the namespace of machine names, and here, auto
// and home are reserved.
@extension("x-on", #{ home: true })
model SetMachineGroupsMessage {
  cmd: "set_machine_groups";
  request_id: string;
  machine: string;
  groups: string[];
}

model RoutingResultMessage {
  event: "routing_result";
  request_id: string;
  success: boolean;
  error?: string;
}

model RepositoryChoiceResultMessage {
  event: "repository_choice_result";
  request_id: string;
  success: boolean;
  error?: string;
}

model CheckoutInspection {
  cwd: SavedPath;
  exists: boolean;
  is_directory: boolean;
  repo_root: string;
  main_repo: string;
  branch: string;
  repository_subdir: string;
  refs: CheckoutRef[];
  worktree_path: string;
  directories: CheckoutDirectory[];
  identity?: string; // The repository's identity, host/owner/name, read from its origin; absent outside Git or when the origin names none
}

// What a machine has.
model MachineCapacity {
  cores: int32;
  memory: safeint; // Bytes
  os: string; // linux or darwin
  arch: string;
}

enum MachineMemoryLevel {
  normal,
  warn,
  critical,
}

// What the kernel says about work waiting. Linux gives each resource's PSI "some avg10" percentage; macOS gives its
// memory pressure level.
model MachinePressure {
  cpu?: float64;
  memory?: float64;
  io?: float64;
  memory_level?: MachineMemoryLevel;
}

model MachineDisk {
  path: string;
  free: safeint; // Bytes
  total: safeint;
}

// What a machine uses now.
model MachineVitals {
  capacity: MachineCapacity;
  cpu_busy_cores: float64;
  cpu_window_ms: int32; // The span cpu_busy_cores averages over
  load1: float64;
  memory_available: safeint; // Bytes
  pressure: MachinePressure;
  disks: MachineDisk[]; // The volumes of the projects folder and the data folder, each once
}

// Samples the machine host names.
@extension("x-on", #{ machine: "host" })
model MachineVitalsMessage {
  cmd: "machine_vitals";
  host: string;
  at_once?: boolean; // Answer without measuring busy cores; cpu_busy_cores then covers only the time since the last reading
}

enum MachineHealth {
  ok,
  busy,
  strained,
  unreachable,
}

// here: the home's own machine. The rest are the bridge's reach to an outpost.
enum MachineReach {
  here,
  reachable,
  connecting,
  unreachable,
}

model MachineAgents {
  live: int32;
  working: int32;
}

// One machine's reading: what the home knows of it and what it answered.
model MachineReading {
  id: string;
  name: string;
  health: MachineHealth;
  reason?: string; // Why the health is not ok
  reach: MachineReach;
  agents: MachineAgents;
  vitals?: MachineVitals; // Absent when the machine did not answer
  groups: string[]; // The groups the person put this machine in, for delegation routing
  clones?: MachineClones; // The machine's last clone scan since the home started; absent before its first
}

model MachineClones {
  count: int32; // Checkouts the scan listed, worktrees included
  took_ms: safeint; // From the home's ask to the machine's answer
  slow: boolean; // Took longer than the launcher waits for a machine's repositories
}

model MachinesResult {
  machines: MachineReading[]; // The home first, then the outposts by name
}

enum MachineProcessSort {
  cpu,
  memory,
}

// Lists the processes of the machine host names, grouped by owner. The machine
// keeps the processes whose name, command line or owner's name holds filter, ignoring case, and answers with the
// limit of them that use the most of sort.
@extension("x-on", #{ machine: "host" })
model MachineProcessesMessage {
  cmd: "machine_processes";
  host: string;
  request_id?: string;
  filter?: string;
  sort: MachineProcessSort;
  limit: int32;
  each?: int32; // Lists this many of every group instead of limit over all, so no group is left out
  expand?: string; // With each: the group listed up to limit, by its owner's id, attn or outside
}

model MachineProcess {
  pid: int32;
  started_at: string; // RFC3339; with pid, names the process for machine_signal
  name: string;
  command: string; // The command line; the name alone where the machine's user cannot read it
  user: string;
  cpu_cores?: float64; // Absent where the machine's user cannot read the process
  memory?: safeint; // Resident bytes; absent where the machine's user cannot read the process
}

// session: an agent or shell session; terminal: a terminal no session shows; attn: the daemon and the PTY hosts;
// program: a module's program.
enum MachineProcessOwnerKind {
  session,
  terminal,
  attn,
  program,
}

// The session, terminal or program that is the process or an ancestor of it, or attn itself.
model MachineProcessOwner {
  kind: MachineProcessOwnerKind;
  id?: string; // The session or terminal id, or for a program <module>/<program>
  name: string;
  memory_limit?: safeint; // The most its processes together may use; absent where nothing limits them
  memory_limit_own?: boolean; // The user gave it, or an agent on it, a limit of its own
}

// One owner's processes. The totals count every process of the owner the filter kept; processes holds those among
// the limit.
model MachineProcessGroup {
  owner?: MachineProcessOwner; // Absent: not started by attn, and a module's program counts as attn
  cpu_cores: float64; // Of its processes, with ended_cpu_cores
  ended_cpu_cores?: float64; // Of processes that ended within the window; absent when none did, or the filter left the owner out
  memory: safeint;
  count: int32;
  processes: MachineProcess[];
}

model MachineProcesses {
  groups: MachineProcessGroup[]; // By the sort's total, largest first
  total: int32; // The processes the filter kept
  cpu_window_ms: int32; // The span cpu_cores averages over
}

// Reads what the machine host names recorded of its own load: a reading every 10 s,
// for the last hour or since its daemon started.
@extension("x-on", #{ machine: "host" })
model MachineLoadMessage {
  cmd: "machine_load";
  host: string;
  request_id?: string;
  since_ms?: safeint; // Answers only the readings after this at_ms of the same machine
}

// One owner's load. Its lists hold one value for each at_ms.
model MachineOwnerLoad {
  owner?: MachineProcessOwner; // Absent: not started by attn, and a module's program counts as attn
  cpu_cores: float64[]; // With the processes that ended before the reading
  memory_mb: int32[];
}

model MachineLoad {
  now_ms: safeint; // The machine's clock as it answers, for a reader whose own clock differs
  at_ms: safeint[]; // When each reading was taken, by the machine's clock, oldest first
  cpu_cores: float64[]; // Of the whole machine, so more than its owners' together
  memory_mb: int32[]; // Of the whole machine: its memory less what is available
  owners: MachineOwnerLoad[]; // By CPU over the readings, largest first
}

enum ModulePlace { tile, sidebar, title_bar: "title-bar", shelf, chat }
enum ModuleAt { start, middle, end }
enum ModuleOriginKind { built_in, plugin, git, folder }

// Where a module version came from.
model ModuleOrigin {
  kind: ModuleOriginKind;
  plugin?: string;
  url?: string;
  ref?: string;
  commit?: string;
  machine?: string;
  path?: string;
}

// A profile's module as the home keeps it.
model ModuleListing {
  name: string;
  title?: string; // From the running version's module.toml; absent for a module no version of runs, or whose running version failed to load
  problems: ModuleProblem[]; // Why the running version failed to load
  built_in: boolean;
  plugin?: string; // The enabled plugin that provides this module, when shipped by a plugin
  source?: ModuleOrigin; // Where the running version came from; absent for a pre-source version
  running: int32; // The version that runs; 0 for a shipped built-in or plugin module, and for a module no version of runs
  versions: ModuleVersion[]; // Oldest first
  stored_bytes: safeint; // What the files of the versions hold on disk, each file once
}

model ModuleVersion {
  version: int32;
  applied_at: string; // RFC3339, when it was made
  made_by?: ModuleVersionMaker; // Absent for a version made before attn recorded it
  source?: ModuleOrigin; // Absent for a pre-source version
}

// person and agent: a command, by a caller outside an agent session or in one.
enum ModuleMakerKind { person, agent }

model ModuleVersionMaker {
  kind: ModuleMakerKind;
  session_id?: string; // The agent's session
}

// What is wrong with a module.
model ModuleProblem {
  file?: string; // By its path in the module; absent when it is not known
  line?: int32; // Absent when it is not known
  text: string;
}

model ModuleListResult {
  modules: ModuleListing[]; // By name
}

model ModuleNewResult {
  module: string;
  folder: string; // On the caller's machine
  files: int32;
}

model ModuleOpenResult {
  screen: string; // <module>/<screen>, as surface shot and surface press take it
  desktop_id: string;
  tile_id: string;
  added: boolean; // False when a tile of the desktop showed the screen already
}

model ModuleForkResult {
  module: string;
  folder: string; // On the caller's machine
  files: int32;
}

model ModuleInstallResult {
  module: string;
  version: int32; // The version that runs
  made: boolean; // True when a new version was saved; false when an existing version matched files and source
  ran: boolean; // False when the matching version ran already
  source: ModuleOrigin;
  previous_source?: ModuleOrigin; // Absent on a brand-new module or a pre-source module
  has_tile_screen?: boolean; // True when the installed manifest declares a screen that opens in a tile
  started: string[]; // Programs started: new or restarted
  waiting: string[]; // Stopped, crashed, or changed by a plugin
}

// A file of a module on its way between the home and a folder on a caller's machine.
model ModuleFile {
  path: string; // In the module's folder, with slashes
  content: string; // As base64
  executable: boolean;
}

// Why a machine did not read or write a module's folder, as a command refuses it.
model ModuleFolderRefusal {
  code: string;
  message: string;
}

// The home reads a local module folder on a connected machine.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model ModuleFolderReadMessage {
  cmd: "module_folder_read";
  host?: string;
  folder: string;
}

model ModuleFolderRead {
  folder: string;
  files: ModuleFile[];
  refused?: ModuleFolderRefusal;
}

// The home writes module files into a new or empty folder on the caller's machine.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model ModuleFolderWriteMessage {
  cmd: "module_folder_write";
  host?: string;
  folder: string;
  files: ModuleFile[];
}

model ModuleFolderWritten {
  folder: string;
  refused?: ModuleFolderRefusal;
}

model ModuleUndoResult {
  module: ModuleListing;
  ran: boolean; // False when the version asked for ran already
}

model ModuleRemoveResult {
  module: string;
  source?: ModuleOrigin; // The removed module's running source, when recorded
}

model ModuleShowResult {
  module: ModuleListing;
  screens: ModuleScreenShown[];
  data: ModuleData[];
  programs: ModuleProgram[];
  commands: ModuleCommand[];
}

model ModuleScreen {
  name: string;
  title?: string; // The title module.toml gives it; absent when it gives none
  script?: string; // Its path in the module's folder; absent on a surface screen
  surface?: string; // The data name of the surface it draws in place of a script
  place: ModulePlace;
  at?: ModuleAt; // Where a title-bar screen stands in the title bar: start, middle or end
  opens?: string[]; // The file types it opens; absent when it opens none. The app offers such a screen through a file alone
  subject?: unknown; // The type of subject it opens for, as module.toml declares it (or "file" when opens is set); absent when it declares none
}

// The line is in the screen's script, and 0 when the problem names none.
model ScreenProblem {
  line: int32;
  text: string;
}

model ModuleScreenShown {
  ...ModuleScreen;
  shown: boolean; // A window runs this screen of the running version now
  problems: ScreenProblem[]; // What each window that shows it last said went wrong in its script, with the line
  warnings: string[]; // Each distinct warning its script logged in a window that shows it, such as a prop or a colour the screen was drawn without
}

model ModuleData {
  name: string;
  saved: boolean; // Saved to files and read back when the home restarts
}

// When a module's program runs. shown goes with every: runs start only while a tile or the sidebar shows a screen of the
// module.
enum ModuleProgramWhen { always, on_call: "on-call", shown }

model ModuleProgram {
  name: string;
  run: string[];
  always: boolean; // Started with the home and kept running
  on_call: boolean; // Runs a process only while a call for one of its commands is open
  every?: string; // Run this often, as a Go duration such as 1m0s
  when?: ModuleProgramWhen; // As module.toml gives it; absent for a program that gives every alone
}

model ModuleCommand {
  name: string;
  title?: string; // The title module.toml gives it, which offers it to the person in the app; absent when it gives none
  program?: string; // The program that carries it out
  screen?: string; // The screen that the app opens to carry it out
  data?: string; // The data that it saves its arguments to, as a new item
  read_only: boolean; // An agent may run it in attn_record, and attn saves no run of it
  where?: string; // Where the command runs ("home", "subject", or "args.<field>"); absent when placed by its files and subject
  args?: Record<unknown>; // The type of each argument, as module.toml declares it: a name ending in ? is optional. Absent when it declares none
  result?: unknown; // The type of the result, as module.toml declares it; absent when it declares none
}

// The version of a module that runs for a profile.
model ModuleSource {
  module: string;
  title: string; // The module's title, as module.toml gives it
  version: int32; // 0: as shipped by attn or a plugin
  built_in?: boolean; // true only when this module runs attn's shipped built-in, unchanged
  origin?: ModuleOrigin; // Where the running version came from
  files: Record<string>; // module.toml and the scripts, by path in the module's folder
  screens: ModuleScreen[]; // The screens module.toml declares, so an app draws them without reading TOML
  commands: ModulePersonCommand[]; // The commands the app offers in the palette and for a key: each has a title, and needs no arguments or asks the person for its one argument
}

model ModulePersonCommand {
  name: string;
  title: string;
  description?: string;
  search?: string[]; // More words that find it
  icon?: string; // The name of an icon, which the home does not check
  screen?: string; // The screen that carries it out: the app opens it and hands it the command
  data?: string; // The data that the home saves its arguments to
  ask?: ModuleAsk; // Absent when it runs without asking
  new?: string; // The command that makes a new item, which the palette lists after the items
}

// What the palette asks the person before it runs a command.
model ModuleAsk {
  words: string; // Shown in the empty field
  arg: string; // The argument that takes the answer
  optional: boolean; // Whether the command also runs with no answer
  list?: ModuleItemList; // The items to pick from; absent when the person writes a text
}

// A module's data that holds items by key.
model ModuleItemList {
  data: string;
  title: string; // The field of an item that names it
  newest?: string; // The field with the time an item was last used, in RFC 3339
}

// Sent to a profile's apps whenever another version of one of its modules runs.
model ModuleSourceEvent {
  event: "module_source";
  profile_id: ProfileID;
  ...ModuleSource;
}

// A module with the data the home holds for it and the state of its programs.
model ModuleLoaded {
  ...ModuleSource;
  data: Record<unknown>; // By data name
  programs: ModuleScreenProgram[];
}

// Every module of a profile, sent to an app on connect and when it switches to the profile.
// It replaces every module the app holds, with its data and its programs.
model ModuleSourcesEvent {
  event: "module_sources";
  profile_id: ProfileID;
  modules: ModuleLoaded[];
}

// A program as a screen reads it in store.of("attn")'s programs.
model ModuleScreenProgram {
  program: string;
  state: ModuleProgramStatus;
}

// What a screen reads of a program in store.of("attn")'s programs. stopped: nobody has started it, or somebody stopped it; changed:
// started on files the running version no longer has; crashed: it kept crashing, so attn stopped restarting it;
// started: somebody started it, whether a process of it runs now or not.
enum ModuleProgramStatus { stopped, changed, crashed, started }

// The state of each program of a module, sent to the profile's apps when one of its programs starts, stops or crashes for
// good, or a version is applied.
// Nothing is sent as a program that runs every so often starts and ends its runs.
model ModuleProgramsEvent {
  event: "module_programs";
  profile_id: ProfileID;
  module: string;
  programs: ModuleScreenProgram[];
}

// Load problems of a module that failed to load, sent to the profile's apps on connect, when they switch
// to the profile, and when a plugin reloads.
model ModuleProblemsEvent {
  event: "module_problems";
  profile_id: ProfileID;
  module: string;
  problems: ModuleProblem[];
}

// A profile's own module was removed.
model ModuleRemovedEvent {
  event: "module_removed";
  profile_id: ProfileID;
  module: string;
}

// The person starts or stops a module's program from an app, as attn module start and stop do.
// The app's press is the person's.
@extension("x-on", #{ home: true })
model ModuleProgramSetMessage {
  cmd: "module_program_set";
  module: string;
  program: string; // Empty names every program of the module
  running: boolean; // true starts it, false stops it
  request_id?: string;
}

model ModuleProgramSetResultEvent {
  event: "module_program_set_result";
  request_id?: string;
  success: boolean;
  error?: string;
  program?: ModuleProgramListing; // The program as it runs after the change
}

// The person reloads a folder-sourced module or updates a Git-sourced module from an app, as attn module reload and
// update do.
@extension("x-on", #{ home: true })
model ModuleRefreshMessage {
  cmd: "module_refresh";
  module: string;
  action: "reload" | "update";
  request_id?: string;
}

model ModuleRefreshResultEvent {
  event: "module_refresh_result";
  request_id?: string;
  success: boolean;
  version?: int32;
  changed?: boolean;
  error?: string;
}

// How a run of a module's command ended. ok: the program did it; refused: the program declined, saying why;
// unknown: the program answered that it cannot tell, or it ended, or the home restarted, before it answered, so it may or may not have acted.
enum ModuleCommandOutcome {
  ok,
  refused,
  `unknown`,
}

model ModuleCommandRunResult {
  module: string;
  command: string;
  run_id: string;
  outcome: ModuleCommandOutcome;
  reason?: string;
  result?: unknown; // What the program answered, of the type the command declares; only with outcome ok
}

// The desktop tile a run came from, or a tab beside an ask, which the home keeps no tile of.
model ModuleRunTile {
  desktop_id: string;
  tile_id: string;
  subject?: unknown; // What a tab beside an ask shows. The home reads a desktop tile's from the tile
}

// An app runs a module's command for the person. A run id names one run: the home runs a record or act command once,
// and a repeated id answers with the outcome and result recorded for it. A read command is not recorded, so a repeated
// id reads again.
@extension("x-on", #{ home: true })
model RunModuleCommandMessage {
  cmd: "run_module_command";
  profile_id: ProfileRef;
  module: string;
  command: string;
  args?: Record<unknown>;
  run_id: string;
  tile?: ModuleRunTile; // Absent when the screen is not in a tile
  request_id?: string;
}

// An app changes a module's data for the person, as attn module data put and remove do: with value, the value is
// put at path; without, the path is removed. path starts with a name the module declares under [data].
@extension("x-on", #{ home: true })
model ChangeModuleDataMessage {
  cmd: "change_module_data";
  profile_id: ProfileRef;
  module: string;
  path: string[];
  value?: unknown;
  request_id?: string;
}

model ChangeModuleDataResultEvent {
  event: "change_module_data_result";
  request_id?: string;
  success: boolean;
  error?: string;
  result?: ModuleDataChangeResult;
}

model RunModuleCommandResultEvent {
  event: "run_module_command_result";
  request_id?: string;
  success: boolean;
  error?: string;
  result?: ModuleCommandRunResult;
}

// stopped: nobody has started it, or somebody stopped it; changed: started on files that an update of its plugin
// replaced, so stopped until somebody starts it again; crashed: crashed too often, so stopped until started again; waiting:
// a program that runs every so often or on a call, between its runs.
enum ModuleProgramState { stopped, changed, starting, running, backoff, crashed, waiting }

// A module program at the home, or one running process of that program on an outpost.
model ModuleProgramListing {
  module: string;
  program: string;
  machine?: string; // Outpost name for a process on an outpost. Absent for the program at the home.
  run: string[];
  every?: string; // Run this often, as a Go duration such as 1m0s; absent for a program kept running
  on_call: boolean; // Runs a process only while a call for one of its commands is open
  when?: ModuleProgramWhen; // As module.toml gives it; absent for a program that gives every alone
  state: ModuleProgramState;
  pid?: int32; // While a process of it runs
  started_at?: string; // RFC3339: when the process that runs started
  restarts: int32; // Restarts since it last stayed up
  next_start_at?: string; // RFC3339: the next restart or run; absent for a program that waits for its module to be shown
  last_exit?: string; // How the last process ended
  log: string; // The file that holds its standard error, on the home's machine
}

model ModuleProgramsResult {
  programs: ModuleProgramListing[]; // By module, then program
}

model ModuleFilesResult {
  path: string; // The folder on the home's machine that the module's programs find in ATTN_MODULE_FILES
}

model ModuleDataResult {
  module: string;
  path: string[];
  value?: unknown; // Absent when nothing is at the path
}

model ModuleDataChangeResult {
  module: string;
  path: string[];
  changed: boolean; // False when the data already held that value, or nothing was there to remove
}

// One change to a module's data: a value put at a path, or with no value, the path removed. The path starts with a
// name the module declares under [data].
model ModuleDataChange {
  path: string[];
  value?: unknown;
}

// A module's data changed at the home, sent to the profile's apps. On connect, and when an
// app switches to the profile, each module's data comes as one put for each top-level name that holds a value.
model ModuleDataChangedEvent {
  event: "module_data_changed";
  profile_id: ProfileID;
  module: string;
  changes: ModuleDataChange[];
}

// One op or node refused while applying a surface frame.
model SurfaceRefusal {
  `op`?: int32;
  id?: string;
  reason: string;
}

// Result of opening or updating a session surface from a file.
model SurfaceOpenResult {
  surface: string;
  title?: string;
  address: string;
  desktop_id: string;
  tile_id: string;
  nodes: int32;
  refused?: SurfaceRefusal[];
}

// Result of reading a surface's plain form and any submitted answers.
model SurfaceReadResult {
  surface: string;
  title?: string;
  plain: string;
  nodes: int32;
  shown?: boolean;
  answers?: Record<unknown>;
  refused?: SurfaceRefusal[];
}

// One open session surface in the profile.
model SurfaceListing {
  surface: string;
  title?: string;
  address: string;
  session_id?: SessionID;
  desktop_id?: string;
  tile_id?: string;
  nodes: int32;
  streaming?: boolean;
}

model SurfaceListResult {
  surfaces: SurfaceListing[];
}

model SurfaceCloseResult {
  surface: string;
  closed: boolean;
}

model SurfaceShotResult {
  file: string;
  width: int32;
  height: int32;
}

model SurfacePressResult {
  missed?: string[];
}

// A tile of the caller's profile. `tile` names it in every tile command: its id, or <desktop id>/<tile id>
// when tiles on two desktops share the id.
model TileListing {
  tile: string;
  kind: string; // terminal, chat, or a tile kind
  title: string;
  desktop: string;
  desktop_id: string;
  active?: boolean; // The tile has the focus on its desktop
}

model TileListResult {
  tiles: TileListing[];
}

enum TileMethodEffect { read, record, act }

// A method of a tile. Types take the forms module.toml declares: a name ending in ? is optional.
model TileMethod {
  name: string;
  effect: TileMethodEffect;
  summary?: string;
  command?: string; // The attn command a built-in method runs; absent for a module's
  args?: Record<unknown>;
  result?: unknown;
}

model TileShowResult {
  tile: TileListing;
  opens?: string[]; // The file types the tile opens
  methods: TileMethod[];
  events?: TileEvent[]; // What the tile says happened; absent when it declares none, and when one method was asked for
}

model TileEvent {
  name: string;
  value?: unknown;
}

// The method's own result, whatever JSON it is.
model TileCallResult is Record<unknown>;

// The event's own value, whatever JSON it is; empty for an event without one.
model TileWaitResult is Record<unknown>;

model TileShotResult {
  file: string;
  width: int32;
  height: int32;
}

model TilePressResult {
  missed?: string[]; // The keys nothing in the tile took
}

model TileCloseResult {
  tile: string;
  closed: boolean;
}

model TileMoveResult {
  tile: string; // The tile's id after the move: a move onto a desktop that holds the same id gives it another
  desktop: string;
  desktop_id: string;
  from_desktop_id?: string;
  unchanged?: boolean;
  desktop_created?: boolean;
}

model DesktopRenameResult {
  desktop: string; // As tile ls shows it: the name, or the desktop's number without one
  desktop_id: string;
}

// An app runs an action on a session surface (outside any module) for the person, or for an agent that pressed.
@extension("x-on", #{ home: true })
model SurfaceActionMessage {
  cmd: "surface_action";
  profile_id: ProfileID;
  surface: string;
  action: string;
  node_id: string;
  args?: Record<unknown>;
  run_id: string;
  agent?: string; // The agent whose press led to it, as the tile_request named it
  request_id?: string;
}

model SurfaceActionResultEvent {
  event: "surface_action_result";
  request_id?: string;
  success: boolean;
  outcome?: ModuleCommandOutcome;
  reason?: string;
  error?: string;
}

// Opens a bidirectional line stream for a script outside a module to draw a session surface and hear actions and close.
@extension("x-on", #{ home: true })
model SurfaceStreamMessage {
  cmd: "surface_stream";
  profile_id?: ProfileRef;
  session_id?: SessionID;
  surface?: string;
  title?: string;
  directory?: string;
  no_focus?: boolean;
}

enum MachineSignal {
  term,
  kill,
}

// Sends a signal to one process of the machine host names. The machine refuses when
// pid now names a process with another start time.
@extension("x-on", #{ machine: "host" })
model MachineSignalMessage {
  cmd: "machine_signal";
  host: string;
  request_id?: string;
  pid: int32;
  started_at: string;
  signal: MachineSignal;
}

@extension("x-on", #{ session: "session_id" })
model AgentLaunchCloseMessage {
  cmd: "agent_launch_close";
  session_id: SessionID;
  phase: "prepare" | "cancel" | "drain" | "committed" | "released" | "notify";
  agent?: string;
  kind?: SessionKind;   // the session's kind, with agent; absent: terminal
  driver?: string;
  terminal_id?: TerminalID;
  signal?: string;
  profile?: ProfileID;
  conversation?: string;
  keeps_log?: boolean;  // released: the log of a chat stays, because the chat may come back
  copy?: CopyRow[];
}
model AgentLaunchCloseResult {
  driver?: string;
  view?: string;
}

// Reads what a terminal's runtime recorded about its launch, and its size.
@extension("x-on", #{ terminal: "terminal_id" })
model TerminalLaunchMessage {
  cmd: "terminal_launch";
  terminal_id: TerminalID;
}
model TerminalLaunchResult {
  params?: string;        // ptybackend.SessionLaunchParams as encoding/json
  unrecorded?: string;    // Why params is absent: nothing was recorded
  unrecordable?: boolean; // The machine's backend records no launch params at all
  read_error?: string;    // Why params is absent: the record could not be read
  cols?: int32;
  rows?: int32;
  lifecycle_id?: string;  // The run the terminal holds now
}

@extension("x-on", #{ terminal: "terminal_id" })
model TerminalWriteMessage {
  cmd: "terminal_write";
  terminal_id: TerminalID;
  data: string;
  source: string; // As pty_input's source
}

@extension("x-on", #{ terminal: "terminal_id" })
model TerminalReadTextMessage {
  cmd: "terminal_read_text";
  terminal_id: TerminalID;
  mode: TerminalReadMode;
  lines: int32;
  request_id?: string; // set by the WS frontend to correlate the result event
}
model TerminalText {
  text: string;
  block?: TerminalBlock;
  at_prompt: boolean;
  integration_seen: boolean;
  last_block_id: int64;
  prompt_block_id: int64;
  // The last line typed at the prompt, and the prompts the shell drew with no
  // line since, counted from the terminal's start.
  last_line_id?: safeint;
  prompts?: safeint;
}

// until line answers with the first line typed after after_line_id once it
// ends, or with refused once the shell draws a prompt past past_prompts and no
// line started.
@extension("x-on", #{ terminal: "terminal_id" })
model TerminalWaitBlockMessage {
  cmd: "terminal_wait_block";
  terminal_id: TerminalID;
  until: TerminalWaitUntil;
  after_block_id?: int64;
  past_prompt_block_id?: int64;
  first_prompt?: boolean;
  after_line_id?: safeint;
  past_prompts?: safeint;
  tail_lines?: int32;
}

// Signals a terminal's process. stop records that the user stopped it;
// ending_session_id notes that the terminal ends with that session.
@extension("x-on", #{ terminal: "terminal_id" })
model TerminalKillMessage {
  cmd: "terminal_kill";
  terminal_id: TerminalID;
  signal: string; // "SIGTERM", "SIGINT", "SIGHUP", "SIGKILL"
  stop?: boolean;
  ending_session_id?: SessionID;
}

@extension("x-on", #{ terminal: "terminal_id" })
model TerminalRemoveMessage {
  cmd: "terminal_remove";
  terminal_id: TerminalID;
}

// Sets the terminal theme every terminal on the machine named by host uses.
@extension("x-on", #{ machine: "host" })
model TerminalThemeMessage {
  cmd: "terminal_theme";
  host: string;
  foreground: string;
  background: string;
  cursor: string;
  ansi_palette: string[];
}

// The login shell on the machine named by host, whether it is expected to emit
// OSC 133 command marks, and the home directory ~ stands for there.
@extension("x-on", #{ machine: "host" })
model TerminalShellMessage {
  cmd: "terminal_shell";
  host: string;
}
model TerminalShellResult {
  shell: string;
  integration_expected: boolean;
  home: string; // Empty when the machine cannot tell
}


model TerminalMoveResult {
  terminal_id: TerminalID;
  session_id: SessionID;
  desktop_id: string;
  pane_id: string;
  from_desktop_id?: string;
  unchanged?: boolean;
  desktop_created?: boolean;
}

// Shows an existing leaf, an agent pane or a tile, like desktop_show_session.
// It never creates or moves a leaf.
model DesktopShowLeafMessage {
  cmd: "desktop_show_leaf";
  request_id: string;
  desktop_id: string;
  leaf_id: string;
}

// Moves a pane or tile beside anchor_id, within one desktop or between two
// desktops of one profile. A target shortcut slot is resolved or created; absent
// both target fields, create a desktop in the lowest free shortcut slot.
// An absent edge places beside the target's current active leaf. An explicit edge
// keeps the requested anchor, or docks against the root when no anchor is given.
// Destination creation and both layouts change in one transaction.
model DesktopMoveLeafMessage {
  cmd: "desktop_move_leaf";
  request_id: string;
  source_desktop_id: string;
  target_desktop_id?: string;
  target_shortcut_slot?: int32;
  leaf_id: string;
  with_delegates?: boolean;
  anchor_id?: string;
  edge?: LayoutDockEdge;
  leaf_share?: float64;         // The moved leaf's share of the new split, in (0,1)
  whole_column?: boolean;       // Moves leaf_id's column
  activate?: boolean;           // Absent means true, as today
}

// Removes a placement or a tile. It never closes an agent.
model DesktopRemoveLeafMessage {
  cmd: "desktop_remove_leaf";
  request_id: string;
  desktop_id: string;
  leaf_id: string;
}

// Closes a terminal tile. While another terminal runs its session, only this
// terminal ends; otherwise the session closes as unregister closes it.
model DesktopCloseTileMessage {
  cmd: "desktop_close_tile";
  request_id: string;
  desktop_id: string;
  tile_id: string;
}

model DesktopSetSplitRatioMessage {
  cmd: "desktop_set_split_ratio";
  request_id: string;
  desktop_id: string;
  split_id: string;
  ratio: float64;               // 0 clears a ratio set by hand: the split shares its column again
}

// Trades leaf_id's place with the tile above it in its column, or below it when
// down. Every tile in the column keeps its height. Refused when no tile is there.
model DesktopMoveInStackMessage {
  cmd: "desktop_move_in_stack";
  request_id: string;
  desktop_id: string;
  leaf_id: string;
  down: boolean;
}

// Folds every tile of leaf_id's stack but the one in use to its header when on,
// and unfolds them when off. The stack keeps the setting as it moves, and loses
// it when one tile is left. Turning it on for a tile alone in its column is
// refused.
model DesktopSetAccordionMessage {
  cmd: "desktop_set_accordion";
  request_id: string;
  desktop_id: string;
  leaf_id: string;
  on: boolean;
}

// Sets the wanted width of leaf_id's column. The width applies only while the
// tile area is at least area_cols wide, the area it was set at. An area_cols of
// 0 applies it wherever it fits the area.
model DesktopSetWantedColsMessage {
  cmd: "desktop_set_wanted_cols";
  request_id: string;
  desktop_id: string;
  leaf_id: string;
  cols: int32;                  // 0 clears
  area_cols: int32;
}

// Sets the narrowest width of a tile in desktop_id's row, in terminal columns,
// for that desktop alone. A cols of 0 clears it: the desktop follows the
// home's narrowest_tile_cols again.
model DesktopSetNarrowestColsMessage {
  cmd: "desktop_set_narrowest_cols";
  request_id: string;
  desktop_id: string;
  cols: int32;
}

model TileWindowFrame {
  x: float64;                   // logical points, the window's outer origin
  y: float64;
  width: float64;               // logical points, the window's inner size
  height: float64;
}

// Pops a pane or tile out into its own window, or saves the frame of one
// already out. The leaf stays in the desktop's tree.
model DesktopPopOutLeafMessage {
  cmd: "desktop_pop_out_leaf";
  request_id: string;
  desktop_id: string;
  leaf_id: string;
  frame: TileWindowFrame;
}

// Brings a popped leaf back into its column. A leaf that is not popped is left
// as is.
model DesktopBringBackLeafMessage {
  cmd: "desktop_bring_back_leaf";
  request_id: string;
  desktop_id: string;
  leaf_id: string;
}

// Docks a tile beside anchor_id or, absent, beside the active leaf. The tile
// becomes the active leaf.
model DesktopDockTileMessage {
  cmd: "desktop_dock_tile";
  request_id: string;
  desktop_id: string;
  tile_id: string;
  tile_kind: string;
  tile_params?: string;
  tile_session_id?: SessionID;
  anchor_id?: string;
  edge: LayoutDockEdge;
  tile_share?: float64;
}

// One tab of a browser tile, as the app names it. The app mints id when the tab
// opens and keeps it across restarts. Links from outside a pinned tab's page, and
// agents' opens, go to another tab.
model BrowserTab {
  id: string;
  url: string;
  title?: string;
  // The person's own name for a pinned tab, shown in place of its title.
  name?: string;
  pinned?: boolean;
}

// tile_tabs replaces a browser tile's tabs, and tile_tab_shown (default 0)
// says which of them the tile shows; tile_params becomes the shown tab's url.
// A single tab clears the list, unless it is pinned. A browser tile that shows a
// pinned tab opens tile_params in another tab. tile_tabs and tile_params never
// come together.
model DesktopUpdateTileMessage {
  cmd: "desktop_update_tile";
  request_id: string;
  desktop_id: string;
  tile_id: string;
  tile_params?: string;
  tile_session_id?: SessionID;
  tile_tabs?: BrowserTab[];
  tile_tab_shown?: int32;
}

model DesktopTileContentMessage {
  event: "desktop_tile_content";
  desktop_id: string;
  tile_id: string;
  tile_kind: string;
  host?: string;
  path: string;
  content: string;
  hash?: string;
  error?: string;
  review?: ReviewBundle;
  // Rises when the document's annotation draft changed outside the app, as
  // when an agent answers a question; the app then reads the draft again.
  annotations_generation?: safeint;
}

// The home sends each machine the full set of documents its shown markdown
// and editor tiles hold there; the machine watches them and answers each one's version.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model TileDocumentsWatchMessage {
  cmd: "tile_documents_watch";
  host?: string;
  documents: string[];
}

model TileDocumentVersion {
  path: string;
  version: safeint;
}

model TileDocumentVersions {
  documents: TileDocumentVersion[];
}

@extension("x-on", #{ home: true })
model TileDocumentChangedMessage {
  cmd: "tile_document_changed";
  path: string;
  version: safeint;
}

@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model TileDocumentReadMessage {
  cmd: "tile_document_read";
  host?: string;
  path: string;
  // Whose document it is: the app sends the profile it shows. The machine reads only what it opens for
  // that profile, and nothing when it is empty.
  profile_id: ProfileID;
  editor?: boolean; // for an editor tile, which takes any text file; absent for a markdown document
  request_id?: string;
}

// The app reads a markdown file from the machine that holds it, for a reader
// that is not a tile, such as the Asks panel, or for editing a remote markdown tile.
model TileDocumentReadResultMessage {
  event: "tile_document_read_result";
  request_id?: string;
  success: boolean;
  content?: string;
  hash?: string;
  error?: string;
}

model TileDocument {
  content: string;
  hash?: string;
  version: safeint;
  error?: DisplayReason;
  not_found?: boolean;
  // Present for a review document.
  review?: ReviewBundle;
}

// Hash-CAS write of a tile's document on the machine that holds it. profile_id and editor are set as they
// are on tile_document_read, and the machine refuses a file of attn's own or of another profile's Notebook.
// Unlike a read, a save, review_edit too, may name a profile other than the one the app shows, so that an
// edit made just before a profile switch is still saved.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model TileDocumentWriteMessage {
  cmd: "tile_document_write";
  host?: string;
  path: string;
  profile_id: ProfileID;
  editor?: boolean;
  content: string;
  base_hash?: string; // omitted = create-only; present = hash-CAS edit
  request_id?: string;
}

model TileDocumentWriteResultMessage {
  event: "tile_document_write_result";
  request_id?: string;
  success: boolean;
  hash?: string;
  version?: safeint;
  conflict?: boolean;
  current_hash?: string;
  error?: string;
}

// The app started the script of a module screen it shows, the script failed
// or was stopped, or the screen was hidden. The home keeps the last report of
// each place while the app stays connected, for a module of the profile the
// app shows, and module show says from it whether a window shows each screen
// of the running version and lists its problems.
model ModuleScreenReportMessage {
  cmd: "module_screen_report";
  // Where the app draws the screen: a tile's desktop and tile, or
  // module.sidebar, module.title-bar or module.shelf with <module>/<screen>.
  desktop_id: string;
  tile_id: string;
  module: string;
  screen: string;
  version: int32; // The module version whose script the place runs
  // False while no window shows the place: the app runs none of its script.
  // module, screen and version are empty once the place is gone.
  runs: boolean;
  // Why the script failed, was stopped, or an entry into it such as a handler
  // raised an error; absent while it runs well.
  problem?: string;
  // The line of the script the problem is at, when it names one.
  line?: int32;
  // Each distinct warning the script logged since it started, such as a prop
  // or a colour the screen was drawn without.
  warnings?: string[];
}

// The daemon asks the app that shows a tile for a picture of the tile's
// body, or to press in it as a person would, without moving the keyboard or the
// pointer. Points are in the tile's own points from its top left, as the
// picture shows them.
model TileRequestMessage {
  event: "tile_request";
  request_id: string;
  desktop_id: string;
  tile_id: string;
  action: TileAction;
  // Key names as a script's ui.keys lists them, each with an optional Shift+.
  keys?: string[];
  at?: TilePoint;
  drag?: TileDrag;
  hover?: TilePoint;
  agent?: string; // The agent that presses, such as Agent Fix the build, or none outside a session
}

enum TileAction {
  shot,
  press,
}

model TilePoint {
  x: float64;
  y: float64;
}

model TileDrag {
  from: TilePoint;
  to: TilePoint;
}

model TileResultMessage {
  cmd: "tile_result";
  request_id: string;
  success: boolean;
  // A shot's PNG, as base64, one pixel a point.
  png?: string;
  // The keys of a press that nothing in the tile took.
  missed?: string[];
  refused?: TileRefusal;
  error?: string;
}

// Why a window of the app did not act on a tile. A tile that is only out of the
// person's view on their desktop is no reason: the app draws it for the request.
enum TileRefusal {
  not_shown, // The window has no such tile to draw
  other_desktop, // The person is not on the tile's desktop
  window_hidden, // The window is hidden, minimized or wholly covered
  covered, // Home, a panel or a dialog covers the desktop
  terminal, // A terminal out of view, whose cells the app draws only in view
}

// The home puts a tile's picture on the machine of the agent that asked for it.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model TileShotWriteMessage {
  cmd: "tile_shot_write";
  host?: string;
  path: string;
  // The PNG, as base64.
  png: string;
}

// A review document resolved on the machine that holds its files. Line
// numbers in the document are at head; rows show the file now with the change
// from base.
model ReviewBundle {
  frame: string;                 // brief | walkthrough | map
  repository: string;
  base?: string;                 // absent for a tour of unchanged code
  head: string;
  stops: ReviewStop[];
  files: ReviewFile[];           // the change, base to now
  flows: ReviewFlow[];
  not_shown: ReviewNotShown[];
  navigation: ReviewNavigation[];
  problems: ReviewProblem[];
}

model ReviewStop {
  heading_line: int32;           // the stop's heading in the document
  path: string;
  from: int32;                   // at head, as written
  to: int32;
  now_from: int32;
  now_to: int32;
  changed_since_presented: boolean;
  file_hash: string;             // sha256 of the file now; empty when it is gone
  language?: string;
  rows: ReviewRow[];
  notes: ReviewNote[];
}

model ReviewRow {
  kind: string;                  // " " unchanged, "+" added, "-" removed since base
  old?: int32;                   // the line at base
  now?: int32;                   // the line now
  head?: int32;                  // the line at head, the snapshot the review presents; absent for a line head does not have
  text: string;
}

model ReviewNote {
  line: int32;                   // the note's line in the document
  from: int32;                   // at head, as written
  to: int32;
  now_from: int32;
  now_to: int32;
  look: boolean;                 // written L12!: the place to look
  text: string;
}

model ReviewFile {
  path: string;
  old_path?: string;             // set for a rename
  status: string;                // added | deleted | modified | renamed | copied | type_changed
  added: int32;
  removed: int32;
  binary: boolean;
}

// A mermaid sequenceDiagram fence. attn draws the subset of participants,
// actors and messages; a fence with any other line is not drawn and shows as
// a mermaid figure.
model ReviewFlow {
  line: int32;                   // the opening fence in the document
  side?: string;                 // before | after, from the fence's info string
  drawn: boolean;
  participants: ReviewFlowParticipant[];
  messages: ReviewFlowMessage[];
  note?: string;                 // the diagram's caption: a Note before the first message
  groups: ReviewFlowGroup[];     // ordered by line; an outer block comes before the blocks inside it
}

model ReviewFlowGroup {
  line: int32;                   // the block's opening line, or its else, and or option line
  kind: string;                  // rect | opt | loop | alt | else | critical | option | par | and | break
  label: string;                 // the text after the keyword as written; a rect's is its color
  first_message: int32;          // the line of the first message inside, nested blocks included
  last_message: int32;           // a block spans all its sections; a section, its own messages
  block?: int32;                 // for else, and and option: the line of the block it divides
}

model ReviewFlowParticipant {
  id: string;
  label: string;                 // as written; a <br/> starts its second line
  actor: boolean;
}

model ReviewFlowMessage {
  line: int32;
  from: string;                  // a participant id
  to: string;
  arrow: string;                 // the mermaid arrow as written: ->>, -->>, ->, -->, -x, --x, -), --)
  text: string;
  stop_line?: int32;             // heading_line of the stop its %% stop: comment names
  note?: string;                 // its caption: a Note between this message and the next
}

model ReviewNotShown {
  line: int32;
  path: string;
  reason: string;
}

model ReviewNavigation {
  language: string;
  state: string;                 // ready | starting | missing | failed
  detail?: string;
  started_at?: string;           // RFC 3339, while state is starting: when this start of the server began
  file: string;                  // the review's first file in the language, relative to the repository
  setup_session_id?: SessionID;  // the session setting up a server for the language, set by the home
}

// What open showed: the path or seed id, and a review document's problems.
model OpenResult {
  opened: string;
  problems?: ReviewProblem[];
}

model ReviewProblem {
  line: int32;                   // the document line; 0 for the document as a whole
  message: string;               // what is wrong and the fix
}


model ReviewStartResult {
  document: string;
  created: boolean;
  repository: string;
  base?: string;
  head: string;
  left_out: ReviewLeftOut[];
}

model ReviewLeftOut {
  path: string;
  reason: string;
}


model ReviewAnswerResult {
  question: string;
  document: string;
}

model ReviewReplyResult {
  mark: string;
  needs_user: boolean;
}

model ReviewCheckResult {
  problems: ReviewProblem[];
}

// One whole file of a review's repository, now, with the change from base,
// read on the machine that holds it.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model ReviewFileMessage {
  cmd: "review_file";
  host?: string;
  document: string;
  profile_id: ProfileID;            // whose document it is, as on tile_document_read
  path: string;                  // relative to the review's repository
  request_id?: string;
}

model ReviewFileResultMessage {
  event: "review_file_result";
  request_id?: string;
  success: boolean;
  error?: string;
  path?: string;
  rows?: ReviewRow[];            // every line now, and the lines removed since base
  hash?: string;                 // sha256 of the file now; empty when it is gone
  problem?: string;              // a limit the rows hit, and what it left out
}

// Replaces lines of a review's file with the user's text, on the machine that
// holds it, only while the file still has base_hash.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model ReviewEditMessage {
  cmd: "review_edit";
  host?: string;
  document: string;
  profile_id: ProfileID;            // whose document it is, as on tile_document_read
  path: string;                  // relative to the review's repository
  base_hash: string;             // sha256 of the file the text was edited against
  from: int32;                   // the lines now that the text replaces
  to: int32;
  text: string;
  request_id?: string;
}

model ReviewEditResultMessage {
  event: "review_edit_result";
  request_id?: string;
  success: boolean;
  error?: string;
  hash?: string;                 // sha256 of the file as written
  conflict: boolean;             // the file changed since base_hash; nothing was written
  current_hash?: string;
}

// Files of a review's repository by name, and lines by text, found with git
// on the machine that holds them.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model ReviewSearchMessage {
  cmd: "review_search";
  host?: string;
  document: string;
  profile_id: ProfileID;            // whose document it is, as on tile_document_read
  query: string;
  request_id?: string;
}

model ReviewSearchHit {
  path: string;
  line: int32;
  text: string;
}

model ReviewSearchResultMessage {
  event: "review_search_result";
  request_id?: string;
  success: boolean;
  error?: string;
  files?: string[];
  hits?: ReviewSearchHit[];
  problem?: string;              // a limit the results hit
}

// Records a review the user sent: the sent ref of the document names the head
// in its frontmatter, on the machine that holds the repository.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model ReviewSentMessage {
  cmd: "review_sent";
  host?: string;
  document: string;
  profile_id: ProfileID;            // whose document it is, as on tile_document_read
}


// Definition, uses or type of the name at a position in a review's file,
// answered by a language server on the machine that holds it.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model CodeNavMessage {
  cmd: "code_nav";
  host?: string;
  document: string;
  profile_id: ProfileID;            // whose document it is, as on tile_document_read
  path: string;                  // relative to the review's repository, or absolute outside it
  line: int32;                   // 1-based
  character: int32;              // UTF-16 code units, 0-based
  kind: string;                  // definition | references | hover
  request_id?: string;
}

model CodeNavLocation {
  path: string;                  // relative to the review's repository; absolute when outside it
  outside: boolean;              // outside the review's repository: shown read-only
  line: int32;                   // 1-based
  character: int32;              // UTF-16 code units, 0-based
  end_line: int32;
  end_character: int32;
  text: string;                  // the line, for a list of uses
}

model CodeNavResultMessage {
  event: "code_nav_result";
  request_id?: string;
  success: boolean;
  error?: string;
  language?: string;
  locations?: CodeNavLocation[];
  text?: string;                 // hover: the type, as the server words it
}


model CodeNavCheckResult {
  language: string;
  program: string;
  name?: string;                 // the name that resolved
  location?: CodeNavLocation;
  elapsed_ms: safeint;           // from the question to the answer, including a start
  tried: string[];               // the names asked about, in order
  starting?: boolean;            // the server was still starting when the call's bound ran out
}


model CodeNavStatusResult {
  bin_dir: string;
  origin?: string;
  languages: CodeNavLanguage[];
  servers: CodeNavServer[];
}

model CodeNavLanguage {
  language: string;
  source: string;                // built-in | setting
  setting_key?: string;
  definition: string;            // JSON, as stored
  program?: string;              // where the program was found
  missing?: string;              // why it was not
}

model CodeNavServer {
  language: string;
  folder: string;
  program: string;
  pid: safeint;
  state: string;                 // ready | starting | missing | failed
  detail?: string;
  started_at?: string;           // RFC 3339, while state is starting: when this start of the server began
  needed_by: string[];           // the shown review documents that need it
  rss_bytes?: safeint;
}



model CodeNavLinkResult {
  name: string;
  path: string;                  // the link
  target?: string;               // absent after an unlink
}


model CodeNavDefineResult {
  key: string;
  origin: string;
  definition?: string;
}

// Starts an agent on the review's machine that installs and links a language
// server for a language of a shown review, until `attn nav check` resolves a
// definition in the review's file.
@extension("x-on", #{ home: true })
model CodeNavSetupMessage {
  cmd: "code_nav_setup";
  request_id?: string;
  desktop_id: string;            // the review tile's desktop; the agent joins its profile
  host?: string;                 // the review's machine; absent for the home
  document: string;
  repository: string;
  language: string;
  file: string;                  // relative to the repository
  state: string;                 // missing | failed
  detail?: string;               // why there is no working server
  agent?: string;                // the harness that sets it up; absent uses the delegation fallback
}

model CodeNavSetupResultMessage {
  event: "code_nav_setup_result";
  request_id?: string;
  success: boolean;
  error?: string;
  session_id?: SessionID;
}

model ProfileActionResultMessage {
  event: "profile_action_result";
  request_id: string;
  action: string;               // Echo of the command name
  success: boolean;
  error?: string;
  error_code?: ProfileErrorCode;
  profile?: Profile;
  desktops?: Desktop[];
  pane_id?: string;             // Resolved leaf: placed, shown, or moved (after any rename)
  closed_session_id?: SessionID; // Session ended by desktop_close_tile, omitted when only the terminal closed
}

// Every live profile, sent to every client when one is created, renamed or deleted.
model ProfilesChangedMessage {
  event: "profiles_changed";
  profiles: Profile[];
}

// A leaf that a move between desktops carried. The move renames the leaf when
// the target already holds its id; the to_ ids are authoritative.
model LeafMoved {
  from_desktop_id: string;
  from_leaf_id: string;
  to_desktop_id: string;
  to_leaf_id: string;
}

model ProfileArrangementChangedMessage {
  event: "profile_arrangement_changed";
  profile: Profile;
  desktops: Desktop[];
  moved_leaves?: LeafMoved[];   // Moves between desktops since this client's previous arrangement, in commit order. Apply each move in turn.
  request_id?: string;          // Only on the copy answering the receiving client's own request (a spawn's session id), sent before its result
}

enum LaunchDesktopKind { automation, crew }
// desktop_id is where the item starts; desktop_name chooses a new desktop (on ⌘N when desktop_id is
// <profile_id>/desktop_N). Neither chooses nothing.
model LaunchDesktopSetting {
  desktop_id?: string;
  desktop_name?: string;
  label?: string;
}
model LaunchDesktopItem {
  kind: LaunchDesktopKind;
  item_id: string;
  name: string;
  profile_id: ProfileID;
  setting: LaunchDesktopSetting;
  confirmed: boolean;
}
@extension("x-on", #{ home: true })
model LaunchDesktopGetMessage {
  cmd: "launch_desktop_get";
  request_id: string;
  kind: LaunchDesktopKind;
  item_id: string;
}
@extension("x-on", #{ home: true })
model LaunchDesktopSetMessage {
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
  desktop_ref?: string;
  cmd: "launch_desktop_set";
  request_id: string;
  kind: LaunchDesktopKind;
  item_id: string;
  setting?: LaunchDesktopSetting;
  desktop_name?: string;
}
model LaunchDesktopResultMessage {
  event: "launch_desktop_result";
  request_id: string;
  action: string;
  success: boolean;
  error?: string;
  item?: LaunchDesktopItem;
  desktops?: Desktop[];
  items?: LaunchDesktopItem[];
}

// Rename a session's display label. The stored label is authoritative once set:
// it survives session re-registration and respawn so a rename is durable.
@extension("x-on", #{ home: true })
model RenameSessionMessage {
  cmd: "rename_session";
  session_id: SessionID;
  label: string;
  // Set, the home answers with command_outcome once the command has ended.
  request_id?: string;
}

// Make a bot in the selected profile, with its bot chat and bot folder.
@extension("x-on", #{ home: true })
model BotNewMessage {
  cmd: "bot_new";
  request_id: string;
  name: string;
}

// Change a bot: only the fields that change.
@extension("x-on", #{ home: true })
model BotSetMessage {
  cmd: "bot_set";
  request_id: string;
  bot: string;                  // The bot's id or name
  name?: string;
  description?: string;
  instructions?: string;
}

// Bring back a bot's text from before its newest change, as a new version.
@extension("x-on", #{ home: true })
model BotRevertMessage {
  cmd: "bot_revert";
  request_id: string;
  bot: string;                  // The bot's id or name
  what: BotText;
  version?: int32;              // Refused unless this is still the newest version
}

// Read the kept versions of a bot's texts, answered with bot_versions.
@extension("x-on", #{ home: true })
model BotVersionsGetMessage {
  cmd: "bot_versions_get";
  bot: string;                  // The bot's id
}

// Read an exchange between two bots, and those that the same bot began in the same turn, for the screen whose subject
// names it, answered with bot_exchanges.
@extension("x-on", #{ home: true })
model BotExchangesGetMessage {
  cmd: "bot_exchanges_get";
  exchange: string;             // The id of its first message
}

// Read what the skills of a bot hold now, answered with bot_skills.
@extension("x-on", #{ home: true })
model BotSkillsGetMessage {
  cmd: "bot_skills_get";
  bot: string;                  // The bot's id
}

// Read one change of a skill, answered with bot_skill_change.
@extension("x-on", #{ home: true })
model BotSkillChangeGetMessage {
  cmd: "bot_skill_change_get";
  bot: string;                  // The bot's id
  skill: string;
  version: int32;               // The version that the change made
}

// Give a bot a skill.
@extension("x-on", #{ home: true })
model BotSkillNewMessage {
  cmd: "bot_skill_new";
  request_id: string;
  bot: string;                  // The bot's id or name
  title: string;                // The name that the user sees; attn makes the folder's name of it
  description: string;
  steps: string;
}

// Change a skill: only the fields that change.
@extension("x-on", #{ home: true })
model BotSkillSetMessage {
  cmd: "bot_skill_set";
  request_id: string;
  bot: string;                  // The bot's id or name
  skill: string;
  version?: int32;              // Set, the change is refused once the skill moved past it
  title?: string;
  description?: string;
  steps?: string;
  file?: BotSkillFileText;
}

// One of a skill's files other than its SKILL.md, with its whole new text.
model BotSkillFileText {
  path: string;
  text: string;
}

@extension("x-on", #{ home: true })
model BotSkillRemoveMessage {
  cmd: "bot_skill_remove";
  request_id: string;
  bot: string;                  // The bot's id or name
  skill: string;
  version?: int32;              // Set, the removal is refused once the skill moved past it
  file?: string;                // Set, only this file goes
}

// Undo a skill's newest change in all its files, a removal among them.
@extension("x-on", #{ home: true })
model BotSkillRevertMessage {
  cmd: "bot_skill_revert";
  request_id: string;
  bot: string;                  // The bot's id or name
  skill: string;
  version?: int32;              // Set, the revert is refused once the skill moved past it
}

// Read all that a bot remembers, answered with bot_memory.
@extension("x-on", #{ home: true })
model BotMemoryGetMessage {
  cmd: "bot_memory_get";
  bot: string;                  // The bot's id
}

// Give a bot a fact to remember, or one of its facts another text. The fact then rests on no words from the chat.
@extension("x-on", #{ home: true })
model BotMemorySetMessage {
  cmd: "bot_memory_set";
  request_id: string;
  bot: string;                  // The bot's id or name
  fact?: int32;                 // Absent for a new fact
  version?: int32;              // Set, the change is refused once the fact moved past it
  text: string;
}

// Say that a fact is still right, which ends its doubt.
@extension("x-on", #{ home: true })
model BotMemoryKeepMessage {
  cmd: "bot_memory_keep";
  request_id: string;
  bot: string;                  // The bot's id or name
  fact: int32;
  version?: int32;              // Set, the change is refused once the fact moved past it
}

@extension("x-on", #{ home: true })
model BotMemoryRemoveMessage {
  cmd: "bot_memory_remove";
  request_id: string;
  bot: string;                  // The bot's id or name
  fact: int32;
  version?: int32;              // Set, the removal is refused once the fact moved past it
}

// Undo a fact's newest change, a removal among them.
@extension("x-on", #{ home: true })
model BotMemoryRevertMessage {
  cmd: "bot_memory_revert";
  request_id: string;
  bot: string;                  // The bot's id or name
  fact: int32;
  version?: int32;              // Set, the revert is refused once the fact moved past it
}

// Read the profile's automations with their newest runs, answered with
// automation_states. A client reads them again as automations_changed names them.
@extension("x-on", #{ home: true })
model AutomationStatesGetMessage {
  cmd: "automation_states_get";
  definition_ids?: safeint[];   // Absent: every automation, with the removed ones attn still keeps
}

// Read the kept versions of an automation, answered with automation_versions.
@extension("x-on", #{ home: true })
model AutomationVersionsGetMessage {
  cmd: "automation_versions_get";
  definition_id: safeint;
}

// Read an ask by its id, for the chat card that names it, answered with ask_read.
@extension("x-on", #{ home: true })
model AskGetMessage {
  cmd: "ask_get";
  ask_id: string;
}

// Read a seed with every seed below it, closed ones too, for the screen whose subject names it, answered with
// garden_plot_read.
@extension("x-on", #{ home: true })
model GardenPlotGetMessage {
  cmd: "garden_plot_get";
  seed_id: string;
}

// Remove a bot and its bot chat. Its bot folder stays.
@extension("x-on", #{ home: true })
model BotRemoveMessage {
  cmd: "bot_remove";
  request_id: string;
  bot: string;                  // The bot's id or name
}

// Give a bot of the selected profile a routine. One of cron and at is set.
@extension("x-on", #{ home: true })
model RoutineNewMessage {
  cmd: "routine_new";
  request_id: string;
  bot: string;                  // The bot's id or name
  name: string;
  cron?: string;
  at?: string;                  // One local date and time in time_zone, or on the home's clock without one
  time_zone?: string;           // Absent follows the home's clock
  catch_up?: RoutineCatchUp;    // Absent is latest
  prompt: string;
}

// Change a routine: only the fields that change. Given cron replaces at, and
// given at replaces cron.
@extension("x-on", #{ home: true })
model RoutineSetMessage {
  cmd: "routine_set";
  request_id: string;
  routine: int32;
  revision?: int32;             // Set, the change is refused once the routine moved past it
  name?: string;
  cron?: string;
  at?: string;
  time_zone?: string;           // Empty goes back to the home's clock
  catch_up?: RoutineCatchUp;
  prompt?: string;
  enabled?: boolean;
}

@extension("x-on", #{ home: true })
model RoutineRemoveMessage {
  cmd: "routine_remove";
  request_id: string;
  routine: int32;
  revision?: int32;             // Set, the removal is refused once the routine moved past it
}

// Start a run of a routine now, leaving its schedule as it is.
@extension("x-on", #{ home: true })
model RoutineRunMessage {
  cmd: "routine_run";
  request_id: string;
  routine: int32;
}

// Undo a routine's newest change, a removal among them.
@extension("x-on", #{ home: true })
model RoutineRevertMessage {
  cmd: "routine_revert";
  request_id: string;
  routine: int32;
  revision?: int32;             // Set, the revert is refused once the routine moved past it
}

// Pin or clear a per-session context-window cap (tokens). cap > 0 pins; cap 0
// clears the pin so the launch falls back to the chief or per-agent default
// settings. A changed pin on a live claude/codex session reloads the agent in
// place (resume-preserving) so the cap takes effect immediately.
@extension("x-on", #{ home: true })
model SetSessionContextWindowCapMessage {
  cmd: "set_session_context_window_cap";
  session_id: SessionID;
  cap: int32;
}

// Assign or remove the instance-wide chief-of-staff role. Assigning a new
// session transfers the singleton role from the previous holder.
// ============================================================================
// Result/Event Messages (Daemon → Client)
// ============================================================================

model TerminalBinding {
  terminal_id: TerminalID;
  session_id: SessionID;
  // The open ask that holds the terminal in place of a pane. It ends when the
  // ask stops being open, unless a pane takes it first.
  ask_id?: string;
  // The failed home move check that holds the terminal in place of a pane, on
  // the move's target. It ends when a check run of that machine finds the
  // check passing, or when a move to any machine starts, unless a pane takes
  // it first.
  move_check?: string;
  // The chat sign-in that holds the terminal in place of a pane, on the
  // session's machine. The app that opened it ends it.
  chat_sign_in?: ChatSignInPlace;
}

model TerminalBindingsUpdatedMessage {
  event: "terminal_bindings_updated";
  terminal_bindings: TerminalBinding[];
}

model InitialStateMessage {
  event: "initial_state";
  protocol_version?: string;
  source_fingerprint?: string;
  home_build?: string;
  daemon_instance_id?: string;
  sessions?: Session[];
  terminal_bindings?: TerminalBinding[];
  profiles?: Profile[];
  // The profile this connection is scoped to, and its desktops.
  selected_profile_id?: ProfileID;
  desktops?: Desktop[];
  prs?: PR[];
  repos?: RepoState[];
  authors?: AuthorState[];
  github_hosts?: string[];
  // Set while the daemon refuses to poll GitHub for this instance; empty when polling is on.
  github_polling_off_reason?: string;
  settings?: Record<string>;
  warnings?: DaemonWarning[];
  seeds?: Seed[];
  // How many seeds the garden holds, beside the bounded `seeds`. Carried here
  // as well as on garden pushes so a client that connects to an over-large
  // garden knows it is short before anything moves.
  seeds_total?: int32;
  // The selected profile's curated Garden beds, alphabetically by name.
  garden_beds?: GardenBed[];
  // Exact root-level closed seed counts for the selected profile, excluding
  // completed plots that still have open children below them.
  garden_closed_counts?: GardenClosedCounts;
  // The crew roster, so the sidebar draws every member — in session or between sessions — from
  // the first push rather than asking for one.
  crew?: CrewMember[];
  // The selected profile's bots, as bots_updated carries them; absent while bots_enabled is off.
  bots?: Bot[];
  // The selected profile's asks, as asks_updated carries them.
  asks?: Ask[];
  // The order of the selected profile's queue, as queue_order_updated carries it.
  queue_order?: QueueOrder;
  // What the selected profile's user has written and not sent.
  drafts?: Draft[];
  // Every vent the selected profile keeps, newest first.
  vents?: Vent[];
  // The selected profile's shared Codex versions, absent while Shared Codex is
  // off.
  shared_codex?: SharedCodexState;
  // Every outpost, as outposts_updated carries them, so a tile knows its
  // host's reach from the first push.
  outposts?: OutpostInfo[];
  // The name of the home's own machine, as outposts_updated carries it.
  home_name?: string;
  // The lasting machine id of the home's own machine.
  home_machine_id?: string;
  // The groups of the home's own machine, as outposts_updated carries them.
  home_groups?: string[];
  update_run?: UpdateRun;
}

model SessionRegisteredMessage {
  event: "session_registered";
  session: Session;
}

model SessionUnregisteredMessage {
  event: "session_unregistered";
  session: Session;
}

// The answer to a forwarded unregister, from the daemon that owns the session.
model SessionCloseResultMessage {
  event: "session_close_result";
  session_id: SessionID;
  accepted: boolean;
  error?: string;
}

model SessionStateChangedMessage {
  event: "session_state_changed";
  session: Session;
}

model SessionsUpdatedMessage {
  event: "sessions_updated";
  sessions?: Session[];
}

// Result of a rename_session command. cmd echoes the command name and id is the
// renamed session_id, so the client can match it to the pending request. The
// renamed session is also broadcast separately via session_state_changed.
model RenameResultMessage {
  event: "rename_result";
  cmd: string;
  id: SessionID;
  success: boolean;
  error?: string;
}

// Reply to set_session_context_window_cap, correlated by session_id. cap
// echoes the pin that is now stored (0 = cleared). The updated session is also
// broadcast separately via sessions_updated.
model SessionContextWindowCapResultMessage {
  event: "session_context_window_cap_result";
  session_id: SessionID;
  cap: int32;
  success: boolean;
  error?: string;
}


// ============================================================================
// Asks: an agent's questions the user answers from one place
// ============================================================================

enum AskQuestionKind {
  one,
  any,
  text,
  file,
  number,
}

enum AskWhenOp {
  eq,
  neq,
}

model AskWhen {
  key: string;
  `op`: AskWhenOp;
  value: string;
}

model AskNumberSpec {
  integer?: boolean;
  min?: float64;
  max?: float64;
}

model AskChoice {
  label: string;
  description?: string;
}

// One question of an ask. key is stable within its ask ("q1", "q2", ... or a
// slug given on the opener). recommended names a choice label; on a text or
// number question it is a suggested answer. default is set on an unconditional
// one-choice question only.
model AskQuestion {
  key: string;
  kind: AskQuestionKind;
  prompt: string;
  context?: string;
  choices: AskChoice[];
  recommended?: string;
  default?: AskDefault;
  when?: AskWhen[];
  number?: AskNumberSpec;
}

// The choice the agent goes with when no answer has come by due_at, an
// RFC3339 time. At due_at attn tells the agent once; the ask stays open.
model AskDefault {
  choice: string;
  due_at: string;
}

// An ask reads as its parts in order: markdown, or one question. An
// amendment (`attn ask amend`) is a markdown part after them, with the time it
// was added.
model AskPart {
  markdown?: string;
  question?: AskQuestion;
  amended_at?: utcDateTime;
}

enum AskReferenceKind {
  file,
  command,
}

// A place an ask's subject or markdown names: a link's file, or the folder
// written after a code block's language. text is the link destination or the
// address as written; host is the machine, absent for this daemon's own; path
// is absolute; line is the line of the markdown, or of its amendment, it is
// on, and 0 for a link in the subject the agent wrote.
model AskReference {
  kind: AskReferenceKind;
  text: string;
  host?: string;
  path: string;
  line: int32;
}

// A command block of an ask, counted from 1 in reading order across its
// parts, and what the asking agent receives when it runs: its exit status and
// duration, with tail its last lines, and with file the file it makes. shell
// names the shell it runs in; absent, the machine's login shell. file is the
// path as the block names it, from its folder or from ~/.
model AskCommand {
  index: int32;
  shell?: string;
  tail?: boolean;
  file?: string;
  runs?: AskCommandRun[];
}

enum AskCommandRunState {
  running,
  ended,
  refused,
  not_ended,
}

// One run of a command block, in a shell attn opened for it. exit_code is
// the status of the last statement on the line. A refused run never ran: why
// holds the shell's words. A run not_ended was still running when the ask was
// answered or attn restarted.
model AskCommandRun {
  run: int32;
  machine: string;
  state: AskCommandRunState;
  exit_code?: int32;
  duration_ms?: safeint;
  why?: string;
}

// Checks a command block on the machine named by host before attn types it:
// the shell it runs in (shell, or the machine's login shell) is there, and
// that shell's parser reads the text. refused holds the parser's words.
@extension("x-on", #[#{ machine: "host" }, #{ here: true }])
model AskCommandCheckMessage {
  cmd: "ask_command_check";
  host?: string;
  shell?: string;
  text: string;
}

model AskCommandCheckResult {
  shell: string;
  refused?: string;
}

// An ask is about a seed its agent tends: the agent's stake, or the seed it
// named. It is addressed to the seed's tender, so whoever tends the seed next
// holds it. Wither closes it, and so does harvest when it has questions; an ask
// without questions awaits no answer, so it outlives a harvest until the user
// dismisses or answers it. The answer is a note on the seed.
// An agent that tends no seed asks without one: the ask is addressed to its
// crew member, or else to its session, and the answer is user input in that
// inbox.
// base_dir is where the agent asked from; relative image paths resolve there.
model Ask {
  id: string;
  session_id: SessionID;
  crew_member?: string;
  seed_id?: string;
  seed_title?: string;
  seed_slug?: string;
  subject: string;
  parts: AskPart[];
  base_dir: string;
  // The ask's default place: the asking session's machine, absent for this
  // daemon's own, and its folder.
  host?: string;
  cwd?: SavedPath;
  // The files its links name and the folders its code blocks name, resolved
  // when the ask opened or was amended. Clients follow these and never read an
  // address in the markdown.
  references?: AskReference[];
  commands?: AskCommand[];
  created_at: string;
  re?: AskThread;
  reply?: AskReply;
  // No agent takes the answer: the asking session closed, or nobody tends the
  // seed and no answer resumes its tender. An answer or follow-up with
  // to_chief goes to the profile's Chief instead.
  stranded?: boolean;
}

// The earlier ask a follow-up ask follows, copied when the follow-up opens,
// because a replied ask is forgotten a day after its reply. subject, answer
// and answered_at are absent when the earlier ask was already gone, and answer
// and answered_at while it was unanswered or when the user dismissed it. answer
// is markdown: each question with the user's answer, their note and the names of
// the files they attached. answered_at is an ISO timestamp.
model AskThread {
  ask_id: string;
  subject?: string;
  answer?: string;
  answered_at?: string;
  answered_by?: string;
}

// What the user sent when they answered an ask; answered_at is an ISO timestamp.
// attachments are every file the answer carried, on its note and on its file
// questions, in the order sent; each file question's answer names its own.
// dismissed: the user cleared an ask without questions and sent nothing, so
// answers is empty, note and attachments are absent, and no agent was told.
// answered_by: the MCP client that answered in its own name, or the bot that
// answered its worker; absent when the answer is the user's. reason: why the
// bot answered so.
model AskReply {
  answers: AskAnswer[];
  note?: string;
  attachments?: Attachment[];
  dismissed?: boolean;
  answered_at: string;
  answered_by?: string;
  reason?: string;
}

// The home's half of `attn ask`: the daemon on the asker's machine read the
// images the markdown shows and sends the ask with them. seed_id names a seed
// the session tends; without it the ask is about the session's stake, when it
// has one. re names the earlier ask this one follows.
@extension("x-on", #{ home: true })
model AskOpenMessage {
  cmd: "ask_open";
  session_id: SessionID;
  seed_id?: string;
  re?: string;
  markdown: string;
  subject?: string;
  base_dir: string;
  images?: AskImage[];
}

// The home's half of `attn ask amend`: markdown appended to an open ask,
// with the images it shows, read on the amending session's machine as for
// ask_open. It carries no question blocks, so the ask's question keys never
// change. Whoever may close the ask may amend it.
@extension("x-on", #{ home: true })
model AskAmendMessage {
  cmd: "ask_amend";
  session_id: SessionID;
  ask_id: string;
  markdown: string;
  base_dir: string;
  images?: AskImage[];
}

// A local image the ask's markdown shows, read by the asking CLI. path is the
// image's absolute path on the asker's machine, as the markdown resolves
// against base_dir; the home keeps the bytes for as long as it keeps the ask.
model AskImage {
  path: string;
  data_base64: string;
}

// Where a file is: exactly one of the fields is set.
model FileAddress {
  path?: PathAddress;
  ask_picture?: AskPictureAddress;
  attachment?: AttachmentAddress;
  notebook_file?: NotebookFileAddress;
  seed_file?: SeedFileAddress;
  module_file?: ModuleFileAddress;
}

// A file on a machine. An absent host is the home.
model PathAddress {
  host?: string;
  path: string;
}

// A picture of an ask, from the home's copy. path is the absolute path the
// ask's markdown resolves the picture to against its base_dir.
model AskPictureAddress {
  ask_id: string;
  path: string;
}

model AttachmentAddress {
  id: string;
}

// An absent root is the profile's Notebook.
model NotebookFileAddress {
  root?: string;
  path: string;
}

model SeedFileAddress {
  seed_id: string;
  filename: string;
}

model ModuleFileAddress {
  module: string;
  path: string;
}

// Who links a file, and so owns the home's copy of it: exactly one of the
// fields is set.
model FileOwner {
  ask_id?: string;
  session_id?: SessionID;
}

// Open a file by its address. The ticket in the answer names one version of the
// file: GET /file/<ticket> on the app's daemon streams it, with Range, until the
// app disconnects or changes profile. shown_by is the ask or chat whose link the
// app follows: when the file is gone or its machine is unreachable, the answer
// is the copy that the home kept for it, with copy_made_at.
model FileOpenMessage {
  cmd: "file_open";
  request_id: string;
  address: FileAddress;
  shown_by?: FileOwner;
}

// The machine that runs a chat tells the home which files a message of the
// chat's agent links, once the message ended, so the home keeps copies of them.
// named are the files there that the message links or writes the path of.
@extension("x-on", #{ home: true })
model FilesLinkedMessage {
  cmd: "files_linked";
  session_id: SessionID;
  paths: string[];
  named?: string[];
}

// The home asks the machine that runs a chat for the path behind a link that a
// phone follows. It is refused unless entry is a message of the chat's agent
// that links target.
@extension("x-on", #{ session: "session_id" })
model ChatLinkPathMessage {
  cmd: "chat_link_path";
  session_id: SessionID;
  entry: string;
  target: string;
}

model ChatLinkPathResult { path: string; }

model OpenedFile {
  ticket: string;
  name: string;
  media_type: string;
  bytes: safeint;
  version: string;
  text: boolean;                 // its first bytes are UTF-8 text, as the machine that has it read them
  path_here?: string;            // set when the file is on the app's own machine
  place?: PathAddress;           // the machine and path the file was read from; absent for a file inside a module's build
  copy_made_at?: string;         // set when this is the home's copy, at place, and not the file the address names; an ISO timestamp
  leads_to?: string;             // set when the path in place is a symbolic link: the file it leads to, on the same machine
}

model FileOpenResultMessage {
  event: "file_open_result";
  request_id: string;
  success: boolean;
  error?: string;
  file?: OpenedFile;
}

// Put a file on a machine, so that a program there can open it by its path. An
// absent host is the app's own machine. A file already there stays where it is;
// any other goes to that machine's file cache, read-only and under its own name,
// and older files leave the cache for it. file_bring_progress events come before
// the result while the file is copied. It ends when the app disconnects or
// changes profile.
model FileBringMessage {
  cmd: "file_bring";
  request_id: string;
  address: FileAddress;
  host?: string;
}

// How much of the file has gone to the machine, out of total.
model FileBringProgressMessage {
  event: "file_bring_progress";
  request_id: string;
  bytes: safeint;
  total: safeint;
}

model FileBringResultMessage {
  event: "file_bring_result";
  request_id: string;
  success: boolean;
  error?: string;
  path?: string;                 // the file's path on the machine it was brought to
}

// enabled says whether the session launched with asks; asks are its open ones.
model AskListResult {
  enabled: boolean;
  asks: Ask[];
  // Open asks of the agents this session oversees: the agents below it in its
  // delegation chain, or every agent in the profile for the chief. Never this
  // session's own.
  overseen: OverseenAsk[];
}

// from is the asker: the seed's tender for an ask about a seed, the crew
// member for a member's ask, and the asking session otherwise.
model OverseenAsk {
  ask: Ask;
  from: ActorView;
}

// held is false for an ask the session does not hold. overseen is set when it
// oversees the asker, and so may withdraw the ask. markdown is the ask as its
// agent wrote it. outcome is absent while the ask is open;
// afterward it is markdown: the user's answers, note and file names, or that
// they dismissed the ask.
model AskShowResult {
  ask: Ask;
  markdown: string;
  outcome?: string;
  from: ActorView;
  held: boolean;
  overseen?: boolean;
}

// The ask a session withdrew (`attn ask close`).
model AskCloseResult {
  id: string;
}

// The ask answered through `ask answer`.
model AskAnswerCommandResult {
  id: string;
}

// The worker's question that its bot brought to the user.
model AskPassResult {
  id: string;
}

// picked holds choice labels; other is the user's own choice on a one/any
// question; text is the answer to a text question. condition qualifies a pick
// on a one/any question, and needs one. attachments answer a file question:
// ready files uploaded with attachment_put, owned by this ask. artifact names
// the artifact whose proposed answer the user took, unchanged.
model AskAnswer {
  key: string;
  picked: string[];
  other?: string;
  text?: string;
  condition?: string;
  attachments?: string[];
  artifact?: AskAnswerArtifact;
}

// An artifact the ask links, at the version the user had on screen: when they
// took the answer it proposed with window.attn.answer, or when they sent.
model AskAnswerArtifact {
  artifact_id: string;
  version: int32;
}

// attachments name ready files uploaded with attachment_put, owned by this ask.
model AskAnswerMessage {
  cmd: "ask_answer";
  request_id: string;
  ask_id: string;
  // Stable across attempts to send the same answer.
  answer_id?: string;
  answers: AskAnswer[];
  note?: string;
  attachments?: string[];
  // Each artifact of the ask the user opened in the app they answer from, at the
  // version it last showed there; the agent reads them with the answer.
  artifacts_seen?: AskAnswerArtifact[];
  // Send the answer to the profile's Chief, because the ask is stranded. Refused
  // while an agent takes the answer, and when the profile has no Chief. An ask
  // about a seed still keeps the answer as a note.
  to_chief?: boolean;
}

model AskAnswerResultMessage {
  event: "ask_answer_result";
  request_id: string;
  ask_id: string;
  success: boolean;
  error?: string;
}

// The user clears an ask without questions and sends nothing. It wakes no
// agent. A seed keeps a note that says so. Dismissing a dismissed ask succeeds,
// and an ask with questions takes an answer instead.
model AskDismissMessage {
  cmd: "ask_dismiss";
  request_id: string;
  ask_id: string;
}

model AskDismissResultMessage {
  event: "ask_dismiss_result";
  request_id: string;
  ask_id: string;
  success: boolean;
  error?: string;
}

// The user's follow-up on an ask they already answered or dismissed, typed into
// the conversation of whoever holds the ask now, as an answer is. A seed also
// keeps it as a note. An open ask takes an answer instead, and a forgotten
// one takes nothing.
model AskFollowUpMessage {
  cmd: "ask_follow_up";
  request_id: string;
  ask_id: string;
  // Stable across attempts to send the same follow-up.
  follow_up_id?: string;
  text: string;
  // Send the follow-up to the profile's Chief, as an answer's to_chief does.
  to_chief?: boolean;
}

model AskFollowUpResultMessage {
  event: "ask_follow_up_result";
  request_id: string;
  ask_id: string;
  success: boolean;
  error?: string;
  // The session the follow-up went to, the one holding the ask when it was
  // sent. Absent when no session holds it: the follow-up then waits for the
  // ask's next holder, such as the seed's next tender.
  holder?: SessionID;
}

enum DraftKind {
  chat: "chat",
  ask: "ask",
  annotations: "annotations",
  quick_capture: "quick_capture",
}

// Where a draft belongs. id names a chat's session, an ask, the session whose
// terminal is annotated, or the profile a quick capture is written in. A chat's
// draft goes when the chat closes, an ask's when the ask is answered or closed,
// and a session's annotations when attn forgets the session.
model DraftOwner {
  kind: DraftKind;
  id: string;
}

// What the user has written in one place and not sent, saved whole. The last
// writer wins, and generation only rises: a save whose generation is not past
// the stored one is refused as stale. A draft without the content of its kind
// was emptied; it keeps its generation until its owner goes. When attn puts
// messages back that no agent read, a save of an app that does not know of them
// yet is kept too, behind them.
model Draft {
  owner: DraftOwner;
  generation: safeint;
  chat?: ChatDraft;
  ask?: AskDraft;
  annotations?: AnnotationsDraft;
  quick_capture?: QuickCaptureDraft;
  // The files the draft names that were uploaded with attachment_put, as the
  // daemon holds them now. The daemon fills it in and ignores it in a save.
  files?: DraftFile[];
}

// ready says the upload finished.
model DraftFile {
  attachment: Attachment;
  ready: boolean;
}

// An unsent answer. attachments name the note's files, owned by the ask.
model AskDraft {
  answers: AskAnswer[];
  note?: string;
  attachments?: string[];
}

// A quick capture not sent. It is sent under capture_id, which owns its files.
// Without member_id it goes to the profile's chief.
model QuickCaptureDraft {
  capture_id: string;
  text: string;
  member_id?: string;
  attachments?: string[];
}

// The marks on a session's messages in its terminal, and the note that goes with
// them.
model AnnotationsDraft {
  marks: SessionAnnotation[];
  note?: string;
}

// A chat's composer. marks and blocks are places in text, in UTF-8 bytes and in
// lines. A chip mark covers the label of the picture or file whose id is its
// value. markdown is the message that sending it now would give the agent, absent
// where that is text. A phone edits only the message: it saves a draft with
// markdown and an empty text, whose parts the app then makes from markdown.
model ChatDraft {
  text: string;
  markdown?: string;
  marks?: ChatDraftMark[];
  blocks?: ChatDraftBlock[];
  pictures?: ChatDraftPicture[];
  files?: ChatDraftFile[];
}

enum ChatDraftMarkKind {
  bold: "bold",
  italic: "italic",
  strike: "strike",
  code: "code",
  link: "link",
  chip: "chip",
}

// value is a link's address or a chip's id.
model ChatDraftMark {
  start: safeint;
  end: safeint;
  kind: ChatDraftMarkKind;
  value?: string;
}

enum ChatDraftBlockKind {
  heading: "heading",
  bullet: "bullet",
  numbered: "numbered",
  quote: "quote",
  code: "code",
  rule: "rule",
}

// A line that is not a plain paragraph. level is a heading's level or a list
// item's depth.
model ChatDraftBlock {
  line: safeint;
  kind: ChatDraftBlockKind;
  level?: int32;
}

// number is the one in the picture's label.
model ChatDraftPicture {
  number: int32;
  picture: ChatPicture;
}

// path is where the file is on the agent's machine, absent until it arrives.
model ChatDraftFile {
  id: string;
  name: string;
  size?: safeint;
  path?: string;
}

model DraftSaveMessage {
  cmd: "draft_save";
  request_id: string;
  draft: Draft;
}

// stale says the daemon holds a draft at generation or later, and kept it.
model DraftSaveResultMessage {
  event: "draft_save_result";
  request_id: string;
  success: boolean;
  error?: string;
  stale?: boolean;
  generation: safeint;
}

// One draft as the daemon holds it, sent to every app that shows the profile when
// it is saved and when a file it names arrives.
model DraftUpdatedMessage {
  event: "draft_updated";
  profile_id: ProfileID;
  draft: Draft;
}

// Every draft of the profile, sent when an app switches to it.
model DraftsUpdatedMessage {
  event: "drafts_updated";
  profile_id: ProfileID;
  drafts: Draft[];
}

// The profile's open asks, oldest first, then the asks the user answered in the
// last day, which carry their reply. A replied ask leaves sooner when its
// session or seed closes.
model AsksUpdatedMessage {
  event: "asks_updated";
  profile_id: ProfileID;
  asks: Ask[];
}

// The order of the profile's queue, sent after the sessions and asks that changed
// it. Absent while queue_v2_enabled or queue_mode_enabled is off.
model QueueOrderUpdatedMessage {
  event: "queue_order_updated";
  profile_id: ProfileID;
  queue_order?: QueueOrder;
}

// The build that recorded something, as analytics records carry it.
model AnalyticsBuild {
  version: string;
  commit: string;
  channel: string;
  build_time: string;
  fingerprint: string;
  protocol: string;
  os: string;
  arch: string;
  dirty: boolean;
  app_version: string;
  app_channel: string;
}

// Where the agent's transcript stood when it vented: its path and size.
model VentTranscript {
  path: string;
  bytes: safeint;
}

// What attn knew about the venting agent, captured without the agent typing
// it. harness_version is the version the harness wrote into its transcript.
// experimental lists the experimental settings that were on when the session
// launched.
model VentContext {
  session_label: string;
  harness: string;
  harness_version?: string;
  `model`?: string;
  model_requested?: string;
  seed_id?: string;
  build: AnalyticsBuild;
  experimental: string[];
  transcript?: VentTranscript;
}

// queued: the vent's record waits in the analytics outbox for the next
// upload. sent: attn-ingest accepted it.
enum VentSend {
  queued,
  sent,
}

// What a vent is about. attn: attn itself, its commands, its instructions, or
// how it works inside the harness; only these can be sent to attn's
// maintainers. tools: the agent's other tools, such as skills, other CLIs or the
// harness's own permissions; these never leave the machine.
enum VentKind {
  attn,
  tools,
}

// An agent's report of what got in its way. withdrawn_at is set when the agent
// took it back, dismissed_at while the user has dismissed it, planted_seed_id
// once the user planted a seed from it. send is absent while the vent stays on
// this machine.
model Vent {
  id: string;
  session_id: SessionID;
  kind: VentKind;
  text: string;
  context: VentContext;
  created_at: string;
  withdrawn_at?: string;
  dismissed_at?: string;
  planted_seed_id?: string;
  send?: VentSend;
}

// The calling session and the seeds it works on (`attn presence`): the seed
// its delegation assigned it, then each seed it tends that is growing.
model PresenceResult {
  session_id: SessionID;
  seed_ids: string[];
}

// The vent an agent took back (`attn vent withdraw`).
model VentWithdrawResult {
  id: string;
}

// Plant a seed in the garden from a vent and link it to the vent, in one step.
model PlantVentSeedMessage {
  cmd: "plant_vent_seed";
  request_id: string;
  vent_id: string;
}

model PlantVentSeedResultMessage {
  event: "plant_vent_seed_result";
  request_id: string;
  vent_id: string;
  success: boolean;
  error?: string;
  seed?: Seed;
}

// Undo plant_vent_seed: wither the planted seed and put the vent back in New.
model UnplantVentSeedMessage {
  cmd: "unplant_vent_seed";
  request_id: string;
  vent_id: string;
}

model UnplantVentSeedResultMessage {
  event: "unplant_vent_seed_result";
  request_id: string;
  vent_id: string;
  success: boolean;
  error?: string;
}

model SetVentDismissedMessage {
  cmd: "set_vent_dismissed";
  request_id: string;
  vent_id: string;
  dismissed: boolean;
}

model SetVentDismissedResultMessage {
  event: "set_vent_dismissed_result";
  request_id: string;
  vent_id: string;
  success: boolean;
  error?: string;
}

// The user files a vent under the other kind. A vent filed under tools leaves
// the upload queue; a sent vent stays attn.
model SetVentKindMessage {
  cmd: "set_vent_kind";
  request_id: string;
  vent_id: string;
  kind: VentKind;
}

model SetVentKindResultMessage {
  event: "set_vent_kind_result";
  request_id: string;
  vent_id: string;
  success: boolean;
  error?: string;
}

// send true queues the vent's record for the next upload; false takes a queued
// record back. A sent vent cannot be taken back.
model SetVentSendMessage {
  cmd: "set_vent_send";
  request_id: string;
  vent_id: string;
  send: boolean;
}

model SetVentSendResultMessage {
  event: "set_vent_send_result";
  request_id: string;
  vent_id: string;
  success: boolean;
  error?: string;
}

// Every vent the profile keeps, newest first.
model VentsUpdatedMessage {
  event: "vents_updated";
  profile_id: ProfileID;
  vents: Vent[];
}

// pending: the installed Codex differs from the one the profile's app-server
// runs, or a restart was asked for. attn restarts the app-server once no
// conversation it holds runs a turn and every shared terminal shows its
// conversation.
// restarting: attn is moving the app-server to the installed Codex. Terminals
// reconnect once it answers.
// failed: the installed Codex refused to start, or no terminal could start
// it, so the app-server keeps running the Codex it ran. Installing another
// Codex, or restart_shared_codex, tries again.
enum SharedCodexRestart {
  none,
  pending,
  restarting,
  failed,
}

// What keeps a restart waiting on a session: its conversation's turn is
// running, waiting on an approval, or waiting on the user's answer to a
// question; or its terminal is starting and shows no conversation yet, which
// includes Codex asking whether to trust the folder.
enum SharedCodexBlockerReason {
  turn,
  approval,
  question,
  starting,
}

// A session that keeps a restart waiting, once per session: when several of
// its conversations do, the reason that most needs the user (a question, an
// approval, a starting terminal, then a running turn).
model SharedCodexBlocker {
  session_id: SessionID;
  reason: SharedCodexBlockerReason;
}

// Versions are Codex release numbers, as `codex --version` prints them.
model SharedCodexState {
  // The profile's app-server; absent while none runs.
  running_version?: string;
  // The Codex a restarted app-server would run.
  installed_version?: string;
  // The newest release, checked once a day.
  latest_version?: string;
  restart: SharedCodexRestart;
  // While pending or restarting.
  blockers?: SharedCodexBlocker[];
  // ISO timestamp. While a restart asked for now waits on running turns: when
  // attn stops the app-server and the turns with it.
  force_at?: string;
  // failed: why the installed Codex refused to start: the last line it
  // printed, or how it failed when it printed nothing, or why no terminal
  // could start it.
  error?: string;
  // Sessions shown in terminals whose Codex is older than the app-server.
  stale_sessions?: SessionID[];
}

// Restarts the profile's shared Codex app-server on the installed Codex, also
// when that is the version it runs. attn first checks that the installed
// Codex starts; when it refuses, nothing is interrupted and the restart is
// failed. Without now, attn waits until no conversation runs a turn and every
// shared terminal shows its conversation. With now, it drops the terminals'
// connections, relaunches the terminals that show no conversation yet, stops
// turns waiting on an approval or a question, lets the others finish for a
// minute, then stops the app-server and whatever still runs. Clears a failed
// restart.
@extension("x-on", #{ here: true })
model RestartSharedCodexMessage {
  cmd: "restart_shared_codex";
  request_id?: string;
  profile_id: ProfileID;
  now: boolean;
}

model RestartSharedCodexResultMessage {
  event: "restart_shared_codex_result";
  request_id?: string;
  profile_id: ProfileID;
  success: boolean;
  error?: string;
}

// Opens a shell tile on the desktop, in the connection's profile, and runs
// `update` there with the Codex executable shared terminals launch. The
// result arrives once that command finishes or the tile closes. Either way
// attn then reads the installed Codex again, so shared Codex restarts on a
// new one once its agents are idle.
model InstallCodexUpdateMessage {
  cmd: "install_codex_update";
  machine?: string;
  all?: boolean;
  request_id?: string;
  desktop_id: string;
}

// success: Codex's update exited 0. error: why it didn't, such as its exit
// code, the tile closing first, or a shell that never showed its prompt.
model InstallCodexUpdateResultMessage {
  event: "install_codex_update_result";
  request_id?: string;
  success: boolean;
  error?: string;
  // The connection's profile and its shared Codex once attn read the installed
  // Codex again.
  profile_id: ProfileID;
  shared_codex?: SharedCodexState;
}

// attn codex status. With refresh, attn first reads the installed Codex again,
// as attn codex update asks after running Codex's update.
@extension("x-on", #{ here: true })
model CodexStatusMessage {
  cmd: "codex_status";
  caller_session_id?: SessionID;
  // A profile name or id, read only without caller_session_id: a caller's own
  // profile always wins. Without either, the only profile.
  profile?: ProfileRef;
  refresh?: boolean;
}

enum CodexMachineAction {
  status,
  update,
  restart,
  restart_now,
}

@extension("x-on", #{ home: true })
model CodexMachinesMessage {
  cmd: "codex_machines";
  action: CodexMachineAction;
  caller_session_id?: SessionID;
  profile?: ProfileRef;
  machine?: string;
  all?: boolean;
}

@extension("x-on", #{ machine: "host" })
model CodexMachineMessage {
  cmd: "codex_machine";
  host: string;
  action: CodexMachineAction;
  profile_id: ProfileID;
  profile_name: string;
}

model CodexMachineResult {
  machine: string;
  status?: CodexStatusResult;
  output?: string;
  error?: string;
}

model CodexStatusResult {
  profile_id: ProfileID;
  profile_name: string;
  // The Codex executable shared terminals launch.
  executable: string;
  shared_codex?: SharedCodexState;
}

// The profile's shared Codex versions.
model SharedCodexChangedMessage {
  event: "shared_codex_changed";
  profile_id: ProfileID;
  shared_codex?: SharedCodexState;
}

model PRsUpdatedMessage {
  event: "prs_updated";
  prs?: PR[];
}

model ReposUpdatedMessage {
  event: "repos_updated";
  repos?: RepoState[];
}

model AuthorsUpdatedMessage {
  event: "authors_updated";
  authors?: AuthorState[];
}

model PRActionResultMessage {
  event: "pr_action_result";
  action: string; // "approve" or "merge"
  id: string;
  success: boolean;
  error?: string;
}

model RefreshPRsResultMessage {
  event: "refresh_prs_result";
  success: boolean;
  error?: string;
}

model FetchPRDetailsResultMessage {
  event: "fetch_pr_details_result";
  prs?: PR[];
  success: boolean;
  error?: string;
}

model RateLimitedMessage {
  event: "rate_limited";
  rate_limit_resource: string; // "core" or "search"
  rate_limit_reset_at: string; // ISO timestamp
}

model WorktreeListResultEvent {
  event: "worktree_list_result";
  request_id?: string;
  success: boolean;
  worktree_list_result: WorktreeListResult;
}

model WorktreeKeepResultEvent {
  event: "worktree_keep_result";
  request_id?: string;
  success: boolean;
  error?: string;
  worktrees?: Worktree[];
}

model WorktreeSweepLogResultEvent {
  event: "worktree_sweep_log_result";
  request_id?: string;
  success: boolean;
  worktree_sweep_log_result: WorktreeSweepLogResult;
}

model WorktreeRefreshResultEvent {
  event: "worktree_refresh_result";
  request_id?: string;
  success: boolean;
}

model WorktreeStateChangedEvent {
  event: "worktree_state_changed";
  worktrees: Worktree[];
}

model WorktreeSweptEvent {
  event: "worktree_swept";
  sweep_entry: WorktreeSweepEntry;
}

model CreateWorktreeResultMessage {
  event: "create_worktree_result";
  path?: string;
  success: boolean;
  error?: string;
  request_id?: string;
}

model DeleteWorktreeResultMessage {
  event: "delete_worktree_result";
  path: string;
  success: boolean;
  error?: string;
  reason_kind?: "dirty_worktree" | "kept" | "provider_error" | "not_found" | "git_error" | "in_use";
  // For a dirty_worktree refusal, to a profile that worked there: what saving the changes would write.
  unsaved?: WorktreeUnsavedPreview;
  request_id?: string;
}

model WorktreeDiscardResultEvent {
  event: "worktree_discard_result";
  request_id?: string;
  worktree_discard_result: WorktreeDiscardResult;
}

model WorktreeRestoreResultEvent {
  event: "worktree_restore_result";
  request_id?: string;
  worktree_restore_result: WorktreeRestoreResult;
}

model WorktreeRemovalPreviewProgressEvent {
  event: "worktree_removal_preview_progress";
  request_id?: string;
  progress: WorktreeRemovalPreviewProgress;
}

model WorktreeRemovalPreviewResultEvent {
  event: "worktree_removal_preview_result";
  request_id?: string;
  success: boolean;
  error?: string;
  worktree_removal_preview?: WorktreeRemovalPreview;
}

model GitOperationStartedMessage {
  event: "git_operation_started";
  operation: GitOperation;
}

model GitOperationFinishedMessage {
  event: "git_operation_finished";
  operation: GitOperation;
}

// Answers a get_settings that names a machine with that machine's settings, as
// attn settings list lists them there.
model SettingsReadResultMessage {
  event: "settings_read_result";
  request_id: string;
  machine: string;
  settings?: SettingsListResult;
  success: boolean;
  error?: string;
}

model SettingsUpdatedMessage {
  event: "settings_updated";
  request_id?: string;
  settings?: Record<string>;
  changed_key?: string;
  success?: boolean;
  error?: string;
  notice?: string; // the set's SettingEntry notice
  profile_id?: ProfileID; // The profile whose settings this snapshot holds
}

model GitHubHostsUpdatedMessage {
  event: "github_hosts_updated";
  github_hosts: string[];
  github_polling_off_reason?: string;
}

// home_name is the name of the home's own machine, which an address names it by as well as home.
model OutpostsUpdatedMessage { event: "outposts_updated"; outposts: OutpostInfo[]; home_name?: string; home_groups?: string[]; }

// What an outpost answers an app's client_hello with, instead of relaying the app to its home, while it cannot reach
// the home. home is the home's name; state is this machine's dial: dialing, refused or off when the home dials it.
// refusal is what the home refused this machine for while state is refused, such as build when they run different
// builds. The outpost keeps the connection open and closes it once that state or its reason changes, or after
// retry_home, so the app connects again.
model HomeUnreachableMessage { event: "home_unreachable"; home: string; state: string; reason?: string; refusal?: string; }

model PluginsUpdatedMessage {
  event: "plugins_updated";
  plugins: PluginInfo[];
  issues?: PluginIssue[];
}

model PluginActionResultMessage {
  event: "plugin_action_result";
  action: string;
  name?: string;
  success: boolean;
  error?: string;
}

model RecentLocationsResultMessage {
  event: "recent_locations_result";
  recent_locations: RecentLocation[];
  request_id?: string;
  home_path?: string;
  success: boolean;
  error?: string;
}

model BrowseDirectoryResultMessage {
  event: "browse_directory_result";
  input_path: string;
  directory: string;
  entries: DirectoryEntry[];
  request_id?: string;
  home_path?: string;
  success: boolean;
  error?: string;
  refused?: boolean; // The directory is in another profile's Notebook, and error is a sentence that says so
}

model InspectPathResultMessage {
  event: "inspect_path_result";
  inspection?: PathInspection;
  request_id?: string;
  success: boolean;
  error?: string;
  refused?: boolean; // The path is in another profile's Notebook, and error is a sentence that says so
}

model RepoInfo {
  repo: string;
  current_branch: string;
  current_commit_hash: string;
  current_commit_time: string;
  default_branch: string;
  worktrees: Worktree[];
}

model GetRepoInfoResultMessage {
  event: "get_repo_info_result";
  info?: RepoInfo;
  success: boolean;
  error?: string;
  request_id?: string;
}

// Compact automations summaries for the WS surface. Canonical state (full
// SpecJSON, occurrence payloads, snapshots) stays server-side in SQLite; these
// carry only what the UI renders. AutomationDefinitionSummary's schedule
// fields are extracted daemon-side from the definition's SpecJSON. last_run is
// the definition's single most-recent run (Store.LatestAutomationRunPerDefinition),
// embedded so the panel's list badge never needs a per-definition runs fetch.
model AutomationDefinitionSummary {
  profile_name?: string;
  profile_id: ProfileID;
  launch_desktop?: LaunchDesktopSetting;
  id: safeint;
  name: string;
  enabled: boolean;
  revision: int32;
  trigger_type: string;
  schedule_cron?: string;
  // One local date and time in schedule_time_zone; the home removes the automation once it has passed.
  schedule_at?: string;
  schedule_time_zone?: string;
  next_run_at?: string;
  // The id of the bot the automation runs as; such an automation is a routine.
  bot?: string;
  location_type?: string;
  updated_at: string;
  last_run?: AutomationRunSummary;
  guard_check?: AutomationGuardCheck;
  // The crew member the automation messages; such an automation starts no agent.
  member?: PartyView;
  // How the automation's agent runs tool calls when no reviewer can answer them, such as an agent that runs them all with no approval prompts.
  approval_notice?: string;
  // What the automation runs in place of an agent.
  command?: AutomationCommand;
  // Who saved the definition last; absent when attn did not keep it yet.
  changed_by?: ActorView;
}

// Shell lines, the folder that they run in and how long they may take, such as 30m.
model AutomationCommand {
  run: string;
  directory: string;
  time_limit: string;
}

model AutomationGuardCheck {
  checked_at: string;
  outcome: string;
  detail?: string;
  checks_since_run: int32;
}

model AutomationRunFix {
  agent: string;
  directory: string;
}

model AutomationRunSummary {
  id: string;
  definition_id: safeint;
  state: string;
  last_error?: string;
  failed_attempts?: int32;
  fix?: AutomationRunFix;
  cancel_reason?: string;
  seed_id?: string;
  session_id?: SessionID;
  created_at: string;
  updated_at: string;
  delivered_at?: string;
  occurrence_key?: string;
  automation?: AutomationProvenance;
  // The crew member whose mailbox received the run's message; such a run has no seed or session.
  member?: PartyView;
  // How a routine's run ended: answered when it reported, no_reply when it did not, interrupted, failed or cut_short.
  // Absent while it works.
  outcome?: string;
  // The first line of a routine's run's report, or of what it last wrote when it reported nothing, or why it failed.
  line?: string;
  // The run of a command, which has no seed or session.
  command?: AutomationCommandRun;
}

model AutomationCommandRun {
  running: boolean;
  started_at?: string;
  ended_at?: string;
  exit_code?: int32;            // Absent when it was ended or never started
}

// Per-action result messages for the automations surface (socket + WS share
// one command set — see the commands above). Each carries the base
// request_id/success/error triple plus that action's own typed payload,
// replacing the old shared AutomationActionResultMessage grab-bag and the
// unix-socket's separate generic-`data` automationActionResult struct: both
// transports now emit the same typed shape per action.

model AutomationApplyResultMessage {
  event: "automation_apply_result";
  request_id?: string;
  success: boolean;
  error?: string;
  definition?: AutomationDefinitionSummary;
  // spec_yaml: the canonical rendered YAML of the saved spec
  // (automationDefinitionYAML), not an echo of the input.
  spec_yaml?: string;
  // error_code: machine-readable failure class for the app form. One of
  // "revision_conflict" | "deleted_elsewhere" |
  // "id_mismatch" | "validation"; absent on success and on failures with no
  // specific class.
  error_code?: string;
}

model AutomationValidateResultMessage {
  event: "automation_validate_result";
  request_id?: string;
  success: boolean;
  error?: string;
}

model AutomationSchedulePreviewResultMessage {
  event: "automation_schedule_preview_result";
  request_id?: string;
  success: boolean;
  error?: string;
  times?: string[];
}

model AutomationDefinitionsResultMessage {
  event: "automation_definitions_result";
  request_id?: string;
  success: boolean;
  error?: string;
  definitions?: AutomationDefinitionSummary[];
}

// definition_id 0 returns the starter template YAML (automation.StarterTemplateYAML)
// with no definition — the client treats a missing definition as revision 0 /
// new, so create and edit share one frontend code path.
model AutomationDefinitionResultMessage {
  event: "automation_definition_result";
  request_id?: string;
  success: boolean;
  error?: string;
  definition?: AutomationDefinitionSummary;
  spec_yaml?: string;
  // spec_json: canonical JSON encoding of the definition spec (same
  // canonical bytes family the store persists), present on success including
  // the definition_id 0 starter-template case; the app form edits
  // structured spec and never parses spec_yaml.
  spec_json?: string;
}

model AutomationRunsResultMessage {
  event: "automation_runs_result";
  request_id?: string;
  success: boolean;
  error?: string;
  definition_id: safeint;
  runs?: AutomationRunSummary[];
  truncated?: boolean;
}

model AutomationRunResultMessage {
  event: "automation_run_result";
  request_id?: string;
  success: boolean;
  error?: string;
  run?: AutomationRunSummary;
}

model AutomationRunStopResultMessage {
  event: "automation_run_stop_result";
  request_id?: string;
  success: boolean;
  error?: string;
  run?: AutomationRunSummary;
}

// The end of what the command of a run printed, so far while it runs. It can hold secrets.
model AutomationOutputResultMessage {
  event: "automation_output_result";
  request_id?: string;
  success: boolean;
  error?: string;
  run?: AutomationRunSummary;
  output?: string;
}

model AutomationSetEnabledResultMessage {
  event: "automation_set_enabled_result";
  request_id?: string;
  success: boolean;
  error?: string;
  definition?: AutomationDefinitionSummary;
}

model AutomationDeleteResultMessage {
  event: "automation_delete_result";
  request_id?: string;
  success: boolean;
  error?: string;
}

// cleaned/kept_dirty/kept_active: automation_cleanup's three-way per-run-id
// partition of the terminal runs it examined — cleaned had their worktree
// removed; kept_dirty were skipped because the worktree had uncommitted
// changes; kept_active were skipped because the run's thread is still in use
// (its session is live, or its session id is still referenced by a
// continuity binding even though the session row is gone) — a bound
// continuity thread shares its worktree with its whole thread, so an old
// terminal run's worktree may still be the thread's live working directory.
// One bucket for both live-session and bound-thread cases, deliberately: the
// user-facing story is identical, "still in use, not reclaimable" — only the
// daemon log distinguishes them.
model AutomationCleanupResultMessage {
  event: "automation_cleanup_result";
  request_id?: string;
  success: boolean;
  error?: string;
  cleaned?: string[];
  kept_dirty?: string[];
  kept_active?: string[];
}

model AutomationListResult {
  definitions: AutomationDefinitionSummary[];
}

model AutomationShowResult {
  definition: AutomationDefinitionSummary;
  spec_yaml: string;
}

model AutomationRunsResult {
  definition_id: safeint;
  runs: AutomationRunSummary[];
  truncated?: boolean;
}

model AutomationOutputResult {
  run: AutomationRunSummary;
  output: string;
}

model AutomationValidateResult {
  valid: boolean;
}

model AutomationDeleteResult {
  deleted: safeint;
}

model AutomationRevertResult {
  id: safeint;
  removed: boolean;
  // The automation as the revert left it; absent when the revert removed it.
  definition?: AutomationDefinitionSummary;
}

model AutomationCleanupResult {
  cleaned: string[];
  kept_dirty: string[];
  kept_active: string[];
}

// Compact change signal: canonical state lives in SQLite, so clients re-read
// (automation_definitions_get / automation_runs_get) on receipt rather than
// trusting a broadcast payload.
model AutomationsChangedMessage {
  event: "automations_changed";
  definition_ids: safeint[];
}

// Reviewer agent streaming events
model SpawnResultMessage {
  event: "spawn_result";
  id: SessionID;
  success: boolean;
  error?: string;
  // The pane the agent was placed in. A spawn whose placement fails fails
  // as a whole and reports why in error.
  desktop_id?: string;
  pane_id?: string;
  // A spawn of an ask's command block whose shell from an earlier run is
  // still open runs nothing and names that shell's session here.
  shown?: SessionID;
}

model RetryLaunchResultMessage {
  event: "retry_launch_result";
  request_id: string;
  success: boolean;
  error?: string;
}

model ReloadSessionResultMessage {
  event: "reload_session_result";
  id: SessionID;
  success: boolean;
  error?: string;
}

// One OSC 133 shell-integration command block resolved by the worker, carried
// beside the snapshot so restore reconstructs clickable prompt/command/output
// regions (the snapshot has rendered cells, not the marks). Rows are
// SCREEN-space rows of the snapshot, which equal client buffer rows once it is
// decoded.
model AttachBlock {
  id: safeint;                   // server-assigned, monotonic per session
  pending: boolean;              // the single open block (no command-end yet)
  prompt_row: int32;
  input_row?: int32;
  input_col?: int32;
  output_start_row?: int32;
  end_row?: int32;               // exclusive; absent while pending
  command?: string;
  exit_code?: int32;
}

// One kitty image placed on the worker's active screen, as ghostty resolved it
// at observation time. The worker is the only kitty parser in the system — APC
// bytes never reach a client — so this description is the only way a client
// learns an image exists.
//
// Geometry is the worker's, and the client's grid equals it, so viewport_row /
// viewport_col are screen-relative and a client maps them by adding its own
// scrollback length at apply time.
//
// grid_cols / grid_rows are ADVISORY and are 0 on a freshly placed image: kitty
// calls that "natural size", and ghostty resolves a cell footprint only when
// something reflows the placement. The wire carries what ghostty resolved and
// never a synthesized count, so a client sizes from pixel_width / pixel_height
// and treats the grid fields as a hint.
model KittyPlacement {
  image_id: safeint;
  placement_id: safeint;
  image_generation: safeint;  // changes on any retransmission of image_id
  virtual: boolean;           // unicode-placeholder placement; no cursor geometry
  z: int32;
  viewport_row: int32;        // top-left, screen-relative; negative = scrolled up
  viewport_col: int32;
  viewport_visible: boolean;  // false: fully off-screen or virtual
  grid_cols: int32;           // advisory; 0 until a reflow resolves it. Virtual: the
  grid_rows: int32;           // cells the program asked for, 0 = the image's own size
  pixel_width: int32;         // rendered size (source rect + aspect applied)
  pixel_height: int32;
  source_x: int32;            // resolved source rect in image pixels
  source_y: int32;
  source_width: int32;
  source_height: int32;
}

// Server-authoritative restore snapshot: libghostty-vt's binary snapshot of
// the worker's parsed terminal (grid + scrollback + cursor + modes + any
// unfinished parser input, both primary and alternate screens). Present on
// every restore attach; the client decodes a terminal from snapshot_b64 rather
// than replaying it, then seeds its command-block store from blocks.
model AttachSnapshot {
  cols: int32;
  rows: int32;
  snapshot_b64: string;          // base64 ghostty snapshot record stream
  // The wire format snapshot_b64 is written in. A terminal host outlives an
  // install, so these bytes can be encoded by a build the client's decoder does
  // not match; the client compares this against its own and falls back to a
  // snapshot-less attach rather than decoding a format it cannot read. Absent
  // from a host that predates the field, which is also a format nobody speaks.
  format?: string;
  blocks?: AttachBlock[];        // OSC 133 command blocks, empty/absent if none
  // Kitty placements on the screen the snapshot carries, captured in the same
  // hold. Absent when the session holds no images. Pixels are not inlined; the
  // client pulls what its cache lacks with get_kitty_image.
  placements?: KittyPlacement[];
  scrollback_truncated: boolean; // ghostty dropped scrollback at its cap
}

model TerminalExit {
  code: int32;
  signal?: string;
  at: string;
}

model AttachResultMessage {
  event: "attach_result";
  id: TerminalID; // The terminal (pane runtime_id)
  success: boolean;
  // The server-authoritative restore. Present whenever the attach restores prior
  // terminal state; the client decodes a terminal from snapshot.snapshot_b64.
  // Absent on a fresh spawn or when no parsed terminal is available.
  snapshot?: AttachSnapshot;
  last_seq?: int32;
  cols?: int32;
  rows?: int32;
  pid?: int32;
  running?: boolean;
  // session was respawned by this attach (revive policy)
  revived?: boolean;
  exit?: TerminalExit;
  screen?: AgentPeekScreen;
  error?: string;
  retryable?: boolean;
}

model GetScreenSnapshotResultMessage {
  event: "get_screen_snapshot_result";
  id: TerminalID;
  success: boolean;
  screen_snapshot?: string; // base64 ANSI replay of the visible frame
  screen_rows?: int32;
  screen_cols?: int32;
  last_seq?: int32;
  cols?: int32;
  rows?: int32;
  running?: boolean;
  error?: string;
}

model PtyOutputMessage {
  event: "pty_output";
  id: TerminalID; // The terminal (pane runtime_id)
  data: string; // base64 bytes
  seq: int32;
}

// A sampled input acknowledgement. The app measures the whole round trip on
// its own monotonic clock; write_duration_us isolates the daemon write fence and
// PTY backend portion without requiring the app and daemon clocks to agree.
model PtyInputProbeResultMessage {
  event: "pty_input_probe_result";
  id: TerminalID;
  probe_id: string;
  success: boolean;
  write_duration_us: safeint;
  error?: string;
}

model SupportSnapshotResultMessage {
  event: "support_snapshot_result";
  request_id: string;
  protocol_version: string;
  daemon_instance_id: string;
  daemon_started_at_unix_ms: safeint;
  captured_at_unix_ms: safeint;
  backend: string;
  warning_codes: string[];
  trace_capacity: safeint;
  trace_total: safeint;
  input_traces: SupportInputTrace[];
  runtimes: SupportRuntimeEvidence[];
}

model SessionExitedMessage {
  event: "session_exited";
  id: TerminalID;          // The terminal whose process exited
  session_id: SessionID;  // The session that terminal showed when it exited
  exit_code: int32;
  signal?: string;
}

model PtyDesyncMessage {
  event: "pty_desync";
  id: TerminalID; // The terminal (pane runtime_id)
  reason: string;
}

// The terminal's WHOLE kitty placement set as of the chunk stamped seq, sent
// only to clients that advertised the "kitty_images" capability. Rides the same
// per-terminal path as pty_output and arrives after the bytes of the same seq,
// because the positions were measured on the grid those bytes produce.
//
// placements is REQUIRED and may be empty. The empty set is the one message
// that tells a client the last image is gone; a client that treats an absent
// array as "nothing to do" keeps drawing a ghost forever.
//
// Sets are replaced wholesale, never merged. A client applies a set whose seq
// is >= the last it applied — a resize re-describes at the replay watermark
// rather than a fresh seq, so equal seqs happen and both are truthful.
model KittyPlacementsMessage {
  event: "kitty_placements";
  id: TerminalID;
  seq: int32;
  placements: KittyPlacement[];
}

// Answer to get_kitty_image: one stored image's RAW PIXELS in format's layout
// (ghostty decodes PNG and inflates zlib before storing, so there is no
// compressed form to pass through).
//
// This JSON form serves clients WITHOUT "binary_pty_output" — automation
// clients, which read text — so they can still assert on an image. Clients advertising it get the same pixels as
// binary frame 0x02 instead, skipping base64. Note this is the transport bit,
// not "kitty_images": whether a client is TOLD about images and whether it can
// decode a frame are separate questions.
//
// A FAILURE has no pixels and so has no frame: success=false always arrives
// here, on both kinds of client. A binary-capable client must handle both
// shapes.
//
// Correlation is by content key (id, image_id, generation), never a request id:
// a cache fill is last-writer-wins per key, and two answers for the same key
// carry the same pixels.
//
// success=false is an ordinary answer, not a broken session: the image was
// evicted at the storage limit, deleted by the program, or never transmitted.
// error names the image id and the client drops that placement's render.
model KittyImageResultMessage {
  event: "kitty_image_result";
  id: TerminalID;
  image_id: safeint;
  success: boolean;
  generation?: safeint;
  width?: int32;
  height?: int32;
  format?: string;    // "rgb" | "rgba" | "gray_alpha" | "gray"
  data_b64?: string;  // base64 raw pixels, present on success
  error?: string;
}

// runtime_respawned: the daemon killed and re-spawned the agent process in a
// terminal in place (e.g. chief-of-staff assign/demote reload). `id` is that
// terminal, which keeps its id; the transcript is resumed; the client must tear
// down its dead PTY stream and reattach to the new process. Distinct from
// session_exited (which leaves a dead pane) — the process was replaced, not closed.
model RuntimeRespawnedMessage {
  event: "runtime_respawned";
  id: TerminalID; // The terminal (pane runtime_id)
}

// Echoes the geometry the resizing client sent, pixels included, so the other
// attached clients converge on the same frame. Same unit and same "0 means
// unknown" rule as PtyResizeMessage.
model PtyResizedMessage {
  event: "pty_resized";
  id: TerminalID; // The terminal (pane runtime_id)
  cols: integer;
  rows: integer;
  xpixel?: int32;
  ypixel?: int32;
}

// How a command that carried a request_id ended at the home: ok, or refused
// with the reason. A module screen's attn.run waits for it, so its command
// outcome says what the home did, not that the app sent the request.
model CommandOutcomeEvent {
  event: "command_outcome";
  request_id: string;
  outcome: CommandOutcome;
  reason?: string;
}

enum CommandOutcome {
  ok,
  refused,
}

model CommandErrorMessage {
  event: "command_error";
  cmd?: string;
  success: boolean;
  error: string;
  error_code?: string;
  // The terminal a refused pty_input or pty_resize was for.
  terminal_id?: string;
}

model BrowserControlRequestMessage {
  event: "browser_control_request";
  request_id: string;
  // The desktop the browser tile lives on.
  desktop_id: string;
  tile_id: string;
  action: string;
  params?: string;
  selector?: string;
  text?: string;
}

// ============================================================================
// Document store
// ============================================================================
//
// The document store's IPC surface. The query's STRUCTURE is typed here and is
// as rigid as the rest of the protocol; only a filter's bound travels as JSON
// text, because it is the one genuinely polymorphic leaf (a string, a number, or
// a boolean, decided by the field's declared type). Typing it as a union here
// would still not express the rule that matters — a bound must match the type
// the collection declared for its field — which is checked in internal/docstore
// where the declaration lives.

// One queryable field of a collection. `type` is string, number or bool.
model DocumentFieldSpec {
  "name": string;
  "type": string;
}

// A collection's declaration: which fields may be filtered and sorted on. It is
// a query contract, not a storage schema — document bodies are arbitrary JSON
// and an undeclared field is stored and read back untouched.
model DocumentCollectionSchema {
  "namespace": string;
  "collection": string;
  "fields": DocumentFieldSpec[];
}

// One comparison. `op` is eq, lt, lte, gt or gte. `value_json` is the bound
// encoded as JSON ("\"pending\"", "5", "true").
model DocumentFilter {
  "field": string;
  "op": string;
  "value_json": string;
}

model DocumentSort {
  "field": string;
  "desc"?: boolean;
}

// A query. `created_at` and `updated_at` are always available to filter and sort
// on; every other field must be declared. An absent limit means the store's
// default rather than "unbounded".
model DocumentQuery {
  "namespace": string;
  "collection": string;
  "filters"?: DocumentFilter[];
  "sort"?: DocumentSort;
  "limit"?: int32;
  // The id of the last document of the previous page. The visible order is
  // (sort field, id), and a filter can only constrain one of those, so a tie on
  // the sort field makes range-filter paging skip or repeat. This compares
  // against the whole tuple.
  "after"?: string;
}

// One stored document. `body` is the document's JSON as written, byte for byte.
//
// `rev` counts writes to this document, starting at 1. Hand it back as a put's
// or delete's `expected_rev` to make the write conditional on nobody having
// changed the document since this read. safeint rather than int32 because int32
// is only about two billion writes to one document, and a wrapped revision would
// make a stale check pass — the exact failure it guards against.
model StoredDocument {
  "id": string;
  "body": string;
  "rev": safeint;
  "created_at": string;
  "updated_at": string;
}

// Declare a collection, replacing any previous declaration. Redeclaring is how a
// collection gains a queryable field; documents are never rewritten.
@extension("x-on", #{ home: true })
model DocDefineMessage {
  "cmd": "doc_define";
  "schema": DocumentCollectionSchema;
}

model DocDefineResult {
  "namespace": string;
  "collection": string;
}

// Remove a collection's declaration and every document under it.
@extension("x-on", #{ home: true })
model DocUndefineMessage {
  "cmd": "doc_undefine";
  "namespace": string;
  "collection": string;
}

model DocUndefineResult {
  "namespace": string;
  "collection": string;
  "documents_removed": int32;
}

// Every declared collection — the operator's index of what exists.
@extension("x-on", #{ home: true })
model DocCollectionsMessage {
  "cmd": "doc_collections";
}

model DocCollectionsResult {
  "collections": DocumentCollectionSchema[];
}

// Write a document, creating or fully replacing it. `body` is JSON object text.
//
// `expected_rev` is the caller's assertion about what it is overwriting: absent
// writes unconditionally, 0 writes only if the document does not exist yet, and
// any other value writes only if the document is still at that revision. A
// failed assertion writes nothing and answers with an error naming both
// revisions. Revisions start at 1, which is what makes 0 unambiguous as "must
// not exist".
@extension("x-on", #{ home: true })
model DocPutMessage {
  "cmd": "doc_put";
  "namespace": string;
  "collection": string;
  "id": string;
  "body": string;
  "expected_rev"?: safeint;
}

// `rev` is the revision the document now has, so a create-then-update sequence
// needs no read in between.
//
// `seq` is the write's POSITION: the document write and the fact describing it
// are one commit, and this is where that fact landed on the durable log. Compare
// it against a later read's `as_of_seq` to know whether that read includes this
// write. It is an opaque monotone position — never a row id, never dense, never
// contiguous — and clients only store and compare it.
model DocPutResult {
  "namespace": string;
  "collection": string;
  "id": string;
  "rev": safeint;
  "seq": safeint;
}

@extension("x-on", #{ home: true })
model DocGetMessage {
  "cmd": "doc_get";
  "namespace": string;
  "collection": string;
  "id": string;
}

// `found` separates an absent document from a failed read; `document` is present
// only when found.
//
// `as_of_seq` is the log position this answer was true at, read in the same
// transaction as the document. 0 means "before everything" — a valid position on
// a log that has never been written to, not a missing answer.
model DocGetResult {
  "found": boolean;
  "document"?: StoredDocument;
  "as_of_seq": safeint;
}

// `expected_rev` removes the document only if it is still at that revision —
// deleting on the strength of a body you read is the same lost-update hazard as
// overwriting one. Absent deletes unconditionally. Unlike a put, 0 is refused:
// "delete this if it does not exist" is not an assertion a delete can act on.
@extension("x-on", #{ home: true })
model DocDeleteMessage {
  "cmd": "doc_delete";
  "namespace": string;
  "collection": string;
  "id": string;
  "expected_rev"?: safeint;
}

// `existed` is false when the delete removed nothing, so a caller does not
// report a change that did not happen.
//
// `seq` is the removal's position on the durable log, as DocPutResult describes.
// It is 0 when `existed` is false: nothing changed, so nothing was announced and
// there is no position to report.
model DocDeleteResult {
  "namespace": string;
  "collection": string;
  "id": string;
  "existed": boolean;
  "seq": safeint;
}

@extension("x-on", #{ home: true })
model DocQueryMessage {
  "cmd": "doc_query";
  "query": DocumentQuery;
}

// `as_of_seq` is the log position these documents were true at, read in the same
// transaction as the rows themselves.
model DocQueryResult {
  "documents": StoredDocument[];
  "as_of_seq": safeint;
}

// Count the documents a query matches, without fetching their bodies. The
// filters (and the after cursor, if any) mean exactly what they mean for
// doc_query; sort and limit are ignored, because they decide which matches come
// back and never how many there are.
@extension("x-on", #{ home: true })
model DocCountMessage {
  "cmd": "doc_count";
  "query": DocumentQuery;
}

model DocCountResult {
  "count": int32;
  "as_of_seq": safeint;
}

// The revisions a refused write disagreed about. `expected` is what the caller
// asserted (0 meaning "must not exist"); `found` reports whether a document was
// there at all when the store looked, and `actual` is its revision, meaningless
// when `found` is false. Together they say which write this one lost to.
model DocumentConflict {
  "namespace": string;
  "collection": string;
  "id": string;
  "expected": safeint;
  "found": boolean;
  "actual": safeint;
}

// One document a resuming subscriber already holds, and at which revision.
//
// A pair list rather than a map because the generated Go types erase a record's
// value type to `any`, and a revision that decodes as an untyped number is
// exactly the value this resume must not get wrong.
model DocumentRevision {
  "id": string;
  "rev": safeint;
}

// Subscribe to a live query. Unlike every other command here, this one keeps the
// connection open: the daemon writes a DocSubscribeResult immediately carrying
// the query's current window, then writes a fresh one every time a write to the
// collection could have changed it. The subscription ends when the caller closes
// the connection, or when the collection stops being able to answer the query.
//
// `have` is what the subscriber already holds, and is how a reconnecting client
// resumes without replaying history: the first delivery then carries only the
// window members whose revision differs from what is declared here. Everything
// else about that delivery is unchanged, so a fresh subscribe is simply the case
// where `have` is empty.
//
// A query carrying `after` is REFUSED. A live query is a window and a cursor is
// a walk: the anchor moves under a subscription, so the page it names is not the
// page it named a write ago. Use `limit` and let each delivery carry the current
// window. One-shot doc_query keeps `after` exactly as it is, because a single
// read has one instant and nothing to move under it.
@extension("x-on", #{ home: true })
model DocSubscribeMessage {
  "cmd": "doc_subscribe";
  "query": DocumentQuery;
  "have"?: DocumentRevision[];
}

// One delivery of a live query's window, and the whole client contract is one
// rule:
//
//   Render `order`. Take each body from `upsert` if it is there, else from your
//   cache. Forget every cached document not named in `order`.
//
// `order` is the query's current result, in the server's own order — the client
// never re-derives sort position, because document order comes from SQLite's
// comparison under column affinity and a client re-sorting locally would have to
// reimplement that exactly. `upsert` carries only the bodies the subscriber does
// not already hold: the ones it declared at a different revision in `have`, and
// the ones that have changed since a previous delivery on this connection.
// There is no `remove` field because removal is derivable from `order`, and a
// derivable field is a field two implementations can disagree about.
//
// The daemon upholds — and a test pins — that every id in `order` is either in
// `upsert`, or was declared in `have` at its current revision, or arrived in an
// earlier delivery on this connection. A client that finds a body it does not
// hold must treat the subscription as broken and resubscribe with no `have`.
//
// `as_of_seq` is the log position this window was true at, read in the same
// transaction as the rows. `delivery` counts deliveries on this subscription,
// starting at 1; it is named for what it counts because a document carries its
// own `rev` and one word for both would read as though they were related. int32
// rather than safeint because the counter is bounded by how long one connection
// stays open, not by a document's whole history.
model DocSubscribeResult {
  "delivery": int32;
  "as_of_seq": safeint;
  "order": string[];
  "upsert": StoredDocument[];
}

// ============================================================================
// The garden
// ============================================================================
//
// A seed is the unit of work — one document, one id. Everything else in the
// vocabulary is a seed too: a plot is a seed with children, its root is the
// crown, a packet is a plot flagged as template. Seeds live in the daemon's
// document store under `core/garden`.

// One seed as every read and every push carries it. The id is short, stable and
// sayable, and unique within its daemon; the fully qualified `<daemon-id>/<id>`
// form belongs to a future central server and is minted only where an id leaves
// its daemon, so nothing on this wire carries it.
//
// The whole designed schema is here from the first slice even though only part
// of it moves yet: `tender`, `edges`, `template`, `gate` and `vars` are written
// and returned, and the slices that give them meaning add behavior, not fields.
model Seed {
  "profile_id": ProfileID;
  "id": string;
  "title": string;
  // Markdown. On a crown this is the plan itself.
  "body": string;
  // Canonical Shape A1 block-tree JSON when stored or lazily decoded for A1 clients.
  "body_doc_json"?: string;
  // planted | growing | harvested | withered | parked.
  "status": string;
  // The seed's stable name within its plot; derived from the title at planting.
  "step_slug": string;
  "planter": ActorView;
  // The party the seed's claim names. session_id is its live session.
  "tender"?: PartyView;
  // Whether the tender's claim holds now: a member's always does, a session's
  // only while the session is live.
  "claimed": boolean;
  // The most recent attn session that worked this seed. It survives Park and
  // session removal; the current claim is tender.
  "last_execution_id"?: SessionID;
  // Present when this seed was planted by an automation definition.
  "automation_id"?: safeint;
  // Effective curated bed id (inherited from the root plot for children).
  "bed_id"?: string;
  // Display name of the effective curated bed.
  "bed"?: string;
  // Agent-authored one-line status pulse for the seed.
  "pulse"?: string;
  // RFC3339 timestamp of the latest pulse update.
  "pulse_at"?: string;
  // The latest lifecycle state transition. Legacy seeds use updated_at as a
  // conservative fallback and say so through state_changed_at_exact.
  "state_changed_at": string;
  "state_changed_at_exact": boolean;
  "edges": SeedEdge[];
  "template": boolean;
  "gate": boolean;
  "vars": SeedVar[];
  // Detailed reads only. Garden snapshots omit this filesystem-sensitive
  // projection so opening the Garden never stats every saved directory.
  "continuation"?: SeedContinuation;
  // Whether this seed can be tended right now: nothing open blocks it, it holds
  // no live tender, nothing is part of it, and it is neither a packet nor a
  // gate. Computed by the daemon on every read and every push — readiness is
  // truth at query time, never a stored flag — so a client renders it rather
  // than re-deriving a rule it would eventually disagree about.
  "ready": boolean;
  // How far this seed's plot has drained. Present exactly when the seed is a
  // crown — something is part of it — and computed by the daemon over the
  // whole garden on every read and push, like `ready`, so a crown row renders
  // progress instead of re-deriving the readiness rules.
  "plot_progress"?: SeedPlotProgress;
  // Direct closed children that have no open work below them. Present on plots.
  "hidden_closed_children"?: int32;
  // What this seed must prove: its own checks, then those inherited from the
  // plots above it, each with its state. Computed by the daemon on every read
  // and push, like `ready`. Absent when the seed has none.
  "checks"?: SeedCheck[];
  // The shared checks this plot defines, each with its rollup: every seed
  // below the plot with no children of its own, closed ones included.
  "shared_checks"?: SeedSharedCheck[];
  // Why the seed was harvested or withered.
  "reason"?: string;
  // Present while the seed is armed to harvest itself when a pull request merges.
  "harvest_when"?: SeedHarvestCondition;
  // The seed's wait: open while its tender waits, or the last one with how it
  // ended. Absent when the seed never waited, and when a later tender took it.
  "wait"?: SeedWaitView;
  // The user's instructions for this task: the steps agents take beyond the
  // project's guidance without asking, and the steps they stop before.
  // Delegation openings deliver it.
  "authorization"?: SeedAuthorization;
  // The document's own revision and stamps. `rev` is what a conditional write
  // hands back; the stamps are the store's, not a copy kept in the body.
  "rev": safeint;
  "created_at": string;
  "updated_at": string;
}

// One seed as a garden listing prints it: no body, checks, variables or
// authorization. `seed show` reads the whole seed.
model SeedRow {
  "profile_id": ProfileID;
  "id": string;
  "title": string;
  // planted | growing | harvested | withered | parked.
  "status": string;
  "step_slug": string;
  "tender"?: PartyView;
  "claimed": boolean;
  "automation_id"?: safeint;
  "bed_id"?: string;
  "bed"?: string;
  "pulse"?: string;
  "pulse_at"?: string;
  "ready": boolean;
  "edges": SeedEdge[];
  // Present exactly when the seed is a crown, as on Seed.
  "plot_progress"?: SeedPlotProgress;
  // The seed's own and inherited checks by state, without removed ones.
  // Absent when it has none.
  "check_tally"?: SeedCheckTally;
  "harvest_when"?: SeedHarvestCondition;
  "wait"?: SeedWaitView;
  "created_at": string;
  "updated_at": string;
}

// A seed's wait: what its tender waits for, with a note saying what to do
// next. attn wakes the tender when the wait ends.
model SeedWaitView {
  "note": string;
  // RFC3339, UTC. The wait ends then if nothing ended it first.
  "deadline": string;
  // Events that end the wait early, besides mail and news about the seed.
  "conditions": SeedWaitCondition[];
  "set_at": string;
  "set_by": ActorView;
  // How the wake reaches the tender now: typed into its open session, by
  // resuming its closed session, or by starting a session for a crew member.
  "wakes": SeedWaitWakes;
  // The pull requests watched for the seed's mailbox.
  "pull_requests": SeedWatchedPullRequest[];
  // Why the last tender resume could not happen and will not retry by itself.
  // Absent while nothing blocks a resume.
  "resume_blocked"?: string;
  // The closed session attn resumes when the wait ends. Absent while the
  // tender's session is open, and when a crew member tends the seed.
  "tender"?: WaitTender;
  // Whether a wake could reach the tender now, judged when the wait is read.
  // Absent once the wait ended.
  "check"?: WakeCheck;
  // Present once the wait ended.
  "ended"?: SeedWaitEnd;
}

// ok, or at_risk with the reason a wake could not reach the tender now and
// how to fix it.
model WakeCheck {
  "state": WakeCheckState;
  "reason"?: string;
}

enum WakeCheckState { Ok: "ok", AtRisk: "at_risk" }

enum SeedWaitWakes { OpenSession: "open_session", ClosedSession: "closed_session", Member: "member" }

enum SeedWaitConditionKind { SeedCloses: "seed_closes", PullRequest: "pull_request" }

enum SeedWaitEndCause {
  Deadline: "deadline",
  Condition: "condition",
  Message: "message",
  Answer: "answer",
  News: "news",
  Canceled: "canceled",
  SeedClosed: "seed_closed",
  NewTender: "new_tender",
  WakeNow: "wake_now",
}

model SeedWaitCondition {
  // seed_closes: the target seed is harvested or withered. pull_request: the
  // watch on the target pull request, by its id such as
  // github.com:owner/repo#12, sends an update to the seed.
  "kind": SeedWaitConditionKind;
  "target": string;
}

model SeedWaitEnd {
  "at": string;
  "cause": SeedWaitEndCause;
  // What ended it, such as "s-3jq0n8 harvested".
  "detail"?: string;
  // The tender the end woke. Absent when the end woke nobody.
  "woke"?: PartyView;
}

// A closed session that tends a seed with an open wait, as chain views show it under
// its dispatcher.
model WaitTender {
  "session_id": SessionID;
  "label": string;
  "agent": string;
  // Set while the dispatcher's session is live, a waiting tender, or the first of closed_dispatchers.
  "dispatcher_session_id"?: SessionID;
  // The agent that dispatched the tender. Absent when nobody dispatched it.
  "dispatcher"?: ActorView;
  // As Session.closed_dispatchers.
  "closed_dispatchers"?: ClosedDispatcher[];
}

// A closed session that still has a live agent, or a closed waiting one, below it in a
// delegation chain. Chain views keep it in place so the chain above it stays whole.
model ClosedDispatcher {
  entry: SessionLedgerEntry;
  delegation_role?: SessionDelegationRole;
  // Its own dispatcher, resolved as Session.dispatcher_session_id is: the next entry of the
  // list when that dispatcher closed too.
  dispatcher_session_id?: SessionID;
  dispatcher?: ActorView;
}

// A pull request a seed's mailbox watches. `state` is the pull request's own
// state (open, merged, closed); `readiness_state` is the watch's verdict.
model SeedWatchedPullRequest {
  "pr_id": string;
  "url": string;
  "state": string;
  "readiness_state": string;
}

// What a seed waits on before it harvests itself. The daemon settles it when the
// pull request merges; a pull request closed without merging clears it instead.
model SeedHarvestCondition {
  "reason"?: string;
  // host:owner/repo#number, the session pull request id.
  "pull_request": string;
  "url": string;
  "set_at": string;
  "set_by": ActorView;
  "checked_at"?: string;
}

model SeedAuthorization {
  // Empty after a clear: set_by and set_at then say who cleared it and when.
  "text": string;
  "set_by": ActorView;
  "set_at": string;
  // The last typed update of this seed's authorization, absent when no
  // change has been typed into a tender.
  "update"?: SeedAuthorizationUpdate;
}

// A change to a seed's authorization that attn types into the seed's tender
// as user input.
model SeedAuthorizationUpdate {
  // The tender it was addressed to, with the session it was typed into or
  // waits for.
  "recipient": PartyView;
  // Absent while it waits.
  "typed_at"?: string;
  // It waits because the recipient needs approval.
  "needs_approval"?: boolean;
}

model KeptConversationSeed {
  id: string;
  slug: string;
  title: string;
}
model KeptConversationCrewLetter {
  member: string;
  filename: string;
  occurred_at: utcDateTime;
}
model KeptConversationRow {
  agent: string;
  resume_id: string;
  title: string;
  session_ids: SessionID[];
  source_bytes?: safeint;
  kept?: KeptConversation;
  pinned_at?: string;
  pending_reason?: string;
  seeds: KeptConversationSeed[];
  crew_letters?: KeptConversationCrewLetter[];
}
@extension("x-on", #{ home: true })
model KeptConversationListMessage {
  cmd: "kept_conversation_list";
  include_deleted?: boolean;
  request_id?: string;
}
model KeptConversationListResult {
  rows: KeptConversationRow[];
  pending_count: int32;
  count: int32;
  stored_bytes: safeint;
  next_delete_after?: string;
}
@extension("x-on", #{ home: true })
model KeptConversationKeepMessage {
  cmd: "kept_conversation_keep";
  session_id: string;
  keep: boolean;
  request_id?: string;
}
@extension("x-on", #{ home: true })
model KeptConversationForgetMessage {
  cmd: "kept_conversation_forget";
  session_id: string;
  unlink_crew_letters?: boolean;
  request_id?: string;
}
model KeptConversationForgetResult {
  unlinked_crew_letters: KeptConversationCrewLetter[];
  // How many messages saved for conversation search went. Absent when attn saves none.
  deleted_messages?: int32;
  // True when attn had no copy of the conversation, so that only the saved messages went.
  had_no_copy?: boolean;
}
model KeptConversationListResultEvent {
  event: "kept_conversation_list_result";
  request_id?: string;
  success: boolean;
  error?: string;
  kept_conversation_list_result?: KeptConversationListResult;
}
model KeptConversationKeepResultEvent {
  event: "kept_conversation_keep_result";
  request_id?: string;
  success: boolean;
  error?: string;
}
model KeptConversationForgetResultEvent {
  event: "kept_conversation_forget_result";
  request_id?: string;
  success: boolean;
  error?: string;
  kept_conversation_forget_result?: KeptConversationForgetResult;
}
model KeptConversationsChangedEvent {
  event: "kept_conversations_changed";
}

enum KeptConversationDeletedBy {
 sweep,
 user,
}

model KeptConversation {
 "bytes": safeint;
 "copied_at": string;
 "delete_after"?: string;
 "deleted_at"?: string;
 "deleted_by"?: KeptConversationDeletedBy;
 "pinned_at"?: string;
}

model SeedContinuation {
  "execution_id": string;
  // execution
  "source": string;
  "session_live": boolean;
  "native_conversation_id"?: string;
  "agent": string;
  "cwd": SavedPath;
  // The outpost's name when the session ran on an outpost.
  "outpost"?: string;
  "repository_root"?: SavedPath;
  "repository_subdir"?: string;
  "branch"?: string;
  // present | missing | unavailable | unknown | unchecked | unreachable.
  // A read never asks an outpost: its directory is unchecked, or unreachable
  // while its bridge is down. Resume checks on the outpost and refuses with the reason.
  "directory_state": string;
  "resume_available": boolean;
  "resume_reason"?: string;
  "kept_conversation"?: KeptConversation;
  // reuse_cwd | recreate_branch | placement_required
  "handover_placement": string;
  "placement_reason"?: string;
}

// A typed relation to another seed. Structure lives in edges rather than in the
// id, so re-parenting a seed never renames it.
model SeedEdge {
  // blocks | part-of | sown-from | discovered-from | relates-to. Additive.
  "kind": string;
  "to": string;
}

// One declared variable on a packet's crown, filled at sow time.
model SeedVar {
  "name": string;
  "description"?: string;
  "required"?: boolean;
  "default"?: string;
  "pattern"?: string;
  "enum"?: string[];
}

// One plot's children counted by where they stand. The crown itself is not
// counted: its work is its children, and it closes by harvest.
model SeedPlotProgress {
  "total": int32;
  // Harvested. Withered children are counted apart — abandoned is not done.
  "done": int32;
  "withered": int32;
  "growing": int32;
  "parked": int32;
  "ready": int32;
  // Open with at least one open blocker.
  "blocked": int32;
  // Over the crown's own checks and every descendant's effective checks.
  // Each check counts once per seed that proves it, by state; open is the
  // rest. Removed checks are not counted. Absent when the plot has no checks.
  "checks"?: SeedCheckTally;
}

// A numbered statement a seed must prove, with its result on this seed.
model SeedCheck {
  // C and a number, unique across the plot tree.
  "id": string;
  "text": string;
  // A removed check keeps its id and result; restore brings it back.
  "removed": boolean;
  // The plot that defines an inherited shared check. Absent for the seed's
  // own checks.
  "from"?: string;
  // open | reported | confirmed | rejected.
  "state": string;
  "report"?: SeedCheckReport;
  // Judges the current report, or the check itself when nothing is reported.
  "verdict"?: SeedCheckVerdict;
}

// A shared check as the plot that defines it sees it.
model SeedSharedCheck {
  "id": string;
  "text": string;
  "removed": boolean;
  "seeds": SeedCheckRollupEntry[];
}

model SeedCheckRollupEntry {
  "seed_id": string;
  // open | reported | confirmed | rejected.
  "state": string;
  "has_report": boolean;
}

model SeedCheckReport {
  "summary": string;
  "evidence": SeedCheckEvidence[];
  // The commit the evidence came from, as a full hash.
  "commit"?: string;
  // The report's text had lines after its summary line; they are in the
  // report's check note.
  "detail"?: boolean;
  "by": ActorView;
  "at": string;
}

// A seed file's name, a linked document's label, or an http(s) URL, recorded
// as cited when reported.
model SeedCheckEvidence {
  "file"?: string;
  "url"?: string;
  // A seed file's size and modification time when it was reported.
  "size"?: safeint;
  "modified_at"?: string;
  // On show and seed document replies: the seed file no longer matches
  // its stamp, or is gone.
  "changed_since_report"?: boolean;
}

model SeedCheckVerdict {
  "confirmed": boolean;
  "reason"?: string;
  "by": ActorView;
  "at": string;
}

// A check defined when a seed or plot is planted.
model SeedCheckDefinition {
  // Omitted on seed_plant: attn assigns the next free id in the plot tree. A
  // seed_plot names every id.
  "id"?: string;
  "text": string;
  // On a plot: every seed below it with no children of its own proves it.
  "shared"?: boolean;
}

// Move one check. Every move writes one check note in the same commit as the
// seed, and never blocks a lifecycle move.
@extension("x-on", #{ home: true })
model SeedCheckMessage {
  "profile_id"?: ProfileRef;

  "cmd": "seed_check";
  "source_session_id"?: SessionID;
  // Set by a WebSocket caller, as on seed_transition.
  "request_id"?: string;
  "seed_id": string;
  // Omitted on add: attn assigns the next free id in the plot tree.
  "check_id"?: string;
  // add | edit | remove | restore | report | confirm | reject | uncheck | reopen.
  "verb": string;
  // The statement, on add and edit.
  "text"?: string;
  // On add: every seed below this plot proves the check.
  "shared"?: boolean;
  // A verdict's reason, or a report's whole text: a summary line of at most
  // 400 characters, then any detail. reject requires one.
  "summary"?: string;
  // On report: each a seed file or an http(s) URL.
  "evidence"?: string[];
  // On report: absolute paths of files on the caller's machine to copy onto
  // the seed and cite, ahead of evidence. A file already in the seed's
  // folder is cited without a copy.
  "evidence_files"?: string[];
  // On report: the full commit hash the evidence came from.
  "commit"?: string;
  // Ring the seed's tender and covering watchers, as seed_note's ring does.
  "ring"?: boolean;
}

model SeedCheckResult {
  "seed": Seed;
  "check_id": string;
  "note": SeedNote;
  // On report: each evidence file copied onto the seed.
  "attached"?: SeedCheckAttachment[];
  // Present when the move rang: who the ring goes to, as session ids or
  // member names. Empty rings nobody.
  "ring_recipients"?: string[];
  // Present on confirm when every check on the seed is now confirmed and
  // another live delegated session last worked it.
  "live_delegate"?: SessionID;
}

model SeedCheckAttachment {
  "filename": string;
  // The seed already had a file by this name, and this copy replaced it.
  "replaced": boolean;
}

// SeedCheckResultMessage replies to a WebSocket seed_check, correlated by
// request_id.
model SeedCheckResultMessage {
  "event": "seed_check_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "seed"?: Seed;
  "check_id"?: string;
}

model SeedSimilar {
  "seed": SeedRow;
  "last_active": string;
  "like": string;
}

// The planted seed, and the open seeds whose titles resemble it.
model SeedPlantResult {
  ...Seed;
  "similar"?: SeedSimilar[];
}

model SeedPlotResult {
  "crown": Seed;
  "children": Seed[];
  "similar": SeedSimilar[];
}

model SeedListResult {
  "seeds": SeedRow[];
  // How many seeds the garden holds. Equal to `seeds`'s length until the list
  // hits its bound, and then the receipt that says a list ended early. Under
  // `stale` it is the stale count itself.
  "total": int32;
  // The window a stale listing applied, echoed so the output can name the rule
  // it judged by. Absent on a plain listing.
  "stale_window_seconds"?: int32;
}

model SeedSearchHit {
  "seed": SeedRow;
  // title | body | log: the field carrying the most query words.
  "where": string;
  // The original line with the most matching spans, elided when it runs long.
  "snippet": string;
  // Newest of planting, state change and matching log entries.
  "last_active": string;
}

model SeedSearchResult {
  // All-title matches, then coverage, then fused relevance and recency ranks.
  // Open seeds move ahead of up to five closed seeds in that order.
  "hits": SeedSearchHit[];
  // Seeds carrying every query word, across any of their text fields.
  "matched": int32;
  // Seeds carrying some, but not every, query word.
  "partial": int32;
  "limit": int32;
  // Number of seeds in the selected profile, including closed seeds.
  "searched": int32;
}

// A seed's raw body under its stamp line. The command returns text; the CLI
// writes it to a file and its --json prints the path it wrote instead.
model SeedExportResult {
  "seed_id": string;
  "path"?: string;
  "bytes": safeint;
  "text"?: string;
}

model SeedShowResult {
  "seed": Seed;
  // The event log head, taken before any document was read. Passing it as
  // `since` on the next read returns what was saved after this one.
  "bookmark": safeint;
  "since"?: SeedSince;
  // At least one subscription covers this seed (directly or through an ancestor).
  "watching": boolean;
  // Direct subscription seed ids covering this seed; each can be unwatched.
  "watching_via": string[];
  // The newest entries on the seed's log, and how many it holds. Notes ride
  // the read the tender already runs: a log nobody is told to look at is the
  // unread bulletin board this surface replaces. The list is bounded, so
  // `total` is what makes the shortfall visible rather than silent.
  "notes": SeedNote[];
  "notes_total": int32;
  // Every edge that touches this seed, in both directions. The seed's own
  // `edges` carry only what it points at, and "what blocks me" is the half a
  // tender actually needs.
  "relations": SeedRelation[];
  // The freshest handoff on this seed, absent when nobody left one. `tend`
  // prints it in full; show points at it when it is older than `notes`.
  "handoff"?: SeedNote;
  // How many log entries were saved after `handoff`.
  "handoff_newer"?: int32;
  // A plot's open direct children, oldest first. Absent on a seed with no
  // children.
  "board"?: SeedBoardRow[];
  // How many of a plot's direct children are closed; `seed_list` with `plot`
  // lists them.
  "closed_children"?: SeedClosedCount;
  // The outline of the plot this seed is part of, absent when it is part of
  // none. `attn seed show <plot> --section <heading|id>` reads one part.
  "parent_outline"?: SeedOutlinePart[];
  // Direct visible regular files in the seed's folder. The filesystem is
  // canonical; this is enumerated at read time.
  "files": SeedFile[];
  "files_dir"?: string;
  // Explicit external associations projected as attach-minus-detach over the
  // whole log. These remain references until a user brings one into the seed.
  "references": SeedLinkedDocument[];
  // The seed's open asks to the user, oldest first.
  "open_asks": SeedOpenAsk[];
}

model SeedOpenAsk {
  id: string;
  subject: string;
  created_at: string;
  // Set on an ask without questions: the seed closes while it is open.
  needs_no_answer?: boolean;
}

// The log entries saved in (after, bookmark] on a seed and every seed below
// it, newest first, each labeled by its seed_id and seq.
model SeedSince {
  "after": safeint;
  "entries": SeedNote[];
  // Set when `after` is older than the event log keeps: entries is empty and
  // the rest of the result is a full read.
  "expired"?: SeedSinceExpired;
}

model SeedSinceExpired {
  "earliest": safeint;
  "retention_seconds": safeint;
}

model SeedBoardRow {
  "seed": Seed;
  // The open seeds that block this child.
  "waits_for": string[];
  // The child's newest log entry, absent when its log is empty.
  "newest"?: SeedNote;
}

// One level-one or level-two heading of a seed body: its section's size and
// the item ids (D3, F5, C131) its items start with.
model SeedOutlinePart {
  "heading": string;
  "bytes": int32;
  "ids": string[];
}

model SeedClosedCount {
  "harvested": int32;
  "withered": int32;
}

// Set, clear or read a seed's authorization. With text it sets it, with
// clear it removes it, and with neither it reads it. A change by someone
// other than a live tender is typed into the tender as user input.
@extension("x-on", #{ home: true })
model SeedAuthorizationMessage {
  "profile_id"?: ProfileRef;
  "source_session_id"?: SessionID;
  "cmd": "seed_authorization";
  // Set by a WebSocket caller, which correlates the answer by request_id.
  "request_id"?: string;
  "seed_id": string;
  "text"?: string;
  "clear"?: boolean;
}

model SeedWaitResult {
  "seed": Seed;
  // False when --clear found no open wait.
  "changed": boolean;
  // Present when the wait closed the calling session.
  "close"?: AgentCloseResult;
}

model SeedAuthorizationResult {
  "seed": Seed;
  "changed": boolean;
  // The typed update this change queued, or the last one when nothing changed.
  "update"?: SeedAuthorizationUpdate;
  // The caller tends the seed, so nothing is typed.
  "caller_tends"?: boolean;
}

model SeedEditResult {
  "seed": Seed;
  "body_version": int32;
  "previous_bytes": int32;
  "new_bytes": int32;
  "dry_run"?: boolean;
  "preview"?: string;
  "stamp"?: string;
  "ops_applied"?: int32;
}

model SeedRollbackResult extends SeedEditResult {
  "restored_version": int32;
}

// One-shot reader payload shared by the seed tile and GardenPanel drill. Garden
// pushes carry the live seed for immediate body/tender updates; clients also
// re-read this model for the ledger and bounded-snapshot fallback.
model SeedDocumentGetMessage {
  "profile_id"?: ProfileRef;
  "source_session_id"?: SessionID;

  "cmd": "seed_document_get";
  "seed_id": string;
  "request_id": string;
  // How many of the newest notes to send; absent for all that one read holds.
  "notes_limit"?: int32;
}

model SeedDocument {
  "seed": Seed;
  "children": Seed[];
  // Root-to-parent chain of plots above `seed`, without bodies.
  "ancestors"?: Seed[];
  // Seeds connected by outbound or inbound non-part-of edges, without bodies.
  "related"?: Seed[];
  // Every edge that touches this seed, in both directions, as seed show lists them.
  "relations"?: SeedRelation[];
  "notes": SeedNote[];
  "notes_total": int32;
  // The seed's folder on the home, which exists once the seed holds a file.
  "folder"?: string;
  // Direct visible regular files in the seed's folder.
  "files": SeedFile[];
  // Attach-minus-detach associations retained separately from owned files.
  "references": SeedLinkedDocument[];
}

model SeedDocumentGetResultMessage {
  "event": "seed_document_get_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "document"?: SeedDocument;
}

// One filesystem-canonical file owned by a seed. `relative_target` is the
// ordinary Markdown target the seed body can use; callers resolve it through
// the typed seed file target rather than treating it as a local path.
model SeedFile {
  "filename": string;
  "relative_target": string;
  "size": safeint;
  "modified_at": string;
}

// Move or copy a local file into seed ownership, or detach one to an explicit
// destination. Source and destination paths are absolute so the daemon,
// never a caller's cwd, decides which file is mutated.
@extension("x-on", #{ home: true })
model SeedFileTransferMessage {
  "profile_id"?: ProfileRef;

  "cmd": "seed_file_transfer";
  "request_id"?: string;
  "source_session_id"?: SessionID;
  "seed_id": string;
  // move | copy | detach.
  "operation": string;
  // Required by move/copy; absent on detach.
  "source_path"?: string;
  // The seed file's name. Defaults to source basename on
  // move/copy and is required on detach.
  "filename"?: string;
  // Required by detach; absent on move/copy.
  "destination_path"?: string;
  // Bring into seed: remove this current association only after transfer
  // completion. Other references remain untouched.
  "legacy_reference"?: SeedLinkedDocument;
  // The machine whose disk source_path or destination_path is on, such as the
  // app's machine for a file its dialog chose; absent for the home's machine.
  "host"?: string;
}

@extension("x-on", #{ machine: "host" })
model SeedFileTransferHereMessage {
  cmd: "seed_file_transfer_here";
  host: string;
  transfer: SeedFileTransferMessage;
  "notebook_folder"?: string;
  // Present when the transfer must not replace a file on the seed: the hash of
  // the home's file by this name, or empty when the home has none.
  "held_hash"?: string;
}

model SeedFileTransferResult {
  "operation_id": string;
  "seed_id": string;
  "operation": string;
  "source_path": string;
  "destination_path": string;
  "relative_target": string;
  "file"?: SeedFile;
  // True when a durable receipt let this call finish an interrupted transfer.
  "recovered": boolean;
  // True when the seed already had a file by this name and this transfer
  // replaced it.
  "replaced"?: boolean;
}

// What seed attach and detach print: the transfer receipt when a managed file
// moves in or out, or the log entry when an association is added or dropped.
model SeedFileResult {
  "seed_id": string;
  ...OptionalProperties<OmitProperties<SeedFileTransferResult, "seed_id" | "file">>;
  ...OptionalProperties<OmitProperties<SeedNote, "seed_id" | "document">>;
  "file"?: SeedAttachedFile;
}

// A managed file's fields or an association's reference, whichever the result
// carries.
model SeedAttachedFile {
  ...OptionalProperties<SeedFile>;
  ...OptionalProperties<SeedLinkedDocument>;
}

model SeedFileTransferResultMessage {
  "event": "seed_file_transfer_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "result"?: SeedFileTransferResult;
}

// One edge as it reads from one seed's point of view: `blocks` and `part-of`
// outbound, `blocked-by` and `has-part` for the same edges seen from the other
// end.
model SeedRelation {
  "label": string;
  "seed_id": string;
  "title": string;
  "status": string;
  // The other seed's effective checks by state, when it has any.
  "checks"?: SeedCheckTally;
}

model SeedCheckTally {
  "total": int32;
  "reported": int32;
  "confirmed": int32;
  "rejected": int32;
}

model SeedLinkResult {
  "seed": Seed;
  // False when the edge was already exactly as asked, so nothing was written.
  "changed": boolean;
}

model SeedReadyResult {
  "seeds": SeedRow[];
  // Plot headers needed to nest a garden-wide ready answer. These are context,
  // not ready pickups, so they do not count toward seeds.
  "plots"?: SeedRow[];
  // What the answer was scoped to: garden | plot, and the crown's id when it
  // was a plot.
  "scope": string;
  "scope_id": string;
  // The plot's crown, carried when the scope is a plot so the answer can
  // name the plot it covers and its progress. `seed show` reads its plan.
  "crown"?: SeedRow;
  // The freshest handoff on each ready seed that has one, newest first. What a
  // delegate dispatched at the plot reads before any work.
  "handoffs"?: SeedNote[];
}

// One lifecycle move. The five verbs share a command because they are one state
// machine: the daemon reads the seed, checks the move against the state it is
// actually in, and refuses by name — the seed, its state, and the way out.
@extension("x-on", #{ home: true })
model SeedTransitionMessage {
  "profile_id"?: ProfileRef;

  "cmd": "seed_transition";
  "source_session_id"?: SessionID;
  // Set by a WebSocket caller, which correlates the answer by request_id; the
  // unix-socket callers read the response off their own connection and omit it.
  "request_id"?: string;
  "seed_id": string;
  // tend | park | harvest | wither | replant.
  "verb": string;
  // Why it closed. Harvest requires one; wither may be wordless.
  "reason"?: string;
  // A log note committed with Park. It is separate from a closing reason and
  // absent for every other lifecycle move.
  "comment"?: string;
  // The crew member to claim the seed for, by name; accepted only with tend.
  "assignee"?: string;
  // Yes, act even though somebody else holds it. Ignored when nobody else
  // holds the seed.
  "force"?: boolean;
  // Arms harvest-on-merge instead of harvesting now. Its presence is the flag,
  // whatever it carries. Only meaningful with the harvest verb.
  "when_merged"?: SeedHarvestWhenMerged;
  // Drops any harvest condition and leaves the seed's state alone.
  "clear_harvest_when"?: boolean;
}

// The pull request a harvest waits on. An absent or empty url means infer it from
// the source session's open pull requests.
model SeedHarvestWhenMerged {
  "pull_request_url"?: string;
}

// SeedAuthorizationResultMessage replies to a WebSocket seed_authorization.
model SeedAuthorizationResultMessage {
  "event": "seed_authorization_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "result"?: SeedAuthorizationResult;
}

// SeedTransitionResultMessage replies to a WebSocket seed_transition,
// correlated by request_id. The moved seed rides back so the caller can settle
// its own optimistic state; the garden push that follows is what everyone else
// sees.
model SeedTransitionResultMessage {
  "event": "seed_transition_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "seed"?: Seed;
}

model SeedTransitionResult {
  "plot_emptied"?: Seed;
  "audit"?: SeedNote;
  "moved"?: boolean;
  "ring_recipients"?: string[];
  "noted"?: SeedNote;
  "seed": Seed;
  // The freshest handoff, carried on `tend` alone: tending is the pickup, so it
  // is the one move whose answer has to prime the tender. The other four are
  // fate calls and nobody is picking the seed up.
  "handoff"?: SeedNote;
  // What the close set free, on harvest and wither alone: the seeds this one
  // was the last blocker of. Absent when the move freed nothing.
  "unblocked"?: Seed[];
  // The open asks to the seed's tender that the close withdrew from the user,
  // so the closer can tell the user. Absent when none was open.
  "closed_asks"?: SeedClosedAsk[];
  // Present on harvest and wither when the seed closed and another live
  // delegated session last worked it.
  "live_delegate"?: SessionID;
}

model SeedClosedAsk {
  id: string;
  subject: string;
}

// One entry on a seed's log: what happened and what was learned, written for
// whoever tends the seed next. A note is anchored to the work and routed to
// nobody — directed messages are their own surface.
// Typed external association carried by an attach or detach log entry. Each
// kind names the fields that carry it and refuses the rest; the daemon
// validates that shape and never reads meaning out of a string. Storage does
// not move — the seed records the association only. Managed local files use
// SeedFile and never acquire a second membership row here.
model SeedLinkedDocument {
  // markdown_file (path, optional repository) | notebook (notebook_document_id)
  // | repository (repository and path) | url (url).
  "kind": string;
  "notebook_document_id"?: string;
  "repository"?: string;
  "path"?: string;
  "url"?: string;
}

model SeedNote {
  "id": string;
  "seed_id": string;
  // note, handoff, attach, detach or check. A handoff is written to whoever
  // tends the seed next, and tend prints the freshest one on the claim;
  // attach and detach are the only kinds that carry a linked document.
  // Only seed_check writes check.
  "kind": string;
  "body": string;
  "author": ActorView;
  "created_at": string;
  "document"?: SeedLinkedDocument;
  // The save number that recorded the entry; set on entries a since-read returns.
  "seq"?: safeint;
}

// RunCommandMessage runs one catalog command (internal/catalog) for the caller
// the frame names: caller_id is the terminal, session_id and profile_id are the
// CLI's --session and --profile. args holds the command's typed arguments by
// their catalog names. The reply carries command_result, the shape the entry's
// result names, or command_refusal; a refusal of the garden's own checks also
// sets error and refusal, as every garden command's reply does. Where it runs
// comes from the entry's runs.
@extension("x-on", #{ command: "command" })
model RunCommandMessage {
  cmd: "run_command";
  ...SocketCaller;
  command: string;
  @extension("goJSONSchema", #{ type: "json.RawMessage", imports: #["encoding/json"], nillable: true })
  args?: { ...Record<unknown> };
  session_id?: SessionID;
  profile_id?: ProfileRef;
  // The CLI's working directory, where the command's relative paths resolve.
  // Without it they resolve against the folder the caller's session started
  // in.
  directory?: string;
  // The CLI's Git variables that choose the repository its commit resolves
  // in: those git(1) lists under The Git Repository that select a repository,
  // its objects or its refs, such as GIT_DIR and GIT_WORK_TREE.
  @extension("goJSONSchema", #{ type: "map[string]string", nillable: true })
  git_environment?: Record<string>;
  only_reads?: boolean; // An agent's attn_record script runs it, so module run refuses a command that does more than read
}

// CommandRefusal is why a command did not run. code is a refusal class
// (Refusal) when the garden refused, `usage` when the arguments do not form a
// call, or a code the catalog entry lists in errors.
model CommandRefusal {
  code: string;
  message: string;
  fix?: string;
}

@extension("x-on", #{ home: true })
model SeedNoteMessage {
  "profile_id"?: ProfileRef;

  "cmd": "seed_note";
  "source_session_id"?: SessionID;
  // Set by a WebSocket caller, as on seed_transition.
  "request_id"?: string;
  "seed_id": string;
  "body": string;
  // Omitted is a plain log entry, so a caller that never heard of kinds
  // writes a note. An unknown kind is refused, naming the whole set.
  "kind"?: string;
  // Ring the seed's current tender and covering watchers after the note
  // commits, excluding the session that caused it. Ordinary notes stay silent;
  // ringing is the author's explicit request for eyes.
  "ring"?: boolean;
  // Required on attach and detach, refused on every other kind. When the body
  // is empty the daemon renders one from this reference.
  "document"?: SeedLinkedDocument;
}

model SeedNoteResult {
  ...SeedNote;
  // Present when the note rang someone: who the ring goes to, as session ids
  // or member names.
  "ring_recipients"?: string[];
}

// SeedNoteResultMessage replies to a WebSocket seed_note, correlated by
// request_id.
model SeedNoteResultMessage {
  "event": "seed_note_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "note"?: SeedNote;
}

model SeedNotesResult {
  "notes": SeedNote[];
  "total": int32;
  "bookmark": safeint;
  // Set when `since` is older than the event log keeps; notes is then a full read.
  "expired"?: SeedSinceExpired;
}

model SeedWatchResult {
  "seed_id": string;
  "watching": boolean;
  // Direct subscription seed ids covering this seed; each can be unwatched.
  "watching_via": string[];
  // False when the subscription was already exactly as requested.
  "changed": boolean;
}

// Reopen the agent that tends a seed. The tender is the delegate the seed was
// bound to at dispatch, and its dispatch record carries the directory and agent
// it was launched with, so the daemon owns every input and the client sends one
// command. Same session id, so the mirrored conversation resumes; the session
// and pane reach the UI through the normal session_registered /
// profile_arrangement_changed broadcasts. An untended seed refuses by name —
// there is nobody to reopen.
model SeedResumeMessage {
  "source_session_id"?: SessionID;

  "cmd": "seed_resume";
  "request_id"?: string;
  "seed_id": string;
}

// SeedResumeResultMessage replies to seed_resume, correlated by request_id.
// session_id is the (re)opened session the frontend focuses; already_running is
// true when the tender session was still registered, so the daemon spawned
// nothing and the frontend just focuses the existing pane.
model SeedResumeResultMessage {
  "event": "seed_resume_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "session_id"?: SessionID;
  "profile_id"?: ProfileID;
  "already_running"?: boolean;
}

// Give an open seed to the Chief when its next working context needs judgment.
// The optional guidance is the user's exception to the saved placement, not a
// replacement for the seed body or log.
@extension("x-on", #{ home: true })
model SeedSendToChiefMessage {
  "profile_id"?: ProfileRef;

  "cmd": "seed_send_to_chief";
  "request_id"?: string;
  "source_session_id"?: SessionID;
  "seed_id": string;
  "expected_rev": safeint;
  "guidance"?: string;
}

model SeedSendToChiefResult {
  "seed": Seed;
  "chief_session_id": SessionID;
  "delivery_status": AgentMsgStatus;
  "detail": string;
}

model SeedSendToChiefResultMessage {
  "event": "seed_send_to_chief_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "result"?: SeedSendToChiefResult;
}

// A user-curated project/initiative grouping for root seeds in one profile.
model GardenBed {
  "id": string;
  "profile_id": ProfileID;
  "name": string;
  "slug": string;
  "note"?: string;
  "repos": string[];
  "created_at": string;
  "updated_at": string;
}

model SeedBedSummary {
  ...GardenBed;
  "open_count": int32;
}

model SeedBedListResult {
  "beds": SeedBedSummary[];
}

model SeedBedResult {
  "bed": GardenBed;
  "changed"?: boolean;
}

model SeedBedDeleteResult {
  "id": string;
  "name": string;
  "unassigned_seeds": int32;
}

model SeedBedAssignResult {
  "seed": Seed;
  "changed": boolean;
}

model SeedPulseResult {
  "seed": Seed;
  "changed": boolean;
}

// Create or update a curated bed in the selected profile from the native app.
model GardenBedSaveMessage {
  "cmd": "garden_bed_save";
  "request_id": string;
  "id"?: string;
  "name": string;
  "note"?: string;
  "repos": string[];
}

model GardenBedSaveResultMessage {
  "event": "garden_bed_save_result";
  "request_id": string;
  "success": boolean;
  "bed"?: GardenBed;
  "error"?: string;
}

// Remove a curated bed in the selected profile from the native app.
model GardenBedDeleteMessage {
  "cmd": "garden_bed_delete";
  "request_id": string;
  "id": string;
}

model GardenBedDeleteResultMessage {
  "event": "garden_bed_delete_result";
  "request_id": string;
  "success": boolean;
  "unassigned_seeds"?: int32;
  "error"?: string;
}

// Assign a root seed or plot to a curated bed, or clear its bed (empty bed_id).
model SeedBedSetMessage {
  "profile_id"?: ProfileRef;
  "cmd": "seed_bed_set";
  "request_id": string;
  "seed_id": string;
  "bed_id"?: string;
}

model SeedBedSetResultMessage {
  "event": "seed_bed_set_result";
  "request_id": string;
  "success": boolean;
  "seed"?: Seed;
  "error"?: string;
}

enum SeedWaitEndAction {
  WakeNow: "wake_now",
  Cancel: "cancel",
}

// End a seed's open wait from the app: wake_now wakes its tender now with the
// wait's note, and cancel ends the wait without waking anyone.
@extension("x-on", #{ home: true })
model SeedWaitEndMessage {
  "cmd": "seed_wait_end";
  "request_id": string;
  "seed_id": string;
  "action": SeedWaitEndAction;
}

model SeedWaitEndResultMessage {
  "event": "seed_wait_end_result";
  "request_id": string;
  "success": boolean;
  "seed"?: Seed;
  "error"?: string;
}

model GardenClosedTally {
  "harvested": int32;
  "withered": int32;
}

model GardenBedClosedTally {
  "bed_id": string;
  "harvested": int32;
  "withered": int32;
}

// Root-level closed seed counts across the selected profile, excluding closed
// plots that still have open work below them.
model GardenClosedCounts {
  "all": GardenClosedTally;
  "unassigned": GardenClosedTally;
  "automations": GardenClosedTally;
  "by_bed": GardenBedClosedTally[];
}

// Reads one cursor-addressed page of seeds in the client's selected profile.
// Closed history orders by state_changed_at DESC, id DESC; `status: "all"`
// keeps newest-created first.
model GardenSeedsPageMessage {
  "cmd": "garden_seeds_page";
  "request_id": string;
  // Absent lists root seeds; present lists direct children of that plot.
  "plot_id"?: string;
  // When plot_id is absent: ""/absent includes all roots (v1), "all" excludes
  // automations (v2 All), "unassigned", "automations", or a bed id.
  "bed"?: string;
  // "closed" (default: harvested/withered excluding plots with open work below) or "all".
  "status"?: string;
  // Filter to seeds planted or tended by a party ref (e.g. "member:<id>").
  "planter"?: string;
  "tender"?: string;
  // Optional case-insensitive substring filter on title or id.
  "query"?: string;
  // Opaque cursor from the previous page's `next_before`; this page starts after it.
  "before"?: string;
  // Rows per page. Absent uses the daemon default; capped by the daemon.
  "limit"?: int32;
}

model GardenSeedsPageResultMessage {
  "event": "garden_seeds_page_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "seeds": Seed[];
  "next_before"?: string;
  "total": int32;
  "harvested": int32;
  "withered": int32;
}

model GardenSearchRange {
  "start": int32;
  "end": int32;
}

// Interactive search across the entire selected profile's garden (open and
// closed; titles, bodies, pulses, tenders, ids and log entries), with
// structured filters and offset paging.
model GardenSearchMessage {
  "cmd": "garden_search";
  "request_id": string;
  // Free-text terms, lowercased; every term must match.
  "terms"?: string[];
  // `is:` lens values, unioned. Absent/empty defaults to open seeds only.
  "is"?: string[];
  // `tender:` substrings, unioned.
  "tenders"?: string[];
  // `bed:` filter tokens (name/slug/id/unassigned/none/automations/auto), unioned.
  "beds"?: string[];
  // Active v2 bed filter when `beds` is empty: "all", "unassigned", "automations", or bed id.
  "bed_scope"?: string;
  // Exact effective bed id (`Seed.bed_id`), automations included.
  "bed_id"?: string;
  // True: only seeds in no bed (`Seed.bed_id` absent), automations included.
  "no_bed"?: boolean;
  // Current plot id when searching inside a plot.
  "plot_id"?: string;
  // True: only seeds in no plot (`part_of` absent).
  "no_plot"?: boolean;
  // Exact tender id: session id, crew member id, or bound live session id of a crew member.
  "tender_id"?: string;
  // True: only seeds with no tender (`seed.tender` absent).
  "no_tender"?: boolean;
  // Id of a bot or an agent: only seeds that an agent works, or worked last, which it started
  // itself or through others. A seed below another seed of the same agent is left out.
  "worker_of"?: string;
  // Only the seeds with these ids; absent, any id.
  "ids"?: string[];
  // Id of a seed of the garden, which itself need not match: only the hits that come after it.
  "after"?: string;
  // True when widened out of `plot_id` to the whole garden (daemon still counts `in_plot`).
  "wide"?: boolean;
  "offset"?: int32;
  "limit"?: int32;
}

model GardenSearchHit {
  "seed": Seed;
  // id | title | tender | pulse | body | log
  "where": string;
  "id_hit": boolean;
  "title_ranges"?: GardenSearchRange[];
  "snippet"?: string;
  "snippet_ranges"?: GardenSearchRange[];
  "plot_title"?: string;
}

model GardenSearchResultMessage {
  "event": "garden_search_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "hits": GardenSearchHit[];
  "total": int32;
  "next_offset"?: int32;
  "hidden_closed": int32;
  "outside": int32;
  "in_plot": int32;
}

// Resolves specific seed IDs in the client's selected profile on demand, e.g.
// for closed seed IDs printed in a terminal. slugs resolves each slug to the
// newest seed with that slug, which the reply carries with its step_slug.
model GardenSeedsLookupMessage {
  "cmd": "garden_seeds_lookup";
  "request_id": string;
  "ids": string[];
  "slugs"?: string[];
}

// The one seed of the profile that has the slug.
model ResolvedSlug {
  "slug": string;
  "seed_id": string;
}

// `seeds` holds the newest seed of a slug that several share. `resolved_slugs` is present, even
// when empty, on success, and a requested slug absent from it names no seed or several.
model GardenSeedsLookupResultMessage {
  "event": "garden_seeds_lookup_result";
  "request_id": string;
  "success": boolean;
  "error"?: string;
  "seeds": Seed[];
  "resolved_slugs"?: ResolvedSlug[];
}

// The selected profile's whole push window, sent when a client connects or
// switches profile; later seed changes arrive as garden_seeds_changed.
model GardenSeedsUpdatedMessage {
  profile_id: ProfileID;
  event: "garden_seeds_updated";
  seeds: Seed[];
  // How many seeds the garden holds. Equal to `seeds`'s length until the
  // garden outgrows one push, and then the receipt that says so.
  total: int32;
  beds: GardenBed[];
  closed_counts?: GardenClosedCounts;
}

// The selected profile's curated beds, sent whenever a bed is added, changed or removed.
model GardenBedsUpdatedMessage {
  profile_id: ProfileID;
  event: "garden_beds_updated";
  beds: GardenBed[];
}

// What changed in the push window since this client's last garden message:
// the window's ids newest first, and only the seeds whose wire form differs.
// A seed in `order` but not in `seeds` is unchanged.
model GardenSeedsChangedMessage {
  profile_id: ProfileID;
  event: "garden_seeds_changed";
  order: string[];
  seeds: Seed[];
  total: int32;
  closed_counts?: GardenClosedCounts;
  // The seeds of the profile that something happened to since the last push, such as a
  // note or a new file, whether or not `seeds` or `order` names them.
  touched?: string[];
}

// ============================================================================
// Response Types
// ============================================================================

model Response {
  command_result?: unknown;
  // Set when command_result shows state the call settled, such as mail it
  // marked read, which no later call shows again.
  command_shown_once?: boolean;
  command_refusal?: CommandRefusal;
  settings_list?: SettingsListResult;
  setting?: SettingEntry;
  ok: boolean;
  error?: string;
  // A machine-readable name for what went wrong, beside the human-readable
  // `error` text. Present only where a caller has to branch on the answer:
  // `conflict` (retry after re-reading — `error_conflict` carries which
  // revisions disagreed), `undeclared_collection` (the collection is not
  // there), `invalid_query` (the query itself is wrong), and the two that end a
  // live subscription — `collection_undefined` (the collection was removed;
  // kill the tile) and `collection_redeclared` (it no longer declares a field
  // the query used; the tile's query needs rewriting). Everything else carries
  // no code, and a client must treat an unknown code as "broken, stop" rather
  // than matching the message text.
  error_code?: string;
  refusal?: Refusal;
  error_conflict?: DocumentConflict;
  data?: string;
  delegate_result?: DelegateResult;
  delegation_operation?: DelegationOperation;
  sessions?: Session[];
  caller_session_id?: SessionID;
  profiles?: Profile[];
  prs?: PR[];
  repos?: RepoState[];
  authors?: AuthorState[];
  // open_markdown on a review document: the problems `attn review check` reports.
  review_problems?: ReviewProblem[];
  kept_conversation_list_result?: KeptConversationListResult;
  kept_conversation_forget_result?: KeptConversationForgetResult;
  model_costs?: ModelCosts;
  worktree_list_result?: WorktreeListResult;
  worktree_keep_result?: WorktreeKeepResult;
  worktree_sweep_log_result?: WorktreeSweepLogResult;
  worktree_refresh_result?: WorktreeRefreshResult;
  worktree_removal_preview?: WorktreeRemovalPreview;
  // worktree_removal_preview streams how far it has come before its worktree_removal_preview answer.
  worktree_removal_preview_progress?: WorktreeRemovalPreviewProgress;
  worktree_restore_result?: WorktreeRestoreResult;
  worktree_discard_result?: WorktreeDiscardResult;
  delete_worktree_result?: DeleteWorktreeResultMessage;
  ask_open_result?: Ask;
  ask_amend_result?: Ask;
  session_list_result?: SessionListResult;
  session_show_result?: SessionShowResult;
  home_dial?: HomeDial;
  // home_move streams how far the move has come before its home_move answer.
  home_move_progress?: HomeMoveProgress;
  home_move?: HomeMove;
  update_status?: UpdateStatus;
  update_request_result?: UpdateRequestResult;
  update_run?: UpdateRun;
  stage_fleet_result?: StageFleetResult;
  session_reopen_result?: SessionReopenResult;
  codex_status_result?: CodexStatusResult;
  codex_machines?: CodexMachineResult[];
  quick_capture_result?: QuickCaptureResult;
  attachment_result?: AttachmentResult;
  sender_pairing?: SenderPairingRequest;
  paired_sender_token?: PairedSenderToken;
  paired_senders?: PairedSender[];
  sender_sessions?: SenderSession[];
  sender_model_call_result?: SenderModelCallResult;
  model_calls?: ModelCall[];
  crew_charter_get_result?: CrewCharterGetResult;
  crew_charter_set_result?: CrewCharterSetResult;
  crew_handoffs_get_result?: CrewHandoffsGetResult;
  crew_handoff_get_result?: CrewHandoffGetResult;
  onboarding_result?: OnboardingResult;
  seed_authorization_result?: SeedAuthorizationResult;
  seed_file_transfer_result?: SeedFileTransferResult;
  seed_transition_result?: SeedTransitionResult;
  seed_send_to_chief_result?: SeedSendToChiefResult;
  seed_note_result?: SeedNoteResult;
  seed_check_result?: SeedCheckResult;
  doc_define_result?: DocDefineResult;
  doc_undefine_result?: DocUndefineResult;
  doc_collections_result?: DocCollectionsResult;
  doc_put_result?: DocPutResult;
  doc_get_result?: DocGetResult;
  doc_delete_result?: DocDeleteResult;
  doc_query_result?: DocQueryResult;
  doc_count_result?: DocCountResult;
  doc_subscribe_result?: DocSubscribeResult;
}

// A growing seed that a session tends now.
model TendedSeed {
  id: string;
  title: string;
}

// tended_seeds is every seed the session holds, empty when it holds none. A
// session's seed_id is only the seed it was dispatched on, whoever tends that
// seed now.
model ListedSession {
  ...Session;
  tended_seeds: TendedSeed[];
}

// Every session on this daemon and every profile, as attn list prints them.
model ListResult {
  sessions: ListedSession[];
  profiles: Profile[];
}

// One recorded state observation and its fate. Outcome separates the ways an
// observation can fail to reach the store: "vetoed" is a driver transition
// filter refusing it before the store door, "discarded" is the store's own
// commit rule refusing it, "skipped" is the source deciding it had nothing to
// say. A stuck color is a session whose observations are all non-applied.
model StateExplainEntry {
  source: string;
  claim: string;
  outcome: string; // "applied" | "discarded" | "vetoed" | "skipped"
  detail?: string;
  cause?: string;
  reason?: string;
  observed_at: string;
  recorded_at: string;
  // repeats counts identical consecutive observations collapsed into this one.
  // A level source (the OSC 0 title heartbeat) restates itself continuously;
  // without collapsing, it would evict every other kind of evidence from the
  // bounded ring within a minute.
  repeats?: int32;
}

model StateExplainResult {
  session_id: SessionID;
  agent: string;
  state: string;
  state_since?: string;
  last_model_request_at?: string;
  // facts is what the attention supervisor reads about this agent now, as JSON.
  facts?: unknown;
  verdict?: SessionAttention;   // The attention supervisor's latest verdict on this agent, whether or not attn acted on it.
  observations: StateExplainEntry[];
  // capacity is the ring size, so a full ring can be reported as truncated
  // rather than read as the whole history.
  capacity: int32;
}

// The target's rendered viewport, plain text from the worker's parsed
// terminal. Viewport only: scrollback is not part of the snapshot RPC.
model AgentPeekScreen {
  text: string;
  cols: int32;
  rows: int32;
  // The composer holds Claude's suggestion for the next prompt, not typed text.
  composer_suggestion?: boolean;
}

// How the session's process ended. Present only while the session has no live
// process; a respawn clears it. `screen` is then the viewport kept at that exit.
model AgentPeekExit {
  code: int32;
  signal?: string;
  at: string;
}

model AgentPeekResult {
  session_id: SessionID;
  label: string;
  agent: string;
  profile_name?: string;
  state: string;
  state_reason?: string;
  state_since: string;
  last_seen: string;
  turn_owed?: boolean;
  // Absent is not an error: a session with no inspectable transcript, or one
  // that has said nothing yet, simply has no message to show.
  last_assistant_message?: string;
  // Absent when the backend cannot serve a snapshot (old worker, no frame)
  // and no exit screen was kept.
  screen?: AgentPeekScreen;
  exit?: AgentPeekExit;
  // The crew member whose active binding this session is; absent when unbound.
  crew_member?: string;
  crew_member_name?: string;
  // Every seed the session holds; empty when it holds none.
  tended_seeds: TendedSeed[];
}

// ============================================================================
// Crew
// ============================================================================


// One registered crew member. Paths point at the canonical files.
model CrewMember {
  profile_name?: string;
  launch_desktop?: LaunchDesktopSetting;
  // The member's permanent key. Address a member by key as member:<key>.
  id: string;
  // Unique in the member's profile, ignoring case; the user can change it.
  name: string;
  // A retired member keeps its name, home and unread mail, takes no new mail
  // or work, and attn starts no session for it until it is restored.
  retired: boolean;
  // The profile's Chief: `chief` reaches it under any name; it closes sessions but is
  // never closed or retired.
  chief?: boolean;
  profile_id: ProfileID; // The profile the member belongs to; attn starts its sessions only there
  revision: safeint;
  charter_path: string;
  home_dir: string;
  // Where the member's sessions launch; absent until one is recorded.
  cwd?: SavedPath;
  agent?: string;
  kind?: SessionKind;  // The kind of session the member's days run in; absent: terminal
  // The model this member's days run on with its recorded harness. Absent takes
  // the configured default for the launch harness, then the crew fallback when
  // none is configured. A one-day agent override does not carry this model to
  // another harness.
  `model`?: string;
  effort?: string;
  resolved_agent: string;
  resolved_model?: string;
  resolved_effort?: string;
  // The places the member's charter is about.
  awareness_dirs: string[];
  // The member's mark: one emoji or the name of one of the app's built-in icons.
  // Absent while the member shows the default crew mark or its own drawing.
  icon?: string;
  // The member's own drawing, a sanitized SVG; absent while it has none.
  icon_svg?: string;
  // The session living this member's current day. Present only while that
  // session is live — the daemon judges the binding at read, so presence IS
  // "in session" and a caller never re-derives liveness.
  binding_session?: SessionID;
  // True while the bound session was asked by `crew_apply` for its letter, so
  // that filing it starts the next session on the saved harness.
  switch_pending?: boolean;
}

model CrewListResult {
  members: CrewMember[];
}

// A permanent agent the user messages at any time, with its one bot chat.
model Bot {
  id: string;                   // Permanent, never used again
  profile_id: ProfileID;
  name: string;                 // Unique in the profile, compared without case; the bot chat's label is always the same
  description?: string;
  instructions: string;
  instructions_version: int32;  // One more with each change of the instructions
  description_version: int32;   // One more with each change of the description
  skills_version: int32;        // One more with each change of a skill
  memory_version: int32;        // One more with each change of a fact that the bot remembers
  folder: string;               // The bot folder, on the home's machine
  session_id: SessionID;        // The bot chat
  last_line?: string;           // The first line of the bot's last message
  last_line_at?: string;        // When the bot sent the message that last_line shows; absent without a last_line
  unread?: int32;               // How many of the bot's messages, open questions and failed routine runs came since its turn was last settled, while the turn is open; absent when there are none
  start_error?: string;         // Only in bot new's answer: why the new bot's agent did not start
  versions?: BotVersion[];      // Only in bot show's answer: the kept versions of the instructions, then of the description, newest first
}

model BotListResult {
  bots: Bot[]; // By name
}

// A skill of a bot: a folder with a SKILL.md, in the open skill format.
model BotSkill {
  name: string;                 // The folder's name
  title: string;                // The name that the user sees
  description: string;
  path: string;                 // The SKILL.md, on the home's machine
  version: int32;               // One more with each change of the skill that attn keeps
  files: string[];              // The other files, by their path in the folder
}

// A folder among a bot's skills that attn cannot read as a skill.
model BotSkillUnreadable {
  path: string;
  why: string;
}

model BotSkillListResult {
  skills: BotSkill[]; // By name
  unreadable?: BotSkillUnreadable[];
}

model BotSkillRevertResult {
  skill: string;
  version: int32;               // The version that the revert made
  removed: boolean;             // Whether the skill is gone now
}

// What a skill of a bot holds now.
model BotSkillShown {
  skill: string;                // The folder's name
  title: string;                // The name that the user sees
  description: string;
  steps: string;
  version: int32;               // One more with each change of the skill that attn keeps
  files: BotSkillFile[];        // The other files, by path
}

model BotSkillFile {
  path: string;                 // In the skill's folder
  full_path: string;            // On the home's machine
  size: int32;
  text?: string;                // Absent when the file is not text, or too long to show
}

// The skills of a bot, in answer to bot_skills_get.
model BotSkillsMessage {
  event: "bot_skills";
  bot: string;
  skills: BotSkillShown[];      // By title
}

model BotSkillChange {
  skill: string;
  version: int32;
  saved_at: string;
  newest: boolean;              // Whether the skill has not changed since
  reverted: boolean;            // Whether the next change took this one back
  removed: boolean;             // Whether the skill is gone now
  files: BotSkillFileChange[];  // By path, SKILL.md first
}

model BotSkillFileChange {
  path: string;
  before?: string;              // Absent when the file was not there, was not text or is too long to show
  after?: string;               // Absent when the file is gone, is not text or is too long to show
}

// One change of a skill, in answer to bot_skill_change_get.
model BotSkillChangeMessage {
  event: "bot_skill_change";
  bot: string;
  skill: string;
  version: int32;
  change?: BotSkillChange;      // Absent when attn does not keep the versions that show it
}

// The user's words in a bot's chat.
model BotQuote {
  words: string;
  at: string;                   // When the user wrote them
}

// A fact that a bot remembers, or did until it was removed.
model BotFact {
  fact: int32;                  // Its number in the bot's memory, the same through every change
  versions: BotFactVersion[];   // What it says now, then what it said before each change, newest first
}

model BotFactVersion {
  version: int32;               // One more with each change of the fact
  text: string;
  quote?: BotQuote;             // The words that it rests on; absent when the user wrote the fact itself
  doubt?: BotQuote;             // Later words that may make it wrong
  removed: boolean;             // Whether this change removed the fact
  restored_from?: int32;        // Set on a revert: the version that it brought back, 0 for none before version 1
  saved_at: string;
}

model BotMemoryListResult {
  facts: BotFact[];             // By number
  removed?: BotFact[];          // The facts that were removed, by number
}

model BotMemorySearchResult {
  facts: string[];              // One line for each, as the bot reads them, the best match first
  matched: int32;               // How many facts have one of the words
}

model BotMemoryChangeResult {
  fact: int32;
  version: int32;               // The fact's newest version
  text: string;
  removed: boolean;             // Whether the fact is gone now
  similar?: string[];           // Older facts that share words with a new one, when the bot does not see all of them
}

// All that a bot remembers, in answer to bot_memory_get.
model BotMemoryMessage {
  event: "bot_memory";
  bot: string;
  facts: BotFact[];             // By number, the removed ones too
}

enum BotText {
  instructions,
  description,
}

// One change of a bot's description or instructions, by the bot or the user.
model BotVersion {
  what: BotText;
  version: int32;
  title: string;                // What the change did, such as "Updated instructions"
  text: string;                 // The whole text after the change
  restored_from?: int32;        // Set on a revert: the version whose text it brought back, 0 for the empty text before version 1
  saved_at: string;
}

// The kept versions of a bot's texts, in answer to bot_versions_get.
model BotVersionsMessage {
  event: "bot_versions";
  bot: string;
  versions: BotVersion[];       // The instructions, then the description, newest first
}

// The exchange that bot_exchanges_get names, and those that the same bot began in the same turn when they want an answer.
model BotExchangesMessage {
  event: "bot_exchanges";
  exchange: string;
  exchanges: BotExchange[];     // Oldest first; empty when the profile has no such exchange
}

// The messages between two bots that answer or follow each other.
model BotExchange {
  id: string;                   // The id of its first message
  from: string;                 // The id of the bot that wrote first
  from_name: string;            // Its name then, kept when the bot is removed
  to: string;                   // The id of the other bot
  to_name: string;
  group?: string;               // The first of the exchanges that a bot began in one turn with several bots, the same in each of them
  messages: BotExchangeMessage[]; // Oldest first
  ask?: string;                 // The open ask that the other bot put to the user in a turn that got a message of this exchange
}

model BotExchangeMessage {
  id: string;
  from: string;                 // The id of the bot that wrote it
  text: string;
  answer_wanted: boolean;
  sent_at: string;
  error?: string;               // Why the reader could not start for it; absent once it has read it
}

// The seeds of the plot that garden_plot_get names, without their bodies.
model GardenPlotReadMessage {
  event: "garden_plot_read";
  seed_id: string;
  seeds: Seed[];                // In the garden's order, the named seed among them. Empty when the profile has no such seed
  answers?: SeedAnswer[];       // What the agents of these seeds asked and were answered, oldest first
  results?: SeedResult[];       // One for each closed seed
}

// Who reads what came of a closed seed, and whether it has said something in its chat since.
model SeedResult {
  seed_id: string;
  reader?: SessionID;           // The agent that started the seed's agent. Absent when none did, or when the seed's agent had closed before the seed was withered
  told_at?: string;             // When the first run ended that shows a message it sent after it read all that the seed and its agent told it
}

// An answered ask about a seed, as one line each.
model SeedAnswer {
  seed_id: string;
  question: string;             // The question's text, or the ask's subject when it holds none or several
  answer: string;
  answered_by?: string;         // Who answered in its own name; absent when the user did
  reason?: string;              // Why it answered so
  answered_at: string;
}

// The ask that ask_get names, open or answered.
model AskReadMessage {
  event: "ask_read";
  ask_id: string;
  ask?: Ask;                    // Absent when the profile has no such ask, as after its withdrawal
}

model BotMsgResult {
  id: string; // The new message's id
}

model BotRemoveResult {
  bot: string; // The removed bot's id
}

// The automations automation_states_get asked for.
model AutomationStatesMessage {
  event: "automation_states";
  profile_id: ProfileID;
  definition_ids?: safeint[];   // The ids asked for; one with no state is gone. Absent: these are all of them
  automations: AutomationState[]; // By id
}

model AutomationState {
  id: safeint;
  name: string;
  enabled: boolean;
  removed: boolean;
  bot?: string;                 // The bot it runs as; such an automation is a routine
  when: string;                 // The trigger in words
  cron?: string;
  at?: string;                  // One local date and time in time_zone, or on the home's clock without one
  time_zone?: string;           // Absent on a routine that follows the home's clock
  next_run_at?: string;
  prompt: string;               // Empty on an automation that runs a command
  command?: AutomationCommand;  // What it runs in place of an agent
  revision: int32;
  session?: SessionID;          // The routine chat, while it is open
  runs: AutomationStateRun[];   // The newest 10 that started or failed, newest first, with a routine's skipped times between them
}

model AutomationStateRun {
  id: string;
  at: string;                   // When the run was due, or when it was asked for
  state: string;                // skipped: one or more times in a row at which the last run still went on
  outcome?: string;             // How a routine's run ended, once its chat rests and its workers are done
  line?: string;                // The first line of what a routine's run reported, why a run failed, or how often it was skipped
  session?: SessionID;          // The agent that ran it, while its session is open
}

// The kept versions of an automation, in answer to automation_versions_get.
model AutomationVersionsMessage {
  event: "automation_versions";
  definition_id: safeint;
  versions: AutomationVersion[]; // Newest first
}

// One change of what an automation is, or its removal.
model AutomationVersion {
  revision: int32;
  name: string;
  when: string;
  prompt: string;
  removed: boolean;
  saved_at: string;
}

enum RoutineCatchUp {
  latest: "latest",
  skip: "skip",
}

// An automation that runs as a bot.
model Routine {
  id: int32;                    // The automation's id
  bot: string;                  // The bot's id
  name: string;                 // Unique among the bot's routines, compared without case
  cron?: string;
  at?: string;                  // One local date and time in time_zone, or on the home's clock without one
  time_zone?: string;           // Absent follows the home's clock
  when: string;                 // The schedule in words
  next_run_at?: string;
  enabled: boolean;
  catch_up: RoutineCatchUp;
  prompt: string;
  revision: int32;
  removed: boolean;
  session?: SessionID;          // The routine chat, once a run started one
  runs?: RoutineRun[];          // The newest runs that started or failed, newest first, with skipped times between them
}

// What became of a run's report: attn hands it to the bot when the run ends.
enum RoutineReportOutcome { handed_at_end }

model RoutineReportResult {
  outcome: RoutineReportOutcome;
}

enum ReactOutcome { reacted }

model ReactResult {
  outcome: ReactOutcome;
}

enum SayOutcome { sent }

model SayResult {
  outcome: SayOutcome;
}

model RoutineRun {
  id: string;
  at: string;                   // When the run was due, or when it was asked for
  state: string;
  outcome?: string;
  line?: string;
}

model RoutineListResult {
  routines: Routine[]; // By name
}

// The selected profile's bots, pushed whenever one is made, changed or removed.
model BotsUpdatedMessage {
  event: "bots_updated";
  profile_id: ProfileID;
  bots: Bot[];
}

model CrewCharterDocument {
  content: string;
  token: string;
}

@extension("x-on", #{ home: true })
model CrewCharterGetMessage {
  cmd: "crew_charter_get";
  // The profile the request is asked from: the calling session's profile,
  // else this profile, else the connection's selected profile over WebSocket.
  // Member names resolve only inside it.
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
  member: string;
  request_id?: string;
}

model CrewCharterGetResult {
  member: string;
  charter: CrewCharterDocument;
}

model CrewCharterGetResultMessage {
  event: "crew_charter_get_result";
  request_id: string;
  success: boolean;
  error?: string;
  member?: string;
  charter?: CrewCharterDocument;
}

@extension("x-on", #{ home: true })
model CrewCharterSetMessage {
  cmd: "crew_charter_set";
  // The profile the request is asked from: the calling session's profile,
  // else this profile, else the connection's selected profile over WebSocket.
  // Member names resolve only inside it.
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
  member: string;
  content: string;
  expected_token: string;
  request_id?: string;
}

model CrewCharterSetResult {
  member: string;
  conflict: boolean;
  charter: CrewCharterDocument;
}

model CrewCharterSetResultMessage {
  event: "crew_charter_set_result";
  request_id: string;
  success: boolean;
  conflict: boolean;
  error?: string;
  member?: string;
  charter?: CrewCharterDocument;
}

model CrewHandoffSummary {
  filename: string;
  occurred_at: utcDateTime;
}

model CrewHandoffDocument {
  filename: string;
  occurred_at: utcDateTime;
  content: string;
  token: string;
}

@extension("x-on", #{ home: true })
model CrewHandoffsGetMessage {
  cmd: "crew_handoffs_get";
  // The profile the request is asked from: the calling session's profile,
  // else this profile, else the connection's selected profile over WebSocket.
  // Member names resolve only inside it.
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
  member: string;
  request_id?: string;
}

model CrewHandoffsGetResult {
  member: string;
  handoffs: CrewHandoffSummary[];
}

model CrewHandoffsGetResultMessage {
  event: "crew_handoffs_get_result";
  request_id: string;
  success: boolean;
  error?: string;
  member?: string;
  handoffs: CrewHandoffSummary[];
}

@extension("x-on", #{ home: true })
model CrewHandoffGetMessage {
  cmd: "crew_handoff_get";
  // The profile the request is asked from: the calling session's profile,
  // else this profile, else the connection's selected profile over WebSocket.
  // Member names resolve only inside it.
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
  member: string;
  filename: string;
  request_id?: string;
}

model CrewHandoffGetResult {
  member: string;
  handoff: CrewHandoffDocument;
}

model CrewHandoffGetResultMessage {
  event: "crew_handoff_get_result";
  request_id: string;
  success: boolean;
  error?: string;
  member?: string;
  handoff?: CrewHandoffDocument;
}

// Start a member's day: launch a session bound to it, in the member's own cwd,
// with its awareness dirs and its priming. Home-only. A member whose day is
// already live is not started twice — the result names that session instead, so
// the caller focuses it rather than racing the single-holder rule.
@extension("x-on", #{ home: true })
model CrewStartMessage {
  cmd: "crew_start";
  member: string;
  // The harness to launch; the daemon's default agent when absent.
  agent?: string;
  kind?: SessionKind; // The kind of session to launch with agent; absent: terminal
  request_id?: string; // set by the WS frontend to correlate the result event
  // The profile the start is asked from. Absent over WebSocket means the
  // connection's selected profile. A member of another profile is refused.
  profile_id?: ProfileRef;
  // The calling session, for a start asked by an agent; its profile applies as
  // profile_id does.
  source_session_id?: SessionID;
  // Over WebSocket, start the member without showing its session.
  no_focus?: boolean;
}

// CrewStartResultMessage replies to a websocket crew_start, correlated by
// request_id. session_id is the day to focus — the member's, whether this call
// started it or found it already running. The session and its pane reach the UI
// through the normal broadcasts, so the sidebar seeds nothing.
model CrewStartResultMessage {
  event: "crew_start_result";
  request_id: string;
  success: boolean;
  error?: string;
  // The start succeeded, but showing its session failed.
  show_error?: string;
  member?: string;
  session_id?: SessionID;
  profile_id?: ProfileID;
  already_in_session?: boolean;
  // Present when the start found a stale binding, released it, and started this
  // fresh day. The caller names the repair instead of silently focusing a
  // replacement for a process that had already exited.
  released_session_id?: SessionID;
}

model CrewStartResult {
  member: string;
  name: string;
  session_id: SessionID;
  profile_id: ProfileID;
  // True when the member was already in session and session_id is the day that was
  // already running — nothing was launched.
  already_in_session: boolean;
  // The dead day whose stale binding this start released before launching the
  // returned session. Absent when there was no stale binding.
  released_session_id?: SessionID;
}

// Rename a crew member. Its key, letters and mail stay; the bound session's
// label follows the new name. A home in the Notebook moves to a folder named
// after the new name: now when the member is between sessions, at its next session when it
// is in session and working from that home.
@extension("x-on", #{ home: true })
model CrewRenameMessage {
  cmd: "crew_rename";
  member: string;
  name: string;
  request_id?: string;
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
}

model CrewRenameResult {
  member: string;
  name: string;
  previous_name: string;
  // The session whose label changed, when the member is in session.
  session_id?: SessionID;
  // The member's new home, when the rename moved its folder in the Notebook.
  home_dir?: string;
  // Set when the member is in session and works from its home in the Notebook:
  // the folder takes the new name at the member's next session.
  home_moves_at_start?: boolean;
}


model CrewMoveHomeResult {
  member: CrewMember;
  previous_home: string;
}

model CrewRenameResultMessage {
  event: "crew_rename_result";
  request_id: string;
  success: boolean;
  error?: string;
  result?: CrewRenameResult;
}




model CrewRetireResult {
  member: CrewMember;
  already_retired: boolean;
  released_seeds: string[];
  removed_watches: int32;
  closed_asks: string[];
  // Mail that arrived before retirement and waits for a restore.
  unread: int32;
  // The close request sent to the member's live session, when it was in session.
  close?: CrewCloseResult;
}


model CrewRestoreResult {
  member: CrewMember;
  already_active: boolean;
}

// Ask a member in session to close it. This is consented closure:
// the daemon delivers a user-originated request telling the member to write its
// handoff and file it with `attn handoff`; it does not kill the member.
// Home-only. A member between sessions is a named no-op rather than a silent success.
@extension("x-on", #{ home: true })
model CrewCloseMessage {
  cmd: "crew_close";
  // The profile the request is asked from: the calling session's profile,
  // else this profile, else the connection's selected profile over WebSocket.
  // Member names resolve only inside it.
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
  member: string;
  request_id?: string; // set by the WS frontend to correlate the result event
}

// CrewCloseResultMessage replies to a websocket crew_close. The request may be
// queued when the member cannot take input immediately; the durable message
// rail retries it on the target's next state change.
model CrewCloseResultMessage {
  event: "crew_close_result";
  request_id: string;
  success: boolean;
  error?: string;
  member?: string;
  session_id?: SessionID;
  already_closed?: boolean;
  delivery_status?: AgentMsgStatus;
  detail?: string;
}

model CrewCloseResult {
  member: string;
  name: string;
  // Absent when the member was already between sessions and no request was sent.
  session_id?: SessionID;
  already_closed: boolean;
  // Absent on the already-closed no-op.
  delivery_status?: AgentMsgStatus;
  detail: string;
}

// Apply a member's saved launch settings and charter to its running
// session. On the same harness the session reloads in place and keeps its
// conversation. On a different harness the member is asked to file its letter;
// that letter ends the session and starts the next one on the saved harness.
// The caller may be the member itself, an agent above it in the delegation
// chain, the profile's chief, or the app. A member between sessions is a named no-op:
// its next session uses the saved settings.
@extension("x-on", #{ home: true })
model CrewApplyMessage {
  cmd: "crew_apply";
  // The profile the request is asked from: the calling session's profile,
  // else this profile, else the connection's selected profile over WebSocket.
  // Member names resolve only inside it.
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
  member: string;
  request_id?: string; // set by the WS frontend to correlate the result event
}

// How a member's running session takes its saved settings.
enum CrewApplyOutcome {
  // Reloaded in place on the same harness, conversation kept.
  reloaded,
  // Asked to file its letter so its next session starts on the saved harness.
  letter_requested,
  // Between sessions: nothing runs, and the next session uses the saved settings.
  between_sessions,
}

model CrewApplyResult {
  member: string;
  name: string;
  outcome: CrewApplyOutcome;
  // The running session the settings were applied to. Absent between sessions.
  session_id?: SessionID;
  // How the letter request reached the session, for `letter_requested`.
  delivery_status?: AgentMsgStatus;
  detail: string;
}

model CrewApplyResultMessage {
  event: "crew_apply_result";
  request_id: string;
  success: boolean;
  error?: string;
  result?: CrewApplyResult;
}

enum OnboardingAction { show, done, again }
enum OnboardingPath { full, tour }

model OnboardingResult {
  chief: string;
  configured: boolean;
  // Absent once onboarding is done.
  pending?: OnboardingPath;
}

// Record where a member's sessions launch and which directories its charter is
// about. Registry state, not prose: the home's markdown is never rewritten, and
// an omitted field is left as it was.
@extension("x-on", #{ home: true })
model CrewSetMessage {
  launch_desktop?: string; // own, an empty slot, or a desktop ref of the item's profile
  cmd: "crew_set";
  // The profile the request is asked from: the calling session's profile,
  // else this profile, else the connection's selected profile over WebSocket.
  // Member names resolve only inside it.
  profile_id?: ProfileRef;
  source_session_id?: SessionID;
  member: string;
  cwd?: string;
  // The harness the member's days run on. A member always has one, so an
  // empty string is refused.
  agent?: string;
  // The kind of session the member's days run in. Absent with agent: terminal; absent alone: unchanged.
  kind?: SessionKind;
  // The model the member's days run on. An empty string clears it back to the
  // configured harness default, then the crew fallback.
  `model`?: string;
  effort?: string;
  expected_revision?: safeint;
  request_id?: string;
  awareness_dirs?: string[];
  // One emoji or the name of one of the app's built-in icons. An empty string
  // restores the default crew mark. Setting it drops the member's drawing.
  icon?: string;
  // An SVG drawing for the member's mark, at most 32 KiB. attn keeps only what
  // draws: no scripts, styles or references outside the drawing.
  icon_svg?: string;

  // The way out. An empty awareness_dirs cannot say "clear it": the field is
  // optional, so an empty list marshals away and reaches the daemon as absent,
  // which is how "leave it alone" is said.
  clear_awareness_dirs?: boolean;
  // The Notebook folder for the Chief's profile, picked while the Chief has
  // no harness yet. The Chief's home moves into its crew folder.
  notebook_root?: string;
  // An existing folder holding the member's CHARTER.md, recorded as its home
  // after the folder was moved or renamed outside attn. The member must be
  // between sessions; outside attn's data folder the folder takes the member's name.
  home?: string;
  launch_desktop_name?: string;
  launch_desktop_setting?: LaunchDesktopSetting;
}


model CrewSetResultMessage {
  event: "crew_set_result";
  request_id: string;
  success: boolean;
  conflict: boolean;
  error?: string;
  member?: CrewMember;
}


model CrewPrimeResult {
  // Absent when this session holds no binding.
  member?: string;
  guidance?: string;
  awareness_dirs: string[];
  priming_bytes: int32;
  v2_enabled?: boolean;
}

// Whether a filed letter started the next session or ended the member's day.
// Only a harness switch asked by `crew_apply` starts the next session.
enum CrewDayClose {
  successor,
  closed,
}

// Where the letter landed, and what became of the day. A filed letter is never
// undone by what follows it: when the successor cannot start, the letter is
// still filed and `successor_error` says why.
model CrewHandoffResult {
  member: string;
  name: string;
  path: string;
  // The member's next session. Absent when no successor started.
  session_id?: SessionID;
  // Why no successor started, when one was due.
  successor_error?: string;
  // What the day did: `successor` started the next session, `closed` ended it.
  // Absent when neither happened, which is what successor_error explains.
  outcome?: CrewDayClose;
}

// The roster, pushed on initial_state and whenever a member is registered,
// started, or released. Every member is here, in session or not: the sidebar shows
// a member between sessions one action from starting, so it cannot ask per member.
model CrewUpdatedMessage {
  event: "crew_updated";
  members: CrewMember[];
}

// What became of a message send. Never a silent drop: a safely placed doorbell
// is `notified`, one still waiting in the durable inbox is `queued`, and one the
// inbound guard turned away is `refused` with the reason.
enum AgentMsgStatus {
  notified,
  queued,
  refused,
  steered,
  interrupted,
}

// How a peer message reaches a working recipient when it does not wait for the turn to end.
enum PeerTurn {
  steer,
  interrupt,
}

model AgentMsgResult {
  message_id: string;
  target_session_id: SessionID;
  status: AgentMsgStatus;
  detail: string;
  as_user?: boolean;
}

enum AgentMessageState {
  queued,
  notified,
  read,
}

// The durable peer message returned to its authorized sender or recipient.
model AgentPeerMessage {
  message_id: string;
  sender: ActorView;
  // What the recipient passes to attn agent msg to answer the sender. Omitted
  // when the sender is not an addressable party (for example, an external client).
  reply_to?: string;
  target_session_id: string;
  content: string;
  state: AgentMessageState;
  created_at: string;
  notified_at?: string;
  read_at?: string;
  // The way the sender asked for it; unset when it was sent without one, or lost it to wait for the turn to end.
  turn?: PeerTurn;
  // The running turn took it this way; unset when it waited for the turn to end or started the next turn.
  delivered_as?: PeerTurn;
  // Sent with --as-user: delivered as the user's words, without the sender's name.
  as_user?: boolean;
}

// One durable notification consumed by a bounded inbox read. Content is the
// peer body or the daemon-authored action text for another mailbox kind.
model AgentInboxItem {
  address: string;
  attachments?: Attachment[];
  // For a quick capture, the title of the module whose screen the user sent it from.
  module?: string;
  item_id: string;
  kind: string;
  source_id?: string;
  hint?: string;
  content: string;
  sender?: ActorView;
  reply_to?: string;
  created_at: string;
  notified_at: string;
  read_at: string;
}

model AgentInboxBatchResult {
  items: AgentInboxItem[];
  remaining: int32;
  // True when the reader is in a run a notification started and quiet
  // notifications apply: when that run stops the agent does not enter the
  // user's queue unless it opens its turn.
  quiet_notifications?: boolean;
  // True when the reader is in a run a notification started, its stop still
  // opens a turn, and phone access is on: that stop does not notify the phone
  // unless the agent opens its turn.
  phone_stays_silent?: boolean;
  // agent inbox <id>: the item or peer message that id names, in place of items.
  item?: AgentInboxItem;
  message?: AgentPeerMessage;
  // The text the CLI prints, when it asks for it.
  text?: string;
}

// agent list: every session on this daemon, as the CLI's --json prints them.
model AgentListResult {
  agents: AgentListRow[];
}

model AgentListRow {
  id: string;
  label: string;
  agent: string;
  profile: string;
  directory: string;
  state: string;
  turn_owed: boolean;
  member: string;
  member_key?: string;
  tended_seeds: TendedSeed[]; // every seed the session holds; empty when it holds none
}


model EvidenceExcerpt {
  turn_id: string;
  author: string;
  quote: string;
  timestamp?: string;
}

model SessionInstructionsResult {
  answer: string;
  evidence: EvidenceExcerpt[];
  session_id: SessionID;
  transcript_path: SavedPath;
  transcript_fingerprint: string;
  `model`: string;
  reasoning_effort: string;
}

// Stable transcript contract. Provider-specific JSONL records never cross the
// daemon boundary; new runtimes normalize into these existing event kinds.
model SessionTranscriptEvent {
  cursor: string;
  timestamp?: string;
  kind: string; // "user" | "assistant" | "thinking" | "tool_call" | "tool_result" | "error" | "compaction" | "card" | "attn"
                // "card" is a chat card's text line, "attn" is what attn handed a chat's agent.
                // "thinking" is the agent's own reasoning (Claude thinking blocks,
                // Codex agent_reasoning), not text the user was shown.
  role?: string;
  text?: string;
  tool_name?: string;
  tool_call_id?: string;
  is_error?: boolean;
}

model SessionTranscriptResult {
  session_id: SessionID;
  events: SessionTranscriptEvent[];
  next_cursor: string;
  at_end: boolean;
  before_cursor?: string;
  at_start?: boolean;
}

// A session as the ledger holds it. Distinct from Session, which is the live
// broadcast shape: this one outlives the runtime and carries how it ended.
model SessionLedgerEntry {
  // Set on a crew member's sessions. The ledger shows a member as one row:
  // its latest session, plus any of its sessions still running.
  member_key?: string;
  member_name?: string;
  host?: string;
  priority?: boolean;
  turn_snoozed_until?: string;
  id: SessionID;
  conversation_pinned_at?: string;
  label: string;
  agent: string;
  kind: SessionKind;
  directory: SavedPath;
  // The profile the session belongs to; a closed row keeps the profile it
  // closed in, even after that profile is deleted.
  profile_id: ProfileID;
  profile_name: string;
  profile_deleted?: boolean;
  branch?: string;
  is_worktree?: boolean;
  main_repo?: string;
  // Empty on rows written before the daemon started recording the repository.
  repository?: string;
  // The state the session held when it closed, or its live state.
  state: SessionState;
  last_seen: string;
  // Absent while the session is live. Its presence is what makes the row closed.
  closed_at?: string;
  // "user", or the id of the session that closed this one.
  closed_by?: string;
  // Only agent closes carry one; the user never types a reason.
  close_reason?: string;
  // Absent when the agent reported none. Priced at the current settings, as Session.usage is.
  usage?: SessionUsage;
  // True on a live shared Codex row that no terminal tile shows, as Session.hidden.
  hidden?: boolean;
  // The seed that a bot's worker was started for. Set in resolve_sessions_result, and absent for
  // every other session.
  worker_seed?: string;
}

// Counted over the scope and date window alone, so choosing a repository never
// empties the profile choices, or the other way round.
model SessionLedgerFacet {
  value: string;
  count: int32;
}

model SessionLedgerProfileFacet {
  profile_id: ProfileID;
  name: string;
  deleted?: boolean;
  count: int32;
}

model SessionLedgerFacets {
  repositories: SessionLedgerFacet[];
  profiles: SessionLedgerProfileFacet[];
}

model SessionListResult {
  entries: SessionLedgerEntry[];
  // Rows matching the query that this page left out, all of them older than
  // the last entry. Zero means the page reached the end.
  omitted: int32;
  // The id to pass back as `before` for the next page. Absent when nothing is omitted.
  next_before?: string;
  // Absent on a page fetched with `before`: the choices belong to the query.
  facets?: SessionLedgerFacets;
  // Present when the request asked for it. Closed rows only; a live row is
  // never reopenable and the surface renders it without a verdict.
  reopen?: SessionReopenEntry[];
  // session list --tree: every live session, and each closed agent with an open wait,
  // nested under its dispatcher, one group per profile. Entries is empty then.
  tree?: SessionTreeProfile[];
}

// A part of a text, counted in characters. The end is not in it.
model TextMark {
  start: int32;
  end: int32;
}

// What the user or the agent said in a conversation. who is "user", "agent", or "final" for the last message of a run.
model SaidMessage {
  cursor: string;
  at: string;
  who: string;
  text: string;
  // The words of the search.
  marks: TextMark[];
}

model SaidConversation {
  session: SessionLedgerEntry;
  // How many of its messages match.
  matches: int32;
  // The best of them. The app gets its whole text, and an agent or a terminal the part that holds
  // the most words of the search.
  best: SaidMessage;
  // How the best message starts, which that part can leave out. It tells a brief or an
  // answer to an ask from the user's own words.
  opening: string;
}

model SessionSearchResult {
  conversations: SaidConversation[];
  total_conversations: int32;
  total_messages: int32;
  // False when no message has every word, so these have the most.
  has_every_word: boolean;
}

model SessionTreeProfile {
  profile_id: ProfileID;
  profile_name: string;
  rows: SessionTreeRow[];
}

// One row of the tree, in the order it prints. prefix draws the branches above
// the row; label carries why a row is a root or a shell split.
model SessionTreeRow {
  prefix: string;
  session_id: SessionID;
  label: string;
  agent: string;
  state: string;
  turn: string;
  seed?: string;
}

// One outcome per session session snooze or unsnooze named, in order.
model SessionSnoozeResult {
  outcomes: SessionSnoozeOutcome[];
}

model SessionSnoozeOutcome {
  session_id: SessionID;
  until?: string;
  error?: string;
}

model SessionReopenEntry {
  session_id: SessionID;
  reopen: SessionReopen;
}

model SessionShowResult {
  entry: SessionLedgerEntry;
  // Absent only when the daemon could not read the session's saved execution.
  reopen?: SessionReopen;
}

model SessionWaitEntry {
  id: SessionID;
  label?: string;
  // SessionState value, or "closed" when the session ended.
  state: string;
  closed: boolean;
  open_ask: boolean;
  changed: boolean;
}

model SessionWaitResult {
  entries: SessionWaitEntry[];
  timed_out: boolean;
}

// `reopen` resumes the saved conversation where it ran; the worktree actions
// restore its checkout before resuming that conversation.
enum SessionReopenAction {
  reopen,
  recreate_worktree_and_reopen,
  fetch_recreate_and_reopen,
}

// Whether a session in the ledger can be brought back, and what it would take.
model SessionReopen {
  reopenable: boolean;
  // Always present when reopenable is false.
  reason?: string;
  // True when its conversation is deleted, so that nothing ever brings it back.
  conversation_gone?: boolean;
  // Offered actions, best first. Empty means nothing here brings it back.
  actions: SessionReopenAction[];
  warning?: string;
  // present | missing | unavailable | unknown
  directory_state: string;
  // local | remote_only | gone | merged | unknown
  branch_state?: string;
  // The recorded profile, on its last desktop or the current desktop.
  profile_id: ProfileID;
  // True when the recorded profile was deleted, so reopening needs an
  // explicit destination profile.
  profile_deleted: boolean;
}

model SessionReopenResult {
  session_id: SessionID;
  profile_id: ProfileID;
  directory: string;
  action: SessionReopenAction;
  // The session was already running; nothing was reopened.
  already_running?: boolean;
  worktree_created?: string;
}

model DelegateResult {
  seed_id: string;
  session_id: SessionID;
  profile_id?: ProfileID;
  directory: string;
  branch?: string;
  checkout: string; // reused | created
  worktree_created?: boolean; // Compatibility for internal UI projections.
  role?: string;
  agent: string;
  `model`: string;
  effort: string;
  predecessor_session_id?: SessionID;
  // Where the delegated agent sits when placement is reported.
  desktop_id?: string;
  pane_id?: string;
  // When the harness first reported a turn (hook, transcript or plugin driver).
  // Absent when the delegation completed without that: the first turn is unconfirmed.
  first_turn_at?: string;
  // Why the first turn is unconfirmed: the wait hit its limit. Names the limit
  // and where to look. Absent when first_turn_at is set.
  first_turn_unconfirmed?: string;
  repository?: RepositoryPlacement; // Where repo resolved
  routing?: DelegationRoute; // Where the delegation's routing sent it, and why
}

// The machine a delegation's routing chose and why, such as "auto: 2 agents on 16 cores. oma is strained: 1.1 GB
// memory available".
model DelegationRoute {
  routing: string; // here, auto, a machine or a group, as the walk found it
  from: DelegationRouteSource;
  machine: string; // The machine's name
  reason: string;
}

enum DelegationRouteSource {
  call,    // the call's host
  chain,   // a session in the caller's chain of dispatchers, or the caller itself
  setting, // delegation.routing
}

model DelegationFailure {
  code: string;
  message: string;
}

enum DelegationOperationState {
  accepted,
  preparing,
  completed,
  failed,
}

model DelegationOperation {
  operation_id: string;
  request_id: string;
  state: DelegationOperationState;
  progress: string;
  session_id: SessionID;
  seed_id?: string;
  directory?: SavedPath;
  branch?: string;
  worktree_path?: string;
  off_desktop?: boolean; // The agent is a bot's worker and sits on no desktop.
  result?: DelegateResult;
  failure?: DelegationFailure;
  // Historical operation fields remain readable after the protocol upgrade.
  error?: string;
  created_at: string;
  updated_at: string;
}

model DelegateResultMessage {
  event: "delegate_result";
  request_id?: string;
  success: boolean;
  error?: string;
  result?: DelegateResult;
}

model DelegationOperationMessage {
  event: "delegation_operation";
  success: boolean;
  error?: string;
  operation?: DelegationOperation;
}

// One notebook note as surfaced by notebook_backlinks (metadata only, no body).
model NotebookEntry {
  path: string;
  type?: string;
  title?: string;
  summary?: string;
  updated?: string;
  size: int32;
}

// One durable task-runner record, surfaced read-only for the task status panel.
// kind and state are plain strings (the runner persists them as self-describing
// strings, never Go/TypeSpec enums). The runner's internal Meta bag (transcript
// filesystem paths and other kind-specific inputs) is deliberately omitted — it
// carries internal inputs that must never reach the user-facing protocol.
model Task {
  id: string;
  kind: string;
  subject: string;
  state: string;
  attempts: int32;
  next_attempt_at: string;
  last_error?: string;
  last_diagnostic?: string;
  created_at: string;
  updated_at: string;
}

model NotebookBacklinksResultMessage {
  event: "notebook_backlinks_result";
  request_id: string;
  success: boolean;
  error?: string;
  entries?: NotebookEntry[];
}

// Result of task_list: the durable runner's records, newest-updated
// first. An empty/absent tasks array means the runner is disabled or has no work.
model TaskListResultMessage {
  event: "task_list_result";
  request_id: string;
  success: boolean;
  error?: string;
  tasks?: Task[];
}

// Result of task_retry. task echoes the record after the retry flip
// (failed/dead -> queued); absent when the runner could not act on the id.
model TaskRetryResultMessage {
  event: "task_retry_result";
  request_id: string;
  success: boolean;
  error?: string;
  task?: Task;
}

// Broadcast (no request_id) when any task lifecycle transition occurs, so an open
// task panel re-lists. Fired from the runner's OnChange callback.
model TasksChangedMessage {
  event: "tasks_changed";
}

// One durable notification in the global feed. read_at is empty while unread and
// an RFC3339 timestamp once read. source_kind/source_id point back at the origin
// (e.g. "task" + the task id) so the detail dialog's Retry can act on it. kind and
// source_kind are plain strings (not enums) to avoid the quicktype identical-enum
// merge that drops a generated export.
// How much a notification wants the user. The panel styles the feed by it, and
// critical additionally earns an ambient surface outside the panel that stays up
// while any critical notification is unread.
enum NotificationSeverity {
  info,
  warning,
  critical,
}

model NotificationAction {
  kind: string;
  label: string;
  target_id: string;
  due_at?: string; // When what the action is about begins; absent when it has no date
}

model Notification {
  id: string;
  kind: string;
  severity: NotificationSeverity;
  title: string;
  body: string;
  detail: string;
  trigger: string;
  impact: string;
  cause: string;
  diagnostic: string;
  actions?: NotificationAction[];
  source_kind: string;
  source_id: string;
  created_at: string;
  read_at: string; // "" while unread
}

// One outbox row: its position and the record JSON exactly as stored and shipped.
model AnalyticsOutboxRow {
  id: safeint;
  record: string;
}

// Result of list_analytics_records. waiting counts every row not yet sent.
model ListAnalyticsRecordsResultMessage {
  event: "list_analytics_records_result";
  request_id: string;
  success: boolean;
  error?: string;
  records?: AnalyticsOutboxRow[];
  waiting: int32;
}

// Result of notification_list: the whole feed, newest-created first, plus the
// current unread count so the client can set its badge authoritatively.
model NotificationListResultMessage {
  event: "notification_list_result";
  request_id: string;
  success: boolean;
  error?: string;
  notifications?: Notification[];
  unread_count: int32;
  // The ambient critical surface's whole input, carried here as well as on the
  // broadcast so a client that just connected renders it from its seeding list
  // without a second read. critical_title names the newest unread critical
  // notification and is absent when the count is zero.
  unread_critical_count: int32;
  critical_title?: string;
}

model SessionListResultMessage {
  event: "session_list_result";
  request_id: string;
  success: boolean;
  error?: string;
  result?: SessionListResult;
}

model ConversationSearchResultMessage {
  event: "conversation_search_result";
  request_id: string;
  success: boolean;
  error?: string;
  result?: SessionSearchResult;
}

model ConversationReadResultMessage {
  event: "conversation_read_result";
  request_id: string;
  success: boolean;
  error?: string;
  // The oldest first. Empty when nothing is saved.
  messages: SaidMessage[];
}

// An absent entry with success false means the daemon never ran that session.
model SessionShowResultMessage {
  event: "session_show_result";
  request_id: string;
  success: boolean;
  error?: string;
  entry?: SessionLedgerEntry;
  // Absent for an open session, and when the daemon could not tell.
  reopen?: SessionReopen;
}

model ResolvedSession {
  ref: string;
  closed: SessionLedgerEntry;
}

// A reference absent from `found` names no closed session of the profile: it names a live one,
// several, or none.
model ResolveSessionsResultMessage {
  event: "resolve_sessions_result";
  request_id: string;
  success: boolean;
  error?: string;
  found: ResolvedSession[];
}

model TerminalReadTextResultMessage {
  event: "terminal_read_text_result";
  request_id: string;
  success: boolean;
  error?: string;
  text?: string;
}

model SessionReopenResultMessage {
  event: "session_reopen_result";
  request_id: string;
  success: boolean;
  error?: string;
  result?: SessionReopenResult;
  // Present when the session refused the action: what it offers instead.
  reopen?: SessionReopen;
}

// session_unregistered says the live session left; this says where it went, so
// an open ledger surface updates in place instead of re-listing.
model SessionClosedMessage {
  event: "session_closed";
  session_ledger_entry: SessionLedgerEntry;
}

// Result of notification_mark_read. unread_count is the post-mark count so the
// caller can update its badge without a re-list.
model NotificationMarkReadResultMessage {
  event: "notification_mark_read_result";
  request_id: string;
  success: boolean;
  error?: string;
  unread_count: int32;
}

// Sent to every client (no request_id) whenever the feed changes — a new
// notification is added or one/all are marked read — and to a client when its
// selected profile changes, so its badge updates and any open panel re-lists.
// The counts are for the client's selected profile.
model NotificationsUpdatedMessage {
  event: "notifications_updated";
  unread_count: int32;
  // The ambient critical surface is driven entirely by these two, so it appears
  // and clears on the broadcast alone — a panel that was never opened is not a
  // reason for the user to miss something critical.
  unread_critical_count: int32;
  critical_title?: string;
}

// ---- Generic filesystem surface results (fs_*) ----

// One child of a listed directory. is_dir distinguishes a subdirectory (which the
// UI expands with another fs_list) from a file (which fs_read opens). size is the
// byte size for a file (0 for a directory). modified is the file mtime (RFC3339).
model FsEntry {
  path: string; // root-relative, slash-separated, e.g. "knowledge/areas/foo.md"
  name: string; // the base name, e.g. "foo.md"
  is_dir: boolean;
  size: int32;
  modified?: string;
}

model FsReadResult {
  path: string;
  content: string;
  hash: string;
}

// Result of fs_write. When conflict is true the write did not apply; current_hash
// is the hash now on disk (empty if the target is gone).
model FsWriteResult {
  path: string;
  hash?: string;
  conflict: boolean;
  current_hash?: string;
}

model FsListResultMessage {
  event: "fs_list_result";
  request_id: string;
  success: boolean;
  error?: string;
  entries?: FsEntry[];
}

model FsReadResultMessage {
  event: "fs_read_result";
  request_id: string;
  success: boolean;
  error?: string;
  result?: FsReadResult;
}

// Result of fs_write (hash-CAS). A conflict is a successful response the UI
// reconciles, carried in result.conflict — not a transport error.
model FsWriteResultMessage {
  event: "fs_write_result";
  request_id: string;
  success: boolean;
  error?: string;
  result?: FsWriteResult;
}

model FsExistsResult {
  path: string;
  exists: boolean;
}

model FsExistsResultMessage {
  event: "fs_exists_result";
  request_id: string;
  success: boolean;
  error?: string;
  result?: FsExistsResult;
}

// One answer per path that could be checked; a path that cannot be, such as one
// outside the root, is left out.
model FsExistsManyResultMessage {
  event: "fs_exists_many_result";
  request_id: string;
  success: boolean;
  error?: string;
  results?: FsExistsResult[];
}

// Result of fs_watch. root is the resolved absolute root on success, so the
// frontend can key its subscription state on the same value fs_changed.root
// carries.
model FsWatchResultMessage {
  event: "fs_watch_result";
  request_id: string;
  success: boolean;
  error?: string;
  root?: string;
}

// Result of fs_unwatch.
model FsUnwatchResultMessage {
  event: "fs_unwatch_result";
  request_id: string;
  success: boolean;
  error?: string;
  root?: string;
}

model GetCommandUsageResultMessage {
  event: "get_command_usage_result";
  request_id: string;
  profile_id: ProfileID;
  success: boolean;
  error?: string;
  entries: CommandUsage[];
}

model RecordCommandUsageResultMessage {
  event: "record_command_usage_result";
  request_id: string;
  success: boolean;
  error?: string;
}

// Result of recent_files. files are absolute paths, best first across every
// machine, holding at most limit files of each machine.
model RecentFilesResultMessage {
  event: "recent_files_result";
  request_id: string;
  success: boolean;
  error?: string;
  files: FileActivity[];
}

// Result of fs_index. root is the resolved absolute root (echoed for
// correlation with the request). files are root-relative slash paths, files
// only (no directories), sorted lexicographically. truncated is true when the
// walk hit the server-side entry cap before finishing.
model FsIndexResultMessage {
  event: "fs_index_result";
  request_id: string;
  success: boolean;
  error?: string;
  root: string;
  files: string[];
  truncated: boolean;
}

// Broadcast when files under the root change. origin is agent|ui|external. Under
// the notebook root this rides the always-on notebook watcher and attn's own
// notebook writes for every changed path regardless of file type. Under any
// other root it fires only while the client holds a subscription via fs_watch:
// a recursive root watch receives every changed path, while a single-file watch
// (path set) receives only events matching that filename (deduplicated when the
// client also holds a recursive watch on root or reads it as its notebook root).
model FsChangedMessage {
  event: "fs_changed";
  paths: string[];
  origin: string;
  root: string; // the resolved absolute root the change happened under
}

// ---- Live document results ----

model LiveDocSplice {
  at: int32; // UTF-8 byte offset in the text the splice before it left
  del?: int32;
  ins?: string;
}

model LiveDocOp {
  id: string;
  base: int32;
  client?: string; // set by the daemon; the order of two inserts at one place
  splices?: LiveDocSplice[];
}

enum LiveDocAuthorKind {
  user,
  refine,
  agent,
  `unknown`,
}

model LiveDocAuthor {
  kind: LiveDocAuthorKind;
  session_id?: string;
  harness?: string;
  name?: string; // the session's name when it wrote
  model_call?: string;
}

model LiveDocEdit {
  id: string;
  author: LiveDocAuthor;
  activity?: string;
  at: string;
  reviewed?: boolean;
}

model LiveDocSpan {
  start: int32;
  end: int32;
  edit: string;
}

// A zero-width mark where an edit removed text, holding that text with its
// own authors.
model LiveDocTombstone {
  at: int32;
  edit: string;
  removed: LiveDocFragment;
}

model LiveDocFragment {
  text: string;
  spans?: LiveDocSpan[]; // text no span covers is the user's
  tombstones?: LiveDocTombstone[];
}

enum LiveDocSuggestionState {
  pending,
  ready,
  failed,
  stale, // an op changed its passage: it can be retried or dismissed, not accepted
}

enum LiveDocSuggestionMode {
  replace,
  `insert-after`, // the alternative goes after the line where the passage ends
}

enum LiveDocRefineAction {
  tighten,
  clarify,
  list,
  diagram,
  ask, // the user's own words, in ask
}

// Proposed text for the passage start..end, which held asked when it was asked
// for. Accepting it applies the chosen alternative as the edit edit, written
// by author and already reviewed.
model LiveDocSuggestion {
  id: string;
  edit: string;
  author: LiveDocAuthor;
  action?: LiveDocRefineAction;
  ask?: string;
  note?: string;
  start: int32;
  end: int32;
  asked: string;
  state: LiveDocSuggestionState;
  alternatives?: string[];
  error?: string; // why a failed suggestion has no alternatives
  mode: LiveDocSuggestionMode;
}

model LiveDocThreadMessage {
  id: string;
  author: LiveDocAuthor;
  text: string;
  created_at: utcDateTime;
  pending?: boolean;
}

model LiveDocThread {
  id: string;
  start: int32;
  end: int32;
  quote: string;
  kind: string; // "comment" | "question"
  resolved?: boolean;
  orphan?: boolean;
  messages: LiveDocThreadMessage[];
}

model LiveDocCollab {
  active: boolean;
  profile_id?: ProfileID;
  collaborators?: LiveDocAuthor[];
  policy?: string; // "suggest_on_yours" | "suggest_all" | "apply_all"
}

model LiveDocument {
  ...LiveDocFragment;
  edits?: Record<LiveDocEdit>;
  suggestions?: LiveDocSuggestion[];
  threads?: LiveDocThread[];
  collab?: LiveDocCollab;
}

enum LiveDocEntryKind {
  splices,
  revert,
  review,
  author,
  suggest,
  dismiss,
  thread_open,
  thread_reply,
  thread_resolve,
  threads_publish,
  collab,
}

model LiveDocEntry {
  rev: int32;
  kind: LiveDocEntryKind;
  `op`?: LiveDocOp;
  edit?: LiveDocEdit;
  edit_id?: string;
  suggestion?: LiveDocSuggestion;
  suggestion_id?: string;
  thread?: LiveDocThread;
  thread_id?: string;
  thread_ids?: string[];
  message_ids?: string[];
  message?: LiveDocThreadMessage;
  resolved?: boolean;
  collab?: LiveDocCollab;
}

// The document as of rev, to the client that opened it (request_id set), or to
// every client after the file moved (path changed, same doc and rev).
model LiveDocSnapshotMessage {
  event: "live_doc_snapshot";
  request_id?: string;
  success: boolean;
  error?: string;
  doc?: string;
  path?: string;
  client?: string; // this open's client id, in ops, entries and the commands it sends
  rev?: int32;
  document?: LiveDocument;
  pending_op_applied?: boolean;
  since_entries?: LiveDocEntry[];
}

// Sent to each client of the document; client names the open it is for.
model LiveDocOpsMessage {
  event: "live_doc_ops";
  doc: string;
  client: string;
  entries: LiveDocEntry[];
}

// A command on a live document did not apply. A client whose op was refused
// reopens the document for a snapshot.
model LiveDocRefusedMessage {
  event: "live_doc_refused";
  doc: string;
  client: string;
  op_id?: string;
  suggestion?: string; // the suggestion a refused live_doc_refine or live_doc_suggestion named
  error: string;
}

model DocBlockCommittedOp {
  rev: int32;
  op_id: string;
  ops_json: string;
}

model DocBlockSnapshotMessage {
  event: "doc_block_snapshot";
  request_id?: string;
  success: boolean;
  error?: string;
  doc?: string;
  path?: string;
  client?: string;
  rev?: int32;
  stamp?: string;
  doc_json?: string;
  sidecar_json?: string;
  raw_fallback?: boolean;
  fallback_reason?: string;
  repaired_ids?: int32;
  sync_conflict?: boolean;
  pending_op_applied?: boolean;
  since_ops?: DocBlockCommittedOp[];
}

model DocBlockOpsMessage {
  event: "doc_block_ops";
  doc: string;
  client: string;
  rev: int32;
  op_id: string;
  stamp: string;
  ops_json: string;
  sidecar_json?: string;
  author?: LiveDocAuthor;
}

model DocBlockRefusedMessage {
  event: "doc_block_refused";
  doc: string;
  client: string;
  op_id?: string;
  error: string;
}

model DocBlockThreadResultMessage {
  event: "doc_block_thread_result";
  request_id: string;
  ok: boolean;
  thread_id?: string;
  sidecar_json?: string;
  error?: string;
}

model DocConvertResultMessage {
  event: "doc_convert_result";
  request_id: string;
  success: boolean;
  path?: string;
  error?: string;
}

model DocCopyToNotebookResultMessage {
  event: "doc_copy_to_notebook_result";
  request_id: string;
  success: boolean;
  notebook_path?: string;
  error?: string;
}

model DocExportMarkdownResultMessage {
  event: "doc_export_markdown_result";
  request_id: string;
  success: boolean;
  markdown?: string;
  error?: string;
}

// Warning for non-critical issues (e.g., gh version too old)
model DaemonWarning {
  code: string;    // e.g., "gh_version_too_old"
  message: string; // Human-readable message
}

model WebSocketEvent {
  event: string;
  // Generic metadata
  cmd?: string;
  protocol_version?: string;

  // Session/PR/repo state payloads
  id?: string;
  pane_id?: string;
  split_id?: string;
  tile_id?: string;
  tile_kind?: string;
  content?: string;
  review?: ReviewBundle;
  runtime_id?: TerminalID;
  session_id?: SessionID;
  session?: Session;
  sessions?: Session[];
  prs?: PR[];
  repos?: RepoState[];
  authors?: AuthorState[];
  worktrees?: Worktree[];
  sweep_entry?: WorktreeSweepEntry;
  kept_conversation_list_result?: KeptConversationListResult;
  kept_conversation_forget_result?: KeptConversationForgetResult;
  model_costs?: ModelCosts;
  worktree_list_result?: WorktreeListResult;
  worktree_sweep_log_result?: WorktreeSweepLogResult;
  request_id?: string;
  plugins?: PluginInfo[];
  plugin_issues?: PluginIssue[];
  operation?: GitOperation;
  session_ledger_entry?: SessionLedgerEntry;
  recent_locations?: RecentLocation[];
  settings?: Record<string>;
  warnings?: DaemonWarning[];

  // Common result fields
  success?: boolean;
  error?: string;
  // Machine-readable failure class, so a client acts on the failure instead of
  // matching English. See the ErrorCode constants in protocol/constants.go.
  error_code?: string;

  // PR/worktree/branch operations
  action?: string;
  path?: string;
  name?: string;
  priority?: int32;

  // Rate limiting
  rate_limit_resource?: string;
  rate_limit_reset_at?: string;

  // Stash operations
  dirty?: boolean;
  conflict?: boolean;
  found?: boolean;
  stash_ref?: string;

  // Diff/git payloads
  directory?: string;
  original?: string;
  modified?: string;
  base_ref?: string;

  // PTY lifecycle
  data?: string;
  seq?: int32;
  probe_id?: string;
  write_duration_us?: safeint;
  scrollback_truncated?: boolean;
  screen_snapshot?: string;
  screen_rows?: int32;
  screen_cols?: int32;
  last_seq?: int32;
  cols?: int32;
  rows?: int32;
  // Pane total in device pixels; see PtyResizedMessage.
  xpixel?: int32;
  ypixel?: int32;
  pid?: int32;
  running?: boolean;
  exit_code?: int32;
  reason?: string;
  signal?: string;

  seeds?: Seed[];
  total?: int32;
}

// Phones

// off: phone access is off and the home holds no connection to Attn Cloud.
enum PhoneLinkState {
  off: "off",
  connecting: "connecting",
  connected: "connected",
}

// Phone push notification level for a pairing default or session override.
enum PhonePushLevel {
  all: "all",
  attention: "attention",
  none: "none",
}

// Active all-phones push notification override for one session.
model SessionPushBell {
  level: PhonePushLevel;
  until?: string;
}

// error: why the last attempt to reach Attn Cloud failed; the link keeps
// retrying. home_id: absent until the home first registered.
model PhoneLink {
  state: PhoneLinkState;
  cloud_url: string;
  error?: string;
  home_id?: string;
}

// A live QR code for pairing a phone with one profile. Its secret works once,
// until expires_at. old_phone_app: since the code was shown, the home refused a
// pairing handshake from a phone app too old for its post-quantum handshake.
model PhonePairingCode {
  profile_id: ProfileID;
  expires_at: string;
  qr: string;
  old_phone_app?: boolean;
}

// One phone's access to one profile. connected: the phone holds a Home Gateway
// conversation right now. old_phone_app: the phone's last handshake since the
// daemon started came from an attn app too old for the post-quantum handshake,
// and the home refused it.
model PhonePairing {
  device_id: string;
  profile_id: ProfileID;
  name: string;
  created_at: string;
  last_seen_at: string;
  connected: boolean;
  old_phone_app?: boolean;
  push_default?: PhonePushLevel;
  push_paused?: boolean;
  push_paused_until?: string;
}

model PhonesGetMessage {
  cmd: "phones_get";
}

// The home's cloud link, live pairing codes and pairings, for every profile.
// Sent in answer to phones_get and whenever one of them changes.
model PhonesUpdatedMessage {
  event: "phones_updated";
  link: PhoneLink;
  pairing_codes: PhonePairingCode[];
  pairings: PhonePairing[];
}

// Shows a new QR code for the profile, replacing its earlier one.
model PhonePairBeginMessage {
  cmd: "phone_pair_begin";
  request_id: string;
  profile_id: ProfileID;
}

model PhonePairBeginResultMessage {
  event: "phone_pair_begin_result";
  request_id: string;
  success: boolean;
  error?: string;
  pairing_code?: PhonePairingCode;
}

// Ends the profile's QR code before it expires, so the Cloud Relay stops admitting it.
// Answers success when the profile has no code.
model PhonePairCancelMessage {
  cmd: "phone_pair_cancel";
  request_id: string;
  profile_id: ProfileID;
}

model PhonePairCancelResultMessage {
  event: "phone_pair_cancel_result";
  request_id: string;
  success: boolean;
  error?: string;
}

// Removes the pairing and disconnects the phone from that profile.
model PhonePairingRevokeMessage {
  cmd: "phone_pairing_revoke";
  request_id: string;
  device_id: string;
  profile_id: ProfileID;
}

model PhonePairingRevokeResultMessage {
  event: "phone_pairing_revoke_result";
  request_id: string;
  success: boolean;
  error?: string;
}

// Updates one phone pairing's default push level and/or pause state.
// Setting paused to false clears paused_until.
model PhonePairingPushPrefsSetMessage {
  cmd: "phone_pairing_push_prefs_set";
  request_id: string;
  device_id: string;
  profile_id: ProfileID;
  default_level?: PhonePushLevel;
  paused?: boolean;
  paused_until?: string;
}

model PhonePairingPushPrefsSetResultMessage {
  event: "phone_pairing_push_prefs_set_result";
  request_id: string;
  success: boolean;
  error?: string;
}

// Sets an all-phones push notification override on one live session.
model SessionPushBellSetMessage {
  cmd: "session_push_bell_set";
  request_id: string;
  session_id: SessionID;
  level: PhonePushLevel;
  until?: string;
}

model SessionPushBellSetResultMessage {
  event: "session_push_bell_set_result";
  request_id: string;
  success: boolean;
  error?: string;
}

// Clears the all-phones push notification override on one live session.
model SessionPushBellClearMessage {
  cmd: "session_push_bell_clear";
  request_id: string;
  session_id: SessionID;
}

model SessionPushBellClearResultMessage {
  event: "session_push_bell_clear_result";
  request_id: string;
  success: boolean;
  error?: string;
}

// Paired senders

enum ClientKind {
  sender,
  mcp,
}

// A program the user allowed, in the app, to send messages as them with attn
// send, or to reach attn over external MCP. It belongs to the profile the app
// showed when the user allowed it, and acts only within that profile.
model PairedSender {
  id: string;
  name: string;
  kind?: ClientKind;
  created_at: string;
  last_used_at?: string;
}

// A program waiting for the user to allow or deny it in the app. The program
// shows the same code, so the user can match the two.
model SenderPairingRequest {
  id: string;
  name: string;
  kind?: ClientKind;
  code: string;
  requested_at: string;
}

// The token is returned once, when the user allows the pairing.
model PairedSenderToken {
  sender: PairedSender;
  token: string;
}

// Asks the user to pair a client. The daemon replies twice on one connection:
// first with sender_pairing, then with paired_sender_token or an error. Closing
// the connection withdraws the request.
@extension("x-on", #{ home: true })
model SenderPairMessage {
  cmd: "sender_pair";
  name: string;
  kind?: ClientKind;
}

// profile_id: the profile whose clients to list; the caller session's profile
// when it runs inside attn, or the only profile.
@extension("x-on", #{ home: true })
model SenderListMessage {
  cmd: "sender_list";
  profile_id?: ProfileRef;
  kind?: ClientKind;
}

// sender: the client's id or name (may be empty when all is true). profile_id
// as in sender_list; the app's selected profile when the app sends it.
@extension("x-on", #{ home: true })
model SenderUnpairMessage {
  cmd: "sender_unpair";
  request_id?: string;
  sender: string;
  profile_id?: ProfileRef;
  kind?: ClientKind;
  all?: boolean;
}

// Lists the live sessions of the paired sender's profile, the ones it can send
// to, unpaged.
@extension("x-on", #{ home: true })
model SenderSessionsMessage {
  cmd: "sender_sessions";
  sender_token: string;
}

// One tool-free model call from a paired sender: the caller's instructions
// and input, answered by a harness's model. What the call leaves out comes
// from model_calls.agent and model_calls.model. The daemon answers when the
// model does, or when limit_ms passes; closing the connection ends the call.
@extension("x-on", #{ home: true })
model SenderModelCallMessage {
  cmd: "sender_model_call";
  sender_token: string;
  // A short label for the call, such as dictation-refine.
  purpose: string;
  system: string;
  input: string;
  // How long the caller waits, counted from the call's arrival.
  limit_ms: safeint;
  // Absent: model_calls.agent.
  harness?: string;
  // At most one of tier and model; both absent: model_calls.model.
  tier?: ModelTier;
  `model`?: string;
}

// The answer to a sender_model_call: text and model_ms when the model
// answered, error when the call ran and failed, and limit_ms too when it
// passed its limit. model_ms is absent when the harness does not report it.
model SenderModelCallResult {
  harness: string;
  `model`: string;
  text?: string;
  model_ms?: safeint;
  error?: string;
  limit_ms?: safeint;
}

// Lists the model calls attn made for the profile, newest first, for as long
// as attn keeps them. profile_id as in sender_list. sender: only the calls of
// the paired sender with this name. task: only the calls of this task.
@extension("x-on", #{ home: true })
// window_ms lists every call of that last stretch; without it, the newest
// ModelCallLogNewest calls.
model ModelCallLogMessage {
  cmd: "model_call_log";
  profile_id?: ProfileRef;
  sender?: string;
  task?: string;
  window_ms?: safeint;
}

// How a model call ended: the model answered, the call ran and failed, it
// passed limit_ms, or its caller stopped it.
enum ModelCallOutcome { answered, failed, limit, stopped }

// Where a model call's cost_usd comes from: the harness reported it, attn
// priced the tokens, or neither could, so cost_usd is absent.
enum ModelCallUsdSource { reported, priced, unpriced }

// One model call's facts. attn keeps no instructions, input or answer.
model ModelCall {
  // When the call arrived.
  at: string;
  // Who made the call: classifier, session-title, session-activity,
  // attention-supervisor, session-instructions, editor-refine or
  // paired-sender.
  task: string;
  // The paired sender and its purpose; paired-sender calls only.
  sender?: string;
  purpose?: string;
  // The session the call was about.
  session_id?: SessionID;
  harness: string;
  `model`: string;
  // From the call's arrival to its end.
  took_ms: safeint;
  // The model's own time; absent when the harness did not report it.
  model_ms?: safeint;
  tokens_in: safeint;
  tokens_out: safeint;
  cost_usd?: float64;
  usd_source: ModelCallUsdSource;
  outcome: ModelCallOutcome;
}

// An outpost tells the home about a model call it made, so the home's model
// call log holds it. id names the report: the home keeps a call once however
// often its report arrives.
@extension("x-on", #{ home: true })
model ModelCallReportMessage {
  cmd: "model_call_report";
  id: string;
  profile_id: ProfileID;
  call: ModelCall;
}

// Which check of the attention supervisor sent a notice.
enum SupervisorNoticeKind { wait_check, finished_check, delegate_check }

// The verdict that sent a supervisor notice.
model SupervisorNotice {
  kind: SupervisorNoticeKind;
  checkpoint: string;
  // The verdict's time, as its attention_verdict record has it.
  verdict_at: string;
  // The agent the verdict was about: the one the notice went to, or the
  // delegate for a dispatcher's notice.
  about: SessionID;
}

// A run a supervisor notice started, as the home keeps it.
model NoticeRun {
  ended_at: string;
  session_id: SessionID;
  // Absent when the run's usage is not known.
  tokens_in?: safeint;
  tokens_out?: safeint;
  // Absent when the run's usage is not known or attn cannot price its model.
  usd?: float64;
}

// An outpost tells the home about a run a supervisor notice started there.
// id names the report: the home keeps a run once however often its report
// arrives.
@extension("x-on", #{ home: true })
model NoticeRunReportMessage {
  cmd: "notice_run_report";
  id: string;
  profile_id: ProfileID;
  run: NoticeRun;
}

// What attn's model calls and the runs supervisor notices started cost over
// the last days days, 1 to 30, for the profile. profile_id as in
// sender_list; the app's client asks for its own profile.
@extension("x-on", #{ home: true })
model ModelCostsMessage {
  cmd: "model_costs";
  profile_id?: ProfileRef;
  days: int32;
  request_id?: string;
}

// One task's model calls over the stretch. A paired sender's calls make one
// row for each purpose.
model TaskCost {
  task: string;
  // paired-sender rows only.
  purpose?: string;
  calls: safeint;
  tokens_in: safeint;
  tokens_out: safeint;
  // The sum of the calls attn has a cost for.
  cost_usd: float64;
  // Some calls have no price, so they cost more than cost_usd.
  has_unpriced_usage: boolean;
}

// The runs supervisor notices started over the stretch.
model NoticeRunCost {
  runs: safeint;
  // The sessions the runs ran in.
  agents: safeint;
  // The runs whose usage is known.
  tokens_in: safeint;
  tokens_out: safeint;
  cost_usd: float64;
  // Some runs have no known cost, so they cost more than cost_usd.
  has_unpriced_usage: boolean;
}

model ModelCosts {
  days: int32;
  // Costliest first.
  tasks: TaskCost[];
  // Absent while attention_supervisor is off.
  notice_runs?: NoticeRunCost;
}

model ModelCostsResultEvent {
  event: "model_costs_result";
  request_id?: string;
  success: boolean;
  error?: string;
  model_costs?: ModelCosts;
}

model SenderSession {
  id: SessionID;
  label: string;
  agent: string;
  state: SessionState;
  // The outpost the session runs on; absent for a session on this machine.
  host?: string;
  // The outpost's name as attn shows it; absent with host.
  host_label?: string;
  // When the user last focused the session's terminal in attn; absent when
  // never.
  last_focused_at?: string;
}

model SenderUnpairResultMessage {
  event: "sender_unpair_result";
  request_id: string;
  success: boolean;
  error?: string;
}

model SendersGetMessage {
  cmd: "senders_get";
}

// The pairing request waiting for the user, if any (attn asks about one
// program at a time), and the client's profile's paired senders. Sent in
// answer to senders_get and whenever either changes.
model SendersUpdatedMessage {
  event: "senders_updated";
  request?: SenderPairingRequest;
  senders: PairedSender[];
  mcp_url?: string;
}

// The authenticated app only.
model SenderPairDecideMessage {
  cmd: "sender_pair_decide";
  request_id: string;
  pairing_id: string;
  allow: boolean;
  expected_profile_id?: ProfileID;
}

model SenderPairDecideResultMessage {
  event: "sender_pair_decide_result";
  request_id: string;
  success: boolean;
  error?: string;
}

alias DaemonEvent =
  InitialStateMessage
  | SessionRegisteredMessage
  | SessionUnregisteredMessage
  | SessionCloseResultMessage
  | SessionStateChangedMessage
  | SessionsUpdatedMessage
  | QueueOrderUpdatedMessage
  | ProfileActionResultMessage
  | HomeMoveResultMessage
  | HomeMoveProgressMessage
  | HomePathsResultMessage
  | HomePathSetResultMessage
  | HomeFixResultMessage
  | ProfilesChangedMessage
  | ProfileArrangementChangedMessage
  | DesktopTileContentMessage
  | LaunchDesktopResultMessage
  | RenameResultMessage
  | SessionContextWindowCapResultMessage
  | GardenSeedsUpdatedMessage
  | GardenSeedsChangedMessage
  | GardenBedsUpdatedMessage
  | GardenBedSaveResultMessage
  | GardenBedDeleteResultMessage
  | GardenSeedsPageResultMessage
  | GardenSearchResultMessage
  | GardenSeedsLookupResultMessage
  | SeedBedSetResultMessage
  | SeedWaitEndResultMessage
  | SeedResumeResultMessage
  | SeedSendToChiefResultMessage
  | SeedDocumentGetResultMessage
  | SeedFileTransferResultMessage
  | SeedAuthorizationResultMessage
  | SeedTransitionResultMessage
  | SeedNoteResultMessage
  | SeedCheckResultMessage
  | CrewUpdatedMessage
  | CrewCharterGetResultMessage
  | CrewCharterSetResultMessage
  | CrewHandoffsGetResultMessage
  | CrewHandoffGetResultMessage
  | CrewStartResultMessage
  | CrewCloseResultMessage
  | CrewApplyResultMessage
  | CrewSetResultMessage
  | CrewRenameResultMessage
  | OpenSeedResultMessage
  | PRsUpdatedMessage
  | ReposUpdatedMessage
  | AuthorsUpdatedMessage
  | PRActionResultMessage
  | RefreshPRsResultMessage
  | FetchPRDetailsResultMessage
  | RateLimitedMessage
  | WorktreeStateChangedEvent
  | WorktreeSweptEvent
  | KeptConversationListResultEvent
  | KeptConversationKeepResultEvent
  | KeptConversationForgetResultEvent
  | KeptConversationsChangedEvent
  | ModuleSourceEvent
  | ModuleProblemsEvent
  | ModuleSourcesEvent
  | ModuleRemovedEvent
  | ModuleProgramsEvent
  | ModuleDataChangedEvent
  | ModuleProgramSetResultEvent
  | ModuleRefreshResultEvent
  | RunModuleCommandResultEvent
  | ChangeModuleDataResultEvent
  | ModelCostsResultEvent
  | WorktreeListResultEvent
  | WorktreeKeepResultEvent
  | WorktreeSweepLogResultEvent
  | WorktreeRefreshResultEvent
  | WorktreeRestoreResultEvent
  | WorktreeDiscardResultEvent
  | WorktreeRemovalPreviewResultEvent
  | WorktreeRemovalPreviewProgressEvent
  | CreateWorktreeResultMessage
  | DeleteWorktreeResultMessage
  | GitOperationStartedMessage
  | GitOperationFinishedMessage
  | DelegationPreferencesResultMessage
  | DelegationPreferencesChangedMessage
  | HarnessModelsResultMessage
  | HarnessModelsChangedMessage
  | MachinesReadResultMessage
  | RepositoryResolveResultMessage
  | RepositoriesReadResultMessage
  | RepositoryChoiceResultMessage
  | MachineProcessesResultMessage
  | MachineSignalResultMessage
  | MachineLoadResultMessage
  | AgentCatalogResultMessage
  | SettingsUpdatedMessage
  | GitHubHostsUpdatedMessage
  | PluginsUpdatedMessage
  | OutpostsUpdatedMessage
  | HomeUnreachableMessage
  | PluginActionResultMessage
  | RecentLocationsResultMessage
  | GetRepoInfoResultMessage
  | AutomationApplyResultMessage
  | AutomationValidateResultMessage
  | AutomationDefinitionsResultMessage
  | AutomationDefinitionResultMessage
  | AutomationRunsResultMessage
  | AutomationRunResultMessage
  | AutomationRunStopResultMessage
  | AutomationOutputResultMessage
  | AutomationSetEnabledResultMessage
  | AutomationDeleteResultMessage
  | AutomationCleanupResultMessage
  | AutomationsChangedMessage
  | NotebookBacklinksResultMessage
  | FsListResultMessage
  | FsReadResultMessage
  | FsWriteResultMessage
  | FsExistsResultMessage
  | FsExistsManyResultMessage
  | FsWatchResultMessage
  | FsUnwatchResultMessage
  | FsIndexResultMessage
  | GetCommandUsageResultMessage
  | RecordCommandUsageResultMessage
  | RecentFilesResultMessage
  | FsChangedMessage
  | LiveDocSnapshotMessage
  | LiveDocOpsMessage
  | LiveDocRefusedMessage
  | DocBlockSnapshotMessage
  | DocBlockOpsMessage
  | DocBlockRefusedMessage
  | DocBlockThreadResultMessage
  | DocConvertResultMessage
  | DocCopyToNotebookResultMessage
  | DocExportMarkdownResultMessage
  | DocumentRefineResultMessage
  | DocCollabResultMessage
  | DocCollabChangedMessage
  | DocThreadActResultMessage
  | TaskListResultMessage
  | TaskRetryResultMessage
  | TasksChangedMessage
  | SessionListResultMessage
  | ConversationSearchResultMessage
  | ConversationReadResultMessage
  | SessionShowResultMessage
  | ResolveSessionsResultMessage
  | TerminalReadTextResultMessage
  | SessionReopenResultMessage
  | SessionClosedMessage
  | NotificationListResultMessage
  | ListAnalyticsRecordsResultMessage
  | NotificationMarkReadResultMessage
  | NotificationsUpdatedMessage
  | SpawnResultMessage
  | RetryLaunchResultMessage
  | ReloadSessionResultMessage
  | AttachResultMessage
  | CourierEndedEvent
  | ChatRowsResultMessage
  | ChatResultMessage
  | GetScreenSnapshotResultMessage
  | PtyOutputMessage
  | PtyInputProbeResultMessage
  | SupportSnapshotResultMessage
  | SessionExitedMessage
  | PtyDesyncMessage
  | KittyPlacementsMessage
  | KittyImageResultMessage
  | RuntimeRespawnedMessage
  | PtyResizedMessage
  | CalloutShowRequestMessage
  | CalloutAnchorsRequestMessage
  | AppPerformanceRequestMessage
  | BrowserControlRequestMessage
  | CommandErrorMessage
  | AskAnswerResultMessage
  | AskDismissResultMessage
  | AskFollowUpResultMessage
  | DraftSaveResultMessage
  | DraftUpdatedMessage
  | DraftsUpdatedMessage
  | ArtifactCommentResultMessage
  | FileOpenResultMessage
  | FileBringProgressMessage
  | FileBringResultMessage
  | AsksUpdatedMessage
  | SetVentDismissedResultMessage
  | PlantVentSeedResultMessage
  | UnplantVentSeedResultMessage
  | GetAnalyticsStatusResultMessage
  | ClearAnalyticsRecordsResultMessage
  | ForgetAnalyticsInstallResultMessage
  | SetVentSendResultMessage
  | SetVentKindResultMessage
  | VentsUpdatedMessage
  | PhonesUpdatedMessage
  | PhonePairBeginResultMessage
  | PhonePairCancelResultMessage
  | PhonePairingRevokeResultMessage
  | PhonePairingPushPrefsSetResultMessage
  | SessionPushBellSetResultMessage
  | SessionPushBellClearResultMessage
  | SendersUpdatedMessage
  | SenderPairDecideResultMessage
  | SenderUnpairResultMessage
  | SharedCodexChangedMessage
  | RestartSharedCodexResultMessage
  | InstallCodexUpdateResultMessage
  | StartUpdateResultMessage
  | DeclineUpdateResultMessage
  | UpdateChangedMessage
  | OpenMarkdownResultMessage
  | MarkdownAnnotationsGetResultMessage
  | MarkdownAnnotationsSaveResultMessage
  | MarkdownAnnotationsSubmitResultMessage
  | BusStatusResultMessage
  | BusSetConsumerEnabledResultMessage;

@extension("x-on", #{ home: true })
model TerminalExitedMessage {
  cmd: "terminal_exited";
  session_id: SessionID;
  running: TerminalID[];
}

@extension("x-on", #{ home: true })
model ApplyMonitorViewMessage {
  cmd: "apply_monitor_view";
  session_id: SessionID;
  epoch: string;
  view: string;
}

model ApplyMonitorViewResult {
  outcome?: ConversationOutcome;
}

@extension("x-on", #{ home: true })
model StartServerConversationMessage {
  cmd: "start_server_conversation";
  parent_session_id: SessionID;
  conversation: string;
  title?: string;
  resume?: boolean;
}

model StartServerConversationResult {
  session_id?: SessionID;
  copy?: CopyRow[];
}

model ConversationOutcome {
  conversation: string;
  kind: ConversationOutcomeKind;
  reason?: string;
}

enum ConversationOutcomeKind { Bound: "bound", Opened: "opened", Shows: "shows", InPlace: "in_place", Dropped: "dropped" }

enum MonitorCommandKind { Settle: "settle", HandBack: "hand_back", Snooze: "snooze", Wake: "wake", CancelCountdown: "cancel_countdown", AgentTurn: "agent_turn", Surface: "surface" }
enum SessionPlacePhase { PromptReady: "prompt_ready", WorkingOrPromptReady: "working_or_prompt_ready", TurnBoundary: "turn_boundary" }
enum SessionPlaceOrigin { Maintenance: "maintenance", UserConversation: "user_conversation" }
enum SessionPlaceStage { Placed: "placed", Deferred: "deferred", Failed: "failed" }
enum SessionPlaceErrorKind { LaneClosed: "lane_closed", BlockedByApproval: "blocked_by_approval", UserTyping: "user_typing", InitialPrompt: "initial_prompt", SessionStopped: "session_stopped", SessionClosing: "session_closing", HarnessStarting: "harness_starting" }
enum PullRequestLinkKind { Record: "record", Forget: "forget" }
enum ConversationLifetime { Terminal: "terminal", Server: "server" }
enum TranscriptActivityKind { Modified: "modified", Head: "head", Events: "events" }
enum MonitorReadErrorKind { TranscriptUnavailable: "transcript_unavailable", InvalidCursor: "invalid_cursor", CursorMismatch: "cursor_mismatch", CursorPastEnd: "cursor_past_end", DeltaTooLarge: "delta_too_large" }

@extension("x-on", #{ session: "session_id" })
model MonitorCommandMessage {
  cmd: "monitor_command";
  session_id: SessionID;
  kind: MonitorCommandKind;
  turn?: string;
  until?: string;
  action?: AgentTurnAction;
}
model MonitorCommandResult {
  applied: boolean;
  outcome?: AgentTurnOutcome;
  opened_at?: string;           // surface: when the turn it opened opened.
}

@extension("x-on", #{ session: "session_id" })
model SessionPlaceMessage {
  cmd: "session_place";
  session_id: SessionID;
  delivery_id: string;
  text: string;
  phase: SessionPlacePhase;
  origin: SessionPlaceOrigin;
  source?: string;
  bypass_initial_gate?: boolean;
  allow_user_composer?: boolean;
  compact?: boolean;
  ring?: InboxRingRecord;
  user_words?: boolean;
  after_turn?: boolean;
  send_anyway?: boolean;
  turn?: PeerTurn;
  expected_driver_run?: string;
  expected_conversation?: string;
  // The pictures the person sent with the text to a chat.
  pictures?: SessionPlacePicture[];
  // Where the text came from, when no person wrote it.
  from?: ChatFrom;
  // The version of its bot's instructions up to which the text tells what others changed in them.
  bot_instructions?: int32;
  // The ask of the chat's own bot that the text answers.
  ask?: string;
  // The person's words, when the text the agent reads says more.
  shown?: string;
  // The place of the chat that the text follows, 0 for the start.
  place?: safeint;
  // Beside place: what the agent is told about the turns that it leaves.
  note?: string;
  // Beside place: the files go back too.
  restore_files?: boolean;
  // The person wrote it, and gets it back when no agent of the chat reads it.
  comes_back?: boolean;
}
model SessionPlacePicture {
  ...ChatPicture;
  data_base64: string;
}
model SessionPlaceResult {
  stage: SessionPlaceStage;
  at?: string;
  error?: string;
  error_kind?: SessionPlaceErrorKind;
  // Why a chat refused the input, when the chat knows it.
  failure?: ChatFailure;
  retry_after_ms?: int32;
  uncertain?: boolean;
  held?: boolean; // The Claude mod took the input and has not placed it yet, so it can still give it back.
  taken_as?: PeerTurn; // The running turn took the input this way; unset when it started a turn.
}

// All the home needs to take back one inbox ring, carried by the placement so it survives a home restart.
model InboxRingRecord {
  address: string;
  addresses?: string[];
  session_id?: SessionID;
  profile_id: ProfileID;
  stamp: string;
  typed?: string[];
  notified: boolean;
  captures?: string[];
  authorized_seeds?: string[];
  turn?: PeerTurn;
  // The supervisor notice the ring delivers, when every item it delivers is
  // one; the newest when there are several. The run the ring starts links to it.
  notice?: SupervisorNotice;
  // Leave an owed turn open when this ring starts a notification run (for example while another ask still awaits the user).
  keep_turn?: boolean;
}

enum InboxRingOutcome { Placed: "placed", Returned: "returned" }

// The daemon running a session's Claude mod says how a ring the mod held ended.
@extension("x-on", #{ home: true })
model InboxRingSettleMessage {
  cmd: "inbox_ring_settle";
  delivery_id: string;
  outcome: InboxRingOutcome;
  ring: InboxRingRecord;
  // Placed into the running turn: appended to it as a steer, or started the next turn after stopping it as an interrupt.
  taken_as?: PeerTurn;
}

// A person's message to a chat that no agent read.
model ChatUnreadMessage {
  id: string;
  text: string;
  pictures?: ChatPicture[];
}

// The daemon running a chat gives the person back what they wrote and no agent
// read, the oldest first. The home puts it before what is in the chat's draft,
// once for each id.
@extension("x-on", #{ home: true })
model ChatUnreadReturnMessage {
  cmd: "chat_unread_return";
  session_id: SessionID;
  messages: ChatUnreadMessage[];
}

@extension("x-on", #{ session: "session_id" })
model ClaudeModReachMessage {
  cmd: "claude_mod_reach";
  session_id: SessionID;
}
model ClaudeModReachResult { reachable: boolean; reason?: string; }

enum ClaudeModReachChange { Changed: "changed", FirstPollMissed: "first_poll_missed" }

// The daemon running a session's Claude mod tells the home its reach changed, so the home's inbox can act on it.
@extension("x-on", #{ home: true })
model ClaudeModReachReportMessage {
  cmd: "claude_mod_reach_report";
  session_id: SessionID;
  change: ClaudeModReachChange;
  reason?: string;
}

// The machine running a session keeps its compacting close beside the session's input lane.
@extension("x-on", #{ session: "session_id" })
model CompactingCloseBeginMessage {
  cmd: "compacting_close_begin";
  session_id: SessionID;
  reason: string;
  waiting?: string[];
}

// That machine asks the home whether the close still stands before it places the compact.
@extension("x-on", #{ home: true })
model CompactingCloseCheckMessage {
  cmd: "compacting_close_check";
  session_id: SessionID;
  waiting?: string[];
}

// That machine asks the home to close the session once the compact has an outcome.
@extension("x-on", #{ home: true })
model CompactingCloseFinishMessage {
  cmd: "compacting_close_finish";
  session_id: SessionID;
  reason: string;
  waiting?: string[];
}

model CompactingCloseVerdict { stays_open?: string; }

// An outpost asks its home for the value of a secret setting, which it needs to start a program and never stores.
@extension("x-on", #{ home: true })
model ReadSecretMessage {
  cmd: "read_secret";
  key: string;
}

model SecretValue { value: string; }

// A compacting close let go of a session's input lane, so the home's inbox can try again.
@extension("x-on", #{ home: true })
model SessionInputReopenedMessage {
  cmd: "session_input_reopened";
  session_id: SessionID;
}

@extension("x-on", #{ session: "session_id" })
model PullRequestLinkMessage {
  cmd: "pull_request_link";
  session_id: SessionID;
  kind: PullRequestLinkKind;
  pr_id: string;
  repository?: string;
  number?: int32;
  url?: string;
}
model PullRequestLinkResult { applied: boolean; }

// A chat's machine asks the home to make agent the chat's harness, as the chat
// switches to it, and to launch the chat on model and effort from then on. It
// answers a chat on an outpost with the session's copy, which the outpost
// applies before the joining harness takes the chat.
@extension("x-on", #{ home: true })
model SessionAgentSaveMessage {
  cmd: "session_agent_save";
  session_id: SessionID;
  agent: string;
  `model`?: string;
  effort?: string;
}

model SessionAgentSaveResult {
  copy?: CopyRow[];
}

// Keeps at the home the rules a session or always answer on a card makes, for
// a chat on the home or an outpost. Outposts get the rules as they get every
// approval rule, through the outpost copy.
@extension("x-on", #{ home: true })
model ApprovalRulesKeepMessage {
  cmd: "approval_rules_keep";
  session_id: SessionID;
  scope: ApprovalRuleScope;
  tool: string;
  patterns: string[];
}

model ApprovalRulesKeepResult {
  rules: ApprovalRule[];
}

// Saves a pull request link on a session at the home, for a report its monitor stopped before saving.
@extension("x-on", #{ home: true })
model SessionPullRequestSaveMessage {
  cmd: "session_pull_request_save";
  session_id: SessionID;
  pr_id: string;
  repository: string;
  number: int32;
  url: string;
}

@extension("x-on", #{ session: "session_id" })
model LinkRenameMessage {
  cmd: "link_rename";
  session_id: SessionID;
  label: string;
}

@extension("x-on", #{ session: "session_id" })
model TranscriptActivityMessage {
  cmd: "transcript_activity";
  session_id: SessionID;
  kind: TranscriptActivityKind;
  cursor?: string;
}
// A screen opens a courier for a chat: the timeline of a session whose
// harness keeps one. courier is the screen's own id for it, at most 255
// bytes, and survives its reconnects. resume is the n of the last courier
// message the screen applied: the owner then sends only what the screen
// missed when it still keeps the courier, and a fresh timeline otherwise.
// Without resume the courier starts fresh.
//
// Each courier message comes as binary frame 0x03, whatever the client's
// capabilities: [0x03][id length][courier id][n: uint32 BE][flags][load].
// n counts from 1 and grows by one; a screen applies a message only after
// n - 1, or when flag bit 0 (fresh) is set, and a fresh message replaces what
// the screen holds. load is the next part of the courier's raw deflate
// stream, ending in a sync flush: a fresh message starts a new stream, so a
// screen inflates each message it applies with the inflater it applied the
// messages since the last fresh one with, and inflates no message it does
// not apply. For a chat, the inflated load is an array of ChatTimelineStart
// and ChatTimelineChange; no daemon on the way reads or inflates it.
@extension("x-on", #{ session: "session_id" })
model ChatWatchMessage {
  cmd: "chat_watch";
  session_id: SessionID;
  courier: string;
  resume?: int32;
}

// The screen applied every courier message through applied. The owner pulls
// more from what the courier carries only while what the screen has not
// acknowledged is under its send-ahead budget.
model CourierAckMessage {
  cmd: "courier_ack";
  courier: string;
  applied: int32;
}

// The screen no longer shows what the courier carries: the owner ends it at
// once.
model CourierCloseMessage {
  cmd: "courier_close";
  courier: string;
}

// The courier ended and sends nothing more; the screen opens it again to go
// on. With outpost, it ended because that outpost became unreachable, and the
// owner may still keep it: the screen watches again, resuming, once that
// outpost is reachable.
model CourierEndedEvent {
  event: "courier_ended";
  courier: string;
  reason: string;
  outpost?: string;
}

// Reads rows of a chat outside its courier: with from and to, that range;
// without from, back from to (or the end) until limit rows, and on to where
// their run begins; with work, the rows a work row stands for.
//
// A read that succeeds answers with binary frame 0x04: [0x04][id length]
// [request_id, at most 255 bytes, empty without one][page], where page is a
// ChatRowsPage, deflated whole as one raw deflate stream with its final
// block.
@extension("x-on", #{ session: "session_id" })
model ChatRowsMessage {
  cmd: "chat_rows";
  session_id: SessionID;
  request_id?: string;
  from?: int32;
  to?: int32;
  limit?: int32;
  work?: string;
  // The calls that wait on an answer, oldest first, a subagent's calls among
  // them; from, to, limit and work are ignored.
  waiting?: boolean;
  // In a chat with branches: the rows from the start of the chat to the end of
  // this place, as ChatTreePlace names it; from, to, limit and work then read
  // within them. The branch does not become live. 0 reads what comes before the
  // first message.
  place?: safeint;
}

// Reads the places of a chat with branches. chat_rows' binary frame answers,
// with a ChatTree as its page, or chat_rows_result says why there is none.
@extension("x-on", #{ session: "session_id" })
model ChatTreeMessage {
  cmd: "chat_tree";
  session_id: SessionID;
  request_id: string;
}
model ChatTree {
  // The oldest first. The start of the chat, place 0, is not among them.
  places: ChatTreePlace[];
}

// A message of the user that began a run, with all that follows it up to the
// next such message. A message that joined a run belongs to the place it came
// in.
model ChatTreePlace {
  // Names the place, and is the entry of the message's ChatUserRow. It never
  // changes.
  entry: safeint;
  // The place that it follows, 0 for the start of the chat.
  after: safeint;
  // How the message begins, at most 200 characters.
  said: string;
  pictures?: int32;
  // The lines that its runs added and removed.
  added?: int32;
  removed?: int32;
  // When the message was written, ms since the epoch.
  at?: safeint;
  // Whether chat_send can go on from the place.
  goes_on: boolean;
  // Why it cannot, for the person. It can still be read.
  why_not?: string;
}

// A chat_rows read that failed, and why.
model ChatRowsResultMessage {
  event: "chat_rows_result";
  request_id?: string;
  error: string;
}

// A chat's timeline: the rows a screen draws and how the chat stands, made by
// the owner from the chat's log. A screen holds a window of the newest
// entries, and reads older rows with chat_rows.
model ChatTimeline {
  conversation: string;
  // Oldest first. Each row is the Chat*Row model its _tag names: user,
  // assistant, reasoning, call, work, notice, turn, end or card. A screen skips
  // a row whose _tag it does not know.
  rows: unknown[];
  // The entry just before the window: chat_rows with it as to answers the
  // rows before these. Absent when the window starts the chat. A window can
  // begin inside a run; the run's older work is then rows of that answer.
  before?: safeint;
  state: ChatState;
}

// The first load of a courier, and any fresh one: the whole timeline.
model ChatTimelineStart {
  _tag: "timeline";
  timeline: ChatTimeline;
}

// What changed since the load before, as operations on the timeline the
// screen holds, applied in order. Each is an array: ["s", path, value] sets,
// ["d", path] deletes a key, ["a", path, text] appends text to a string, and
// ["p", path, at, deleteCount, items] splices an array. A path is the keys and
// indexes from the timeline's root, such as ["rows", 3, "status"].
model ChatTimelineChange {
  _tag: "change";
  ops: unknown[];
}

// The answer of chat_rows.
model ChatRowsPage {
  // Oldest first, as ChatTimeline's rows.
  rows: unknown[];
  // The entry before these rows, when there is one: with it as to, the rows
  // before these.
  before?: safeint;
}

model ChatAuthor {
  id: string;
  name: string;
}

// A picture the person sent to a chat. The home holds it as the attachment with this id.
model ChatPicture {
  id: string;
  media_type: string;
  width: int32;
  height: int32;
}

// What a person wrote.
model ChatUserRow {
  _tag: "user";
  // Names the row in chat_rows. It never changes.
  id: string;
  entry: safeint;
  author?: ChatAuthor;
  text: string;
  pictures?: ChatPicture[];
  // The ask this message answers, whose card shows the answer.
  ask?: string;
  // The entries of all messages that follow the same place as this one, itself
  // among them, the oldest first. Present only when there are others.
  versions?: safeint[];
  // The files went back with this message, to how they were at a place.
  restored?: ChatRestored;
  // What the agent was told, before this message, of the turns that it left.
  note?: string;
  // The emoji that the chat's bot put on this message.
  reaction?: string;
  // When it was written, ms since the epoch.
  at?: safeint;
}

// chat_point_files and chat_file_diff tell with restored what changed.
model ChatRestored {
  // How many files changed.
  changes: int32;
  // The place that they went back to.
  after: safeint;
}

enum ChatFromKind { automation, session, seed, ask, attn }

// Where what attn handed the agent came from.
model ChatFrom {
  kind: ChatFromKind;
  // The automation's, session's, seed's or ask's.
  id?: string;
  name: string;
  // The session a press on the line's source opens.
  session?: SessionID;
}

// What attn handed the agent, which no person wrote.
model ChatAttnRow {
  _tag: "attn";
  id: string;
  entry: safeint;
  from: ChatFrom;
  text: string;
  at?: safeint;
}

// What the model said, as markdown. While streaming its text grows by appends.
model ChatAssistantRow {
  _tag: "assistant";
  id: string;
  entry?: safeint;
  text: string;
  streaming?: boolean;
  at?: safeint;
}

// What the model thought, where its agent shows it.
model ChatReasoningRow {
  _tag: "reasoning";
  id: string;
  entry?: safeint;
  text: string;
  streaming?: boolean;
  at?: safeint;
}

// What a call does, whichever agent named its tool.
enum ChatToolKind { read, edit, execute, search, fetch, agent, plan, other }

// interrupted: its run ended before it answered.
enum ChatCallStatus { running, done, failed, interrupted }

// An edit's change.
model ChatCallDiff {
  added: int32;
  removed: int32;
  // Unified diff lines, each starting with a space, + or -; at most 200.
  patch: string;
  truncated?: boolean;
}

// What a call showed: a command's last characters or another call's first,
// at most 4,096. While the call runs it grows by appends.
model ChatCallOutput {
  text: string;
  truncated?: boolean;
  // 1-based line number of the first line when the output is a numbered file slice.
  first_line?: int32;
}

// A command in full: its first characters, at most 4,096.
model ChatCallCommand {
  text: string;
  truncated?: boolean;
}

// One call of a tool.
model ChatCallRow {
  _tag: "call";
  id: string;
  entry: safeint;
  kind: ChatToolKind;
  // The tool's name as its agent has it.
  name: string;
  // The MCP server that owns the tool, when an MCP server provides it.
  server?: string;
  // What it acts on, in one line: the file, the command, the pattern, the
  // address.
  subject?: string;
  // What the agent said the call does, where that differs from subject.
  summary?: string;
  // Set when subject shows only part of the command.
  command?: ChatCallCommand;
  status: ChatCallStatus;
  diff?: ChatCallDiff;
  output?: ChatCallOutput;
  // How long it took.
  ms?: safeint;
  // A call whose subagent or program made calls: how many of each ChatToolKind,
  // and the newest entry among them. chat_rows with entry as from, to and this
  // row's id as work answers those calls.
  calls?: Record<int32>;
  to?: safeint;
  // A call whose subagent or program made calls: how many of them wait on the
  // person's answer, whose cards show once the row unfolds.
  waiting?: int32;
  // Set when its agent asked before running it: waiting while the chat
  // holds the request, then how it was answered.
  approval?: ChatCallApproval;
  // What the user can do with this one call now: chat_stop with its id stops it,
  // chat_background lets the agent go on while it runs. Absent when nothing.
  can?: ChatCallAct[];
}

enum ChatCallAct { stop, background }

// waiting: the agent waits for the user's answer, which chat_approve gives.
// allowed: the user answered with choice, or rule allowed it with no answer.
// refused: the user answered with choice. cancelled: a stop answered it, or
// its agent stopped waiting.
enum ChatCallApprovalState { waiting, allowed, refused, cancelled }

enum ChatApprovalChoice { now, session, always, refuse }

model ChatCallApproval {
  state: ChatCallApprovalState;
  // While waiting: the words patterns are made of. Each shell command no rule
  // covers yet as its words in shell text, a fetch's site as one word, or one
  // empty command for any other tool; empty when attn cannot read the call.
  commands?: string[][];
  // While waiting: per choice, for each command, 0 for the command exact or k
  // for its first k words plus " *"; the exact choice first.
  choices?: int32[][];
  // While waiting: the choice the card starts on.
  pick?: int32;
  // While waiting: the call's whole subject, of which the row's subject may
  // show only the first line.
  command?: string;
  choice?: ChatApprovalChoice;
  // The rule that allowed the call, or the first rule the answer made.
  rule?: ApprovalRule;
  // refuse's: the user's words.
  words?: string;
  // While waiting: why the agent's permission mode left the call to the
  // user, when the agent says (Claude's decisionReason; ACP sends none).
  reason?: string;
}

enum ApprovalRuleScope { session, always }

// A lasting yes: calls of tool that pattern matches run with no card. A
// shell pattern is words with an optional trailing " *"; a fetch's is its
// site; any other tool's is empty and matches every call. session holds in
// made_in until it closes; always in every chat of the profile until revoked.
model ApprovalRule {
  id: string;
  tool: string;
  pattern: string;
  scope: ApprovalRuleScope;
  made_in: SessionID;
  made_at: string;
}

// Two or more calls that a run that is over made in a row, with what the
// model thought among them, folded into one row. chat_rows with from, to and
// this row's id as work answers the rows it stands for.
model ChatWorkRow {
  _tag: "work";
  id: string;
  from: safeint;
  to: safeint;
  // How many calls of each ChatToolKind it holds.
  calls: Record<int32>;
  // How many files its edits changed.
  files: int32;
  ms?: safeint;
}

// reset: the chat's agent started over without what came before, as an
// agent that could not resume its session does. background: work the agent
// left running in the background ended, and the agent carries on by itself.
// info: a line the agent itself shows, such as why it retried a response.
enum ChatNoticeEvent {
  interrupted,
  continued,
  `model`,
  compacted,
  reset,
  background,
  info,
  compacting,
  compaction_failed,
}

// An input a stop took back before the agent read it.
model ChatWithdrawnInput {
  // The input's id.
  input?: string;
  author: ChatAuthor;
  text: string;
  pictures?: ChatPicture[];
}

// Something that happened to the chat between its messages.
model ChatNoticeRow {
  _tag: "notice";
  id: string;
  entry: safeint;
  event: ChatNoticeEvent;
  author?: ChatAuthor;
  // What happened, in one line a screen shows as it is.
  text: string;
  // When it was written, ms since the epoch.
  at?: safeint;
  // An interrupt's: the request_id of its chat_stop.
  requestId?: string;
  // An interrupt's: the inputs it took back, oldest first.
  withdrawn?: ChatWithdrawnInput[];
  // The unprefixed reason of a failed compaction notice.
  reason?: string;
  // It tells of what was refused or went wrong.
  failed?: boolean;
}

// cut_short: the agent's process was gone before the run ended. no_reply: the
// agent said nothing to the person in answer to attn's input, or hid what it
// said; no row shows it.
enum ChatRunOutcome { interrupted, failed, cut_short, no_reply }

// A run answered: the boundary after its rows, which has no text of its own.
// Its id and entry are those of the run's end in the chat's log.
model ChatTurnRow {
  _tag: "turn";
  id: string;
  entry: safeint;
  // When it ended, ms since the epoch.
  at?: safeint;
  // How long the run took; absent when its log has no time for its start.
  ms?: safeint;
}

// A run ended without an answer. A run that answered has a turn row instead.
model ChatEndRow {
  _tag: "end";
  id: string;
  entry: safeint;
  outcome: ChatRunOutcome;
  // Set when outcome is failed or cut_short.
  failure?: ChatFailure;
  // For phones before api 45, which know no failure: its details or its
  // sentence, its kind, and its limit in rateLimit.
  message?: string;
  reason?: string;
  // The agent did not start.
  notStarted?: boolean;
  // The id of the harness that ran it, which the chat may have left since.
  harness?: string;
  rateLimit?: ChatRateLimit;
  // As a turn row's.
  at?: safeint;
  ms?: safeint;
}

// A module screen placed in the chat. A card placed during a run comes after
// that run's end. A screen that cannot draw it shows text.
model ChatCardRow {
  _tag: "card";
  id: string;
  entry: safeint;
  module: string;
  screen: string;
  // What the screen is opened for, as the placer gave it.
  subject?: unknown;
  text: string;
  at?: safeint;
}

enum ChatFailureKind {
  signed_out, key_refused, no_credit, rate_limited, overloaded, model_not_offered,
  context_full, agent_exited, agent_silent, not_started, attn_failed, storage_failed,
  switch_failed, mode_failed,
  failure_unknown: "unknown",
}

// Kept on the wire for Home Gateway phone clients (submit_result.failure on api 58+
// and chat_result.failure on api 45+). Neither desktop nor phone UI renders steps or Retry.
enum ChatFailureStep {
  sign_in, connect, switch_model, choose_model, compact, install, retry, details,
}

// Why an agent run, a chat task or a chat request ended without success. Desktop and
// api 58+ phones word every kind themselves. Api 45–57 phones display text on chat end rows.
model ChatFailure {
  kind: ChatFailureKind;
  // The kind as a sentence. Displayed by Home Gateway api 45–57 phones on chat end rows.
  text: string;
  // What the agent or attn said, as it said it.
  details?: string;
  // Required on the wire by Home Gateway api 58+ phone clients. Unused by desktop and phone UI.
  steps: ChatFailureStep[];
  // The model it happened with, by the id that the chat chose it by, such as
  // opencode-go/glm-5.3.
  `model`?: string;
  // The usage limit that was reached, as a person reads it, such as 5-hour
  // limit.
  limit?: string;
  // When that limit resets, in seconds since the epoch.
  resets_at?: safeint;
  // True when model_not_offered means the chat has no model selected yet.
  no_model?: boolean;
}

// The usage limit a run reached.
model ChatRateLimit {
  // Which limit, as a person reads it, such as 5-hour limit.
  name?: string;
  // When it resets, in seconds since the epoch.
  resetsAt?: safeint;
}

enum ChatStatus { idle, working, compacting }

// Why a chat compacts. idle: its cache is about to expire and nobody waits.
// full: the run's context is full, and the run goes on after it. request: the
// person asked for it with /compact. `return`: the person's message waits for it.
enum ChatCompactionCause { idle, full, request, `return` }

model ChatModelSelection {
  harness: string;                     // the harness whose model is selected
  `model`?: string;
  effort?: string;
}

// An input the chat holds until the agent can take it.
model ChatQueuedInput {
  // The input's id.
  input?: string;
  author?: ChatAuthor;
  text: string;
  pictures?: ChatPicture[];
  // Set on what attn hands the agent.
  from?: ChatFrom;
  // It enters the run that works; otherwise it waits for the run's end.
  steer: boolean;
}

// How the harness marks the entry. Each harness draws the line itself: Claude
// Code calls the skills it ships commands, and Codex calls them skills.
enum ChatSlashCommandKind { command, skill }

// A slash command offered by the chat's harness.
model ChatSlashCommand {
  name: string;
  // Missing when the harness does not say.
  kind?: ChatSlashCommandKind;
  description?: string;
  hint?: string;
}

// What a chat's agent may do without the person. accept_edits: edit files,
// with the calls its agent asks about waiting on a card; Codex asks only to
// leave its sandbox. auto: what the agent's own reviewer
// approves, with the rest waiting on a card. yolo: every call.
enum ChatPermissionMode { accept_edits, auto, yolo }

// The permission mode a chat uses, and those its harness has, in the order a
// menu lists them.
model ChatPermission {
  mode: ChatPermissionMode;
  modes: ChatPermissionMode[];
}

enum ChatBackgroundKind { command, agent, other }

// Work the chat's agent runs beside its turns. It can go on after a run ends.
model ChatBackgroundTask {
  id: string;
  // The call row that started the task, when it is in the chat's window.
  call?: string;
  kind: ChatBackgroundKind;
  // What the agent said the task does.
  description?: string;
  // When it began, in ms since the epoch.
  since?: safeint;
  // What the user can do with this task now, as in ChatCallRow.can. Pass the
  // task's id as the call field. Present even when the call row is folded or
  // outside the chat's window.
  can?: ChatCallAct[];
}

// How the chat stands, beside its rows.
model ChatState {
  status: ChatStatus;
  // While working: when its run began; while compacting: when the compaction
  // began. ms since the epoch.
  since?: safeint;
  // While working or compacting after Stop was pressed: when Stop was asked.
  // ms since the epoch.
  stoppingSince?: safeint;
  // While working: attn's input began the run, and it has nothing to show yet,
  // so a screen draws nothing for it. A bot chat's screen shows that such a run
  // works, and its words once it has ended.
  silent?: boolean;
  // While compacting. The phone reads it: idle leaves it nothing to stop. When it
  // is missing, Stop can cancel the compaction.
  compaction?: ChatCompactionCause;
  `model`?: ChatModelSelection;
  permission?: ChatPermission;
  // Set in a bot's own chat. Its rows leave out how the bot worked, and a client draws them in the
  // daemon's order, with every text row as a message.
  bot?: boolean;
  // Oldest first.
  inbox?: ChatQueuedInput[];
  // The tokens the chat's runs spent.
  tokens?: safeint;
  // The tokens the context held at the newest run's end, or right after a
  // compaction that reported its size after.
  context?: safeint;
  // The context window the newest run that reported a context ran in.
  contextWindow?: safeint;
  // The context size at which that run's harness compacts by itself.
  compactThreshold?: safeint;
  // The limits of the plan that pays for the chat's model, shortest period
  // first, as the harness last said in any chat on this machine. After its reset
  // a limit's percentage says nothing. Absent while nothing is known.
  limits?: ChatLimit[];
  // The weekly one of limits, for phone apps that do not read limits.
  weeklyLimit?: ChatLimit;
  // Slash commands offered by the running chat harness.
  commands?: ChatSlashCommand[];
  // What runs in the background, oldest first.
  background?: ChatBackgroundTask[];
  // What a Stop sent now would stop; absent when nothing runs.
  stopTarget?: ChatStopTarget;
  // The place that the live branch ends with, 0 before the first message.
  // chat_tree reads the other places, and chat_send goes on from any of them.
  // Absent, with branches and writesNotes, in the chat of a bot or of its
  // routine, which only goes on from its end.
  place?: safeint;
  // How many places nothing follows, and one more while the live branch ends
  // with a place that others follow.
  branches?: int32;
  // Beside place: whether the harness that runs the chat answers chat_note.
  writesNotes?: boolean;
  // The newest model, harness, effort or mode pick that failed after being accepted; independent of
  // run failures, cleared by a newer pick or chat_dismiss_failure with target "pick".
  pick_failure?: ChatFailure;
}

// One run of a chat, by the entry it began with, or a compaction outside a
// run, by its notice's entry. It stays the same until that run or compaction
// ends.
model ChatStopTarget {
  conversation: string;
  entry: safeint;
}

// The person's words to a chat, from its composer. The home places them on
// the chat's session as the user's words: the chat takes them into the run
// that works, or starts a run with them. The app sends the same
// request_id again until it has an answer, and the chat takes the words of
// one request_id once.
model ChatSendMessage {
  cmd: "chat_send";
  request_id: string;
  session_id: SessionID;
  // Empty only beside pictures.
  text: string;
  // The ids of the attachments, owned by this chat, that go with the text.
  pictures?: string[];
  // True makes the words wait for the end of the run that works. Without it
  // they join that run.
  after_turn?: boolean;
  send_anyway?: boolean;
  // In a chat with branches: the place that these words follow, as
  // ChatTreePlace names it, or 0 for the start. The end of a branch goes on, and
  // after any other place a new branch begins; that branch is then the live one,
  // and all others stay. Absent, or the live branch's own end: the words go on
  // there. Refused while a run works or a message waits, and where the place
  // does not go on.
  place?: safeint;
  // Beside place: what the agent is told about the turns that it leaves, before
  // the text.
  note?: string;
  // Beside place: also returns the files of the chat's checkout to how they were
  // when the chat went on from that place. Refused for the reasons that
  // chat_point_files gives.
  // When it fails after the send was taken, the chat stays where it is: an
  // interrupted row says why and returns the words.
  restore_files?: boolean;
}

// Asks what chat_send with restore_files does to the files. It changes nothing.
// It names one of place and restored. chat_rows' binary frame answers, with a
// ChatPointFiles as its page, or chat_rows_result says why the files cannot go
// back, such as another agent in the checkout or a message from before attn
// kept the files.
@extension("x-on", #{ session: "session_id" })
model ChatPointFilesMessage {
  cmd: "chat_point_files";
  request_id: string;
  session_id: SessionID;
  // The place that chat_send would name.
  place?: safeint;
  // The entry of a ChatUserRow with restored: what its message did.
  restored?: safeint;
}
model ChatPointFiles {
  // How many files would change, be made or be removed.
  changes: int32;
  // The lines that going back would add to them and remove from them.
  added: int32;
  removed: int32;
  // How many files and folders stay as they are because attn kept no copy:
  // they are too big, were ignored, or are repositories of their own. 0 for
  // restored.
  left_out: int32;
  // Every file that changes.
  files: ChatPointFile[];
  // How many commits HEAD has that it did not have at the place. They stay. 0
  // for restored, and when HEAD does not descend from where it was.
  commits?: int32;
}
model ChatPointFile {
  path: string;
  added: int32;
  removed: int32;
  // Absent for a file that is there before and after.
  how?: ChatPointFileChange;
}
enum ChatPointFileChange { goes_away, comes_back }

// Reads how one file of chat_point_files' answer changes. It names one of place
// and restored, as there. chat_rows' binary frame answers, with a ChatFileDiff
// as its page, or chat_rows_result says why there is none.
@extension("x-on", #{ session: "session_id" })
model ChatFileDiffMessage {
  cmd: "chat_file_diff";
  request_id: string;
  session_id: SessionID;
  place?: safeint;
  restored?: safeint;
  path: string;
}
model ChatFileDiff {
  // Unified diff lines, each starting with a space, +, - or @@. Absent for a
  // file that is binary or whose change is too long to show.
  patch?: string;
  binary?: boolean;
  too_long?: boolean;
}

// Asks the chat's agent for a short note about the turns that chat_send would
// leave, for its note. The chat shows neither the question nor the answer. chat_result answers with the note, or with why
// there is none. It is refused while a run works, and where the harness writes
// none. A chat writes one at a time: another chat_note, a message to the chat or
// a Stop ends the one before it with an error.
@extension("x-on", #{ session: "session_id" })
model ChatNoteMessage {
  cmd: "chat_note";
  request_id: string;
  session_id: SessionID;
  // The place that chat_send would name: the note is about the turns of the live
  // branch that the branch to that place does not have.
  place: safeint;
}
model ChatNoteResult { note: string; }

// Stops the run of a chat. What it said stays. The chat's interrupted row names
// the stop by request_id, with the inputs it took back. With a target, the stop
// is refused and changes nothing unless that is what runs when it arrives;
// without one, it stops whatever runs. With a call, it stops that call alone,
// also in the background, and the run goes on: it is refused and changes nothing
// unless the call's row says stop in can.
@extension("x-on", #{ session: "session_id" })
model ChatStopMessage {
  cmd: "chat_stop";
  request_id: string;
  session_id: SessionID;
  target?: ChatStopTarget;
  call?: string;                       // the ChatCallRow's id, without target
}

// Moves one call to the background, so that the chat's agent goes on while it
// runs. Refused, and changes nothing, unless the call's row says background in
// can. Answered as chat_stop is.
@extension("x-on", #{ session: "session_id" })
model ChatBackgroundMessage {
  cmd: "chat_background";
  request_id: string;
  session_id: SessionID;
  call: string;                        // the ChatCallRow's id
}

// Answers the request a chat's agent sent before it runs the call: now lets
// it run this once; session and always also keep a rule for each of
// patterns, which must be one of the card's choices rendered; refuse refuses
// it, with the user's words. A chat answers a call once: the same answer
// again changes nothing, and another is refused.
@extension("x-on", #{ session: "session_id" })
model ChatApproveMessage {
  cmd: "chat_approve";
  request_id: string;
  session_id: SessionID;
  call: string;                        // the ChatCallRow's id
  choice: ChatApprovalChoice;
  patterns?: string[];                 // session and always: the choice the card shows
  words?: string;                      // refuse: the user's words
}

// Places a chat card in the chat of session_id, on the machine the chat runs
// on. The home has checked the screen and the subject.
@extension("x-on", #{ session: "session_id" })
model ChatPlaceMessage {
  cmd: "chat_place";
  session_id: SessionID;
  key?: string;       // A chat holds one card with a key: placing a second changes nothing
  module: string;
  screen: string;
  subject?: unknown;
  text: string;
  by_agent?: boolean; // The chat's agent put it there to show the user something. Without it the card is a record that attn keeps
}

// Runs a chat again from where its last run ended without an answer.
@extension("x-on", #{ session: "session_id" })
model ChatContinueMessage {
  cmd: "chat_continue";
  request_id: string;
  session_id: SessionID;
}

// Closes the failure that a chat stands on. Nothing runs: the next message goes on.
@extension("x-on", #{ session: "session_id" })
model ChatDismissFailureMessage {
  cmd: "chat_dismiss_failure";
  request_id: string;
  session_id: SessionID;
  // "run" (or absent) closes the standing run failure; "pick" closes pick_failure, also while a run is working.
  target?: "run" | "pick";
}

// Switches a chat's model and effort for its next request: model as
// harness_models names it, an id typed for a model the chat's agent takes
// but does not list, or empty to keep the model the chat runs and change only
// the effort; effort absent for the model's own default. The pick changes
// this chat alone: a new chat opens on new_chat_harness, new_chat_model and
// new_chat_effort. With harness naming another harness than the
// chat's, the chat switches to it once its running reply ends.
@extension("x-on", #{ session: "session_id" })
model ChatModelMessage {
  cmd: "chat_model";
  request_id: string;
  session_id: SessionID;
  harness?: string;                    // the harness the model is of; absent: the chat's own
  `model`: string;
  effort?: string;
}

// Sets the permission mode of a chat, also while it works. The chat refuses a
// mode its harness does not have. yolo also lets the calls that wait run.
@extension("x-on", #{ session: "session_id" })
model ChatPermissionModeMessage {
  cmd: "chat_permission_mode";
  request_id: string;
  session_id: SessionID;
  mode: ChatPermissionMode;
}

// Answers chat_send, chat_note, chat_stop, chat_approve, chat_continue,
// chat_dismiss_failure, chat_model,
// chat_permission_mode, approval_rules and approval_rule_revoke.
model ChatResultMessage {
  event: "chat_result";
  request_id: string;
  success: boolean;
  // Set when success is false.
  failure?: ChatFailure;
  // approval_rules': the rules of the client's profile, oldest first.
  rules?: ApprovalRule[];
  // chat_note's: what the agent wrote.
  note?: string;
}

// Lists the approval rules of the client's profile.
model ApprovalRulesMessage {
  cmd: "approval_rules";
  request_id: string;
}

// Deletes one approval rule of the client's profile, so the calls it allowed
// wait for an answer again.
model ApprovalRuleRevokeMessage {
  cmd: "approval_rule_revoke";
  request_id: string;
  id: string;
}

// What a chat harness's provider needs on a machine, as the harness lists
// it: ready, signed_out (installed, not signed in), unconfirmed
// (installed, and the agent never says whether it is signed in, so it offers
// both its sign-in and its models), not_installed (its program is missing there;
// can_install says whether chat_install can fetch it) or unavailable (not
// usable there; message says why and what to do).
enum ChatProviderStatus { ready, signed_out, unconfirmed, not_installed, unavailable }

model ConnectionRow {
  agent: string;
  machine: string;
  provider: string;
  state: string;
  payer?: string;
}

model ConnectionsResult {
  connections: ConnectionRow[];
}

model ChatLimit {
  name: string;
  serves: string[];                    // the model prefixes this limit applies to
  percent: int32;
  resets_at: safeint;                  // seconds since the epoch
  minutes?: int32;                     // the length of its period, absent while attn does not know which limit it is
}

model ChatPayer {
  serves: string;
  name: string;
  short: string;
  label: string;
  per_token: boolean;
  detail?: string;
}

model ChatConnection {
  id: string;
  name: string;
  logo?: string;
  serves: string[];
  state: string;                       // none, connected, ended, refused or unsubscribed
  since?: string;
  payer?: string;
  payers?: ChatPayer[];
  key_starts?: string[];
  sign_in_name?: string;
  model_group?: string;
  console?: string;
  usage_page?: string;
  account?: string;
  message?: string;
  limits?: ChatLimit[];
  key_setting?: string;
  key_set?: boolean;
  key_page?: string;
  sign_in: string[];
  can_sign_out?: boolean;
}

// A provider of a chat harness on one machine, which people see as name, as
// the harness names it. sign_in lists the ways attn can sign in
// to it there, the preferred first; empty when the provider signs in by
// itself, as agy does, and message says how. A provider with nothing for the
// person to do or know has no message. logo is the hash harness_logo answers
// with the provider's mark; absent, the app draws the generic mark.
// can_sign_out says chat_sign_out can sign it out, also when its sign-in
// ended, which message then says. A ready provider answers without the sign_in
// it lists, as one on an API key does, when it cannot be signed out or has such
// a message. can_remove says attn downloaded its program there, which
// chat_remove deletes.
// update is the version chat_install downloads in place of the one attn
// downloaded before.
model ChatProvider {
  id: string;
  name: string;
  kind: string;
  status: ChatProviderStatus;
  connections?: ChatConnection[];
  can_install?: boolean;
  can_sign_out?: boolean;
  can_remove?: boolean;
  update?: string;
  account?: string;
  version?: string;
  message?: string;
  sign_in: string[];
  logo?: string;
  // false for a provider that answers no one-shot call, as one that answers
  // only in a conversation; absent when the server does not say.
  one_shot?: boolean;
}

// Reads the one account of agent on host. refresh asks the agent again, as
// after a terminal that installed or signed in to it ends.
@extension("x-on", #{ machine: "host" })
model ChatProvidersMessage {
  cmd: "chat_providers";
  request_id: string;
  host: string;
  agent: string;
  refresh?: boolean;
}
model ChatProvidersResult {
  provider: ChatProvider;
  sign_out?: ChatSignIn;
}

// Answers chat_providers, chat_sign_out and chat_remove with the account as it
// is after it. sign_out is a sign-out the person runs in a terminal, as
// a sign-in with a command, answered with chat_sign_in_answer; it ends
// signed_out.
model ChatProvidersResultMessage {
  event: "chat_providers_result";
  request_id: string;
  host: string;
  agent: string;
  provider?: ChatProvider;
  sign_out?: ChatSignIn;
  success: boolean;
  error?: string;
}

enum ChatSignInPhase { waiting, succeeded, failed, cancelled, signed_out }

// One sign-in to a provider. While it waits, it names what the person does:
// command, run with env in a terminal on the machine, then answered with
// chat_sign_in_answer exited. message says who it signed in as or why it
// failed.
model ChatSignIn {
  provider: string;
  flow: string;
  phase: ChatSignInPhase;
  command?: string[];
  env?: Record<string>;
  message?: string;
}

// Starts signing in to provider of agent on host.
@extension("x-on", #{ machine: "host" })
model ChatSignInMessage {
  cmd: "chat_sign_in";
  request_id: string;
  host: string;
  agent: string;
}

// Answers the sign-in flow: exited tells how its terminal command ended (true
// for a zero exit), and cancel cancels it. Then answers once the sign-in has
// ended. With neither, it only waits for the end.
@extension("x-on", #{ machine: "host" })
model ChatSignInAnswerMessage {
  cmd: "chat_sign_in_answer";
  request_id: string;
  host: string;
  agent: string;
  flow: string;
  exited?: boolean;
  cancel?: boolean;
}

// Answers chat_sign_in with the sign-in as it starts, and
// chat_sign_in_answer with it as it ended.
model ChatSignInResultMessage {
  event: "chat_sign_in_result";
  request_id: string;
  sign_in?: ChatSignIn;
  success: boolean;
  error?: string;
}

// Signs out of provider of agent on host, or starts the sign-out
// the person runs in a terminal.
@extension("x-on", #{ machine: "host" })
model ChatSignOutMessage {
  cmd: "chat_sign_out";
  request_id: string;
  host: string;
  agent: string;
}

// Deletes the program of provider that attn downloaded for agent on host, one
// listed with can_remove, and never one installed otherwise.
@extension("x-on", #{ machine: "host" })
model ChatRemoveMessage {
  cmd: "chat_remove";
  request_id: string;
  host: string;
  agent: string;
}

enum ChatInstallPhase { downloading, verifying, succeeded, failed, cancelled }

// One install of a provider's program. message says why it failed.
model ChatInstall {
  provider: string;
  phase: ChatInstallPhase;
  message?: string;
}

// Installs provider's program for agent on host, or joins the
// install already running for it; with cancel, cancels that install. Either
// answers once the install has ended.
@extension("x-on", #{ machine: "host" })
model ChatInstallMessage {
  cmd: "chat_install";
  request_id: string;
  host: string;
  agent: string;
  cancel?: boolean;
}
model ChatInstallResult {
  install: ChatInstall;
  provider: ChatProvider;
}

// Answers chat_install with the install as it ended and the provider as it
// is after it.
model ChatInstallResultMessage {
  event: "chat_install_result";
  request_id: string;
  host: string;
  agent: string;
  install?: ChatInstall;
  provider?: ChatProvider;
  success: boolean;
  error?: string;
}

model TranscriptActivityResult {
  available: boolean;
  modified_at?: string;
  head?: string;
  window?: string;
  error_kind?: MonitorReadErrorKind;
  error?: string;
}

@extension("x-on", #{ session: "session_id" })
model MonitorAssistantWindowMessage { cmd: "monitor_assistant_window"; session_id: SessionID; }
model MonitorAssistantWindowResult { available: boolean; window: string; }

@extension("x-on", #{ session: "session_id" })
model MonitorStateTraceMessage { cmd: "monitor_state_trace"; session_id: SessionID; }
model MonitorStateTraceResult { observations: string; }

@extension("x-on", #{ session: "session_id" })
model MonitorTranscriptPageMessage {
  cmd: "monitor_transcript_page";
  session_id: SessionID;
  forward?: boolean;
  cursor?: string;
  query?: string;
}
model MonitorTranscriptPageResult {
  page?: string;
  error_kind?: MonitorReadErrorKind;
}

@extension("x-on", #{ session: "session_id" })
model MonitorLastAssistantMessage { cmd: "monitor_last_assistant"; session_id: SessionID; }
model MonitorLastAssistantResult { text: string; first_line?: string; }
