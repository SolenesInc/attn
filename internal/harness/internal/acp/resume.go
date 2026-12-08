package acp

import (
	"context"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
)

type lastRunRead struct {
	endID string
	end   *chatlog.End
	user  *chatlog.User
	calls map[string]chatlog.Call
}

func lastRun(ctx context.Context, log *chatlog.Chat) (lastRunRead, error) {
	run := lastRunRead{calls: map[string]chatlog.Call{}}
	before := int64(0)
	for {
		page, err := log.Page(ctx, before, pageSize)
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
			case chatlog.Call:
				if run.end != nil {
					run.calls[e.ID] = d
				}
			}
		}
		if len(page.Entries) < pageSize {
			return run, nil
		}
		before = page.Entries[0].Seq
	}
}

// runOpen says whether the chat's newest run has not ended.
func runOpen(ctx context.Context, log *chatlog.Chat) (bool, error) {
	before := int64(0)
	for {
		page, err := log.Page(ctx, before, pageSize)
		if err != nil {
			return false, err
		}
		for i := len(page.Entries) - 1; i >= 0; i-- {
			switch page.Entries[i].Data.(type) {
			case chatlog.End:
				return false, nil
			case chatlog.Notice:
			default:
				return true, nil
			}
		}
		if len(page.Entries) < pageSize {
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
		b.WriteString("The user stopped your last turn before it finished.")
	default:
		b.WriteString("Your last turn failed: " + r.end.Message + ".")
	}
	var started []string
	for _, id := range r.end.Calls {
		if call, ok := r.calls[id]; ok {
			started = append(started, "- "+strings.TrimSpace(call.Name+" "+call.Subject))
		}
	}
	if len(started) > 0 {
		b.WriteString(" These calls had started and not returned, so check what each did before you run it again:\n" + strings.Join(started, "\n"))
	}
	b.WriteString("\nCarry on from where you stopped.")
	return b.String()
}
