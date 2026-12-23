package bot

import (
	"slices"

	"github.com/victorarias/attn/internal/textdiff"
)

// Unread is what others changed in a bot's instructions since the version that its agent last had.
type Unread struct {
	// Reverted is one Revert by the user of the bot's own last change, with nothing else changed by others.
	Reverted bool
	// Unlisted is a change whose lines cannot be told, as attn no longer keeps the version that the agent last had.
	Unlisted bool
	TakenOut []string
	PutIn    []string
}

func (v Version) madeByOther() bool { return v.MadeBy == ByUser || v.MadeBy == ByAgent }

// UnreadChange is what to tell an agent that last had version had of the instructions, false for nothing. Kept are the
// versions of the instructions that attn keeps, oldest first.
func UnreadChange(kept []Version, had int) (Unread, bool) {
	since := slices.IndexFunc(kept, func(v Version) bool { return v.Version > had })
	if since < 0 {
		return Unread{}, false
	}
	later := kept[since:]
	if since == 0 && (had > 0 || later[0].Version > 1) {
		return Unread{Unlisted: true}, slices.ContainsFunc(later, Version.madeByOther)
	}
	read := Version{}
	if since > 0 {
		read = kept[since-1]
	}
	versions := []textdiff.Version{{Text: read.Text, Own: true}}
	for _, v := range later {
		versions = append(versions, textdiff.Version{Text: v.Text, Own: !v.madeByOther()})
	}
	takenOut, putIn := textdiff.Standing(versions)
	newest, before := later[len(later)-1], later[:len(later)-1]
	undone := read
	if len(before) > 0 {
		undone = before[len(before)-1]
	}
	reverted := newest.MadeBy == ByUser && newest.RestoredFrom != nil && undone.MadeBy == ByBot && !slices.ContainsFunc(before, Version.madeByOther)
	return Unread{Reverted: reverted, TakenOut: takenOut, PutIn: putIn}, len(takenOut)+len(putIn) > 0
}
