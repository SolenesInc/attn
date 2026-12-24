package rustvalues

import (
	"crypto/sha256"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attnskill"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/toolhome"
	"github.com/victorarias/attn/internal/transcript"
)

const homeWord = "$HOME"

// A tree of more files than this is told as its size and hash.
const toldFiles = 12

type homeScenario struct {
	Env   map[string]string
	Steps [][]string
}

func askHomes(t *testing.T, ask asker) {
	var questions []string
	for _, scenario := range homeScenarios() {
		questions = append(questions, jsonOf(scenario))
	}
	ask("homes", func(question string) string { return actOutHome(t, read[homeScenario](question)) }, questions...)
}

var bundledSkills = sync.OnceValue(func() map[string]map[string]string {
	skills := map[string]map[string]string{}
	add := func(name string, files fs.FS) {
		skills[name] = map[string]string{}
		err := fs.WalkDir(files, ".", func(path string, entry fs.DirEntry, err error) error {
			if err != nil || entry.IsDir() {
				return err
			}
			content, err := fs.ReadFile(files, path)
			skills[name][path] = string(content)
			return err
		})
		if err != nil {
			panic(err)
		}
	}
	attn, err := fs.Sub(prompts.AttnSkillFiles(), "attn_skill")
	if err != nil {
		panic(err)
	}
	add("attn", attn)
	for _, skill := range prompts.WorkflowSkills() {
		add(skill.Name, skill.Files)
	}
	return skills
})

func inSkill(path string) (name, file string) {
	_, below, _ := strings.Cut(path, "/skills/")
	name, file, _ = strings.Cut(below, "/")
	return name, file
}

// None when one of them is not a plain file as attn writes it.
func skillFilesBelow(folder string) map[string]string {
	files, asWritten := map[string]string{}, true
	err := filepath.WalkDir(folder, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		content, _ := os.ReadFile(path)
		if below, _ := os.ReadDir(path); !entry.IsDir() || len(below) == 0 {
			files[strings.TrimPrefix(path, folder+"/")] = string(content)
			asWritten = asWritten && info.Mode() == 0o644
		}
		return nil
	})
	if err != nil || !asWritten {
		return nil
	}
	return files
}

// Bundled skills are told by name, so that a new wording in one changes no recorded value.
func treeOf(home string) string {
	var files []string
	err := filepath.WalkDir(home, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || path == home {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		told, content := "folder", []byte(nil)
		if entry.Type()&fs.ModeSymlink != 0 {
			told, err = os.Readlink(path)
			told = "-> " + told
		} else if !entry.IsDir() {
			content, err = os.ReadFile(path)
			portable := strings.ReplaceAll(string(content), home, homeWord)
			told = fmt.Sprintf("%o %x", info.Mode().Perm(), sha256.Sum256([]byte(portable)))[:16]
		}
		name, file := inSkill(path)
		bundled := bundledSkills()[name]
		if text, ok := bundled[file]; ok && entry.Type().IsRegular() && text == string(content) {
			told = fmt.Sprintf("%o bundled", info.Mode().Perm())
		}
		if entry.IsDir() && file == "" && bundled != nil && maps.Equal(bundled, skillFilesBelow(path)) {
			files = append(files, strings.TrimPrefix(path, home)+" as bundled")
			return fs.SkipDir
		}
		files = append(files, strings.TrimPrefix(path, home)+" "+told)
		return err
	})
	tree := strings.ReplaceAll(strings.Join(files, "\n"), home, homeWord)
	if len(files) > toldFiles {
		tree = fmt.Sprintf("%d %x", len(files), sha256.Sum256([]byte(tree)))
	}
	return or(tree, err)
}

func actOutHome(t *testing.T, scenario homeScenario) string {
	defer syscall.Umask(syscall.Umask(0o022))
	home, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	env := map[string]string{"ATTN_INSTANCE": "dev", "ATTN_AUTOMATION": "", "ATTN_HARNESS_SKILL_SYNC": "", toolhome.EnvVar: home}
	for name, value := range scenario.Env {
		env[name] = value
	}
	for name, value := range env {
		t.Setenv(name, value)
	}
	must := func(err error) string {
		if err != nil {
			t.Fatal(err)
		}
		return ""
	}
	changes := int64(0)
	changed := func(path string) string {
		changes++
		when := time.Unix(changes, 0)
		return must(os.Chtimes(filepath.Dir(path), when, when))
	}
	resolvers := map[string]transcript.UsageSourceResolver{}
	discover := func(path string, resolver func(string) transcript.UsageSourceResolver) string {
		if resolvers[path] == nil {
			resolvers[path] = resolver(path)
		}
		sources, err := resolvers[path].Discover()
		return or(jsonOf(sources), err)
	}
	folders := func(word string) func(string) ([]string, error) {
		return func(home string) ([]string, error) {
			dirs := []string{home + "/.claude/skills", home + "/.agents/skills/", home + "/.claude/skills"}
			if word == "unresolved" {
				return dirs[:1], errors.New("codex has no home")
			}
			return dirs, nil
		}
	}
	synced := func(sync attnskill.Sync, err error) string {
		var uncleaned []string
		for _, left := range sync.Uncleaned {
			uncleaned = append(uncleaned, left.Dir+": "+left.Err.Error())
		}
		told := ""
		if err != nil {
			told = err.Error()
		}
		return fmt.Sprintf("%t %d %s\n%q\n%s", sync.Attempted, len(sync.Installed), strings.Join(sync.Installed, " "), uncleaned, told)
	}
	act := func(step []string) string {
		at := func(i int) string { return strings.ReplaceAll(step[i], homeWord, home) }
		switch step[0] {
		case "write":
			must(os.MkdirAll(filepath.Dir(at(1)), 0o755))
			must(os.WriteFile(at(1), []byte(at(2)), 0o644))
			return changed(at(1))
		case "mode":
			mode := map[string]fs.FileMode{"run": 0o755, "own": 0o700, "read": 0o644}[step[2]]
			return must(os.Chmod(at(1), mode))
		case "folder":
			return must(os.MkdirAll(at(1), 0o755))
		case "link":
			must(os.MkdirAll(filepath.Dir(at(1)), 0o755))
			return must(os.Symlink(at(2), at(1)))
		case "remove":
			return must(os.RemoveAll(at(1)))
		case "move":
			must(os.MkdirAll(filepath.Dir(at(2)), 0o755))
			must(os.Rename(at(1), at(2)))
			return changed(at(2))
		case "pointer":
			pointer, err := attnskill.SkillFile("SKILL.md")
			must(err)
			must(os.MkdirAll(at(1), 0o755))
			return must(os.WriteFile(at(1)+"/SKILL.md", pointer, 0o644))
		case "retired":
			attempted, kept, err := attnskill.ReplaceRetiredAttnSkillWithPointer()
			return or(fmt.Sprintf("%t %q", attempted, kept), err) + "\n" + treeOf(home)
		case "ensure":
			return synced(attnskill.EnsureWorkflowSkillsInstalled(folders(step[2]), step[1] == "stack")) + "\n" + treeOf(home)
		case "install":
			return synced(attnskill.InstallWorkflowSkill(folders(step[1]))) + "\n" + treeOf(home)
		case "stack":
			return synced(attnskill.SyncAttnStack(folders(step[2]), step[1] == "on")) + "\n" + treeOf(home)
		case "plugins":
			var desired []attnskill.PluginSkill
			for _, skill := range step[3:] {
				name, dir := two(strings.ReplaceAll(skill, homeWord, home))
				desired = append(desired, attnskill.PluginSkill{Plugin: "plug", Name: name, Dir: dir})
			}
			attempted, err := attnskill.SyncPluginSkills(at(1), folders(step[2]), desired)
			ledger, _ := os.ReadFile(filepath.Join(at(1), "plugin-skills.json"))
			return or(fmt.Sprint(attempted), err) + "\n" + string(ledger) + "\n" + treeOf(home)
		case "claude usage":
			return discover(at(1), transcript.NewClaudeUsageSourceResolver)
		case "codex usage":
			return discover(at(1), transcript.NewCodexUsageSourceResolver)
		case "rollout":
			return transcript.ResolveCodexRolloutPath(at(1))
		case "resume":
			return transcript.FindCodexTranscriptForResume(at(1), step[2]) + "|" + transcript.FindArchivedCodexTranscript(at(1), step[2])
		case "claude transcript":
			return transcript.FindClaudeTranscript(step[1])
		}
		panic("no step " + step[0])
	}
	var told []string
	for _, step := range scenario.Steps {
		if answer := act(step); answer != "" {
			told = append(told, strings.ReplaceAll(answer, home, homeWord))
		}
	}
	return strings.Join(told, "\n---\n")
}

func homeScenarios() []homeScenario {
	steps := func(steps ...[]string) homeScenario { return homeScenario{Steps: steps} }
	step := func(words ...string) []string { return words }
	retired := step("write", "$HOME/.claude/skills/attn/references/markdown.md", retiredMarkdown)
	const claude, agents = "$HOME/.claude/skills", "$HOME/.agents/skills"
	leaf := prompts.AttnStack()[0].Name
	const source, target = "$HOME/plug/greet", claude + "/greet"
	greet := func(more ...[]string) homeScenario {
		return steps(append([][]string{step("write", source+"/SKILL.md", "greet"), step("write", source+"/bin/run", "#!/bin/sh"), step("mode", source+"/bin/run", "run"), step("write", source+"/.hidden/x", "x"), step("write", source+"/.dot", "x")}, more...)...)
	}
	plugins := func(skills ...string) []string { return append(step("plugins", "$HOME/data", ""), skills...) }
	sync := plugins("greet|" + source)

	scenarios := []homeScenario{
		steps(step("retired")),
		steps(retired, step("retired"), step("retired")),
		steps(retired, step("pointer", claude+"/attn"), step("retired")),
		steps(step("pointer", agents+"/attn"), step("retired")),
		steps(retired, step("write", claude+"/attn/references/mine.md", "mine"), step("retired")),
		steps(step("write", claude+"/attn/SKILL.md", "my own"), step("retired")),
		steps(step("write", claude+"/attn", "a file"), step("link", agents+"/attn", "$HOME/elsewhere"), step("retired")),
		steps(retired, step("link", claude+"/attn/references/link.md", "markdown.md"), step("retired")),
		steps(retired, step("folder", claude+"/attn/empty/below"), step("retired")),

		steps(step("ensure", "stack", ""), step("ensure", "stack", "")),
		steps(step("ensure", "none", ""), step("stack", "on", ""), step("stack", "off", "")),
		steps(step("ensure", "stack", "unresolved"), step("stack", "off", "unresolved"), step("stack", "on", "unresolved")),
		steps(step("install", ""), step("write", claude+"/attn-workflow/SKILL.md", "changed"), step("write", claude+"/attn-workflow/old/deep/x.md", "old"), step("link", claude+"/attn-workflow/old-link", "/nowhere"), step("install", "")),
		steps(step("stack", "on", ""), step("write", claude+"/"+leaf+"/SKILL.md", "edited"), step("write", agents+"/"+leaf+"/notes.md", "mine"), step("stack", "off", "")),
		steps(step("write", claude+"/"+leaf, "a file"), step("stack", "off", ""), step("stack", "on", "")),
		steps(step("folder", claude+"/"+leaf+"/SKILL.md"), step("stack", "off", ""), step("stack", "on", "")),
		steps(step("write", "$HOME/.claude", "a file"), step("ensure", "stack", "")),

		greet(sync, sync, step("write", source+"/SKILL.md", "greet again"), step("mode", source+"/bin/run", "read"), sync, step("remove", source+"/bin"), sync, plugins()),
		greet(sync, step("mode", target+"/bin/run", "own"), sync, step("write", target+"/SKILL.md", "edited"), step("write", source+"/SKILL.md", "new"), sync, plugins()),
		greet(step("write", target+"/SKILL.md", "mine"), sync),
		greet(step("write", target+"/bin/run", "mine"), sync, step("write", source+"/bin/run", "new"), sync, plugins()),
		greet(step("write", target, "a file"), sync),
		greet(sync, step("remove", target), step("write", target, "a file"), sync),
		greet(sync, step("remove", target), step("write", target, "a file"), plugins()),
		greet(sync, step("remove", target+"/bin/run"), step("link", target+"/bin/run", "/nowhere"), sync, plugins()),
		greet(sync, step("remove", target), sync, step("write", target+"/mine", "mine"), plugins()),
		greet(sync, step("remove", source), sync, plugins()),
		greet(step("link", source+"/link", "SKILL.md"), sync),
		greet(step("remove", source+"/SKILL.md"), sync),
		greet(step("link", "$HOME/linked", source), plugins("greet|$HOME/linked", " greet |$HOME/other", "attn|"+source, "attn-workflow|"+source, "a/b|"+source, "..|"+source, " |"+source, "other|"+source)),
		greet(step("plugins", "$HOME/data", "unresolved", "greet|"+source), step("plugins", " ", "", "greet|"+source)),
		greet(step("write", "$HOME/data/plugin-skills.json", "{}"), plugins()),
		greet(step("write", "$HOME/data/plugin-skills.json", `{"version":7,"targets":{"$HOME/gone":{"plugin":"<p>","skill":"s","files":{"../x":"00"}}}}`), sync),
		greet(step("folder", "$HOME/data/plugin-skills.json"), sync),
		greet(step("write", "$HOME/data/plugin-skills.json", `{"version":1,"targets":{"$HOME/gone":null}}`), sync),
		greet(sync, step("move", target, "$HOME/dot"), step("link", target, "$HOME/dot"), plugins()),
	}
	for _, env := range []map[string]string{
		{"ATTN_INSTANCE": ""}, {"ATTN_INSTANCE": "fixture-lab"},
		{"ATTN_INSTANCE": "fixture-lab", "ATTN_AUTOMATION": "1", "ATTN_HARNESS_SKILL_SYNC": "1"},
		{"ATTN_INSTANCE": "fixture-lab", "ATTN_AUTOMATION": "1"}, {"ATTN_INSTANCE": "fixture-lab", "ATTN_HARNESS_SKILL_SYNC": "1"},
	} {
		scenarios = append(scenarios, homeScenario{Env: env, Steps: [][]string{retired, step("retired"), step("ensure", "stack", ""), step("plugins", "$HOME/data", "", "x|$HOME/none")}})
	}
	return append(scenarios, sourceScenarios()...)
}

func sourceScenarios() []homeScenario {
	step := func(words ...string) []string { return words }
	meta := func(id, source string) string {
		return `{"type":"session_meta","payload":{"id":"` + id + `","source":` + source + `}}` + "\n"
	}
	child := func(id, parent string) string {
		return meta(id, `{"subagent":{"thread_spawn":{"parent_thread_id":"`+parent+`"}}}`)
	}
	guardian := func(id, parent string) string {
		return `{"type":"session_meta","payload":{"id":"` + id + `","parent_thread_id":"` + parent + `","source":{"subagent":{"other":"guardian"}}}}` + "\n"
	}
	const sessions, archived = "$HOME/codex/sessions/", "$HOME/codex/archived_sessions/"
	const name = "rollout-2026-10-02T12-00-00-root.jsonl"
	const live = sessions + "2026/10/02/" + name
	usage := step("codex usage", live)

	const chat = "$HOME/.claude/projects/p/chat"
	scenarios := []homeScenario{
		{Steps: [][]string{step("claude usage", chat+".jsonl"), step("write", chat+".jsonl", "{}\n"), step("claude usage", chat+".jsonl"), step("write", chat+"/subagents/b.jsonl", "{}\n"), step("write", chat+"/subagents/a.jsonl", "{}\n"), step("write", chat+"/subagents/notes.txt", ""), step("write", chat+"/subagents/nested/x.jsonl", "{}\n"), step("link", chat+"/subagents/c.jsonl", "a.jsonl"), step("claude usage", chat+".jsonl"),
			step("claude transcript", "chat"), step("claude transcript", " "), step("claude transcript", "none")}},
		{Steps: [][]string{step("write", chat+".jsonl", "{}\n"), step("write", chat+"/subagents", "a file"), step("claude usage", chat+".jsonl")}},
		{Steps: [][]string{step("write", live, meta("root", `"cli"`)), step("write", sessions+"2026/10/02/child.jsonl", child("child", "root")), step("write", sessions+"2026/10/03/grandchild.jsonl", child("grandchild", "child")),
			step("write", sessions+"2026/10/02/guardian.jsonl", guardian("guardian", "root")), step("write", sessions+"2026/10/02/other.jsonl", guardian("other", "someone")), step("write", sessions+"2026/10/01/early.jsonl", child("early", "root")), step("write", sessions+"2026/10/02/copy.jsonl", child("child", "root")), step("write", sessions+"2026/10/02/notes.txt", child("notes", "root")), usage,
			step("write", sessions+"2026/10/04/late.jsonl", child("late", "grandchild")), usage, step("write", archived+"archived.jsonl", child("archived", "late")), step("write", archived+"rollout-2026-10-01T12-00-00-early.jsonl", child("before", "root")), usage,
			step("move", sessions+"2026/10/04/late.jsonl", archived+"rollout-2026-10-04T12-00-00-late.jsonl"), usage, step("move", live, archived+name), usage, step("rollout", live), step("rollout", archived+name), step("rollout", "$HOME/x/../nowhere.jsonl")}},
		{Steps: [][]string{step("write", live, meta("root", `"cli"`)), step("write", sessions+"2026/10/02/parent.jsonl", strings.TrimSuffix(child("parent", "root"), "}\n")), step("write", archived+"grandchild.jsonl", child("grandchild", "parent")), usage, step("write", sessions+"2026/10/02/parent.jsonl", child("parent", "root")), usage, usage}},
		{Steps: [][]string{step("write", live, meta("root", `"cli"`)), step("write", archived+"parent.jsonl", strings.TrimSuffix(child("parent", "root"), "}\n")), step("write", archived+"grandchild.jsonl", child("grandchild", "parent")), usage, step("write", archived+"parent.jsonl", child("parent", "root")), usage}},
		{Steps: [][]string{usage, step("write", live, ""), usage, step("write", live, `{"type":"session_meta","payload":{"id":""}}`+"\n"), usage, step("write", live, "garbage\n"), usage, step("write", "$HOME/elsewhere.jsonl", meta("root", `"cli"`)), step("codex usage", "$HOME/elsewhere.jsonl")}},
		{Steps: [][]string{step("write", live, meta("root", `"cli"`)), step("write", "$HOME/codex/archived_sessions", "a file"), usage}},
		{Steps: [][]string{step("write", sessions+"2026/10/02/a-id-1.jsonl", meta("id-1", `"cli"`)), step("write", sessions+"2026/10/02/b-id-2.jsonl", meta("other", `"cli"`)), step("write", archived+"c-id-2.jsonl", strings.TrimSpace(meta("id-2", `"cli"`))), step("resume", "$HOME/codex", " id-1 "), step("resume", "$HOME/codex", "id-2"), step("resume", "$HOME/codex", "id-3"), step("resume", "$HOME/codex", " "), step("resume", "", "id-1")}},
	}
	for _, day := range []string{"2026/10/02", "2026/10/03", "2027/01/01"} {
		for _, rootAt := range []string{live, archived + name} {
			for _, childAt := range []string{sessions + day + "/", archived} {
				for _, bound := range []string{live, archived + name} {
					scenarios = append(scenarios, homeScenario{Steps: [][]string{step("write", rootAt, meta("root", `"cli"`)), step("write", childAt+"rollout-"+strings.ReplaceAll(day, "/", "-")+"T12-00-00-child.jsonl", child("child", "root")), step("codex usage", bound)}})
				}
			}
		}
	}
	return scenarios
}

const retiredMarkdown = `# Markdown

Open a markdown document in a live-reloading tile next to the current session:

    attn open <path/to/file.md>

The path may be relative or absolute. Use ` + "`--session <session-id>`" + ` to target a
different session. Edits to the file appear in the tile automatically.
`
