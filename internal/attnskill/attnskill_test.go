package attnskill

import (
	"os"
	"path/filepath"
	"testing"
	"testing/fstest"

	"github.com/victorarias/attn/internal/toolhome"
)

func plant(t *testing.T, dir string, files map[string]string) {
	t.Helper()
	for name, contents := range files {
		file := filepath.Join(dir, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(file), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(file, []byte(contents), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

func requireFiles(t *testing.T, dir string, files map[string]string) {
	t.Helper()
	for name, want := range files {
		if got, err := os.ReadFile(filepath.Join(dir, filepath.FromSlash(name))); err != nil || string(got) != want {
			t.Errorf("%s in %s is %q, %v; want the user's %q", name, dir, got, err, want)
		}
	}
}

func TestAnAttnSkillTheUserChangedIsKeptWholeWhenAttnReplacesTheRetiredOne(t *testing.T) {
	skill := filepath.Join(t.TempDir(), "attn")
	mine := map[string]string{
		"SKILL.md":               "my own attn skill\n",
		"references/my-notes.md": "notes I keep beside it\n",
	}
	plant(t, skill, mine)

	replaced, err := replaceSkillWithPointerIfAttnInstalledAllOfIt(skill, []byte("pointer\n"))
	if err != nil || replaced {
		t.Fatalf("replacing a user-written skill answered %t, %v; want it kept", replaced, err)
	}
	requireFiles(t, skill, mine)
}

func TestTurningAnAttnSkillOffRemovesOnlyTheFilesAttnInstalled(t *testing.T) {
	bundled := fstest.MapFS{
		"SKILL.md":              {Data: []byte("bundled skill\n")},
		"references/shipped.md": {Data: []byte("bundled reference\n")},
	}
	skill := filepath.Join(t.TempDir(), "a-align")
	plant(t, skill, map[string]string{
		"SKILL.md":              "bundled skill edited by the user\n",
		"references/shipped.md": "bundled reference\n",
		"notes.md":              "the user's own file\n",
	})

	if err := removeBundledSkill(bundled, skill); err != nil {
		t.Fatal(err)
	}
	requireFiles(t, skill, map[string]string{
		"SKILL.md": "bundled skill edited by the user\n",
		"notes.md": "the user's own file\n",
	})
	if _, err := os.Stat(filepath.Join(skill, "references", "shipped.md")); !os.IsNotExist(err) {
		t.Errorf("the unchanged bundled reference survived: %v", err)
	}
}

func TestOnlyTheDevInstanceAndAScenarioHarnessWithItsOwnToolHomeTouchTheUsersSkills(t *testing.T) {
	for _, tc := range []struct {
		name string
		env  map[string]string
		want bool
	}{
		{"production", map[string]string{"ATTN_INSTANCE": ""}, true},
		{"the dev instance", map[string]string{"ATTN_INSTANCE": "dev"}, true},
		{"a verification instance", map[string]string{"ATTN_INSTANCE": "fixture-lab"}, false},
		{"a verification instance that is a scenario harness without its own tool home", map[string]string{"ATTN_INSTANCE": "fixture-lab", "ATTN_AUTOMATION": "1", harnessSkillSyncEnv: "1"}, false},
		{"a scenario harness with its own tool home", map[string]string{"ATTN_INSTANCE": "fixture-lab", "ATTN_AUTOMATION": "1", harnessSkillSyncEnv: "1", toolhome.EnvVar: "/scratch/home"}, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			for _, key := range []string{"ATTN_INSTANCE", "ATTN_AUTOMATION", harnessSkillSyncEnv, toolhome.EnvVar} {
				t.Setenv(key, tc.env[key])
			}
			if got := userGlobalSkillSyncEnabled(); got != tc.want {
				t.Errorf("userGlobalSkillSyncEnabled() = %t, want %t", got, tc.want)
			}
		})
	}
}
