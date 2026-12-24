use attn_rt::files::Fs;
use attn_rt::golang::filepath;

use super::zone::Zone;

const LOCAL_TIME_FILE: &str = "/etc/localtime";
const TIME_ZONE_FILE: &str = "/etc/timezone";
const ZONE_INFO_DIR: &str = "zoneinfo/";

const UNKNOWN: &str = "this machine does not say which time zone it is in";

/// The name that the zone database gives this machine's time zone.
pub fn machine_time_zone(fs: &Fs) -> Result<String, String> {
    let linked = |path: &str| {
        let target = fs.read_link(path).ok()?;
        Some(target.to_string_lossy().into_owned())
    };
    if let Some(set) = std::env::var_os("TZ") {
        let set = set.to_string_lossy();
        let name = set.strip_prefix(':').unwrap_or(&set);
        if name.is_empty() {
            return Ok("UTC".into());
        }
        let name = linked(name).unwrap_or_else(|| name.to_owned());
        if let Ok(zone) = known_time_zone(fs, zone_name(&name)) {
            return Ok(zone);
        }
    }
    if let Some(target) = linked(LOCAL_TIME_FILE)
        && let Ok(zone) = known_time_zone(fs, zone_name(&target))
    {
        return Ok(zone);
    }
    match fs.read_to_string(TIME_ZONE_FILE) {
        Ok(written) => known_time_zone(fs, written.trim()),
        Err(_) => Err(UNKNOWN.into()),
    }
}

fn zone_name(path: &str) -> &str {
    path.split_once(ZONE_INFO_DIR)
        .map_or(path, |(_, name)| name)
}

fn known_time_zone(fs: &Fs, name: &str) -> Result<String, String> {
    if name.is_empty() || name == "Local" || filepath::is_abs(name) || Zone::load(fs, name).is_err()
    {
        return Err(UNKNOWN.into());
    }
    Ok(name.into())
}
