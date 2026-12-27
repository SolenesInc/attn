use attn_rt::golang::text;

#[derive(Debug, PartialEq)]
pub struct Identifier {
    pub name: String,
    /// Counted in UTF-16 units, as language servers do.
    pub character: i64,
}

pub fn identifiers(line: &str) -> Vec<Identifier> {
    let mut found: Vec<Identifier> = Vec::new();
    let (mut character, mut within) = (0, false);
    for c in line.chars() {
        let starts = text::is_letter(c) || c == '_';
        if within && (starts || text::is_digit(c)) {
            found
                .iter_mut()
                .last()
                .into_iter()
                .for_each(|last| last.name.push(c));
        } else if starts {
            found.push(Identifier {
                name: c.into(),
                character,
            });
            within = true;
        } else {
            within = false;
        }
        character += c.len_utf16() as i64;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::identifiers;

    #[test]
    fn a_line_names_its_identifiers_where_a_language_server_counts_them() {
        let found = identifiers("let 𝒳y = größe_2 + 3x;");
        let found: Vec<_> = found
            .iter()
            .map(|at| (&at.name[..], at.character))
            .collect();
        assert_eq!(found, [("let", 0), ("𝒳y", 4), ("größe_2", 10), ("x", 21)]);
    }
}
