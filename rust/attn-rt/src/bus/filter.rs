/// Names of events a listener wants: a name, a prefix that ends in `.*`, or `*` for all. An empty filter wants all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter(Vec<String>);

impl Filter {
    pub fn all() -> Filter {
        Filter(vec!["*".into()])
    }

    pub fn matches(&self, name: &str) -> bool {
        self.0.is_empty() || self.0.iter().any(|pattern| matches(pattern, name))
    }
}

impl<const N: usize> From<[&str; N]> for Filter {
    fn from(patterns: [&str; N]) -> Filter {
        Filter(patterns.iter().map(ToString::to_string).collect())
    }
}

impl std::fmt::Display for Filter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.is_empty() {
            return f.write_str("*");
        }
        f.write_str(&self.0.join(","))
    }
}

fn matches(pattern: &str, name: &str) -> bool {
    match pattern {
        "*" | "" => true,
        _ => match pattern.strip_suffix('*') {
            Some(prefix) if prefix.ends_with('.') => name.starts_with(prefix),
            _ => pattern == name,
        },
    }
}
