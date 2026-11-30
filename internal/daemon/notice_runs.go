package daemon

import (
	"context"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) keepNoticeRun(session protocol.SessionID, run sessionmonitor.Run, props runProps) {
	kept := protocol.NoticeRun{EndedAt: store.ModelCallTime(run.EndedAt), SessionID: session, Notice: *run.Notice, DurationMs: int(props.DurationMs), Usd: props.USD}
	if tokens := props.Tokens; tokens != nil {
		kept.TokensIn = protocol.Ptr(int(tokens.Input + tokens.CacheRead + tokens.CacheWrite))
		kept.TokensOut = protocol.Ptr(int(tokens.Output))
	}
	profile := d.profileOfSession(session)
	if d.enrollmentStatus().IsOutpost() {
		d.enqueueHomeReport(protocol.NoticeRunReportMessage{Cmd: protocol.CmdNoticeRunReport, ID: uuid.NewString(), ProfileID: profile, Run: kept}, nil)
		return
	}
	d.addNoticeRun(profile, "", kept)
}

func (d *Daemon) receiveNoticeRunReport(_ context.Context, msg protocol.NoticeRunReportMessage) (struct{}, error) {
	d.addNoticeRun(msg.ProfileID, msg.ID, msg.Run)
	pausepoint.At(pausepoint.NoticeRunReportKept)
	return struct{}{}, nil
}

func (d *Daemon) addNoticeRun(profile, reportID string, run protocol.NoticeRun) {
	if err := d.store.AddNoticeRun(profile, reportID, run); err != nil {
		d.logf("notice run: keep the %s run of session %s: %v", run.Notice.Kind, run.SessionID, err)
	}
}
