use super::content::Files;

/// The files of the attn skill, whose references `attn skill --reference` prints. A reference lies below the folder that
/// names who it is for, which is no part of its name here.
pub fn attn_skill_files() -> Files {
    Files::named(|path| {
        let path = path.strip_prefix("content/")?;
        let reference = path.split_once('/').map(|(_, below)| below);
        let reference = reference.filter(|below| below.starts_with("references/"));
        reference.or_else(|| path.strip_prefix("skills/attn/"))
    })
}

pub struct BundledSkill {
    pub name: &'static str,
    pub files: Files,
    pub leaf: bool,
}

pub struct AttnStackLeaf {
    pub name: &'static str,
    pub description: &'static str,
}

const WORKFLOW_SKILL_NAMES: [&str; 1] = ["attn-workflow"];

const ATTN_STACK_NAMES: [&str; 11] = [
    "a-discuss",
    "a-align",
    "a-plan",
    "a-prototype",
    "a-debug",
    "a-correct",
    "a-reframe",
    "a-sharpen",
    "a-reflect",
    "a-catchup",
    "a-catchup-video",
];

pub fn workflow_skills() -> Vec<BundledSkill> {
    let skill = |leaf| {
        move |name: &&'static str| BundledSkill {
            name,
            files: skill_files(name),
            leaf,
        }
    };
    let workflow = WORKFLOW_SKILL_NAMES.iter().map(skill(false));
    let stack = ATTN_STACK_NAMES.iter().map(skill(true));
    workflow.chain(stack).collect()
}

pub fn attn_stack() -> Vec<AttnStackLeaf> {
    let leaf = |name: &&'static str| AttnStackLeaf {
        name,
        description: skill_description(name),
    };
    ATTN_STACK_NAMES.iter().map(leaf).collect()
}

pub fn skill_description(name: &str) -> &'static str {
    let skill = skill_files(name).read("SKILL.md");
    let skill = skill.and_then(|text| str::from_utf8(text).ok());
    let skill = skill.unwrap_or_else(|| panic!("no bundled skill {name}"));
    let skill = skill.strip_prefix("---\n").unwrap_or(skill);
    let (frontmatter, _) = skill.split_once("\n---\n").unwrap_or((skill, ""));
    let mut lines = frontmatter.split('\n');
    lines
        .find_map(|line| line.strip_prefix("description: "))
        .unwrap_or_else(|| panic!("{name}/SKILL.md has no description"))
}

fn skill_files(name: &str) -> Files {
    Files::below(&format!("content/skills/{name}"))
}
