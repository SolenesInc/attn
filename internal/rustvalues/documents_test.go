package rustvalues

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"math/rand/v2"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"golang.org/x/sys/unix"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/document"
	"github.com/victorarias/attn/internal/files"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
)

var madeUp = flag.Int("made-up", 150, "how many questions and texts to make up for each package of documents")

type questionAsked struct {
	Opener      string
	Lines       []string
	Strict      bool
	DefaultLine int
	Validate    bool
	SelfKey     string
	Earlier     []document.EarlierQuestion
	Later       map[string]int
}

func some(r *rand.Rand, most int, lines ...string) []string {
	var out []string
	for range r.IntN(most + 1) {
		out = append(out, lines[r.IntN(len(lines))])
	}
	return out
}

func madeUpQuestions(count int) []string {
	r := rand.New(rand.NewPCG(uint64(count), 3))
	numbers := []string{"5", " 3", "1.5", "-2", "1e3", "x", "", "7"}
	number := func() string { return numbers[r.IntN(len(numbers))] }
	labels := []string{"Yes", "no — it breaks", "NO", "Later -- why", "Straße", "é – x", "yes", " "}
	label := func() string { return labels[r.IntN(len(labels))] }
	keys := []string{"deploy", "tool", "note", "later", "self", "Bad", "missing", "x-1"}
	when := func() string {
		op := []string{" = ", " != ", "=", "!=", " == ", " ", "=="}[r.IntN(7)]
		return "When: " + keys[r.IntN(len(keys))] + op + label()
	}
	openers := []string{":::question", ":::question", ":::question-multi", ":::question-text", ":::question-file", ":::question-int", ":::question-number x"}
	earlier := []document.EarlierQuestion{
		{Line: 1, Question: protocol.AskQuestion{Key: "deploy", Kind: protocol.AskQuestionKindOne, Choices: []protocol.AskChoice{{Label: "Yes"}, {Label: "no"}, {Label: "Later"}}}},
		{Line: 9, Question: protocol.AskQuestion{Key: "tool", Kind: protocol.AskQuestionKindAny, Choices: []protocol.AskChoice{{Label: "Yes"}, {Label: "é"}}}},
		{Line: 12, Question: protocol.AskQuestion{Key: "note", Kind: protocol.AskQuestionKindText}},
	}
	var out []string
	for range count {
		asked := questionAsked{Opener: openers[r.IntN(len(openers))], Strict: r.IntN(2) == 0, Validate: r.IntN(4) != 0, SelfKey: "self", Later: map[string]int{"later": 30}}
		if r.IntN(4) == 0 {
			asked.DefaultLine = 4
		}
		asked.Earlier = earlier[:r.IntN(len(earlier)+1)]
		asked.Lines = some(r, 2, "", "What now?", "  Ship it? ")
		for range r.IntN(8) {
			asked.Lines = append(asked.Lines, []func() string{
				func() string { return "- [ ] " + label() },
				func() string { return "* [x]" + label() },
				func() string { return "-  [X] Third" },
				func() string { return "Recommended: " + label() },
				func() string { return "Recommended:" + number() },
				func() string {
					return "Default: " + label() + []string{" after 2h", " after 1.5d", " after x", "", " after -2h"}[r.IntN(5)]
				},
				when,
				when,
				func() string { return "Min:" + number() },
				func() string { return "Max: " + number() },
				func() string {
					return []string{"", "Some context.", "  indented", "~~~", "~~~", ":::stray", ":::"}[r.IntN(7)]
				},
			}[r.IntN(11)]())
		}
		if r.IntN(40) == 0 {
			asked.Lines = []string{"Many?"}
			for i := range document.MaxChoices + 1 {
				asked.Lines = append(asked.Lines, "- [ ] "+strconv.Itoa(i))
			}
		}
		out = append(out, jsonOf(asked))
	}
	return out
}

func madeUpBlocks(count int) []string {
	r := rand.New(rand.NewPCG(uint64(count), 4))
	var out []string
	for range count {
		lines := some(r, 12, "", "", "text", "  more  ", ":::question", ":::question-text key", ":::question", ":::", ":::", ":::", "::::", "::::box", ":::part", "~~~", "~~~~ x", "~~~", "```", "```go", "``` a`", ":::unknown")
		out = append(out, strings.Join(lines, []string{"\n", "\n", "\r\n"}[r.IntN(3)]))
	}
	return out
}

func askDocument(ask func(string, func(string) string, ...string)) {
	blocks := madeUpBlocks(*madeUp)
	ask("document.question_blocks", func(markdown string) string {
		blocks, err := document.QuestionBlocks(markdown)
		text := []string{jsonOf(blocks)}
		for _, block := range blocks {
			text = append(text, strconv.Quote(block.Text()))
		}
		return or(strings.Join(text, " "), nil) + or("", err)
	}, blocks...)
	syntaxes := func(containers bool) func(string) string {
		syntax := document.Syntax{Containers: containers, Opens: func(trimmed string) bool {
			return strings.HasPrefix(trimmed, ":::part") || strings.HasPrefix(trimmed, "::::box")
		}}
		return func(markdown string) string {
			blocks, err := syntax.Blocks(markdown)
			if err != nil {
				return jsonOf(blocks) + fmt.Sprint(err.Line, " ", int(err.Refusal), " ", err.Directive)
			}
			return jsonOf(blocks)
		}
	}
	ask("document.syntax", syntaxes(false), blocks...)
	ask("document.syntax_containers", syntaxes(true), blocks...)
	ask("document.question", func(question string) string {
		asked := read[questionAsked](question)
		answer, after, err := document.Question(document.Block{Line: 3, Opener: asked.Opener, Lines: asked.Lines}, document.QuestionRules{
			Strict: asked.Strict, EarlierDefaultLine: asked.DefaultLine, ValidateWhen: asked.Validate, SelfKey: asked.SelfKey, Earlier: asked.Earlier, LaterKeys: asked.Later,
		})
		return or(fmt.Sprintf("%s %d", jsonOf(answer), int64(after)), err)
	}, madeUpQuestions(*madeUp)...)
	numbers := []string{"", "0", "-0", "+1", "1.", ".5", "1.5e3", "1e400", "1e-400", "1e15", "999999999999999", "1e-6", "9.9e-7", "123456789012345678", "-1.25e-9", "١", "1_0", "0x10", " 7 ", "1e+21", "inf", "NaN", "1e", "--1", "0.1", "-.5E+2", "1.e2", "2.5"}
	ask("document.number", func(raw string) string {
		value, ok := document.ParseNumber(raw)
		return fmt.Sprintf("%s %v %v", document.FormatNumber(value), ok, document.IsWhole(value))
	}, numbers...)
	low, high, whole := 1.5, 1000.0, true
	for name, spec := range map[string]*protocol.AskNumberSpec{
		"none": nil, "whole": {Integer: &whole}, "min": {Min: &low}, "max": {Max: &high}, "both": {Min: &low, Max: &high, Integer: &whole},
	} {
		ask("document.answer_"+name, func(raw string) string {
			value, err := document.ValidateNumberAnswer(spec, raw)
			return or(document.FormatNumber(value), err)
		}, numbers...)
	}
	ask("document.key", func(key string) string { return strconv.FormatBool(document.ValidQuestionKey(key)) }, "", "a", "a-b_9", "9a", "A", "aB", "é", "a\n", "-a")
}

type unreadAsked struct {
	Had  int
	Kept []bot.Version
}

func madeUpUnreads(count int) []string {
	r := rand.New(rand.NewPCG(uint64(count), 5))
	var out []string
	for range count {
		asked := unreadAsked{Had: r.IntN(5)}
		number := 1 + r.IntN(2)
		for range r.IntN(5) {
			version := bot.Version{Version: number, Text: strings.Join(some(r, 4, "a", "b", "c", " ", ""), "\n"), MadeBy: []bot.Maker{bot.ByBot, bot.ByUser, bot.ByAgent, ""}[r.IntN(4)]}
			if r.IntN(3) == 0 {
				version.RestoredFrom = &number
			}
			asked.Kept = append(asked.Kept, version)
			number++
		}
		out = append(out, jsonOf(asked))
	}
	return out
}

func askBot(t *testing.T, ask func(string, func(string) string, ...string)) {
	names := []string{"", "  ", "Otter", " Night Shift! ", "b-abc123", "B-ABC123", "b-abc12", "a\nb", "ÉCLAIR İ 日本", "--", "a--b  c-", "٣ three", "İ", "😀", "x_y"}
	ask("bot.parse_name", func(raw string) string { return or(bot.ParseName(raw)) }, names...)
	ask("bot.folder_name", bot.FolderName, names...)
	bots := []bot.Bot{{ID: "b-abc123", Name: "Straße"}, {ID: "b-xyz789", Name: "OTTER"}}
	ask("bot.resolve", func(ref string) string {
		found, ok := bot.Resolve(ref, bots)
		return fmt.Sprintf("%s %v", found.ID, ok)
	}, "otter", " b-abc123 ", "B-ABC123", "strasse", "STRAßE", "", "ſtraße")
	ask("bot.first_line", func(message string) string { return fmt.Sprintf("%+v", bot.FirstLine(message)) }, "[a](attn://seed/s-1) and **[b](attn://bot/b-2)**", "  é [ x y](attn://session/s-3) z", "[a**b**](attn://seed/s-1)[c](attn://seed/s-2)", "[a](attn://seed/s-1) [b](attn://seed/s-1)", "[a](attn://seed/) [b](attn://seed) [c](attn://seed/s/1) [d](attn://file/s-1) [e](https://seed/s-1) [f](attn://seed/é)", "- [ ] [a](attn://seed/S-9)", "![pic](attn://seed/s-1) [](attn://seed/s-1)", "", "\n\n# Title\nmore", "- [ ] **do** it", "---\nx", "![](a.png)\n> quoted", "    code", "<b>x</b>", "| a |\n|---|", "    \n&amp; y")
	ask("bot.change_title", func(question string) string {
		before, after := two(question)
		return bot.ChangeTitle(bot.Description, before, after) + ", " + bot.ChangeTitle(bot.Instructions, before, after) + ", " + bot.RevertTitle(bot.Description)
	}, "|", "a|", "a|b", " |b", "a| ")
	ask("bot.unread_change", func(question string) string {
		asked := read[unreadAsked](question)
		unread, due := bot.UnreadChange(asked.Kept, asked.Had)
		if !due {
			return "nothing"
		}
		return jsonOf(unread)
	}, madeUpUnreads(*madeUp)...)
	folder := realFolder(t)
	ask("bot.reserve_folder", func(name string) string {
		first, err := bot.ReserveFolder(filepath.Join(folder, "bots"), name)
		if err != nil {
			t.Fatal(err)
		}
		second, err := bot.ReserveFolder(filepath.Join(folder, "bots"), name)
		return or(filepath.Base(first)+" "+filepath.Base(second), err)
	}, "Otter", "Night Shift")
	if err := os.WriteFile(filepath.Join(folder, "file"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	ask("bot.reserve_folder_refused", func(name string) string {
		_, err := bot.ReserveFolder(filepath.Join(folder, "file"), name)
		return strings.ReplaceAll(or("", err), folder, "$FOLDER")
	}, "Otter")
}

func madeUpNotes(count int) []string {
	r := rand.New(rand.NewPCG(uint64(count), 6))
	parts := []string{
		"type: ", "kind: ", "summary: ", "updated: ", "type:", "a: ", "? ", ": ", "- ", "-", "note", "\n", "\n", "\n", "\n", "  ", " ", "\t",
		"2026-06-13", "2026-06-13T00:00:00Z", "007", "1.10", "0x1F", "0b11", "0o17", "0b-1", "08", "1_000", "-.5e3", ".5", "+.inf", ".nan", "~", "null", "true", "yes", "on",
		"18446744073709551615", "99999999999999999999", "1e999", ".5e999", "!!str ", "!!int ", "!!float ", "!!bool ", "!!null ", "!!binary ", "!!timestamp ", "!x ", "! ", "aGk=", "aGk", "!!str 5",
		"\"q\\n\"", "'s''s'", "\"", "'", "|\n  block\n", ">-\n  folded\n  more\n", "|", ">", "&a ", "*a", "&a", "*b", "<<: ", "<<", "[", "]", "{", "}", ", ", "# comment", " # comment", "é", "日本", "\u2028", "\u0085", "\r\n", "\x00", "\xff",
		"%YAML 1.1\n", "--- ", "...", "...\n", "@", "`", "[a, b]", "{a: b}", "key: value\n", "type: note\n", "summary: S # c\n",
	}
	var out []string
	for range count {
		var fm strings.Builder
		for range r.IntN(9) {
			fm.WriteString(parts[r.IntN(len(parts))])
		}
		body := strings.Join(some(r, 6, "# Title ##", "#", "# # #", "#\tTab \t# ", "   # Three", "    # Four", "```", "~~~~", "text", "", "[a](/b.md) [c](/d.md#e)", "[[x](/y.md)", "[a](/b c.md)", "]( [z](/)", "[a](/b.md)", "# Real\r", "\xff", "# caf\xe2\x82 x", "[](/a[b c](/d)", "[e](/f"), "\n")
		note := "---\n" + fm.String() + "\n---\n" + body
		switch r.IntN(12) {
		case 0:
			note = body
		case 1:
			note = "---\r\n" + fm.String() + "\n---"
		case 2:
			note = "---\n---\n" + body
		case 3:
			note = "---\n" + fm.String() + "---\r\r\n" + body
		}
		out = append(out, strconv.QuoteToASCII(note))
	}
	return out
}

func readNote(raw []byte) string {
	doc, err := notebook.Parse(raw)
	read := map[string]any{"ok": err == nil, "body": strconv.Quote(doc.Body), "bytes": strconv.Quote(string(doc.Bytes())), "type": doc.Type(), "title": doc.Title(), "links": notebook.Links(doc.Body)}
	fields := map[string]string{}
	for key, value := range doc.Frontmatter {
		fields[key] = "(not text)"
		if text, ok := value.(string); ok {
			fields[key] = strconv.Quote(text)
		}
	}
	read["fields"] = fields
	return jsonOf(read)
}

func unquoted(question string) []byte {
	text, err := strconv.Unquote(question)
	if err != nil {
		panic(err)
	}
	return []byte(text)
}

type fileStep struct {
	Do      string
	Path    string
	Content string
	Base    string
	DotToo  bool
}

func madeUpSteps(count int) []string {
	r := rand.New(rand.NewPCG(uint64(count), 7))
	paths := []string{"", "/", ".", "a.md", " /a.md ", "sub", "sub/b.md", "sub/deep/c.attndoc", "../a.md", "sub/../a.md", ".hidden", "sub/.x/y.md", "in", "in/b.md", "out", "out/z.md", "loop", "a.md/x", "UPPER.MD", "journal", "é.md", "new/dir/n.md"}
	contents := []string{"one", "two\n", "---\ntype: note\nsummary: S\nupdated: U\n---\n# T\n[a](/a.md)", "[b](/sub/b.md#x) [a](/a.md)", `{"v":1,"blocks":[{"id":"b_1","t":"h1","c":[["A link",[["link","/a.md"]]]]}]}`, "\xff\xfe"}
	dates := []string{"2026-12-24", "2026-1-2", "x"}
	pick := func(from []string) string { return from[r.IntN(len(from))] }
	var out []string
	for range count {
		var steps []fileStep
		for range 2 + r.IntN(9) {
			step := fileStep{Do: pick([]string{"put", "put", "put", "put", "mkdir", "link in", "link out", "loop", "shut", "list", "list", "read", "write", "write", "write", "exists", "scaffold", "journal", "journal", "backlinks", "backlinks"}), Path: pick(paths), Content: strconv.QuoteToASCII(pick(contents)), Base: pick([]string{"", "", "current", "stale"}), DotToo: r.IntN(4) == 0}
			if step.Do == "journal" {
				step.Path = pick(dates)
			}
			steps = append(steps, step)
		}
		out = append(out, jsonOf(steps))
	}
	return out
}

func takeSteps(t *testing.T, question string) string {
	folder := realFolder(t)
	root := filepath.Join(folder, "root")
	outside := filepath.Join(folder, "outside")
	store, notes := fsdoc.NewStore(root+"/"), notebook.NewStore(root)
	refusing := store.WithDotPaths().Refusing(func(abs string) error {
		if strings.Contains(abs, "deep") {
			return fmt.Errorf("refused %s", abs)
		}
		return nil
	})
	if err := os.MkdirAll(outside, 0o755); err != nil {
		t.Fatal(err)
	}
	var answers []string
	for _, step := range read[[]fileStep](question) {
		at := filepath.Join(root, filepath.Clean("/"+strings.TrimSpace(step.Path)))
		content := unquoted(step.Content)
		files := store
		if step.DotToo {
			files = refusing
		}
		modified := func(rel string) string {
			info, err := os.Lstat(filepath.Join(root, rel))
			if err != nil {
				return err.Error()
			}
			return info.ModTime().UTC().Format("2006-01-02T15:04:05Z")
		}
		said := "done"
		switch step.Do {
		case "put":
			_ = os.MkdirAll(filepath.Dir(at), 0o755)
			_ = os.WriteFile(at, content, 0o600)
		case "mkdir":
			_ = os.MkdirAll(at, 0o755)
		case "link in":
			_ = os.Symlink("sub", filepath.Join(root, "in"))
		case "link out":
			_ = os.Symlink("../outside", filepath.Join(root, "out"))
		case "loop":
			_ = os.Symlink("loop", filepath.Join(root, "loop"))
		case "shut":
			if info, err := os.Lstat(at); err == nil && info.IsDir() && at != root {
				_ = os.Chmod(at, 0)
				t.Cleanup(func() { _ = os.Chmod(at, 0o755) })
			}
		case "list":
			entries, err := files.List(step.Path)
			for i, entry := range entries {
				if entry.Modified == modified(entry.Path) {
					entries[i].Modified = "right"
				}
			}
			said = or(fmt.Sprintf("%+v", entries), err)
		case "read":
			content, hash, err := files.Read(step.Path)
			said = or(fmt.Sprintf("%q %s", content, hash), err)
		case "write":
			base := step.Base
			if base == "current" {
				base = ""
				if _, hash, err := files.Read(step.Path); err == nil {
					base = hash
				}
			}
			hash, conflict, err := files.Write(step.Path, content, base)
			if conflict != nil {
				hash = "conflict " + conflict.CurrentHash
			}
			said = or(hash, err)
			if info, err := os.Stat(at); err == nil {
				said += fmt.Sprintf(" %o", info.Mode().Perm())
			}
		case "exists":
			exists, err := files.Exists(step.Path)
			said = or(strconv.FormatBool(exists), err)
		case "scaffold":
			created, err := notes.EnsureScaffold()
			said = fmt.Sprintf("%v %s", created, or("", err))
		case "journal":
			rel, hash, err := notes.AppendJournal(step.Path, string([]rune(string(content))))
			said = or(rel+" "+hash, err)
		case "backlinks":
			entries, err := notes.Backlinks(step.Path)
			for i, entry := range entries {
				if entry.Updated == modified(entry.Path) {
					entries[i].Updated = "right"
				}
			}
			said = or(fmt.Sprintf("%+v", entries), err)
		}
		answers = append(answers, step.Do+": "+strings.ReplaceAll(strconv.Quote(said), folder, "$FOLDER"))
	}
	return strings.Join(answers, "\n")
}

func askNotebook(t *testing.T, ask func(string, func(string) string, ...string)) {
	ask("notebook.document", func(note string) string { return readNote(unquoted(note)) }, madeUpNotes(*madeUp)...)
	ask("notebook.appended_journal", func(question string) string {
		existing, entry := two(question)
		written, err := notebook.AppendedJournal([]byte(existing), existing != "", "2026-12-24", entry)
		return or(strconv.Quote(string(written)), err)
	}, "|a", "| ", "x|\n a \n\n", "---\nn: 007\n---\n\n# J\n\n\n|b", "\n\n|b", "---\n---\nx|b", "---\n[\n---\nx|b")
	paths := []string{"knowledge/areas/foo.md", "/index.attndoc ", "  /index.MD", "a/./b.md", "../../etc/x.md", "k/../j/x.md", "", "/", "a.txt", "a", ".a/x.md", "k/.h.md", "a//b.md", "a.md/", "..", "K.ATTNDOC", "ſ.md", "a\u00a0", "./.md"}
	ask("notebook.clean_path", func(path string) string { return or(notebook.CleanPath(path)) }, paths...)
	ask("notebook.fsdoc_clean_path", func(path string) string { return or(fsdoc.CleanPath(path)) }, paths...)
	ask("notebook.layout", func(name string) string {
		return strings.Join([]string{notebook.DefaultRoot("/home/u/", name), notebook.FolderKey(name), notebook.CopyName(name), notebook.OutpostCopyRoot("/b", name, "k"), notebook.SeedFilesDir("/r", name), notebook.SeedFileTransfersDir(name)}, " ")
	}, "", "default", " Default ", "Dev", "/home/u/My Notes é", "/")
	ask("notebook.steps", func(question string) string { return takeSteps(t, question) }, madeUpSteps(*madeUp)...)
}

type opening struct{ How, Folder, Path string }

func madeUpOpenings() []string {
	var out []string
	names := []string{"a.txt", "empty", "bin", "cut.txt", "cut early.txt", "broken.txt", "sub/b.md", "link", "chain", "folder link", "folder link/b.md", "out", "loop", "sub", "pipe", "shut.png", "missing", "a.txt/x", "sub/../a.txt", "../root/a.txt", "/a.txt", "", ".", "data/x", "to data", "case", "b.JPG", "no/such/folder", "a\x00b"}
	for _, name := range names {
		out = append(out, jsonOf(opening{"path", "", "$FOLDER/root/" + name}), jsonOf(opening{"inside", "$FOLDER/root", name}), jsonOf(opening{"held", "", "$FOLDER/root/" + name}))
	}
	return append(out, jsonOf(opening{"path", "", "a.txt"}), jsonOf(opening{"path", "", "~x"}), jsonOf(opening{"inside", "$FOLDER/none", "a.txt"}), jsonOf(opening{"inside", "$FOLDER/root", "sub/b.md"}))
}

func realFolder(t *testing.T) string {
	folder, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	return folder
}

func treeOfFiles(t *testing.T) string {
	folder := realFolder(t)
	root := filepath.Join(folder, "root")
	at := time.Unix(1766000000, 123456789)
	for name, content := range map[string]string{"a.txt": "hello", "empty": "", "bin": "a\x00b", "cut.txt": strings.Repeat("a", 8191) + "é", "cut early.txt": strings.Repeat("a", 8190) + "\xe2\x82", "broken.txt": "\xffa", "sub/b.md": "# B", "shut.png": "x", "data/x": "x", "b.JPG": "x", "../outside": "x"} {
		path := filepath.Join(root, name)
		if err := errors.Join(os.MkdirAll(filepath.Dir(path), 0o755), os.WriteFile(path, []byte(content), 0o644), os.Chtimes(path, at, at)); err != nil {
			t.Fatal(err)
		}
	}
	for name, to := range map[string]string{"link": "a.txt", "chain": "link", "folder link": "sub", "out": "../outside", "loop": "loop", "to data": "data/x"} {
		if err := os.Symlink(to, filepath.Join(root, name)); err != nil {
			t.Fatal(err)
		}
	}
	if err := errors.Join(os.Chmod(filepath.Join(root, "shut.png"), 0), unix.Mkfifo(filepath.Join(root, "pipe"), 0o644)); err != nil {
		t.Fatal(err)
	}
	return folder
}

func openAsked(folder, question string) string {
	asked := read[opening](strings.ReplaceAll(question, "$FOLDER", folder))
	var file files.File
	var err error
	switch asked.How {
	case "path":
		file, err = files.OpenPath(asked.Path, filepath.Join(folder, "root/data"))
	case "inside":
		file, err = files.OpenInside(asked.Folder, asked.Path)
	case "held":
		file, err = files.OpenHeld(asked.Path, "given.name", "image/png")
	}
	var none *files.NoFile
	said := ""
	switch {
	case errors.As(err, &none):
		none.Machine = "m"
		said = "none: " + jsonOf(none) + " " + none.Error()
	case err != nil:
		said = "error: " + err.Error()
	default:
		said = jsonOf(file.Info())
	}
	return strings.ReplaceAll(said, folder, "$FOLDER")
}

type inMemory struct {
	info    files.Info
	content string
	err     error
}

func (f inMemory) Info() files.Info { return f.info }

func (f inMemory) Read(_ context.Context, from, length int64) (io.ReadCloser, error) {
	return io.NopCloser(strings.NewReader(f.content[from : from+length])), f.err
}

func askFiles(t *testing.T, ask func(string, func(string) string, ...string)) {
	ask("files.without_line", files.WithoutLine, "a.go:12", "a.go:12:3", "a.go:12.3", "a.go:12:", "a.go:12:3:", "a.go", "a.go:", ":12", "a:1:2:3", "a.go:12345678", "a.go:1:12345678", "a\nb:3", "é:4", "a.go:12 ", "a.go:1.", "")
	ask("files.address", func(wire string) string {
		address, err := files.ParseAddress(read[protocol.FileAddress](wire))
		return or(fmt.Sprintf("%T%+v", address, address), err)
	}, "{}", `{"path":{"path":"/a"}}`, `{"path":{"host":"h","path":"/a"}}`, `{"ask_picture":{"ask_id":"a","path":"p"}}`, `{"attachment":{"id":"i"}}`, `{"notebook_file":{"path":"p"}}`, `{"notebook_file":{"root":"r","path":"p"}}`, `{"seed_file":{"seed_id":"s","filename":"f"}}`, `{"module_file":{"module":"m","path":"p"}}`, `{"path":{"path":"/a"},"attachment":{"id":"i"}}`)
	folder := treeOfFiles(t)
	ask("files.open", func(question string) string { return openAsked(folder, question) }, madeUpOpenings()...)
	var served []string
	for _, media := range []string{"image/png", "image/svg+xml", "video/mp4", "audio/ogg", "text/html", "", "image"} {
		for _, asked := range []string{"", "bytes=2-4", "bytes=-3", "bytes=9-", "bytes=10-", "bytes=a"} {
			served = append(served, media+"|"+asked)
		}
	}
	ask("files.serve", func(question string) string {
		media, asked := two(question)
		file := inMemory{info: files.Info{MediaType: media, Bytes: 10}, content: "0123456789"}
		switch asked {
		case "changed":
			file.err = files.ErrChanged
		case "lost":
			file.err = errors.New("the machine left")
		}
		request := httptest.NewRequest(http.MethodGet, "/", nil)
		request.Header.Set("Range", asked)
		recorded := httptest.NewRecorder()
		files.Serve(recorded, request, file)
		headers := map[string]string{}
		for name := range recorded.Header() {
			headers[strings.ToLower(name)] = recorded.Header().Get(name)
		}
		return fmt.Sprintf("%d %s %q", recorded.Code, jsonOf(headers), recorded.Body)
	}, append(served, "image/png|changed", "image/png|lost")...)
	ask("files.keep", func(question string) string {
		cache := &files.Cache{Folder: t.TempDir(), Limit: files.CacheLimit, Now: func() time.Time { return time.Unix(1766000000, 120000000).UTC() }, Lasts: func(string) (bool, error) { return true, nil }}
		err := cache.Keep(t.Context(), read[files.Key](question), inMemory{info: files.Info{Name: "a & b.txt", Bytes: 3}, content: "abc"})
		return or(strings.ReplaceAll(filesBelow(t, cache.Folder), cache.Folder, "$FOLDER"), err)
	}, `{}`, `{"profile":"p","owner":"a-1","machine":"m","path":"/a & b.txt","version":"1"}`, `{"profile":"p","machine":"é<","path":"/","version":"2-3"}`)
	bundled, err := files.OpenBundled("logo.svg", func() ([]byte, error) { return []byte("<svg/>"), nil })
	ask("files.bundled", func(string) string { return or(jsonOf(bundled.Info()), err) }, "logo.svg")
}

func filesBelow(t *testing.T, folder string) string {
	var found []string
	if err := filepath.WalkDir(folder, func(path string, entry os.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		content, err := os.ReadFile(path)
		info, _ := entry.Info()
		found = append(found, fmt.Sprintf("%s %o %s", path, info.Mode().Perm(), content))
		return err
	}); err != nil {
		t.Fatal(err)
	}
	return strings.Join(found, "\n")
}

func TestTheRustDaemonsDocumentsAnswerAsGos(t *testing.T) {
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}
	askDocument(ask)
	askBot(t, ask)
	askNotebook(t, ask)
	askFiles(t, ask)
	Matches(t, "../../rust/attn-documents/testdata/values.json", values)
}
