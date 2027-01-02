import "@typespec/json-schema";

using TypeSpec.JsonSchema;

// The phone's API. It only grows: scripts/check-home-gateway-compat refuses any
// change that is not a new message, a new optional field or a new enum member,
// unless the change raises HOME_GATEWAY_API_VERSION and
// HOME_GATEWAY_OLDEST_API_VERSION to the new version.
// Retired messages and fields kept only for installed phones carry
// `#deprecated "old phones only, until api <N>; <replacement>"`, which marks
// their generated Rust types `#[deprecated]` and fails
// scripts/check-home-gateway-compat once HOME_GATEWAY_OLDEST_API_VERSION passes N.
// Clients decode an enum member they do not know as unknown.
// Since api 13, a command the home cannot decode gets the error form of its own
// answer, naming the field (terminal_error for a terminal command), and the
// conversation goes on.
// Since api 29, the home sends a message larger than one Cloud Relay frame
// as part frames: 0x05 | last u8 (1 on the message's last part, else 0) |
// a slice of the message's bytes. The phone joins the slices and decodes them
// as one message at the last part. Other frames may come between two parts.
// Since api 32, a phone dismisses an ask without questions with ask_dismiss.
// Since api 34, the phone reads and drives chats: chat_watch, courier_ack,
// courier_close, chat_rows, chat_stop, chat_continue, approval_rules and
// approval_rule_revoke, beside submit_prompt and chat_approve.
// Since api 34, the phone sends a message larger than one frame as part frames
// too, joined at most 8 MiB. Other commands may come between two parts, and
// parts whose last one has not come when the connection ends are dropped.
// Since api 35, submit_prompt says whether words wait for the running turn's end
// and carries pictures of the chat, which the phone reads with chat_picture.
// Since api 36, the phone opens a file that an ask or a chat links, or that a
// seed keeps, with file_open, file_chunk and file_close.
// Since api 37, a session names the bot whose chat it is, and the phone asks
// about seeds and closed sessions it does not hold with seed_lookup and
// sessions_closed.
// Since api 38, the phone shares each chat's unsent message with the apps: the
// home sends chat_drafts and chat_draft, and the phone saves with
// chat_draft_save.
// Since api 39, the phone draws the surfaces that asks and chats link, with
// surface_open, surface_close and surface_action.
// Since api 40, the phone draws a module's chat cards, with card_watch,
// card_unwatch, module_write and module_run.
// Since api 41, seed_lookup also takes seeds by their slugs.
// Since api 42, a chat goes back. Until api 46 it did so with back_to, aside and
// chat_bring_back, which the home now answers with why the phone must update.
// Since api 43, going back can keep a summary: chat_note asks the agent for it,
// and submit_prompt takes it as note.
// Since api 44, the files can go back too: chat_point_files says what that would
// do, and submit_prompt takes restore_files.
// Since api 45, chat_result and the end rows of a chat carry a failure.
// Since api 46, a chat keeps every branch: chat_tree reads its places, and
// submit_prompt, chat_rows, chat_note and chat_point_files take place.
// chat_file_diff reads how one file changes.
// Since api 47, the phone reads its profile's Notebook with notebook_folder and
// notebook_notes, and opens a file there, or what a note links, with file_open.
// Since api 48, the person comments on a file with file_comment and reads its
// comments with file_comments.
// Since api 49, session_files lists the files that a session showed or named,
// and file_open, file_comment and file_comments name one of them by its session
// and its path.
// Since api 50, a session that is a bot's chat has the bot's unread messages and
// the time of its last one.
// Since api 51, the phone sends an agent files from other apps with share_file,
// share_send and share_discard.
// Since api 52, the phone searches its profile's garden with garden_search, for
// the screens of modules that read seeds. A session that is a bot's chat has the
// bot's description, its last message and how much is running for it, and an ask
// names the bot that brought it.
// Since api 53, module_changed names the module's tile screens too, such as a
// bot's details, which the phone shows on a page of their own, and
// sessions_closed_result names the seeds of a bot's closed workers.
// Since api 54, the phone uploads attachments for chats and asks with
// attachment_put and attachment_discard, brings non-image chat files to the
// chat's host with chat_file_bring, and sends ask attachments on ask_answer.
// Since api 55, the phone draws modules that need module API 2.
// Since api 56, sessions says whether the home shows the Board, and a phone gets
// a key of a module's split data only once card_watch wants it.
// Since api 57, share_send names the module whose screen a message comes from.
// Since api 58, sessions carries each chat's standing failure kind, submit_result
// carries a structured failure, and chat_dismiss_failure closes a standing failure.
// Since api 59, sessions carries each session's agent_logo content hash, and
// harness_logo fetches its monochrome PNG by hash.
// Since api 60, the person marks a plan and sends every mark at once with
// plan_review_send. plan_get reads the plan with its last sent review.
// Since api 61, the phone reads a chat's models and agents with chat_models and
// switches them with chat_model.
// Since api 62, the phone draws modules that need module API 3.
// Since api 63, seed_lookup_result and sessions_closed_result say which slugs and
// session references name one item alone, and an ask carries its seed's id.
// Since api 64, the phone draws modules that need module API 4.
// Since api 65, sessions says when the queue holds asks and why each session is
// in it, and the phone settles a session's turn with session_settle.
// Since api 66, sessions carries the order of the queue and who started each
// session, and the phone closes a session and opens it again.
// Since api 67, sessions says whether the profile's queue is folded, and the
// phone folds it with queue_fold_set.
// Since api 68, the phone draws modules that need module API 5.
// Since api 69, a chat's call row says what the person can do with the call, and
// the phone stops one call or moves it to the background.
// Since api 70, a chat's background task also carries can, even when its call
// row is folded or outside the loaded window.
// Since api 71, the phone draws modules that need module API 6.
@jsonSchema
namespace HomeGateway;

const HOME_GATEWAY_API_VERSION = 71;

// The home refuses a hello below it, with a message the phone shows.
const HOME_GATEWAY_OLDEST_API_VERSION = 10;

// The phone opens with hello; the home answers with welcome, then sessions.
model HomeGatewayHello {
  cmd: "hello";
  api: int32;
  device_id: string;
}

// Since api 2: a phone sends ping to learn that its home still answers
// through the Cloud Relay; the home answers pong.
model HomeGatewayPing {
  cmd: "ping";
}

model HomeGatewayPong {
  event: "pong";
}

model HomeGatewayWelcome {
  event: "welcome";
  // min(the phone's api, HOME_GATEWAY_API_VERSION).
  api: int32;
  home_name: string;
  profile: HomeGatewayProfile;
  // Only over a session whose handshake mixed in ML-KEM-768: the key the
  // home seals this pairing's push notes with. It stays the same until the
  // phone pairs again.
  push_key?: HomeGatewayPushKey;
  // Since api 16: this pairing's default push level and pause state.
  push_prefs?: HomeGatewayPushPrefs;
}

// The phone's notification service opens a push note, the base64url of
// id ‖ 12-byte nonce ‖ ChaCha20-Poly1305 ciphertext and tag (no associated
// data), with the key whose id leads it.
model HomeGatewayPushKey {
  // base64url of 8 bytes.
  id: string;
  // base64url of 32 bytes.
  key: string;
}

model HomeGatewayProfile {
  id: string;
  name: string;
}

// The home ends the conversation after sending refused.
model HomeGatewayRefused {
  event: "refused";
  message: string;
}

// Since api 13: the answer to a command with a request_id that this home does
// not serve. cmd names the command.
model HomeGatewayUnserved {
  event: "unserved";
  request_id: string;
  cmd: string;
}

// Since api 13: revokes this phone's pairing with the profile, as Revoke in
// attn → Settings → Phones does: the home stops pushing to the phone and the
// Cloud Relay stops admitting it. The home answers pairing_revoke_result, then
// ends the conversation.
model HomeGatewayPairingRevoke {
  cmd: "pairing_revoke";
  request_id: string;
}

// error is absent on success.
model HomeGatewayPairingRevokeResult {
  event: "pairing_revoke_result";
  request_id: string;
  error?: string;
}

enum HomeGatewaySessionState {
  working,
  waiting,
  needs_approval,
  idle,
  scheduled,
  launching,
  recoverable,
  state_unknown: "unknown",
}

// Since api 22: the delegation role a session was started with.
model HomeGatewayDelegationRole {
  name: string;
  // The attn role it comes from, such as builder; absent for a role of the user's own.
  builtin?: string;
  // The name of the icon chosen for the role; absent while it has none of its own.
  icon?: string;
}

model HomeGatewaySession {
  id: string;
  title: string;
  agent: string;
  state: HomeGatewaySessionState;
  // When the session started waiting on you; set while waiting or needs_approval.
  waiting_since?: utcDateTime;
  // The outpost the session runs on; absent on the home.
  host?: string;
  // True while the outpost the session runs on is unreachable.
  offline: boolean;
  // Since api 4: the session's main terminal, for terminal_attach; absent while it has none.
  terminal_id?: string;
  // Since api 8: the crew member this session belongs to, as an ask names it,
  // and that member's name.
  crew_member?: string;
  crew_member_name?: string;
  // Since api 23: the crew member's mark, one emoji or the name of a built-in
  // icon; absent while it shows the default crew mark or its own drawing.
  crew_member_icon?: string;
  // Since api 23: the crew member's own drawing, a base64 PNG 48 pixels square.
  crew_member_icon_png?: string;
  // Since api 8: true on the profile's Chief.
  chief?: boolean;
  // Since api 22: absent on a session started with no role.
  delegation_role?: HomeGatewayDelegationRole;
  // Since api 11: the step a session's start is at, while it has a launch.
  launch?: HomeGatewayLaunch;
  // Since api 14: the input that brings the session's agent back to its latest
  // output after the phone scrolled it with wheel reports; absent when the
  // agent has none, and the phone sends as many wheel-downs as it sent wheel-ups.
  scroll_to_bottom?: string;
  // Since api 16: the active push notification override governing this phone
  // for this session (phone-scoped beats session-scoped). Absent when none is active.
  push_bell?: HomeGatewayPushBell;
  // Since api 17: true while the session owes you a turn, in any state. The
  // home keeps a session's push notification on the phone until this is false.
  turn_owed?: boolean;
  // Since api 34: chat for a session chat_watch follows.
  kind?: HomeGatewaySessionKind;
  // Since api 34: the name people read for agent, such as Claude Code.
  agent_name?: string;
  // Since api 37: the bot whose chat this session is.
  bot?: string;
  // Since api 50: how many of the bot's messages, open questions and failed
  // routine runs came since you last saw its chat or settled its turn; absent
  // when there are none.
  unread?: int32;
  // Since api 50: when the bot sent its last message; absent while it has none.
  last_line_at?: utcDateTime;
  // Since api 52: what the bot is for, its last message as one plain line, and
  // how many workers and routines are running for it, those that its workers
  // started included; each absent when there is none.
  description?: string;
  last_line?: string;
  running?: int32;
  // Since api 53: the bot that this session is a worker of; absent on a routine run.
  worker_of?: string;
  // Since api 58: why the newest run of this chat failed; absent once another
  // run starts, once dismissed, or for a session that is no chat.
  failure?: HomeGatewayChatFailureKind;
  // Since api 58: why the newest model, harness, effort or mode pick failed;
  // independent of failure, absent once dismissed or superseded by a newer pick.
  pick_failure?: HomeGatewayChatFailureKind;
  // Since api 59: content hash of the session's agent logo, for harness_logo;
  // absent when the agent has no logo.
  agent_logo?: string;
  // Since api 65: why the queue holds the session, where queue_holds_asks is on;
  // absent while the session is not in it.
  needs_you?: HomeGatewayNeedsYou;
  // Since api 66: the session that delegated to this one or started it, in this
  // list, in for_bots or the first of closed_dispatchers. Absent when nobody did.
  dispatcher_session_id?: string;
  // Since api 66: the closed sessions between this one and the next open one
  // above it, the nearest first.
  closed_dispatchers?: HomeGatewayClosedDispatcher[];
}

// Since api 66: a closed session that an open one below it came from, for the
// chain of agents.
model HomeGatewayClosedDispatcher {
  id: string;
  title: string;
  agent: string;
  delegation_role?: HomeGatewayDelegationRole;
  // The one above it: the next entry, or an open session.
  dispatcher_session_id?: string;
}

// Since api 66: what waits for the user in the profile, in the order to take
// it, as the desktop app shows it. A phone keeps this order within a pairing
// and works out none. revision grows with every change, also over a restart of
// the home.
model HomeGatewayQueueOrder {
  revision: safeint;
  places: HomeGatewayQueuePlace[];
}

// A session of sessions, or an open ask that no session holds: one of session_id
// and ask_id. next is where in places the one is that comes after this one, once
// the user is done here; absent when nothing else waits within reach.
model HomeGatewayQueuePlace {
  session_id?: string;
  ask_id?: string;
  next?: int32;
}

// Since api 65: why the queue holds a session.
model HomeGatewayNeedsYou {
  // When its oldest open ask came or its turn opened, whichever is earlier.
  since: utcDateTime;
  // Its open asks, the oldest first.
  asks?: string[];
  // true while session_settle can settle it.
  settles?: boolean;
  // true on a session that the user put at the front of the queue.
  priority?: boolean;
}

// Since api 65: settles a session's turn, as the desktop's Settle does. The home
// answers with session_settle_result; error is absent on success.
model HomeGatewaySessionSettle {
  cmd: "session_settle";
  request_id: string;
  session_id: string;
}

model HomeGatewaySessionSettleResult {
  event: "session_settle_result";
  request_id: string;
  error?: string;
}

// Since api 67: folds the queue of the pairing's profile, or unfolds it, on the
// desktop and on every phone. The home answers with queue_fold_set_result and
// then sends sessions.
model HomeGatewayQueueFoldSet {
  cmd: "queue_fold_set";
  request_id: string;
  fold: boolean;
}

model HomeGatewayQueueFoldSetResult {
  event: "queue_fold_set_result";
  request_id: string;
  error?: string;
}

// Since api 66: closes one session, as the desktop's close does. The sessions
// that it started stay open. The home answers with session_close_result; error is
// absent once the session is closed.
model HomeGatewaySessionClose {
  cmd: "session_close";
  request_id: string;
  session_id: string;
}

model HomeGatewaySessionCloseResult {
  event: "session_close_result";
  request_id: string;
  error?: string;
}

// Since api 66: opens one closed session again with its conversation. The home
// answers with session_reopen_result; error is absent once the session is open.
model HomeGatewaySessionReopen {
  cmd: "session_reopen";
  request_id: string;
  session_id: string;
}

model HomeGatewaySessionReopenResult {
  event: "session_reopen_result";
  request_id: string;
  error?: string;
}

// Since api 59: fetches the monochrome PNG of a harness logo the home offers, by hash.
model HomeGatewayHarnessLogo {
  cmd: "harness_logo";
  request_id: string;
  hash: string;
}

// Since api 59: monochrome black-alpha PNG (72 pixels square, base64) for hash,
// or error when the home offers no harness with that hash.
model HomeGatewayHarnessLogoResult {
  event: "harness_logo_result";
  request_id: string;
  hash: string;
  png_base64?: string;
  error?: string;
}

// Since api 37: which of these ids name a closed session of the paired
// profile. ids are whole session ids.
model HomeGatewaySessionsClosed {
  cmd: "sessions_closed";
  request_id: string;
  ids: string[];
  // Since api 63: short ids, whole ids or prefixes of one, of open and closed
  // sessions. They are answered in resolved alone.
  refs?: string[];
}

// Since api 63: the one session of the paired profile that a reference names. An
// open session goes before the closed ones that the reference also names.
model HomeGatewayResolvedRef {
  ref: string;
  session_id: string;
}

// Since api 53: a closed session that a bot started, and the seed that it worked on.
model HomeGatewayClosedWorker {
  id: string;
  worker_seed: string;
}

// Since api 59: a closed session's agent logo content hash, for harness_logo.
model HomeGatewayClosedLogo {
  id: string;
  agent_logo: string;
}

// error is absent on success. workers names those of closed that a bot started.
// Since api 59, logos carries the agent_logo content hash of each closed session whose harness offers one.
model HomeGatewaySessionsClosedResult {
  event: "sessions_closed_result";
  request_id: string;
  closed: string[];
  workers?: HomeGatewayClosedWorker[];
  logos?: HomeGatewayClosedLogo[];
  // Since api 63: present, even when empty, on success. A reference of refs
  // absent from it names no session or several.
  @extension("x-keeps-empty", true)
  resolved?: HomeGatewayResolvedRef[];
  error?: string;
}

enum HomeGatewaySessionKind {
  terminal,
  chat,
  kind_unknown: "unknown",
}

// Since api 16: phone push notification level for a pairing default or session override.
enum HomeGatewayPushLevel {
  all,
  attention,
  none,
  level_unknown: "unknown",
}

// Since api 16: whether a session push bell applies only to this phone or to all
// phones paired with the profile.
enum HomeGatewayPushBellScope {
  phone,
  session,
  scope_unknown: "unknown",
}

// Since api 16: active push notification override for one session.
model HomeGatewayPushBell {
  level: HomeGatewayPushLevel;
  until?: utcDateTime;
  scope: HomeGatewayPushBellScope;
}

// Since api 16: this phone pairing's default push level and pause state.
model HomeGatewayPushPrefs {
  default_level: HomeGatewayPushLevel;
  paused?: boolean;
  paused_until?: utcDateTime;
  // Since api 24: the profile's rules, shared by every phone paired with it.
  rules?: HomeGatewayPushRules;
}

enum HomeGatewayPushNotify {
  all,
  none,
  roles,
  notify_unknown: "unknown",
}

// Since api 24: which agents of the profile notify its phones. A session's
// push bell overrides them.
model HomeGatewayPushRules {
  notify: HomeGatewayPushNotify;
  // While notify is roles: the roles that notify, from crew (the Chief and
  // crew), orchestrator, builder, pathfinder, prototyper and other.
  roles: string[];
  // Asks notify even from a role left out.
  asks_always: boolean;
}

// Since api 16: sent when this phone pairing's push preferences change.
model HomeGatewayPushPrefsEvent {
  event: "push_prefs";
  push_prefs: HomeGatewayPushPrefs;
}

// Since api 16: sets a push notification override for one session of the pairing's
// profile, scoped to this phone or all phones paired with the profile.
model HomeGatewayPushBellSet {
  cmd: "push_bell_set";
  request_id: string;
  session_id: string;
  level: HomeGatewayPushLevel;
  scope: HomeGatewayPushBellScope;
  until?: utcDateTime;
}

// error is absent on success; the updated effective bell reaches the phone in sessions frames.
model HomeGatewayPushBellSetResult {
  event: "push_bell_set_result";
  request_id: string;
  session_id: string;
  error?: string;
}

// Since api 16: clears a push notification override for one session of the pairing's
// profile at the named scope. Already absent is a successful no-op.
model HomeGatewayPushBellClear {
  cmd: "push_bell_clear";
  request_id: string;
  session_id: string;
  scope: HomeGatewayPushBellScope;
}

model HomeGatewayPushBellClearResult {
  event: "push_bell_clear_result";
  request_id: string;
  session_id: string;
  error?: string;
}

// Since api 28: answers a call a chat of the pairing's profile waits on, as
// the desktop's chat_approve does. A needs_approval push names the call in its
// approval, and always's patterns are the ones that push carries. The home
// answers with chat_approve_result; error is absent on success.
model HomeGatewayChatApprove {
  cmd: "chat_approve";
  request_id: string;
  session_id: string;
  call: string;
  choice: HomeGatewayChatApprovalChoice;
  patterns?: string[];
  // refuse: the person's words, which the agent reads.
  words?: string;
}

enum HomeGatewayChatApprovalChoice { now, session, always, refuse }

model HomeGatewayChatApproveResult {
  event: "chat_approve_result";
  request_id: string;
  error?: string;
}

// Since api 34: follows a chat of the pairing's profile, as the desktop's
// chat_watch does. What changes comes as binary frame 0x03:
// [0x03][id length][courier][n: uint32 BE][flags][load], whose n, fresh flag
// and deflated load main.tsp's ChatWatchMessage defines. The phone picks the
// courier id, 1 to 255 bytes, a new one for each fresh watch on a connection.
// resume is the last n it applied of a courier it goes on with, also over a
// new connection. The home refuses a watch, or ends one, with courier_ended.
model HomeGatewayChatWatch {
  cmd: "chat_watch";
  session_id: string;
  courier: string;
  resume?: int32;
}

// Since api 34: the phone applied every message of the courier through
// applied. The home sends more only while little is unacknowledged.
model HomeGatewayCourierAck {
  cmd: "courier_ack";
  courier: string;
  applied: int32;
}

// Since api 34: the phone no longer shows the chat.
model HomeGatewayCourierClose {
  cmd: "courier_close";
  courier: string;
}

// The courier sends nothing more. With outpost, that outpost became
// unreachable: the phone watches again with resume once the session is no
// longer offline.
model HomeGatewayCourierEnded {
  event: "courier_ended";
  courier: string;
  reason: string;
  outpost?: string;
}

// Since api 34: reads rows of a chat outside its courier: with from and to,
// that range; without from, back from to (or the end) until limit rows; with
// work, the rows a work row stands for; with waiting, only the calls that wait
// on an answer. A read that succeeds answers with binary frame 0x04:
// [0x04][id length][request_id][page], where page is a deflated ChatRowsPage.
model HomeGatewayChatRows {
  cmd: "chat_rows";
  // 1 to 255 bytes.
  request_id: string;
  session_id: string;
  from?: int32;
  to?: int32;
  limit?: int32;
  work?: string;
  waiting?: boolean;
  // Api 42 to 45. The home refuses it.
  #deprecated "old phones only, until api 45; use place"
  aside?: safeint;
  // Since api 46: the rows from the start of the chat to the end of this place;
  // from, to, limit and work then read within them.
  place?: safeint;
}

// Since api 46: reads the places of a chat with branches. chat_rows' binary
// frame answers, with a deflated ChatTree as its page, or chat_rows_result.
model HomeGatewayChatTree {
  cmd: "chat_tree";
  // 1 to 255 bytes.
  request_id: string;
  session_id: string;
}

// A chat_rows read that failed, and why.
model HomeGatewayChatRowsResult {
  event: "chat_rows_result";
  request_id: string;
  error: string;
}

// Since api 34: stops what the phone showed as running when the person
// pressed Stop: target is the chat state's stopTarget. When that already
// ended, the home refuses, and whatever runs now goes on.
model HomeGatewayChatStop {
  cmd: "chat_stop";
  request_id: string;
  session_id: string;
  target: HomeGatewayChatStopTarget;
}

// Since api 69: stops one call of a chat, whose row says stop in can. The run
// goes on. Answers with chat_result.
model HomeGatewayChatCallStop {
  cmd: "chat_call_stop";
  request_id: string;
  session_id: string;
  call: string;
}

// Since api 69: lets the chat's agent go on while the call runs, whose row says
// background in can. Answers with chat_result.
model HomeGatewayChatBackground {
  cmd: "chat_background";
  request_id: string;
  session_id: string;
  call: string;
}

model HomeGatewayChatStopTarget {
  conversation: string;
  entry: safeint;
}

// Since api 34: runs a chat again from where its last run ended without an
// answer.
model HomeGatewayChatContinue {
  cmd: "chat_continue";
  request_id: string;
  session_id: string;
}

enum HomeGatewayChatDismissTarget { run, pick }

// Since api 58: closes the standing failure of a chat. Nothing runs: the next
// message goes on. Answers with chat_result.
model HomeGatewayChatDismissFailure {
  cmd: "chat_dismiss_failure";
  request_id: string;
  session_id: string;
  // "run" (or absent) closes the standing run failure; "pick" closes pick_failure,
  // also while a run is working.
  target?: HomeGatewayChatDismissTarget;
}

// Since api 61: reads the agents and models a chat of the pairing's profile
// can use on its machine, one agent at a time. When agent is absent, answers
// for the agent the chat has picked.
model HomeGatewayChatModels {
  cmd: "chat_models";
  request_id: string;
  session_id: string;
  // Absent: the agent the chat has picked.
  agent?: string;
  // Asks the agent for a newer list after the answer, for the next read. A
  // phone sets it when the user opens the models, not to name the chat's model.
  renew?: boolean;
}

enum HomeGatewayChatAgentStatus {
  ready,
  signed_out,
  unavailable,
  status_unknown: "unknown",
}

model HomeGatewayChatAgent {
  id: string;
  name: string;
  // Content hash for harness_logo; absent when the agent has no logo.
  logo?: string;
}

model HomeGatewayModel {
  id: string;
  name: string;
  efforts: string[];
  default_effort?: string;
  price?: string;
  more?: boolean;
}

model HomeGatewayModelGroup {
  // The payer; absent when the agent has one.
  name?: string;
  // Usage or pricing summary beside the group name, such as "31% of 5 hours"
  // or "$ in / out per million".
  detail?: string;
  // Why no model of this group can be picked.
  unusable?: string;
  models: HomeGatewayModel[];
}

// Answers chat_models; error is absent on success.
model HomeGatewayChatModelsResult {
  event: "chat_models_result";
  request_id: string;
  error?: string;
  // The name of the chat's machine, for "not connected on …".
  machine?: string;
  // Whose models these are.
  agent?: string;
  agents?: HomeGatewayChatAgent[];
  status?: HomeGatewayChatAgentStatus;
  groups?: HomeGatewayModelGroup[];
}

// Since api 61: changes the agent, model, or effort of a chat of the pairing's
// profile, as ChatModelMessage does. Answers with chat_result.
model HomeGatewayChatModel {
  cmd: "chat_model";
  request_id: string;
  session_id: string;
  // Absent when staying on the current agent.
  agent?: string;
  // Empty when keeping the current model and changing only the effort.
  `model`: string;
  effort?: string;
}

// Api 42 to 45. The home refuses it.
#deprecated "old phones only, until api 45; use place"
model HomeGatewayChatBringBack {
  cmd: "chat_bring_back";
  request_id: string;
  session_id: string;
  go_back: safeint;
}

// Since api 43: the chat's agent writes a note of the turns that leave when the
// chat goes on from a place. chat_result carries it. The home refuses it without
// place.
model HomeGatewayChatNote {
  cmd: "chat_note";
  request_id: string;
  session_id: string;
  // Not read beside place.
  #deprecated "old phones only, until api 45; use place"
  back_to: safeint;
  // Since api 46: the note is about the turns of the live branch that the
  // branch to this place does not have.
  place?: safeint;
}

// Since api 44: asks what submit_prompt with restore_files would do to the files
// now. chat_rows' binary frame answers, with a deflated ChatPointFiles as its
// page, or chat_rows_result. Without place and restored, chat_result refuses it.
model HomeGatewayChatPointFiles {
  cmd: "chat_point_files";
  // 1 to 255 bytes beside place or restored.
  request_id: string;
  session_id: string;
  // Not read beside place or restored.
  #deprecated "old phones only, until api 45; use place"
  back_to: safeint;
  // Since api 46: the place that submit_prompt would name.
  place?: safeint;
  // Since api 46: the entry of a ChatUserRow with restored: what its message did.
  restored?: safeint;
}

// Since api 46: reads how one file of chat_point_files' answer changes, with one
// of place and restored as there. chat_rows' binary frame answers, with a
// deflated ChatFileDiff as its page, or chat_rows_result.
model HomeGatewayChatFileDiff {
  cmd: "chat_file_diff";
  // 1 to 255 bytes.
  request_id: string;
  session_id: string;
  place?: safeint;
  restored?: safeint;
  path: string;
}
#deprecated "old phones only, until api 45; chat_point_files answers with chat_rows_page"
model HomeGatewayPointFiles {
  // How many files would change, be made or be removed.
  changes: int32;
  // The lines that going back would add to them and remove from them.
  added: int32;
  removed: int32;
  // How many files and folders stay as they are because attn kept no copy.
  left_out: int32;
}

// Since api 34: lists the approval rules of the pairing's profile.
model HomeGatewayApprovalRules {
  cmd: "approval_rules";
  request_id: string;
}

// Since api 34: deletes one approval rule of the pairing's profile.
model HomeGatewayApprovalRuleRevoke {
  cmd: "approval_rule_revoke";
  request_id: string;
  id: string;
}

// A lasting yes, as main.tsp's ApprovalRule defines it.
model HomeGatewayApprovalRule {
  id: string;
  tool: string;
  pattern: string;
  scope: HomeGatewayApprovalRuleScope;
  // The session it was made in.
  made_in: string;
  made_at: utcDateTime;
}

enum HomeGatewayApprovalRuleScope {
  session,
  always,
  rule_scope_unknown: "unknown",
}

// Answers chat_stop, chat_continue, chat_dismiss_failure, chat_model, chat_bring_back, chat_note,
// chat_point_files, approval_rules and approval_rule_revoke; error is absent on success.
model HomeGatewayChatResult {
  event: "chat_result";
  request_id: string;
  // The details of failure, or its text when it has none.
  error?: string;
  // Retired: no home sends this field. It stays because the Home Gateway API only grows.
  #deprecated "old phones only, until api 55; errors come in chat_result.error and ChatState"
  #suppress "deprecated" "old-phone compat"
  failure?: HomeGatewayChatFailure;
  // approval_rules': oldest first, absent when there are none.
  rules?: HomeGatewayApprovalRule[];
  // chat_note's answer.
  note?: string;
  // chat_point_files'.
  #deprecated "old phones only, until api 45; chat_point_files answers with chat_rows_page"
  #suppress "deprecated" "old-phone compat"
  files?: HomeGatewayPointFiles;
}

enum HomeGatewayChatFailureKind {
  signed_out, key_refused, no_credit, rate_limited, overloaded, model_not_offered,
  context_full, agent_exited, agent_silent, not_started, attn_failed, storage_failed,
  switch_failed, mode_failed,
  failure_unknown: "unknown",
}

// Required on the wire by api 58+ phone clients (submit_result.failure) and api 45+
// chat_result.failure clients. No phone app renders these steps or Retry.
enum HomeGatewayChatFailureStep {
  sign_in, connect, wait, switch_model, choose_model, compact, restart, install, retry, details,
  step_unknown: "unknown",
}

// As main.tsp's ChatFailure. Api 58+ phones word every kind themselves. Api 45–57
// phones display text on chat end rows, and api 58+ phone clients require text and steps.
model HomeGatewayChatFailure {
  kind: HomeGatewayChatFailureKind;
  text: string;
  details?: string;
  steps: HomeGatewayChatFailureStep[];
  `model`?: string;
  limit?: string;
  resets_at?: safeint;
}

// Since api 16: updates this phone pairing's default push level and/or pause state.
// Setting paused to false clears paused_until.
model HomeGatewayPushPrefsSet {
  cmd: "push_prefs_set";
  request_id: string;
  default_level?: HomeGatewayPushLevel;
  paused?: boolean;
  paused_until?: utcDateTime;
  // Since api 24: replaces the profile's rules for every phone paired with it.
  rules?: HomeGatewayPushRules;
}

model HomeGatewayPushPrefsSetResult {
  event: "push_prefs_set_result";
  request_id: string;
  error?: string;
}

// Since api 11: the launch step that runs, or the one that failed with its error.
// step is the step's label, shown as is.
model HomeGatewayLaunch {
  step: string;
  error?: string;
}

// Since api 10: a crew member of the pairing's profile that has no session.
model HomeGatewayCrewMemberBetweenSessions {
  crew_member: string;
  crew_member_name: string;
  // Since api 23: as a session's crew_member_icon and crew_member_icon_png.
  crew_member_icon?: string;
  crew_member_icon_png?: string;
  chief?: boolean;
}

// Every session of the pairing's profile: after welcome, then on each change.
// Since api 10, crew_between_sessions holds the profile's crew members with no session.
// Since api 53, for_bots holds the sessions that work for a bot, its workers and
// routine runs. sessions leaves them out: a phone opens one from the bot's chat or details.
model HomeGatewaySessions {
  event: "sessions";
  sessions: HomeGatewaySession[];
  crew_between_sessions?: HomeGatewayCrewMemberBetweenSessions[];
  for_bots?: HomeGatewaySession[];
  // Since api 56: the built-in Board is on at this home.
  board?: boolean;
  // Since api 65: the queue holds each session once with its open asks, as
  // needs_you says, and the asks that no session holds.
  queue_holds_asks?: boolean;
  // Since api 66, while queue_holds_asks is on.
  queue_order?: HomeGatewayQueueOrder;
  // Since api 67, with queue_order: the profile's queue lists only what waits,
  // without the sessions above it. Its desktop apps and phones share the choice.
  queue_fold?: boolean;
}

// No longer sent: the phone shows no module screens. This message and
// HomeGatewayAttnData, with the types only they use, go with the next change that
// raises HOME_GATEWAY_OLDEST_API_VERSION.
#deprecated "old phones only, until api 36; phone shows no module screens"
model HomeGatewayModuleSources {
  event: "module_sources";
  #suppress "deprecated" "old-phone compat"
  modules: HomeGatewayModule[];
}

#deprecated "old phones only, until api 36; phone shows no module screens"
model HomeGatewayModule {
  name: string;
  version: int32;
  #suppress "deprecated" "old-phone compat"
  screens: HomeGatewayModuleScreen[];
  files: Record<string>;
  // Retired: no home sends this field. It stays because the Home Gateway API only grows.
  #suppress "deprecated" "old-phone compat"
  local_data?: HomeGatewayModuleLocalData[];
}

#deprecated "old phones only, until api 44; module data lives at the home"
enum HomeGatewayModuleDataIn {
  window,
  machine,
}

#deprecated "old phones only, until api 44; module data lives at the home"
model HomeGatewayModuleLocalData {
  name: string;
  in: HomeGatewayModuleDataIn;
}

#deprecated "old phones only, until api 36; phone shows no module screens"
model HomeGatewayModuleScreen {
  name: string;
  script: string;
  place: string;
}

// No longer sent, as HomeGatewayModuleSources says.
#deprecated "old phones only, until api 36; phone shows no module screens"
model HomeGatewayAttnData {
  event: "attn_data";
  changes: HomeGatewayDataChange[];
}

model HomeGatewayDataChange {
  path: string[];
  value?: unknown;
  // Since api 56: the home has a value at path that this phone has not asked
  // for with wants of card_watch. It comes without a value.
  withheld?: boolean;
}

// Since api 10: starts a session for a crew member of the pairing's profile,
// through the same start as attn crew start. crew_member is the name a session or
// a crew_between_sessions entry gives it. Starting a member that is in a session
// or starting starts no second session. The home answers crew_start_result.
model HomeGatewayCrewStart {
  cmd: "crew_start";
  request_id: string;
  crew_member: string;
}

// error is the home's reason and is absent on success; the member's session
// reaches the phone as sessions frames.
model HomeGatewayCrewStartResult {
  event: "crew_start_result";
  request_id: string;
  crew_member: string;
  error?: string;
}

// Since api 3: the profile's asks, one ask per frame, because an ask's markdown
// alone may fill a frame. After welcome and on each change the home sends an
// ask event for each ask that is new or changed, then asks with every ask's id:
// the open asks oldest first, then the asks answered in the last day.
model HomeGatewayAsks {
  event: "asks";
  ids: string[];
}

model HomeGatewayAskEvent {
  event: "ask";
  ask: HomeGatewayAsk;
}

// Api 9 to 54: replaced by seed_lookup.
#deprecated "old phones only, until api 54; use seed_lookup"
model HomeGatewayAskSeedMentions {
  cmd: "ask_seed_mentions";
  request_id: string;
  ask_id: string;
}

#deprecated "old phones only, until api 54; use seed_lookup"
model HomeGatewaySeedMention {
  text: string;
  seed_id: string;
}

#deprecated "old phones only, until api 54; use seed_lookup"
model HomeGatewayAskSeedMentionsResult {
  event: "ask_seed_mentions_result";
  request_id: string;
  #suppress "deprecated" "old-phone compat"
  mentions: HomeGatewaySeedMention[];
  error?: string;
}

enum HomeGatewayAskQuestionKind {
  one,
  any,
  text,
  file,
  number,
  kind_unknown: "unknown",
}

enum HomeGatewayAskWhenOp {
  eq,
  neq,
  op_unknown: "unknown",
}

model HomeGatewayAskWhen {
  key: string;
  `op`: HomeGatewayAskWhenOp;
  value: string;
}

model HomeGatewayAskNumberSpec {
  integer?: boolean;
  min?: float64;
  max?: float64;
}

model HomeGatewayAskChoice {
  label: string;
  description?: string;
}

// recommended names a choice label; on a text or number question it is a suggested answer.
// Since api 15: when holds conditions (ANDed) under which the question is active,
// and number holds constraints for a number question.
model HomeGatewayAskQuestion {
  key: string;
  kind: HomeGatewayAskQuestionKind;
  prompt: string;
  context?: string;
  choices: HomeGatewayAskChoice[];
  recommended?: string;
  default?: HomeGatewayAskDefault;
  when?: HomeGatewayAskWhen[];
  number?: HomeGatewayAskNumberSpec;
}

// The choice the agent goes with when no answer has come by due_at.
model HomeGatewayAskDefault {
  choice: string;
  due_at: utcDateTime;
}

// An ask reads as its parts in order: markdown, or one question. Images in the
// markdown load through ask_image with their src as written. An amendment the
// agent added later is a markdown part with the time it was added.
model HomeGatewayAskPart {
  markdown?: string;
  question?: HomeGatewayAskQuestion;
  amended_at?: utcDateTime;
}

// picked holds choice labels; other is your own choice on a one or any
// question; text answers a text question; condition qualifies a pick.
// attachment_names name the files attached to a file question.
model HomeGatewayAskAnswer {
  key: string;
  picked: string[];
  other?: string;
  text?: string;
  condition?: string;
  attachment_names?: string[];
  // Since api 54: finalized ask attachment ids answering a file question.
  attachments?: string[];
  // Since api 20: the artifact whose proposed answer you took, unchanged,
  // and the version it showed.
  artifact?: HomeGatewayAskAnswerArtifact;
}

model HomeGatewayAskAnswerArtifact {
  artifact_id: string;
  version: int32;
}

// attachment_names are the names of the files the answer carried.
model HomeGatewayAskReply {
  answers: HomeGatewayAskAnswer[];
  note?: string;
  attachment_names?: string[];
  answered_at: utcDateTime;
  // Since api 32: you dismissed the ask and sent nothing.
  dismissed?: boolean;
}

// The earlier ask this one follows. subject, answer and answered_at are
// absent when the earlier ask was already gone when this one opened, and answer
// and answered_at when you dismissed it; answer is markdown.
model HomeGatewayAskThread {
  ask_id: string;
  subject?: string;
  answer?: string;
  answered_at?: utcDateTime;
  // Since api 44 (additive; absent on earlier api 44 homes): the MCP client that
  // answered in its own name; absent when the answer is yours.
  answered_by?: string;
}

// too_large_bytes is set, and parts left empty, when the ask does not fit one
// frame of max_frame_bytes; answer it on the computer.
model HomeGatewayAsk {
  id: string;
  session_id: string;
  subject: string;
  parts: HomeGatewayAskPart[];
  created_at: utcDateTime;
  seed_slug?: string;
  seed_title?: string;
  // Since api 63: the seed that seed_slug and seed_title describe, also on an
  // ask that is too large for one frame.
  seed_id?: string;
  crew_member?: string;
  chief?: boolean;
  re?: HomeGatewayAskThread;
  reply?: HomeGatewayAskReply;
  too_large_bytes?: int32;
  max_frame_bytes?: int32;
  // Since api 10: no agent takes the answer, as the desktop's ask says. An
  // answer with to_chief goes to the profile's Chief instead.
  stranded?: boolean;
  // Since api 10 (additive; absent on earlier api 10 homes): the files the
  // ask's links name, by the link destination as written. A phone shows each as
  // its machine and path, because it opens no file.
  files?: HomeGatewayAskFile[];
  // Since api 10 (additive; absent on earlier api 10 homes): where each shell
  // command block that names a place runs, by that place as written after the
  // block's language.
  commands?: HomeGatewayAskFile[];
  // Retired: no home sends it. It stays because this API only grows; drop it
  // when HOME_GATEWAY_API_VERSION next breaks older phones.
  #deprecated "old phones only, until api 35; views were deleted"
  views?: string[];
  // Since api 10 (additive; absent on earlier api 10 homes): where a shell
  // command block that names no place runs.
  runs_at?: HomeGatewayAskPlace;
  // Since api 18 (additive; absent on earlier api 18 homes): each shell
  // command block, numbered from 1 in reading order through all the ask's
  // parts, with what the agent gets when it runs and every run so far. A phone
  // shows Run on a block only when the home sends this.
  command_blocks?: HomeGatewayAskCommandBlock[];
  // Since api 52: the bot that asks, in its own chat, in a routine's, or for one
  // of its workers. The ask is answered in that bot's chat.
  bot?: string;
  // Since api 53: the name of the bot's routine whose own chat asks; absent on
  // every other ask.
  routine?: string;
}

model HomeGatewayAskFile {
  text: string;
  machine: string;
  path: string;
}
model HomeGatewayAskPlace {
  machine: string;
  path: string;
}

// Answers an ask through the same path as the desktop. The home answers with
// ask_answer_result; error is absent on success.
model HomeGatewayAskAnswerCommand {
  cmd: "ask_answer";
  request_id: string;
  ask_id: string;
  answers: HomeGatewayAskAnswer[];
  note?: string;
  // Since api 10: send the answer to the profile's Chief, because the ask is
  // stranded; the desktop's ask_answer to_chief says what refuses it.
  to_chief?: boolean;
  // Since api 21: each artifact of the ask you opened on this phone, at the
  // version it last showed; the agent reads them with the answer.
  artifacts_seen?: HomeGatewayAskAnswerArtifact[];
  // Since api 54: finalized ask attachment ids on the reply note.
  attachments?: string[];
}

model HomeGatewayAskAnswerResult {
  event: "ask_answer_result";
  request_id: string;
  ask_id: string;
  error?: string;
  // Additive: true when the ask was already answered, withdrawn, or no longer in this profile.
  gone?: boolean;
}

// Since api 32: clears an ask without questions and sends nothing, as the
// desktop's ask_dismiss does. The home answers with ask_dismiss_result; error is
// absent on success.
model HomeGatewayAskDismissCommand {
  cmd: "ask_dismiss";
  request_id: string;
  ask_id: string;
}

model HomeGatewayAskDismissResult {
  event: "ask_dismiss_result";
  request_id: string;
  ask_id: string;
  error?: string;
  // true when the ask was already answered, withdrawn, or no longer in this profile.
  gone?: boolean;
}

// Reads one chunk of an ask's image, from offset. The home answers with
// ask_image_chunk, or ask_image_error naming the image and the reason. Every
// chunk but the last holds the same number of bytes, so after the first chunk
// a phone can ask for the rest at once; the chunks it has asked for and not
// received are its credit. Since api 5, src has each HTML character reference
// decoded once, as the ask's markdown means it, and the home reads exactly that
// image.
model HomeGatewayAskImage {
  cmd: "ask_image";
  request_id: string;
  ask_id: string;
  src: string;
  offset: int32;
}

// size is the whole image's size in bytes; data_base64 holds the chunk.
model HomeGatewayAskImageChunk {
  event: "ask_image_chunk";
  request_id: string;
  offset: int32;
  size: int32;
  mime_type: string;
  data_base64: string;
}

model HomeGatewayAskImageError {
  event: "ask_image_error";
  request_id: string;
  message: string;
}

// Since api 35: reads one chunk of a picture a person sent to a chat, by the id
// in the chat's rows, from offset. The home answers with chat_picture_chunk, or
// chat_picture_error for a picture that is not in this chat. Chunks follow
// ask_image's rule: every chunk but the last holds the same number of bytes.
model HomeGatewayChatPicture {
  cmd: "chat_picture";
  request_id: string;
  session_id: string;
  picture_id: string;
  offset: int32;
}

// size is the whole picture's size in bytes; data_base64 holds the chunk.
model HomeGatewayChatPictureChunk {
  event: "chat_picture_chunk";
  request_id: string;
  offset: int32;
  size: int32;
  mime_type: string;
  data_base64: string;
}

model HomeGatewayChatPictureError {
  event: "chat_picture_error";
  request_id: string;
  message: string;
}

// Since api 38: every unsent message of the profile's chats, once in each
// conversation, after welcome. A chat that is not in it has none.
model HomeGatewayChatDrafts {
  event: "chat_drafts";
  drafts: HomeGatewayChatDraft[];
}

// Since api 38: one chat's unsent message, after each save of it, the phone's
// own included.
model HomeGatewayChatDraftChanged {
  event: "chat_draft";
  draft: HomeGatewayChatDraft;
}

// text is the Markdown that submit_prompt takes, and names the pictures by
// their place, as [Picture 1]. Both are empty once the message is sent or
// emptied. generation rises with each save.
model HomeGatewayChatDraft {
  session_id: string;
  generation: int32;
  text: string;
  pictures: HomeGatewayChatDraftPicture[];
}

model HomeGatewayChatDraftPicture {
  id: string;
  width: int32;
  height: int32;
}

// Since api 38: saves the whole message, one generation after the last one the
// phone knows. pictures holds the ids of pictures of this chat.
model HomeGatewayChatDraftSave {
  cmd: "chat_draft_save";
  request_id: string;
  session_id: string;
  generation: int32;
  text: string;
  pictures: string[];
}

// error is absent on success. stale says that the home holds the draft at
// generation or later, and kept it. closed says that the chat is gone, and its
// draft with it.
model HomeGatewayChatDraftSaveResult {
  event: "chat_draft_save_result";
  request_id: string;
  generation: int32;
  stale?: boolean;
  closed?: boolean;
  error?: string;
}

// Where the phone shows the link it follows: an ask, one message of a chat's
// agent, a seed, a surface, a module's card or the Notebook. Exactly one of
// ask_id, session_id, seed_id, surface_id, module and notebook is set.
// entry_id goes with session_id: the message's id in the chat's rows. Since
// api 49, session_id without entry_id says that the target is the path of one
// of that session's session_files.
model HomeGatewayFileShownBy {
  ask_id?: string;
  session_id?: string;
  entry_id?: string;
  seed_id?: string;
  // Since api 39: the target is the src of one of the surface's media nodes, or
  // the file prop of one of its nodes.
  surface_id?: string;
  // Since api 40: with module_data, the surface is the one that module keeps in
  // its data of that name, and the target is as with surface_id. Without it, the
  // target is the src of a picture that the module's script draws, a file of the
  // module's own, and the phone must be watching the module with card_watch.
  module?: string;
  module_data?: string;
  // Since api 47: the path of the note whose link is the target, or empty when
  // the target is the path of an entry that the home listed. The home resolves
  // the link from the note's folder, and opens nothing hidden or outside the
  // Notebook of the pairing's profile.
  notebook?: string;
}

// Since api 36: opens the file behind a link. The phone names the link and never
// a path: target is the link's target decoded once, as the markdown means it.
// The home looks for that link in what the agent wrote there and works out the
// path itself. In a seed, target is the name of one of the seed's own files,
// linked or not.
// The home answers with file_opened, or file_error with a sentence for the
// person.
model HomeGatewayFileOpen {
  cmd: "file_open";
  request_id: string;
  shown_by: HomeGatewayFileShownBy;
  target: string;
}

// How a phone can show a file. text also holds what a browser would run, such
// as HTML and SVG: a phone shows its source. other opens in no viewer of attn.
enum HomeGatewayFileKind {
  picture,
  video,
  pdf,
  markdown,
  text,
  other,
  kind_unknown: "unknown",
}

// file names the opened file on this connection only, until file_close. bytes
// and version are of what file_chunk sends: for a large picture that is a
// smaller copy. A phone that lost its connection opens the link again, and may
// go on from where it was when version is the same. copy_made_at is set when
// this is the home's copy of the file, which is gone or whose machine cannot be
// reached.
model HomeGatewayFileOpened {
  event: "file_opened";
  request_id: string;
  file: string;
  name: string;
  kind: HomeGatewayFileKind;
  media_type: string;
  bytes: safeint;
  version: string;
  copy_made_at?: utcDateTime;
  // Since api 47: the file's path in the Notebook, when it was opened there.
  notebook_path?: string;
  // Since api 49: the file's path among session_files of the session that showed
  // it, by which comments name it.
  session_path?: string;
}

// Reads length bytes of an opened file from offset: at least 1, and no more than
// one frame carries. The home answers with binary frame 0x06:
// [0x06][id length][request_id][the bytes], or with file_error when the file
// changed since it was opened. A phone may have several reads on their way.
model HomeGatewayFileChunk {
  cmd: "file_chunk";
  // 1 to 255 bytes.
  request_id: string;
  file: string;
  offset: safeint;
  length: int32;
}

// The phone has read the file or no longer wants it.
model HomeGatewayFileClose {
  cmd: "file_close";
  file: string;
}

model HomeGatewayFileError {
  event: "file_error";
  request_id: string;
  message: string;
}

// Since api 47: lists one folder of the Notebook of the pairing's profile. An
// empty folder is the Notebook itself. The home answers with notebook_result:
// folders first, then by name.
model HomeGatewayNotebookFolder {
  cmd: "notebook_folder";
  request_id: string;
  folder: string;
}

// Since api 47: finds the notes whose path or title holds every one of words,
// those with the words in their name or title first, then the latest changed.
// Without words, these are the notes that changed last. The home answers with
// notebook_result.
model HomeGatewayNotebookNotes {
  cmd: "notebook_notes";
  request_id: string;
  words: string;
}

// path is from the Notebook's root. title is a note's first heading, absent
// when it has none.
model HomeGatewayNotebookEntry {
  path: string;
  is_folder: boolean;
  title?: string;
  changed_at?: utcDateTime;
}

// more says that the home left entries out. error is absent on success.
model HomeGatewayNotebookResult {
  event: "notebook_result";
  request_id: string;
  entries: HomeGatewayNotebookEntry[];
  more: boolean;
  error?: string;
}

// Since api 49: lists the files that an open session edited, opened, sent or
// named, those on its own machine that are still there, without hidden files and
// other profiles' Notebooks. file_open takes each of them with session_id alone
// and its path as target. The home answers with session_files_result.
model HomeGatewaySessionFiles {
  cmd: "session_files";
  request_id: string;
  session_id: string;
}

enum HomeGatewaySessionFileUse {
  edited,
  shown,
  named,
  use_unknown: "unknown",
}

model HomeGatewaySessionFile {
  path: string;
  how: HomeGatewaySessionFileUse;
  at: utcDateTime;
}

// The files come with the latest first. folder is where the session works:
// relative paths in what it writes are from there. more says that the home left
// files out. error is absent on success.
model HomeGatewaySessionFilesResult {
  event: "session_files_result";
  request_id: string;
  folder: string;
  files: HomeGatewaySessionFile[];
  more: boolean;
  error?: string;
}

// Since api 48: the person's comment on a file, which shown_by and target name
// as file_open does. A note of the Notebook is named by its own path, with an
// empty notebook. id names the comment for good: the home keeps one comment for
// each id, so a phone that got no answer sends the same message again. passage
// is the part of the file that the comment is about, as the file has it, and
// absent for the whole file. is_passage_unique says that the phone read the
// whole file and that it holds the passage once. The home answers with
// file_comment_result.
model HomeGatewayFileCommentCommand {
  cmd: "file_comment";
  request_id: string;
  id: string;
  shown_by: HomeGatewayFileShownBy;
  target: string;
  text: string;
  passage?: string;
  is_passage_unique?: boolean;
}

// sent_to names the agents that get the comment. is_on_passage says that the
// comment stands at its passage. Otherwise it is about the whole file and quotes
// the passage, if it has one. is_on_file is false when the home cannot keep
// comments on such a file, so only the agents have it. error is absent on
// success. With an error, the phone sends the comment again under the same id,
// or gives it up. The comment may already stand on the note.
model HomeGatewayFileCommentResult {
  event: "file_comment_result";
  request_id: string;
  sent_to: string[];
  is_on_passage: boolean;
  is_on_file: boolean;
  error?: string;
}

// Since api 48: reads the comments on a file, named as in file_comment. The home
// answers with file_comments_result.
model HomeGatewayFileComments {
  cmd: "file_comments";
  request_id: string;
  shown_by: HomeGatewayFileShownBy;
  target: string;
}

model HomeGatewayFileCommentMessage {
  id: string;
  by: string;
  is_user: boolean;
  text: string;
  at: utcDateTime;
}

// quote is the passage, empty for the whole file. is_passage_gone says that the
// file no longer holds it.
model HomeGatewayFileCommentThread {
  id: string;
  quote: string;
  is_passage_gone: boolean;
  is_resolved: boolean;
  messages: HomeGatewayFileCommentMessage[];
}

// goes_to names the agents that a comment would reach now. Without one,
// no_receiver says why nobody can get it. error is absent on success.
model HomeGatewayFileCommentsResult {
  event: "file_comments_result";
  request_id: string;
  threads: HomeGatewayFileCommentThread[];
  goes_to: string[];
  no_receiver?: string;
  error?: string;
}

// Since api 60: a plan that the person can mark. Exactly one of the two is set:
// seed_id for the body of a seed, note for a Markdown note by the path of the
// entry that the home listed.
model HomeGatewayPlan {
  seed_id?: string;
  note?: string;
}

enum HomeGatewayPlanMarkKind {
  change,
  remove,
  question,
  kind_unknown: "unknown",
}

// What the person wants of one paragraph. quote is that paragraph as the
// Markdown has it, and line the line of the plan's text that it starts at. The
// phone makes the id, which names the mark for good.
model HomeGatewayPlanMark {
  id: string;
  kind: HomeGatewayPlanMarkKind;
  quote: string;
  line: int32;
  text: string;
}

// answer is absent until the agent answers the mark. needs_user says that the
// answer leaves something for the person to settle.
model HomeGatewaySentPlanMark {
  mark: HomeGatewayPlanMark;
  answer?: string;
  needs_user: boolean;
}

// The last review the person sent. text is the plan as the person read it.
model HomeGatewayPlanReview {
  text: string;
  sent_at: utcDateTime;
  marks: HomeGatewaySentPlanMark[];
}

// Since api 60: reads a plan as Markdown, whatever the home stores it as. The
// home answers with plan_read.
model HomeGatewayPlanGet {
  cmd: "plan_get";
  request_id: string;
  plan: HomeGatewayPlan;
}

// goes_to names the agent that would get a review now. Without one, no_receiver
// says why nobody can. error is absent on success.
model HomeGatewayPlanRead {
  event: "plan_read";
  request_id: string;
  title: string;
  text: string;
  goes_to: string;
  no_receiver?: string;
  review?: HomeGatewayPlanReview;
  error?: string;
}

// Since api 60: sends every mark on a plan to its agent as one message. text is
// the plan as the person read it. The phone makes the id. Sent again under the
// same id, a review reaches the agent once. While a mark of the review before
// has no answer, the home adds the marks to that review and keeps its text.
// Otherwise it starts a new one, which keeps the marks that still need the
// person. settles names the ones that this review replies to, which go away.
model HomeGatewayPlanReviewSend {
  cmd: "plan_review_send";
  request_id: string;
  id: string;
  plan: HomeGatewayPlan;
  text: string;
  marks: HomeGatewayPlanMark[];
  settles: string[];
}

// error is absent on success.
model HomeGatewayPlanReviewSendResult {
  event: "plan_review_send_result";
  request_id: string;
  sent_to: string;
  error?: string;
}

// Since api 60: an agent answered a mark on this plan. A phone that shows the
// plan reads it again with plan_get.
model HomeGatewayPlanReviewChanged {
  event: "plan_review_changed";
  plan: HomeGatewayPlan;
}

// Since api 18: reads one chunk of an artifact an ask links as
// attn://artifact/<id>, from offset: of version, or of the latest version when
// version is absent. The home answers with artifact_chunk, or artifact_error
// when artifacts are off on the home or the artifact is withdrawn, unknown or
// in another profile. Chunks follow ask_image's rule: every chunk but the last
// holds the same number of bytes.
model HomeGatewayArtifactGet {
  cmd: "artifact_get";
  request_id: string;
  artifact_id: string;
  version?: int32;
  offset: int32;
}

// version is the version the chunk belongs to; size and sha256 (hex) are that
// version's whole bytes, which the phone checks once it has them all. width is
// the version's design width, absent when the publisher gave none. policy is the
// Content-Security-Policy the artifact runs under.
model HomeGatewayArtifactChunk {
  event: "artifact_chunk";
  request_id: string;
  artifact_id: string;
  version: int32;
  offset: int32;
  size: int32;
  sha256: string;
  width?: int32;
  policy: string;
  data_base64: string;
}

model HomeGatewayArtifactError {
  event: "artifact_error";
  request_id: string;
  artifact_id: string;
  message: string;
}

// One shell command block of an ask. machine and path are where it runs. shell
// names the shell the block runs in when the block names one; tail says the
// agent also gets its last lines, and file names the file it makes, which the
// agent also gets.
model HomeGatewayAskCommandBlock {
  index: int32;
  machine: string;
  path: string;
  shell?: string;
  tail?: boolean;
  file?: string;
  runs?: HomeGatewayAskCommandRun[];
}

enum HomeGatewayAskCommandRunState {
  running,
  ended,
  refused,
  not_ended,
  run_unknown: "unknown",
}

// One run of a block. exit_code is the status of the line's last statement. A
// refused run never ran, and why says why. A run not_ended was still running
// when the ask was answered or attn restarted, or attn could not tell whether it
// ran.
model HomeGatewayAskCommandRun {
  run: int32;
  machine: string;
  state: HomeGatewayAskCommandRunState;
  exit_code?: int32;
  duration_ms?: int32;
  why?: string;
}

// Since api 18: runs block index of an open ask in a shell the home opens on the
// block's machine, at cols x rows, and answers ask_command_open_result. A block
// whose shell from an earlier run is still open runs nothing: the result names
// that shell with shown.
model HomeGatewayAskCommandOpen {
  cmd: "ask_command_open";
  request_id: string;
  ask_id: string;
  index: int32;
  cols: int32;
  rows: int32;
}

// error is absent on success. The phone attaches terminal_id with terminal_attach.
model HomeGatewayAskCommandOpenResult {
  event: "ask_command_open_result";
  request_id: string;
  ask_id: string;
  index: int32;
  terminal_id?: string;
  machine?: string;
  path?: string;
  shown?: boolean;
  error?: string;
}

// Since api 18: a phone holds an artifact open from artifact_open until
// artifact_close or the end of the conversation. The home answers artifact_open
// with artifact_changed for the artifact as it is, and sends artifact_changed
// again each time a version is published or the artifact is withdrawn. An
// artifact the phone may not read gets no answer.
model HomeGatewayArtifactOpen {
  cmd: "artifact_open";
  artifact_id: string;
}

model HomeGatewayArtifactClose {
  cmd: "artifact_close";
  artifact_id: string;
}

// Since api 39: a phone holds a session surface open from surface_open until
// surface_close or the end of the conversation. The home answers surface_open
// with surface_changed, and sends surface_changed again each time the surface
// changes or closes.
model HomeGatewaySurfaceOpen {
  cmd: "surface_open";
  surface: string;
}

model HomeGatewaySurfaceClose {
  cmd: "surface_close";
  surface: string;
}

// The whole surface as it is now. nodes holds every node by its id, as
// {k, p?, parent, at}: siblings share a parent, "" for the top, and sort by at,
// then by id. nodes is absent when the surface is closed, off or too large.
model HomeGatewaySurfaceChanged {
  event: "surface_changed";
  surface: string;
  title?: string;
  nodes?: Record<unknown>;
  // The profile has no such surface: it closed, or it never was.
  closed?: boolean;
  // An older home runs no surfaces. Homes of this version never send it.
  off?: boolean;
  // The size of the surface's message, which is too large to send.
  too_large_bytes?: int32;
}

// Runs what a node's event names, as the desktop does. args holds the event's
// fields. The home answers with surface_action_result.
model HomeGatewaySurfaceAction {
  cmd: "surface_action";
  request_id: string;
  run_id: string;
  surface: string;
  node_id: string;
  action: string;
  args: Record<unknown>;
}

// ok: the agent or its script has it. refused: it declined, and reason says why.
// unknown: the script ended before it answered, so it may have acted.
enum HomeGatewayActionOutcome {
  ok,
  refused,
  outcome_unknown: "unknown",
}

// Either outcome or error is set. With error the home ran nothing.
model HomeGatewaySurfaceActionResult {
  event: "surface_action_result";
  request_id: string;
  outcome?: HomeGatewayActionOutcome;
  reason?: string;
  error?: string;
}

// Since api 40: a phone watches a module from card_watch until card_unwatch or
// the end of the conversation, while it shows one of the module's chat cards.
// The home answers card_watch with module_changed for the module and for attn's
// own data, named "attn", then sends what changes in either. subjects holds the
// subjects of the cards shown: attn's data has the versions of a bot or an
// automation only while one names it. A card_watch for a module already watched
// replaces its subjects.
// Since api 56, wants holds the keys of the module's split data that the phone
// reads, each as the data's name and the key. The home sends the others as
// withheld. wants replaces what an earlier card_watch wanted, too.
model HomeGatewayCardWatch {
  cmd: "card_watch";
  module: string;
  subjects?: unknown[];
  wants?: string[][];
}

model HomeGatewayCardUnwatch {
  cmd: "card_unwatch";
  module: string;
}

// A chat screen draws with script or shows the surface that the module's data
// keeps under the name surface.
model HomeGatewayCardScreen {
  name: string;
  script?: string;
  surface?: string;
}

model HomeGatewayCardSource {
  version: int32;
  files: Record<string>;
  screens: HomeGatewayCardScreen[];
  // Retired: no home sends this field. It stays because the Home Gateway API only grows.
  #deprecated "old phones only, until api 44; module data lives at the home"
  #suppress "deprecated" "old-phone compat"
  local_data?: HomeGatewayModuleLocalData[];
}

// source is absent when it did not change. With reset, changes holds the whole
// data and the phone drops what it held for the module before. A change's path
// starts with the module's name, or with "attn"; without a value it removes.
model HomeGatewayModuleChanged {
  event: "module_changed";
  module: string;
  source?: HomeGatewayCardSource;
  reset: boolean;
  changes: HomeGatewayDataChange[];
  // No version of the module runs: it is gone or stopped.
  gone?: boolean;
}

// Writes one path of a module's data, or removes it without a value. path
// starts with the data's name. The home answers with module_result.
model HomeGatewayModuleWrite {
  cmd: "module_write";
  request_id: string;
  module: string;
  path: string[];
  value?: unknown;
}

// Runs a command for a card of module: one of attn's, whose name has a dot, or
// one that the module declares. Older phones send unprompted, which the home
// ignores. confirmed says that the person agreed to the confirm of an earlier
// answer. The home answers with module_result.
model HomeGatewayModuleRun {
  cmd: "module_run";
  request_id: string;
  run_id: string;
  module: string;
  command: string;
  args: Record<unknown>;
  #deprecated "old phones only, until api 41; module commands need no press"
  unprompted?: boolean;
  confirmed?: boolean;
}

// What the phone asks the person before it runs the command with confirmed.
model HomeGatewayCardConfirm {
  title: string;
  lead: string;
  yes: string;
}

// What the phone opens once the command ran.
model HomeGatewayCardOpens {
  session?: string;
  url?: string;
}

// The home ran nothing when it answers with confirm.
model HomeGatewayModuleResult {
  event: "module_result";
  request_id: string;
  outcome?: HomeGatewayActionOutcome;
  reason?: string;
  result?: unknown;
  confirm?: HomeGatewayCardConfirm;
  opens?: HomeGatewayCardOpens;
}

// version is the latest version.
model HomeGatewayArtifactChanged {
  event: "artifact_changed";
  artifact_id: string;
  version: int32;
  withdrawn?: boolean;
  // Since api 19: whether comments on the artifact have someone to receive
  // them: the tender of the seed that owns it, or the session that published
  // its latest version. Without one the phone offers no comment mode.
  receiver?: boolean;
}

// Since api 19: a box in CSS pixels of the window the artifact was seen in.
model HomeGatewayArtifactBox {
  x: int32;
  y: int32;
  width: int32;
  height: int32;
}

model HomeGatewayArtifactWindow {
  width: int32;
  height: int32;
}

// text, path and box are the picked element's as the artifact's page reported
// them; words are what the user typed in the phone's own box.
model HomeGatewayArtifactComment {
  version: int32;
  text: string;
  path: string;
  box: HomeGatewayArtifactBox;
  words: string;
}

// Since api 19: the user's comments on spots of versions of an artifact, each
// on the version it was picked on, seen in window. The home types them as one message to the artifact's receiver and
// answers artifact_comment_result; error is absent on success.
model HomeGatewayArtifactCommentCommand {
  cmd: "artifact_comment";
  request_id: string;
  artifact_id: string;
  window: HomeGatewayArtifactWindow;
  comments: HomeGatewayArtifactComment[];
}

model HomeGatewayArtifactCommentResult {
  event: "artifact_comment_result";
  request_id: string;
  artifact_id: string;
  error?: string;
}

// Since api 4: a phone opens a session's terminal with terminal_attach. The
// home answers terminal_screen, then the terminal's output as binary frames:
// 0x01 | id_len u8 | terminal_id | seq u32 BE | bytes. The home sends output
// only while the phone's credit allows; the phone grants credit with the
// attach and with terminal_credit as it renders. Credit counts terminal bytes:
// a screen's decoded ANSI and each frame's output bytes. A screen waits until
// the credit covers the largest Home Gateway message (65,514 bytes).
model TerminalAttach {
  cmd: "terminal_attach";
  terminal_id: string;
  // The size the phone asks for; it applies while the phone owns the size.
  cols: int32;
  rows: int32;
  // Bytes of screen and output the home may send before the next terminal_credit.
  credit: int32;
}

model TerminalCredit {
  cmd: "terminal_credit";
  terminal_id: string;
  bytes: int32;
}

model TerminalDetach {
  cmd: "terminal_detach";
  terminal_id: string;
}

// Keys the user pressed; makes the phone the size owner.
model TerminalInput {
  cmd: "terminal_input";
  terminal_id: string;
  data: string;
}

model TerminalResize {
  cmd: "terminal_resize";
  terminal_id: string;
  cols: int32;
  rows: int32;
}

// Makes the phone the size owner: the PTY takes the phone's size, and every
// other client shows it scaled until one of them claims it back.
model TerminalFocus {
  cmd: "terminal_focus";
  terminal_id: string;
}

// The home pastes text into the session's agent and presses Enter, when the
// agent is at a turn boundary. A chat takes the text once for each request_id,
// into the turn it runs, and compacts itself on a lone /compact.
model SubmitPrompt {
  cmd: "submit_prompt";
  request_id: string;
  session_id: string;
  text: string;
  // Since api 35: a working chat takes the text after its turn. Terminals
  // ignore it.
  after_turn?: boolean;
  // Since api 35: the ids of pictures of this chat that go with the text, in
  // order. The text may be empty beside them.
  pictures?: string[];
  // Api 42 to 45. The home refuses it without place.
  #deprecated "old phones only, until api 45; use place"
  back_to?: safeint;
  // Since api 46: the place of a chat with branches that the text follows, 0 for
  // the start.
  place?: safeint;
  // Since api 43: with place, what the agent gets of the turns that
  // leave.
  note?: string;
  // Since api 44: with place, the files go back too.
  restore_files?: boolean;
}

model SubmitResult {
  event: "submit_result";
  request_id: string;
  delivered: boolean;
  // Why the text was not delivered.
  message?: string;
  // Since api 58: why a chat refused the text, when it carries a structured failure.
  failure?: HomeGatewayChatFailure;
}

// Since api 51: one chunk of a file that the phone is about to share, from
// offset. share_id and file_id are UUIDs that the phone makes. A chunk that the
// home already has is taken again, and offset may not leave a gap. is_last marks
// the last chunk. The home answers with share_file_result.
model HomeGatewayShareFile {
  cmd: "share_file";
  request_id: string;
  share_id: string;
  file_id: string;
  name: string;
  offset: int32;
  data_base64: string;
  is_last: boolean;
}

// next_offset is how much of the file the home has. error is absent on success.
model HomeGatewayShareFileResult {
  event: "share_file_result";
  request_id: string;
  next_offset: int32;
  error?: string;
}

// Since api 51: sends text and files as the user's message, once for each
// share_id. It goes to a crew member, who starts when it has no session, or to a
// session; the phone names exactly one. Each of file_ids is a file whose last
// chunk the home has. The home answers with share_send_result.
model HomeGatewayShareSend {
  cmd: "share_send";
  request_id: string;
  share_id: string;
  crew_member?: string;
  session_id?: string;
  text: string;
  file_ids: string[];
  // Since api 57: the name of the module whose screen the person sent it from,
  // which must run at the home. The agent reads the module's title.
  module?: string;
}

// error is absent once the home keeps the message, also while its agent cannot
// take it yet.
model HomeGatewayShareSendResult {
  event: "share_send_result";
  request_id: string;
  error?: string;
}

// Since api 51: forgets the files of a share that the user gave up. The home
// answers with share_discard_result.
model HomeGatewayShareDiscard {
  cmd: "share_discard";
  request_id: string;
  file_ids: string[];
}

model HomeGatewayShareDiscardResult {
  event: "share_discard_result";
  request_id: string;
  error?: string;
}

enum HomeGatewayAttachmentOwnerKind { chat, ask }

model HomeGatewayAttachmentOwner {
  kind: HomeGatewayAttachmentOwnerKind;
  id: string;
}

// Since api 54: uploads one chunk of a file for a chat or open ask.
// Idempotent on repeated offsets; refuses gaps. On is_last, returns media_type,
// bytes, and (for raster chat images) width and height.
model HomeGatewayAttachmentPut {
  cmd: "attachment_put";
  request_id: string;
  owner: HomeGatewayAttachmentOwner;
  attachment_id: string;
  name: string;
  offset: int32;
  data_base64: string;
  is_last: boolean;
}

model HomeGatewayAttachmentPutResult {
  event: "attachment_put_result";
  request_id: string;
  next_offset: int32;
  bytes?: int32;
  media_type?: string;
  width?: int32;
  height?: int32;
  error?: string;
}

// Since api 54: discards an unsent phone upload owned by a chat or ask.
model HomeGatewayAttachmentDiscard {
  cmd: "attachment_discard";
  request_id: string;
  attachment_id: string;
}

model HomeGatewayAttachmentDiscardResult {
  event: "attachment_discard_result";
  request_id: string;
  error?: string;
}

// Since api 54: copies a finalized chat attachment to the chat host's brought-files
// cache (home or outpost), schedules cleanup of the temporary home upload, and
// returns its path.
model HomeGatewayChatFileBring {
  cmd: "chat_file_bring";
  request_id: string;
  session_id: string;
  attachment_id: string;
}

model HomeGatewayChatFileBringResult {
  event: "chat_file_bring_result";
  request_id: string;
  path?: string;
  error?: string;
}

// The visible screen as ANSI, base64-encoded. The phone resets its terminal
// to cols x rows and writes it; output frames that follow continue from it.
model TerminalScreen {
  event: "terminal_screen";
  terminal_id: string;
  cols: int32;
  rows: int32;
  ansi: string;
  // The seq of the last output the screen shows; every frame after it has a larger seq.
  seq: int32;
}

model TerminalResized {
  event: "terminal_resized";
  terminal_id: string;
  cols: int32;
  rows: int32;
}

// The home could not attach, or the terminal refused input; the phone shows message.
model TerminalError {
  event: "terminal_error";
  terminal_id: string;
  message: string;
}

// The terminal's program exited; no more output follows.
model TerminalEnded {
  event: "terminal_ended";
  terminal_id: string;
}

// Since api 6: the profile's open seeds, planted, growing and parked, and the
// seeds closed in the last day, without their bodies. After welcome and on
// each change the home sends garden_seeds frames holding each seed that is new
// or changed, as many as fit a frame, then garden with every listed seed's id,
// newest first.
model HomeGatewayGardenSeeds {
  event: "garden_seeds";
  seeds: HomeGatewaySeed[];
}

model HomeGatewayGarden {
  event: "garden";
  ids: string[];
}

enum HomeGatewaySeedStatus {
  planted,
  growing,
  parked,
  harvested,
  withered,
  status_unknown: "unknown",
}

model HomeGatewayCheckTally {
  confirmed: int32;
  total: int32;
}

// How far a plot has drained: done counts harvested children, withered ones
// count apart.
model HomeGatewayPlotProgress {
  total: int32;
  done: int32;
  withered: int32;
  growing: int32;
  parked: int32;
  ready: int32;
  blocked: int32;
}

model HomeGatewaySeed {
  id: string;
  slug: string;
  title: string;
  status: HomeGatewaySeedStatus;
  // Who the seed's claim names; claimed says whether the claim holds now.
  tender?: string;
  claimed: boolean;
  // Nothing open blocks it, nobody holds it, and it is not a plot.
  ready: boolean;
  // The plot this seed is part of.
  plot_id?: string;
  // The open seeds this one waits for.
  waits_for: string[];
  // Present when the seed is a plot.
  progress?: HomeGatewayPlotProgress;
  // The seed's own and inherited checks; on a plot, every check below it.
  checks?: HomeGatewayCheckTally;
  state_changed_at: utcDateTime;
  // Why it was harvested or withered.
  reason?: string;
  // Since api 12: what the seed's tender waits for, while the wait is open and
  // for a day after it ended.
  wait?: HomeGatewaySeedWait;
}

// Since api 12: a seed's wait, as the desktop's Waiting section shows it.
// tender_session names the closed session a wake resumes; it is absent while
// the tender's session is open and when a crew member tends the seed.
// tender_session, resume_blocked and check are absent once the wait ended.
model HomeGatewaySeedWait {
  note: string;
  deadline: utcDateTime;
  conditions: HomeGatewayWaitCondition[];
  wakes: HomeGatewayWaitWakes;
  tender_session?: string;
  resume_blocked?: string;
  check?: HomeGatewayWakeCheck;
  ended?: HomeGatewayWaitEnd;
}

enum HomeGatewayWaitWakes {
  open_session,
  closed_session,
  member,
  wakes_unknown: "unknown",
}

// target is the seed id for seed_closes, and the pull request, such as
// github.com:owner/repo#12, for pull_request.
model HomeGatewayWaitCondition {
  kind: HomeGatewayWaitConditionKind;
  target: string;
}

enum HomeGatewayWaitConditionKind {
  seed_closes,
  pull_request,
  condition_unknown: "unknown",
}

// reason says why a wake could not reach the tender now, and how to fix it.
model HomeGatewayWakeCheck {
  state: HomeGatewayWakeCheckState;
  reason?: string;
}

enum HomeGatewayWakeCheckState {
  ok,
  at_risk,
  wake_check_unknown: "unknown",
}

// detail says what ended it, such as "s-3jq0n8 harvested"; woke names the
// tender the end woke, absent when it woke nobody.
model HomeGatewayWaitEnd {
  at: utcDateTime;
  cause: HomeGatewayWaitEndCause;
  detail?: string;
  woke?: string;
}

enum HomeGatewayWaitEndCause {
  deadline,
  condition,
  message,
  answer,
  news,
  wake_now,
  canceled,
  seed_closed,
  new_tender,
  cause_unknown: "unknown",
}

// Reads one seed of the pairing's profile. The home answers seed_detail, or
// seed_error naming the reason.
model HomeGatewaySeedGet {
  cmd: "seed_get";
  request_id: string;
  seed_id: string;
}

// Since api 37: reads seeds of the paired profile that the phone does not
// hold, 200 ids and slugs at most. An id or slug absent from the answer names
// no seed.
model HomeGatewaySeedLookup {
  cmd: "seed_lookup";
  request_id: string;
  ids: string[];
  // Since api 41. A slug that several seeds share answers the newest.
  slugs?: string[];
}

// Since api 63: the one seed of the paired profile that has the slug.
model HomeGatewayResolvedSlug {
  slug: string;
  seed_id: string;
}

// error is absent on success.
model HomeGatewaySeedLookupResult {
  event: "seed_lookup_result";
  request_id: string;
  seeds: HomeGatewaySeed[];
  // Since api 63: present, even when empty, on success. A slug of slugs absent
  // from it names no seed or several.
  @extension("x-keeps-empty", true)
  resolved_slugs?: HomeGatewayResolvedSlug[];
  error?: string;
}

// Since api 52: finds seeds of the paired profile, closed ones too.
model HomeGatewayGardenSearch {
  cmd: "garden_search";
  request_id: string;
  // Words that each seed must hold.
  search?: string;
  // true: only harvested and withered seeds; false: only the others.
  closed?: boolean;
  // A bot or a session: only the seeds of agents that it started, itself or
  // through others. A seed below another seed of the same agent is left out.
  worker_of?: string;
  // Only the seeds with these ids; absent or empty, any id.
  ids?: string[];
  // How many seeds to send at most.
  first?: int32;
  // The id of the last seed that the phone has: only those that come after it.
  after?: string;
  // Exact effective bed id (`Seed.bed_id`), automations included.
  bed_id?: string;
  // true: only seeds in no bed (`Seed.bed_id` absent), automations included.
  no_bed?: boolean;
  // Plot id: every seed below that seed, without the seed itself.
  plot_id?: string;
  // true: only seeds in no plot (`part_of` absent).
  no_plot?: boolean;
  // Exact tender id: session id or crew member id.
  tender_id?: string;
  // true: only seeds with no tender (`seed.tender` absent).
  no_tender?: boolean;
}

// Without search, the last created first; else the best match first. total
// counts every seed that fits. error is absent on success.
model HomeGatewayGardenSearchResult {
  event: "garden_search_result";
  request_id: string;
  seeds: HomeGatewayFoundSeed[];
  total: int32;
  error?: string;
}

// A seed as the screens of modules read it.
model HomeGatewayFoundSeed {
  id: string;
  title: string;
  step_slug: string;
  status: HomeGatewaySeedStatus;
  bed_id?: string;
  pulse?: string;
  // The seed whose plot it is in.
  part_of?: string;
  // The session that works it, or worked it last.
  agent?: string;
  reason?: string;
  created_at: string;
  // When it was harvested or withered; absent while it is open.
  closed_at?: string;
}

enum HomeGatewayCheckState {
  open,
  reported,
  confirmed,
  rejected,
  check_unknown: "unknown",
}

model HomeGatewaySeedCheck {
  id: string;
  text: string;
  state: HomeGatewayCheckState;
  // The plot that defines an inherited check.
  from?: string;
}

model HomeGatewaySeedLogEntry {
  id: string;
  // note, handoff, attach, detach, check, or a kind added later.
  kind: string;
  body: string;
  author: string;
  created_at: utcDateTime;
}

enum HomeGatewaySeedBodyFormat {
  markdown,
  attndoc,
  format_unknown: "unknown",
}

// body is the seed's markdown. children lists every seed part of it, closed
// ones included, newest first. log holds the newest entries, newest first, as
// many as fit one frame; log_total counts them all. body_too_large_bytes is
// set, and body left empty, when the body alone does not fit a frame of
// max_frame_bytes; since api 25, body_sha256 carries the UTF-8 body's lowercase
// hex SHA-256 so the phone streams it via seed_body_get, while older phones
// keep the body_too_large_bytes fallback. Since api 26, capable phones receive
// canonical attn doc JSON in body_doc_json (or chunked via
// body_doc_too_large_bytes + body_doc_sha256 with format="attndoc"), while
// older phones continue receiving markdown in body.
model HomeGatewaySeedDetail {
  event: "seed_detail";
  request_id: string;
  seed: HomeGatewaySeed;
  body: string;
  checks: HomeGatewaySeedCheck[];
  children: HomeGatewaySeed[];
  log: HomeGatewaySeedLogEntry[];
  log_total: int32;
  body_too_large_bytes?: int32;
  max_frame_bytes?: int32;
  body_sha256?: string;
  body_doc_json?: string;
  body_doc_too_large_bytes?: int32;
  body_doc_sha256?: string;
}

// Since api 25: reads one chunk of a seed's UTF-8 body from offset. When
// body_sha256 is given, the home verifies the seed's current body matches that
// lowercase hex SHA-256 and answers seed_body_mismatch if the body changed
// mid-transfer so the phone can restart cleanly from offset 0. Chunks follow
// ask_image's rule: every chunk but the last holds the same number of bytes.
// Since api 26: format defaults to "markdown"; "attndoc" streams canonical attn
// doc JSON pinned to body_doc_sha256.
model HomeGatewaySeedBodyGet {
  cmd: "seed_body_get";
  request_id: string;
  seed_id: string;
  offset: int32;
  body_sha256?: string;
  format?: HomeGatewaySeedBodyFormat;
}

model HomeGatewaySeedBodyChunk {
  event: "seed_body_chunk";
  request_id: string;
  seed_id: string;
  offset: int32;
  size: int32;
  body_sha256: string;
  data_base64: string;
}

model HomeGatewaySeedBodyMismatch {
  event: "seed_body_mismatch";
  request_id: string;
  seed_id: string;
  body_sha256: string;
  size: int32;
}

// Since api 7: something in a seed's detail changed, such as its body, its log,
// its checks or its links, including changes that leave its garden_seeds copy
// unchanged. A phone showing that seed reads it again with seed_get.
model HomeGatewaySeedChanged {
  event: "seed_changed";
  seed_id: string;
}

model HomeGatewaySeedError {
  event: "seed_error";
  request_id: string;
  message: string;
}

// Adds a note to a seed's log as the user, through the desktop's note path.
// The home answers seed_result.
model HomeGatewaySeedNoteCommand {
  cmd: "seed_note";
  request_id: string;
  seed_id: string;
  body: string;
}

enum HomeGatewaySeedVerb {
  park,
  harvest,
  wither,
  replant,
  verb_unknown: "unknown",
}

// Moves a seed as the user, as the desktop's board does: harvest and wither
// keep text as the seed's reason, park logs it with the move, and replant logs
// it as a note first. Harvest needs text. The home answers seed_result.
model HomeGatewaySeedMove {
  cmd: "seed_move";
  request_id: string;
  seed_id: string;
  verb: HomeGatewaySeedVerb;
  text: string;
}

// Since api 12: ends a seed's open wait as the user, as the desktop's Waiting
// section does: wake_now wakes the tender now with the wait's note, and cancel
// ends the wait without waking anyone. The home answers seed_result.
model HomeGatewaySeedWaitEndCommand {
  cmd: "seed_wait_end";
  request_id: string;
  seed_id: string;
  action: HomeGatewaySeedWaitAction;
}

enum HomeGatewaySeedWaitAction {
  wake_now,
  cancel,
  action_unknown: "unknown",
}

// Since api 26: toggles a todo block's checked attribute inside a seed's attn
// doc, pinned to body_doc_sha256 so stale taps refuse cleanly. The home answers
// seed_result with the updated body_doc_sha256 on success.
model HomeGatewaySeedBlockToggle {
  cmd: "seed_block_toggle";
  request_id: string;
  seed_id: string;
  block_id: string;
  checked: boolean;
  body_doc_sha256: string;
}

// error is absent on success; the seed's change reaches the phone as garden
// frames. For seed_block_toggle, body_doc_sha256 carries the updated canonical
// attn doc digest.
model HomeGatewaySeedResult {
  event: "seed_result";
  request_id: string;
  seed_id: string;
  error?: string;
  body_doc_sha256?: string;
}
