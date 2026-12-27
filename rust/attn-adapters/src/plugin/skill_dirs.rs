use attn_rt::gojson;
use attn_rt::golang::{filepath, quote};

gojson::from_json! {
    #[derive(Clone)]
    pub struct SkillDir {
        pub home_env: String,
        pub default_home: String,
    }
}

impl SkillDir {
    pub fn validate(&self) -> Result<(), String> {
        let (env, home) = (&self.home_env, &self.default_home);
        if !env.is_empty() && !valid_environment_name(env) {
            return Err(format!(
                "skill_dirs home_env {} must be a valid variable name",
                quote(env)
            ));
        }
        if home.is_empty() || !filepath::is_abs(home) && !stays_inside(home) {
            return Err(format!(
                "skill_dirs default_home {} must be absolute or relative to the user's home",
                quote(home)
            ));
        }
        Ok(())
    }

    fn resolve(&self, lookup_env: &dyn Fn(&str) -> String, home_dir: &str) -> String {
        let configured = match self.home_env.is_empty() {
            true => String::new(),
            false => lookup_env(&self.home_env),
        };
        let home = match configured.trim() {
            "" if filepath::is_abs(&self.default_home) => self.default_home.clone(),
            "" => filepath::join(&[home_dir, &self.default_home]),
            configured => configured.into(),
        };
        filepath::join(&[&home, "skills"])
    }
}

pub fn resolve(
    skill_dirs: &[SkillDir],
    lookup_env: &dyn Fn(&str) -> String,
    home_dir: &str,
) -> Vec<String> {
    let resolved = skill_dirs
        .iter()
        .map(|dir| dir.resolve(lookup_env, home_dir));
    resolved.collect()
}

fn valid_environment_name(name: &str) -> bool {
    let named = |(at, c): (usize, char)| {
        c == '_' || c.is_ascii_alphabetic() || at > 0 && c.is_ascii_digit()
    };
    !name.is_empty() && name.char_indices().all(named)
}

fn stays_inside(relative: &str) -> bool {
    let clean = filepath::clean(relative);
    !filepath::is_abs(&clean) && clean != ".." && !clean.starts_with("../")
}
