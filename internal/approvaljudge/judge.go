//go:build (darwin && arm64) || (linux && amd64) || (linux && arm64)

package approvaljudge

/*
#include <stddef.h>
#include <stdint.h>
typedef struct { uint8_t *ptr; size_t len; } attn_linked_buf;
attn_linked_buf attn_approval_judge(const uint8_t *in, size_t len);
*/
import "C"

import (
	"github.com/victorarias/attn/internal/linked"
)

const (
	Shell = "shell"
	Fetch = "fetch"
)

type Call struct {
	Tool    string
	Command string
	URL     string
}

type Rule struct {
	Tool    string
	Pattern string
}

type Verdict struct {
	Rule     *Rule
	Commands [][]string
	Choices  [][]int
	Pick     int
}

const allowed = 0

func Judge(call Call, rules []Rule) (Verdict, error) {
	in := linked.AppendString(nil, call.Tool)
	in = linked.AppendString(in, call.Command)
	in = linked.AppendString(in, call.URL)
	in = linked.AppendUint32(in, len(rules))
	for _, rule := range rules {
		in = linked.AppendString(in, rule.Tool)
		in = linked.AppendString(in, rule.Pattern)
	}
	out, err := judgeFrame(in)
	if err != nil {
		return Verdict{}, err
	}
	r := linked.NewReader(out)
	if r.Uint32() == allowed {
		return Verdict{Rule: &rules[r.Uint32()]}, nil
	}
	commands := make([][]string, r.Uint32())
	for i := range commands {
		commands[i] = make([]string, r.Uint32())
		for j := range commands[i] {
			commands[i][j] = r.String()
		}
	}
	choices := make([][]int, r.Uint32())
	for i := range choices {
		choices[i] = make([]int, len(commands))
		for j := range choices[i] {
			choices[i][j] = r.Uint32()
		}
	}
	return Verdict{Commands: commands, Choices: choices, Pick: r.Uint32()}, nil
}

func judgeFrame(in []byte) ([]byte, error) {
	return linked.Call(C.attn_approval_judge, in)
}
