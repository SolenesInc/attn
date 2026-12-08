package fakeagent

import (
	"embed"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path"
	"strings"
)

// The chat harnesses the fake plays a recorded journal for.
const (
	Agy      = Harness("agy")
	OpenCode = Harness("opencode")
	Pi       = Harness("pi")
)

//go:embed journals/*.journal
var recordedJournals embed.FS

// recordedACPAgents are the harness commands the fake plays attn's own journal of a real agent for, by the name it
// runs under.
var recordedACPAgents = map[string]string{"agy": "agy.journal", "opencode": "opencode.journal", "pi-acp": "pi.journal"}

func runRecordedACP(journal string) int {
	data, err := recordedJournals.ReadFile(path.Join("journals", journal))
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", journal, err)
		return 1
	}
	script, err := parseACPJournal(journal, data)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", journal, err)
		return 1
	}
	cfg, err := loadConfig(programDir())
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", journal, err)
		return 1
	}
	control, err := dialControl(cfg, nil)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", journal, err)
		return 1
	}
	a := &scriptedACP{control: control.start()}
	return playACP(os.Stdin, os.Stdout, io.Discard, script, func(line acpLine) {
		if read, ok := sessionRead(line); ok {
			a.tell(read)
		}
	})
}

// sessionRead is the session call a line is, as the kit hears of it from a scripted agent.
func sessionRead(l acpLine) (ACPRead, bool) {
	switch l.Method {
	case "session/new", "session/resume", "session/load":
		var p acpSessionParams
		_ = json.Unmarshal(l.Params, &p)
		return p.read(l.Method), true
	case "session/prompt":
		var p struct {
			Prompt []struct {
				Text string `json:"text"`
			} `json:"prompt"`
		}
		_ = json.Unmarshal(l.Params, &p)
		var words []string
		for _, block := range p.Prompt {
			words = append(words, block.Text)
		}
		return ACPRead{Method: l.Method, Text: strings.Join(words, "")}, true
	case "session/cancel":
		return ACPRead{Method: l.Method}, true
	}
	return ACPRead{}, false
}
