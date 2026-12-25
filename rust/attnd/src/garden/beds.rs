use std::collections::{HashMap, HashSet};

use attn_foundation::command::Refusal;
use attn_foundation::setting::GARDEN_V2_ENABLED;
use attn_foundation::who::Actor;
use attn_garden::garden::{
    Bed, BedRepositories, COLLECTION_BEDS, MAX_BED_REPOS, RepoPath, Seed, bed_slug, closed,
    effective_bed_id, find_bed, match_bed_for_repo, new_bed_id, parent_of, validate_bed_name,
    validate_bed_note, validate_bed_repo, validate_pulse,
};
use attn_protocol::go_values::{
    REFUSAL_CONFLICT, REFUSAL_INVALID_INPUT, REFUSAL_LIMIT, REFUSAL_NOT_FOUND, REFUSAL_NOT_TENDER,
    REFUSAL_WRONG_STATE,
};
use attn_protocol::{
    CheckoutInspectMessage, GardenBed, SeedBedAssignResult, SeedBedDeleteResult, SeedBedListResult,
    SeedBedResult, SeedBedSummary, SeedPulseResult, SessionID,
};
use attn_rt::CancelCtx;
use attn_rt::docstore::{Change, DocError, EXPECT_ABSENT, Write};
use attn_rt::golang::{self, quote, text::equal_fold, text::to_lower};
use std::sync::Arc;

use super::error::{Error, Result, refuse};
use super::log::{SeedChange, put};
use super::places::{Asker, Place};
use super::seeds::{GardenBeds, Stamp};
use crate::daemon::Daemon;

const MINT_ATTEMPTS: usize = 3;
const WRITE_ATTEMPTS: usize = 3;

pub fn garden_v2_off() -> Error {
    Error::from(Refusal {
        code: "setting_off".into(),
        message: GARDEN_V2_ENABLED.refusal(),
        ..Refusal::default()
    })
}

/// What changes in a bed. None leaves it.
#[derive(Debug, Default)]
pub struct BedPatch {
    pub name: Option<String>,
    pub note: Option<String>,
    pub repos: Option<Vec<String>>,
}

/// Where a seed is planted from, which picks its bed.
#[derive(Debug, Clone, Default)]
pub struct PlantedFrom {
    pub profile_id: String,
    pub bed: String,
    pub part_of: String,
    pub session: String,
    pub directory: String,
}

/// A folder's name alone matches a repository on any machine.
fn is_repository_name(repo: &str) -> bool {
    ![".", "..", "~"].contains(&repo) && !repo.contains('/') && !repo.ends_with(":~")
}

impl Daemon {
    fn require_garden_v2(&self) -> Result<()> {
        match self.is_on(&GARDEN_V2_ENABLED) {
            true => Ok(()),
            false => Err(garden_v2_off()),
        }
    }

    fn bed_repo_address(&self, path: &RepoPath) -> String {
        let machine = match self.machine_id_of(&path.machine) == self.store.machine_id() {
            true => "home",
            false => &path.machine,
        };
        format!("{machine}:{}", path.path)
    }

    fn bed_repo_addresses(&self, repos: &BedRepositories) -> Vec<String> {
        let mut addresses = repos.names.clone();
        addresses.extend(repos.paths.iter().map(|path| self.bed_repo_address(path)));
        addresses
    }

    fn bed_wire(&self, bed: &Bed, stamp: Stamp) -> GardenBed {
        GardenBed {
            created_at: golang::rfc3339(stamp.created_at),
            id: bed.id.clone(),
            name: bed.name.clone(),
            note: Some(bed.note.clone()).filter(|note| !note.is_empty()),
            profile_id: bed.profile_id.clone(),
            repos: self.bed_repo_addresses(&bed.repositories),
            slug: bed.slug.clone(),
            updated_at: golang::rfc3339(stamp.updated_at),
        }
    }

    /// The beds that the app shows, which are none while Garden v2 is off.
    pub async fn beds_shown(&self, profile: &str) -> Vec<GardenBed> {
        if profile.is_empty() || !self.is_on(&GARDEN_V2_ENABLED) {
            return Vec::new();
        }
        match self.beds_in_profile(profile).await {
            Ok(beds) => {
                let shown = beds.beds.iter();
                shown
                    .map(|bed| self.bed_wire(bed, beds.stamps[&bed.id]))
                    .collect()
            }
            Err(err) => {
                self.logf(&format!("garden: reading beds for broadcast: {err}"));
                Vec::new()
            }
        }
    }

    async fn resolve_bed_repos(
        self: &Arc<Self>,
        asker: &Asker,
        raw: &[String],
        current: &[RepoPath],
    ) -> Result<BedRepositories> {
        let addresses = current
            .iter()
            .map(|path| (self.bed_repo_address(path), path));
        let previous: HashMap<String, &RepoPath> = addresses.collect();
        let mut names = HashSet::new();
        let mut repos = BedRepositories::default();
        for entry in raw {
            let repo = validate_bed_repo(entry)?;
            if is_repository_name(repo) {
                if names.insert(to_lower(repo)) {
                    repos.names.push(repo.into());
                }
                continue;
            }
            let path = match previous.get(repo) {
                Some(path) => (*path).clone(),
                None => {
                    let Place { machine, path } = self.named_place(asker, repo).await?;
                    RepoPath { path, machine }
                }
            };
            if !repos.paths.contains(&path) {
                repos.paths.push(path);
            }
        }
        let count = repos.names.len() + repos.paths.len();
        if count > MAX_BED_REPOS {
            return refuse(
                REFUSAL_LIMIT,
                format!("a bed holds at most {MAX_BED_REPOS} repos, asked for {count}"),
            );
        }
        Ok(repos)
    }

    pub async fn resolve_bed(&self, profile: &str, reference: &str) -> Result<Bed> {
        let beds = self.beds_in_profile(profile).await?;
        if let Some(bed) = find_bed(&beds.beds, reference) {
            return Ok(bed.clone());
        }
        let named = quote(reference.trim());
        if beds.beds.is_empty() {
            return refuse(
                REFUSAL_NOT_FOUND,
                format!(
                    "no bed {named} exists in this profile, and this profile has no beds yet; create one with {{attn seed bed add \"<name>\"}}"
                ),
            );
        }
        let names: Vec<&str> = beds.beds.iter().map(|bed| &bed.name[..]).collect();
        refuse(
            REFUSAL_NOT_FOUND,
            format!(
                "no bed {named} exists in this profile; existing beds are {} ({{attn seed bed ls}})",
                names.join(", ")
            ),
        )
    }

    pub async fn bed_for_planting(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        from: &PlantedFrom,
    ) -> Result<String> {
        let (asked, on) = (from.bed.trim(), self.is_on(&GARDEN_V2_ENABLED));
        if !asked.is_empty() {
            self.require_garden_v2()?;
            if !from.part_of.is_empty() {
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "a child seed inherits its root plot's bed; omit the bed here or assign the root plot with {{attn seed bed assign {} <bed>}}",
                        from.part_of
                    ),
                );
            }
        }
        if !on || !from.part_of.is_empty() {
            return Ok(String::new());
        }
        if !asked.is_empty() {
            return Ok(self.resolve_bed(&from.profile_id, asked).await?.id);
        }
        match self.beds_in_profile(&from.profile_id).await {
            Ok(beds) if !beds.beds.is_empty() => {}
            _ => return Ok(String::new()),
        }
        let repo = self.planters_repo(ctx, from).await;
        if let Some(err) = ctx.err() {
            return Err(Error::Other(err.to_string()));
        }
        Ok(self.bed_of_repo(&from.profile_id, &repo).await)
    }

    /// The bed that holds the seeds of a repository, or the empty string.
    pub async fn bed_of_repo(&self, profile: &str, repo: &Place) -> String {
        if !self.is_on(&GARDEN_V2_ENABLED) {
            return String::new();
        }
        let Ok(beds) = self.beds_in_profile(profile).await else {
            return String::new();
        };
        let matches = |binding: &RepoPath| {
            let bound = Place {
                machine: self.machine_id_of(&binding.machine),
                path: binding.path.clone(),
            };
            match &bound.path[..] {
                "/" => *repo == bound,
                _ => repo.at_or_below(&bound),
            }
        };
        let bed = match_bed_for_repo(&beds.beds, &repo.path, matches);
        bed.map(|bed| bed.id.clone()).unwrap_or_default()
    }

    /// Go's bedRepoAt: the main checkout of the repository that a folder is in, else the folder. None for no folder.
    async fn repo_at(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        machine: &str,
        folder: &str,
    ) -> Option<Place> {
        if folder.is_empty() {
            return None;
        }
        let inspected = match self.is_here(machine) {
            false => self.inspect_remote_checkout(ctx, machine, folder).await,
            true => {
                let asked = CheckoutInspectMessage {
                    cwd: folder.into(),
                    ..CheckoutInspectMessage::new()
                };
                self.inspect_checkout(ctx, asked).await
            }
        };
        let seen = inspected.ok()?;
        let paths = [seen.main_repo, seen.repo_root, seen.cwd];
        let path = paths.into_iter().find(|path| !path.is_empty());
        Some(Place {
            machine: self.machine_id_of(machine),
            path: path.unwrap_or_default(),
        })
    }

    async fn planters_repo(self: &Arc<Self>, ctx: &CancelCtx, from: &PlantedFrom) -> Place {
        let directory = from.directory.trim();
        if !directory.is_empty() {
            let origin = self.origin_host(ctx);
            return self
                .repo_at(ctx, &origin, directory)
                .await
                .unwrap_or_default();
        }
        let Some(session) = self.store.session(from.session.trim()).await else {
            return Place::default();
        };
        let Some(machine) = self.session_machine(&session.id).await else {
            return Place::default();
        };
        let said = |repo: &Option<String>| repo.clone().filter(|repo| !repo.is_empty());
        if let Some(repo) = said(&session.main_repo).or(said(&session.repository)) {
            return self.place(&machine, &repo).await;
        }
        match self.repo_at(ctx, &machine, &session.directory).await {
            Some(repo) if !repo.path.is_empty() => repo,
            _ => self.place(&machine, &session.directory).await,
        }
    }

    fn require_unique_bed(
        &self,
        beds: &GardenBeds,
        bed: &Bed,
        repos: &BedRepositories,
    ) -> Result<()> {
        let others = || beds.beds.iter().filter(|other| other.id != bed.id);
        for other in others() {
            if equal_fold(&other.name, &bed.name) || equal_fold(&other.slug, &bed.slug) {
                return refuse(
                    REFUSAL_CONFLICT,
                    format!(
                        "a bed named {} ({}) already exists in this profile",
                        quote(&other.name),
                        other.id
                    ),
                );
            }
        }
        for other in others() {
            let held = &other.repositories;
            let named = |name: &&String| held.names.iter().any(|held| equal_fold(name, held));
            let taken = repos.names.iter().find(named).cloned().or_else(|| {
                let path = repos.paths.iter().find(|path| held.paths.contains(path))?;
                Some(self.bed_repo_address(path))
            });
            if let Some(taken) = taken {
                return refuse(
                    REFUSAL_CONFLICT,
                    format!(
                        "repo {} is already assigned to bed {} ({}); remove it there first",
                        quote(&taken),
                        quote(&other.name),
                        other.id
                    ),
                );
            }
        }
        Ok(())
    }

    pub async fn list_beds(&self, profile: &str) -> Result<SeedBedListResult> {
        self.require_garden_v2()?;
        let beds = self.beds_in_profile(profile).await?;
        let garden = self.remembered_garden_seeds().await?.in_profile(profile);
        let mut open: HashMap<&str, i64> = HashMap::new();
        for seed in garden.seeds.iter().filter(|seed| !closed(&seed.status)) {
            *open
                .entry(effective_bed_id(seed, &garden.plots))
                .or_default() += 1;
        }
        let summaries = beds.beds.iter().map(|bed| {
            let wire = self.bed_wire(bed, beds.stamps[&bed.id]);
            SeedBedSummary {
                created_at: wire.created_at,
                id: wire.id,
                name: wire.name,
                note: wire.note,
                open_count: open.get(&bed.id[..]).copied().unwrap_or_default(),
                profile_id: wire.profile_id,
                repos: wire.repos,
                slug: wire.slug,
                updated_at: wire.updated_at,
            }
        });
        Ok(SeedBedListResult {
            beds: summaries.collect(),
        })
    }

    async fn bed_result(&self, bed: &Bed, written: Stamp) -> SeedBedResult {
        let beds = self.beds_in_profile(&bed.profile_id).await;
        let saved = beds.ok().and_then(|beds| beds.stamps.get(&bed.id).copied());
        SeedBedResult {
            bed: self.bed_wire(bed, saved.unwrap_or(written)),
            changed: Some(true),
        }
    }

    pub async fn add_bed(
        self: &Arc<Self>,
        asker: &Asker,
        profile: &str,
        name: &str,
        note: &str,
        repos: &[String],
    ) -> Result<SeedBedResult> {
        self.require_garden_v2()?;
        let name = validate_bed_name(name)?;
        let mut bed = Bed {
            id: String::new(),
            profile_id: profile.into(),
            name: name.into(),
            slug: bed_slug(name),
            note: validate_bed_note(note)?.into(),
            repositories: self.resolve_bed_repos(asker, repos, &[]).await?,
        };
        let _changing = self.garden.bed_changes.lock().await;
        let existing = self.beds_in_profile(profile).await?;
        self.require_unique_bed(&existing, &bed, &bed.repositories)?;
        self.garden_collection(COLLECTION_BEDS).await?;
        let mut attempt = 0;
        loop {
            attempt += 1;
            bed.id = new_bed_id();
            let write = put(COLLECTION_BEDS, &bed.id, bed.encode()?, Some(EXPECT_ABSENT));
            let now = self.clock.wall();
            match self.documents.commit_all(vec![write], now).await {
                Ok(written) => {
                    self.announce_committed().await;
                    let stamp = Stamp {
                        rev: written[0].rev,
                        created_at: now,
                        updated_at: now,
                    };
                    return Ok(self.bed_result(&bed, stamp).await);
                }
                Err(taken @ DocError::Conflict(_)) if attempt == MINT_ATTEMPTS => {
                    return Err(Error::Other(format!(
                        "minted {MINT_ATTEMPTS} bed ids and every one was taken: {taken}"
                    )));
                }
                Err(DocError::Conflict(_)) => {}
                Err(err) => return Err(err.into()),
            }
        }
    }

    pub async fn set_bed(
        self: &Arc<Self>,
        asker: &Asker,
        profile: &str,
        reference: &str,
        patch: BedPatch,
    ) -> Result<SeedBedResult> {
        self.require_garden_v2()?;
        let mut reference = reference.to_string();
        let mut repositories = None;
        if let Some(repos) = &patch.repos {
            let bed = self.resolve_bed(profile, &reference).await?;
            if self.bed_repo_addresses(&bed.repositories) != *repos {
                let current = &bed.repositories.paths;
                repositories = Some(self.resolve_bed_repos(asker, repos, current).await?);
            }
            reference = bed.id;
        }
        let _changing = self.garden.bed_changes.lock().await;
        let existing = self.beds_in_profile(profile).await?;
        let Some(current) = find_bed(&existing.beds, &reference) else {
            self.resolve_bed(profile, &reference).await?;
            return refuse(REFUSAL_CONFLICT, "the bed changed; try again");
        };
        let mut next = current.clone();
        if let Some(name) = &patch.name {
            next.name = validate_bed_name(name)?.into();
            next.slug = bed_slug(&next.name);
        }
        if let Some(note) = &patch.note {
            next.note = validate_bed_note(note)?.into();
        }
        if let Some(repositories) = repositories {
            next.repositories = repositories;
        }
        let stamp = existing.stamps[&current.id];
        if next == *current {
            return Ok(SeedBedResult {
                bed: self.bed_wire(current, stamp),
                changed: Some(false),
            });
        }
        let changed = match next.repositories == current.repositories {
            true => BedRepositories::default(),
            false => next.repositories.clone(),
        };
        self.require_unique_bed(&existing, &next, &changed)?;
        let write = put(COLLECTION_BEDS, &next.id, next.encode()?, Some(stamp.rev));
        let now = self.clock.wall();
        let written = self.documents.commit_all(vec![write], now).await?;
        self.announce_committed().await;
        let stamp = Stamp {
            rev: written[0].rev,
            updated_at: now,
            ..stamp
        };
        Ok(self.bed_result(&next, stamp).await)
    }

    pub async fn remove_bed(&self, profile: &str, reference: &str) -> Result<SeedBedDeleteResult> {
        self.require_garden_v2()?;
        let _changing = self.garden.bed_changes.lock().await;
        let existing = self.beds_in_profile(profile).await?;
        let Some(bed) = find_bed(&existing.beds, reference) else {
            self.resolve_bed(profile, reference).await?;
            return refuse(REFUSAL_CONFLICT, "the bed changed; try again");
        };
        let removal = Write {
            change: Change::Delete,
            ..put(
                COLLECTION_BEDS,
                &bed.id,
                String::new(),
                Some(existing.stamps[&bed.id].rev),
            )
        };
        let removing = async {
            let written = self
                .documents
                .commit_all(vec![removal], self.clock.wall())
                .await?;
            if written[0].changed {
                self.announce_committed().await;
            }
            self.clear_bed(profile, &bed.id).await
        };
        Ok(SeedBedDeleteResult {
            unassigned_seeds: self.snapshots.coalesce(removing).await?,
            id: bed.id.clone(),
            name: bed.name.clone(),
        })
    }

    /// Takes every seed out of a bed, and answers with how many there were.
    async fn clear_bed(&self, profile: &str, bed: &str) -> Result<i64> {
        let garden = self.remembered_garden_seeds().await?.in_profile(profile);
        let mut cleared = 0;
        for planted in garden.seeds.iter().filter(|seed| seed.bed_id == bed) {
            for _ in 0..WRITE_ATTEMPTS {
                let Ok((seed, stamp)) = self.read_seed(&planted.id).await else {
                    break;
                };
                if seed.bed_id != bed {
                    break;
                }
                let next = Seed {
                    bed_id: String::new(),
                    ..seed
                };
                let change = SeedChange {
                    author: Some(Actor::USER),
                    ..SeedChange::default()
                };
                match self.write_seed_change(&next, stamp.rev, &change).await {
                    Ok(_) => cleared += 1,
                    Err(err) if err.is_conflict() => continue,
                    Err(err) => self.logf(&format!(
                        "garden: clearing bed {bed} from seed {}: {err}",
                        planted.id
                    )),
                }
                break;
            }
        }
        Ok(cleared)
    }

    async fn refuse_without_standing(
        &self,
        seed: &Seed,
        setter: Option<&Actor>,
        action: &str,
    ) -> Result<()> {
        match self.check_seed_standing(seed, setter, action).await {
            Err(err) => refuse(REFUSAL_NOT_TENDER, err.to_string()),
            Ok(()) => Ok(()),
        }
    }

    /// The seed at the top of the plots that a seed is in, or the first parent above it that is not planted.
    async fn root_of(&self, seed: &Seed) -> String {
        let mut root = seed.id.clone();
        let Ok(read) = self.read_garden(&seed.profile_id).await else {
            return root;
        };
        let mut seen = HashSet::from([root.clone()]);
        let mut parent = parent_of(seed);
        while let Some(id) = parent.filter(|id| !seen.contains(*id)) {
            root = id.into();
            let Some(above) = read.plots().seed(id) else {
                break;
            };
            seen.insert(root.clone());
            parent = parent_of(above);
        }
        root
    }

    pub async fn assign_bed(
        self: &Arc<Self>,
        profile: &str,
        seed_id: &str,
        bed: Option<&str>,
        setter: Option<&Actor>,
        cause: &str,
    ) -> Result<SeedBedAssignResult> {
        self.require_garden_v2()?;
        let bed_id = match bed {
            Some(bed) => self.resolve_bed(profile, bed).await?.id,
            None => String::new(),
        };
        for _ in 0..WRITE_ATTEMPTS {
            let (seed, stamp) = self.read_seed(seed_id).await?;
            if parent_of(&seed).is_some() {
                let root = self.root_of(&seed).await;
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "{} is part of {root} and inherits its root plot's bed; assign the root plot instead: {{attn seed bed assign {root} <bed>}}",
                        seed.id
                    ),
                );
            }
            self.refuse_without_standing(&seed, setter, "change its bed")
                .await?;
            if seed.bed_id == bed_id {
                return Ok(SeedBedAssignResult {
                    changed: false,
                    seed: self.seed_wire(&seed, stamp).await,
                });
            }
            let next = Seed {
                bed_id: bed_id.clone(),
                ..seed
            };
            if let Some(seed) = self.write_quietly(&next, stamp, setter, cause).await? {
                return Ok(SeedBedAssignResult {
                    changed: true,
                    seed,
                });
            }
        }
        refuse(
            REFUSAL_CONFLICT,
            format!(
                "{seed_id} was rewritten under all {WRITE_ATTEMPTS} attempts to change its bed; try again"
            ),
        )
    }

    /// Writes a seed whose change is no event of its log. None when somebody else changed it first.
    async fn write_quietly(
        self: &Arc<Self>,
        next: &Seed,
        stamp: Stamp,
        author: Option<&Actor>,
        cause: &str,
    ) -> Result<Option<attn_protocol::Seed>> {
        let change = SeedChange {
            author: author.cloned(),
            cause: SessionID::from(cause),
            ..SeedChange::default()
        };
        match self.write_seed_change(next, stamp.rev, &change).await {
            Ok(written) => Ok(Some(self.seed_wire(next, written.stamp).await)),
            Err(err) if err.is_conflict() => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Sets a seed's one-line status. None clears it.
    pub async fn set_pulse(
        self: &Arc<Self>,
        seed_id: &str,
        text: Option<&str>,
        setter: Option<&Actor>,
        cause: &str,
    ) -> Result<SeedPulseResult> {
        self.require_garden_v2()?;
        let text = match text {
            Some(text) => validate_pulse(text)?,
            None => "",
        };
        for _ in 0..WRITE_ATTEMPTS {
            let (seed, stamp) = self.read_seed(seed_id).await?;
            if closed(&seed.status) {
                return refuse(
                    REFUSAL_WRONG_STATE,
                    format!(
                        "{id} is {}; reopen it with {{attn seed replant {id}}} before updating its pulse",
                        seed.status,
                        id = seed.id
                    ),
                );
            }
            self.refuse_without_standing(&seed, setter, "update its pulse")
                .await?;
            if seed.pulse == text && (!text.is_empty() || seed.pulse_at.is_empty()) {
                return Ok(SeedPulseResult {
                    changed: false,
                    seed: self.seed_wire(&seed, stamp).await,
                });
            }
            let next = Seed {
                pulse: text.into(),
                pulse_at: match text {
                    "" => String::new(),
                    _ => golang::rfc3339_nano(self.clock.wall()),
                },
                ..seed
            };
            if let Some(seed) = self.write_quietly(&next, stamp, setter, cause).await? {
                return Ok(SeedPulseResult {
                    changed: true,
                    seed,
                });
            }
        }
        refuse(
            REFUSAL_CONFLICT,
            format!(
                "{seed_id} was rewritten under all {WRITE_ATTEMPTS} attempts to update its pulse; try again"
            ),
        )
    }
}
