package sdkparity

import (
	"cmp"
	"encoding/json"
	"fmt"
	"maps"
	"slices"
)

// Breaks lists what went wrong between the caller and the CLI in one run, one entry per occurrence: each control
// request answered with an error or never answered nor cancelled, each error the query, startup or a call ended
// with, and each result the CLI reported as an error. On a CLI newer than the pin, the port and the reference can
// fail alike, so parity alone cannot see a break there; a break the pinned recording lacks can (D17).
func Breaks(r Recording) []string {
	type request struct {
		proc int
		id   string
	}
	asked := map[request]string{}
	from := map[request]string{}
	settled := map[request]bool{}
	var breaks []string
	for _, e := range r.Wire {
		if e.Line == nil || (e.Dir != DirIn && e.Dir != DirOut) {
			continue
		}
		var frame struct {
			Type      string `json:"type"`
			RequestID string `json:"request_id"`
			Request   struct {
				Subtype string `json:"subtype"`
			} `json:"request"`
			Response struct {
				Subtype   string `json:"subtype"`
				RequestID string `json:"request_id"`
			} `json:"response"`
			Subtype string `json:"subtype"`
			IsError bool   `json:"is_error"`
		}
		if json.Unmarshal(e.Line, &frame) != nil {
			continue
		}
		switch frame.Type {
		case "control_request":
			req := request{e.Proc, frame.RequestID}
			asked[req] = frame.Request.Subtype
			from[req] = map[string]string{DirIn: "SDK", DirOut: "CLI"}[e.Dir]
		case "control_cancel_request":
			settled[request{e.Proc, frame.RequestID}] = true
		case "control_response":
			req := request{e.Proc, frame.Response.RequestID}
			settled[req] = true
			if frame.Response.Subtype == "error" {
				breaks = append(breaks, fmt.Sprintf("the %s answered %s with an error", map[string]string{DirIn: "SDK", DirOut: "CLI"}[e.Dir], asked[req]))
			}
		case "result":
			if e.Dir == DirOut && frame.IsError {
				breaks = append(breaks, "the CLI reported an error result "+frame.Subtype)
			}
		}
	}
	for _, req := range slices.SortedFunc(maps.Keys(asked), func(a, b request) int {
		return cmp.Or(cmp.Compare(a.proc, b.proc), cmp.Compare(a.id, b.id))
	}) {
		if !settled[req] {
			answerer := map[string]string{"SDK": "CLI", "CLI": "SDK"}[from[req]]
			breaks = append(breaks, fmt.Sprintf("the %s never answered %s", answerer, asked[req]))
		}
	}
	for _, line := range r.Errors {
		var e struct {
			Source string `json:"source"`
			Name   string `json:"name"`
		}
		if json.Unmarshal(line, &e) == nil {
			breaks = append(breaks, fmt.Sprintf("%s ended with %s", e.Source, e.Name))
		}
	}
	return breaks
}

// NewBreaks lists each break got holds more often than want, with both counts.
func NewBreaks(want, got Recording) []string {
	count := func(r Recording) map[string]int {
		n := map[string]int{}
		for _, b := range Breaks(r) {
			n[b]++
		}
		return n
	}
	w, g := count(want), count(got)
	var added []string
	for _, b := range slices.Sorted(maps.Keys(g)) {
		if g[b] > w[b] {
			added = append(added, fmt.Sprintf("%s (%d in this run, %d in the recording)", b, g[b], w[b]))
		}
	}
	return added
}
