use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use attn_asks::automation::{
    CompiledSchedule, DefinitionSpec, RepositoryFilterSpec, ScheduleSpec, ScheduledInput,
    TriggerSpec, compile_schedule, effective, marshal_definition_yaml, parse_definition_yaml,
    parse_pull_request_input, parse_pull_request_url, resolved_trigger_policy, run_guard,
    scheduled_occurrence_key, starter_template_yaml,
};
use attn_rt::golang::{json, parse_rfc3339, rfc3339, zero_time};
use attn_rt::{CancelCtx, files};

use crate::{Answers, Go, VALUES, read, told};

fn parsed(definition: &str) -> Result<(DefinitionSpec, String), String> {
    files::here(|fs| parse_definition_yaml(fs, definition)).map_err(|err| err.to_string())
}

fn compiled(cron: &str, at: &str, zone: &str) -> Result<CompiledSchedule, String> {
    let spec = ScheduleSpec {
        cron: cron.into(),
        at: at.into(),
        time_zone: zone.into(),
    };
    files::here(|fs| compile_schedule(fs, &spec))
}

fn time(stamp: &str) -> SystemTime {
    parse_rfc3339(stamp).unwrap()
}

fn stamps(times: Vec<SystemTime>) -> String {
    let stamps: Vec<String> = times.into_iter().map(rfc3339).collect();
    stamps.join(" ")
}

fn parts<const N: usize>(question: &str) -> [&str; N] {
    let parts: Vec<&str> = question.split('|').collect();
    parts.try_into().unwrap()
}

/// The words after the name of a JSON or YAML reader's fault are the reader's own.
fn but_for_json_words(here: &str, go: &str) -> bool {
    let prefix = "error: parse pull request input: ";
    here == go || here.starts_with(prefix) && go.starts_with(&format!("{prefix}json: "))
}

#[test]
fn a_written_definition_reads_back_the_same() {
    let go: BTreeMap<String, Answers> = serde_json::from_str(VALUES).unwrap();
    let mut read_back = 0;
    for definition in go["automation definition"].keys() {
        if let Ok((spec, canonical)) = parsed(definition) {
            let again = parsed(&marshal_definition_yaml(&spec)).unwrap();
            assert_eq!(again, (spec, canonical.clone()));
            assert_eq!(parsed(&canonical).unwrap(), again);
            read_back += 1;
        }
    }
    assert!(read_back > 50, "only {read_back} definitions were accepted");
}

#[test]
fn definitions_and_requests_are_those_of_go() {
    let mut go = Go::read("automation");
    go.agrees("automation definition", |raw| {
        told(parsed(raw).map(|(_, canonical)| canonical))
    });
    go.agrees("automation yaml", |raw| marshal_definition_yaml(&read(raw)));
    go.agrees("automation starter", |_| starter_template_yaml());
    go.agrees("automation effective", |definition| {
        let (spec, _) = parsed(definition).unwrap();
        let snapshot = effective(&spec, 3).unwrap();
        let (continuity, catch_up) = resolved_trigger_policy(&spec);
        format!(
            "{} {} {continuity} {catch_up} {} {} {}\n",
            json(&snapshot).unwrap(),
            json(&snapshot.clone().on_demand()).unwrap(),
            spec.starts_agent(),
            snapshot.starts_agent(),
            spec.runs_in_automations_queue()
        )
    });
    go.agrees("automation filter", |question| {
        let [filter, identity] = parts(question);
        let filter: RepositoryFilterSpec = read(filter);
        filter.matches(identity).to_string()
    });
    go.agrees_by(
        "automation pull request",
        |raw| {
            told(
                parse_pull_request_input(raw)
                    .map(|input| format!("{} {}", json(&input).unwrap(), input.subject_key())),
            )
        },
        but_for_json_words,
    );
    go.agrees("automation pull request url", |raw| {
        told(parse_pull_request_url(raw).map(|(repository, number)| {
            let (host, owner, name) = (repository.host, repository.owner, repository.name);
            format!("{host} {owner} {name} {number}")
        }))
    });
    go.agrees("automation cron", |question| {
        let [cron, zone, cursor] = parts(question);
        told(compiled(cron, "", zone).map(|compiled| stamps(compiled.upcoming(time(cursor), 7))))
    });
    go.agrees("automation once", |question| {
        let [at, zone] = parts(question);
        told(compiled("", at, zone).map(|compiled| stamps(compiled.upcoming(zero_time(), 2))))
    });
    go.agrees("automation passed", |question| {
        let [at, zone, now, cron] = parts(question);
        let spec = ScheduleSpec {
            cron: cron.into(),
            at: at.into(),
            time_zone: zone.into(),
        };
        match files::here(|fs| spec.refuse_passed_one_time(fs, time(now))) {
            Ok(()) => "<nil>".into(),
            Err(err) => err.to_string(),
        }
    });
    go.agrees("automation due", |question| {
        let [cron, cursor, now] = parts(question);
        let compiled = compiled(cron, "", "America/New_York").unwrap();
        let (instants, all) = compiled.due_instants(time(cursor), time(now), 5);
        format!("{} {all}", stamps(instants))
    });
    go.agrees("automation key", |stamp| {
        let at = time(stamp);
        let input = ScheduledInput::new(at, at + Duration::from_secs(3_600));
        format!("{} {}", scheduled_occurrence_key(at), json(&input).unwrap())
    });
    go.agrees("automation words", |trigger| {
        read::<TriggerSpec>(trigger).routine_words().unwrap()
    });
    go.agrees("automation guard", |question| {
        let (dir, command) = question.split_once('|').unwrap();
        let env = ["SAID=in the environment".to_owned()];
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let ended = runtime.block_on(run_guard(
            &CancelCtx::background(),
            dir,
            Some(&env),
            command,
        ));
        json(&[ended.output, ended.failure]).unwrap()
    });
    go.agrees(
        "automation guard in the environment of its daemon",
        |command| {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let ended = runtime.block_on(run_guard(&CancelCtx::background(), "/", None, command));
            ended.output
        },
    );
    go.all_asked();
}
