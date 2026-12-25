package main

import (
	"bytes"
	"cmp"
	"crypto/sha256"
	"encoding/json"
	"flag"
	"fmt"
	"io/fs"
	"os"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/activity"
	"github.com/victorarias/attn/internal/classifier"
	"github.com/victorarias/attn/internal/hooks"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const output = "rust/attn-transcript/testdata/prompts.json"

// Five conditions make 32 cases. The launch prompt has 20, so an event with more takes each condition alone, each pair, and all but one.
const everyMaskUpTo = 5

const (
	filledText = " literal {{token}} / λ / \"quote\"\nsecond line "
	blankText  = " \n\t\xc2\x85"
)

type renderedEvent struct {
	Recipient string   `json:"recipient"`
	Event     string   `json:"event"`
	Variables []string `json:"variables"`
	Masks     []uint64 `json:"masks"`
	SHA256    string   `json:"sha256"`
}

type renderedLaunch struct {
	Launch       prompts.Launch `json:"launch"`
	Instructions string         `json:"instructions"`
	ShellHints   string         `json:"shell_hints"`
}

type bundledSkill struct {
	Name        string `json:"name"`
	Leaf        bool   `json:"leaf"`
	Description string `json:"description"`
	Files       string `json:"files"`
}

// The prompt editor builds promptgen from the prompt package alone, so what needs other packages is printed here.
func main() {
	check := flag.Bool("check", false, "Fail if the values are stale")
	flag.Parse()
	if err := generate(*check); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func generate(check bool) error {
	catalog, err := prompts.Load(os.DirFS("internal/prompts"))
	if err != nil {
		return err
	}
	var events []renderedEvent
	for _, recipient := range catalog.Recipients() {
		for _, event := range recipient.Events {
			rendered, err := renderAcrossConditions(catalog, recipient.ID, event)
			if err != nil {
				return err
			}
			events = append(events, rendered)
		}
	}
	var launches []renderedLaunch
	for _, launch := range sampleLaunches() {
		launches = append(launches, renderedLaunch{launch, hash(launch.Instructions()), hash(launch.ShellHints())})
	}
	attnSkill, err := fs.Sub(prompts.AttnSkillFiles(), "attn_skill")
	if err != nil {
		return err
	}
	skills := []bundledSkill{{Name: "attn", Files: hashFiles(attnSkill)}}
	for _, skill := range prompts.WorkflowSkills() {
		skills = append(skills, bundledSkill{skill.Name, skill.Leaf, prompts.SkillDescription(skill.Name), hashFiles(skill.Files)})
	}
	data, err := json.MarshalIndent(map[string]any{
		"filled":        filledText,
		"blank":         blankText,
		"events":        events,
		"launches":      launches,
		"skills":        skills,
		"attn_stack":    prompts.AttnStack(),
		"hint_settings": prompts.HintSettings(),
		"attn_map":      []string{hash(prompts.AttnMap(false)), hash(prompts.AttnMap(true))},
		"delegation":    delegationTexts(),
		"asked":         askedTexts(),
	}, "", " ")
	if err != nil {
		return err
	}
	data = append(data, '\n')
	if existing, _ := os.ReadFile(output); bytes.Equal(existing, data) {
		return nil
	}
	if check {
		return fmt.Errorf("%s is stale; run make generate-prompts", output)
	}
	return os.WriteFile(output, data, 0o644)
}

func hash(text string) string { return fmt.Sprintf("%x", sha256.Sum256([]byte(text))) }

func hashFiles(files fs.FS) string {
	var texts []string
	err := fs.WalkDir(files, ".", func(path string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		text, err := fs.ReadFile(files, path)
		texts = append(texts, path+"\x00"+string(text)+"\x00")
		return err
	})
	if err != nil {
		panic(err)
	}
	slices.SortFunc(texts, func(a, b string) int {
		pathA, _, _ := strings.Cut(a, "\x00")
		pathB, _, _ := strings.Cut(b, "\x00")
		return cmp.Compare(pathA, pathB)
	})
	return hash(strings.Join(texts, ""))
}

func renderAcrossConditions(catalog *prompts.Catalog, recipient string, event prompts.Event) (renderedEvent, error) {
	rendered := renderedEvent{Recipient: recipient, Event: event.ID, Variables: []string{}}
	fields, err := catalog.Fields(recipient, event.ID)
	if err != nil {
		return rendered, err
	}
	conditions := map[string]bool{}
	conditionalFields(event.Body, conditions)
	for _, field := range fields {
		if conditions[field.Name] {
			rendered.Variables = append(rendered.Variables, field.Name)
		}
	}
	rendered.Masks = masks(len(rendered.Variables))
	var results strings.Builder
	for _, mask := range rendered.Masks {
		values := prompts.Values{}
		for _, field := range fields {
			at := slices.Index(rendered.Variables, field.Name)
			on := at >= 0 && mask&(1<<at) != 0
			switch {
			case field.Kind == "flag":
				values[field.Name] = strconv.FormatBool(on)
			case at >= 0 && !on:
				values[field.Name] = blankText
			default:
				values[field.Name] = filledText
			}
		}
		result, err := catalog.Render(recipient, event.ID, values)
		if err != nil {
			return rendered, err
		}
		text, err := json.Marshal(result)
		if err != nil {
			return rendered, err
		}
		results.Write(text)
	}
	rendered.SHA256 = hash(results.String())
	return rendered, nil
}

func masks(variables int) []uint64 {
	all := uint64(1)<<variables - 1
	seen := []uint64{0, all}
	if variables <= everyMaskUpTo {
		seen = nil
		for mask := range all + 1 {
			seen = append(seen, mask)
		}
	}
	for a := range variables {
		seen = append(seen, 1<<a, all&^(1<<a))
		for b := range a {
			seen = append(seen, 1<<a|1<<b)
		}
	}
	slices.Sort(seen)
	return slices.Compact(seen)
}

func sampleLaunches() []prompts.Launch {
	settings := append(prompts.HintSettings(), "modules_enabled", "surfaces_enabled", "artifacts_enabled")
	launches := []prompts.Launch{
		{},
		{Garden: true, Asks: true, Vent: true, GardenBeds: "attn, <land>"},
		{Garden: true, GardenV2: true, Asks: true, Vent: true, ToolVents: true, AgentTools: true, Settings: settings, IntentMap: "A map."},
		{SelfReportPullRequests: true, Chat: true, Crew: " Crew instructions.\n", ClaudeCodePeerTools: true},
		{Bot: prompts.LaunchBot{ID: "bot-1", Name: "Ada", Folder: "/a b", Instructions: "Be kind."}},
		{Bot: prompts.LaunchBot{ID: "bot-1", Name: "Ada", Folder: "/a b", Cleared: true, InBotChat: true}, Chat: true, AgentTools: true, Vent: true},
		{Bot: prompts.LaunchBot{ID: "bot-1", Name: "Ada", Folder: "/a b", InBotChat: true, Shows: setting.BotChatShowsLast}, Chat: true},
		{Bot: prompts.LaunchBot{ID: "bot-1", Name: "Ada", Folder: "/a b", InBotChat: true, Shows: setting.BotChatShowsSent}, Chat: true},
		{Bot: prompts.LaunchBot{ID: "bot-1", Name: "Ada", Folder: "/a b", InBotChat: true, Shows: setting.BotChatShowsAll}, Chat: true},
	}
	for _, setting := range settings {
		launches = append(launches, prompts.Launch{Settings: []string{setting}}, prompts.Launch{Settings: []string{setting}, AgentTools: true})
	}
	return launches
}

func askedTexts() map[string]string {
	line := activity.Render(activity.Input{State: "working", StateReason: "a reason", Window: "[user] hi {{state}}", Previous: "Fixing tests"})
	first := activity.Render(activity.Input{State: "idle"})
	return map[string]string{
		"activity system": hash(line.System), "activity user": hash(line.User), "activity first": hash(first.User),
		"classifier": hash(classifier.BuildPrompt("Done. {{message}}")), "garden guidance": hash(hooks.GardenGuidance()),
	}
}

func delegationTexts() map[string]map[string]string {
	read := func(question string, into any) {
		if err := json.Unmarshal([]byte(question), into); err != nil {
			panic(question + ": " + err.Error())
		}
	}
	write := func(value any) string {
		text, err := json.Marshal(value)
		if err != nil {
			panic(err)
		}
		return string(text)
	}
	ask := func(answer func(string) string, questions ...string) map[string]string {
		answers := map[string]string{}
		for _, question := range questions {
			answers[question] = answer(question)
		}
		return answers
	}
	roles := []string{
		"[]",
		`[{"id":"builder","builtin":"builder","enabled":true,"name":"old","icon":"","description":"","instructions":"","default_choice_id":"b","choices":[{"id":"a","name":"A <&>","when":"small {{x}}","selection":{"harness":"codex","model":"m","effort":"high"}},{"id":"b","name":"B","when":"never shown","selection":{"harness":"claude","model":"","effort":""}}]},{"id":"mine","enabled":false,"name":"Mine","icon":"star","description":"D","instructions":"I","default_choice_id":"","choices":[]}]`,
	}
	var results []string
	for _, role := range roles {
		results = append(results, `{"guidance":"G","roles":`+role+`}`, `{"guidance":"G","roles":`+role+`,"fallback":{"selection":{"harness":"codex","model":"m <x>","effort":""},"instructions":"Fall back."}}`)
	}
	return map[string]map[string]string{
		"templates": ask(func(string) string { return write(prompts.DelegationRoleTemplates()) }, ""),
		"guidance":  ask(func(string) string { return hash(prompts.DelegationRoutingGuidance()) }, ""),
		"expanded": ask(func(question string) string {
			var roles []protocol.DelegationRole
			read(question, &roles)
			return hash(write(prompts.ExpandDelegationRoles(roles)))
		}, roles...),
		"roles_text": ask(func(question string) string {
			var result protocol.DelegationRolesResult
			read(question, &result)
			return hash(prompts.DelegationRolesText(result))
		}, results...),
		"execution": ask(func(question string) string {
			name, instructions, _ := strings.Cut(question, "|")
			return hash(prompts.DelegationExecutionGuidance(name, instructions))
		}, "|", "| \n", "|Do it.", "Builder|Do it.", "Builder|", " |x"),
		"opening": ask(func(question string) string {
			task, guidance, _ := strings.Cut(question, "|")
			return hash(prompts.DelegationOpeningWithGuidance(task, guidance))
		}, "|", "Task {{guidance}}|Guidance", " Task \n|"),
	}
}

func conditionalFields(node prompts.Node, found map[string]bool) {
	if node.Condition != nil {
		found[node.Condition.Field.Name] = true
	}
	for _, child := range node.Children {
		conditionalFields(child, found)
	}
	for _, binding := range node.Bindings {
		conditionalFields(binding.Node, found)
	}
}
