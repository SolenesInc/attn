use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::who::{Address, MemberKey, Party};
use attn_garden::garden::events::{
    self, Interpreted, NOTE_ADDED, NoteAddedPayload, Occurrence, recipient_eligible, recipients,
    seed_parties,
};
use attn_garden::garden::{
    COLLECTION_NOTES, COLLECTION_SEEDS, NOTE_KIND_CHECK, Note, Seed, parent_of,
};
use attn_garden::inbox::SEED_UPDATE;
use attn_protocol::SessionID;
use attn_protocol::go_values::CREW_KEY_REF_PREFIX;
use attn_rt::bus::Event;
use attn_store::{GardenSeedBellDelivery, SeedWatch};
use tokio::sync::MutexGuard;

use super::error::{Error, Result};
use super::parties::Parties;
use super::seeds::GardenSeeds;
use crate::daemon::Daemon;

pub const SEED_BELL_CONSUMER: &str = "garden-seed-bells";
pub const SEED_EVENTS: &str = "garden.seed.*";
/// Go's gardenSeedBellBatch.
const BELL_BATCH: i64 = 256;
/// Go's ringAudienceProbeNoteID: the note that a question of whom a ring reaches names.
const PROBE_NOTE_ID: &str = "n-probe";

/// Held while the garden's roles change or a bell looks them up. The bells of every event up to the seq are rung.
pub type GardenRoles<'a> = MutexGuard<'a, i64>;

/// The parties that hear of a seed, each with the seeds through which it does.
type Coverage = BTreeMap<String, (Party, Vec<String>)>;

/// Who watches which seeds.
pub struct Subscriptions {
    garden: Arc<GardenSeeds>,
    watches: HashMap<String, Vec<Party>>,
}

impl Subscriptions {
    fn seed(&self, id: &str) -> Option<&Seed> {
        self.garden.plots.seed(id).map(|seed| &**seed)
    }

    /// The seed and the ones above it that the garden knows, or an error when they go in a circle.
    fn lineage(&self, seed_id: &str) -> Result<Vec<&Seed>> {
        let mut lineage: Vec<&Seed> = Vec::new();
        let mut at = Some(seed_id);
        while let Some(id) = at {
            if let Some(err) = self.garden.why_unreadable(id) {
                return Err(format!("read seed {id} for Garden bell eligibility: {err}").into());
            }
            let Some(seed) = self.seed(id) else {
                break;
            };
            if lineage.iter().any(|seen| seen.id == seed.id) {
                return Err(format!(
                    "garden seed ancestry cycle reaches {} while resolving {seed_id}",
                    seed.id
                )
                .into());
            }
            lineage.push(seed);
            at = parent_of(seed);
        }
        Ok(lineage)
    }

    fn coverage_checked(&self, seed_id: &str) -> Result<Coverage> {
        let mut covered = Coverage::new();
        for seed in self.lineage(seed_id)? {
            for watcher in self.watches.get(&seed.id).into_iter().flatten() {
                let (_, seeds) = covered
                    .entry(watcher.to_string())
                    .or_insert_with(|| (watcher.clone(), Vec::new()));
                seeds.push(seed.id.clone());
            }
        }
        for (_, seeds) in covered.values_mut() {
            seeds.sort();
        }
        Ok(covered)
    }

    /// The seeds through which a party hears of this one.
    pub fn coverage(&self, seed_id: &str, watcher: &Party) -> Vec<String> {
        let covered = self.coverage_checked(seed_id).unwrap_or_default();
        let found = covered.get(&watcher.to_string());
        found.map(|(_, seeds)| seeds.clone()).unwrap_or_default()
    }
}

struct EventRoles {
    parties: Parties,
    subscriptions: Subscriptions,
    /// Whether the addresses are for bells that wait, which a member keeps in either mailbox.
    for_retention: bool,
}

impl Daemon {
    pub async fn lock_garden_roles(&self) -> GardenRoles<'_> {
        let mut resolved = self.garden.roles.lock().await;
        if let Err(err) = self.ring_committed_bells(&mut resolved).await {
            self.logf(&format!(
                "Garden seed bells were left to the consumer: {err}"
            ));
        }
        resolved
    }

    /// Runs a change of who a member or a session is, while no seed's bell is decided from it.
    pub async fn changing_garden_roles<T>(&self, change: impl Future<Output = T>) -> T {
        let _roles = self.lock_garden_roles().await;
        change.await
    }

    /// Rings for what is committed already, so that a change of the roles does not change whom it rings.
    async fn ring_committed_bells(&self, resolved: &mut i64) -> Result<()> {
        let log = self.bus.log();
        let bounds = log.bounds().await;
        let (_, head) = bounds.map_err(|err| format!("reading the event log bounds: {err}"))?;
        if head <= *resolved {
            return Ok(());
        }
        let consumer = log.consumer(SEED_BELL_CONSUMER).await;
        let consumer = consumer.map_err(|err| format!("reading its cursor: {err}"))?;
        let Some(consumer) = consumer.filter(|consumer| consumer.enabled) else {
            return Ok(());
        };
        let mut after = consumer.cursor.max(*resolved);
        while after < head {
            let events = log
                .named_between(after, head, SEED_EVENTS, BELL_BATCH)
                .await;
            let events = events
                .map_err(|err| format!("the events after {after} could not be read: {err}"))?;
            after = match events.last() {
                Some(last) if events.len() as i64 == BELL_BATCH => last.seq,
                _ => head,
            };
            for event in events {
                if let Err(err) = self.ring_for(&event).await {
                    self.logf(&format!(
                        "Garden seed event {} committed but its bells were left to the consumer: {err}",
                        event.seq
                    ));
                }
            }
        }
        *resolved = head;
        Ok(())
    }

    pub async fn handle_garden_seed_event(&self, event: &Event) -> Result<()> {
        let _roles = self.lock_garden_roles().await;
        self.ring_for(event).await
    }

    async fn event_recipients(
        &self,
        name: &str,
        subject: &str,
        payload: &str,
    ) -> Result<(Interpreted, Vec<String>)> {
        let decision = events::interpret(name, subject, payload.as_bytes())?;
        if decision.bell_name.is_none() {
            return Ok((decision, Vec::new()));
        }
        let roles = self.read_event_roles(&[subject]).await?;
        let parties = self.seed_role_addresses(&roles, subject).await?;
        let mut reads = HashSet::new();
        for session in decision.excluded_sessions() {
            for address in self.inbox_role_addresses(session).await {
                reads.insert((session.clone(), address.to_string()));
            }
        }
        let session_reads = |session: &str, recipient: &str| {
            let Ok(address) = Address::parse(recipient) else {
                return false;
            };
            let read_at = match address.as_tender_of() {
                None => Some(address),
                Some(seed) => {
                    let seed = roles.subscriptions.seed(seed);
                    let tender = seed.and_then(|seed| seed.tender.clone());
                    tender.map(Party::address)
                }
            };
            read_at.is_some_and(|at| reads.contains(&(session.into(), at.to_string())))
        };
        let addresses = recipients(&decision, parties, session_reads);
        Ok((decision, addresses))
    }

    async fn ring_for(&self, event: &Event) -> Result<()> {
        let recipients = self.event_recipients(&event.name, &event.subject, &event.payload);
        let (decision, recipients) = recipients.await?;
        let text = match recipients.is_empty() {
            true => String::new(),
            false => self.seed_event_text(event).await?,
        };
        let mut deliveries = Vec::with_capacity(recipients.len());
        for recipient in &recipients {
            deliveries.push(GardenSeedBellDelivery {
                to: Address::parse(recipient)?,
                item_id: uuid::Uuid::new_v4().to_string(),
            });
        }
        let handled = self.store.handle_garden_seed_event(
            event.seq,
            &event.subject,
            events::change(&event.name),
            &text,
            decision.bell_name.unwrap_or_default(),
            deliveries,
            self.clock.wall(),
        );
        let (rung, _) = handled.await?;
        for address in rung {
            self.kick_inbox(&Address::parse(&address)?);
        }
        Ok(())
    }

    /// What the bell says beside the change, which is something only for a check's entry.
    async fn seed_event_text(&self, event: &Event) -> Result<String> {
        if event.name != NOTE_ADDED.definition.name {
            return Ok(String::new());
        }
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct Added {
            note_id: String,
        }
        let added: Added = event.decode().map_err(|err| err.to_string())?;
        let of = self.garden_collection(COLLECTION_NOTES).await?;
        let Some(doc) = self.documents.get(&of, &added.note_id).await? else {
            return Ok(String::new());
        };
        let note = Note::decode(doc.body.as_bytes())?;
        match note.kind == NOTE_KIND_CHECK {
            true => Ok(self.check_note_inbox_text(&note).await),
            false => Ok(String::new()),
        }
    }

    async fn read_event_roles(&self, seed_ids: &[&str]) -> Result<EventRoles> {
        Ok(EventRoles {
            subscriptions: self.read_subscriptions(seed_ids).await?,
            parties: self.read_parties().await?,
            for_retention: false,
        })
    }

    /// The addresses of the seed's tender, its watchers and the tenders above it.
    async fn seed_role_addresses(&self, roles: &EventRoles, seed_id: &str) -> Result<Vec<String>> {
        let subscriptions = &roles.subscriptions;
        if subscriptions.seed(seed_id).is_none() {
            self.check_seed_is_gone(seed_id).await?;
            return Ok(Vec::new());
        }
        let mut addresses = Vec::new();
        for seed in subscriptions.lineage(seed_id)? {
            addresses.extend(self.tender_addresses(roles, seed).await?);
        }
        for (watcher, _) in subscriptions.coverage_checked(seed_id)?.into_values() {
            let gone = match watcher.as_session() {
                Some(id) => !self.session_open_or_reserved(id).await,
                None => false,
            };
            if !gone {
                addresses.push(watcher.address().to_string());
            }
        }
        Ok(seed_parties(addresses))
    }

    async fn check_seed_is_gone(&self, seed_id: &str) -> Result<()> {
        let reading =
            |err: String| format!("read seed {seed_id} for Garden bell eligibility: {err}");
        let of = self.garden_collection(COLLECTION_SEEDS).await;
        let of = of.map_err(|err| reading(err.to_string()))?;
        let doc = self.documents.get(&of, seed_id).await;
        let Some(doc) = doc.map_err(|err| reading(err.to_string()))? else {
            return Ok(());
        };
        Seed::decode(doc.body.as_bytes()).map_err(reading)?;
        Err(format!("seed {seed_id} is absent from the Garden role snapshot").into())
    }

    async fn tender_addresses(&self, roles: &EventRoles, seed: &Seed) -> Result<Vec<String>> {
        let Some(tender) = self.tender_of_record(seed, &roles.parties).await? else {
            return Ok(Vec::new());
        };
        let of_seed = Address::tender_of(&seed.id[..]).to_string();
        if tender.as_member().is_none() {
            return Ok(vec![of_seed]);
        }
        let of_member = tender.address().to_string();
        Ok(match (roles.for_retention, roles.parties.waiting(seed)) {
            (true, _) => vec![of_member, of_seed],
            (false, true) => vec![of_seed],
            (false, false) => vec![of_member],
        })
    }

    async fn session_open_or_reserved(&self, id: &str) -> bool {
        self.store.session(id).await.is_some()
            || self.store.delegation_session_reserved(&id.into()).await
    }

    /// The seed's tender while it can hear of the seed.
    pub async fn tender_of_record(&self, seed: &Seed, parties: &Parties) -> Result<Option<Party>> {
        let Some(tender) = &seed.tender else {
            return Ok(None);
        };
        if let Some(key) = tender.as_member() {
            let member = self
                .crew_member_in(&seed.profile_id, &format!("{CREW_KEY_REF_PREFIX}{key}"))
                .await?;
            return Ok(member.and_then(|member| member.key).map(Party::member));
        }
        let session = SessionID::from(tender.as_session().unwrap_or_default());
        let mut here = false;
        if !session.is_empty() && self.session_open_or_reserved(&session).await {
            let profiles = self.store.garden_session_profile_ids(vec![session.clone()]);
            here = profiles.await?.get(&session) == Some(&seed.profile_id);
        }
        Ok((here || parties.waiting(seed)).then(|| tender.clone()))
    }

    pub async fn read_subscriptions(&self, seed_ids: &[&str]) -> Result<Subscriptions> {
        let mut subscriptions = Subscriptions {
            garden: self.remembered_garden_seeds().await?,
            watches: HashMap::new(),
        };
        let mut lineage: BTreeSet<String> = BTreeSet::new();
        for seed_id in seed_ids {
            let mut at = Some(*seed_id);
            while let Some(id) = at.filter(|id| lineage.insert(id.to_string())) {
                at = subscriptions.seed(id).and_then(parent_of);
            }
        }
        let watches = self
            .store
            .garden_seed_watches(lineage.into_iter().collect());
        let watches = watches.await?;
        let sessions = watches
            .iter()
            .filter_map(|watch| watch.watcher.as_session());
        let sessions = sessions.map(SessionID::from).collect();
        let profiles = self.store.garden_session_profile_ids(sessions).await?;
        for SeedWatch { watcher, seed_id } in watches {
            let Some(seed) = subscriptions.seed(&seed_id) else {
                continue;
            };
            let profile = match watcher.as_member() {
                Some(key) => self.crew_profile_id(key).await,
                None => {
                    let id = watcher.as_session().unwrap_or_default();
                    profiles.get(id).cloned().unwrap_or_default()
                }
            };
            if profile == seed.profile_id {
                subscriptions
                    .watches
                    .entry(seed_id)
                    .or_default()
                    .push(watcher);
            }
        }
        Ok(subscriptions)
    }

    pub async fn discard_ineligible_bells(&self, _: &GardenRoles<'_>, to: &Address) -> Result<()> {
        let items = self.store.unread_garden_seed_mailbox_items(to).await?;
        if items.is_empty() {
            return Ok(());
        }
        let seed_ids: Vec<&str> = items.iter().map(|item| &item.seed_id[..]).collect();
        let mut roles = self.read_event_roles(&seed_ids).await?;
        roles.for_retention = true;
        let mut discarded = Vec::new();
        for item in &items {
            let parties = self.seed_role_addresses(&roles, &item.seed_id).await?;
            if !recipient_eligible(&item.bell_name, &to.to_string(), &parties)? {
                discarded.push(&item.seed_id);
            }
        }
        for seed_id in discarded {
            self.withdraw_from_inbox(to, SEED_UPDATE, seed_id).await?;
        }
        Ok(())
    }

    pub async fn discard_all_ineligible_bells(&self, roles: &GardenRoles<'_>) -> Result<()> {
        let items = self.store.pending_garden_seed_mailbox_items().await?;
        let mut done = HashSet::new();
        for item in items {
            if done.insert(item.to.to_string()) {
                self.discard_ineligible_bells(roles, &item.to).await?;
            }
        }
        self.withdraw_former_tenders_authorizations().await
    }

    pub async fn withdraw_from_inbox(&self, to: &Address, kind: &str, key: &str) -> Result<()> {
        self.store.withdraw_inbox(to, kind, key).await?;
        self.kick_inbox(to);
        Ok(())
    }

    /// Takes back the bells of agents that a change outside the garden left without a role.
    pub async fn invalidate_garden_seed_parties(&self, reason: &str) {
        let roles = self.lock_garden_roles().await;
        let discarded = self.discard_all_ineligible_bells(&roles).await;
        drop(roles);
        if let Err(err) = discarded {
            self.logf(&format!(
                "Garden seed mailbox invalidation after {reason}: {err}"
            ));
        }
    }

    /// Whom a ring about the seed reaches, by session id or crew key.
    pub async fn seed_parties(&self, seed_id: &str, cause: &str) -> Result<Vec<String>> {
        let probe = NoteAddedPayload {
            note_id: PROBE_NOTE_ID.into(),
            attention_requested: true,
            caused_by_session_id: cause.into(),
            caused_by: String::new(),
        };
        let probe = NOTE_ADDED.occur(seed_id, &probe)?;
        self.occurrence_recipients([&probe]).await
    }

    pub async fn occurrence_recipients(
        &self,
        occurrences: impl IntoIterator<Item = &Occurrence>,
    ) -> Result<Vec<String>> {
        let mut names = BTreeSet::new();
        for Occurrence {
            event,
            subject,
            payload,
        } in occurrences
        {
            let (_, recipients) = self.event_recipients(event.name, subject, payload).await?;
            for recipient in recipients {
                names.insert(self.recipient_name(&recipient).await?);
            }
        }
        Ok(names.into_iter().collect())
    }

    async fn recipient_name(&self, recipient: &str) -> Result<String> {
        let address = Address::parse(recipient)?;
        if let Some(key) = address.as_member() {
            return Ok(key.to_string());
        }
        if let Some(seed) = address.as_tender_of() {
            let (seed, _) = self.read_seed(seed).await?;
            let member = seed.tender.as_ref().and_then(Party::as_member);
            let session = seed.tender.as_ref().and_then(Party::as_session);
            let name = member.map(MemberKey::as_str).or(session);
            return Ok(name.unwrap_or_default().into());
        }
        Ok(address.as_session().unwrap_or_default().into())
    }
}

/// Go's validatePendingGardenSeedBells.
pub async fn validate_pending_bells(d: &Daemon) -> Result<()> {
    for name in d.store.pending_garden_seed_bell_names().await? {
        events::validate_pending_bell(&name)
            .map_err(|err| Error::Other(format!("garden seed mailbox cannot start: {err}")))?;
    }
    Ok(())
}
