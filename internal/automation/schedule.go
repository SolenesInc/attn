package automation

import (
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/robfig/cron/v3"
)

var scheduleValidationSample = time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)

type CompiledSchedule struct {
	cron     cron.Schedule
	location *time.Location
}

const (
	localMinute     = "2006-01-02T15:04"
	giveATimeToCome = "Give a time that is still to come."
	DueFormat       = "Mon 2 Jan 2006 15:04 MST"
)

var ErrTimePassed = errors.New("the one-time schedule's time has passed")

type oneTime struct{ at time.Time }

func (o oneTime) Next(after time.Time) time.Time {
	if after.Before(o.at) {
		return o.at
	}
	return time.Time{}
}

func CompileSchedule(spec ScheduleSpec) (CompiledSchedule, error) {
	cronExpr, at := strings.TrimSpace(spec.Cron), spec.At
	switch {
	case cronExpr == "" && at == "":
		return CompiledSchedule{}, errors.New("schedule.cron or schedule.at is required")
	case cronExpr != "" && at != "":
		return CompiledSchedule{}, errors.New("schedule takes cron or at, not both")
	case at != "":
		loc, err := loadTimeZone(spec.TimeZone)
		if err != nil {
			return CompiledSchedule{}, err
		}
		instant, err := localInstant(at, loc)
		if err != nil {
			return CompiledSchedule{}, err
		}
		return CompiledSchedule{cron: oneTime{instant}, location: loc}, nil
	}
	if strings.HasPrefix(cronExpr, "TZ=") || strings.HasPrefix(cronExpr, "CRON_TZ=") {
		return CompiledSchedule{}, errors.New("schedule.cron must not embed a TZ=/CRON_TZ= prefix; set schedule.time_zone instead")
	}
	sched, err := cron.ParseStandard(cronExpr)
	if err != nil {
		return CompiledSchedule{}, fmt.Errorf("schedule.cron must be a valid cron expression: %w", err)
	}
	loc, err := loadTimeZone(spec.TimeZone)
	if err != nil {
		return CompiledSchedule{}, err
	}
	if sched.Next(scheduleValidationSample).IsZero() {
		return CompiledSchedule{}, fmt.Errorf("schedule.cron %q describes a time that never occurs", cronExpr)
	}
	return CompiledSchedule{cron: sched, location: loc}, nil
}

func loadTimeZone(name string) (*time.Location, error) {
	tz := strings.TrimSpace(name)
	if tz == "" {
		return nil, errors.New("schedule.time_zone is required")
	}
	loc, err := time.LoadLocation(tz)
	if err != nil {
		return nil, fmt.Errorf("schedule.time_zone must be an IANA timezone: %w", err)
	}
	return loc, nil
}

func localInstant(at string, loc *time.Location) (time.Time, error) {
	wall, err := time.Parse(localMinute, at)
	if err != nil || wall.Format(localMinute) != at {
		return time.Time{}, fmt.Errorf("schedule.at %q must be a local date and time with no offset, such as 2026-12-23T09:00", at)
	}
	_, offsetBefore := wall.Add(-24 * time.Hour).In(loc).Zone()
	_, offsetAfter := wall.Add(24 * time.Hour).In(loc).Zone()
	for _, offset := range []int{max(offsetBefore, offsetAfter), min(offsetBefore, offsetAfter)} {
		instant := wall.Add(-time.Duration(offset) * time.Second).In(loc)
		if instant.Format(localMinute) == at {
			return instant, nil
		}
	}
	return time.Time{}, fmt.Errorf("schedule.at %s does not exist in %s: the clock skips it", at, loc)
}

func (s *ScheduleSpec) OnHomeClock(homeZone string) *ScheduleSpec {
	if s == nil || s.TimeZone != "" {
		return s
	}
	onHomeClock := *s
	onHomeClock.TimeZone = homeZone
	return &onHomeClock
}

func (s *ScheduleSpec) OneTime() bool {
	return s != nil && s.At != ""
}

func (s *ScheduleSpec) OneTimePassed(now time.Time) (bool, error) {
	if !s.OneTime() {
		return false, nil
	}
	compiled, err := CompileSchedule(*s)
	if err != nil {
		return false, err
	}
	return len(compiled.Upcoming(now, 1)) == 0, nil
}

func (s *ScheduleSpec) RefusePassedOneTime(now time.Time) error {
	passed, err := s.OneTimePassed(now)
	if err != nil || !passed {
		return err
	}
	loc, err := loadTimeZone(s.TimeZone)
	if err != nil {
		return err
	}
	return passedError(fmt.Sprintf("%s has passed. It is now %s. %s", s.At, now.In(loc).Format(DueFormat), giveATimeToCome))
}

type passedError string

func (e passedError) Error() string        { return string(e) }
func (e passedError) Is(target error) bool { return target == ErrTimePassed }

func (s CompiledSchedule) DueInstants(cursor, now time.Time, limit int) (instants []time.Time, ok bool) {
	at := cursor.In(s.location)
	for i := 0; i < limit; i++ {
		next := s.cron.Next(at)
		if next.IsZero() || next.After(now) {
			return instants, true
		}
		instants = append(instants, next)
		at = next
	}
	return instants, false
}

func (s CompiledSchedule) Upcoming(after time.Time, n int) []time.Time {
	var times []time.Time
	at := after.In(s.location)
	for len(times) < n {
		next := s.cron.Next(at)
		if next.IsZero() {
			break
		}
		times = append(times, next)
		at = next
	}
	return times
}

func ScheduledOccurrenceKey(intended time.Time) string {
	return "scheduled:" + intended.UTC().Format(time.RFC3339)
}

type ScheduledInput struct {
	GuardOutput string `json:"guard_output,omitempty"`
	Provider    string `json:"provider"`
	IntendedAt  string `json:"intended_at"`
	ObservedAt  string `json:"observed_at"`
}

func NewScheduledInput(intended, observed time.Time) ScheduledInput {
	return ScheduledInput{
		Provider:   "schedule",
		IntendedAt: intended.UTC().Format(time.RFC3339),
		ObservedAt: observed.UTC().Format(time.RFC3339),
	}
}
