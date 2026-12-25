package ask_test

import (
	"encoding/json"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/protocol"
)

var opened = time.Date(2026, 11, 21, 17, 40, 12, 0, time.UTC)

func TestParseReadsQuestionBlocksBetweenMarkdown(t *testing.T) {
	for name, tc := range map[string]struct {
		markdown string
		want     string
	}{
		"prose around a block": {
			"Before.\n\n:::question\nWhich?\n- [ ] A\n:::\n\nAfter.",
			`[{"markdown":"Before."},{"question":{"choices":[{"label":"A"}],"key":"q1","kind":"one","prompt":"Which?"}},{"markdown":"After."}]`,
		},
		"keys count questions across markdown": {
			":::question\r\nOne?\r\n:::\r\nBetween.\r\n:::question\r\nTwo?\r\n:::",
			`[{"question":{"choices":[],"key":"q1","kind":"text","prompt":"One?"}},{"markdown":"Between."},{"question":{"choices":[],"key":"q2","kind":"text","prompt":"Two?"}}]`,
		},
		"an opener in a code fence stays markdown": {
			"```mermaid\n:::question\n```",
			"[{\"markdown\":\"```mermaid\\n:::question\\n```\"}]",
		},
		"inline triple backticks do not swallow a following question block": {
			"```foo```\n\n:::question\nShip it?\n- [ ] Yes\n:::",
			"[{\"markdown\":\"```foo```\"},{\"question\":{\"choices\":[{\"label\":\"Yes\"}],\"key\":\"q1\",\"kind\":\"one\",\"prompt\":\"Ship it?\"}}]",
		},
		"backtick info string containing a backtick does not open a fence": {
			"````a`b\n\n:::question\nShip it?\n- [ ] Yes\n:::",
			"[{\"markdown\":\"````a`b\"},{\"question\":{\"choices\":[{\"label\":\"Yes\"}],\"key\":\"q1\",\"kind\":\"one\",\"prompt\":\"Ship it?\"}}]",
		},
		"longer backtick fence stays open past a shorter closing run": {
			"````\n```\n:::question\n````",
			"[{\"markdown\":\"````\\n```\\n:::question\\n````\"}]",
		},
		"tilde fence allows tildes in its info string and closes on a tilde run": {
			"~~~a~b\n:::question\n~~~\n\n:::question\nShip it?\n- [ ] Yes\n:::",
			"[{\"markdown\":\"~~~a~b\\n:::question\\n~~~\"},{\"question\":{\"choices\":[{\"label\":\"Yes\"}],\"key\":\"q1\",\"kind\":\"one\",\"prompt\":\"Ship it?\"}}]",
		},
		"a code fence inside a block keeps its :::": {
			":::question\nWhich?\n```\n:::\n```\n- [ ] A\n:::",
			"[{\"question\":{\"choices\":[{\"label\":\"A\"}],\"context\":\"```\\n:::\\n```\",\"key\":\"q1\",\"kind\":\"one\",\"prompt\":\"Which?\"}}]",
		},
		"any bullet and box": {
			":::question-multi\nWhich?\n* [x] A\n- [X] B\n-  [ ] C\n:::",
			`[{"question":{"choices":[{"label":"A"},{"label":"B"},{"label":"C"}],"key":"q1","kind":"any","prompt":"Which?"}}]`,
		},
		"dash separators give a description": {
			":::question\nWhich?\n- [ ] A — why a\n- [ ] B – why b\n- [ ] C -- why c\n:::",
			`[{"question":{"choices":[{"description":"why a","label":"A"},{"description":"why b","label":"B"},{"description":"why c","label":"C"}],"key":"q1","kind":"one","prompt":"Which?"}}]`,
		},
		"lines between the prompt and the choices are context": {
			":::question\nWhich?\nPostgres runs already.\n\n- [ ] A\n:::",
			`[{"question":{"choices":[{"label":"A"}],"context":"Postgres runs already.","key":"q1","kind":"one","prompt":"Which?"}}]`,
		},
		"a recommendation names its choice in any case": {
			":::question\nWhich?\n- [ ] Postgres\nRecommended: postgres\n:::",
			`[{"question":{"choices":[{"label":"Postgres"}],"key":"q1","kind":"one","prompt":"Which?","recommended":"Postgres"}}]`,
		},
		"a recommendation copied with its why names its choice": {
			":::question\nWhich?\n- [ ] Postgres — runs already\n- [ ] Redis\nRecommended: Postgres — runs already\n:::",
			`[{"question":{"choices":[{"description":"runs already","label":"Postgres"},{"label":"Redis"}],"key":"q1","kind":"one","prompt":"Which?","recommended":"Postgres"}}]`,
		},
		"a default waits days": {
			":::question\nWhich?\n- [ ] A\n- [ ] B\nDefault: B after 1d\n:::",
			`[{"question":{"choices":[{"label":"A"},{"label":"B"}],"default":{"choice":"B","due_at":"2026-11-22T17:40:12Z"},"key":"q1","kind":"one","prompt":"Which?"}}]`,
		},
		"a written question suggests its recommendation": {
			":::question-text\nBanner?\nRecommended: Welcome back\n:::",
			`[{"question":{"choices":[],"key":"q1","kind":"text","prompt":"Banner?","recommended":"Welcome back"}}]`,
		},
		"a default names its choice in any case and falls due after its duration": {
			":::question\nWhich?\n- [ ] Wait until after lunch\n- [ ] B\nDefault: wait until after lunch after 1h30m\n:::",
			`[{"question":{"choices":[{"label":"Wait until after lunch"},{"label":"B"}],"default":{"choice":"Wait until after lunch","due_at":"2026-11-21T19:10:12Z"},"key":"q1","kind":"one","prompt":"Which?"}}]`,
		},
		"a file question keeps its context": {
			":::question-file\nAttach a screenshot\nOnly if it looks wrong.\n:::",
			`[{"question":{"choices":[],"context":"Only if it looks wrong.","key":"q1","kind":"file","prompt":"Attach a screenshot"}}]`,
		},
		"a question without choices takes a written answer": {
			":::question\nAnything else?\n:::",
			`[{"question":{"choices":[],"key":"q1","kind":"text","prompt":"Anything else?"}}]`,
		},
	} {
		t.Run(name, func(t *testing.T) {
			parts, err := ask.Parse(tc.markdown, opened)
			if err != nil {
				t.Fatal(err)
			}
			if got, _ := json.Marshal(parts); string(got) != tc.want {
				t.Fatalf("parts:\n%s\nwant:\n%s", got, tc.want)
			}
		})
	}
}

func TestParseRefusesMalformedAsks(t *testing.T) {
	for name, tc := range map[string]struct {
		markdown string
		want     string
	}{
		"empty":                 {"  \n", "an ask needs markdown"},
		"unclosed":              {"intro\n:::question\nWhy?\n- [ ] A", "line 2: question block has no closing :::"},
		"unclosed before next":  {":::question\nWhich?\n- [ ] A\n:::question\nAnother?\n- [ ] B\n:::", "line 1: question block has no closing :::"},
		"unknown block":         {"::: question\nWhich?\n- [ ] A\n:::", `line 1: "::: question" opens no question block; use :::question, :::question-multi, :::question-text, :::question-file, :::question-int or :::question-number`},
		"unknown block inside":  {":::question\nWhich?\n- [ ] A\n:::note\n:::", `line 4: ":::note" opens no question block; use :::question, :::question-multi, :::question-text, :::question-file, :::question-int or :::question-number`},
		"stray closer":          {"Intro\n:::", "line 2: ::: closes no question block"},
		"no question":           {":::question\n\n- [ ] A\n:::", "line 1: question block has no question"},
		"text with choices":     {":::question-text\nWhy?\n- [ ] A\n:::", "line 1: :::question-text takes no choices"},
		"file with choices":     {":::question-file\nWhich?\n- [ ] A\n:::", "line 1: :::question-file takes no choices"},
		"file with recommended": {":::question-file\nWhich?\nRecommended: a screenshot\n:::", "line 1: :::question-file takes no Recommended:"},
		"multi without":         {":::question-multi\nWhich?\n:::", "line 1: :::question-multi needs choices"},
		"unknown recommended":   {":::question\nWhich?\n- [ ] A\nRecommended: B\n:::", `line 1: Recommended: names one choice, and "B" is none of them`},
		"two recommended":       {":::question\nWhich?\n- [ ] A\n- [ ] B\nRecommended: A\nRecommended: B\n:::", "line 6: a question takes one Recommended: line"},
		"duplicate choice":      {":::question\nWhich?\n- [ ] A\n- [ ] a\n:::", `line 4: choice "a" appears twice`},
	} {
		t.Run(name, func(t *testing.T) {
			_, err := ask.Parse(tc.markdown, opened)
			if err == nil || err.Error() != tc.want {
				t.Fatalf("err = %v, want %q", err, tc.want)
			}
		})
	}
}

func TestOpeningRefusesAMalformedDefaultAndReadingKeepsItAsContext(t *testing.T) {
	for name, tc := range map[string]struct {
		markdown string
		refusal  string
		read     string
	}{
		"without after": {
			":::question\nWhich?\nPostgres runs already.\nDefault: Postgres\nRedis is faster.\n- [ ] Postgres\n:::",
			`line 4: Default: reads "Default: <choice> after <duration>", such as "Default: Postgres after 2h"`,
			`[{"question":{"choices":[{"label":"Postgres"}],"context":"Postgres runs already.\nDefault: Postgres\nRedis is faster.","key":"q1","kind":"one","prompt":"Which?"}}]`,
		},
		"naming no choice": {
			":::question\nWhich?\n- [ ] A\nDefault: B after 2h\n:::",
			`line 4: Default: names one choice, and "B" is none of them`,
			`[{"question":{"choices":[{"label":"A"}],"context":"Default: B after 2h","key":"q1","kind":"one","prompt":"Which?"}}]`,
		},
		"after no duration": {
			":::question\nWhich?\n- [ ] A\nDefault: A after lunch\n:::",
			`line 4: Default: waits a positive duration such as 30m, 2h or 1d, got "lunch"`,
			`[{"question":{"choices":[{"label":"A"}],"context":"Default: A after lunch","key":"q1","kind":"one","prompt":"Which?"}}]`,
		},
		"after no time": {
			":::question\nWhich?\n- [ ] A\nDefault: A after 0s\n:::",
			`line 4: Default: waits a positive duration such as 30m, 2h or 1d, got "0s"`,
			`[{"question":{"choices":[{"label":"A"}],"context":"Default: A after 0s","key":"q1","kind":"one","prompt":"Which?"}}]`,
		},
		"on multi": {
			":::question-multi\nWhich?\n- [ ] A\nDefault: A after 2h\n:::",
			"line 4: Default: goes in a :::question with choices, where the user picks one",
			`[{"question":{"choices":[{"label":"A"}],"context":"Default: A after 2h","key":"q1","kind":"any","prompt":"Which?"}}]`,
		},
		"on text": {
			":::question-text\nWhy?\nDefault: A after 2h\n:::",
			"line 3: Default: goes in a :::question with choices, where the user picks one",
			`[{"question":{"choices":[],"context":"Default: A after 2h","key":"q1","kind":"text","prompt":"Why?"}}]`,
		},
		"on file": {
			":::question-file\nA screenshot?\nDefault: A after 2h\n:::",
			"line 3: Default: goes in a :::question with choices, where the user picks one",
			`[{"question":{"choices":[],"context":"Default: A after 2h","key":"q1","kind":"file","prompt":"A screenshot?"}}]`,
		},
		"without choices": {
			":::question\nWhy?\nDefault: A after 2h\n:::",
			"line 3: Default: goes in a :::question with choices, where the user picks one",
			`[{"question":{"choices":[],"context":"Default: A after 2h","key":"q1","kind":"text","prompt":"Why?"}}]`,
		},
		"as the first line": {
			":::question\nDefault: on\n- [ ] A\n:::",
			"line 1: question block has no question",
			`[{"question":{"choices":[{"label":"A"}],"key":"q1","kind":"one","prompt":"Default: on"}}]`,
		},
		"a second in one question": {
			":::question\nWhich?\n- [ ] A\nDefault: A after 1h\nDefault: A after 2h\n:::",
			"line 5: a question takes one Default: line",
			`[{"question":{"choices":[{"label":"A"}],"context":"Default: A after 2h","default":{"choice":"A","due_at":"2026-11-21T18:40:12Z"},"key":"q1","kind":"one","prompt":"Which?"}}]`,
		},
		"a second in another question": {
			":::question\nWhich?\n- [ ] A\nDefault: A after 1h\n:::\n:::question\nAnd?\n- [ ] B\nDefault: B after 1h\n:::",
			"line 6: an ask takes one Default:, and the question on line 1 already has one",
			`[{"question":{"choices":[{"label":"A"}],"default":{"choice":"A","due_at":"2026-11-21T18:40:12Z"},"key":"q1","kind":"one","prompt":"Which?"}},{"question":{"choices":[{"label":"B"}],"context":"Default: B after 1h","key":"q2","kind":"one","prompt":"And?"}}]`,
		},
	} {
		t.Run(name, func(t *testing.T) {
			if _, err := ask.Parse(tc.markdown, opened); err == nil || err.Error() != tc.refusal {
				t.Fatalf("opening: err = %v, want %q", err, tc.refusal)
			}
			parts, err := ask.Read(tc.markdown, opened)
			if err != nil {
				t.Fatalf("reading: %v", err)
			}
			if got, _ := json.Marshal(parts); string(got) != tc.read {
				t.Fatalf("reading gives:\n%s\nwant:\n%s", got, tc.read)
			}
		})
	}
}

func TestSubjectFallsBackToTheFirstQuestionThenTheProse(t *testing.T) {
	long := strings.Repeat("a", 130)
	for name, tc := range map[string]struct {
		explicit string
		markdown string
		want     string
	}{
		"the given subject's first line": {"Cache store\nmore", ":::question\nWhich?\n:::", "Cache store"},
		"the first question":             {"", "Intro.\n\n:::question\nWhich store?\n:::", "Which store?"},
		"a long question, cut":           {"", ":::question\n" + long + "\n:::", strings.Repeat("a", 119) + "…"},
		"a heading":                      {"", "# Deploy plan\nMore.", "Deploy plan"},
		"prose after a code fence":       {"", "```go\nx := 1\n```\nThe plan.", "The plan."},
		"nothing but code":               {"", "```\ncode\n```", "Question"},
	} {
		t.Run(name, func(t *testing.T) {
			parts, err := ask.Parse(tc.markdown, opened)
			if err != nil {
				t.Fatal(err)
			}
			if got := ask.Subject(tc.explicit, parts); got != tc.want {
				t.Fatalf("subject = %q, want %q", got, tc.want)
			}
		})
	}
}

func TestReplyRendersEachAnswerForTheAgent(t *testing.T) {
	parts, err := ask.Parse(":::question\nWhich store?\n- [ ] Postgres\n- [ ] Redis\nRecommended: Postgres\n:::\n"+
		":::question-multi\nWhich platforms?\n- [ ] macOS\n- [ ] Linux, glibc only\n:::\n"+
		":::question-text\nBanner text?\n:::", opened)
	if err != nil {
		t.Fatal(err)
	}
	a := protocol.Ask{ID: "a-1", Subject: "Cache store", Parts: parts}
	for name, tc := range map[string]struct {
		answer protocol.AskAnswer
		index  int
		want   string
	}{
		"the recommended choice, in any case": {protocol.AskAnswer{Key: "q1", Picked: []string{"postgres"}}, 1, "1. Which store?\n\nAnswer: Postgres (the recommended choice)"},
		"another choice":                      {protocol.AskAnswer{Key: "q1", Picked: []string{"Redis"}}, 1, "1. Which store?\n\nAnswer: Redis"},
		"a pick with a condition": {
			protocol.AskAnswer{Key: "q1", Picked: []string{"Postgres"}, Condition: protocol.Ptr(" skip the Windows VM step ")}, 1,
			"1. Which store?\n\nAnswer: Postgres (the recommended choice)\n\nTheir condition: skip the Windows VM step",
		},
		"their own answer": {protocol.AskAnswer{Key: "q1", Picked: []string{}, Other: protocol.Ptr("SQLite")}, 1, "1. Which store?\n\nTheir own answer: SQLite"},
		"several choices and their own": {
			protocol.AskAnswer{Key: "q2", Picked: []string{"Linux, glibc only", "macOS"}, Other: protocol.Ptr("FreeBSD")}, 2,
			"2. Which platforms?\n\nAnswer: \"Linux, glibc only\", \"macOS\"\n\nTheir own answer: FreeBSD",
		},
		"a written answer, quoted": {protocol.AskAnswer{Key: "q3", Picked: []string{}, Text: protocol.Ptr("Welcome back\nfriend")}, 3, "3. Banner text?\n\n> Welcome back\n> friend"},
		"an unanswered question":   {protocol.AskAnswer{Key: "q1", Picked: []string{"Redis"}}, 3, "3. Banner text?\n\nUnanswered."},
	} {
		t.Run(name, func(t *testing.T) {
			text, err := ask.Reply(a, "", []protocol.AskAnswer{tc.answer}, "", nil, nil, nil)
			if err != nil {
				t.Fatal(err)
			}
			answers, _, _ := strings.Cut(text, "\n\n---\n\n")
			if got := strings.Split(answers, "\n\n## ")[tc.index]; got != tc.want {
				t.Fatalf("entry %d:\n%s\nwant:\n%s", tc.index, got, tc.want)
			}
		})
	}
}

func TestReplyOpensWithTheAskAndEndsWithTheReminder(t *testing.T) {
	for name, tc := range map[string]struct {
		parts   []protocol.AskPart
		answers []protocol.AskAnswer
		note    string
		want    string
	}{
		"answers and a note": {
			[]protocol.AskPart{{Question: &protocol.AskQuestion{Key: "q1", Kind: protocol.AskQuestionKindText, Prompt: "Why?", Choices: []protocol.AskChoice{}}}},
			[]protocol.AskAnswer{{Key: "q1", Picked: []string{}, Text: protocol.Ptr("Because.")}},
			"Ship it.\nToday.",
			"🙋 The user answered the ask \"Heads up\" (a-2).\n\n## 1. Why?\n\n> Because.\n\nThey added:\n\n> Ship it.\n> Today.\n\n---\n\nThey have likely moved on and will not read what you write back here. If the user asks you something in their answer, reply with a new ask that follows this one: the ask tool with `re` set to a-2, or `attn ask --re a-2`. If you still need them, ask again.",
		},
		"answers without a note": {
			[]protocol.AskPart{{Question: &protocol.AskQuestion{Key: "q1", Kind: protocol.AskQuestionKindText, Prompt: "Why?", Choices: []protocol.AskChoice{}}}},
			[]protocol.AskAnswer{{Key: "q1", Picked: []string{}, Text: protocol.Ptr("Because.")}},
			"",
			"🙋 The user answered the ask \"Heads up\" (a-2).\n\n## 1. Why?\n\n> Because.\n\n---\n\nThey have likely moved on and will not read what you write back here. If the user asks you something in their answer, reply with a new ask that follows this one: the ask tool with `re` set to a-2, or `attn ask --re a-2`. If you still need them, ask again.",
		},
		"only a note": {
			[]protocol.AskPart{{Markdown: protocol.Ptr("FYI")}},
			nil,
			"Ship it.\nToday.",
			"🙋 The user answered the ask \"Heads up\" (a-2).\n\nThey added:\n\n> Ship it.\n> Today.\n\n---\n\nThey have likely moved on and will not read what you write back here. If the user asks you something in their answer, reply with a new ask that follows this one: the ask tool with `re` set to a-2, or `attn ask --re a-2`. If you still need them, ask again.",
		},
	} {
		t.Run(name, func(t *testing.T) {
			text, err := ask.Reply(protocol.Ask{ID: "a-2", Subject: "Heads up", Parts: tc.parts}, "", tc.answers, tc.note, nil, nil, nil)
			if err != nil {
				t.Fatal(err)
			}
			if text != tc.want {
				t.Fatalf("reply:\n%s\nwant:\n%s", text, tc.want)
			}
		})
	}
}

func TestReplyRefusesAnswersTheAskCannotHold(t *testing.T) {
	parts, err := ask.Parse(":::question\nWhich?\n- [ ] A\n- [ ] B\n:::\n:::question-text\nWhy?\n:::\n:::question-file\nA screenshot?\n:::", opened)
	if err != nil {
		t.Fatal(err)
	}
	a := protocol.Ask{ID: "ask-1", Subject: "s", Parts: parts}
	for name, tc := range map[string]struct {
		answers []protocol.AskAnswer
		note    string
		want    string
	}{
		"nothing":                  {nil, " ", "answer at least one question, write a note or attach a file"},
		"unknown key":              {[]protocol.AskAnswer{{Key: "q9", Picked: []string{}}}, "", `the ask has no question "q9"`},
		"unknown choice":           {[]protocol.AskAnswer{{Key: "q1", Picked: []string{"C"}}}, "", `question q1 has no choice "C"`},
		"two for one":              {[]protocol.AskAnswer{{Key: "q1", Picked: []string{"A"}, Other: protocol.Ptr("C")}}, "", "question q1 takes one choice"},
		"pick for text":            {[]protocol.AskAnswer{{Key: "q2", Picked: []string{"A"}}}, "", `question q2 has no choice "A"`},
		"condition without a pick": {[]protocol.AskAnswer{{Key: "q1", Picked: []string{}, Other: protocol.Ptr("C"), Condition: protocol.Ptr("only today")}}, "", "question q1 takes a condition only on a pick"},
		"condition on text":        {[]protocol.AskAnswer{{Key: "q2", Picked: []string{}, Text: protocol.Ptr("x"), Condition: protocol.Ptr("only today")}}, "", "question q2 takes a condition only on a pick"},
		"text for one":             {[]protocol.AskAnswer{{Key: "q1", Picked: []string{}, Text: protocol.Ptr("x")}}, "", "question q1 takes a choice"},
		"files for one":            {[]protocol.AskAnswer{{Key: "q1", Picked: []string{"A"}, Attachments: []string{"f-1"}}}, "", "question q1 takes no files"},
		"files for text":           {[]protocol.AskAnswer{{Key: "q2", Picked: []string{}, Text: protocol.Ptr("x"), Attachments: []string{"f-1"}}}, "", "question q2 takes no files"},
		"text for file":            {[]protocol.AskAnswer{{Key: "q3", Picked: []string{}, Text: protocol.Ptr("x")}}, "", "question q3 takes files"},
	} {
		t.Run(name, func(t *testing.T) {
			_, err := ask.Reply(a, "", tc.answers, tc.note, nil, nil, nil)
			if err == nil || err.Error() != tc.want {
				t.Fatalf("err = %v, want %q", err, tc.want)
			}
		})
	}
}

func TestParseConditionalAndNumericQuestions(t *testing.T) {
	for name, tc := range map[string]struct {
		markdown string
		want     string
	}{
		"explicit keys and positional fallback": {
			":::question mode\nWhich mode?\n- [ ] Simple\n- [ ] Custom\n:::\n:::question\nAny notes?\n:::\n:::question-int workers\nHow many workers?\nMin: 1\nMax: 16\nRecommended: 4\n:::",
			`[{"question":{"choices":[{"label":"Simple"},{"label":"Custom"}],"key":"mode","kind":"one","prompt":"Which mode?"}},{"question":{"choices":[],"key":"q2","kind":"text","prompt":"Any notes?"}},{"question":{"choices":[],"key":"workers","kind":"number","number":{"integer":true,"max":16,"min":1},"prompt":"How many workers?","recommended":"4"}}]`,
		},
		"decimal number with negative and zero bounds and canonical recommended": {
			":::question-number ratio\nSampling ratio?\nMin: -0.5\nMax: 0\nRecommended: -0.250\n:::",
			`[{"question":{"choices":[],"key":"ratio","kind":"number","number":{"max":0,"min":-0.5},"prompt":"Sampling ratio?","recommended":"-0.25"}}]`,
		},
		"unbounded decimal omits empty number spec": {
			":::question-number\nThreshold?\n:::",
			`[{"question":{"choices":[],"key":"q1","kind":"number","prompt":"Threshold?"}}]`,
		},
		"when conditions canonicalize choice case and AND multiple lines": {
			":::question mode\nMode?\n- [ ] Simple\n- [ ] Custom\nDefault: Simple after 2h\n:::\n:::question-multi flags\nFlags?\n- [ ] TLS\n- [ ] Verbose\nWhen: mode = custom\n:::\n:::question-int workers\nWorkers?\nWhen: flags = tls\nWhen: flags = verbose\nWhen: mode != simple\nMin: 1\n:::",
			`[{"question":{"choices":[{"label":"Simple"},{"label":"Custom"}],"default":{"choice":"Simple","due_at":"2026-11-21T19:40:12Z"},"key":"mode","kind":"one","prompt":"Mode?"}},{"question":{"choices":[{"label":"TLS"},{"label":"Verbose"}],"key":"flags","kind":"any","prompt":"Flags?","when":[{"key":"mode","op":"eq","value":"Custom"}]}},{"question":{"choices":[],"key":"workers","kind":"number","number":{"integer":true,"min":1},"prompt":"Workers?","when":[{"key":"flags","op":"eq","value":"TLS"},{"key":"flags","op":"eq","value":"Verbose"},{"key":"mode","op":"neq","value":"Simple"}]}}]`,
		},
		"when choice value containing equals sign": {
			":::question expr\nWhich flag?\n- [ ] a=b\n- [ ] c!=d\n:::\n:::question-text note\nWhy?\nWhen: expr = a=b\n:::",
			`[{"question":{"choices":[{"label":"a=b"},{"label":"c!=d"}],"key":"expr","kind":"one","prompt":"Which flag?"}},{"question":{"choices":[],"key":"note","kind":"text","prompt":"Why?","when":[{"key":"expr","op":"eq","value":"a=b"}]}}]`,
		},
	} {
		t.Run(name, func(t *testing.T) {
			parts, err := ask.Parse(tc.markdown, opened)
			if err != nil {
				t.Fatal(err)
			}
			if got, _ := json.Marshal(parts); string(got) != tc.want {
				t.Fatalf("parts:\n%s\nwant:\n%s", got, tc.want)
			}
		})
	}
}

func TestParseRefusesMalformedConditionalAndNumericAsks(t *testing.T) {
	for name, tc := range map[string]struct {
		markdown string
		want     string
	}{
		"invalid uppercase key": {
			":::question Mode\nWhich?\n- [ ] A\n:::",
			`line 1: question key "Mode" must start with a lowercase letter and use only lowercase letters, digits, - or _`,
		},
		"invalid key with spaces": {
			":::question a b\nWhich?\n- [ ] A\n:::",
			`line 1: question key "a b" must start with a lowercase letter and use only lowercase letters, digits, - or _`,
		},
		"duplicate explicit key": {
			":::question mode\nOne?\n- [ ] A\n:::\n:::question mode\nTwo?\n- [ ] B\n:::",
			`line 5: question key "mode" is already used on line 1; give each question a unique key`,
		},
		"explicit key collides with positional q2": {
			":::question q2\nOne?\n- [ ] A\n:::\n:::question\nTwo?\n- [ ] B\n:::",
			`line 5: question key "q2" is already used on line 1; give each question a unique key`,
		},
		"positional q1 collides with explicit q1": {
			":::question\nOne?\n- [ ] A\n:::\n:::question q1\nTwo?\n- [ ] B\n:::",
			`line 5: question key "q1" is already used on line 1; give each question a unique key`,
		},
		"when using double equals suggests single equals": {
			":::question mode\nMode?\n- [ ] Custom\n:::\n:::question-text\nWhy?\nWhen: mode == Custom\n:::",
			`line 7: When: uses "=" not "=="; write "When: mode = Custom"`,
		},
		"when missing operator": {
			":::question mode\nMode?\n- [ ] Custom\n:::\n:::question-text\nWhy?\nWhen: mode Custom\n:::",
			`line 7: When: reads "When: <key> = <choice>" or "When: <key> != <choice>"`,
		},
		"when empty value": {
			":::question mode\nMode?\n- [ ] Custom\n:::\n:::question-text\nWhy?\nWhen: mode =\n:::",
			`line 7: When: needs a choice value after "=", such as "When: mode = <choice>"`,
		},
		"when self reference": {
			":::question mode\nMode?\nWhen: mode = Custom\n- [ ] Custom\n:::",
			`line 3: When: cannot reference its own question "mode"; reference an earlier choice question`,
		},
		"when forward reference names later line": {
			":::question-text\nWhy?\nWhen: mode = Custom\n:::\n:::question mode\nMode?\n- [ ] Custom\n:::",
			`line 3: When: "mode" references the question on line 5, which comes later; move this question after it or reference an earlier choice question`,
		},
		"when unknown target lists earlier choice keys": {
			":::question mode\nMode?\n- [ ] Custom\n:::\n:::question-text\nWhy?\nWhen: env = Prod\n:::",
			`line 7: When: references unknown question "env"; earlier choice questions are mode`,
		},
		"when targets text question": {
			":::question-text note\nNote?\n:::\n:::question-text\nMore?\nWhen: note = yes\n:::",
			`line 6: When: "note" targets a text question, and When: can only check a :::question or :::question-multi choice question`,
		},
		"when targets number question": {
			":::question-int workers\nWorkers?\n:::\n:::question-text\nMore?\nWhen: workers = 4\n:::",
			`line 6: When: "workers" targets a number question, and When: can only check a :::question or :::question-multi choice question`,
		},
		"when unknown choice lists valid choices": {
			":::question mode\nMode?\n- [ ] Simple\n- [ ] Custom\n:::\n:::question-text\nWhy?\nWhen: mode = Manual\n:::",
			`line 8: When: "mode" has no choice "Manual"; valid choices are "Simple", "Custom"`,
		},
		"when contradictory eq and neq": {
			":::question mode\nMode?\n- [ ] Simple\n- [ ] Custom\n:::\n:::question-text\nWhy?\nWhen: mode = Custom\nWhen: mode != custom\n:::",
			`line 9: When: mode != Custom contradicts When: mode = Custom on line 8`,
		},
		"when two distinct eq on one-choice target": {
			":::question mode\nMode?\n- [ ] Simple\n- [ ] Custom\n:::\n:::question-text\nWhy?\nWhen: mode = Simple\nWhen: mode = Custom\n:::",
			`line 9: When: mode = Custom contradicts When: mode = Simple on line 8 because "mode" only allows one choice`,
		},
		"default on conditional question refused": {
			":::question mode\nMode?\n- [ ] Simple\n- [ ] Custom\n:::\n:::question env\nEnv?\nWhen: mode = Custom\n- [ ] Staging\n- [ ] Prod\nDefault: Staging after 2h\n:::",
			`line 11: Default: cannot be used on a conditional question (with When:)`,
		},
		"int with choices refused": {
			":::question-int workers\nHow many?\n- [ ] 4\n:::",
			`line 1: :::question-int takes no choices`,
		},
		"number with choices refused": {
			":::question-number ratio\nRatio?\n- [ ] 0.5\n:::",
			`line 1: :::question-number takes no choices`,
		},
		"duplicate min refused": {
			":::question-int workers\nHow many?\nMin: 1\nMin: 2\n:::",
			`line 4: a question takes one Min: line`,
		},
		"duplicate max refused": {
			":::question-int workers\nHow many?\nMax: 8\nMax: 16\n:::",
			`line 4: a question takes one Max: line`,
		},
		"min on non-numeric refused": {
			":::question-text\nWhy?\nMin: 1\n:::",
			`line 3: Min: goes in a :::question-int or :::question-number block`,
		},
		"fractional min on int refused": {
			":::question-int workers\nHow many?\nMin: 1.5\n:::",
			`line 3: Min: expects a whole number for :::question-int, got 1.5`,
		},
		"non-finite bound refused": {
			":::question-number ratio\nRatio?\nMax: NaN\n:::",
			`line 3: Max: expects a number, got "NaN"`,
		},
		"underscore literal refused": {
			":::question-int workers\nHow many?\nMax: 1_000\n:::",
			`line 3: Max: expects a whole number, got "1_000"`,
		},
		"min greater than max refused": {
			":::question-int workers\nHow many?\nMin: 10\nMax: 5\n:::",
			`line 4: Min: (10) cannot exceed Max: (5)`,
		},
		"recommended outside bounds refused": {
			":::question-int workers\nHow many?\nMin: 1\nMax: 8\nRecommended: 12\n:::",
			`line 5: Recommended: must be between 1 and 8, got 12`,
		},
		"fractional recommended on int refused": {
			":::question-int workers\nHow many?\nRecommended: 2.5\n:::",
			`line 3: Recommended: expects a whole number, got 2.5`,
		},
	} {
		t.Run(name, func(t *testing.T) {
			_, err := ask.Parse(tc.markdown, opened)
			if err == nil || err.Error() != tc.want {
				t.Fatalf("err = %v, want %q", err, tc.want)
			}
		})
	}
}

func TestReadDegradesMalformedConditionalAndNumericDirectivesIntoContext(t *testing.T) {
	for name, tc := range map[string]struct {
		markdown string
		want     string
	}{
		"legacy prose starting with When:": {
			":::question\nDeploy window?\nBefore.\nWhen: tomorrow afternoon\nAfter.\n- [ ] Morning\n:::",
			`[{"question":{"choices":[{"label":"Morning"}],"context":"Before.\nWhen: tomorrow afternoon\nAfter.","key":"q1","kind":"one","prompt":"Deploy window?"}}]`,
		},
		"legacy When: referencing unknown question": {
			":::question\nDeploy window?\nWhen: missing = yes\n- [ ] Morning\n:::",
			`[{"question":{"choices":[{"label":"Morning"}],"context":"When: missing = yes","key":"q1","kind":"one","prompt":"Deploy window?"}}]`,
		},
		"legacy Min: and Max: on choice question": {
			":::question\nPlan?\nMin: 2GB RAM\nMax: 8GB RAM\n- [ ] Small\n:::",
			`[{"question":{"choices":[{"label":"Small"}],"context":"Min: 2GB RAM\nMax: 8GB RAM","key":"q1","kind":"one","prompt":"Plan?"}}]`,
		},
		"default on conditional question degrades to context": {
			":::question mode\nMode?\n- [ ] Custom\n:::\n:::question env\nEnv?\nWhen: mode = Custom\n- [ ] Prod\nDefault: Prod after 2h\n:::",
			`[{"question":{"choices":[{"label":"Custom"}],"key":"mode","kind":"one","prompt":"Mode?"}},{"question":{"choices":[{"label":"Prod"}],"context":"Default: Prod after 2h","key":"env","kind":"one","prompt":"Env?","when":[{"key":"mode","op":"eq","value":"Custom"}]}}]`,
		},
	} {
		t.Run(name, func(t *testing.T) {
			if _, err := ask.Parse(tc.markdown, opened); err == nil {
				t.Fatal("Parse unexpectedly accepted malformed ask")
			}
			parts, err := ask.Read(tc.markdown, opened)
			if err != nil {
				t.Fatalf("Read: %v", err)
			}
			if got, _ := json.Marshal(parts); string(got) != tc.want {
				t.Fatalf("Read:\n%s\nwant:\n%s", got, tc.want)
			}
		})
	}
}

func TestReplyAndAnsweredEvaluateConditionsAndValidateNumbers(t *testing.T) {
	markdown := `:::question mode
Which mode?
- [ ] Simple
- [ ] Custom
:::

:::question env
Which environment?
When: mode = Custom
- [ ] Staging
- [ ] Prod
:::

:::question-int workers
How many workers?
When: env != Staging
Min: 1
Max: 16
:::

:::question-number timeout
Timeout seconds?
When: mode != Simple
Min: 0.5
Max: 30
:::

:::question-text notes
Any notes?
:::
`
	parts, err := ask.Parse(markdown, opened)
	if err != nil {
		t.Fatal(err)
	}
	a := protocol.Ask{ID: "a-cond", Subject: "Rollout", Parts: parts}

	t.Run("inactive questions are omitted and visible questions renumbered sequentially", func(t *testing.T) {
		answers := []protocol.AskAnswer{
			{Key: "mode", Picked: []string{"Simple"}},
			{Key: "notes", Picked: []string{}, Text: protocol.Ptr("All good")},
		}
		reply, err := ask.Reply(a, "", answers, "", nil, nil, nil)
		if err != nil {
			t.Fatal(err)
		}
		for _, want := range []string{"## 1. Which mode?\n\nAnswer: Simple", "## 2. Any notes?\n\n> All good"} {
			if !strings.Contains(reply, want) {
				t.Errorf("reply missing %q:\n%s", want, reply)
			}
		}
		for _, unwanted := range []string{"Which environment?", "How many workers?", "Timeout seconds?", "Unanswered."} {
			if strings.Contains(reply, unwanted) {
				t.Errorf("reply unexpectedly contains %q:\n%s", unwanted, reply)
			}
		}
		aWithReply := a
		aWithReply.Reply = &protocol.AskReply{Answers: answers}
		answered, err := ask.Answered(aWithReply)
		if err != nil {
			t.Fatal(err)
		}
		if answered != "**1. Which mode?**\n\nAnswer: Simple\n\n**2. Any notes?**\n\n> All good" {
			t.Fatalf("Answered:\n%s", answered)
		}
	})

	t.Run("active chain formats numeric answers cleanly and Other satisfies neq but not eq", func(t *testing.T) {
		answers := []protocol.AskAnswer{
			{Key: "mode", Picked: []string{}, Other: protocol.Ptr("Canary")},
			{Key: "timeout", Picked: []string{}, Text: protocol.Ptr(" 2.50 ")},
		}
		reply, err := ask.Reply(a, "", answers, "", nil, nil, nil)
		if err != nil {
			t.Fatal(err)
		}
		for _, want := range []string{
			"## 1. Which mode?\n\nTheir own answer: Canary",
			"## 2. Timeout seconds?\n\nAnswer: 2.5",
			"## 3. Any notes?\n\nUnanswered.",
		} {
			if !strings.Contains(reply, want) {
				t.Errorf("reply missing %q:\n%s", want, reply)
			}
		}
		for _, unwanted := range []string{"Which environment?", "How many workers?"} {
			if strings.Contains(reply, unwanted) {
				t.Errorf("reply unexpectedly contains %q:\n%s", unwanted, reply)
			}
		}
	})

	t.Run("cascading chain activates third question when earlier targets match", func(t *testing.T) {
		answers := []protocol.AskAnswer{
			{Key: "mode", Picked: []string{"Custom"}},
			{Key: "env", Picked: []string{"Prod"}},
			{Key: "workers", Picked: []string{}, Text: protocol.Ptr("08")},
			{Key: "timeout", Picked: []string{}, Text: protocol.Ptr("5")},
		}
		reply, err := ask.Reply(a, "", answers, "", nil, nil, nil)
		if err != nil {
			t.Fatal(err)
		}
		for _, want := range []string{
			"## 1. Which mode?\n\nAnswer: Custom",
			"## 2. Which environment?\n\nAnswer: Prod",
			"## 3. How many workers?\n\nAnswer: 8",
			"## 4. Timeout seconds?\n\nAnswer: 5",
		} {
			if !strings.Contains(reply, want) {
				t.Errorf("reply missing %q:\n%s", want, reply)
			}
		}
	})

	t.Run("refuses answers for inactive questions and invalid numbers", func(t *testing.T) {
		for name, tc := range map[string]struct {
			answers []protocol.AskAnswer
			want    string
		}{
			"answer for inactive question when target unanswered": {
				[]protocol.AskAnswer{{Key: "env", Picked: []string{"Prod"}}},
				"question env is not active",
			},
			"neq stays inactive when target unanswered": {
				[]protocol.AskAnswer{{Key: "timeout", Picked: []string{}, Text: protocol.Ptr("5")}},
				"question timeout is not active",
			},
			"cascaded inactive question refused": {
				[]protocol.AskAnswer{
					{Key: "mode", Picked: []string{"Simple"}},
					{Key: "workers", Picked: []string{}, Text: protocol.Ptr("4")},
				},
				"question workers is not active",
			},
			"Other does not satisfy eq": {
				[]protocol.AskAnswer{
					{Key: "mode", Picked: []string{}, Other: protocol.Ptr("Custom")},
					{Key: "env", Picked: []string{"Prod"}},
				},
				"question env is not active",
			},
			"non-numeric answer refused": {
				[]protocol.AskAnswer{
					{Key: "mode", Picked: []string{"Custom"}},
					{Key: "env", Picked: []string{"Prod"}},
					{Key: "workers", Picked: []string{}, Text: protocol.Ptr("-")},
				},
				`question workers expects a whole number, got "-"`,
			},
			"trailing dot partial edit refused": {
				[]protocol.AskAnswer{
					{Key: "mode", Picked: []string{"Custom"}},
					{Key: "timeout", Picked: []string{}, Text: protocol.Ptr("3.")},
				},
				`question timeout expects a number, got "3."`,
			},
			"fractional answer for int refused": {
				[]protocol.AskAnswer{
					{Key: "mode", Picked: []string{"Custom"}},
					{Key: "env", Picked: []string{"Prod"}},
					{Key: "workers", Picked: []string{}, Text: protocol.Ptr("3.5")},
				},
				`question workers expects a whole number, got 3.5`,
			},
			"out of range number refused": {
				[]protocol.AskAnswer{
					{Key: "mode", Picked: []string{"Custom"}},
					{Key: "env", Picked: []string{"Prod"}},
					{Key: "workers", Picked: []string{}, Text: protocol.Ptr("20")},
				},
				`question workers must be between 1 and 16, got 20`,
			},
		} {
			t.Run(name, func(t *testing.T) {
				_, err := ask.Reply(a, "", tc.answers, "", nil, nil, nil)
				if err == nil || err.Error() != tc.want {
					t.Fatalf("err = %v, want %q", err, tc.want)
				}
			})
		}
	})
}
