// Package portdriver runs the example programs of rust/attn-claude-sdk, which drive the port as the reference is driven.
package portdriver

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// Transcript runs a transcript case on binary, a build of the port's transcript_call example, with the case's files
// under root.
func Transcript(binary string, c sdkparity.TranscriptCase, root string) (sdkparity.TranscriptAnswer, error) {
	options, err := c.Place(root)
	if err != nil {
		return sdkparity.TranscriptAnswer{}, err
	}
	started := time.Now()
	answer, paths, err := call(binary, c, options, root)
	for i, path := range paths {
		if info, err := os.Lstat(path); err == nil {
			answer.Created[i].Time = sdkparity.GivenTime(info.ModTime(), started)
		}
	}
	if err := errors.Join(err, c.Unlock(root)); err != nil {
		return sdkparity.TranscriptAnswer{}, err
	}
	answer.Folders, err = c.MadeFolders(root)
	return answer, err
}

type request struct {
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

type reply struct {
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

func call(binary string, c sdkparity.TranscriptCase, options json.RawMessage, root string) (sdkparity.TranscriptAnswer, []string, error) {
	in, err := json.Marshal(request{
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
	var done reply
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
