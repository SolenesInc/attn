package statemarker

import (
	"testing"
)

func TestParse(t *testing.T) {
	cases := map[string]struct {
		state string
		fails bool
	}{
		"nothing to see here":                                        {"", false},
		"done\n\n<!-- attn:state=idle -->":                           {"idle", false},
		"<!--attn:state=waiting_input-->":                            {"waiting_input", false},
		"<!--   attn:state=IDLE   -->":                               {"idle", false},
		"<!-- attn:state=idle --> <!-- attn:state=waiting_input -->": {"waiting_input", false},
		"<!-- attn:state=pending_approval -->":                       {"", true},
		"<!-- attn:state=parked -->":                                 {"", true},
		"<!-- attn:state -->":                                        {"", false},
	}
	for text, want := range cases {
		state, err := Parse(text)
		if (err != nil) != want.fails {
			t.Errorf("Parse(%q) error = %v, want failure %v", text, err, want.fails)
			continue
		}
		if state != want.state {
			t.Errorf("Parse(%q) = %q, want %q", text, state, want.state)
		}
	}
}

func TestStrip(t *testing.T) {
	cases := map[string]string{
		"done\n\n<!-- attn:state=idle -->":                       "done",
		"<!-- attn:state=waiting_input -->":                      "",
		"plain reply":                                            "plain reply",
		"<!-- attn:state=idle --> then <!-- attn:state=idle -->": " then",
	}
	for text, want := range cases {
		if got := Strip(text); got != want {
			t.Errorf("Strip(%q) = %q, want %q", text, got, want)
		}
	}
}
