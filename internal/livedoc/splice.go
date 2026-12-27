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

func throughDelete(at int, d Splice) int {
	switch {
	case at <= d.At:
		return at
	case at < d.At+d.Del:
		return d.At
	}
	return at - d.Del
}
