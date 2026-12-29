package sdkparity

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"golang.org/x/sys/unix"
)

// TranscriptCase is one call of an SDK function that reads transcripts without Claude Code: the made-up transcripts it
// got, and what the reference made of them.
type TranscriptCase struct {
	Call    string          `json:"call"`
	Options json.RawMessage `json:"options,omitempty"`
	// Source is the stream copyTranscriptForFork reads.
	Source Lines `json:"source,omitempty"`
	// Files are written under the case's own folder, which "<root>" in Options names.
	Files map[string]Lines `json:"files,omitempty"`
	// Times are when files, links and folders were written; one it does not name has transcriptTime, and a link linkTime.
	Times map[string]time.Time `json:"times,omitempty"`
	// Links are symbolic links and what each points to, both under the case's own folder.
	Links map[string]string `json:"links,omitempty"`
	// Modes are the permissions of files and folders, in octal; the call runs with them.
	Modes map[string]string `json:"modes,omitempty"`
	// Refuse names the files createFile fails for, and Lose those it says it wrote and did not.
	Refuse []string `json:"refuse,omitempty"`
	Lose   []string `json:"lose,omitempty"`
	// Now and TimeZone fix the day the function counts from.
	Now      string           `json:"now,omitempty"`
	TimeZone string           `json:"timeZone,omitempty"`
	Want     TranscriptAnswer `json:"want"`
}

type TranscriptAnswer struct {
	Result  json.RawMessage `json:"result,omitempty"`
	Error   json.RawMessage `json:"error,omitempty"`
	Output  Lines           `json:"output,omitempty"`
	Created []CreatedFile   `json:"created,omitempty"`
	// Folders are those the call made, with their permissions in octal.
	Folders  map[string]string `json:"folders,omitempty"`
	Warnings []string          `json:"warnings,omitempty"`
}

type CreatedFile struct {
	Folder  string `json:"folder"`
	Name    string `json:"name"`
	Content Lines  `json:"content"`
	// Time is the file's own when the call gave it one, and empty when it is that of the write.
	Time string `json:"time,omitempty"`
}

// GivenTime is the time a call gave a file it wrote after started.
func GivenTime(modified, started time.Time) string {
	if !modified.Before(started.Add(-time.Hour)) {
		return ""
	}
	return modified.UTC().Format("2006-01-02T15:04:05.000Z")
}

var (
	transcriptTime = time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	linkTime       = time.Date(2025, 1, 1, 0, 0, 0, 0, time.UTC)
)

// Lines is a transcript's bytes, written to read well in a case file. Each element is a line: a JSON object stands for
// its compact text, and a string for itself. {"$text": "..."} and {"$bytes": "<base64>"} have no newline added.
type Lines []byte

type rawLine struct {
	Text  string `json:"$text,omitempty"`
	Bytes []byte `json:"$bytes,omitempty"`
}

func holdsRawKey(line []byte) bool {
	return bytes.Contains(line, []byte("$text")) || bytes.Contains(line, []byte("$bytes"))
}

func (l *Lines) UnmarshalJSON(data []byte) error {
	var elements []json.RawMessage
	if err := json.Unmarshal(data, &elements); err != nil {
		return err
	}
	var out bytes.Buffer
	for _, e := range elements {
		var text string
		if json.Unmarshal(e, &text) == nil {
			out.WriteString(text + "\n")
			continue
		}
		if holdsRawKey(e) {
			var raw rawLine
			if err := json.Unmarshal(e, &raw); err != nil {
				return err
			}
			out.WriteString(raw.Text)
			out.Write(raw.Bytes)
			continue
		}
		if err := json.Compact(&out, e); err != nil {
			return err
		}
		out.WriteByte('\n')
	}
	*l = out.Bytes()
	return nil
}

func (l Lines) MarshalJSON() ([]byte, error) {
	elements := []json.RawMessage{}
	for rest := []byte(l); len(rest) > 0; {
		line, after, whole := bytes.Cut(rest, []byte("\n"))
		rest = after
		var element any = string(line)
		var compact bytes.Buffer
		switch {
		case !whole && utf8.Valid(line):
			element = rawLine{Text: string(line)}
		case !whole:
			element = rawLine{Bytes: line}
		case !utf8.Valid(line):
			element = rawLine{Bytes: append(bytes.Clone(line), '\n')}
		case bytes.HasPrefix(line, []byte("{")) && !holdsRawKey(line) && json.Compact(&compact, line) == nil && bytes.Equal(compact.Bytes(), line):
			element = json.RawMessage(line)
		}
		data, err := marshalPlain(element)
		if err != nil {
			return nil, err
		}
		elements = append(elements, data)
	}
	return marshalPlain(elements)
}

func marshalPlain(v any) ([]byte, error) {
	var b bytes.Buffer
	enc := json.NewEncoder(&b)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		return nil, err
	}
	return bytes.TrimSuffix(b.Bytes(), []byte("\n")), nil
}

func ReadTranscriptCase(data []byte) (TranscriptCase, error) {
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.DisallowUnknownFields()
	var c TranscriptCase
	return c, dec.Decode(&c)
}

// Encode is the case file's text.
func (c TranscriptCase) Encode() ([]byte, error) {
	data, err := marshalPlain(c)
	if err != nil {
		return nil, err
	}
	var out bytes.Buffer
	if err := json.Indent(&out, data, "", "  "); err != nil {
		return nil, err
	}
	out.WriteByte('\n')
	return out.Bytes(), nil
}

// Place writes the case's files under root and returns its options with root in them. Unlock gives a root back the
// permissions that removing it takes.
func (c TranscriptCase) Place(root string) (json.RawMessage, error) {
	for name, lines := range c.Files {
		if !filepath.IsLocal(name) {
			return nil, fmt.Errorf("a case's file stays under its folder: %s", name)
		}
		path := filepath.Join(root, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			return nil, err
		}
		if err := os.WriteFile(path, lines, 0o600); err != nil {
			return nil, err
		}
	}
	for _, name := range slices.Sorted(maps.Keys(c.Links)) {
		target := c.Links[name]
		if !filepath.IsLocal(name) || !filepath.IsLocal(target) {
			return nil, fmt.Errorf("a case's link stays under its folder: %s", name)
		}
		path := filepath.Join(root, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			return nil, err
		}
		if err := os.Symlink(filepath.Join(root, target), path); err != nil {
			return nil, err
		}
	}
	times := map[string]time.Time{}
	for name := range c.Files {
		times[name] = transcriptTime
	}
	for name := range c.Links {
		times[name] = linkTime
	}
	maps.Copy(times, c.Times)
	for name, written := range times {
		at := unix.NsecToTimeval(written.UnixNano())
		if err := unix.Lutimes(filepath.Join(root, name), []unix.Timeval{at, at}); err != nil {
			return nil, fmt.Errorf("the time of %s: %w", name, err)
		}
	}
	for _, name := range slices.Backward(slices.Sorted(maps.Keys(c.Modes))) {
		bits, err := strconv.ParseUint(c.Modes[name], 8, 32)
		if err != nil {
			return nil, fmt.Errorf("the mode of %s: %w", name, err)
		}
		if err := os.Chmod(filepath.Join(root, name), os.FileMode(bits)); err != nil {
			return nil, err
		}
	}
	options := string(c.Options)
	if options == "" {
		options = "{}"
	}
	return json.RawMessage(strings.ReplaceAll(options, "<root>", root)), nil
}

func (c TranscriptCase) Unlock(root string) error {
	for _, name := range slices.Sorted(maps.Keys(c.Modes)) {
		if err := os.Chmod(filepath.Join(root, name), 0o700); err != nil {
			return err
		}
	}
	return nil
}

// MadeFolders are the folders under root that Place did not make.
func (c TranscriptCase) MadeFolders(root string) (map[string]string, error) {
	placed := map[string]bool{".": true}
	for _, name := range slices.Concat(slices.Collect(maps.Keys(c.Files)), slices.Collect(maps.Keys(c.Links))) {
		for folder := filepath.Dir(filepath.Clean(name)); !placed[folder]; folder = filepath.Dir(folder) {
			placed[folder] = true
		}
	}
	var made map[string]string
	err := filepath.WalkDir(root, func(path string, e fs.DirEntry, err error) error {
		if err != nil || !e.IsDir() {
			return err
		}
		name, err := filepath.Rel(root, path)
		if err != nil || placed[name] {
			return err
		}
		info, err := e.Info()
		if err != nil {
			return err
		}
		if made == nil {
			made = map[string]string{}
		}
		made["<root>/"+name] = strconv.FormatUint(uint64(info.Mode().Perm()), 8)
		return nil
	})
	return made, err
}

// Difference is the first part of got that is not want's, byte for byte but for the order of a result's keys, or "".
func (want TranscriptAnswer) Difference(got TranscriptAnswer) string {
	for _, part := range []struct {
		name      string
		want, got any
	}{
		{"error", want.Error, got.Error}, {"result", want.Result, got.Result}, {"output", want.Output, got.Output},
		{"created", want.Created, got.Created}, {"folders", want.Folders, got.Folders}, {"warnings", want.Warnings, got.Warnings},
	} {
		w, g := comparable(part.want), comparable(part.got)
		if w != g {
			return fmt.Sprintf("%s\n want %s\n  got %s", part.name, w, g)
		}
	}
	return ""
}

func comparable(v any) string {
	data, err := marshalPlain(v)
	if err != nil {
		return err.Error()
	}
	if raw, ok := v.(json.RawMessage); ok && len(raw) > 0 {
		var parsed any
		dec := json.NewDecoder(bytes.NewReader(raw))
		dec.UseNumber()
		if dec.Decode(&parsed) == nil {
			data, _ = marshalPlain(parsed)
		}
	}
	return string(data)
}

// NamesDifferOnlyInCase reports whether two entries in c.Files collide on a case-insensitive filesystem (such as
// macOS APFS).
func (c TranscriptCase) NamesDifferOnlyInCase() bool {
	folded := map[string]bool{}
	for name := range c.Files {
		folded[strings.ToLower(name)] = true
	}
	return len(folded) < len(c.Files)
}
