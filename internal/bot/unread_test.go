package bot

import "testing"

func TestAVersionFromBeforeAttnKeptItsMakerCountsAsTheBots(t *testing.T) {
	kept := []Version{{Version: 1, Text: "a"}, {Version: 2, Text: "a\nX"}, {Version: 3, Text: "a", MadeBy: ByUser, RestoredFrom: new(int)}}
	if unread, due := UnreadChange(kept[:2], 1); due {
		t.Fatalf("a version of an unknown maker is told as %+v, want nothing told", unread)
	}
	if unread, due := UnreadChange(kept, 2); !due || unread.Reverted || len(unread.TakenOut) != 1 {
		t.Fatalf("a Revert of a version of an unknown maker is told as %+v (%v), want the line, and not that it was the bot's change", unread, due)
	}
}
