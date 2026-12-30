use std::collections::{BTreeMap, BTreeSet};

use attn_tile::store::Change;
use attn_tile::{Data, GardenAsk, SeedFilter, SeedsAsk, Wanted};
use serde_json::{Value, json};

const FAILED: &str = "Could not search the garden";

#[derive(Default)]
struct Sought {
    request: Option<String>,
    garden_at: Option<u64>,
    seeds: Data,
    total: i64,
}

/// What this view's screen reads with `read.seeds`. The phone app asks the home for it, once for each ask and again
/// once the garden has changed since.
#[derive(Default)]
pub struct Seeds {
    sought: BTreeMap<SeedsAsk, Sought>,
    garden_at: u64,
}

impl Seeds {
    pub fn garden_changed(&mut self) {
        self.garden_at += 1;
    }

    /// What to ask the phone app for, `{"id", "seeds": {"search", "closed"?, "worker_of"?, "ids"?, "first", "after"?}}`.
    pub fn ask(
        &mut self,
        wanted: Vec<Wanted<SeedsAsk>>,
        mut id: impl FnMut() -> String,
    ) -> Vec<Value> {
        let looked_at: BTreeSet<SeedsAsk> = (wanted
            .iter()
            .flat_map(|wanted| wanted.asked.iter().cloned()))
        .collect();
        let given = wanted.into_iter().flat_map(|wanted| wanted.given);
        let keep: BTreeSet<SeedsAsk> = given.chain(looked_at.iter().cloned()).collect();
        self.sought.retain(|ask, _| keep.contains(ask));
        let mut asked = Vec::new();
        for ask in looked_at {
            let sought = self.sought.entry(ask.clone()).or_default();
            if sought.request.is_some() || sought.garden_at == Some(self.garden_at) {
                continue;
            }
            let SeedsAsk {
                search,
                closed,
                worker_of,
                ids,
                bed,
                plot,
                tender,
                first,
                after,
            } = ask;
            let id = id();
            let mut seeds = json!({ "search": search, "first": first });
            if let Some(closed) = closed {
                seeds["closed"] = json!(closed);
            }
            if let Some(worker_of) = worker_of {
                seeds["worker_of"] = json!(worker_of);
            }
            if let Some(ids) = ids {
                seeds["ids"] = json!(ids);
            }
            match bed {
                Some(SeedFilter::Id(bed_id)) => seeds["bed_id"] = json!(bed_id),
                Some(SeedFilter::None) => seeds["no_bed"] = json!(true),
                None => {}
            }
            match plot {
                Some(SeedFilter::Id(plot_id)) => seeds["plot_id"] = json!(plot_id),
                Some(SeedFilter::None) => seeds["no_plot"] = json!(true),
                None => {}
            }
            match tender {
                Some(SeedFilter::Id(tender_id)) => seeds["tender_id"] = json!(tender_id),
                Some(SeedFilter::None) => seeds["no_tender"] = json!(true),
                None => {}
            }
            if let Some(after) = after {
                seeds["after"] = json!(after);
            }
            asked.push(json!({ "id": id, "seeds": seeds }));
            sought.garden_at = Some(self.garden_at);
            sought.request = Some(id);
        }
        asked
    }

    /// The change to the module data that the answer makes, or none when no ask waits for it.
    pub fn answer(&mut self, answer: &Value) -> Option<Change> {
        let id = answer["id"].as_str()?;
        let (ask, sought) =
            (self.sought.iter_mut()).find(|(_, sought)| sought.request.as_deref() == Some(id))?;
        sought.request = None;
        let found = &answer["result"];
        let error = if answer["outcome"] == "ok" {
            sought.seeds = crate::data(&found["seeds"]);
            sought.total = found["total"].as_i64().unwrap_or_default();
            None
        } else {
            Some(answer["reason"].as_str().unwrap_or(FAILED))
        };
        let seeds = match &sought.seeds {
            Data::Nil => Data::List(Vec::new()),
            seeds => seeds.clone(),
        };
        let mut fields = BTreeMap::from([
            ("seeds".to_owned(), seeds),
            ("total".to_owned(), Data::Integer(sought.total)),
        ]);
        if let Some(error) = error {
            fields.insert("error".to_owned(), Data::from(error));
        }
        Some(Change::put(ask.path(), Data::Map(fields)))
    }
}
