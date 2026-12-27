/// Which agents a phone hears of, and whether every ask tells it.
pub struct PhonePushRules {
    /// None for every role.
    pub roles: Option<Vec<&'static str>>,
    pub asks_always: bool,
}

impl PhonePushRules {
    pub fn roles_value(&self) -> String {
        match &self.roles {
            None => "all".into(),
            Some(roles) if roles.is_empty() => "none".into(),
            Some(roles) => roles.join(","),
        }
    }
}
