package portdriver

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/claudesdk/transcripts"
	"github.com/victorarias/attn/internal/sdkparity"
)

// Transcript runs a transcript case on the port, with the case's files under root.
func Transcript(c sdkparity.TranscriptCase, root string) (sdkparity.TranscriptAnswer, error) {
	options, err := c.Place(root)
	if err != nil {
		return sdkparity.TranscriptAnswer{}, err
	}
	answer, err := runTranscript(c, options, root)
	if err := errors.Join(err, c.Unlock(root)); err != nil {
		return sdkparity.TranscriptAnswer{}, err
	}
	answer.Folders, err = c.MadeFolders(root)
	return answer, err
}

func runTranscript(c sdkparity.TranscriptCase, options json.RawMessage, root string) (sdkparity.TranscriptAnswer, error) {
	binary := os.Getenv(envTranscripts)
	if binary == "" {
		return call(c, options, root)
	}
	started := time.Now()
	a, paths, err := rustTranscript(binary, c, options, root)
	stampCreated(a.Created, paths, started)
	return a, err
}

func stampCreated(created []sdkparity.CreatedFile, paths []string, started time.Time) {
	for i, path := range paths {
		if info, err := os.Lstat(path); err == nil {
			created[i].Time = sdkparity.GivenTime(info.ModTime(), started)
		}
	}
}

func call(c sdkparity.TranscriptCase, options json.RawMessage, root string) (sdkparity.TranscriptAnswer, error) {
	switch c.Call {
	case "copyTranscriptForFork":
		return transcriptCopy(c, options)
	case "copySubagentsForFork":
		return subagentsCopy(c, options, root)
	case "readUsageStats":
		return usageStats(c, options, root)
	default:
		return sdkparity.TranscriptAnswer{}, fmt.Errorf("no transcript case calls %s", c.Call)
	}
}

type closeBuffer struct{ bytes.Buffer }

func (*closeBuffer) Close() error { return nil }

func transcriptCopy(c sdkparity.TranscriptCase, options json.RawMessage) (sdkparity.TranscriptAnswer, error) {
	var o transcripts.ForkCopyOptions
	if err := json.Unmarshal(options, &o); err != nil {
		return sdkparity.TranscriptAnswer{}, err
	}
	var out closeBuffer
	result, err := transcripts.CopyTranscriptForFork(bytes.NewReader(c.Source), &out, o)
	a := sdkparity.TranscriptAnswer{Output: out.Bytes()}
	return settle(a, result, err)
}

func subagentsCopy(c sdkparity.TranscriptCase, options json.RawMessage, root string) (sdkparity.TranscriptAnswer, error) {
	var o transcripts.SubagentCopyOptions
	if err := json.Unmarshal(options, &o); err != nil {
		return sdkparity.TranscriptAnswer{}, err
	}
	started := time.Now()
	portable := func(s string) string { return strings.ReplaceAll(s, root, "<root>") }
	var a sdkparity.TranscriptAnswer
	var paths []string
	o.CreateFile = func(folder, name, content string) error {
		if slices.Contains(c.Refuse, name) {
			return syscall.EACCES
		}
		a.Created = append(a.Created, sdkparity.CreatedFile{Folder: portable(folder), Name: name, Content: []byte(content)})
		paths = append(paths, filepath.Join(folder, name))
		if slices.Contains(c.Lose, name) {
			return nil
		}
		return os.WriteFile(filepath.Join(folder, name), []byte(content), 0o600)
	}
	o.Warn = func(message string) { a.Warnings = append(a.Warnings, portable(message)) }
	transcripts.CopySubagentsForFork(o)
	stampCreated(a.Created, paths, started)
	return a, nil
}

func usageStats(c sdkparity.TranscriptCase, options json.RawMessage, root string) (sdkparity.TranscriptAnswer, error) {
	var o transcripts.UsageStatsOptions
	if err := json.Unmarshal(options, &o); err != nil {
		return sdkparity.TranscriptAnswer{}, err
	}
	zone, err := time.LoadLocation(c.TimeZone)
	if err != nil {
		return sdkparity.TranscriptAnswer{}, err
	}
	now, err := time.Parse(time.RFC3339, c.Now)
	if err != nil {
		return sdkparity.TranscriptAnswer{}, fmt.Errorf("the case's now: %w", err)
	}
	result, err := transcripts.ReadUsageStats(root, now.In(zone), o)
	return settle(sdkparity.TranscriptAnswer{}, result, err)
}

func settle(a sdkparity.TranscriptAnswer, result any, err error) (sdkparity.TranscriptAnswer, error) {
	if err != nil {
		a.Error = json.RawMessage(`{"name":"Error"}`)
		return a, nil
	}
	data, err := json.Marshal(result)
	a.Result = data
	return a, err
}
