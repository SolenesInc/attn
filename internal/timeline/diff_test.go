package timeline_test

import (
	"encoding/json"
	"fmt"
	"reflect"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/timeline"
	"github.com/victorarias/attn/internal/timeline/timelinetest"
	"pgregory.net/rapid"
)

func TestADiffAppliedToWhatTheScreenHoldsGivesTheNewestTimeline(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		before := drawTimeline(t, "before", nil)
		after := drawTimeline(t, "after", &before)
		held := decodeLoad(t, mustLoad(timeline.Start(before)))["timeline"].(map[string]any)
		change := decodeLoad(t, mustLoad(timeline.Change(timeline.Diff(before, after))))
		if err := timelinetest.Apply(held, change["ops"].([]any)); err != nil {
			t.Fatalf("the screen cannot apply the change: %v", err)
		}
		if want := plain(after); !reflect.DeepEqual(any(held), want) {
			t.Fatalf("applied:\n%v\nwant:\n%v\nops: %v", held, want, change["ops"])
		}
		if reflect.DeepEqual(plain(before), plain(after)) && len(change["ops"].([]any)) != 0 {
			t.Fatalf("a timeline that did not change costs ops: %v", change["ops"])
		}
	})
}

func TestARowThatOnlyGrewCostsItsNewText(t *testing.T) {
	row := func(text string) timeline.Row {
		raw, _ := json.Marshal(map[string]any{"_tag": "assistant", "id": "a1", "entry": 2, "text": text, "streaming": true})
		return timeline.Row{ID: "a1", JSON: raw}
	}
	before := timeline.Timeline{Conversation: "c", Rows: []timeline.Row{row("Hello")}, State: protocol.ChatState{Status: "working"}}
	after := before
	after.Rows = []timeline.Row{row("Hello, world")}
	ops := plain(timeline.Diff(before, after))
	want := plain([]any{[]any{"a", []any{"rows", 0, "text"}, ", world"}})
	if !reflect.DeepEqual(ops, want) {
		t.Fatalf("ops %v, want %v", ops, want)
	}
}

var rowIDs = []string{"u1", "a2", "c3", "c4", "r5", "w6", "n7", "e8", "a9", "c10"}

func drawTimeline(t *rapid.T, label string, from *timeline.Timeline) timeline.Timeline {
	held := map[string]map[string]any{}
	if from != nil {
		for _, r := range from.Rows {
			var m map[string]any
			_ = json.Unmarshal(r.JSON, &m)
			held[r.ID] = m
		}
	}
	ids := rapid.Permutation(rowIDs).Draw(t, label+" order")
	ids = ids[:rapid.IntRange(0, len(ids)).Draw(t, label+" rows")]
	rows := make([]timeline.Row, 0, len(ids))
	for _, id := range ids {
		m := drawRow(t, label+" "+id, id, held[id])
		raw, err := json.Marshal(m)
		if err != nil {
			t.Fatal(err)
		}
		rows = append(rows, timeline.Row{ID: id, JSON: raw})
	}
	state := protocol.ChatState{Status: rapid.SampledFrom([]protocol.ChatStatus{"idle", "working"}).Draw(t, label+" status")}
	if rapid.Bool().Draw(t, label+" since") {
		state.Since = protocol.Ptr(rapid.IntRange(1, 9).Draw(t, label+" since at"))
	}
	if rapid.Bool().Draw(t, label+" tokens") {
		state.Tokens = protocol.Ptr(rapid.IntRange(0, 3).Draw(t, label+" token count"))
	}
	for i := range rapid.IntRange(0, 2).Draw(t, label+" inbox") {
		state.Inbox = append(state.Inbox, protocol.ChatQueuedInput{Input: protocol.Ptr(fmt.Sprint("in", i)), Text: drawText(t, label+" inbox text", ""), Steer: rapid.Bool().Draw(t, label+" steer")})
	}
	var before int64
	if rapid.Bool().Draw(t, label+" before") {
		before = int64(rapid.IntRange(1, 4).Draw(t, label+" before at"))
	}
	return timeline.Timeline{Conversation: "chat", Rows: rows, Before: before, State: state}
}

func drawRow(t *rapid.T, label, id string, held map[string]any) map[string]any {
	if held != nil && rapid.Bool().Draw(t, label+" kept") {
		return held
	}
	heldText, _ := held["text"].(string)
	row := map[string]any{"_tag": rapid.SampledFrom([]string{"assistant", "call"}).Draw(t, label+" tag"), "id": id, "text": drawText(t, label+" text", heldText)}
	if rapid.Bool().Draw(t, label+" entry") {
		row["entry"] = rapid.IntRange(1, 3).Draw(t, label+" entry at")
	}
	if rapid.Bool().Draw(t, label+" streaming") {
		row["streaming"] = true
	}
	if rapid.Bool().Draw(t, label+" output") {
		heldOutput, _ := held["output"].(map[string]any)
		heldOutputText, _ := heldOutput["text"].(string)
		output := map[string]any{"text": drawText(t, label+" output text", heldOutputText)}
		if rapid.Bool().Draw(t, label+" truncated") {
			output["truncated"] = true
		}
		row["output"] = output
	}
	if rapid.Bool().Draw(t, label+" calls") {
		row["calls"] = map[string]any{"read": rapid.IntRange(0, 2).Draw(t, label+" reads")}
	}
	return row
}

func drawText(t *rapid.T, label, held string) string {
	if held != "" && rapid.Bool().Draw(t, label+" grows") {
		return held + rapid.SampledFrom([]string{"", " more", "é"}).Draw(t, label+" growth")
	}
	return rapid.SampledFrom([]string{"", "a", "ab", "b", "héllo"}).Draw(t, label)
}

func mustLoad(load []byte, err error) []byte {
	if err != nil {
		panic(err)
	}
	return load
}

func decodeLoad(t interface{ Fatalf(string, ...any) }, load []byte) map[string]any {
	var items []map[string]any
	if err := json.Unmarshal(load, &items); err != nil || len(items) != 1 {
		t.Fatalf("a load is one item: %s (%v)", load, err)
	}
	return items[0]
}
