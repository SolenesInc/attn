package fakeagent

import (
	"bytes"
	"context"
	"fmt"
	"os"
	"os/exec"
	"regexp"
	"strings"
	"sync"
	"syscall"
	"unicode/utf8"
)

const (
	bracketedPasteOn    = "\x1b[?2004h"
	bracketedPasteStart = "\x1b[200~"
	bracketedPasteEnd   = "\x1b[201~"
)

type composer struct {
	prompt          string
	footer          string
	lineFeedInserts bool
}

type terminal struct {
	style   composer
	control *rpcPeer
	in      *os.File
	early   []byte
	mu      sync.Mutex
	line    []rune
	pasting bool
	modal   *modal
	answers chan string
	out     sync.Mutex
	held    *strings.Builder
}

func openTerminal(style composer) (*terminal, error) {
	raw := exec.Command("stty", "raw", "-echo")
	raw.Stdin = os.Stdin
	if out, err := raw.CombinedOutput(); err != nil {
		return nil, fmt.Errorf("stty raw -echo: %v: %s", err, out)
	}
	name := exec.Command("tty")
	name.Stdin = os.Stdin
	out, err := name.Output()
	if err != nil {
		return nil, fmt.Errorf("tty: %w", err)
	}
	// Open the device by name, not /dev/tty: macOS kqueue rejects that alias, and
	// without the poller a non-blocking read fails with EAGAIN instead of waiting.
	path := strings.TrimSpace(string(out))
	fd, err := syscall.Open(path, syscall.O_RDWR|syscall.O_NONBLOCK|syscall.O_CLOEXEC, 0)
	if err != nil {
		return nil, fmt.Errorf("open %s: %w", path, err)
	}
	t := &terminal{style: style, in: os.NewFile(uintptr(fd), path), answers: make(chan string, 4)}
	t.mu.Lock()
	defer t.mu.Unlock()
	t.write(bracketedPasteOn + t.composer())
	return t, nil
}

func (t *terminal) title(title string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.write(titleSequence(title))
}

func titleSequence(title string) string {
	return "\x1b]0;" + title + "\x07"
}

const (
	programStatusQuery      = "\x1b]7501;?\x1b\\"
	primaryDeviceAttributes = "\x1b[c"
)

func (t *terminal) probeProgramStatus() bool {
	t.mu.Lock()
	t.write(programStatusQuery + primaryDeviceAttributes)
	t.mu.Unlock()
	var replies []byte
	chunk := make([]byte, 256)
	for {
		n, err := t.in.Read(chunk)
		replies = append(replies, chunk[:n]...)
		if start, end, ok := deviceAttributesReply(replies); ok {
			beforeDA := string(replies[:start])
			supported := programStatusReplyPattern.MatchString(beforeDA)
			typed := programStatusReplyPattern.ReplaceAllString(beforeDA, "") + string(replies[end:])
			t.early = []byte(typed)
			return supported
		}
		if err != nil {
			return false
		}
	}
}

var (
	deviceAttributesReplyPattern = regexp.MustCompile(`\x1b\[\?[0-9;]*c`)
	programStatusReplyPattern    = regexp.MustCompile(`\x1b\]7501;\?[^\x1b]*\x1b\\`)
)

func deviceAttributesReply(input []byte) (start, end int, ok bool) {
	at := deviceAttributesReplyPattern.FindIndex(input)
	if at == nil {
		return 0, 0, false
	}
	return at[0], at[1], true
}

func programStatusSequence(fields string) string {
	return "\x1b]7501;" + fields + "\x1b\\"
}

func (t *terminal) programStatus(fields string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.write(programStatusSequence(fields))
}

func (t *terminal) claudeSuggestion(text string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	letters := []rune(text)
	t.write("\r\x1b[K\x1b[39m❯\u00a0\x1b[7m" + string(letters[0]) + "\x1b[0;2m" + string(letters[1:]) + "\x1b[0m")
}

func (t *terminal) echo(prompt string) {
	t.print(t.style.prompt + prompt)
}

func (t *terminal) print(text string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.write("\r\x1b[J" + onScreen(text) + "\r\n" + t.composer())
}

func (t *terminal) composer() string {
	line := t.style.prompt + string(t.line)
	if t.style.footer == "" {
		return line
	}
	return line + "\r\n" + t.style.footer + "\x1b[A\r" + line
}

func (t *terminal) write(s string) {
	t.out.Lock()
	defer t.out.Unlock()
	if t.held != nil {
		t.held.WriteString(s)
		return
	}
	_, _ = os.Stdout.WriteString(s)
}

func (t *terminal) holdScreen() error {
	t.out.Lock()
	defer t.out.Unlock()
	if t.held != nil {
		return fmt.Errorf("the screen is already held")
	}
	t.held = &strings.Builder{}
	return nil
}

func (t *terminal) releaseScreen() error {
	t.out.Lock()
	defer t.out.Unlock()
	if t.held == nil {
		return fmt.Errorf("the screen is not held")
	}
	_, err := os.Stdout.WriteString(t.held.String())
	t.held = nil
	return err
}

func (t *terminal) awaitEnter() error {
	return t.parked(func() error {
		chunk := make([]byte, 256)
		for {
			n, err := t.in.Read(chunk)
			if i := bytes.IndexAny(chunk[:n], "\r\n"); i >= 0 {
				t.early = append(t.early, chunk[i+1:n]...)
				return nil
			}
			if err != nil {
				return err
			}
		}
	})
}

func (t *terminal) awaitFolderTrustAnswer() (bool, error) {
	yes := false
	err := t.parked(func() error {
		chunk := make([]byte, 256)
		for {
			n, err := t.in.Read(chunk)
			pressed := chunk[:n]
			if bytes.Contains(pressed, []byte("\x1b[B")) {
				yes = true
			}
			if bytes.Contains(pressed, []byte("\x1b[A")) {
				yes = false
			}
			if i := bytes.IndexAny(pressed, "\r\n"); i >= 0 {
				t.early = append(t.early, pressed[i+1:]...)
				return nil
			}
			if err != nil {
				return err
			}
		}
	})
	return yes && err == nil, err
}

func (t *terminal) parked(awaitPerson func() error) error {
	if t.control == nil {
		return awaitPerson()
	}
	if err := t.control.call(context.Background(), methodParked, struct{}{}, nil); err != nil {
		return err
	}
	if err := awaitPerson(); err != nil {
		return err
	}
	return t.control.call(context.Background(), methodResumed, struct{}{}, nil)
}

func (t *terminal) stopReading() error {
	return t.in.Close()
}

func onScreen(text string) string {
	return strings.ReplaceAll(strings.ReplaceAll(text, "\r\n", "\n"), "\n", "\r\n")
}

func (t *terminal) readLines(submit func(string)) {
	pending := t.consume(t.early, submit)
	chunk := make([]byte, 4096)
	for {
		n, err := t.in.Read(chunk)
		if !t.capturedByModal(chunk[:n]) {
			pending = append(pending, chunk[:n]...)
			pending = t.consume(pending, submit)
		}
		if err != nil {
			return
		}
	}
}

func (t *terminal) consume(input []byte, submit func(string)) []byte {
	for len(input) > 0 {
		switch {
		case input[0] == 0x1b:
			size := escapeLength(input)
			if size == 0 {
				return input
			}
			switch string(input[:size]) {
			case bracketedPasteStart:
				t.pasting = true
			case bracketedPasteEnd:
				t.pasting = false
			}
			input = input[size:]
		case input[0] == '\n' && t.style.lineFeedInserts, t.pasting && (input[0] == '\r' || input[0] == '\n'):
			t.insert("\n")
			input = input[1:]
		case input[0] == '\r' || input[0] == '\n':
			if prompt := t.take(); strings.TrimSpace(prompt) != "" {
				submit(prompt)
			}
			input = input[1:]
		case input[0] < 0x20:
			input = input[1:]
		default:
			if !utf8.FullRune(input) {
				return input
			}
			r, size := utf8.DecodeRune(input)
			t.insert(string(r))
			input = input[size:]
		}
	}
	return input
}

func escapeLength(input []byte) int {
	if len(input) < 2 {
		return 0
	}
	switch input[1] {
	case '[':
		for i := 2; i < len(input); i++ {
			if input[i] >= 0x40 && input[i] <= 0x7e {
				return i + 1
			}
		}
		return 0
	case ']':
		for i := 2; i < len(input); i++ {
			if input[i] == 0x07 {
				return i + 1
			}
			if input[i] == '\\' && input[i-1] == 0x1b {
				return i + 1
			}
		}
		return 0
	default:
		return 2
	}
}

func (t *terminal) insert(text string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.line = append(t.line, []rune(text)...)
	t.write(onScreen(text))
}

func (t *terminal) take() string {
	t.mu.Lock()
	defer t.mu.Unlock()
	prompt := string(t.line)
	t.line = nil
	if strings.TrimSpace(prompt) == "" {
		return ""
	}
	t.write("\r\x1b[J" + onScreen(t.style.prompt+prompt) + "\r\n" + t.composer())
	return prompt
}
