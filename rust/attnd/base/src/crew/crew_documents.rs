use std::time::SystemTime;

use attn_rt::golang::{quote, timeparse};

const HANDOFF_STAMP_LAYOUT: &str = "2006-01-02T15-04Z";

const RFC3339_LAYOUT: &str = "2006-01-02T15:04:05Z07:00";

pub fn crew_handoff_time(filename: &str) -> Result<SystemTime, String> {
    let length = HANDOFF_STAMP_LAYOUT.len();
    let named = filename
        .strip_suffix(".md")
        .filter(|_| filename.len() > length);
    let stamp = named.and_then(|_| filename.get(..length));
    let stamp = stamp.filter(|_| filename.as_bytes()[length] == b'-');
    let Some(stamp) = stamp else {
        return Err(format!(
            "handoff filename {} does not carry a {HANDOFF_STAMP_LAYOUT} UTC date",
            quote(filename)
        ));
    };
    let clock = stamp.strip_suffix('Z');
    let parsed = match clock.and_then(|clock| clock.rsplit_once('-')) {
        Some((hour, minute)) => {
            let seconds = format!(":{minute}:00Z");
            timeparse::rfc3339(format!("{hour}{seconds}").as_bytes()).map_err(|err| {
                err.replace(&seconds, &format!("-{minute}Z"))
                    .replace(RFC3339_LAYOUT, HANDOFF_STAMP_LAYOUT)
            })
        }
        None => Err(format!(
            "parsing time {} as {}",
            quote(stamp),
            quote(HANDOFF_STAMP_LAYOUT)
        )),
    };
    parsed.map_err(|err| {
        format!(
            "handoff filename {} has an invalid date: {err}",
            quote(filename)
        )
    })
}
