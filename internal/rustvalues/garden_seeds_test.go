package rustvalues

import (
	"errors"
	"fmt"
	"math/rand/v2"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

var gardenNow = time.Date(2026, 12, 24, 9, 30, 15, 250_000_000, time.UTC)

func told(err error) string {
	reason := "unclassified"
	if refusal := protocol.RefusalOf(err); refusal != nil {
		reason = string(*refusal)
	}
	return fmt.Sprintf("error: %s: %v", reason, err)
}

func seedID(at int) string { return "s-aaaaa" + string("abcdefghjkmnpqrs"[at]) }

func anActor(r *rand.Rand) who.Actor {
	trellis, _ := who.ParseMemberKey("trellis")
	return pick(who.Actor{}, who.User(), who.Attn(), who.Session("one").Actor(), who.Session("two").Actor(), who.Member(trellis).Actor())(r)
}

func aParty(r *rand.Rand) who.Party {
	trellis, _ := who.ParseMemberKey("trellis")
	return pick(who.Party{}, who.Session("one"), who.Session("two"), who.Member(trellis))(r)
}

func someChecks(r *rand.Rand, shared bool) []garden.Check {
	var checks []garden.Check
	for n := range 4 {
		if r.IntN(4) == 0 {
			checks = append(checks, garden.Check{ID: fmt.Sprint("C", 1+n), Text: pick("It works", "The é is kept", "Nothing breaks")(r), Shared: shared && r.IntN(2) == 0, Removed: r.IntN(6) == 0})
		}
	}
	return checks
}

func aResult(r *rand.Rand) garden.CheckResult {
	var result garden.CheckResult
	if r.IntN(3) != 0 {
		result.Report = &garden.CheckReport{Summary: "It is proven", Evidence: []garden.CheckEvidence{}, Commit: pick("", "0123456789abcdef")(r), At: "2026-12-20T10:00:00Z", By: anActor(r)}
		if r.IntN(2) == 0 {
			result.Report.Evidence = []garden.CheckEvidence{{File: "proof.txt", Size: 12, ModifiedAt: "2026-12-20T09:00:00Z"}, {URL: "https://example.com/a?b=c&d"}}
		}
	}
	if r.IntN(3) == 0 {
		result.Verdict = &garden.CheckVerdict{Confirmed: r.IntN(2) == 0, Reason: pick("", "It has to run")(r), By: anActor(r), At: "2026-12-21T10:00:00Z"}
	}
	if r.IntN(4) == 0 {
		result.CopiedHashes = map[string]string{"proof.txt": "abc", "b.txt": "def"}
	}
	return result
}

func someSeeds(r *rand.Rand, count int) []garden.Seed {
	seeds := make([]garden.Seed, 0, count)
	for i := range count {
		seed := garden.Seed{
			ID: seedID(i), ProfileID: "p-1", Title: pick("Mend the gate", "Water plants", "Prune <roses>", "Église")(r), Status: pick("planted", "planted", "growing", "growing", "parked", "harvested", "withered")(r),
			Planter: anActor(r), Tender: aParty(r), Edges: []garden.Edge{}, Vars: []garden.Var{}, Gate: r.IntN(8) == 0, Template: r.IntN(12) == 0, BedID: pick("", "", "b-aaaaaa")(r),
			StateChangedAt: gardenNow.Add(-time.Duration(r.IntN(20*24)) * time.Hour).Format(time.RFC3339), LastExecutionID: pick[protocol.SessionID]("", "one", "two")(r),
			Checks: someChecks(r, true), Reason: pick("", "", "done")(r), Pulse: pick("", "half way")(r),
		}
		seed.StepSlug = garden.StepSlug(seed.Title)
		if i > 0 && r.IntN(3) != 0 {
			seed.Edges = append(seed.Edges, garden.Edge{Kind: garden.EdgePartOf, To: seedID(r.IntN(i))})
		}
		for range r.IntN(3) {
			seed.Edges = append(seed.Edges, garden.Edge{Kind: pick(garden.EdgeBlocks, garden.EdgeBlocks, garden.EdgeDiscoveredFrom, garden.EdgeRelatesTo)(r), To: seedID(r.IntN(count + 1))})
		}
		if r.IntN(25) == 0 {
			seed.Edges = append(seed.Edges, garden.Edge{Kind: garden.EdgePartOf, To: seedID(r.IntN(count))})
		}
		if seed.Status == "growing" && r.IntN(4) == 0 {
			seed.HarvestWhen = &garden.HarvestCondition{PullRequest: "github.com:o/r#1", URL: "https://github.com/o/r/pull/1", SetAt: "2026-12-20T10:00:00Z", SetBy: anActor(r)}
			seed.HarvestWhenPullRequest = seed.HarvestWhen.PullRequest
		}
		for _, check := range seed.Checks {
			if r.IntN(2) == 0 {
				if seed.CheckResults == nil {
					seed.CheckResults = map[string]garden.CheckResult{}
				}
				seed.CheckResults[check.ID] = aResult(r)
			}
		}
		if parent, ok := garden.ParentOf(seed); ok && r.IntN(2) == 0 {
			if seed.CheckResults == nil {
				seed.CheckResults = map[string]garden.CheckResult{}
			}
			seed.CheckResults[parent+"/C1"] = aResult(r)
		}
		seeds = append(seeds, seed)
	}
	return seeds
}

func ids(seeds []garden.Seed) []string {
	out := []string{}
	for _, seed := range seeds {
		out = append(out, seed.ID)
	}
	return out
}

func setOf(names []string) map[string]bool {
	set := map[string]bool{}
	for _, name := range names {
		set[name] = true
	}
	return set
}

type plotsAsked struct {
	Seeds  []garden.Seed
	Picked []string
	Limit  int
}

func plots(question string) string {
	asked := read[plotsAsked](question)
	seeds, picked := asked.Seeds, setOf(asked.Picked)
	tree := garden.NewPlotTree(seeds)
	var out strings.Builder
	line := func(values ...any) { fmt.Fprintln(&out, values...) }
	ready := garden.Ready(seeds, func(seed garden.Seed) bool { return picked[seed.ID] })
	line("ready", ids(ready))
	line("headers", ids(garden.PlotHeaders(seeds, picked)))
	line("window", ids(garden.Window(seeds, asked.Limit)), ids(garden.LiveWindow(seeds, tree, picked)))
	moved := map[string]time.Time{}
	for i, seed := range seeds {
		if i%3 != 0 {
			moved[seed.ID] = gardenNow.Add(-time.Duration(i) * 40 * time.Hour)
		}
	}
	line("stale", ids(garden.Stale(seeds, moved, garden.DefaultStaleWindow, gardenNow)))
	trellis, _ := who.ParseMemberKey("trellis")
	held := garden.Held(seeds, trellis)
	line("held", ids(held), ids(garden.PlotsOf(seeds, held)))
	for i := range len(seeds) + 1 {
		id := seedID(i)
		seed, ok := tree.Seed(id)
		parent, hasParent := garden.ParentOf(seed)
		line(id, ok, parent, hasParent, tree.IsHiddenClosed(seed), strconv.Quote(garden.EffectiveBedID(seed, tree)))
		line(ids(tree.Children(id)), ids(tree.InPlot(id)), ids(garden.OpenChildren(seeds, id)), ids(garden.Unblocks(seeds, id)), garden.Blockers(seeds, id), garden.Relations(seeds, id))
		line(tree.Progress(id, setOf(ids(ready))), tree.CheckTally(id), tree.EffectiveCheckTally(id), tree.NextCheckID(id))
		for _, check := range tree.EffectiveChecks(id) {
			line(check.ID, check.From, check.Shared, check.Removed, check.Result.State(), tree.CopiedEvidence(id, check.ID))
		}
		for _, rollup := range tree.SharedCheckRollups(id) {
			line("shared", rollup.ID, rollup.Seeds)
		}
		numbered := tree.NumberChecks(id, []garden.Check{{Text: "a"}, {ID: "C3", Text: "b"}, {Text: "c"}})
		line(numbered)
		if err := tree.RefuseUsedCheckIDs(id, numbered[1:2]); err != nil {
			line(told(err))
		}
		if err := garden.CheckPlotClose(seed, garden.OpenChildren(seeds, id)); err != nil {
			line(told(err))
			var open *garden.OpenChildrenError
			line(errors.As(err, &open) && open.PlotID == id)
		}
	}
	return out.String()
}

type linkAsked struct {
	Seeds          []garden.Seed
	From, Kind, To string
}

func linking(question string) string {
	asked := read[linkAsked](question)
	var out strings.Builder
	next, linked, err := garden.Link(asked.Seeds, asked.From, asked.Kind, asked.To)
	if err != nil {
		fmt.Fprintln(&out, told(err))
	} else {
		fmt.Fprintln(&out, linked, next.ID, next.Edges)
	}
	next, err = garden.Unlink(asked.Seeds, asked.From, asked.Kind, asked.To)
	if err != nil {
		fmt.Fprint(&out, told(err))
	} else {
		fmt.Fprint(&out, next.ID, next.Edges)
	}
	return out.String()
}

type checkMoveAsked struct {
	Seeds   []garden.Seed
	ID      string
	Verb    string
	Check   string
	Text    string
	Shared  bool
	Cited   []string
	Copied  map[string]string
	Commit  string
	By      who.Actor `json:",omitzero"`
	HasFile bool
}

func aMove(r *rand.Rand) checkMoveAsked {
	move := checkMoveAsked{
		Seeds: someSeeds(r, 1+r.IntN(5)), Verb: string(garden.CheckVerbs[r.IntN(len(garden.CheckVerbs))]), Text: pick("It holds", "  First line \n\n more detail ", "", " ", strings.Repeat("é", 1200), "One\ntwo\nthree")(r),
		Shared: r.IntN(2) == 0, Cited: some(r, 3, "proof.txt", "https://example.com/x", "missing.txt", "ftp://a/b", "http://", "proof.txt", "proof.txt"), Commit: pick("", " 0123456789abcdef ", "abc", "abcde漢字")(r), By: anActor(r), HasFile: r.IntN(5) != 0,
	}
	at := r.IntN(len(move.Seeds) + 1)
	move.ID = seedID(at)
	move.Check = pick("C1", "C2", "C3", "C4", " C1 ", "C9", "", "c 1")(r)
	if at < len(move.Seeds) && r.IntN(4) != 0 {
		if checks := garden.NewPlotTree(move.Seeds).EffectiveChecks(move.ID); len(checks) > 0 {
			move.Check = checks[r.IntN(len(checks))].ID
		}
	}
	removes, restores := move.Verb == string(garden.CheckVerbRemove), move.Verb == string(garden.CheckVerbRestore)
	if at < len(move.Seeds) && (removes || restores || move.Verb == string(garden.CheckVerbEdit)) && r.IntN(4) != 0 {
		own := slices.DeleteFunc(slices.Clone(move.Seeds[at].Checks), func(check garden.Check) bool { return check.Removed != restores })
		if len(own) > 0 {
			move.Check = own[r.IntN(len(own))].ID
		}
	}
	if r.IntN(4) == 0 {
		move.Copied = map[string]string{"proof.txt": "123"}
	}
	return move
}

func checkMove(question string) string {
	asked := read[checkMoveAsked](question)
	var files []garden.CheckEvidence
	if asked.HasFile {
		files = []garden.CheckEvidence{{File: "proof.txt", Size: 7, ModifiedAt: "2026-12-24T09:00:00Z"}, {File: "other.txt"}}
	}
	seed, note, err := garden.ApplyCheckMove(garden.NewPlotTree(asked.Seeds), asked.ID, garden.CheckMove{
		Verb: garden.CheckVerb(asked.Verb), CheckID: asked.Check, Text: asked.Text, Shared: asked.Shared, Summary: asked.Text, Evidence: asked.Cited, CopiedHashes: asked.Copied, Commit: asked.Commit, Actor: asked.By,
	}, files, gardenNow)
	if err != nil {
		return told(err)
	}
	return jsonOf(seed) + "\n" + jsonOf(note) + "\n" + garden.CheckNoteHeadline(note.Body)
}

type transitionAsked struct {
	Seed     garden.Seed
	Verb     string
	Actor    who.Actor `json:",omitzero"`
	Claimant who.Party `json:",omitzero"`
	Reason   string
	Force    bool
	Claim    garden.Claim
	Oversees bool
	Open     []garden.Seed
}

type fixedStanding struct{ asked transitionAsked }

func (s fixedStanding) Claim(garden.Seed) garden.Claim     { return s.asked.Claim }
func (s fixedStanding) Oversees(who.Actor, who.Party) bool { return s.asked.Oversees }
func (s fixedStanding) Name(who.Party) string              { return "the tender" }

func aTransition(r *rand.Rand) transitionAsked {
	seed := someSeeds(r, 1)[0]
	asked := transitionAsked{Seed: seed, Verb: string(garden.Verbs[r.IntN(len(garden.Verbs))]), Actor: anActor(r), Claimant: aParty(r), Reason: pick("", " It is done ", "because", strings.Repeat("é", 401))(r), Force: r.IntN(3) == 0, Claim: pick(garden.ClaimLapsed, garden.ClaimHeld, garden.ClaimHeld, garden.ClaimUnknown)(r), Oversees: r.IntN(4) == 0}
	if seed.Tender.IsZero() {
		asked.Claim = garden.ClaimLapsed
	}
	if r.IntN(4) == 0 {
		asked.Open = someSeeds(r, 1+r.IntN(4))
	}
	return asked
}

func transition(question string) string {
	asked := read[transitionAsked](question)
	outcome, err := garden.Transition(asked.Seed, garden.Verb(asked.Verb), garden.Ask{Actor: asked.Actor, Claimant: asked.Claimant, Reason: asked.Reason, Force: asked.Force}, fixedStanding{asked}, asked.Open)
	if err != nil {
		return told(err)
	}
	if !outcome.Moved {
		return "unchanged"
	}
	displaced := ""
	if outcome.Displaced != nil {
		displaced = outcome.Displaced.String()
	}
	return fmt.Sprintf("%s %q %s", outcome.By, displaced, jsonOf(outcome.Seed))
}

type rowAsked struct {
	ID    string
	Hours int
	Score []float64
	Has   [][]bool
}

type rankAsked struct {
	Words                []string
	Titles, Bodies, Logs []rowAsked
	Seeds                []garden.Seed
}

func rows(asked []rowAsked) []docstore.TextMatch {
	var out []docstore.TextMatch
	for _, row := range asked {
		out = append(out, docstore.TextMatch{ID: row.ID, Key: row.ID, CreatedAt: gardenNow.Add(-time.Duration(row.Hours) * time.Hour), Score: row.Score, Carries: row.Has})
	}
	return out
}

func aRank(r *rand.Rand) rankAsked {
	asked := rankAsked{Words: []string{"mend", "gate"}[:1+r.IntN(2)], Seeds: someSeeds(r, 2+r.IntN(5))}
	some := func(name func(int) string) []rowAsked {
		var out []rowAsked
		for i := range len(asked.Seeds) + 1 {
			if r.IntN(2) == 0 {
				continue
			}
			has := make([]bool, len(asked.Words))
			for word := range has {
				has[word] = r.IntN(3) != 0
			}
			out = append(out, rowAsked{ID: name(i), Hours: r.IntN(500), Score: []float64{float64(r.IntN(900)) / 64}, Has: [][]bool{has}})
		}
		return out
	}
	asked.Titles, asked.Bodies = some(seedID), some(seedID)
	asked.Logs = some(func(int) string { return "n-" + seedID(r.IntN(len(asked.Seeds))) })
	return asked
}

func ranked(question string) string {
	asked := read[rankAsked](question)
	var out strings.Builder
	joined := garden.JoinSeedText(rows(asked.Titles), rows(asked.Bodies), len(asked.Words))
	for _, row := range joined {
		fmt.Fprintln(&out, row.ID, row.Key, row.CreatedAt.Unix(), row.Score, row.Carries)
	}
	logs := rows(asked.Logs)
	for i := range logs {
		logs[i].ID = fmt.Sprint("n-", i)
		logs[i].Key = strings.TrimPrefix(logs[i].Key, "n-")
	}
	found := garden.Rank(asked.Words, joined, logs, asked.Seeds)
	fmt.Fprintln(&out, found.Matched, found.Partial)
	for _, hit := range found.Hits {
		fmt.Fprintln(&out, hit.Seed.ID, hit.Where, hit.Quoted.Schema.Collection, hit.Quoted.ID, hit.LastActive.Unix())
	}
	for _, hit := range garden.Similar([][]docstore.TextMatch{joined, garden.JoinSeedText(rows(asked.Bodies), rows(asked.Titles), len(asked.Words))}, asked.Seeds, []string{seedID(1)}) {
		fmt.Fprintln(&out, "similar", hit.Seed.ID, hit.TitleIndex, hit.LastActive.Unix())
	}
	return out.String()
}

type spansAsked struct {
	Text  string
	Spans [][2]int
	Terms []string
}

func aText(r *rand.Rand) spansAsked {
	words := []string{"gate", "Gate", "the", "é", "ÉGLISE", "straße", "\n", "\n\n", "日本語", "mend", "long-ish", "a", "ı", "İ"}
	asked := spansAsked{Terms: some(r, 3, "gate", "é", "église", "STRASSE", "日本", "a", "i", "")}
	var text strings.Builder
	for range r.IntN(90) {
		word := words[r.IntN(len(words))]
		from := text.Len()
		text.WriteString(word)
		if r.IntN(14) == 0 {
			asked.Spans = append(asked.Spans, [2]int{from, text.Len()})
		}
		text.WriteString(" ")
	}
	asked.Text = text.String()
	r.Shuffle(len(asked.Spans), func(i, j int) { asked.Spans[i], asked.Spans[j] = asked.Spans[j], asked.Spans[i] })
	return asked
}

func snipped(question string) string {
	asked := read[spansAsked](question)
	merged := garden.MergeSpans(slices.Clone(asked.Spans))
	text, spans := garden.SnippetWithSpans(asked.Text, merged)
	return fmt.Sprintf("%v\n%q\n%q %v\n%v", merged, garden.Snippet(asked.Text, merged), text, spans, garden.TextRanges(asked.Text, asked.Terms))
}

func madeUpMarkdown(r *rand.Rand) string {
	lines := some(r, 14, "# One", "## Two & `three`", "## Two & `three`", "### Three ###", "text", "", "", "```", "~~~", "```go", "    # not", "#no", "Setext", "===", "---", "- item C1", "C2: it works", "- **C3** more", "* D4 — decided", "<!-- c -->", "> # quoted", "####### seven", "# Ünï", "  ## in", "Objective:", "**Build the thing.** Then more.", "[link](https://x) goes", "1. first", "Do it now! And then", "---\ntitle: x\n---", "/skill-name do")
	return strings.Join(lines, "\n")
}

func each[T any](count int, seed uint64, make func(*rand.Rand) T) []string {
	r := rand.New(rand.NewPCG(8, seed))
	var out []string
	for range count {
		value := any(make(r))
		if text, ok := value.(string); ok {
			out = append(out, text)
			continue
		}
		out = append(out, jsonOf(value))
	}
	return out
}

func verdict(err error) string {
	if err != nil {
		return told(err)
	}
	return "fine"
}

func kept(value string, err error) string {
	if err != nil {
		return told(err)
	}
	return strconv.Quote(value)
}

func describedSchemas(schemas ...docstore.CollectionSchema) string {
	var told []string
	for _, schema := range schemas {
		told = append(told, fmt.Sprint(schema.Namespace, " ", schema.Collection, " ", schema.Fields, " ", schema.Text))
	}
	return strings.Join(told, "\n")
}

func askGarden(ask asker) {
	ask("garden.plots", plots, each(*madeUp/5, 1, func(r *rand.Rand) plotsAsked {
		asked := plotsAsked{Seeds: someSeeds(r, 1+r.IntN(11)), Limit: r.IntN(8)}
		for i := range asked.Seeds {
			if r.IntN(3) == 0 {
				asked.Picked = append(asked.Picked, seedID(i))
			}
		}
		return asked
	})...)
	ask("garden.link", linking, each(*madeUp/2, 2, func(r *rand.Rand) linkAsked {
		asked := linkAsked{Seeds: someSeeds(r, 2+r.IntN(5)), Kind: pick("blocks", "blocks", "part-of", "part-of", "discovered-from")(r)}
		asked.From, asked.To = seedID(r.IntN(len(asked.Seeds)+1)), seedID(r.IntN(len(asked.Seeds)))
		if from := asked.Seeds[len(asked.Seeds)-1]; r.IntN(3) == 0 && len(from.Edges) > 0 {
			asked.From, asked.Kind, asked.To = from.ID, from.Edges[0].Kind, from.Edges[0].To
		}
		return asked
	})...)
	ask("garden.check_move", checkMove, each(*madeUp, 3, aMove)...)
	ask("garden.transition", transition, each(*madeUp, 4, aTransition)...)
	ask("garden.rank", ranked, each(*madeUp/3, 5, aRank)...)
	ask("garden.snippet", snipped, each(*madeUp/2, 6, aText)...)
	ask("garden.outline", func(body string) string {
		var out strings.Builder
		for _, part := range garden.Outline(body) {
			fmt.Fprintf(&out, "%q %d %q\n", part.Heading, part.Bytes, part.IDs)
		}
		for _, ref := range []string{"One", "two & three", "Three", "C1", "c2", "C3", "D4", "Ünï", "Setext", "none", ""} {
			fmt.Fprintf(&out, "%s: %s\n", ref, kept(garden.Section(body, ref)))
		}
		return out.String()
	}, each(*madeUp, 7, madeUpMarkdown)...)
	ask("garden.title_from_brief", garden.TitleFromBrief, append(each(*madeUp, 8, madeUpMarkdown), "", " ", strings.Repeat("word ", 80), strings.Repeat("é", 300), "`code` first. Second", "e.g. this one. And", "Fix v1.2.3 now. Then", "# Heading\n\nBody", "a\tb\x01c", "## \n\n**x**")...)
	texts := []string{"", " ", "Mend the gate", "  Trim me ", strings.Repeat("é", 81), strings.Repeat("x", 201), strings.Repeat("y", 501), strings.Repeat("z", 65*1024), strings.Repeat("z", 257*1024), "two\nlines", "tab\t", "Straße & Söhne", "日本", "---", "!!!", "A--b__C", "İstanbul", "x\x00y"}
	ask("garden.texts", func(text string) string {
		pulse, pulseErr := garden.ValidatePulse(text)
		name, nameErr := garden.ValidateBedName(text)
		note, noteErr := garden.ValidateBedNote(text)
		repo, repoErr := garden.ValidateBedRepo(text)
		cut := func(text string) string {
			if len(text) > 2000 {
				return fmt.Sprint(len(text), " ", garden.BodySHA256(text))
			}
			return text
		}
		words, wordsErr := garden.SearchWords(text)
		report, reportErr := garden.ParseReportText(text)
		lines := []string{
			strconv.Quote(garden.StepSlug(text)), strconv.Quote(garden.BedSlug(text)), kept(pulse, pulseErr), kept(name, nameErr), kept(note, noteErr), kept(repo, repoErr),
			verdict(garden.ValidateBody(text)), verdict(garden.ValidateBodyEdit(text)), verdict(garden.ValidatePlant(text, "body")), verdict(garden.ValidatePlant("title", text)), verdict(garden.ValidateNote(text)),
			verdict(garden.ValidateReason(text, "s-aaaaaa")), strconv.Quote(garden.TrimReason(text)), verdict(garden.ValidateCheckID(text)), or(fmt.Sprintf("%q", words), wordsErr),
			or(fmt.Sprintf("%q %q", report.Summary, report.Detail), reportErr), garden.BodySHA256(text), garden.Stamp("s-aaaaaa", text), garden.MoveEntryBody("Parked", text), garden.MoveEntryBody("", text),
		}
		for i := range lines {
			lines[i] = cut(lines[i])
		}
		return strings.Join(lines, "\n")
	}, texts...)
	names := []string{"", "blocks", " Part-Of ", "sown-from", "relates-to", "discovered-from", "x", "tend", " HARVEST ", "replant", "wither", "park", "add", "Report", "reopen", "uncheck", "note", "handoff", "attach", "detach", "check", "edit", "move", "link", "answer", "authorization", "harvested", "withered", "planted", "s-aaaaaa", "s-AAAAAA", "s-aaaaa", "s-iiiiii", "b-aaaaaa", " s-aaaaaa", "C1", "C01", "C601", "c1", "a.b", "a/b", "C-1", "-", strings.Repeat("C", 70)}
	ask("garden.names", func(name string) string {
		verb, verbErr := garden.ParseVerb(name)
		checkVerb, checkErr := garden.ParseCheckVerb(name)
		return strings.Join([]string{
			kept(garden.ParseEdgeKind(name)), kept(string(verb), verbErr), kept(string(checkVerb), checkErr), kept(garden.ParseEntryKind(name)), kept(garden.ParseNoteKind(name)),
			fmt.Sprint(garden.CarriesDocument(name), garden.Closed(name)), verdict(garden.ValidateID(name)), verdict(garden.ValidateCheckID(name)),
		}, "\n")
	}, names...)
	ask("garden.link_entries", func(kind string) string {
		from, to := garden.LinkEntryBodies(kind, "s-aaaaaa", "s-aaaaab", true)
		lost, gone := garden.LinkEntryBodies(kind, "s-aaaaaa", "s-aaaaab", false)
		return strings.Join([]string{from, to, lost, gone}, "\n")
	}, "blocks", "part-of", "discovered-from", "relates-to")
	ask("garden.tree", func(question string) string { return fmt.Sprint(garden.Tree(read[[]garden.TreeNode](question))) }, each(40, 9, func(r *rand.Rand) []garden.TreeNode {
		var nodes []garden.TreeNode
		for i := range r.IntN(9) {
			nodes = append(nodes, garden.TreeNode{ID: seedID(i), Parent: pick("", seedID(r.IntN(9)), seedID(r.IntN(9)))(r)})
		}
		return nodes
	})...)
	documents := each(*madeUp, 10, func(r *rand.Rand) garden.LinkedDocument {
		blank := func(value string) string { return pick("", "", value)(r) }
		return garden.LinkedDocument{Kind: pick("markdown_file", "notebook", "repository", "url", " URL ", "pdf", "")(r), NotebookDocumentID: blank("journal/a.md"), Repository: blank("o/r"), Path: blank(pick("docs/a.md", " /abs/b.md ", "../c.md", "a\nb")(r)), URL: blank(pick("https://example.com/a", "http://x", "ftp://y", "javascript:1", "https://", "://")(r))}
	})
	ask("garden.linked_document", func(question string) string {
		document := read[garden.LinkedDocument](question)
		told := []string{document.Label(), document.Identity(), garden.DefaultNoteBody("attach", document), garden.DefaultNoteBody("detach", document), garden.DefaultNoteBody("note", document)}
		if valid, err := garden.ValidateLinkedDocument(document); err != nil {
			told = append(told, verdict(err))
		} else {
			told = append(told, jsonOf(valid))
		}
		return strings.Join(told, "\n")
	}, documents...)
	ask("garden.current_documents", func(question string) string {
		return jsonOf(garden.CurrentLinkedDocuments(read[[]garden.Note](question)))
	}, each(40, 11, func(r *rand.Rand) []garden.Note {
		notes := []garden.Note{}
		for range r.IntN(9) {
			note := garden.Note{Kind: pick("attach", "attach", "detach", "note")(r)}
			if r.IntN(6) != 0 {
				note.Document = &garden.LinkedDocument{Kind: pick("url", "markdown_file")(r), Path: pick("a", "b")(r), URL: pick("https://a", "https://b")(r)}
			}
			notes = append(notes, note)
		}
		return notes
	})...)
	beds := func(r *rand.Rand) []garden.Bed {
		made := []garden.Bed{}
		for i := range r.IntN(5) {
			bed := garden.Bed{ID: "b-aaaaa" + string("abcde"[i]), ProfileID: "p-1", Name: pick("attn", "Attn", "Brout & co", "land")(r), Note: pick("", "why")(r)}
			bed.Slug = garden.BedSlug(bed.Name)
			bed.Names = some(r, 2, "attn", "o/attn", "github.com/o/attn", "land")
			if r.IntN(2) == 0 {
				bed.Paths = []garden.RepoPath{{Path: pick("/w/attn", "/w/land")(r), Machine: pick("m-1", "m-2")(r)}}
			}
			made = append(made, bed)
		}
		return made
	}
	ask("garden.beds", func(question string) string {
		beds := read[[]garden.Bed](question)
		var out strings.Builder
		for _, bed := range beds {
			raw, err := bed.Encode()
			fmt.Fprintln(&out, or(string(raw), err))
		}
		for _, ref := range []string{"attn", "ATTN", "b-aaaaaa", "brout-co", "Brout & co", "", "none"} {
			bed, ok := garden.FindBed(beds, ref)
			fmt.Fprintln(&out, bed.ID, ok)
		}
		for _, repo := range []string{"/w/attn", "/home/u/land", "/x/o/attn", "", "attn"} {
			bed, ok := garden.MatchBedForRepo(beds, repo, func(path garden.RepoPath) bool { return path.Machine == "m-1" && path.Path == repo })
			fmt.Fprintln(&out, bed.ID, ok)
		}
		return out.String()
	}, each(60, 12, beds)...)
	ask("garden.stored_bed", func(raw string) string {
		bed, err := garden.DecodeBed([]byte(raw))
		if err != nil {
			return "error"
		}
		again, err := bed.Encode()
		return or(string(again), err)
	}, "{}", "null", "", "[]", `{"id":"b-aaaaaa","repos":["a"],"repo_paths":null}`, `{"repos":["a","a"],"repo_paths":[{"path":"/w","machine":"m"}],"name":"X","profile_id":"p-2"}`, `{"repos":"a"}`)
	specs := each(*madeUp, 13, func(r *rand.Rand) garden.PlotSpec {
		title := pick("Mend the gate", "Water it", "Prune", "mend THE gate", "", strings.Repeat("t", 300))
		spec := garden.PlotSpec{Title: pick("The plot", "The plot", "The plot", "")(r), Body: pick("", "b")(r), Checks: someChecks(r, true), Children: []garden.PlotChildSpec{}}
		for range r.IntN(6) {
			spec.Children = append(spec.Children, garden.PlotChildSpec{Title: title(r), Checks: someChecks(r, false), After: some(r, 2, "Mend the gate", "water-it", "Prune", "prune", "nobody", "")})
		}
		return spec
	})
	many := garden.PlotSpec{Title: "Many"}
	for i := range 201 {
		many.Children = append(many.Children, garden.PlotChildSpec{Title: fmt.Sprint("Child ", i)})
	}
	ask("garden.plot_spec", func(question string) string { return verdict(garden.ValidatePlotSpec(read[garden.PlotSpec](question))) }, append(specs, jsonOf(many))...)
	askWaits(ask)
	askStored(ask)
}

func askWaits(ask asker) {
	waits := each(*madeUp, 14, func(r *rand.Rand) garden.WaitRequest {
		return garden.WaitRequest{Note: pick("Look again", " trim ", "Look again", "", strings.Repeat("n", 9000))(r), At: pick("", "", "", "2026-12-25T00:00:00Z", "2026-12-24T12:00:00.75+02:00", "2020-01-01T00:00:00Z", "tomorrow", "2026-12-24T23:00:00-05:00")(r), In: pick("2h", "", "20m", "7d", "-1h", "soon", " 1.5h ", "0s")(r), SeedCloses: some(r, 2, seedID(1), seedID(0), "nope", " "+seedID(2)+" "), PullRequests: some(r, 2, "github.com:o/r#1", "")}
	})
	for _, at := range []string{"2026-12-25T1:00:00Z", "2026-12-25T0:00:00.5+01:00", "2026-12-25T:00:00Z", "2026-12-25T1:0:00Z", "2026-12-25T1", "2026-12-25 1:00:00Z", "é026-12-25T1:00:00Z", "2026-12-25T24:00:00Z", "2026-12-25T10:00:00,5Z", "2026-12-25t10:00:00z"} {
		waits = append(waits, jsonOf(garden.WaitRequest{Note: "Look again", At: at}))
	}
	ask("garden.wait", func(question string) string {
		wait, err := garden.ParseWait(seedID(0), read[garden.WaitRequest](question), who.User(), gardenNow)
		if err != nil {
			return told(err)
		}
		return fmt.Sprintf("%s %q %q", jsonOf(wait), wait.SeedsAwaited(), wait.PullRequestsAwaited())
	}, waits...)
	ask("garden.stored_wait", func(raw string) string {
		wait, end := read[garden.Wait](raw), read[garden.WaitEnd](raw)
		return jsonOf(wait) + jsonOf(end)
	}, "{}", "null", `{"note":"n","deadline":"2026-12-24T09:30:15.250Z","conditions":[{"kind":"seed_closes","target":"s-aaaaaa"}],"set_at":"2026-12-24T09:30:15.123456789Z","set_by":"user","at":"2026-12-24T09:30:15.5Z","cause":"deadline","detail":"d","woke":"session:one"}`, `{"note":null,"deadline":null,"conditions":[],"set_at":"0001-01-01T00:00:00Z","at":null,"cause":null,"woke":""}`)
	ask("garden.harvest_condition", func(question string) string {
		return verdict(garden.ValidateHarvestCondition(read[garden.HarvestCondition](question)))
	}, "{}", `{"pull_request":"x"}`, `{"pull_request":" ","url":"u"}`, `{"pull_request":"x","url":"u"}`)
}

func askStored(ask asker) {
	r := rand.New(rand.NewPCG(8, 15))
	stored := []string{"", "{}", "null", "[]", "{", `{"id":1}`, `{"id":"s-aaaaaa","tender":"nobody"}`, `{"id":"s-aaaaaa","tender":"","planter":null,"edges":null,"vars":null,"checks":null,"check_results":null,"harvest_when":null,"title":null}`,
		`{"id":"s-aaaaaa","edges":[{"kind":"blocks","to":null}],"vars":[{"name":"v","required":true,"enum":["a"],"default":"<d>","pattern":".*","description":"é"}],"automation_id":4,"unknown":{"a":[1]}}`,
		`{"id":"s-aaaaaa","authorization":{"text":"Land it","set_by":"user","set_at":"2026-12-24T09:30:15Z","typed_update":"u","tender_last_received":"t"}}`,
		`{"id":"s-aaaaaa","harvest_when_pull_request":"stale"}`, `{"id":"s-aaaaaa","harvest_when":{"pull_request":"p","url":"u","set_at":"a"},"harvest_when_pull_request":""}`}
	for _, seed := range someSeeds(r, 15) {
		stored = append(stored, jsonOf(seed))
	}
	ask("garden.stored_seed", func(raw string) string {
		seed, err := garden.Decode([]byte(raw))
		if err != nil {
			return "error"
		}
		again, err := seed.Encode()
		restored := garden.PriorClaimOf(seed).Restore(garden.Seed{ID: "s-other", Status: "growing", Edges: []garden.Edge{}, Vars: []garden.Var{}, StateChangedAt: "x"})
		return or(string(again), err) + "\n" + seed.Authorization.Words() + "\n" + jsonOf(garden.PriorClaimOf(seed)) + jsonOf(restored)
	}, stored...)
	records := []string{"", "{}", "null", "[]", `{"session_id":"one","crown":"s-aaaaaa"}`, `{"session_id":"one","crown":"s-aaaaaa","machine":"","dispatcher":"user","cwd":"/w","agent":"claude","prior_claim":{"tender":"member:trellis","status":"growing"},"from_chief":true}`,
		`{"session_id":"one","crown":"s-aaaaaa","machine":"m-1","dispatcher_session":"two","dispatcher_member":"trellis","branch":"b","superseded_by":"three","operation_id":"o","captured_at":"c","repository_root":"/r","repository_subdir":"d"}`, `{"session_id":null,"dispatcher":"seed:x"}`,
		`{"id":"n-aaaaaa","seed":"s-aaaaaa","kind":"note","body":"<b>","author":"attn"}`, `{"id":"n-aaaaaa","seed":"s-aaaaaa","kind":"attach","body":"","document":{"kind":"url","url":"https://x"}}`, `{"id":"n-aaaaaa","author":"","document":null,"kind":null}`}
	ask("garden.stored_records", func(raw string) string {
		told := func(value any, err error) string {
			if err != nil {
				return "error"
			}
			return jsonOf(value)
		}
		execution, executionErr := garden.DecodeExecution([]byte(raw))
		dispatch, dispatchErr := garden.DecodeDispatch([]byte(raw))
		note, noteErr := garden.DecodeNote([]byte(raw))
		return strings.Join([]string{told(execution, executionErr), told(dispatch, dispatchErr), told(note, noteErr)}, "\n")
	}, records...)
	doc := attndoc.ImportMarkdown("# Title\n\nA *body* with `code`.\n\n- one\n- two\n")
	raw, body, err := garden.EncodeSeedBodyDoc(doc)
	if err != nil {
		panic(err)
	}
	version, err := garden.BodyVersion{Seed: "s-aaaaaa", Version: 2, Body: body.Body, Doc: body.DocJSON}.Encode()
	if err != nil {
		panic(err)
	}
	plain, err := garden.EncodeSeedBody("a <b>\n")
	if err != nil {
		panic(err)
	}
	ask("garden.body", func(raw string) string {
		text, textErr := garden.DecodeSeedBody([]byte(raw))
		again, docRaw, rawErr := garden.DecodeSeedBodyRaw([]byte(raw))
		body, bodyErr := garden.DecodeSeedBodyDoc([]byte(raw))
		version, versionErr := garden.DecodeBodyVersion([]byte(raw))
		if textErr != nil || rawErr != nil || bodyErr != nil || versionErr != nil {
			return fmt.Sprint(textErr != nil, rawErr != nil, bodyErr != nil, versionErr != nil)
		}
		stored, err := version.Encode()
		resolved, resolvedErr := attndoc.MarshalCanonical(body.ResolveDoc())
		return strings.Join([]string{strconv.Quote(text), strconv.Quote(again), string(docRaw), fmt.Sprint(body.HasDoc()), body.SHA256(), body.Stamp("s-aaaaaa"), verdict(garden.ValidateBodyEditDoc(body.ResolveDoc())),
			version.ID(), or(string(stored), err), fmt.Sprint(garden.SameSeedBody(body, version)), or(string(resolved), resolvedErr)}, "\n")
	}, string(raw), string(version), string(plain), "{}", "null", "", `{"body":"x","doc":null}`, `{"body":"x","doc":{}}`, `{"body":"x","doc":[1]}`, `{"body":"x","doc":"y"}`)
	ask("garden.schemas", func(string) string {
		return describedSchemas(garden.SeedsSchema(), garden.NotesSchema(), garden.DispatchesSchema(), garden.BedsSchema(), garden.BodyVersionsSchema(), garden.SeedBodiesSchema())
	}, "")
}
