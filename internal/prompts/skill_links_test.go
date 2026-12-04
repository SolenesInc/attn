package prompts_test

import (
	"io/fs"
	"path"
	"regexp"
	"strings"
	"testing"

	"gopkg.in/yaml.v3"

	"github.com/victorarias/attn/internal/prompts"
)

var (
	markdownLink = regexp.MustCompile(`\]\(([^)\s]+)\)`)
	fencedBlock  = regexp.MustCompile("(?s)\x60\x60\x60.*?\x60\x60\x60")
	inlineCode   = regexp.MustCompile("\x60[^\x60\n]*\x60")
)

func installedSet(t *testing.T) map[string][]byte {
	t.Helper()
	installed := map[string][]byte{}
	for _, skill := range prompts.WorkflowSkills() {
		err := fs.WalkDir(skill.Files, ".", func(file string, entry fs.DirEntry, err error) error {
			if err != nil || entry.IsDir() {
				return err
			}
			content, err := fs.ReadFile(skill.Files, file)
			installed[path.Join(skill.Name, file)] = content
			return err
		})
		if err != nil {
			t.Fatal(err)
		}
	}
	return installed
}

func TestEveryRelativeLinkInAnInstalledSkillResolvesInsideTheInstalledSet(t *testing.T) {
	installed := installedSet(t)
	for file, content := range installed {
		if !strings.HasSuffix(file, ".md") {
			continue
		}
		prose := inlineCode.ReplaceAllString(fencedBlock.ReplaceAllString(string(content), ""), "")
		for _, match := range markdownLink.FindAllStringSubmatch(prose, -1) {
			target, _, _ := strings.Cut(match[1], "#")
			if target == "" || strings.Contains(target, "://") || strings.HasPrefix(target, "/") || strings.HasPrefix(target, "mailto:") {
				continue
			}
			resolved := path.Join(path.Dir(file), target)
			if _, ok := installed[resolved]; !ok {
				t.Errorf("%s links to %s, which resolves to %s, outside the installed skills", file, match[1], resolved)
			}
		}
	}
}

func TestEveryAttnStackLeafIsStartedOnlyByTheUser(t *testing.T) {
	installed := installedSet(t)
	for _, skill := range prompts.WorkflowSkills() {
		if !skill.Leaf {
			continue
		}
		var frontmatter struct {
			Name                   string `yaml:"name"`
			Description            string `yaml:"description"`
			DisableModelInvocation bool   `yaml:"disable-model-invocation"`
		}
		head, _, found := strings.Cut(strings.TrimPrefix(string(installed[skill.Name+"/SKILL.md"]), "---\n"), "\n---\n")
		if !found {
			t.Errorf("%s/SKILL.md has no frontmatter", skill.Name)
			continue
		}
		if err := yaml.Unmarshal([]byte(head), &frontmatter); err != nil {
			t.Errorf("%s/SKILL.md frontmatter: %v", skill.Name, err)
		}
		if frontmatter.Name != skill.Name || frontmatter.Description == "" || !frontmatter.DisableModelInvocation {
			t.Errorf("%s/SKILL.md frontmatter = %+v, want its own name, a description and disable-model-invocation: true", skill.Name, frontmatter)
		}
		var codex struct {
			Policy struct {
				AllowImplicitInvocation *bool `yaml:"allow_implicit_invocation"`
			} `yaml:"policy"`
		}
		if err := yaml.Unmarshal(installed[skill.Name+"/agents/openai.yaml"], &codex); err != nil {
			t.Errorf("%s/agents/openai.yaml: %v", skill.Name, err)
		}
		if allow := codex.Policy.AllowImplicitInvocation; allow == nil || *allow {
			t.Errorf("%s/agents/openai.yaml must hold policy.allow_implicit_invocation: false", skill.Name)
		}
	}
}
