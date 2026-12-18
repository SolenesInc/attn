package prompts

import (
	"io"
	"io/fs"
	"strings"
)

type skillFS struct {
	fs.FS
	source string
	root   string
}

func (s skillFS) Open(name string) (fs.File, error) {
	if name == s.root {
		return s.FS.Open(s.source)
	}
	return s.FS.Open(s.source + "/" + strings.TrimPrefix(name, s.root+"/"))
}

func (s skillFS) ReadFile(name string) ([]byte, error) {
	f, err := s.Open(name)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	return io.ReadAll(f)
}

func AttnSkillFiles() fs.ReadFileFS {
	return skillFS{FS: content, source: "content/skills/attn", root: "attn_skill"}
}

type BundledSkill struct {
	Name  string
	Files fs.FS
	Leaf  bool
}

type AttnStackLeaf struct {
	Name        string
	Description string
}

var workflowSkillNames = []string{"attn-workflow"}

var attnStackNames = []string{"a-discuss", "a-align", "a-plan", "a-prototype", "a-debug", "a-correct", "a-reframe", "a-sharpen", "a-reflect", "a-catchup", "a-catchup-video"}

func WorkflowSkills() []BundledSkill {
	skills := make([]BundledSkill, 0, len(workflowSkillNames)+len(attnStackNames))
	for _, name := range workflowSkillNames {
		skills = append(skills, bundledSkill(name, false))
	}
	for _, name := range attnStackNames {
		skills = append(skills, bundledSkill(name, true))
	}
	return skills
}

func bundledSkill(name string, leaf bool) BundledSkill {
	files, err := fs.Sub(content, skillSource(name))
	if err != nil {
		panic(err)
	}
	return BundledSkill{Name: name, Files: files, Leaf: leaf}
}

func AttnStack() []AttnStackLeaf {
	leaves := make([]AttnStackLeaf, 0, len(attnStackNames))
	for _, name := range attnStackNames {
		leaves = append(leaves, AttnStackLeaf{Name: name, Description: SkillDescription(name)})
	}
	return leaves
}

func SkillDescription(name string) string {
	skill, err := fs.ReadFile(content, skillSource(name)+"/SKILL.md")
	if err != nil {
		panic(err)
	}
	frontmatter, _, _ := strings.Cut(strings.TrimPrefix(string(skill), "---\n"), "\n---\n")
	for _, line := range strings.Split(frontmatter, "\n") {
		if description, found := strings.CutPrefix(line, "description: "); found {
			return description
		}
	}
	panic(name + "/SKILL.md has no description")
}

func skillSource(name string) string {
	return "content/skills/" + name
}

func skillRecipient() Recipient {
	r := Recipient{ID: "attn-skill", Description: "References printed by attn skill --reference. Availability does not establish that the agent read them."}
	r.Events = append(r.Events, On("retired-pointer", "available_skill", "Written over the retired attn skill that an earlier attn installed, so agents that started before the upgrade find the attn map.", Document("attn-skill", "content/skills/attn/SKILL.md")))
	entries, err := fs.Glob(content, "content/skills/attn/references/*.md")
	if err != nil {
		panic(err)
	}
	for _, source := range entries {
		name := strings.TrimSuffix(strings.TrimPrefix(source, "content/skills/attn/references/"), ".md")
		r.Events = append(r.Events, On(name, "reference", "Printed on demand by attn skill --reference.", Document("attn-skill."+name, source)))
	}
	return r
}

func workflowSkillRecipients() []Recipient {
	recipients := make([]Recipient, 0, len(workflowSkillNames)+len(attnStackNames))
	for _, name := range workflowSkillNames {
		recipients = append(recipients, workflowSkillRecipient(name))
	}
	for _, name := range attnStackNames {
		recipients = append(recipients, attnStackLeafRecipient(name))
	}
	return recipients
}

func attnStackLeafRecipient(leaf string) Recipient {
	id := leaf + "-skill"
	r := Recipient{ID: id, Description: "A skill of the Attn Stack, which the user starts by typing its name. Availability does not establish that the user typed it."}
	r.Events = append(r.Events, On("available", "available_skill", "Installed for supported harnesses while the Attn Stack is on; the harness loads it only when the user types /"+leaf+" or $"+leaf+".", Document(id, skillSource(leaf)+"/SKILL.md")))
	return r
}

func workflowSkillRecipient(skill string) Recipient {
	source := skillSource(skill)
	id := skill + "-skill"
	r := Recipient{ID: id, Description: "Installed workflow skill and process references. Availability does not establish that the harness loaded them."}
	r.Events = append(r.Events, On("available", "available_skill", "Installed for supported harnesses after explicit opt-in; the harness decides when to load it.", Document(id, source+"/SKILL.md")))
	for _, reference := range globContent(source + "/references/*.md") {
		name := strings.TrimSuffix(strings.TrimPrefix(reference, source+"/references/"), ".md")
		r.Events = append(r.Events, On(name, "reference", "Loaded on demand through the installed "+skill+" skill.", Document(id+"."+name, reference)))
	}
	for _, principle := range globContent(source + "/principles/*.md") {
		name := "principle-" + strings.TrimSuffix(strings.TrimPrefix(principle, source+"/principles/"), ".md")
		r.Events = append(r.Events, On(name, "principle", "Loaded on demand through the "+skill+" skill's principle index or a process reference that names it.", Document(id+"."+name, principle)))
	}
	return r
}

func globContent(pattern string) []string {
	matches, err := fs.Glob(content, pattern)
	if err != nil {
		panic(err)
	}
	return matches
}
