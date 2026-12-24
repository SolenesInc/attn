package portdriver

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os/exec"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/sdkparity"
)

// envTranscripts names the Rust port's transcript_call binary. With it set, Transcript runs a case there instead.
const envTranscripts = "ATTN_CLAUDESDK_TRANSCRIPTS"

type rustCall struct {
	Call     string          `json:"call"`
	Options  json.RawMessage `json:"options"`
	Root     string          `json:"root"`
	Source   byteArray       `json:"source"`
	Refuse   []string        `json:"refuse"`
	Lose     []string        `json:"lose"`
	Now      string          `json:"now"`
	TimeZone string          `json:"timeZone"`
}

type byteArray []byte

func (b byteArray) MarshalJSON() ([]byte, error) {
	numbers := make([]int, len(b))
	for i, c := range b {
		numbers[i] = int(c)
	}
	return json.Marshal(numbers)
}

type rustDone struct {
	Result  json.RawMessage `json:"result"`
	Failed  bool            `json:"failed"`
	Output  []int           `json:"output"`
	Created []struct {
		Folder  string `json:"folder"`
		Name    string `json:"name"`
		Content []int  `json:"content"`
	} `json:"created"`
	Warnings []string `json:"warnings"`
}

func toBytes(numbers []int) []byte {
	var b []byte
	for _, n := range numbers {
		b = append(b, byte(n))
	}
	return b
}

func rustTranscript(binary string, c sdkparity.TranscriptCase, options json.RawMessage, root string) (sdkparity.TranscriptAnswer, []string, error) {
	in, err := json.Marshal(rustCall{
		Call: c.Call, Options: options, Root: root, Source: byteArray(c.Source),
		Refuse: append([]string{}, c.Refuse...), Lose: append([]string{}, c.Lose...),
		Now: c.Now, TimeZone: c.TimeZone,
	})
	if err != nil {
		return sdkparity.TranscriptAnswer{}, nil, err
	}
	cmd := exec.Command(binary)
	cmd.Stdin = bytes.NewReader(in)
	var out, stderr bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &stderr
	if err := cmd.Run(); err != nil {
		return sdkparity.TranscriptAnswer{}, nil, fmt.Errorf("%s: %w: %s", binary, err, stderr.String())
	}
	var done rustDone
	if err := json.Unmarshal(out.Bytes(), &done); err != nil {
		return sdkparity.TranscriptAnswer{}, nil, err
	}
	portable := func(s string) string { return strings.ReplaceAll(s, root, "<root>") }
	a := sdkparity.TranscriptAnswer{Output: toBytes(done.Output)}
	if done.Failed {
		a.Error = json.RawMessage(`{"name":"Error"}`)
	}
	if string(done.Result) != "null" {
		a.Result = done.Result
	}
	var paths []string
	for _, f := range done.Created {
		a.Created = append(a.Created, sdkparity.CreatedFile{Folder: portable(f.Folder), Name: f.Name, Content: toBytes(f.Content)})
		paths = append(paths, filepath.Join(f.Folder, f.Name))
	}
	for _, w := range done.Warnings {
		a.Warnings = append(a.Warnings, portable(w))
	}
	return a, paths, nil
}
