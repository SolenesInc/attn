package chat

import (
	"context"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
)

type lastRunRead struct {
	endID string
	end   *chatlog.End
	user  *chatlog.User
	said  string
	calls []callEntry
}

type callEntry struct {
	id   string
	call chatlog.Call
}

func lastRun(ctx context.Context, log *chatlog.Chat) (lastRunRead, error) {
	run := lastRunRead{}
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
				run.end, run.endID = &d, e.ID
			case chatlog.User:
				if run.end != nil {
					run.user = &d
					return run, nil
				}
			case chatlog.Assistant:
				if run.end != nil && run.said == "" {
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
	before := int64(0)
	for {
		page, err := log.Page(ctx, before, PageSize)
		if err != nil {
			return false, err
		}
		for i := len(page.Entries) - 1; i >= 0; i-- {
			switch page.Entries[i].Data.(type) {
			case chatlog.End:
				return false, nil
			case chatlog.Notice, chatlog.Card:
			default:
				return true, nil
			}
		}
		if len(page.Entries) < PageSize {
			return false, nil
		}
		before = page.Entries[0].Seq
	}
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
