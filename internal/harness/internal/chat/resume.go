package chat

import (
	"context"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
)

type lastRunRead struct {
	endID  string
	endSeq int64
	end    *chatlog.End
	// prompt is what the run's last prompt carried, or for a run whose prompt was never read, all of it.
	prompt []chatlog.Data
	said   string
	calls  []callEntry
}

type callEntry struct {
	id   string
	call chatlog.Call
}

// lastRun reads the newest run that ended, or with shown, the newest one that did not end with no reply.
func lastRun(ctx context.Context, log *chatlog.Chat, shown bool) (lastRunRead, error) {
	run := lastRunRead{}
	var texts chatlog.Texts
	before := int64(0)
	for {
		page, err := log.Page(ctx, before, PageSize)
		if err != nil {
			return run, err
		}
		for i := len(page.Entries) - 1; i >= 0; i-- {
			e := page.Entries[i]
			switch d := e.Data.(type) {
			case chatlog.End:
				if run.end != nil {
					return run, nil
				}
				if shown && d.Outcome == chatlog.NoReply {
					continue
				}
				run.end, run.endID, run.endSeq = &d, e.ID, e.Seq
				if texts, err = log.TextsUntil(ctx, e); err != nil {
					return run, err
				}
				if newest, shown := texts.Newest(); shown && texts.Folds() {
					run.said = newest.Data.(chatlog.Assistant).Text
				}
			case chatlog.User, chatlog.Attn:
				if run.end != nil {
					run.prompt = append([]chatlog.Data{d}, run.prompt...)
					if run.end.StopReason != StopUnsent {
						return run, nil
					}
				}
			case chatlog.Assistant:
				if run.end != nil && run.said == "" && texts.Message(e) {
					run.said = d.Text
				}
			case chatlog.Call:
				if run.end != nil {
					run.calls = append([]callEntry{{id: e.ID, call: d}}, run.calls...)
				}
			}
		}
		if len(page.Entries) < PageSize {
			return run, nil
		}
		before = page.Entries[0].Seq
	}
}

func runOpen(ctx context.Context, log *chatlog.Chat) (bool, error) {
	open := false
	err := sinceEnd(ctx, log, func(e chatlog.Entry) bool {
		open = chatlog.InRun(e.Data)
		return !open
	})
	return open, err
}

func openCompaction(ctx context.Context, log *chatlog.Chat) (*Compaction, error) {
	var open *Compaction
	err := sinceEnd(ctx, log, func(e chatlog.Entry) bool {
		n, ok := e.Data.(chatlog.Notice)
		if ok && n.Compacting() {
			open = &Compaction{id: e.ID, notice: n}
		}
		return !ok || n.Compaction == nil
	})
	return open, err
}

// sinceEnd visits the entries after the newest end of a run, newest first, until visit says to stop.
func sinceEnd(ctx context.Context, log *chatlog.Chat, visit func(chatlog.Entry) (more bool)) error {
	before := int64(0)
	for {
		page, err := log.Page(ctx, before, PageSize)
		if err != nil {
			return err
		}
		for _, e := range slices.Backward(page.Entries) {
			if _, end := e.Data.(chatlog.End); end || !visit(e) {
				return nil
			}
		}
		if len(page.Entries) < PageSize {
			return nil
		}
		before = page.Entries[0].Seq
	}
}

// resend is the prompt of a run whose agent never read it, to go to the agent again.
func (r lastRunRead) resend(id string) []chatlog.Input {
	var inputs []chatlog.Input
	for i, d := range r.prompt {
		in := chatlog.Input{ID: id, Turn: harness.Queue}
		if i > 0 {
			in.ID += "/" + strconv.Itoa(i)
		}
		switch d := d.(type) {
		case chatlog.User:
			in.Author, in.Text, in.Pictures, in.Ask, in.Shown = d.Author, d.Text, d.Pictures, d.Ask, d.Shown
		case chatlog.Attn:
			in.Author, in.Text, in.From = attnAuthor, d.Text, &d.From
		}
		inputs = append(inputs, in)
	}
	return inputs
}

func (r lastRunRead) facts() string {
	var b strings.Builder
	switch r.end.Outcome {
	case chatlog.CutShort:
		b.WriteString("Your last turn was cut short: your process ended before it finished.")
	case chatlog.Interrupted:
		b.WriteString("The user stopped your last turn.")
	default:
		b.WriteString("Your last turn failed: " + r.end.Message + ".")
	}
	var started []string
	for _, c := range r.calls {
		if c.call.Status == chatlog.CallRunning || slices.Contains(r.end.Calls, c.id) {
			started = append(started, "- "+strings.TrimSpace(c.call.Name+" "+c.call.Subject))
		}
	}
	if len(started) > 0 {
		b.WriteString(" These calls had started and not returned:\n" + strings.Join(started, "\n") + "\n")
	}
	b.WriteString("\nCarry on from where you stopped.")
	return b.String()
}
