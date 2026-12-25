package livedoc

import "time"

const WriteOutDelay = 700 * time.Millisecond

type Splice struct {
	At  int    `json:"at"`
	Del int    `json:"del,omitempty"`
	Ins string `json:"ins,omitempty"`
}

type Op struct {
	ID      string   `json:"id"`
	Base    int      `json:"base"`
	Client  string   `json:"client"`
	Splices []Splice `json:"splices,omitempty"`
}

func Transform(a, b Op) Op {
	if len(b.Splices) == 0 {
		return a
	}
	a.Splices, _ = transform(deletesAndInserts(a.Splices), deletesAndInserts(b.Splices), a.Client < b.Client)
	return a
}

// TransformBoth moves two operations on one text past each other: a then bAfterA ends in the same text as b then aAfterB.
func TransformBoth(a, b Op) (aAfterB, bAfterA Op) {
	if len(a.Splices) > 0 && len(b.Splices) > 0 {
		a.Splices, b.Splices = transform(deletesAndInserts(a.Splices), deletesAndInserts(b.Splices), a.Client < b.Client)
	}
	return a, b
}

func deletesAndInserts(splices []Splice) []Splice {
	var out []Splice
	for _, s := range splices {
		if s.Del > 0 {
			out = append(out, Splice{At: s.At, Del: s.Del})
		}
		if s.Ins != "" {
			out = append(out, Splice{At: s.At, Ins: s.Ins})
		}
	}
	return out
}

func transform(a, b []Splice, aFirst bool) (aAfterB, bAfterA []Splice) {
	for _, splice := range b {
		pieces := []Splice{splice}
		next := make([]Splice, 0, len(a))
		for _, s := range a {
			var after []Splice
			after, pieces = transformOverPieces(s, pieces, aFirst)
			next = append(next, after...)
		}
		a = next
		bAfterA = append(bAfterA, pieces...)
	}
	return a, bAfterA
}

func transformOverPieces(s Splice, pieces []Splice, aFirst bool) (sAfter, piecesAfter []Splice) {
	sAfter = []Splice{s}
	for _, p := range pieces {
		ps := []Splice{p}
		next := make([]Splice, 0, len(sAfter))
		for _, x := range sAfter {
			var after []Splice
			if len(ps) == 1 {
				after, ps = transformPair(x, ps[0], aFirst)
			} else {
				after, ps = transform([]Splice{x}, ps, aFirst)
			}
			next = append(next, after...)
		}
		sAfter = next
		piecesAfter = append(piecesAfter, ps...)
	}
	return sAfter, piecesAfter
}

func transformPair(a, b Splice, aFirst bool) (aAfterB, bAfterA []Splice) {
	switch {
	case a.Del > 0 && b.Del > 0:
		return afterDelete(a, b), afterDelete(b, a)
	case a.Del > 0:
		return aroundInsert(a, b), []Splice{{At: throughDelete(b.At, a), Ins: b.Ins}}
	case b.Del > 0:
		return []Splice{{At: throughDelete(a.At, b), Ins: a.Ins}}, aroundInsert(b, a)
	case a.At < b.At || a.At == b.At && aFirst:
		return []Splice{a}, []Splice{{At: b.At + len(a.Ins), Ins: b.Ins}}
	}
	return []Splice{{At: a.At + len(b.Ins), Ins: a.Ins}}, []Splice{b}
}

func throughDelete(at int, d Splice) int {
	switch {
	case at <= d.At:
		return at
	case at < d.At+d.Del:
		return d.At
	}
	return at - d.Del
}

func afterDelete(a, d Splice) []Splice {
	start, end := throughDelete(a.At, d), throughDelete(a.At+a.Del, d)
	if end == start {
		return nil
	}
	return []Splice{{At: start, Del: end - start}}
}

func aroundInsert(d, ins Splice) []Splice {
	n := len(ins.Ins)
	switch {
	case ins.At <= d.At:
		return []Splice{{At: d.At + n, Del: d.Del}}
	case ins.At >= d.At+d.Del:
		return []Splice{d}
	}
	return []Splice{{At: d.At, Del: ins.At - d.At}, {At: d.At + n, Del: d.At + d.Del - ins.At}}
}
