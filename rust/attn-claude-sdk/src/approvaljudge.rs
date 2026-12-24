pub use attnd_approval::{Call, FETCH, Rule, SHELL, Verdict, judge};

/// The rule patterns a choice saves: each command whole, or its first words and a wildcard.
pub fn patterns(commands: &[Vec<String>], choice: &[u32]) -> Vec<String> {
    let mut patterns: Vec<String> = Vec::new();
    for (command, &keep) in commands.iter().zip(choice) {
        let pattern = if keep > 0 {
            format!("{} *", command[..keep as usize].join(" "))
        } else {
            command.join(" ")
        };
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    patterns
}
