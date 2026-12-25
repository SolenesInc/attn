//! Who holds an ask, waits on a seed or runs in a session, in the words that attn's own data gives a module.

use std::collections::HashMap;

use attn_asks::ask::awaits_answer;
use attn_protocol::go_values::STATUS_GROWING;
use attn_protocol::{Ask, CrewMember, Seed, SeedWaitView, Session, WaitTender};
use attn_rt::golang::text::to_lower;

use crate::daemon::Daemon;

/// The name of each harness by its id.
#[derive(Default)]
pub struct HarnessNames(pub HashMap<String, String>);

#[derive(Default)]
pub struct ModuleFacts {
    pub profile: String,
    pub harnesses: HarnessNames,
    pub sessions: Vec<Session>,
    pub crew: Vec<CrewMember>,
    pub asks: Vec<Ask>,
    pub seeds: Vec<Seed>,
}

pub fn open_wait(seed: &Seed) -> Option<&SeedWaitView> {
    let wait = seed.wait.as_ref()?;
    (wait.ended.is_none() && seed.status == STATUS_GROWING).then_some(wait)
}

pub fn wait_conditions(wait: &SeedWaitView) -> String {
    let pull_requests = wait.pull_requests.iter();
    let pull_requests = pull_requests.map(|pr| format!("PR {}", pull_request_number(&pr.pr_id)));
    let seeds = wait.conditions.iter();
    let seeds = seeds.filter(|condition| condition.kind == "seed_closes");
    let seeds = seeds.map(|condition| format!("{} closes", condition.target));
    pull_requests.chain(seeds).collect::<Vec<_>>().join(" · ")
}

fn pull_request_number(id: &str) -> &str {
    id.rfind('#').map_or(id, |at| &id[at..])
}

impl HarnessNames {
    pub fn display_name(&self, session: &Session) -> String {
        let title = session.title.as_deref().unwrap_or_default();
        match (&session.label[..], title) {
            ("", "") => self.name_of(&session.agent),
            ("", title) => title.into(),
            (label, _) => label.into(),
        }
    }

    fn name_of(&self, id: &str) -> String {
        let id = to_lower(id.trim());
        if id.is_empty() {
            return "Unknown harness".into();
        }
        let known = self.0.get(&id).map(|name| name.trim());
        known.filter(|name| !name.is_empty()).map_or_else(
            || {
                let words = id.split(['-', '_', ' ']).filter(|word| !word.is_empty());
                words.map(capitalized).collect::<Vec<_>>().join(" ")
            },
            String::from,
        )
    }

    fn tender_name(&self, tender: &WaitTender) -> String {
        match &tender.label[..] {
            "" => self.name_of(&tender.agent),
            label => label.into(),
        }
    }
}

impl Daemon {
    pub fn harness_names(&self) -> HarnessNames {
        let all = self.harnesses().all().into_iter();
        HarnessNames(all.map(|h| (h.id, h.display_name)).collect())
    }
}

fn capitalized(word: &str) -> String {
    let mut rest = word.chars();
    let first = rest.next().map(to_upper);
    first.into_iter().chain(rest).collect()
}

/// One character for one, as Go does it: "ß" stays as it is.
pub fn to_upper(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(upper), None) => upper,
        _ => c,
    }
}

fn crew_display_name(id: &str) -> String {
    match id.trim() {
        "attn" => "attn".into(),
        id => capitalized(id),
    }
}

fn text(field: &Option<String>) -> &str {
    field.as_deref().unwrap_or_default()
}

impl ModuleFacts {
    pub fn waiter_name(&self, seed: &Seed) -> String {
        if let Some(waiter) = seed.wait.as_ref().and_then(|wait| wait.tender.as_ref()) {
            return self.harnesses.tender_name(waiter);
        }
        let Some(tender) = &seed.tender else {
            return seed.id.clone();
        };
        let id = tender.session_id.as_deref().unwrap_or_default();
        let mut sessions = self.sessions.iter();
        let session = sessions.find(|session| !id.is_empty() && session.id == *id);
        session.map_or_else(
            || tender.name.clone(),
            |session| self.harnesses.display_name(session),
        )
    }

    pub fn ask_holder(&self, ask: &Ask) -> Option<&Session> {
        let mut sessions = self.sessions.iter();
        sessions.find(|session| self.ask_belongs_to(ask, session))
    }

    pub fn ask_belongs_to(&self, ask: &Ask, session: &Session) -> bool {
        let member = text(&session.crew_member);
        let seed_id = text(&ask.seed_id);
        if !seed_id.is_empty() {
            let Some(seed) = self.seed(seed_id) else {
                return text(&session.seed_id) == seed_id;
            };
            let Some(tender) = &seed.tender else {
                return ask.session_id == session.id && !awaits_answer(&ask.parts);
            };
            let of_member = !member.is_empty() && *tender.r#ref == *format!("member:{member}");
            return of_member || tender.session_id.as_ref() == Some(&session.id);
        }
        match text(&ask.crew_member) {
            "" => ask.session_id == session.id,
            asker => member == asker,
        }
    }

    pub fn seed(&self, id: &str) -> Option<&Seed> {
        self.seeds.iter().find(|seed| seed.id == id)
    }

    pub fn has_chief(&self) -> bool {
        let mut crew = self.crew.iter();
        crew.any(|member| member.chief == Some(true) && member.profile_id == self.profile)
    }

    pub fn ask_from(&self, ask: &Ask, holder: Option<&Session>) -> String {
        if holder.is_some_and(|holder| holder.chief_of_staff == Some(true)) {
            return "Chief".into();
        }
        let member = text(&ask.crew_member);
        if !member.is_empty() {
            let name = crew_display_name(member);
            return match holder {
                Some(_) => name,
                None => format!("{name} (between sessions)"),
            };
        }
        if let Some(holder) = holder {
            return self.harnesses.display_name(holder);
        }
        if let Some(tender) = self.waiting_tender(ask) {
            return format!("{} · waiting", self.harnesses.tender_name(tender));
        }
        match (text(&ask.seed_id), text(&ask.seed_title)) {
            ("", _) => "Closed agent".into(),
            (id, "") => format!("waiting for the next tender of {id}"),
            (_, title) => format!("waiting for the next tender of {title}"),
        }
    }

    fn waiting_tender(&self, ask: &Ask) -> Option<&WaitTender> {
        let wait = self.seed(text(&ask.seed_id))?.wait.as_ref()?;
        wait.tender.as_ref().filter(|_| wait.ended.is_none())
    }
}
