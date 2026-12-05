package daemon

import (
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/setting"
)

const (
	crewMailStartLimitDefault       = 8
	crewMailStartLimitWindowDefault = 43200
	crewMailStartLimitMax           = 1000
	crewMailStartLimitWindowMinSecs = 60
	crewMailStartLimitWindowMaxSecs = 7 * 24 * 3600
)

const crewSuccessorUnattendedAfter = 150 * time.Minute

func (d *Daemon) crewSeconds(name *setting.Setting, fallback, min, max int) time.Duration {
	seconds := fallback
	if d.store != nil {
		raw := strings.TrimSpace(d.setting(name))
		if raw != "" {
			parsed := resolveBoundedIntSetting(raw, fallback, min, max)
			if parsed == fallback && raw != fmt.Sprint(fallback) {
				d.logf("crew: %s is %q, which is not a whole number of seconds between %d and %d; using %d", name, raw, min, max, fallback)
			}
			seconds = parsed
		}
	}
	return time.Duration(seconds) * time.Second
}

func (d *Daemon) crewStartLedger() crew.MailStartLedger {
	limit := crewMailStartLimitDefault
	if d.store != nil {
		if raw := strings.TrimSpace(d.setting(setting.CrewMailStartLimit)); raw != "" {
			limit = resolveBoundedIntSetting(raw, crewMailStartLimitDefault, 0, crewMailStartLimitMax)
		}
	}
	return crew.MailStartLedger{
		Limit:  limit,
		Window: d.crewSeconds(setting.CrewMailStartWindowSeconds, crewMailStartLimitWindowDefault, crewMailStartLimitWindowMinSecs, crewMailStartLimitWindowMaxSecs),
	}
}

func (d *Daemon) chargeMailStart(memberID string, now time.Time) error {
	ledger := d.crewStartLedger()
	var refusal error
	if _, err := d.updateCrewMember(memberID, func(member *crew.Member) (bool, error) {
		ledger.Stamps = parseStartStamps(member.MailStarts)
		kept, err := ledger.Allows(member.Name, now)
		if err != nil {
			refusal = err
			return false, nil
		}
		member.MailStarts = formatStartStamps(kept)
		return true, nil
	}); err != nil {
		return err
	}
	if refusal != nil {
		d.logf("crew: %v", refusal)
	}
	return refusal
}

func parseStartStamps(raw []string) []time.Time {
	stamps := make([]time.Time, 0, len(raw))
	for _, value := range raw {
		at, err := time.Parse(time.RFC3339, value)
		if err != nil {
			continue
		}
		stamps = append(stamps, at)
	}
	return stamps
}

func formatStartStamps(stamps []time.Time) []string {
	out := make([]string, 0, len(stamps))
	for _, at := range stamps {
		out = append(out, at.UTC().Format(time.RFC3339))
	}
	return out
}
