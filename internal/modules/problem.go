package modules

import (
	"errors"
	"fmt"
	"strings"
)

// A Problem keeps a module's folder from running. File is a path in the folder; File and Line are
// empty when they are not known.
type Problem struct {
	File string `json:"file"`
	Line int    `json:"line"`
	Text string `json:"text"`
}

func (p Problem) String() string {
	switch {
	case p.File == "":
		return p.Text
	case p.Line == 0:
		return p.File + ": " + p.Text
	default:
		return fmt.Sprintf("%s:%d: %s", p.File, p.Line, p.Text)
	}
}

func refusedFor(code, reason, separator string, problems []Problem) *Refusal {
	lines := make([]string, len(problems))
	for i, problem := range problems {
		lines[i] = problem.String()
	}
	return &Refusal{Code: code, Message: reason + strings.Join(lines, separator), Problems: problems}
}

func badManifest(problems []Problem) *Refusal {
	return refusedFor(CodeBadManifest, "", "; ", problems)
}

func inManifest(texts []string) []Problem {
	problems := make([]Problem, len(texts))
	for i, text := range texts {
		problems[i] = Problem{File: ManifestName, Text: text}
	}
	return problems
}

// problemsOf is what err says is wrong with a folder: each problem of a refusal that lists them,
// or err itself, so a folder attn could not take never looks fine.
func problemsOf(err error) []Problem {
	if err == nil {
		return nil
	}
	var refusal *Refusal
	if errors.As(err, &refusal) && len(refusal.Problems) > 0 {
		return refusal.Problems
	}
	return []Problem{{Text: err.Error()}}
}
