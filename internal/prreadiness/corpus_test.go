package prreadiness

import (
	"bytes"
	"encoding/json"
	"flag"
	"math/rand/v2"
	"os"
	"slices"
	"testing"
	"time"
)

var update = flag.Bool("update", false, "write testdata/corpus.jsonl again from what this package answers")

const corpusFile = "testdata/corpus.jsonl"

type corpusLook struct {
	Observation    Observation     `json:"observation"`
	ViewerAuthored bool            `json:"viewer_authored"`
	OfViewer       []string        `json:"of_viewer"`
	Now            time.Time       `json:"now"`
	Transition     json.RawMessage `json:"transition"`
}

type corpusWatch struct {
	Mode      Mode            `json:"mode"`
	Reviewer  string          `json:"reviewer"`
	Own       OwnComments     `json:"own_comments"`
	Looks     []corpusLook    `json:"looks"`
	Preserved json.RawMessage `json:"preserved"`
}

type corpusParse struct {
	Mode     string `json:"parse_mode"`
	Own      string `json:"parse_own_comments"`
	Validate string `json:"validate"`
}

type corpusLine struct {
	Value string       `json:"value,omitempty"`
	Parse *corpusParse `json:"parse,omitempty"`
	Watch *corpusWatch `json:"watch,omitempty"`
}

// TestCorpus checks the answers that the Rust port in rust/attn-git is checked against too.
func TestCorpus(t *testing.T) {
	var made bytes.Buffer
	out := json.NewEncoder(&made)
	for _, value := range []string{"", " ", "green", " Codex\n", "FORMAL-REVIEW", "formal_review", "quiet", " Ring ", "\"loud\"\t"} {
		parse := corpusParse{Validate: "ok"}
		mode, err := ParseMode(value)
		parse.Mode = printed(string(mode), err)
		own, err := ParseOwnComments(value)
		parse.Own = printed(string(own), err)
		if err := ValidateConfig(Mode(value), " x "); err != nil {
			parse.Validate = err.Error()
		}
		if err := out.Encode(corpusLine{Value: value, Parse: &parse}); err != nil {
			t.Fatal(err)
		}
	}
	random := rand.New(rand.NewPCG(20261224, 1))
	for range 70 {
		if err := out.Encode(corpusLine{Watch: watched(t, random)}); err != nil {
			t.Fatal(err)
		}
	}
	if *update {
		if err := os.MkdirAll("testdata", 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(corpusFile, made.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	recorded, err := os.ReadFile(corpusFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(recorded, made.Bytes()) {
		t.Fatalf("%s differs from what this package answers; run the test with -update and read the difference", corpusFile)
	}
}

func printed(value string, err error) string {
	if err != nil {
		return err.Error()
	}
	return value
}

func watched(t *testing.T, random *rand.Rand) *corpusWatch {
	pick := func(values ...string) string { return values[random.IntN(len(values))] }
	often := func(usual string, others ...string) string {
		if random.IntN(3) > 0 {
			return usual
		}
		return pick(others...)
	}
	watch := &corpusWatch{
		Mode:     Mode(pick("green", "codex", "codex", "formal-review", "formal-review", "formal-review", "later")),
		Reviewer: pick("", " ", "octo", "Dependabot"),
		Own:      OwnComments(pick("quiet", "ring")),
	}
	now := time.Date(2026, 12, 24, 3, 4, 5, 60, time.UTC)
	var cursor Cursor
	for range 2 + random.IntN(4) {
		now = now.Add(time.Duration(random.IntN(40_000)) * time.Millisecond)
		look := corpusLook{Now: now, ViewerAuthored: random.IntN(2) == 0, OfViewer: []string{}}
		for _, id := range []string{"f1", "f2", "f3", "t1", "t2"} {
			if random.IntN(3) == 0 {
				look.OfViewer = append(look.OfViewer, id)
			}
		}
		ofViewer := func(id string) bool { return slices.Contains(look.OfViewer, id) }
		o := Observation{
			Number: 7, URL: "https://github.com/o/r/pull/7", Title: "A <title>",
			ViewerAuthored:   look.ViewerAuthored,
			State:            often("open", "OPEN ", "closed", "merged", "", "odd"),
			Draft:            random.IntN(12) == 0,
			Merged:           random.IntN(12) == 0,
			HeadSHA:          often("head-a", "head-b", ""),
			HeadRef:          "topic",
			MergeStateStatus: often("CLEAN", "has_hooks", "BLOCKED", "BEHIND", "DIRTY", "UNSTABLE", "DRAFT", "", "UNKNOWN", "FUTURE"),
			ReviewDecision:   pick("", "APPROVED", " approved", "changes_requested", "REVIEW_REQUIRED", "FUTURE"),
			CodexThumbsUp:    random.IntN(2) == 0,
			CodexEyes:        random.IntN(4) == 0,
			FeedbackComplete: random.IntN(4) > 0,
		}
		for range random.IntN(3) {
			o.ReviewOpinions = append(o.ReviewOpinions, ReviewOpinion{
				Actor: pick("octo", " Octo[bot] ", "dependabot[bot]", ""),
				State: pick("APPROVED", "approved", "CHANGES_REQUESTED", "DISMISSED", "", "FUTURE"),
				Body:  pick("", " ", " Cover the restart path. ", "no"),
			})
		}
		if random.IntN(4) == 0 {
			o.RequestedReviewers = []string{pick("octo", "DEPENDABOT[bot]", "else")}
		}
		if random.IntN(3) == 0 {
			o.Checks = []Check{
				{ID: "1", Name: pick("unit", "lint"), State: pick("success", "FAILURE", "failed"), URL: pick("", "https://ci/1")},
				{ID: "2", Name: "build", State: pick("pending", "failure")},
			}
		}
		for _, id := range []string{"f3", "f1", "f2", "f1", ""} {
			if random.IntN(2) == 0 {
				item := FeedbackItem{ID: id, Kind: pick("comment", "review"), Author: "a", ByViewer: ofViewer(id), Body: pick("", "why?")}
				if random.IntN(2) == 0 {
					item.CreatedAt = now
				}
				o.Feedback = append(o.Feedback, item)
			}
		}
		for _, id := range []string{"t1", "t2", ""} {
			if random.IntN(3) > 0 {
				o.Threads = append(o.Threads, ThreadState{
					ID: id, Resolved: random.IntN(2) == 0, ByViewer: ofViewer(id),
					Author: pick("", " b "), Location: pick("", "a.go:3"), Body: pick("", "again\n"),
				})
			}
		}
		transition := Advance(cursor, o, watch.Mode, watch.Reviewer, watch.Own, now)
		cursor = transition.Cursor
		look.Observation, look.Transition = o, encoded(t, transition)
		watch.Looks = append(watch.Looks, look)
	}
	watch.Preserved = encoded(t, PreserveFeedbackCursor(cursor))
	return watch
}

func encoded(t *testing.T, value any) json.RawMessage {
	t.Helper()
	text, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	return text
}
