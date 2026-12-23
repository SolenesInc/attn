package timeline

import (
	"bytes"
	"encoding/json"
	"reflect"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
)

type Op []any

func Diff(before, after Timeline) []Op {
	var ops []Op
	old, now := before.Rows, after.Rows
	head := 0
	for head < len(old) && head < len(now) && old[head].ID == now[head].ID {
		head++
	}
	tail := 0
	for tail < len(old)-head && tail < len(now)-head && old[len(old)-1-tail].ID == now[len(now)-1-tail].ID {
		tail++
	}
	change := func(index int, held, next Row) {
		if bytes.Equal(held.JSON, next.JSON) {
			return
		}
		ops = within(ops, []any{"rows", index}, decode(held.JSON), decode(next.JSON))
	}
	for i := tail; i > 0; i-- {
		change(len(old)-i, old[len(old)-i], now[len(now)-i])
	}
	pairs := matched(old[head:len(old)-tail], now[head:len(now)-tail])
	oldEnd, nowEnd := len(old)-tail, len(now)-tail
	for i := len(pairs) - 1; i >= -1; i-- {
		pair := [2]int{-1, -1}
		if i >= 0 {
			pair = pairs[i]
		}
		oldFrom, nowFrom := head+pair[0]+1, head+pair[1]+1
		if oldEnd > oldFrom || nowEnd > nowFrom {
			items := make([]any, 0, nowEnd-nowFrom)
			for _, r := range now[nowFrom:nowEnd] {
				items = append(items, r.JSON)
			}
			ops = append(ops, Op{"p", []any{"rows"}, oldFrom, oldEnd - oldFrom, items})
		}
		if pair[0] >= 0 {
			change(head+pair[0], old[head+pair[0]], now[head+pair[1]])
		}
		oldEnd, nowEnd = head+pair[0], head+pair[1]
	}
	for i := head - 1; i >= 0; i-- {
		change(i, old[i], now[i])
	}
	if before.Before != after.Before {
		if after.Before == 0 {
			ops = append(ops, Op{"d", []any{"before"}})
		} else {
			ops = append(ops, Op{"s", []any{"before"}, after.Before})
		}
	}
	beforeState, afterState := before.State, after.State
	beforeCmds, afterCmds := beforeState.Commands, afterState.Commands
	beforeState.Commands, afterState.Commands = nil, nil
	ops = within(ops, []any{"state"}, encode(beforeState), encode(afterState))
	if !equalCommands(beforeCmds, afterCmds) {
		if len(afterCmds) == 0 {
			ops = append(ops, Op{"d", []any{"state", "commands"}})
		} else {
			ops = append(ops, Op{"s", []any{"state", "commands"}, afterCmds})
		}
	}
	return ops
}

func equalCommands(a, b []protocol.ChatSlashCommand) bool {
	if len(a) != len(b) {
		return false
	}
	if len(a) == 0 || &a[0] == &b[0] {
		return true
	}
	for i := range a {
		if a[i].Name != b[i].Name ||
			protocol.Deref(a[i].Kind) != protocol.Deref(b[i].Kind) ||
			protocol.Deref(a[i].Description) != protocol.Deref(b[i].Description) ||
			protocol.Deref(a[i].Hint) != protocol.Deref(b[i].Hint) {
			return false
		}
	}
	return true
}

func matched(old, now []Row) [][2]int {
	places := make(map[string]int, len(old))
	for i, r := range old {
		places[r.ID] = i
	}
	var pairs [][2]int
	next := 0
	for column, r := range now {
		if place, ok := places[r.ID]; ok && place >= next {
			pairs = append(pairs, [2]int{place, column})
			next = place + 1
		}
	}
	return pairs
}

func within(ops []Op, path []any, before, after map[string]any) []Op {
	at := func(key string) []any { return append(slices.Clip(path), key) }
	for _, key := range sortedKeys(before) {
		if _, ok := after[key]; !ok {
			ops = append(ops, Op{"d", at(key)})
		}
	}
	for _, key := range sortedKeys(after) {
		value := after[key]
		held, had := before[key]
		if had && reflect.DeepEqual(held, value) {
			continue
		}
		heldText, heldIsText := held.(string)
		text, isText := value.(string)
		heldMap, heldIsMap := held.(map[string]any)
		valueMap, isMap := value.(map[string]any)
		switch {
		case heldIsText && isText && heldText != "" && strings.HasPrefix(text, heldText):
			ops = append(ops, Op{"a", at(key), text[len(heldText):]})
		case heldIsMap && isMap:
			ops = within(ops, at(key), heldMap, valueMap)
		default:
			ops = append(ops, Op{"s", at(key), value})
		}
	}
	return ops
}

func sortedKeys(m map[string]any) []string {
	keys := make([]string, 0, len(m))
	for key := range m {
		keys = append(keys, key)
	}
	slices.Sort(keys)
	return keys
}

func decode(raw json.RawMessage) map[string]any {
	var m map[string]any
	_ = json.Unmarshal(raw, &m)
	return m
}

func encode(v any) map[string]any {
	raw, _ := json.Marshal(v)
	return decode(raw)
}
