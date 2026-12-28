use super::{
    ChatConnection, Choice, Harness, HarnessModel, Mark, ModelRow, Open, Picker, Rules, Source,
    State, harness_at,
};
use attn_protocol::{ChatLimit, ChatPayer, ModelPrice};

pub(crate) fn connections<'a>(state: &'a State, harness: &Harness) -> &'a [ChatConnection] {
    state
        .window
        .accounts
        .listed(harness)
        .and_then(|p| p.connections.as_deref())
        .unwrap_or_default()
}

pub(super) fn for_source<'a>(
    state: &'a State,
    rules: &Rules,
    source: &Source,
) -> &'a [ChatConnection] {
    if !rules.one_shot
        && rules
            .harnesses
            .iter()
            .any(|h| h.chat && h.id == source.harness())
    {
        connections(state, &harness_at(rules, source.harness()))
    } else {
        &[]
    }
}

pub(crate) fn serving<'a>(
    connections: &'a [ChatConnection],
    provider: &str,
) -> Option<&'a ChatConnection> {
    connections
        .iter()
        .find(|c| c.serves.iter().any(|s| s == provider))
}

pub(crate) fn payer<'a>(c: &'a ChatConnection, provider: &str) -> Option<&'a ChatPayer> {
    c.payers.as_ref()?.iter().find(|p| p.serves == provider)
}

pub(crate) fn limit<'a>(c: &'a ChatConnection, provider: &str, now: i64) -> Option<&'a ChatLimit> {
    limits(c, provider, now)
        .filter(|l| l.percent >= 100)
        .max_by_key(|l| l.resets_at)
}

pub(super) fn limits<'a>(
    c: &'a ChatConnection,
    provider: &str,
    now: i64,
) -> impl Iterator<Item = &'a ChatLimit> {
    c.limits
        .iter()
        .flatten()
        .filter(move |l| l.resets_at * 1000 > now && l.serves.iter().any(|s| s == provider))
}

pub(super) fn used(l: &ChatLimit) -> String {
    let period = match l.name.as_str() {
        "weekly" => "the week".into(),
        "monthly" => "the month".into(),
        name => name
            .strip_suffix("-hour")
            .map_or_else(|| name.into(), |hours| format!("{hours} hours")),
    };
    format!("{}% of {period}", l.percent)
}

pub(super) fn mark(state: &State, c: &ChatConnection) -> rune::IconSource {
    crate::harness::logo::provider(state, c.logo.as_deref())
}

pub(crate) fn status(c: &ChatConnection, now: i64) -> (String, bool) {
    match (c.state.as_str(), c.payers.iter().flatten().next()) {
        ("ended", _) => ("Ended".into(), true),
        ("refused", _) => ("Refused".into(), true),
        ("connected", Some(first)) => {
            if limit(c, &first.serves, now).is_some() {
                (format!("{} limit", first.short), true)
            } else {
                (first.short.clone(), false)
            }
        }
        _ => ("Connect".into(), false),
    }
}

pub(crate) fn price(price: &ModelPrice) -> String {
    let dollars = |value: f64| {
        if value.fract() == 0.0 || value * 100.0 < 1.0 {
            format!("${value}")
        } else {
            format!("${value:.2}")
        }
    };
    format!("{} / {}", dollars(price.input), dollars(price.output))
}

pub(super) fn heading(c: &ChatConnection, provider: &str, now: i64) -> Option<(String, String)> {
    let p = payer(c, provider)?;
    let detail = if p.per_token {
        "$ in / out per million".into()
    } else if let Some(l) = limit(c, provider, now) {
        format!(
            "at its limit until {}",
            crate::calendar::clock_or_day(l.resets_at * 1000, now)
        )
    } else if let Some(l) = limits(c, provider, now).next() {
        format!("{} used", used(l))
    } else {
        "your plan pays".into()
    };
    Some((p.name.clone(), detail))
}

pub(super) fn selected<'a>(
    connections: &'a [ChatConnection],
    picked: Option<&HarnessModel>,
    id: Option<&str>,
) -> Option<&'a ChatConnection> {
    if let Some(id) = id {
        return connections.iter().find(|c| c.id == id);
    }
    picked
        .and_then(|m| serving(connections, &m.provider))
        .or_else(|| connections.first())
}

pub(super) fn choices(
    p: &Picker,
    source: &Source,
    c: &ChatConnection,
    rows: &[ModelRow],
) -> Vec<Choice> {
    let mut list = Vec::new();
    if c.state != "connected" {
        return list;
    }
    for payer in c.payers.iter().flatten() {
        let serves = &payer.serves;
        let folded = !p.unfolded.iter().any(|(s, g)| s == source && g == serves);
        let mut later = Vec::new();
        let mut expand = !folded;
        for (i, r) in rows.iter().enumerate() {
            if !r.enabled || &r.provider != serves {
                continue;
            }
            if r.more {
                expand |= r.chosen || matches!(&p.model,Some(Mark::Model(id)) if id==&r.id);
                later.push(Choice::Model(i));
            } else {
                list.push(Choice::Model(i));
            }
        }
        if expand {
            list.extend(later);
        } else if !later.is_empty() {
            list.push(Choice::More(serves.clone(), later.len()));
        }
    }
    list
}

pub(super) fn choice_group<'a>(o: &'a Open, choice: &'a Choice) -> &'a str {
    match choice {
        Choice::Model(i) => &o.shown.rows[*i].provider,
        Choice::More(group, _) => group,
    }
}

pub(crate) enum Availability<'a> {
    Choose,
    Checking,
    Gone,
    NotOnKey(&'a HarnessModel),
    Connect(&'a ChatConnection),
    Answer(&'a ChatConnection, &'a HarnessModel, &'a ChatPayer),
}

impl Availability<'_> {
    pub(crate) fn words(&self, now: i64) -> (String, bool) {
        match self {
            Self::Choose => (String::new(), false),
            Self::Checking => ("checking models…".into(), false),
            Self::Gone => ("no longer offered".into(), true),
            Self::NotOnKey(_) => ("not on this key".into(), true),
            Self::Connect(c) => (
                match c.state.as_str() {
                    "refused" => "key refused",
                    "ended" => "sign-in ended",
                    _ => "not connected",
                }
                .into(),
                true,
            ),
            Self::Answer(c, m, payer) => {
                if limit(c, &m.provider, now).is_some() {
                    return (format!("{} limit", payer.short), true);
                }
                (payer.label.clone(), false)
            }
        }
    }
}

pub(crate) fn availability<'a>(
    state: &'a State,
    harness: &Harness,
    id: &str,
) -> Option<Availability<'a>> {
    let connections = connections(state, harness);
    if connections.is_empty() {
        return None;
    }
    if id.is_empty() {
        return Some(Availability::Choose);
    }
    let entry = super::catalogs::at(
        state,
        &harness.host,
        false,
        &harness.agent,
        super::CHAT_KIND,
        true,
    );
    let Some(catalog) = entry.catalog else {
        return Some(Availability::Checking);
    };
    let Some(model) = catalog.models.iter().find(|m| m.id == id) else {
        return Some(Availability::Gone);
    };
    let Some(c) = serving(connections, &model.provider) else {
        return Some(Availability::Gone);
    };
    if c.state != "connected" {
        return Some(Availability::Connect(c));
    }
    let Some(payer) = payer(c, &model.provider) else {
        return Some(Availability::NotOnKey(model));
    };
    Some(if model.access == "unsupported" {
        Availability::Gone
    } else {
        Availability::Answer(c, model, payer)
    })
}
