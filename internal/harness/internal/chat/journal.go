package chat

import (
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"io"
	"os"
	"strconv"
)

type JournalKind byte

const (
	JournalStarted      JournalKind = 's'
	JournalFromAgent    JournalKind = '<'
	JournalUnterminated JournalKind = 'u'
	JournalToAgent      JournalKind = '>'
	JournalExited       JournalKind = 'x'
)

type JournalLine struct {
	Kind JournalKind
	At   int64
	Seq  int64
	PID  int
	Code int
	Text []byte
	End  int64
}

func ParseJournalLine(raw []byte) (JournalLine, error) {
	bad := func() (JournalLine, error) { return JournalLine{}, fmt.Errorf("chat: bad journal line %.120q", raw) }
	if len(raw) < 3 || raw[1] != ' ' {
		return bad()
	}
	l := JournalLine{Kind: JournalKind(raw[0])}
	rest := raw[2:]
	at, rest, ok := field(rest)
	if !ok {
		return bad()
	}
	var err error
	if l.At, err = strconv.ParseInt(string(at), 10, 64); err != nil {
		return bad()
	}
	switch l.Kind {
	case JournalFromAgent, JournalUnterminated:
		l.Text = rest
	case JournalToAgent:
		seq, text, ok := field(rest)
		if !ok {
			return bad()
		}
		if l.Seq, err = strconv.ParseInt(string(seq), 10, 64); err != nil {
			return bad()
		}
		l.Text = text
	case JournalStarted:
		if l.PID, err = strconv.Atoi(string(rest)); err != nil {
			return bad()
		}
	case JournalExited:
		if l.Code, err = strconv.Atoi(string(rest)); err != nil {
			return bad()
		}
	default:
		return bad()
	}
	return l, nil
}

func field(b []byte) (head, rest []byte, ok bool) {
	i := bytes.IndexByte(b, ' ')
	if i < 0 {
		return b, nil, len(b) > 0
	}
	return b[:i], b[i+1:], true
}

func ReadJournal(path string, from int64, max int) ([]JournalLine, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	if _, err := f.Seek(from, io.SeekStart); err != nil {
		return nil, err
	}
	r := bufio.NewReaderSize(f, 64<<10)
	var lines []JournalLine
	end := from
	for len(lines) < max {
		raw, err := r.ReadBytes('\n')
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return nil, err
		}
		end += int64(len(raw))
		l, err := ParseJournalLine(raw[:len(raw)-1])
		if err != nil {
			return nil, err
		}
		l.End = end
		lines = append(lines, l)
	}
	return lines, nil
}

// exitLineMax is past the longest exit line, "x <13-digit ms> <code>": 28 bytes with a 10-digit code.
const exitLineMax = 64

func exitedAt(path string, offset int64) bool {
	f, err := os.Open(path)
	if err != nil {
		return false
	}
	defer f.Close()
	tail := make([]byte, min(offset, exitLineMax))
	if _, err := f.ReadAt(tail, offset-int64(len(tail))); err != nil {
		return false
	}
	tail = bytes.TrimSuffix(tail, []byte("\n"))
	l, err := ParseJournalLine(tail[bytes.LastIndexByte(tail, '\n')+1:])
	return err == nil && l.Kind == JournalExited
}
