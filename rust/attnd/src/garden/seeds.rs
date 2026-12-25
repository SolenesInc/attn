use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use attn_garden::garden::{
    self, Bed, COLLECTION_BEDS, COLLECTION_SEEDS, NAMESPACE, PlotTree, Seed, Seeds,
};
use attn_protocol::go_values::REFUSAL_NOT_FOUND;
use attn_rt::docstore::{self, Collection, DocError, Document};
use attn_rt::golang::text::to_lower;
use attn_rt::pausepoint;

use super::error::{Result, refuse};
use crate::daemon::Daemon;
use crate::pausepoints;

/// What the garden keeps of a document beside what it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub rev: i64,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl From<&Document> for Stamp {
    fn from(doc: &Document) -> Stamp {
        Stamp {
            rev: doc.rev,
            created_at: doc.created_at,
            updated_at: doc.updated_at,
        }
    }
}

/// Seeds with the newest first.
#[derive(Debug, Clone, Default)]
pub struct GardenSeeds {
    pub seeds: Seeds,
    pub stamps: HashMap<String, Stamp>,
    pub plots: PlotTree,
    unreadable: BTreeMap<String, String>,
}

impl GardenSeeds {
    pub fn why_unreadable(&self, id: &str) -> Option<&str> {
        self.unreadable.get(id).map(String::as_str)
    }

    pub fn first_unreadable(&self) -> Option<&str> {
        self.unreadable.values().next().map(String::as_str)
    }

    fn arrange(mut self) -> Arc<GardenSeeds> {
        let stamps = &self.stamps;
        let created = |seed: &Seed| stamps.get(&seed.id).map(|stamp| stamp.created_at);
        self.seeds
            .sort_by(|a, b| created(b).cmp(&created(a)).then_with(|| b.id.cmp(&a.id)));
        self.plots = PlotTree::new(&self.seeds);
        Arc::new(self)
    }

    /// The garden with one seed as it is about to be.
    pub fn with_seed(&self, next: &Seed, stamp: Stamp) -> Arc<GardenSeeds> {
        let mut seeds = self.seeds.clone();
        for seed in seeds.iter_mut().filter(|seed| seed.id == next.id) {
            *seed = Arc::new(next.clone());
        }
        let mut stamps = self.stamps.clone();
        stamps.insert(next.id.clone(), stamp);
        Arc::new(GardenSeeds {
            plots: PlotTree::new(&seeds),
            seeds,
            stamps,
            unreadable: self.unreadable.clone(),
        })
    }

    pub fn in_profile(self: &Arc<Self>, profile: &str) -> Arc<GardenSeeds> {
        let elsewhere = |seed: &Arc<Seed>| seed.profile_id != profile;
        if profile.is_empty() || !self.seeds.iter().any(elsewhere) {
            return self.clone();
        }
        let mut seeds = self.seeds.clone();
        seeds.retain(|seed| !elsewhere(seed));
        let stamps = seeds.iter().filter_map(|seed| {
            let stamp = self.stamps.get(&seed.id)?;
            Some((seed.id.clone(), *stamp))
        });
        Arc::new(GardenSeeds {
            stamps: stamps.collect(),
            plots: PlotTree::new(&seeds),
            seeds,
            unreadable: BTreeMap::new(),
        })
    }
}

/// Beds by name.
#[derive(Debug, Clone, Default)]
pub struct GardenBeds {
    pub beds: Vec<Bed>,
    pub stamps: HashMap<String, Stamp>,
}

fn by_name(a: &Bed, b: &Bed) -> Ordering {
    let name = to_lower(&a.name).cmp(&to_lower(&b.name));
    name.then_with(|| a.id.cmp(&b.id))
}

impl GardenBeds {
    fn hold(&mut self, bed: Bed, doc: &Document) {
        self.stamps.insert(bed.id.clone(), doc.into());
        self.beds.push(bed);
    }

    fn arrange(mut self) -> Arc<GardenBeds> {
        self.beds.sort_by(by_name);
        Arc::new(self)
    }

    pub fn in_profile(self: &Arc<Self>, profile: &str) -> Arc<GardenBeds> {
        if profile.is_empty() {
            return self.clone();
        }
        let mut beds = self.beds.clone();
        beds.retain(|bed| bed.profile_id == profile);
        let stamps = beds.iter().filter_map(|bed| {
            let stamp = self.stamps.get(&bed.id)?;
            Some((bed.id.clone(), *stamp))
        });
        Arc::new(GardenBeds {
            stamps: stamps.collect(),
            beds,
        })
    }

    pub fn by_id(&self, id: &str) -> Option<&Bed> {
        self.beds.iter().find(|bed| bed.id == id)
    }
}

impl Daemon {
    pub async fn garden_collection(&self, name: &str) -> docstore::Result<Collection> {
        self.documents.collection(NAMESPACE, name).await
    }

    pub async fn remembered_garden_seeds(&self) -> docstore::Result<Arc<GardenSeeds>> {
        let of = self.garden_collection(COLLECTION_SEEDS).await?;
        let read = || self.read_garden_seeds(&of);
        let refresh = |previous, written| self.refresh_garden_seeds(&of, previous, written);
        self.documents
            .remember(&self.garden.seeds, &of, read, refresh)
            .await
    }

    fn hold_seed(&self, into: &mut GardenSeeds, doc: &Document) {
        match Seed::decode(doc.body.as_bytes()) {
            Ok(seed) => {
                into.stamps.insert(seed.id.clone(), doc.into());
                into.seeds.push(Arc::new(seed));
            }
            Err(err) => {
                self.logf(&format!(
                    "garden: seed {} has an unreadable body: {err}",
                    doc.id
                ));
                into.unreadable.insert(doc.id.clone(), err);
            }
        }
    }

    async fn read_garden_seeds(&self, of: &Collection) -> docstore::Result<Arc<GardenSeeds>> {
        pausepoint::at(pausepoints::GARDEN_SEEDS_READING).await;
        let mut out = GardenSeeds::default();
        for doc in self.documents.all(of).await? {
            self.hold_seed(&mut out, &doc);
        }
        Ok(out.arrange())
    }

    async fn refresh_garden_seeds(
        &self,
        of: &Collection,
        previous: Arc<GardenSeeds>,
        written: Vec<String>,
    ) -> docstore::Result<Arc<GardenSeeds>> {
        let changed: HashSet<&str> = written.iter().map(String::as_str).collect();
        let mut out = GardenSeeds {
            seeds: previous.seeds.clone(),
            stamps: previous.stamps.clone(),
            plots: PlotTree::default(),
            unreadable: previous.unreadable.clone(),
        };
        out.seeds.retain(|seed| !changed.contains(&seed.id[..]));
        for id in changed {
            out.stamps.remove(id);
            out.unreadable.remove(id);
            if let Some(doc) = self.documents.get(of, id).await? {
                self.hold_seed(&mut out, &doc);
            }
        }
        Ok(out.arrange())
    }

    pub async fn remembered_garden_beds(&self) -> docstore::Result<Arc<GardenBeds>> {
        let of = match self.garden_collection(COLLECTION_BEDS).await {
            Err(DocError::Undeclared { .. }) => return Ok(Arc::default()),
            of => &of?,
        };
        let read = || async {
            let mut out = GardenBeds::default();
            for doc in self.documents.all(of).await? {
                self.hold_bed(&mut out, &doc);
            }
            Ok(out.arrange())
        };
        let refresh = |previous: Arc<GardenBeds>, written: Vec<String>| async move {
            let changed: HashSet<String> = written.into_iter().collect();
            let mut out = (*previous).clone();
            out.beds.retain(|bed| !changed.contains(&bed.id));
            for id in changed {
                out.stamps.remove(&id);
                if let Some(doc) = self.documents.get(of, &id).await? {
                    self.hold_bed(&mut out, &doc);
                }
            }
            Ok(out.arrange())
        };
        self.documents
            .remember(&self.garden.beds, of, read, refresh)
            .await
    }

    fn hold_bed(&self, into: &mut GardenBeds, doc: &Document) {
        match Bed::decode(doc.body.as_bytes()) {
            Ok(bed) => into.hold(bed, doc),
            Err(err) => self.logf(&format!(
                "garden: bed {} has an unreadable body: {err}",
                doc.id
            )),
        }
    }

    pub async fn beds_in_profile(&self, profile: &str) -> docstore::Result<Arc<GardenBeds>> {
        Ok(self.remembered_garden_beds().await?.in_profile(profile))
    }

    pub async fn read_seed(&self, id: &str) -> Result<(Seed, Stamp)> {
        let id = id.trim();
        garden::validate_id(id)?;
        let of = self.garden_collection(COLLECTION_SEEDS).await?;
        let Some(doc) = self.documents.get(&of, id).await? else {
            return refuse(
                REFUSAL_NOT_FOUND,
                format!("no seed {id} is planted here; `{{attn seed ls}}` lists the garden"),
            );
        };
        Ok((Seed::decode(doc.body.as_bytes())?, (&doc).into()))
    }
}
