package rustvalues

import (
	_ "embed"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/machinename"
	"github.com/victorarias/attn/internal/protocol"
)

// The asks and the other markdown that this repository's tests held when internal/ask was converted, and some written
// for this.
//
//go:embed testdata/asks.json
var askMarkdowns string

var askOpened = time.Date(2026, 11, 21, 17, 40, 12, 0, time.UTC)

var askMachines = []machinename.Machine{{Home: true}, {ID: "h-1", Name: "linuxbox"}, {ID: "h-2", Name: "twin"}, {ID: "h-3", Name: "Twin"}}

type sent struct {
	Ask     protocol.Ask                 `json:"ask"`
	Answers []protocol.AskAnswer         `json:"answers"`
	Note    string                       `json:"note"`
	Client  string                       `json:"client"`
	Files   []protocol.Attachment        `json:"files"`
	Seen    []protocol.AskAnswerArtifact `json:"seen"`
}

var artifactNames = map[string]string{"art-1": "Two layouts", "art-2": ""}

func askParts(markdown string) []protocol.AskPart {
	parts, err := ask.Read(markdown, askOpened)
	if err != nil {
		return []protocol.AskPart{{Markdown: &markdown}}
	}
	return parts
}

func anAsk(markdown string) protocol.Ask {
	references, _ := ask.References(markdown, askMachines, ask.Place{Host: "h-1", BaseDir: "/shop"})
	return protocol.Ask{ID: "a-1", Subject: "Cache \"store\"", Parts: askParts(markdown), BaseDir: "/shop", Host: protocol.Ptr("h-1"), References: references}
}

const manyQuestions = `Intro.

:::question mode
Which *mode*?
- [ ] Simple
- [ ] Custom — more work
Recommended: Simple
:::
:::question-multi flags
Which flags?
- [ ] TLS, always
- [ ] Verbose
When: mode = Custom
:::
:::question-int workers
How many?
When: flags != Verbose
Min: 1
Max: 16
:::
:::question-number ratio
Ratio?
When: mode != simple
:::
:::question-text notes
Any notes?
:::
:::question-file shot
A screenshot?
:::
`

func askReplies() []string {
	picked := func(key string, labels ...string) protocol.AskAnswer {
		return protocol.AskAnswer{Key: key, Picked: labels}
	}
	text := func(key, words string) protocol.AskAnswer {
		return protocol.AskAnswer{Key: key, Picked: []string{}, Text: &words}
	}
	with := func(answer protocol.AskAnswer, change func(*protocol.AskAnswer)) protocol.AskAnswer {
		change(&answer)
		return answer
	}
	other := func(words string) func(*protocol.AskAnswer) {
		return func(answer *protocol.AskAnswer) { answer.Other = &words }
	}
	condition := func(words string) func(*protocol.AskAnswer) {
		return func(answer *protocol.AskAnswer) { answer.Condition = &words }
	}
	files := func(ids ...string) func(*protocol.AskAnswer) {
		return func(answer *protocol.AskAnswer) { answer.Attachments = ids }
	}
	from := func(id string, version int) func(*protocol.AskAnswer) {
		return func(answer *protocol.AskAnswer) {
			answer.Artifact = &protocol.AskAnswerArtifact{ArtifactID: id, Version: version}
		}
	}
	shot := protocol.Attachment{ID: "f-1", Name: "shot \"one\".png", MediaType: "image/png", Bytes: 2048}
	log := protocol.Attachment{ID: "f-2", Name: "log.txt", MediaType: "text/plain", Bytes: 7}
	custom := picked("mode", "custom")

	questions := []sent{
		{},
		{Note: " \n"},
		{Note: "Ship it.\n\nToday. "},
		{Note: "Ship it.", Client: "Claude \"Duet\""},
		{Answers: []protocol.AskAnswer{picked("mode", "Simple")}, Client: "Dots"},
		{Files: []protocol.Attachment{shot, log}},
		{Answers: []protocol.AskAnswer{text("notes", strings.Repeat("å", 9000))}},
		{Seen: []protocol.AskAnswerArtifact{{ArtifactID: "art-1", Version: 3}, {ArtifactID: "art-2", Version: 1}, {ArtifactID: "art-9", Version: 2}}, Note: "n"},
		{Seen: []protocol.AskAnswerArtifact{{ArtifactID: "art-1"}}, Note: "n"},
		{Seen: []protocol.AskAnswerArtifact{{ArtifactID: " ", Version: 1}}},
	}
	for _, answers := range [][]protocol.AskAnswer{
		{picked("mode", "simple")},
		{picked("mode", "Simple"), text("notes", " All good \n\nyes ")},
		{with(picked("mode", "Simple"), condition(" only today "))},
		{with(picked("mode"), condition("only today"))},
		{with(picked("mode"), other("Canary")), text("ratio", " 2.50 ")},
		{with(picked("mode", "Simple"), other("Canary"))},
		{picked("mode", "Simple", "Custom")},
		{picked("mode", "Nope")},
		{text("mode", "x")},
		{with(picked("mode", "Custom"), files("f-1"))},
		{with(picked("mode", "Custom"), from("art-1", 2))},
		{with(picked("mode", "Custom"), from("art-7", 2))},
		{with(picked("mode", "Custom"), from("art-1", 0))},
		{with(picked("mode"), other(" "))},
		{custom, picked("flags", "verbose", "tls, always")},
		{custom, with(picked("flags", "TLS, always"), other("mTLS")), text("workers", "08")},
		{custom, picked("flags", "Verbose"), text("workers", "8")},
		{custom, picked("flags", "TLS, always"), text("workers", "3.5")},
		{custom, picked("flags", "TLS, always"), text("workers", "17")},
		{custom, picked("flags", "TLS, always"), text("workers", "-")},
		{custom, picked("flags", "TLS, always"), picked("workers", "1")},
		{custom, picked("flags", "TLS, always"), with(picked("workers"), other("4"))},
		{custom, text("flags", "x")},
		{custom, text("ratio", "3.")},
		{custom, text("ratio", "1e3")},
		{custom, text("ratio", "265849078712861.12")},
		{custom, text("ratio", "-0.250")},
		{picked("flags", "Verbose")},
		{picked("mode", "Simple"), picked("flags")},
		{picked("mode", "Simple"), text("workers", "4")},
		{picked("notes", "x")},
		{with(picked("notes"), other("x"))},
		{with(text("notes", "x"), files("f-1"))},
		{with(text("notes", "x"), condition("y"))},
		{with(picked("shot"), files("f-1"))},
		{with(picked("shot"), files("f-1", "f-9"))},
		{with(text("shot", "x"), files("f-1"))},
		{with(picked("shot"), files())},
		{text("notes", "x"), text("notes", "y")},
		{text("no \"such\"", "x")},
	} {
		questions = append(questions, sent{Answers: answers}, sent{Answers: answers, Note: "Also\n  this", Files: []protocol.Attachment{shot, log}})
	}
	run := func(state protocol.AskCommandRunState, code, ms *int, why string) protocol.AskCommandRun {
		return protocol.AskCommandRun{Run: 1, Machine: "linuxbox", State: state, ExitCode: code, DurationMs: ms, Why: protocol.Ptr(why)}
	}
	var all []string
	for _, question := range questions {
		question.Ask = anAsk(manyQuestions)
		all = append(all, inJSON(question))
	}
	ran := sent{Ask: anAsk(manyQuestions), Note: "Ran it."}
	ran.Ask.Commands = []protocol.AskCommand{
		{Index: 1},
		{Index: 2, Runs: []protocol.AskCommandRun{
			run(protocol.AskCommandRunStateEnded, protocol.Ptr(0), protocol.Ptr(1250), ""),
			run(protocol.AskCommandRunStateEnded, nil, nil, ""),
			run(protocol.AskCommandRunStateRefused, nil, nil, "it moved"),
			run(protocol.AskCommandRunStateRunning, nil, nil, ""),
			run("lost", nil, nil, "the shell closed"),
		}},
	}
	repeated := sent{Ask: anAsk(":::question a\nOne?\n- [ ] A\n:::\n:::question-text a\nTwo?\n:::"), Answers: []protocol.AskAnswer{text("a", "x")}}
	return append(all, inJSON(ran), inJSON(repeated))
}

func askAsks(askGo func(string, func(string) string, ...string)) {
	markdowns := read[[]string](askMarkdowns)
	many := make([]string, 13)
	for i := range many {
		many[i] = ":::question-text\nWhy?\n:::"
	}
	markdowns = append(markdowns,
		strings.Join(many, "\n"), strings.Join(many[:12], "\n"),
		":::question\n"+strings.Repeat("å", 130)+"\n:::", strings.Repeat("ab ", 60), manyQuestions,
		":::question a\nOne?\n:::\n:::question a\nTwo?\n:::\n:::question A\nThree?\n:::",
		":::question ![x](x.png)\n:::", ":::question\n![x](x.png)\n:::", ":::question\nW?\n- [ ] ![x](x.png)\n:::",
		":::question\nW?\n- [ ] *A* — ![x](x.png)\n:::", ":::question\nW?\n![x](x.png)\n- [ ] A\n:::",
		":::question\nW?\nDefault: A after 100000h\n- [ ] A\n:::")

	askGo("ask parse", func(markdown string) string {
		parts, err := ask.Parse(markdown, askOpened)
		return or(inJSON(parts), err)
	}, append(markdowns, strings.Repeat("a", ask.MaxMarkdownBytes+1))...)
	askGo("ask read", func(markdown string) string {
		parts, err := ask.Read(markdown, askOpened)
		return or(inJSON(parts), err)
	}, markdowns...)
	askGo("ask subject", func(markdown string) string {
		return ask.Subject("", askParts(markdown))
	}, markdowns...)
	askGo("ask given subject", func(subject string) string {
		return ask.Subject(subject, nil)
	}, "", " \n", "One\nTwo", "\n  One  \n", strings.Repeat("å", 121), strings.Repeat("a", 118)+" bcd")
	askGo("ask plain", ask.Plain, markdowns...)
	askGo("ask plain paragraphs", func(markdown string) string {
		paragraphs, onlyWords := ask.PlainParagraphs(markdown)
		return fmt.Sprintf("%t %s", onlyWords, inJSON(append([]string{}, paragraphs...)))
	}, markdowns...)
	askGo("ask link targets", func(markdown string) string {
		return inJSON(append([]string{}, ask.LinkTargets(markdown)...))
	}, markdowns...)
	askGo("ask image paths", func(markdown string) string {
		return inJSON(append([]string{}, ask.ImagePaths(askParts(markdown), "/work/here")...))
	}, markdowns...)
	askGo("ask shown images", func(markdown string) string {
		paths, err := ask.ShownImages("Subject", askParts(markdown), "/work/here")
		if err != nil {
			return told(err)
		}
		return inJSON(append([]string{}, paths...))
	}, markdowns...)
	askGo("ask shown in the subject", func(subject string) string {
		_, err := ask.ShownImages(subject, nil, "")
		return told(err)
	}, "![x](x.png)", "<img src='a\"b'>")
	askGo("ask references", func(markdown string) string {
		found, err := ask.References(markdown, askMachines, ask.Place{Host: "h-1", BaseDir: "/shop"})
		return fmt.Sprintf("%s %s", inJSON(append([]protocol.AskReference{}, found...)), or("", err))
	}, markdowns...)
	askGo("ask references without a folder", func(markdown string) string {
		found, err := ask.References(markdown, askMachines, ask.Place{})
		return fmt.Sprintf("%s %s", inJSON(append([]protocol.AskReference{}, found...)), or("", err))
	}, markdowns...)
	askGo("ask commands", func(markdown string) string {
		var lines []string
		for _, c := range ask.Commands(anAsk(markdown)) {
			lines = append(lines, fmt.Sprintf("%d %q %q %q %q %t %q", c.Index, c.Text, c.Host, c.Folder, c.Shell, c.Tail, c.File))
		}
		return strings.Join(lines, "\n")
	}, markdowns...)
	askGo("ask image type", func(path string) string {
		kind, _ := ask.ImageType(path)
		return kind
	}, "a.png", "a.PNG", "a.png/", "a.png//", "a/b.jpeg", ".gif", "a.svg", "png", "", "/", "a.TİFF", "a.webp ")

	replied := func(reply func(protocol.Ask, string, []protocol.AskAnswer, string, []protocol.Attachment, []protocol.AskAnswerArtifact, map[string]string) (string, error)) func(string) string {
		return func(question string) string {
			s := read[sent](question)
			return or(reply(s.Ask, s.Client, s.Answers, s.Note, s.Files, s.Seen, artifactNames))
		}
	}
	askGo("ask reply", replied(ask.Reply), askReplies()...)
	askGo("ask reply to bot", replied(ask.ReplyToBot), askReplies()...)
	askGo("ask outcome", func(question string) string {
		s := read[sent](question)
		s.Ask.Reply = &protocol.AskReply{Answers: s.Answers, Note: &s.Note, Attachments: s.Files, Dismissed: protocol.Ptr(len(s.Seen) == 1)}
		return or(ask.Outcome(s.Ask))
	}, askReplies()...)
	askGo("ask awaits", func(markdown string) string {
		return fmt.Sprint(ask.AwaitsAnswer(askParts(markdown)))
	}, "x", ":::question\nWhy?\n:::")
	followUps := []string{"", " \n", " And *this*?\nToday. ", strings.Repeat("a", ask.MaxAnswerBytes)}
	askGo("ask follow up", func(text string) string {
		return or(ask.FollowUp(protocol.Ask{ID: "a-2", Subject: "Heads \"up\""}, text))
	}, followUps...)
	askGo("ask follow up to bot", func(text string) string {
		return or(ask.FollowUpToBot("The *plan*", text))
	}, followUps...)
	askGo("ask run duration", func(ms string) string {
		n, _ := strconv.Atoi(ms)
		return ask.RunDuration(n)
	}, "0", "49", "50", "51", "150", "250", "1250", "1350", "59949", "59950", "59999", "60000", "60499", "60500", "3600000", "3725000", "-1", "-2500", "90061500")
	askGo("ask run status", func(code string) string {
		if n, err := strconv.Atoi(code); err == nil {
			return ask.RunStatus(&n)
		}
		return ask.RunStatus(nil)
	}, "0", "-1", "137", "")
}
