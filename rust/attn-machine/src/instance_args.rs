//! Which instance `attn instance clean` and `attn instance stop-app` are about.

use attn_foundation::config;
use attn_rt::golang::quote;

pub enum Refused {
    UnknownFlag(String),
    Said(String),
}

impl From<String> for Refused {
    fn from(why: String) -> Refused {
        Refused::Said(why)
    }
}

impl From<&str> for Refused {
    fn from(why: &str) -> Refused {
        why.to_string().into()
    }
}

const KEEP_APP_FLAG: &str = "--keep-app";

#[derive(Debug, PartialEq)]
pub struct Plan {
    pub name: String,
    pub keep_app: bool,
}

pub fn plan(args: &[String]) -> Result<Plan, Refused> {
    let (mut name, mut force, mut keep_app) = ("", false, false);
    for arg in args {
        match arg.as_str() {
            "--force" | "-f" => force = true,
            KEEP_APP_FLAG => keep_app = true,
            flag if flag.starts_with('-') => return Err(Refused::UnknownFlag(flag.into())),
            second if !name.is_empty() => {
                return Err(format!(
                    "clean takes a single instance name, got {} and {}",
                    quote(name),
                    quote(second)
                )
                .into());
            }
            first => name = first,
        }
    }
    if name.is_empty() {
        return Err("clean requires an instance name (e.g. `attn instance clean agent7`)".into());
    }
    let name = config::normalize_instance_name(name)?;
    if name.is_empty() && !force {
        return Err(format!(
            "refusing to clean the default (production) instance without --force; this removes {}, {} and {}",
            config::data_dir_for_instance(""),
            config::app_path_for_instance(""),
            config::app_local_data_dir_for_instance("")
        ).into());
    }
    Ok(Plan { name, keep_app })
}

pub fn instance_to_stop(active: &str, args: &[String]) -> Result<String, Refused> {
    let (mut name, mut force) = (active, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--force" | "-f" => force = true,
            "--instance" => name = args.next().ok_or("--instance requires a value")?,
            _ => return Err(Refused::UnknownFlag(arg.clone())),
        }
    }
    let name = config::normalize_instance_name(name)?;
    if name.is_empty() && !force {
        return Err(format!(
            "refusing to quit the default (production) instance's app, {}; pass --instance <name> to quit another instance's app, or --force to quit this one",
            config::app_path_for_instance("")
        ).into());
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::{Plan, instance_to_stop, plan};

    #[test]
    fn a_clean_names_one_instance_and_the_default_one_only_by_force() {
        let cases: [(&[&str], Option<(&str, bool)>); 12] = [
            (&["agent7"], Some(("agent7", false))),
            (&["Agent7"], Some(("agent7", false))),
            (&["dev"], Some(("dev", false))),
            (&["agent7", "--force"], Some(("agent7", false))),
            (&["-f", "agent7"], Some(("agent7", false))),
            (&["agent7", "--keep-app"], Some(("agent7", true))),
            (&[], None),
            (&["default"], None),
            (&["default", "--force"], Some(("", false))),
            (&["--nope", "agent7"], None),
            (&["a", "b"], None),
            (&["bad name"], None),
        ];
        for (args, want) in cases {
            let words: Vec<String> = args.iter().map(ToString::to_string).collect();
            let want = want.map(|(name, keep_app)| Plan {
                name: name.into(),
                keep_app,
            });
            assert_eq!(plan(&words).ok(), want, "{args:?}");
        }
    }

    #[test]
    fn the_default_instances_app_is_stopped_only_by_force() {
        let cases: [(&str, &[&str], Option<&str>); 12] = [
            ("agent7", &[], Some("agent7")),
            ("", &["--instance", "Agent7"], Some("agent7")),
            ("", &[], None),
            ("default", &[], None),
            ("agent7", &["--instance", "default"], None),
            ("agent7", &["--instance", ""], None),
            ("", &["--force"], Some("")),
            ("default", &["-f"], Some("")),
            ("agent7", &["--instance", "", "--force"], Some("")),
            ("agent7", &["--nope"], None),
            ("agent7", &["--instance"], None),
            ("", &["--instance", "bad name"], None),
        ];
        for (active, args, want) in cases {
            let words: Vec<String> = args.iter().map(ToString::to_string).collect();
            let got = instance_to_stop(active, &words).ok();
            assert_eq!(got.as_deref(), want, "{args:?} with {active:?} active");
        }
    }
}
