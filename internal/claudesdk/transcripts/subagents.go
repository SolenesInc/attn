package transcripts

import (
	"bufio"
	"bytes"
	"cmp"
	"encoding/json"
	"errors"
	"io"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"syscall"
	"time"

	"golang.org/x/sys/unix"

	"github.com/victorarias/attn/internal/claudesdk"
)

// SDK 0.3.356 copied a transcript of 536,870,888 bytes and refused one of 536,870,889.
const maxSubagentTranscript = 512<<20 - 24

type SubagentCopyOptions struct {
	SourceFile string   `json:"sourceFile"`
	ForkFile   string   `json:"forkFile"`
	AgentIDs   []string `json:"agentIds"`
	// CreateFile writes one file of the fork, whose folder is there by then. The copy goes on with the next subagent
	// when it fails.
	CreateFile func(folder, name, content string) error `json:"-"`
	Warn       func(message string)                     `json:"-"`
}

// CopySubagentsForFork copies subagents from a session to its fork: those in AgentIDs, those that the fork's transcript
// launched, and those that they launched. It reads each transcript whole, and gives each copy its source's time.
func CopySubagentsForFork(o SubagentCopyOptions) {
	c := subagentCopy{o: o, from: subagentFolder(o.SourceFile), to: subagentFolder(o.ForkFile), queued: map[string]bool{}, trusted: map[string]bool{}}
	if !c.list() {
		return
	}
	c.first()
	for len(c.queue) > 0 {
		next := c.queue[0]
		c.queue = c.queue[1:]
		c.copy(next)
	}
}

func subagentFolder(transcript string) string {
	return filepath.Join(strings.TrimSuffix(transcript, ".jsonl"), "subagents")
}

type subagentCopy struct {
	o        SubagentCopyOptions
	from, to string
	present  []string        // newest first
	strays   map[string]bool // subagents that a file other than their own two is named for
	queue    []queuedSubagent
	queued   map[string]bool
	trusted  map[string]bool // by the JSON text of the id, as a parentAgentId may be no text
}

// queuedSubagent is a subagent to copy. A nested one was launched by another subagent of the fork.
type queuedSubagent struct {
	id     string
	nested bool
}

var agentID = regexp.MustCompile(`^[A-Za-z0-9_-]*$`)

func transcriptName(id string) string { return "agent-" + id + ".jsonl" }

func metaName(id string) string { return "agent-" + id + ".meta.json" }

// list finds the subagents of the source, and reports whether the copy goes on, as it does without a folder. Any
// file named for one stands for a subagent, and one without a transcript comes last.
func (c *subagentCopy) list() bool {
	for _, folder := range []string{filepath.Dir(c.from), c.from} {
		if info, err := os.Lstat(folder); err == nil && !info.IsDir() {
			return false
		}
	}
	entries, err := os.ReadDir(c.from)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		c.o.Warn("Couldn't list the subagents to copy: " + errorCode(err))
		return false
	}
	c.strays = map[string]bool{}
	written := map[string]time.Time{}
	for _, e := range entries {
		id, ok := strings.CutPrefix(e.Name(), "agent-")
		if !ok {
			continue
		}
		id, _, _ = strings.Cut(id, ".")
		at := written[id]
		if info, err := e.Info(); err == nil && e.Name() == transcriptName(id) {
			at = info.ModTime()
		}
		written[id] = at
		if e.Name() != transcriptName(id) && e.Name() != metaName(id) {
			c.strays[id] = true
		}
	}
	c.present = slices.SortedFunc(maps.Keys(written), func(a, b string) int {
		return cmp.Or(written[b].Compare(written[a]), strings.Compare(transcriptName(a), transcriptName(b)))
	})
	return true
}

func (c *subagentCopy) first() {
	var launched []string
	if slices.ContainsFunc(c.present, func(id string) bool { return !slices.Contains(c.o.AgentIDs, id) }) {
		var err error
		if launched, err = launchedIn(c.o.ForkFile); err != nil {
			c.o.Warn("Couldn't read the fork for its subagents: " + errorCode(err))
		}
	}
	for _, id := range c.present {
		if slices.Contains(c.o.AgentIDs, id) || slices.Contains(launched, id) {
			c.add(id, false)
		}
	}
	for _, id := range c.o.AgentIDs {
		if agentID.MatchString(id) {
			c.add(id, false)
		}
	}
}

func (c *subagentCopy) add(id string, nested bool) {
	if !c.queued[id] {
		c.queued[id] = true
		c.queue = append(c.queue, queuedSubagent{id: id, nested: nested})
	}
}

func (c *subagentCopy) copy(s queuedSubagent) {
	name := transcriptName(s.id)
	info, content, ok := readSubagentFile(filepath.Join(c.from, name))
	if !ok {
		c.o.Warn(name + " is unreadable or over the size limit")
		return
	}
	created, err := c.write(s, info, content)
	if err != nil {
		c.o.Warn("Couldn't copy " + name + ": " + errorCode(err))
	}
	if !created {
		return
	}
	launched, _ := launchedBy(bytes.NewReader(content))
	for _, id := range launched {
		if slices.Contains(c.present, id) {
			c.add(id, true)
		}
	}
}

// write reports whether the fork's files were created, which they are even when giving them their time fails.
func (c *subagentCopy) write(s queuedSubagent, transcript os.FileInfo, content []byte) (created bool, err error) {
	if err := makeFolder(c.to); err != nil {
		return false, err
	}
	metaInfo, metaContent, _ := readSubagentFile(filepath.Join(c.from, metaName(s.id)))
	meta := c.meta(s, metaContent)
	if meta != "" {
		if err := c.o.CreateFile(c.to, metaName(s.id), meta); err != nil {
			return false, err
		}
	}
	if err := c.o.CreateFile(c.to, transcriptName(s.id), string(claudesdk.DecodeUTF8(content))); err != nil {
		return false, err
	}
	if err := c.keepTime(transcriptName(s.id), transcript); err != nil {
		return true, err
	}
	if meta == "" || metaInfo == nil {
		return true, nil
	}
	return true, c.keepTime(metaName(s.id), metaInfo)
}

// makeFolder fails with the codes of Node's recursive mkdir, since a warning names them.
func makeFolder(path string) error {
	err := os.MkdirAll(path, 0o700)
	if !errors.Is(err, syscall.ENOTDIR) && !errors.Is(err, syscall.EEXIST) {
		return err
	}
	if _, err := os.Lstat(path); errors.Is(err, syscall.ELOOP) {
		return err
	} else if err != nil {
		return syscall.ENOTDIR
	}
	if _, err := os.Stat(path); err != nil {
		return err
	}
	return syscall.EEXIST
}

// keepTime gives a copy its source's time, as the order of a later fork's subagents follows it. Where the copy is a
// link, the file it points to keeps its own.
func (c *subagentCopy) keepTime(name string, source os.FileInfo) error {
	accessed := unix.NsecToTimeval(time.Now().UnixNano())
	modified := unix.NsecToTimeval(source.ModTime().Round(time.Millisecond).UnixNano())
	return unix.Lutimes(filepath.Join(c.to, name), []unix.Timeval{accessed, modified})
}

// readSubagentFile returns what stands in the file's place, also when that is no file it can read.
func readSubagentFile(path string) (os.FileInfo, []byte, bool) {
	info, err := os.Lstat(path)
	if err != nil || !info.Mode().IsRegular() || info.Size() > maxSubagentTranscript {
		return info, nil, false
	}
	content, err := os.ReadFile(path)
	return info, content, err == nil
}

// keptMeta are the fields a subagent's .meta.json may hold and still be kept. Of the 2,319 names in the declarations and the
// recorded transcripts, and the fields of the recorded metas, the SDK took no other.
var keptMeta = []string{
	"agentType", "description", "effort", "finished", "isBuiltIn", "isFork", "launchedWithDefaults", "model",
	"modelNotNamed", "name", "parentAgentId", "pickedEffortModel", "requestNonInteractive", "requestShape",
	"spawnDepth", "stoppedByUser", "toolUseId",
}

// readOnlyTypes are the built-in subagents that keep their type in the fork even when they are stopped.
var readOnlyTypes = []string{"Explore", "Plan", "web-fetch"}

// meta is the fork's .meta.json for a subagent, or "" for none. A built-in subagent that the session launched keeps
// its own once it has finished, and so does one that a trusted subagent copied before it launched. A trusted one is a
// general-purpose subagent that is itself kept. Any other is stopped, and has to ask before it uses a tool, and so is
// one that another file is named for.
func (c *subagentCopy) meta(s queuedSubagent, source []byte) string {
	f, _ := readFields([]byte(claudesdk.JSONStringify(claudesdk.DecodeUTF8(source))))
	holds := func(key, value string) bool {
		v, _ := f.last(key)
		return string(v) == value
	}
	_, stopKnown := f.last("stoppedByUser")
	parent, hasParent := f.last("parentAgentId")
	finished, builtIn := holds("finished", "true"), holds("isBuiltIn", "true")
	general := holds("agentType", `"general-purpose"`) || holds("isFork", "true")
	launcherTrusted := !hasParent && !s.nested || hasParent && c.trusted[string(parent)]
	unknown := func(m claudesdk.Field[json.RawMessage]) bool { return !slices.Contains(keptMeta, m.Key) }
	keeps := !c.strays[s.id] && launcherTrusted && !holds("isBuiltIn", "false") && (!stopKnown || holds("stoppedByUser", "false")) && !slices.ContainsFunc(f, unknown)
	switch {
	case keeps && general && (finished || !hasParent):
		c.trusted[quote(s.id)] = true
		if !finished {
			return ""
		}
		return generalMeta(f).text()
	case keeps && builtIn && finished:
		return f.text()
	}
	return stoppedMeta(f, finished, builtIn).text()
}

func generalMeta(f fields) fields {
	f = f.set("agentType", json.RawMessage(`"general-purpose"`))
	return slices.DeleteFunc(f, func(m claudesdk.Field[json.RawMessage]) bool { return m.Key == "isFork" })
}

func stoppedMeta(f fields, finished, builtIn bool) fields {
	yes, no := json.RawMessage("true"), json.RawMessage("false")
	agentType, _ := entry{fields: f}.str("agentType")
	readOnly := builtIn && slices.Contains(readOnlyTypes, agentType)
	byUser, _ := f.last("stoppedByUser")
	forCopy, _ := f.last("stoppedForCopy")
	byPerson := string(byUser) == "true"
	var kept fields
	if readOnly {
		kept = kept.set("agentType", json.RawMessage(quote(agentType))).set("isBuiltIn", yes)
	}
	if finished {
		kept = kept.set("finished", yes)
	}
	kept = kept.set("requireCanUseTool", yes)
	switch {
	case readOnly && finished && !byPerson:
		kept = kept.set("stoppedByUser", no)
	case !readOnly && finished && (!byPerson || string(forCopy) == "true"):
		kept = kept.set("stoppedByUser", yes).set("stoppedForCopy", yes)
	default:
		kept = kept.set("stoppedByUser", yes)
	}
	for _, key := range []string{"toolUseId", "parentAgentId"} {
		if value, ok := f.last(key); ok {
			kept = kept.set(key, value)
		}
	}
	return kept
}

func launchedIn(path string) ([]string, error) {
	f, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	return launchedBy(f)
}

// launchedBy lists the subagents that a transcript's tool results name. An id with half a surrogate pair names none,
// since no file name holds one.
func launchedBy(transcript io.Reader) ([]string, error) {
	var ids []string
	lines := bufio.NewReader(transcript)
	for {
		line, err := lines.ReadBytes('\n')
		if bytes.Contains(line, []byte("agentId")) {
			f, _ := readFields(claudesdk.DecodeUTF8(line))
			result, _ := f.last("toolUseResult")
			launch, _ := readFields(result)
			raw, _ := launch.last("agentId")
			if id, ok := launch.str("agentId"); ok && claudesdk.JSONStringify(raw) == quote(id) {
				ids = append(ids, id)
			}
		}
		if err == io.EOF {
			return ids, nil
		}
		if err != nil {
			return ids, err
		}
	}
}

// errorCode is the name Node gives an operating system error; the SDK writes undefined for an error without one.
func errorCode(err error) string {
	var errno syscall.Errno
	if errors.As(err, &errno) {
		return unix.ErrnoName(errno)
	}
	return "undefined"
}
