package rustvalues

import (
	"context"
	"encoding/json"
	"fmt"
	"math/rand/v2"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"

	"golang.org/x/tools/txtar"

	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/review"
)

type reviewScene struct {
	Base  map[string]string `json:"base,omitempty"`
	Steps []reviewStep      `json:"steps"`
}

type reviewStep struct {
	Do       string            `json:"do"`
	Document *string           `json:"document,omitempty"`
	Files    map[string]string `json:"files,omitempty"`
	Path     string            `json:"path,omitempty"`
	Text     string            `json:"text,omitempty"`
	From     int               `json:"from,omitempty"`
	To       int               `json:"to,omitempty"`
	Stale    bool              `json:"stale,omitempty"`
}

func askReview(t *testing.T, ask func(string, func(string) string, ...string)) {
	ask("review refs", func(document string) string {
		return review.HeadRef(document) + " " + review.SentRef(document)
	}, "/a/review.md", "", "/é")
	ask("review texts", func(text string) string {
		repository, ok := review.Repository(text)
		return fmt.Sprintf("%v %q %v %q", review.IsReview(text), repository, ok, review.StopFiles(text))
	}, reviewTexts...)
	ask("review scenes", func(question string) string {
		var scene reviewScene
		if err := json.Unmarshal([]byte(question), &scene); err != nil {
			t.Fatal(err)
		}
		return actReview(t, scene)
	}, reviewScenes(t)...)
}

var reviewTexts = []string{
	"", "---", "---\n---", "---\nattn: review\n---\n", "---\nattn: review\n", " --- \n attn :  review \n---\n### a:1", "---\nattn: review\nattn: other\n---",
	"---\nattn: review\nrepository: /r\n---\n### a.go:1-2\n### a.go:3\n### b/c.go:9 – 2\n### ../x:1\n### /x:1\n### ./y:1\n### z\n### :1\n### a b:1\n",
	"---\nattn: review\nrepository: r\n---\n### a.go:1-2\n", "---\nrepository: /r/../s/\n---\n### `a.go:1`\n```\n### b.go:1\n```\n~~~~ x\n### c.go:1\n~~~\n~~~~~\n### d.go:1\n",
	"---\r\nattn: review\r\nrepository: /r\r\n---\r\n### a.go:1\r\n", "\xc2\xa0---\nattn:\xc2\xa0review\xe2\x80\x83\n---\n", "---\nattn: review: x\n---\n",
}

func reviewScenes(t *testing.T) []string {
	var scenes []string
	add := func(scene reviewScene) {
		written, err := json.Marshal(scene)
		if err != nil {
			t.Fatal(err)
		}
		scenes = append(scenes, string(written))
	}
	corpus, err := filepath.Glob("../review/testdata/corpus/*.txtar")
	if err != nil || len(corpus) == 0 {
		t.Fatalf("no corpus cases: %v", err)
	}
	var documents []string
	for _, path := range corpus {
		archive, err := txtar.ParseFile(path)
		if err != nil {
			t.Fatal(err)
		}
		scene, document := reviewCorpusScene(archive)
		documents = append(documents, document)
		add(scene)
	}
	add(reviewFileScene())
	add(reviewStartScene())
	add(reviewSearchScene())
	add(reviewEditScene())
	random := rand.New(rand.NewPCG(1, 2))
	for range 4 {
		add(reviewDiffScene(random, 12))
	}
	add(reviewGrammarScene(random, append(documents, reviewGrammar...), 0))
	return scenes
}

func reviewCorpusScene(archive *txtar.Archive) (reviewScene, string) {
	base, head, now := map[string]string{}, map[string]string{}, map[string]string{}
	document, options := "", ""
	for _, file := range archive.Files {
		folder, name, _ := strings.Cut(file.Name, "/")
		switch {
		case file.Name == "review.md":
			document = string(file.Data)
		case file.Name == "options":
			options = string(file.Data)
		case file.Name == "now-deleted":
			for _, path := range strings.Fields(string(file.Data)) {
				now[path] = "gone:"
			}
		case folder == "base":
			base[name] = string(file.Data)
		case folder == "head":
			head[name] = string(file.Data)
		case folder == "now":
			now[name] = string(file.Data)
		}
	}
	if len(head) > 0 {
		for path := range base {
			if _, kept := head[path]; !kept {
				head[path] = "gone:"
			}
		}
	}
	start := reviewStep{Do: "start", Document: &document, Text: "HEAD"}
	if strings.Contains(options, "tour") {
		start.Text = ""
	}
	steps := []reviewStep{{Do: "write", Files: head}, start}
	if strings.Contains(options, "commit after head") {
		steps = append(steps, reviewStep{Do: "commit"})
	}
	return reviewScene{Base: base, Steps: append(steps, reviewStep{Do: "write", Files: now}, reviewStep{Do: "resolve"})}, document
}

func doc(text string) *string { return &text }

func reviewHeader(more string) string {
	return "---\nattn: review\nrepository: <repository>\nbase: <base>\nhead: <head>\n" + more + "---\n"
}

func reviewFileScene() reviewScene {
	steps := []reviewStep{
		{Do: "write", Files: map[string]string{
			"kept.go": "one\nTWO\nthree\nfour\n", "gone-at-head": "gone:", "renamed.go": "gone:", "new-name.go": "a\nb\nc\nd\ne\nf\ng\nh\nI\nj\n",
			"added.go": "new\n", "latin.c": "latin:café\nnaïve\nplain\n", "emptied": "", "script": "exe:#!/bin/sh\n", "to-link": "link:kept.go",
		}},
		{Do: "start", Text: "HEAD"},
		{Do: "write", Files: map[string]string{
			"kept.go": "zero\none\nTWO\nfour\n", "gone-now": "gone:", "latin.c": "latin:cafè\nnaïve\nplain\n", "gone-at-head": "back\n",
			"later.go": "later\n", "binary-now": "a\x00b", "folder/in/it": "x\n", "large": "lines:9000000", "wide": "lines:7000000", "was-file/now": "in a folder\n",
			"outside-link": "link:/nowhere", "crlf": "a\r\nb\r\n", "no-end": "a\nb",
		}},
	}
	paths := []string{"kept.go", "gone-at-head", "gone-now", "renamed.go", "new-name.go", "added.go", "latin.c", "emptied", "script", "to-link", "later.go", "binary-now",
		"binary", "folder", "folder/in", "large", "wide", "was-file", "was-file/now", "kept.go/x", "outside-link", "crlf", "no-end", "nowhere", "", ".", "..", "../x", "/etc/x", "./kept.go", "folder/../kept.go", "a:b", ".git/HEAD"}
	documents := []*string{nil, doc(strings.Replace(reviewHeader(""), "base: <base>\n", "", 1)), doc("---\nrepository: <repository>\n---\n")}
	for _, document := range documents {
		for _, path := range paths {
			steps = append(steps, reviewStep{Do: "file", Document: document, Path: path})
		}
	}
	for _, header := range []string{"", "---\nrepository: r\n---\n", "---\nrepository: <repository>\nhead: nope\n---\n", "---\nrepository: <repository>\nbase: <base>\n---\n",
		"---\nrepository: <repository>\nhead: <head>\nbase: nope\n---\n", "---\nrepository: <repository>\nhead:\nbase:\n---\n"} {
		steps = append(steps, reviewStep{Do: "file", Document: doc(header), Path: "kept.go"})
	}
	for _, path := range []string{"kept.go", "latin.c", "emptied", "large", "wide", "binary", "folder", "nowhere", "kept.go/x"} {
		steps = append(steps, reviewStep{Do: "outside", Path: path})
	}
	stops := ""
	for _, path := range paths {
		if path != "" {
			stops += "### " + path + ":1-2\n- L1: here\n- L2-3!: there\n  and more\n"
		}
	}
	for _, header := range []string{*documents[1], *documents[2], reviewHeader("")} {
		steps = append(steps, reviewStep{Do: "resolve", Document: doc(header + stops)})
	}
	steps = append(steps, reviewStep{Do: "resolve", Document: doc(reviewHeader("") + "### latin.c:1\n### kept.go:3\n### kept.go:2-4\n### gone-now:1-9\n### gone-now:7-9\n### crlf:1\n## not Shown\n- kept.go: x\n- folder/: y\n- `was-file`\n- unchanged: z\n- nope: \n-none\n* a: b\n")})
	for _, header := range []string{"attn: review\n", "attn: other\nframe: x\nrepository: r\n", "repository: <repository>\n", "repository: <repository>\nhead: nope\n", "repository: /nowhere\nhead: <head>\n",
		"repository: <repository>\nhead: <head>\nbase: nope\nframe: walkthrough\n", "repository: <repository>\nhead: <head>\nbase:\nframe: map\n", "repository: <repository>\nhead: HEAD\nbase: HEAD\nframe:\n",
		"repository: <repository>\nhead: --all\n", "repository: <repository>\nhead:\n"} {
		steps = append(steps, reviewStep{Do: "resolve", Document: doc("---\n" + header + "---\n### kept.go:1\n")})
	}
	return reviewScene{Base: map[string]string{
		"kept.go": "one\ntwo\nthree\nfour\n", "gone-at-head": "x\ny\n", "gone-now": "p\nq\nr\n", "renamed.go": "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n",
		"latin.c": "latin:café\nnaïve\nold\n", "emptied": "full\n", "binary": "x\x00y", "was-file": "file\n", "unchanged": "same\n", "a:b": "colon\n",
	}, Steps: steps}
}

func reviewStartScene() reviewScene {
	steps := []reviewStep{{Do: "start"}, {Do: "remove document"}, {Do: "start", Text: "nope"}, {Do: "start", Path: "relative.md"},
		{Do: "start", Path: "<outside>/" + strings.Repeat("d", 240) + ".md"}}
	for _, document := range []string{"", "\n", "text", "text\n", "text\n\n", "---\n---", "---\n---\n", "---\n---\n\n", "---\n---\nbody", "---\nno end\n", "----\n", " ---\nframe: map\n---\n",
		"---\nframe: map\nattn: x\nmine: kept: as it is\n  - and: this\nno colon\nattn: twice\nhead: \nbase: nope\nrepository: /elsewhere\n---\n# Title\r\n",
		"---\nframe:\nrepository: <repository>\nbase: nope\n---\n", "---\nrepository: <repository>\nbase: <base>\n---\nbody\n", "latin:---\ntitle: café\n---\nnaïve\n", "---\r\nframe: brief\r\n---\r\nbody\r\n"} {
		steps = append(steps, reviewStep{Do: "start", Document: doc(document)}, reviewStep{Do: "start", Document: doc(document), Text: "HEAD"})
	}
	steps = append(steps,
		reviewStep{Do: "write", Files: map[string]string{"a.go": "b\n", "many": "files:1001", "ignored/x": "x\n", ".gitignore": "ignored\n"}},
		reviewStep{Do: "sent"}, reviewStep{Do: "start"}, reviewStep{Do: "resolve"}, reviewStep{Do: "start", Document: doc("---\nrepository: <repository>\nbase: <base>\n---\n")},
		reviewStep{Do: "sent", Document: doc("")}, reviewStep{Do: "sent", Document: doc("---\nrepository: <repository>\n---\n")}, reviewStep{Do: "sent", Document: doc("---\nrepository: <repository>\nhead: nope\n---\n")})
	return reviewScene{Base: map[string]string{"a.go": "a\n"}, Steps: steps}
}

func reviewSearchScene() reviewScene {
	base := map[string]string{"common/a.go": "Sum\nsum\nsúm\n", "sum.go": "x\n", "b/SUM/c.go": "y\n", "latin.c": "latin:café sum\n", "crowded.txt": strings.Repeat("crowd\n", 25),
		"long.js": strings.Repeat("var a=1;", 300) + "needle()" + strings.Repeat("var b=2;", 300) + "\n", "İstanbul": "z\n"}
	for i := range 210 {
		base[fmt.Sprintf("common/f%03d.txt", i)] = "common\ncommon\ncommon\n"
	}
	steps := []reviewStep{{Do: "start", Text: "HEAD"}, {Do: "write", Files: map[string]string{"untracked-sum": "sum now\n", "sum.go": "gone:"}}}
	for _, query := range []string{"sum", "SUM", "", "  ", " sum ", "crowd", "common", "needle", "b/SUM", "nothing at all", "a.go", "\\", "istanbul", "-x", "é"} {
		steps = append(steps, reviewStep{Do: "search", Text: query})
	}
	return reviewScene{Base: base, Steps: append(steps, reviewStep{Do: "search", Text: "sum", Document: doc("")})}
}

func reviewEditScene() reviewScene {
	edits := func(path, text string, spans ...int) []reviewStep {
		var steps []reviewStep
		for i := 0; i < len(spans); i += 2 {
			steps = append(steps, reviewStep{Do: "edit", Path: path, Text: text, From: spans[i], To: spans[i+1]})
		}
		return steps
	}
	return reviewScene{
		Base: map[string]string{"a.go": "1\n2\n3\n4\n", "crlf": "a\r\nb\r\n", "no-end": "a\nb", "latin.c": "latin:café\nx\n", "empty": "", ".dot/file": "x\n", "link": "link:a.go", "script": "exe:a\nb\n"},
		Steps: slices.Concat([]reviewStep{{Do: "start", Text: "HEAD"}, {Do: "write", Files: map[string]string{"large": "lines:9000000", "full": "lines:8388600"}}},
			edits("a.go", "two\nand more", 2, 2, 1, 5, 4, 4, 0, 1, 3, 2, 9, 9, 6, 6), edits("a.go", "", 1, 1), edits("a.go", "x\n", 1, 2),
			edits("crlf", "x\ny", 2, 2, 1, 1), edits("no-end", "z", 2, 2, 1, 2), edits("latin.c", "y", 2, 2, 1, 1), edits("empty", "x", 1, 1), edits(".dot/file", "y", 1, 1), edits("link", "y", 1, 1), edits("script", "c", 2, 2),
			edits("large", "x", 1, 1), edits("full", strings.Repeat("y", 200), 1, 1), edits("nowhere", "x", 1, 1), edits(".git/config", "x", 1, 1), edits("sub/.git/config", "x", 1, 1), edits("../x", "x", 1, 1), edits("", "x", 1, 1),
			[]reviewStep{{Do: "edit", Path: "a.go", Text: "x", From: 1, To: 1, Stale: true}, {Do: "edit", Document: doc("text"), Path: "a.go", Text: "x", From: 1, To: 1}}),
	}
}

func reviewLines(random *rand.Rand, from []string) []string {
	lines := []string{"a", "b", "c", "d", "}", "", "x"}
	if from == nil {
		for range random.IntN(30) {
			from = append(from, lines[random.IntN(len(lines))])
		}
		return from
	}
	from = slices.Clone(from)
	for range random.IntN(9) {
		at := random.IntN(len(from) + 1)
		switch random.IntN(3) {
		case 0:
			from = slices.Insert(from, at, lines[random.IntN(len(lines))])
		case 1:
			from = slices.Delete(from, at, min(at+random.IntN(4), len(from)))
		default:
			if at < len(from) {
				from[at] = lines[random.IntN(len(lines))]
			}
		}
	}
	return from
}

func reviewDiffScene(random *rand.Rand, files int) reviewScene {
	base, head, now := map[string]string{}, map[string]string{}, map[string]string{}
	document := reviewHeader("")
	var steps []reviewStep
	for i := range files {
		name := fmt.Sprintf("f%d.go", i)
		write := func(into map[string]string, lines []string) {
			into[name] = strings.Join(lines, "\n")
			if random.IntN(8) > 0 {
				into[name] += "\n"
			}
			if random.IntN(12) == 0 {
				into[name] = "gone:"
			}
		}
		lines := reviewLines(random, nil)
		write(base, lines)
		if base[name] == "gone:" {
			delete(base, name)
		}
		write(head, reviewLines(random, lines))
		write(now, reviewLines(random, lines))
		for range 3 {
			from := random.IntN(25)
			document += fmt.Sprintf("### %s:%d-%d\n", name, from, max(0, from+random.IntN(12)-1))
			for range 3 {
				at := from + random.IntN(8)
				document += fmt.Sprintf("- L%d-%d: note\n", at, at+random.IntN(4))
			}
		}
		steps = append(steps, reviewStep{Do: "file", Path: name})
	}
	noBase := strings.Replace(document, "base: <base>\n", "", 1)
	return reviewScene{Base: base, Steps: append([]reviewStep{{Do: "write", Files: head}, {Do: "start", Text: "HEAD"}, {Do: "write", Files: now}, {Do: "resolve", Document: &document}, {Do: "resolve", Document: &noBase}}, steps...)}
}

var reviewGrammar = []string{
	"### a.go:1-3\n- L1: one\n  more\n\tmore\n   \n  after\n- L2 – 3!:  two\n- L3-2: back\n- L9: out\n- L99999999999999999999: far\n* L1: star\n- l1: small\n-L1: tight\n- **L1**: bold\n- L1 no colon\n",
	"- L1: outside\n# Title\n- L1: outside\n## Part\n### a.go:0\n### a.go:0-0\n### a.go:3-0\n### a.go:3-1\n### a.go:99999999999999999999\n### a.go:1—2\n### a.go\n### a b.go\n### a\n### `a.go:2`\n### `a.go`\n### a.go:1-\n### a.go: 1\n### a//b:1\n###a.go:1\n",
	"## Not shown\n- a.go: why: so\n- `b c`: x\n- d\n  - e: f\n- L1: note\n## NOT SHOWN \n- g:h\n### a.go:1\n- L1: n\n## Not shown\n- L1: n\n# x\n- i: j\n## Not ſhown\n- k: l\n",
	"```\n### a.go:1\n````\n### a.go:1\n~~~\n```\n### a.go:2\n~~~~\n``` mermaid  before\nsequenceDiagram\nA->>B: x\n",
	"```mermaid before after\n---\ntitle: x\n---\n\n%% c\nsequenceDiagram\n A ->> B : hi : there\n A-->>+B: x\n A-xB:y\n A--xB:y\n A-)B:\n A--)-B:z\n A->B:z\n A-->B:z\n A B->>C D: z\n -A->>B: z\n A->>B; C: z\n```\n",
	"```mermaid x\nsequenceDiagram\nparticipant A as Long name\nactor B\nparticipant A\nactor A as  Other \nparticipant  C D as E as F\nA->>G: x\nNote over A,B, H: first\nnote LEFT OF A: second\nNote right of A:third\nNote over A\nautonumber\nA->>B: y\nend\n```\n",
	"```mermaid\nsequenceDiagram\nNote over A: caption\nNote over A: again\n%% stop: a.go:1\nA->>B: x\n%% stop: a.go:1\n%% stop: a.go:2\n%%stop:nope\n%% stop: b.go:1-2\nA->>B: y\n%% stop: `a.go:2-1`\nend\n```\n### a.go:1-2\n",
	"```mermaid\nsequenceDiagram\nalt x\nNote over A: lost\nA->>B: 1\nNote over A: kept\nelse y\nelse\nA->>B: 2\nand z\nloop\nend\nopt\nA->>B: 3\nNote over A: in\nend\nNote over A: out\noption q\nend\npar\ncritical c\noption o\nA->>B: 4\n",
	"```mermaid\ngraph TD\n```\n```mermaid\n\n```\n```mermaid\n---\nsequenceDiagram\n```\n~~~mermaid after\nsequenceDiagram x\nA->>B: 1\n```\nrect\nend\nelse\n~~~\n",
	"```mermaid after\r\nsequenceDiagram\r\nA->>B: x\r\nend\r\n```\r\n### a.go:1\r\n- L1: x\r\n",
}

func reviewGrammarScene(random *rand.Rand, documents []string, mutated int) reviewScene {
	pieces := []string{"\n", "\n", " ", "  ", "-", ":", "`", "```", "~~~", "### ", "## ", "# ", "- L", "1", "2-", "!", "a.go", ".", "/", "../", "\t", "\r", "\xc2\xa0", "\xe2\x80\xa8", "–", "é", "---", "%% stop: ", "->>", "-->>", "Note over ", "as ", ",", ";", "+",
		"end", "alt ", "else", "and", "option", "par", "loop", "participant ", "actor ", "sequenceDiagram", "mermaid", "Not shown", "\x0b", "\x0c", "\x00", "0", "99999999999999999999"}
	frames := []string{"", "frame: map\n", "frame: walkthrough\n", "frame: brief\n"}
	var steps []reviewStep
	for i, document := range documents {
		if _, body, ok := strings.Cut(document, "\n---\n"); ok && strings.HasPrefix(document, "---\n") {
			document = body
		}
		documents[i] = document
		steps = append(steps, reviewStep{Do: "resolve", Document: doc(reviewHeader(frames[i%len(frames)]) + document)})
	}
	for i := range mutated {
		text := []rune(documents[random.IntN(len(documents))])
		for range 1 + random.IntN(12) {
			at := random.IntN(len(text) + 1)
			until := min(at+random.IntN(25), len(text))
			switch random.IntN(5) {
			case 0:
				text = slices.Delete(text, at, until)
			case 1:
				text = slices.Insert(text, random.IntN(len(text)+1), slices.Clone(text[at:until])...)
			default:
				text = slices.Insert(text, at, []rune(pieces[random.IntN(len(pieces))])...)
			}
		}
		steps = append(steps, reviewStep{Do: "resolve", Document: doc(reviewHeader(frames[i%len(frames)]) + string(text))})
	}
	return reviewScene{Base: map[string]string{"a.go": "a\nb\nc\nd\ne\nf\n", "b.go": "a\n"}, Steps: append([]reviewStep{{Do: "write", Files: map[string]string{"a.go": "a\nB\nc\ne\nf\ng\n"}}, {Do: "start", Text: "HEAD"}}, steps...)}
}

func actReview(t *testing.T, scene reviewScene) string {
	t.Helper()
	ctx, client := context.Background(), git.NewClient()
	outside, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	repo, document := filepath.Join(outside, "repo"), filepath.Join(outside, "review.md")
	run := func(args ...string) string {
		t.Helper()
		command := exec.Command("git", append([]string{"-C", repo}, args...)...)
		command.Env = append(os.Environ(), "GIT_AUTHOR_NAME=t", "GIT_AUTHOR_EMAIL=t@t", "GIT_COMMITTER_NAME=t", "GIT_COMMITTER_EMAIL=t@t", "GIT_CONFIG_GLOBAL=/dev/null", "GIT_CONFIG_NOSYSTEM=1")
		out, err := command.CombinedOutput()
		if err != nil {
			t.Fatalf("git %v: %v\n%s", args, err, out)
		}
		return strings.TrimSpace(string(out))
	}
	commit := func(message string) {
		run("add", "-A")
		run("commit", "-q", "--allow-empty", "-m", message)
	}
	if err := os.MkdirAll(repo, 0o755); err != nil {
		t.Fatal(err)
	}
	run("init", "-q", "-b", "main")
	writeReviewFiles(t, repo, scene.Base)
	commit("base")
	base, head := run("rev-parse", "HEAD"), ""
	names := func() []string {
		return []string{"<repository>", repo, "<base>", base, "<head>", head, "<outside>", outside}
	}
	fill := func(text string) string { return strings.NewReplacer(names()...).Replace(text) }
	mask := func(text string) string {
		pairs := names()
		for i := 0; i < len(pairs); i += 2 {
			if pairs[i+1] != "" {
				text = strings.ReplaceAll(text, pairs[i+1], pairs[i])
			}
		}
		return text
	}
	stored := func() []byte {
		text, err := os.ReadFile(document)
		if err != nil {
			t.Fatal(err)
		}
		return text
	}
	var told []string
	tell := func(answer any, err error) {
		if err != nil {
			told = append(told, mask("failed: "+err.Error()))
			return
		}
		written, err := json.Marshal(answer)
		if err != nil {
			t.Fatal(err)
		}
		if len(written) > 100_000 {
			written = fmt.Appendf(nil, "%d bytes", len(written))
		}
		told = append(told, mask(string(written)))
	}
	for _, step := range scene.Steps {
		text := ""
		if step.Document != nil {
			text = fill(*step.Document)
		} else if _, err := os.Stat(document); err == nil {
			text = string(stored())
		}
		switch step.Do {
		case "write":
			writeReviewFiles(t, repo, step.Files)
			continue
		case "commit":
			commit("later")
			continue
		case "remove document":
			if err := os.Remove(document); err != nil {
				t.Fatal(err)
			}
			continue
		case "start":
			if step.Document != nil {
				if err := os.WriteFile(document, reviewBytes(text), 0o600); err != nil {
					t.Fatal(err)
				}
			}
			at := document
			if step.Path != "" {
				at = fill(step.Path)
			}
			result, err := review.Start(ctx, client, at, repo, step.Text)
			if err == nil {
				head = result.Head
			}
			tell(result, err)
			if info, err := os.Stat(document); err == nil {
				told = append(told, mask(fmt.Sprintf("%o %q", info.Mode().Perm(), string(stored()))))
			}
		case "sent":
			tell(nil, review.MarkSent(ctx, client, document, text))
			if exec.Command("git", "-C", repo, "rev-parse", "--verify", "--quiet", review.SentRef(document)).Run() == nil {
				told = append(told, mask(run("rev-parse", review.SentRef(document))))
			}
		case "resolve":
			tell(review.Resolve(ctx, client, document, text), nil)
		case "file":
			tell(review.File(ctx, client, text, step.Path))
		case "outside":
			tell(review.OutsideFile(filepath.Join(repo, step.Path)))
		case "search":
			tell(review.Search(ctx, client, text, step.Text))
		case "edit":
			full := filepath.Join(repo, step.Path)
			hash := "stale"
			if content, err := os.ReadFile(full); err == nil && !step.Stale {
				hash = notebook.Hash(content)
			}
			tell(review.Edit(text, protocol.ReviewEditMessage{Path: step.Path, Text: step.Text, From: step.From, To: step.To, BaseHash: hash}, fsdoc.NewStore))
			if content, err := os.ReadFile(full); err == nil && len(content) < 100 && !strings.Contains(step.Path, ".git/") {
				told = append(told, fmt.Sprintf("%q", string(content)))
			}
		default:
			t.Fatalf("no step %q", step.Do)
		}
	}
	all := anyCommit.ReplaceAllString(strings.Join(told, "\n"), "<commit>")
	return gitsCount.ReplaceAllString(all, `"added":0$1,"removed":0`)
}

// How many lines git counts in a change with lines that repeat depends on its version.
var gitsCount = regexp.MustCompile(`"added":\d+(,"binary":false,"path":"f\d+\.go"),"removed":\d+`)

var anyCommit = regexp.MustCompile(`\b[0-9a-f]{40}\b`)

func reviewBytes(content string) []byte {
	latin, ok := strings.CutPrefix(content, "latin:")
	if !ok {
		return []byte(content)
	}
	var out []byte
	for _, c := range latin {
		out = append(out, byte(c))
	}
	return out
}

func writeReviewFiles(t *testing.T, root string, files map[string]string) {
	t.Helper()
	must := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	for name, content := range files {
		if content == "gone:" {
			must(os.RemoveAll(filepath.Join(root, name)))
		}
	}
	for name, content := range files {
		path := filepath.Join(root, name)
		if content == "gone:" {
			continue
		}
		if info, err := os.Lstat(filepath.Dir(path)); err == nil && !info.IsDir() {
			must(os.Remove(filepath.Dir(path)))
		}
		must(os.MkdirAll(filepath.Dir(path), 0o755))
		mode := os.FileMode(0o644)
		var count int
		switch kind, rest, _ := strings.Cut(content, ":"); kind {
		case "link":
			must(os.RemoveAll(path))
			must(os.Symlink(rest, path))
			continue
		case "exe":
			content, mode = rest, 0o755
		case "files":
			_, err := fmt.Sscan(rest, &count)
			must(err)
			must(os.MkdirAll(path, 0o755))
			for i := range count {
				must(os.WriteFile(filepath.Join(path, fmt.Sprint(i)), nil, 0o644))
			}
			continue
		case "lines":
			_, err := fmt.Sscan(rest, &count)
			must(err)
			content = strings.Repeat(strings.Repeat("x", 99)+"\n", count/100)
		}
		must(os.WriteFile(path, reviewBytes(content), mode))
	}
}
