package fakeagent

import (
	"bufio"
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"syscall"
)

// ACPAgentName is the fake harness command: it plays a harness journal the ACP spike recorded, answering each line
// attn sends with the lines the real agent wrote next.
const ACPAgentName = "fake-acp-agent"

type acpExchange struct {
	expect acpShape
	reply  [][]byte
}

type acpShape struct {
	Method string
	ID     json.RawMessage
}

func runACPAgent(args []string) int {
	fs := flag.NewFlagSet(ACPAgentName, flag.ContinueOnError)
	journal := fs.String("journal", "", "a recorded harness journal to play")
	received := fs.String("received", "", "a file that gets each line the agent reads, as it reads it")
	sessionChild := fs.String("session-child", "", "a FIFO held open by a command started in the agent's session")
	detachedChild := fs.String("detached-child", "", "a FIFO held open by a command started in a session of its own")
	exitCode := fs.Int("exit", -1, "exit with this code once the children run, without reading stdin")
	if err := fs.Parse(args); err != nil {
		return 2
	}
	for _, child := range []struct {
		fifo     string
		detached bool
	}{{*sessionChild, false}, {*detachedChild, true}} {
		if child.fifo == "" {
			continue
		}
		if err := startHeldChild(child.fifo, child.detached); err != nil {
			fmt.Fprintf(os.Stderr, "%s: %v\n", ACPAgentName, err)
			return 1
		}
	}
	if *exitCode >= 0 {
		return *exitCode
	}
	var script []acpExchange
	if *journal != "" {
		var err error
		if script, err = loadACPJournal(*journal); err != nil {
			fmt.Fprintf(os.Stderr, "%s: %v\n", ACPAgentName, err)
			return 1
		}
	}
	var log io.Writer = io.Discard
	if *received != "" {
		f, err := os.OpenFile(*received, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
		if err != nil {
			fmt.Fprintf(os.Stderr, "%s: %v\n", ACPAgentName, err)
			return 1
		}
		defer f.Close()
		log = f
	}
	return playACP(os.Stdin, os.Stdout, log, script, nil, nil)
}

func startHeldChild(fifo string, detached bool) error {
	f, err := os.OpenFile(fifo, os.O_WRONLY, 0)
	if err != nil {
		return err
	}
	defer f.Close()
	cmd := exec.Command("sleep", "3600")
	cmd.Stdout = f
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: detached, Setpgid: !detached}
	if err := cmd.Start(); err != nil {
		return err
	}
	_, err = fmt.Fprintf(f, "%d\n", cmd.Process.Pid)
	return err
}

func loadACPJournal(path string) ([]acpExchange, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	return parseACPJournal(path, data)
}

// refused says the agent answered the recorded request with an error.
func (ex acpExchange) refused() bool {
	var reply struct {
		Error json.RawMessage `json:"error"`
	}
	return len(ex.reply) > 0 && json.Unmarshal(ex.reply[0], &reply) == nil && reply.Error != nil
}

func parseACPJournal(path string, data []byte) ([]acpExchange, error) {
	var script []acpExchange
	for _, raw := range bytes.Split(data, []byte("\n")) {
		kind, rest, ok := bytes.Cut(raw, []byte(" "))
		if !ok {
			continue
		}
		_, text, _ := bytes.Cut(rest, []byte(" "))
		switch string(kind) {
		case ">":
			_, line, _ := bytes.Cut(text, []byte(" "))
			shape, err := acpShapeOf(line)
			if err != nil {
				return nil, err
			}
			script = append(script, acpExchange{expect: shape})
		case "<":
			if len(script) == 0 {
				return nil, fmt.Errorf("%s: the agent speaks before attn", path)
			}
			script[len(script)-1].reply = append(script[len(script)-1].reply, append([]byte(nil), text...))
		}
	}
	return script, nil
}

func acpShapeOf(line []byte) (acpShape, error) {
	var shape acpShape
	err := json.Unmarshal(line, &shape)
	return shape, err
}

// playACP answers each line attn sends with the lines the recording has after it, and hands each line it reads to
// heard when there is one. A line offscript handles is answered with its frames without advancing the recording.
func playACP(in io.Reader, out io.Writer, log io.Writer, script []acpExchange, heard func(acpLine), offscript func(acpLine, bool) ([]any, bool)) int {
	reader := bufio.NewReaderSize(in, 1<<20)
	next := 0
	ids := map[string]json.RawMessage{}
	for {
		line, err := reader.ReadBytes('\n')
		if len(line) == 0 && err != nil {
			return 0
		}
		if _, err := log.Write(line); err != nil {
			fmt.Fprintf(os.Stderr, "%s: record a line: %v\n", ACPAgentName, err)
			return 1
		}
		got, err := acpShapeOf(line)
		if offscript != nil && err == nil {
			var l acpLine
			_ = json.Unmarshal(line, &l)
			matchesNext := next < len(script) && playsNext(got.Method, script[next].expect.Method)
			if answers, ok := offscript(l, matchesNext); ok {
				for _, answer := range answers {
					reply, err := json.Marshal(answer)
					if err != nil {
						return 1
					}
					if _, err := out.Write(append(reply, '\n')); err != nil {
						return 1
					}
				}
				continue
			}
		}
		if next >= len(script) {
			fmt.Fprintf(os.Stderr, "%s: line past the end of the recording: %s", ACPAgentName, line)
			return 3
		}
		if err != nil || !playsNext(got.Method, script[next].expect.Method) {
			fmt.Fprintf(os.Stderr, "%s: line %d is %s, the recording has %s next\n", ACPAgentName, next+1, line, script[next].expect.Method)
			return 3
		}
		if script[next].expect.Method != "" && len(script[next].expect.ID) > 0 && len(got.ID) > 0 {
			ids[string(script[next].expect.ID)] = got.ID
		}
		if heard != nil {
			var l acpLine
			_ = json.Unmarshal(line, &l)
			heard(l)
		}
		for _, reply := range script[next].reply {
			reply = rewriteRequestID(reply, ids)
			if _, err := out.Write(append(reply, '\n')); err != nil {
				return 1
			}
		}
		next++
	}
}

// playsNext says whether a line of method got takes the recorded line of method want. A session/resume in a new process
// opens the session where the recording has session/new.
func playsNext(got, want string) bool {
	return got == want || got == "session/resume" && want == "session/new"
}

func withRequestID(reply []byte, recorded, sent json.RawMessage) []byte {
	if len(recorded) == 0 || len(sent) == 0 {
		return reply
	}
	return rewriteRequestID(reply, map[string]json.RawMessage{string(recorded): sent})
}

func rewriteRequestID(reply []byte, ids map[string]json.RawMessage) []byte {
	if len(ids) == 0 {
		return reply
	}
	var message map[string]json.RawMessage
	if json.Unmarshal(reply, &message) != nil {
		return reply
	}
	if _, isRequest := message["method"]; isRequest {
		return reply
	}
	sent, ok := ids[string(message["id"])]
	if !ok {
		return reply
	}
	message["id"] = sent
	rewritten, err := json.Marshal(message)
	if err != nil {
		return reply
	}
	return rewritten
}
