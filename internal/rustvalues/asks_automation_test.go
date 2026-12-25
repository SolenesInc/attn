package rustvalues

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/automation"
)

const manualDefinition = `api_version: attn.dev/automations/v1alpha1
id: 7
name: Manual
trigger: {type: manual}
prompt: Inspect.
launch: {driver: codex}
location: {type: directory, path: /usr}
`

const reviewDefinition = `api_version: attn.dev/automations/v1alpha1
name: Requested review
trigger:
  type: github_review_requested
  repositories:
    mode: all_accessible
    include: [GitHub.COM/Owner/Repo, github.com/owner/second]
    exclude: [github.com/owner/blocked]
prompt: |
  Review locally.

  Then stop.
launch: {driver: " Codex ", model: gpt-5, effort: high, advisor: a, executable: /bin/codex}
location:
  type: repository_worktree
  repository_sources:
    default: {type: managed_cache}
    overrides:
      "GitHub.COM/Owner/Repo10": {type: local_clone, path: /usr}
      github.com/owner/repo9: {type: local_clone, path: /}
`

const scheduledDefinition = `api_version: attn.dev/automations/v1alpha1
name: Nightly
join_queue: false
trigger:
  type: scheduled
  schedule: {cron: "0 3 * * *", time_zone: America/New_York}
  guard: test -f go
  continuity: singleton
  catch_up: skip
prompt: Sweep.
launch: {driver: codex}
location: {type: directory, path: /usr/}
`

const memberDefinition = `api_version: attn.dev/automations/v1alpha1
name: Ask Ada
trigger: {type: manual}
member: " ada "
prompt: How are things?
`

const botDefinition = `api_version: attn.dev/automations/v1alpha1
name: Morning
trigger: {type: scheduled, schedule: {at: "2030-01-02T09:00", time_zone: Europe/Stockholm}}
bot: morning
prompt: Say hello.
`

func changed(definition string, changes ...string) []string {
	definitions := []string{definition}
	for i := 0; i < len(changes); i += 2 {
		if !strings.Contains(definition, changes[i]) {
			panic("the definition has no " + changes[i])
		}
		definitions = append(definitions, strings.Replace(definition, changes[i], changes[i+1], 1))
	}
	return definitions
}

func automationDefinitions() []string {
	var all []string
	all = append(all, changed(manualDefinition,
		"driver: codex", "driver: codex, approval: yolo",
		"driver: codex", "driver: ~",
		"driver: codex", "driver: [codex]",
		"trigger: {type: manual}", "trigger:\n  type: manual\n  schedule: {cron: \"0 3 * * *\", time_zone: UTC}",
		"trigger: {type: manual}", "trigger: {type: manual, continuity: fresh}",
		"trigger: {type: manual}", "trigger: {type: manual, catch_up: skip}",
		"trigger: {type: manual}", "trigger: {type: manual, guard: date}",
		"trigger: {type: manual}", "trigger: {type: manual, repositories: {mode: all_accessible}}",
		"trigger: {type: manual}", "trigger: {type: manual, repositories: {include: []}}",
		"trigger: {type: manual}", "trigger: {type: later}",
		"trigger: {type: manual}", "trigger: manual",
		"trigger: {type: manual}", "trigger: ~",
		"trigger: {type: manual}", "trigger: {type: manual, schedule: ~}",
		"trigger: {type: manual}", "trigger: {type: manual, schedule: {}}",
		"trigger: {type: manual}", "trigger: &t {type: manual}\nmember: *t",
		"trigger: {type: manual}", "trigger: {<<: {type: scheduled, guard: x}, type: manual}",
		"trigger: {type: manual}", "trigger: {<<: [{type: manual}, {type: scheduled}]}",
		"trigger: {type: manual}", "trigger: {type: manual, <<: [{<<: {guard: x}}, {type: scheduled, guard: y}]}",
		"trigger: {type: manual}", "trigger: {<<: manual}",
		"path: /usr", "path: /usr/../usr/lib/.",
		"path: /usr", "path: usr",
		"path: /usr", "path: /no/such/folder",
		"path: /usr", "path: /etc/hosts",
		"path: /usr", "path: ''",
		"path: /usr", "path: /usr, repository_sources: {default: {type: managed_cache}}",
		"type: directory", "type: elsewhere",
		"name: Manual", "name: ' '",
		"name: Manual", "name:",
		"name: Manual", "name: 12",
		"name: Manual", "name: 2026-12-24",
		"name: Manual", "name: !!binary aGk=",
		"name: Manual", "name: !!binary a",
		"name: Manual", "name: !own x",
		"name: Manual", "name: !!int x",
		"name: Manual", "name: a\nname: b",
		"name: Manual", "name: Manual\nenabled: true",
		"name: Manual", "name: Manual\npolicy: {}",
		"name: Manual", "name: Manual\nunknown: 1\nother: [2, 3]",
		"name: Manual", "name: Manual\n? [a]\n: b",
		"name: Manual", "name: Manual\n~: b",
		"name: Manual", "name: Manual\nx: {a: {b: 1, b: 2, c: 1, b: 3}}",
		"name: Manual", "name: *missing",
		"name: Manual", "name: &a [*a]",
		"name: Manual", "name: 'open",
		"name: Manual", "name: {a: 1, a: 2}",
		"name: Manual", "!!merge x: {name: b}",
		"trigger: {type: manual}", "trigger: {<<: {type: manual, \"<<\": 1}}",
		"name: Manual", "name: &twice prompt\n*twice : again",
		"prompt: Inspect.", "prompt: Inspect.\n...\n% x",
		"prompt: Inspect.", "prompt: Inspect.\n---\n[behind",
		"prompt: Inspect.", "prompt: Inspect.\n%YAML 1.1\nname: b",
		"name: Manual", "\tname: Manual",
		"name: Manual", "name: Manual\n  more: x",
		"name: Manual", "name: Manual # with a comment",
		"name: Manual", "name: \"Tab\\t, \\xe9 and \\\"quotes\\\"\"",
		"name: Manual", "name: >-\n  folded\n  text",
		"id: 7", "id: -1",
		"id: 7", "id: 0",
		"prompt: Inspect.", "prompt: ''",
		"api_version: attn.dev/automations/v1alpha1", "api_version: v2",
		"api_version: attn.dev/automations/v1alpha1", "{",
	)...)
	for _, id := range []string{"0x10", "0b11", "0o17", "017", "1_000", "1.0", "1.5", "1e3", "9223372036854775807", "9223372036854775808", "1e300", "-0", "+5", "'7'", "seven", "!!int '7'", "!!float 7", "true", "~", "2026-01-01", "[1]", "{a: 1}", ".5", "0x", "!!str 7"} {
		all = append(all, strings.Replace(manualDefinition, "id: 7", "id: "+id, 1))
	}
	for _, join := range []string{"true", "false", "True", "yes", "off", "n", "'yes'", "1", "maybe", "~", "''", "!!bool yes", "[true]"} {
		all = append(all, strings.Replace(manualDefinition, "id: 7", "join_queue: "+join, 1))
	}
	all = append(all, changed(reviewDefinition,
		"exclude: [github.com/owner/blocked]", "exclude: [github.com/owner/second]",
		"exclude: [github.com/owner/blocked]", "exclude: [github.com/owner/blocked, GITHUB.com/owner/blocked]",
		"exclude: [github.com/owner/blocked]", "exclude: [blocked]",
		"exclude: [github.com/owner/blocked]", "exclude: github.com/owner/blocked",
		"exclude: [github.com/owner/blocked]", "exclude: [[a], ~, {b: c}]",
		"exclude: [github.com/owner/blocked]", "exclude: [~, github.com/owner/blocked]",
		"include: [GitHub.COM/Owner/Repo, github.com/owner/second]", "include: ~",
		"include: [GitHub.COM/Owner/Repo, github.com/owner/second]", "include: [github.com/owner/repo, GitHub.COM/Owner/Repo]",
		"mode: all_accessible", "mode: some",
		"  type: github_review_requested", "  type: github_review_requested\n  schedule: {cron: \"0 3 * * *\", time_zone: UTC}",
		"  type: github_review_requested", "  type: github_review_requested\n  continuity: per_subject",
		"  type: github_review_requested", "  type: github_review_requested\n  catch_up: latest",
		"  type: repository_worktree", "  type: repository_worktree\n  path: /tmp",
		"  type: repository_worktree", "  type: directory\n  path: /usr",
		"default: {type: managed_cache}", "default: {type: local_clone}",
		"default: {type: managed_cache}", "default: {type: managed_cache, path: /usr}",
		"{type: local_clone, path: /}", "{type: managed_cache}",
		"{type: local_clone, path: /}", "{type: local_clone, path: src}",
		"{type: local_clone, path: /}", "{type: local_clone, path: /no/such/folder}",
		"{type: local_clone, path: /}", "~",
		"github.com/owner/repo9", "github.com/owner/repo10",
		"github.com/owner/repo9", "repo9",
	)...)
	all = append(all, changed(scheduledDefinition,
		"cron: \"0 3 * * *\", ", "",
		"cron: \"0 3 * * *\"", "cron: \"TZ=America/New_York 0 3 * * *\"",
		"cron: \"0 3 * * *\"", "cron: \"CRON_TZ=America/New_York 0 3 * * *\"",
		"cron: \"0 3 * * *\"", "cron: not a cron",
		"cron: \"0 3 * * *\"", "cron: \"0 0 30 2 *\"",
		"cron: \"0 3 * * *\"", "cron: \"0 3 * * *\", at: 2030-01-01T09:00",
		"cron: \"0 3 * * *\"", "at: 2030-01-01T09:00",
		", time_zone: America/New_York", "",
		"America/New_York", "Not/AZone",
		"America/New_York", "../UTC",
		"America/New_York", "America",
		"America/New_York", "Eu..rope",
		"America/New_York", "Local",
		"schedule: {cron: \"0 3 * * *\", time_zone: America/New_York}", "repositories: {mode: all_accessible}",
		"  schedule: {cron: \"0 3 * * *\", time_zone: America/New_York}\n", "",
		"continuity: singleton", "continuity: per_subject",
		"  continuity: singleton\n", "",
		"catch_up: skip", "catch_up: queue",
		"\n  catch_up: skip", "",
		"{type: directory, path: /usr/}", "{type: repository_worktree, repository_sources: {default: {type: managed_cache}}}",
	)...)
	all = append(all, changed(memberDefinition,
		"{type: manual}", "{type: manual, guard: x}",
		"{type: manual}", "{type: manual, continuity: fresh}",
		"{type: manual}", "{type: manual, catch_up: skip}",
		"{type: manual}", "{type: github_review_requested}",
		"{type: manual}", "{type: scheduled, schedule: {cron: \"@daily\", time_zone: UTC}}",
		"{type: manual}", "{type: scheduled, guard: x, schedule: {cron: \"@daily\", time_zone: UTC}, catch_up: skip}",
		"{type: manual}", "{type: scheduled, schedule: {cron: \"@daily\", time_zone: UTC}, catch_up: skip}",
		"member: \" ada \"", "member: ada\nbot: morning",
		"member: \" ada \"", "member: ada\njoin_queue: true",
		"member: \" ada \"", "member: ada\nlaunch: {driver: codex}",
		"member: \" ada \"", "member: ada\nlocation: {type: directory, path: /}",
	)...)
	all = append(all, changed(botDefinition,
		"bot: morning", "bot: morning\njoin_queue: true",
		"bot: morning", "bot: morning\nlaunch: {model: x}",
		"bot: morning", "bot: morning\nlocation: {path: /}",
		"type: scheduled", "type: scheduled, guard: x",
		"type: scheduled", "type: scheduled, continuity: fresh",
		"type: scheduled", "type: scheduled, catch_up: skip",
		"type: scheduled", "type: scheduled, catch_up: never",
		"{type: scheduled, schedule: {at: \"2030-01-02T09:00\", time_zone: Europe/Stockholm}}", "{type: manual}",
	)...)
	unended := strings.TrimSuffix(botDefinition, "prompt: Say hello.\n")
	for _, prompt := range []string{"|\n  a", "|\n  a\n  # b", ">-\n  # a", "|+\n  a", "|\n  a\n  ", ">\n  a\n\n  é", "|-\n  a ", "|\n  a\r\n  b", "plain", "'quoted'", "|"} {
		all = append(all, unended+"prompt: "+prompt, "\xef\xbb\xbf"+unended+"prompt: "+prompt)
	}
	return append(all, "", "# nothing", "~", "[]", "text", "a: b: c", "- a\nb", "--- \n...\n", "{\"api_version\": \"attn.dev/automations/v1alpha1\", \"name\": \"JSON\", \"trigger\": {\"type\": \"manual\", \"repositories\": {}}, \"prompt\": \"p\", \"launch\": {\"driver\": \"codex\"}, \"location\": {\"type\": \"directory\", \"path\": \"/\", \"repository_sources\": {\"default\": {\"type\": \"\"}}}}")
}

var yamlTexts = []string{
	"plain", "two words", "", " ", " lead", "trail ", "a\nb", "a\nb\n", "a\n\n", "\n", "\n\n", "\na", " a\nb", "a\n b\n", "a \nb", "a\n \n", "tab\there", "\t", "a\n\tb", "a\t\nb",
	"true", "yes", "Off", "y", "null", "~", "12", "1.5", "0x1f", "1e3", "-1", "+1", "1_000", "012", "0o7", ".5", ".", "..", "...", "---", "--- a", "-", "- a", "-a", "?", "? a", "?a", ":", ": a", ":a", "a:", "a: b", "a:b", "a #b", "a#b", "#a",
	"2026-12-24", "2026-12-24T09:00", "2026-12-24T09:00:00Z", "2026-1-2 3:4:5", "12:30", "12:30:45.5", "1:60", "<<", "=", "!a", "&a", "*a", "@a", "%a", "`a", "|", ">", "'", "it's", "'quoted'", "\"quoted\"", "say \"hi\"", "[a]", "{a}", "a, b", ",", "a]b",
	"é", "日本語", "🎉", "\xc2\xa0", "\xc2\x85", "\xe2\x80\xa8", "a\xe2\x80\xa8b", "a\n\xe2\x80\xa8b", "\xef\xbb\xbf", "\x01", "\x7f", "\x1b[0m", "a\r\nb", "\r", "back\\slash", "\\n: x", "a\x00b", ".inf", ".NaN", "0b1", "0b2", "0b+1",
	"line one\nline two: with colon\n\n  indented\nlast", strings.Repeat("long words ", 30), strings.Repeat("x", 200), "a\n'b'\n", "a\n\"b\"\x01",
}

var cronZones = []string{"America/New_York", "Europe/Stockholm", "Australia/Lord_Howe", "America/Santiago", "Asia/Kolkata", "Asia/Beirut", "UTC"}

var cronExpressions = []string{
	"30 2 * * *", "30 1 * * *", "0 * * * *", "*/20 * * * *", "0 0 * * *", "15 0 * * 0", "0 3 1 * *", "45 23 31 * *", "0 9 * * mon-fri", "5/25 1-3 * * *", "0 2 29 3 *", "0 12 25 10,3 sun", "@daily", "@weekly", "@every 90m", "10,50 */5 * apr-oct *",
}

var cronOthers = []string{
	"", "@yearly", "@annually", "@monthly", "@midnight", "@hourly", "@every 1s", "@every 100ms", "@every 1500ms", "@every -5m", "@every", "@every x", "@reboot", "* * * *", "* * * * * *", "60 * * * *", "* 24 * * *", "* * 0 * *", "* * 32 * *", "* * * 13 *", "* * * * 7", "* * * jan *", "* * * JAN-mar *", "* * * foo *", "* * * * SUN,sat", "5-2 * * * *", "1-2-3 * * * *", "1/2/3 * * * *", "*/0 * * * *", "*/61 * * * *", "-1 * * * *", "+1 * * * *", "a * * * *", ", * * * *", "1,,2 * * * *", "? ? ? ? ?", "0 0 29 2 *", "0 0 31 2 *", "0 0 13 * fri", "0 0 */2 * mon", "99999999999999999999 * * * *", "0 0 1-7 * 1", "*-5 * * * *", "  0   5 * * *  ", "0 0 * 2 *", "7/9223372036854775807 * * * *",
}

func utcTimes(times []time.Time) string {
	words := []string{}
	for _, at := range times {
		words = append(words, at.UTC().Format(time.RFC3339))
	}
	return strings.Join(words, " ")
}

func askAutomation(ask func(string, func(string) string, ...string)) {
	parsed := func(raw string) string {
		_, canonical, err := automation.ParseDefinitionYAML([]byte(raw))
		if err != nil {
			return "error: " + err.Error()
		}
		return string(canonical)
	}
	ask("automation definition", parsed, automationDefinitions()...)

	written := func(raw string) string {
		var spec automation.DefinitionSpec
		if err := json.Unmarshal([]byte(raw), &spec); err != nil {
			panic(err)
		}
		text, err := automation.MarshalDefinitionYAML(spec)
		if err != nil {
			panic(err)
		}
		return string(text)
	}
	specs := []string{"{}", `{"location":{"path":"/a"}}`, `{"trigger":{"schedule":{}}}`, `{"trigger":{"repositories":{"exclude":["a"]}}}`}
	for _, definition := range []string{manualDefinition, reviewDefinition, scheduledDefinition, memberDefinition, botDefinition} {
		specs = append(specs, parsed(definition))
	}
	for _, text := range yamlTexts {
		spec := automation.DefinitionSpec{Name: text, Trigger: automation.TriggerSpec{Guard: text}}
		spec.Trigger.Repositories.Include = []string{text, "and"}
		if text != "" {
			spec.Location.RepositorySources.Overrides = map[string]automation.RepositorySource{text: {Type: text}, "z": {}}
		}
		specs = append(specs, inJSON(spec))
	}
	keys := map[string]automation.RepositorySource{}
	for _, key := range []string{"a10", "a9", "a09", "a1b", "a-1", "a.1", "a/b", "a", "ab", "b", "1", "10", "2", "a10b", "a010", "a100", "é", "Z", "a_1"} {
		keys[key] = automation.RepositorySource{}
	}
	sorted := automation.DefinitionSpec{}
	sorted.Location.RepositorySources.Overrides = keys
	ask("automation yaml", written, append(specs, inJSON(sorted))...)
	ask("automation starter", func(string) string {
		text, err := automation.StarterTemplateYAML()
		if err != nil {
			panic(err)
		}
		return string(text)
	}, "")

	ask("automation effective", func(definition string) string {
		spec, _, err := automation.ParseDefinitionYAML([]byte(definition))
		if err != nil {
			panic(err)
		}
		snapshot, err := automation.Effective(spec, 3)
		if err != nil {
			panic(err)
		}
		continuity, catchUp := automation.ResolvedTriggerPolicy(spec)
		return fmt.Sprintln(inJSON(snapshot), inJSON(snapshot.OnDemand()), continuity, catchUp, spec.StartsAgent(), snapshot.StartsAgent(), spec.RunsInAutomationsQueue())
	}, manualDefinition, reviewDefinition, scheduledDefinition, memberDefinition, botDefinition)

	ask("automation filter", func(question string) string {
		var filter automation.RepositoryFilterSpec
		raw, identity, _ := strings.Cut(question, "|")
		if err := json.Unmarshal([]byte(raw), &filter); err != nil {
			panic(err)
		}
		return fmt.Sprint(filter.Matches(identity))
	}, `{}|github.com/a/b`, `{}|a/b`, `{"include":["github.com/a/b"]}|GitHub.com/A/B`, `{"include":["github.com/a/b"]}|github.com/a/c`, `{"exclude":["github.com/a/b"]}|github.com/a/b`, `{"include":["github.com/a/b"],"exclude":["github.com/a/b"]}|github.com/a/b`)

	const request = `{"provider":"github","host":"GitHub.COM","owner":"Owner","repository":"Repo","number":42,"url":"https://github.com/owner/repo/pull/42/","state":"open","draft":false,"head_sha":"0123456789ABCDEF0123456789ABCDEF01234567"}`
	ask("automation pull request", func(raw string) string {
		input, err := automation.ParsePullRequestInput(json.RawMessage(raw))
		if err != nil {
			return "error: " + err.Error()
		}
		return inJSON(input) + " " + input.SubjectKey()
	}, append(changed(request,
		"\"github\"", "\"gitlab\"",
		"\"Owner\"", "\"O wner\"",
		":42,", ":0,",
		":42,", ":43,",
		"https://github.com/owner/repo/pull/42/", " ",
		"https://github.com/owner/repo/pull/42/", "https://github.com/other/repo/pull/42",
		"ABCDEF0", "xyz",
		"\"draft\":false", "\"draft\":true,\"title\":\"A <b>\",\"body\":\"x\",\"author\":\"me\",\"head_ref\":\"h\",\"head_repository\":\"r\",\"base_sha\":\"s\",\"base_ref\":\"main\"",
		"\"draft\":false", "\"draft\":null,\"title\":null,\"body\":null,\"author\":null,\"head_ref\":null,\"head_repository\":null,\"base_sha\":null,\"base_ref\":null",
		":42,", ":null,",
		"\"github\"", "null",
	), request+" {}", request+"\n ", "null")...)
	ask("automation pull request url", func(raw string) string {
		host, owner, repository, number, err := automation.ParsePullRequestURL(raw)
		if err != nil {
			return "error: " + err.Error()
		}
		return fmt.Sprint(host, " ", owner, " ", repository, " ", number)
	}, "https://GHE.EXAMPLE/Owner/Repo/pull/7/", " https://github.com/o/r/pull/1 ", "http://github.com/o/r/pull/1", "https://user@github.com/o/r/pull/1", "https://github.com/o/r/issues/1", "https://github.com/o/r/pull/1/files", "https://github.com/o/r/pull/0", "https://github.com/o/r/pull/x", "https://github.com/o/../pull/1", "https://github.com:443/o/r/pull/1", "https://github.com:/o/r/pull/1", "https://github.com:x/o/r/pull/1", "https://[::1]/o/r/pull/1", "https://github.com/o/r/pull/1?a=b", "https://github.com/o/r/pull/1#x", "https://github.com/o/r%2Fs/pull/1", "https://github.com/%6f/r/pull/1", "https://github.com/ö/r/pull/1", "https://github.com//o/r/pull/1", "https:///o/r/pull/1", "", "https://github.com/o/r/pull/%zz", "https://github.com/o/r/pull/99999999999999999999", "https://github.com/o /r/pull/1", "https://github.com/o/r/pull/+1", "https://github.com/o//pull/1")

	next := func(question string) string {
		parts := strings.Split(question, "|")
		compiled, err := automation.CompileSchedule(automation.ScheduleSpec{Cron: parts[0], TimeZone: parts[1]})
		if err != nil {
			return "error: " + err.Error()
		}
		cursor, err := time.Parse(time.RFC3339Nano, parts[2])
		if err != nil {
			panic(err)
		}
		return utcTimes(compiled.Upcoming(cursor, 7))
	}
	var crons []string
	for _, zone := range cronZones {
		for _, expression := range cronExpressions {
			for _, cursor := range []string{"2026-03-07T12:00:00Z", "2026-03-28T09:30:30.5Z", "2026-04-04T00:10:00Z", "2026-09-05T03:00:00Z", "2026-10-03T03:00:00Z", "2026-10-24T20:59:59.999Z", "2026-10-31T17:00:00Z"} {
				crons = append(crons, expression+"|"+zone+"|"+cursor)
			}
		}
	}
	for _, expression := range cronOthers {
		crons = append(crons, expression+"|Europe/Stockholm|2026-12-31T22:58:07.25Z")
	}
	crons = append(crons, "0 0 * * 1|Africa/Cairo|2026-04-23T21:30:00Z", "0 0 1 * *|Africa/Cairo|2026-04-23T21:30:00Z", "30 2 * * *|Africa/Monrovia|1971-12-31T00:00:00Z", "* * * * *|Africa/Monrovia|1971-12-31T00:00:00Z", "0 0 * * *|America/Sao_Paulo|2018-11-02T12:00:00Z", "0 0 4 11 *|America/Sao_Paulo|2018-06-01T12:00:00Z", "0 12 * * *|Pacific/Apia|2011-12-28T12:00:00Z", "30 2 * * *|Europe/Dublin|1969-03-01T12:00:00Z", "0 0 29 2 *|UTC|2096-03-01T00:00:00Z", "0 0 1 1 *|UTC|1960-06-01T00:00:00.5Z", "0 5 * * *| UTC |2026-01-01T00:00:00Z")
	ask("automation cron", next, crons...)

	once := func(question string) string {
		at, zone, _ := strings.Cut(question, "|")
		compiled, err := automation.CompileSchedule(automation.ScheduleSpec{At: at, TimeZone: zone})
		if err != nil {
			return "error: " + err.Error()
		}
		return utcTimes(compiled.Upcoming(time.Time{}, 2))
	}
	ask("automation once", once,
		"2026-12-23T09:00|Europe/Stockholm", "2026-10-25T02:30|Europe/Stockholm", "2026-11-01T01:30|America/New_York", "2026-04-05T01:45|Australia/Lord_Howe", "2026-03-29T03:00|Europe/Stockholm", "2026-03-29T01:59|Europe/Stockholm", "2026-03-29T02:00|Europe/Stockholm", "2026-03-29T02:30|Europe/Stockholm", "2026-10-04T02:15|Australia/Lord_Howe", "2011-12-30T12:00|Pacific/Apia", "2026-12-23T9:00|UTC", "2026-12-23 09:00|UTC", "2026-12-23T09:00:00|UTC", "2026-12-23T24:00|UTC", "2026-02-29T09:00|UTC", "2028-02-29T09:00|UTC", "2026-13-01T09:00|UTC", " 2026-12-23T09:00|UTC", "2026-12-23T09:00|", "2026-12-23T09:00|Nowhere", "1968-05-05T05:05|UTC", "2026-12-23T09:0é|UTC")

	ask("automation passed", func(question string) string {
		parts := strings.Split(question, "|")
		spec := automation.ScheduleSpec{At: parts[0], TimeZone: parts[1], Cron: parts[3]}
		now, err := time.Parse(time.RFC3339Nano, parts[2])
		if err != nil {
			panic(err)
		}
		return fmt.Sprint(spec.RefusePassedOneTime(now))
	}, "2026-12-23T09:00|Europe/Stockholm|2026-12-23T07:59:59.9Z|", "2026-12-23T09:00|Europe/Stockholm|2026-12-23T08:00:00Z|", "2026-07-03T09:00|Europe/Stockholm|2026-07-23T18:05:00Z|", "2026-07-03T09:00|America/Sao_Paulo|2027-02-01T00:05:00Z|", "2026-07-03T09:00|Nowhere|2026-07-23T18:05:00Z|", "|UTC|2026-07-23T18:05:00Z|@daily", "2026-07-03T09:00|UTC|2026-07-23T18:05:00Z|@daily")

	ask("automation due", func(question string) string {
		parts := strings.Split(question, "|")
		compiled, err := automation.CompileSchedule(automation.ScheduleSpec{Cron: parts[0], TimeZone: "America/New_York"})
		if err != nil {
			panic(err)
		}
		cursor, _ := time.Parse(time.RFC3339, parts[1])
		now, _ := time.Parse(time.RFC3339, parts[2])
		instants, ok := compiled.DueInstants(cursor, now, 5)
		return fmt.Sprint(utcTimes(instants), " ", ok)
	}, "30 1 * * *|2026-10-30T12:00:00Z|2026-11-02T12:00:00Z", "30 2 * * *|2026-03-06T12:00:00Z|2026-03-13T12:00:00Z", "0 * * * *|2026-03-06T12:00:00Z|2026-03-06T17:00:00Z", "0 * * * *|2026-03-06T12:00:00Z|2026-03-06T16:59:59Z", "0 * * * *|2026-03-06T12:00:00Z|2026-03-06T11:00:00Z")

	ask("automation key", func(stamp string) string {
		at, err := time.Parse(time.RFC3339Nano, stamp)
		if err != nil {
			panic(err)
		}
		return automation.ScheduledOccurrenceKey(at) + " " + inJSON(automation.NewScheduledInput(at, at.Add(time.Hour)))
	}, "2026-11-01T05:30:00Z", "2026-11-01T01:30:00.75-05:00")

	words := func(question string) string {
		var trigger automation.TriggerSpec
		if err := json.Unmarshal([]byte(question), &trigger); err != nil {
			panic(err)
		}
		return trigger.RoutineWords()
	}
	var routines []string
	for _, expression := range append([]string{
		"0 9 * * 1-5", "0 9 * * 0,6", "0 9 * * sat,sun", "0 9 * * 0-6", "0 9 * * 1", "0 9 * * 1,3", "0 9 * * 5,3,1,1", "0 9 * * fri-sat,0", "0 9 * * 7", "0 9 1 * *", "0 9 1 * 1", "0 9 1,2 * *", "* 9 1 * *", "0 9 * 1 *", "7 * * * *", "7 */6 * * *", "7 */5 * * *", "7 */0 * * *", "7 9-17 * * *", "7 9-17/3 * * 1-5", "7 9-17/5 * * 6,0", "7 9,17 * * *", "*/15 * * * *", "*/7 * * * *", "*/1 * * * *", "*/60 * * * *", "* 9-17 * * mon", "* */2 * * *", "1-5 * * * *", "5 9-x * * *", "+5 09 * * *", "0 9 * * *",
	}, cronExpressions...) {
		routines = append(routines, inJSON(automation.TriggerSpec{Schedule: &automation.ScheduleSpec{Cron: expression}}))
	}
	routines = append(routines,
		`{"schedule":{"cron":" 0  9 * * * ","time_zone":"America/Argentina/Buenos_Aires"},"catch_up":"skip"}`,
		`{"schedule":{"at":"2026-12-03T09:05","time_zone":"UTC"},"catch_up":"latest"}`,
		`{"schedule":{"at":"tomorrow"}}`)
	ask("automation words", words, routines...)

	ask("automation guard", func(question string) string {
		dir, command, _ := strings.Cut(question, "|")
		ended := automation.RunGuard(context.Background(), dir, []string{"SAID=in the environment"}, command)
		return inJSON([]string{ended.Output, ended.Failure})
	},
		"/|echo ' hi '; echo there; echo aside >&2",
		"/|pwd; echo $SAID; echo $HOME",
		"/|true", "/|exit 3", "/|echo ' why ' >&2; echo out; exit 3", "/|kill -9 $$", "/no/such/folder|true", "/|",
		"/|printf 'a\\377b'", "/|printf 'a\\377b' >&2; exit 1",
		"/|head -c 65536 /dev/zero | tr '\\0' a | tail -c 65536",
		"/|head -c 65537 /dev/zero | tr '\\0' a", "/|while :; do echo a; done",
		"/|i=0; while [ $i -lt 700 ]; do i=$((i+1)); echo $i; done >&2; exit 1",
		"/|(echo late) & echo soon >/dev/null", "/|cat")
	ask("automation guard in the environment of its daemon", func(command string) string {
		return automation.RunGuard(context.Background(), "/", nil, command).Output
	}, "echo ${HOME:+home}")
}

func inJSON(value any) string {
	raw, err := json.Marshal(value)
	if err != nil {
		panic(err)
	}
	return string(raw)
}
