use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_documents::attndoc::Doc;
use attn_foundation::command::Caller;
use attn_foundation::setting::Setting;
use attn_foundation::who::{Actor, Address, Party};
use attn_garden::garden::{Execution, Moment, Note, Seed, SeedBody, Standing, Wait, WaitEnd};
use attn_garden::inbox::Item;
use attn_garden::profiles::Profile;
use attn_git::worktree_maintenance::ForegroundProtection;
use attn_protocol::{
    GardenBed, GardenSearchMessage, GardenSearchResultMessage, ProfileID, ProfileRef,
    SeedListResult, SeedNote, SeedNoteMessage, SeedNoteResult, SeedShowResult,
    SeedTransitionMessage, SeedTransitionResult, SeedWaitResult, SeedWatchResult, Session,
    SessionID, TendedSeed,
};
use attn_rt::docstore::Collection;
use attn_rt::receive::Denied;
use attn_rt::{BoxFuture, CancelCtx, docstore};
use attn_store::{InboxDelivery, SeedWait, SessionPullRequestRecord};

use attnd_base::garden::continuations::{Continuation, Purpose};
use attnd_base::garden::error::Result;
use attnd_base::garden::listing::ListAsked;
use attnd_base::garden::notes::NewNote;
use attnd_base::garden::parties::Parties;
use attnd_base::garden::places::Place;
use attnd_base::garden::planting::{NewSeed, Planted};
use attnd_base::garden::read::{GardenRead, SeedsFound};
use attnd_base::garden::resume::{Admitted, ResumeCause, ResumeError, SeedResumed};
use attnd_base::garden::roles::GardenRoles;
use attnd_base::garden::scope::Scope;
use attnd_base::garden::transitions::{MoveAsked, SeedMoved};
use attnd_base::garden::wait_moves::{CloseSelf, WaitAsked};
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::garden::dispatches::Dispatches;
use attnd_state::garden::seeds::{GardenBeds, GardenSeeds, Stamp};

#[interface(garden)]
pub trait GardenInterface {
    async fn save_seed_authorization(
        &self,
        seed: &str,
        text: &str,
        setter: Option<&Actor>,
        cause: &str,
    ) -> Result<()>;
    async fn authorization_setter_name(&self, setter: Option<&Actor>) -> String;
    async fn beds_shown(&self, profile: &str) -> Vec<GardenBed>;
    async fn bed_of_repo(&self, profile: &str, repo: &Place) -> String;
    async fn read_seed_body(&self, id: &str) -> Result<String>;
    async fn read_seed_body_doc(&self, id: &str) -> Result<SeedBody>;
    async fn commit_inline_body_edit(
        &self,
        id: &str,
        doc: Doc,
        canonical: String,
        expected_backing: &str,
        by: Option<&Actor>,
    ) -> Result<()>;
    async fn toggle_seed_checklist_block(
        self: &Arc<Self>,
        seed: &Seed,
        block_id: &str,
        expected_stamp: &str,
        checked: bool,
        by: Option<&Actor>,
    ) -> Result<String>;
    async fn seed_check_ids(&self, profile: &str, seed: &str) -> Result<String>;
    async fn session_or_owner(&self, session: &str) -> Option<Actor>;
    async fn caller_actor(&self, caller: &Caller) -> Option<Actor>;
    async fn show_for(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        seed: &str,
        since: Option<i64>,
    ) -> Result<SeedShowResult>;
    async fn presence_seeds(self: &Arc<Self>, caller: &Caller) -> Result<Vec<String>>;
    async fn seeds_tended_by(self: &Arc<Self>, caller: &Caller) -> Result<Vec<String>>;
    async fn tended_seeds(&self, profile: &str) -> Result<HashMap<SessionID, Vec<TendedSeed>>>;
    async fn outpost_unreachable_reason(&self, host: &str) -> String;
    async fn continuation(self: &Arc<Self>, seed: &Seed, purpose: Purpose) -> Option<Continuation>;
    async fn saved_worktree_root(&self, execution: &Execution) -> Option<String>;
    async fn capture_garden_executions_in_directory(self: &Arc<Self>, machine: &str, path: &str);
    async fn garden_keeps_branch(&self, machine: &str, repository: &str, branch: &str) -> bool;
    async fn show_dispatches(&self, sessions: &mut [Session]);
    async fn show_dispatches_without_waits(&self, sessions: &mut [Session]);
    async fn live_delegate_dispatchers(&self) -> HashMap<SessionID, SessionID>;
    async fn delegates_below(&self, dispatcher: &str) -> Vec<SessionID>;
    async fn dispatches(&self) -> Dispatches;
    async fn observe_dispatch(self: &Arc<Self>, id: &str, cwd: &str, agent: &str) -> Execution;
    async fn record_dispatch(
        &self,
        id: &str,
        crown: &str,
        dispatcher: &str,
        from_chief: bool,
        observed: &Execution,
    ) -> Result<()>;
    async fn validate_dispatch_crown(&self, crown: &str, source: &str) -> Result<()>;
    async fn capture_session_snapshot(&self, session: &Session) -> Result<Execution>;
    async fn dispatch_document(&self, id: &str) -> Result<Option<(Execution, Stamp)>>;
    async fn garden_dispatch(&self, id: &str) -> Option<Execution>;
    async fn dispatch_crown(&self, id: &str) -> Option<String>;
    async fn settle_harvest_conditions(self: &Arc<Self>);
    async fn seed_list(self: &Arc<Self>, asked: &ListAsked) -> Result<SeedListResult>;
    async fn announce_garden_commit(&self);
    async fn seed_note(&self, msg: &SeedNoteMessage, by: Option<Actor>) -> Result<SeedNoteResult>;
    async fn note_removed_worktree(&self, seed: &str, note: &str) -> Result<()>;
    async fn append_seed_note(
        &self,
        seed_id: &str,
        author: Option<Actor>,
        asked: NewNote<'_>,
    ) -> Result<SeedNote>;
    async fn read_notes(
        &self,
        seed_id: &str,
        kind: &str,
        limit: i64,
    ) -> Result<(Vec<SeedNote>, i64)>;
    async fn read_every_note(&self, seed_id: &str) -> Result<Vec<Note>>;
    async fn garden_handoff(&self, seed_id: &str) -> Option<SeedNote>;
    async fn garden_search(
        self: &Arc<Self>,
        profile: &str,
        msg: &GardenSearchMessage,
    ) -> Result<GardenSearchResultMessage>;
    async fn look_up_seeds(
        &self,
        profile: &str,
        ids: &[String],
        slugs: &[String],
    ) -> Result<SeedsFound>;
    async fn parties_now(&self) -> Parties;
    fn machine_id_of(&self, id: &str) -> String;
    async fn place(&self, machine: &str, path: &str) -> Place;
    async fn session_machine(&self, id: &str) -> Option<String>;
    async fn plant_seeds(&self, seeds: &mut [Seed], bodies: &[String]) -> Result<Vec<Stamp>>;
    async fn plant_seeds_protected(
        &self,
        unnamed_1: &ForegroundProtection,
        seeds: &mut [Seed],
        bodies: &[String],
    ) -> Result<Vec<Stamp>>;
    fn initialize_seed_lifecycle(&self, seed: &mut Seed);
    async fn plant_seed(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: NewSeed,
        by: Option<Actor>,
    ) -> Result<Planted>;
    async fn pinned_seeds(&self, read: &GardenRead) -> HashSet<String>;
    async fn send_whole_garden(self: &Arc<Self>, client: &Arc<WsClient>);
    async fn project_garden_seeds(self: &Arc<Self>);
    async fn project_garden_beds(self: &Arc<Self>);
    async fn read_garden(&self, profile: &str) -> Result<GardenRead>;
    async fn seeds_without_bodies(
        self: &Arc<Self>,
        read: &GardenRead,
        seeds: &[Arc<Seed>],
    ) -> Vec<attn_protocol::Seed>;
    async fn seed_without_body(
        self: &Arc<Self>,
        read: &GardenRead,
        seed: &Seed,
        stamp: Stamp,
    ) -> attn_protocol::Seed;
    async fn admit_continuation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        seed: &Seed,
        found: Option<Continuation>,
        mail: bool,
    ) -> std::result::Result<Admitted, ResumeError>;
    async fn resume_admitted(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        seed: &Seed,
        admitted: Admitted,
        cause: ResumeCause,
    ) -> std::result::Result<SeedResumed, ResumeError>;
    async fn results_of_seeds(
        self: &Arc<Self>,
        seeds: &[attn_protocol::Seed],
    ) -> Vec<attn_protocol::SeedResult>;
    async fn lock_garden_roles(&self) -> GardenRoles<'_>;
    async fn discard_ineligible_bells(
        &self,
        unnamed_1: &GardenRoles<'_>,
        to: &Address,
    ) -> Result<()>;
    async fn discard_all_ineligible_bells(&self, roles: &GardenRoles<'_>) -> Result<()>;
    async fn invalidate_garden_seed_parties(&self, reason: &str);
    fn is_on(&self, feature: &Setting) -> bool;
    async fn requested_profile(&self, requested: &ProfileRef) -> Result<Profile>;
    async fn resolve_garden_profile(
        &self,
        session: &str,
        requested: &ProfileRef,
        selected: &str,
    ) -> Result<Profile>;
    async fn require_own_profile(&self, own: &str, requested: &ProfileRef) -> Result<()>;
    async fn require_seed_ref_in_profile(
        &self,
        profile: &str,
        named: Option<&str>,
        archive: bool,
    ) -> std::result::Result<(), Denied>;
    async fn require_seed_in_profile(&self, id: &str, profile: &str, archive: bool) -> Result<()>;
    async fn scope(&self, asked: Scope, selected: &str, archive: bool) -> Result<Scope<ProfileID>>;
    async fn resolve_seed_ref(&self, reference: &str, profile: &str) -> Result<String>;
    async fn seed_birth_profile(&self, seed: &Seed) -> Result<String>;
    async fn seed_notebook_root(&self, id: &str) -> Result<String>;
    async fn seed_folder(self: &Arc<Self>, id: &str) -> Result<String>;
    fn seed_files_changed(self: &Arc<Self>, paths: &[String]) -> BoxFuture<()>;
    async fn garden_collection(&self, name: &str) -> docstore::Result<Collection>;
    async fn remembered_garden_seeds(&self) -> docstore::Result<Arc<GardenSeeds>>;
    async fn beds_in_profile(&self, profile: &str) -> docstore::Result<Arc<GardenBeds>>;
    async fn read_seed(&self, id: &str) -> Result<(Seed, Stamp)>;
    async fn ensure_garden_collections(&self);
    async fn oversees(&self, profile: &str, actor: Option<&Actor>, held: &Party) -> bool;
    async fn standing_on(
        &self,
        seed: &Seed,
        actor: Option<&Actor>,
        releases_sessions: bool,
    ) -> Standing;
    async fn check_seed_standing(
        &self,
        seed: &Seed,
        setter: Option<&Actor>,
        action: &str,
    ) -> Result<()>;
    async fn seed_transition(
        self: &Arc<Self>,
        msg: &SeedTransitionMessage,
        by: Option<Actor>,
    ) -> Result<SeedTransitionResult>;
    async fn move_seed(self: &Arc<Self>, asked: MoveAsked<'_>) -> Result<SeedMoved>;
    async fn open_wait_of(&self, seed: &Seed) -> Result<Option<SeedWait>>;
    async fn seed_wait(
        self: &Arc<Self>,
        asked: WaitAsked,
        setter: Option<&Actor>,
    ) -> Result<(SeedWaitResult, Option<CloseSelf>)>;
    async fn end_seed_wait(&self, id: &str, set_at: Moment, end: WaitEnd);
    async fn end_waits_on_read_deliveries(&self, read: &[InboxDelivery]);
    async fn end_waits_on_read_items(&self, ids: Vec<String>);
    async fn wait_end_of(&self, seed: &Seed, wait: &Wait, item: &Item) -> Result<Option<WaitEnd>>;
    async fn refuse_unread_wakes(
        &self,
        session: &Session,
        next: Option<(&str, &Wait, &[SessionPullRequestRecord])>,
    ) -> Result<()>;
    async fn wake_seed_wait_now(
        self: &Arc<Self>,
        id: &str,
        setter: Option<&Actor>,
    ) -> Result<SeedWaitResult>;
    async fn settle_seed_waits(&self);
    async fn publish_wait_view_changed(&self, of: &Address);
    async fn tender_resume_on(&self, profile_id: &str) -> bool;
    async fn set_seed_watch(
        &self,
        session: &SessionID,
        seed: &str,
        watching: bool,
    ) -> Result<SeedWatchResult>;
    async fn session_of_actor(&self, actor: &Actor) -> Option<SessionID>;
    async fn party_of_session(&self, id: &str) -> Party;
    async fn party_name(&self, party: &Party) -> String;
    async fn actor_name(&self, actor: Option<&Actor>) -> String;
}
