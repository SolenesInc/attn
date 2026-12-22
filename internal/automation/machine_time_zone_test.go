package automation_test

import (
	"testing"

	"github.com/victorarias/attn/internal/automation"
)

func TestTheMachinesTimeZoneIsNamedAsTheZoneDatabaseNamesIt(t *testing.T) {
	for tz, want := range map[string]string{
		"Europe/Stockholm":                            "Europe/Stockholm",
		":America/Sao_Paulo":                          "America/Sao_Paulo",
		"/usr/share/zoneinfo/Asia/Kolkata":            "Asia/Kolkata",
		"/usr/share/zoneinfo/America/Argentina/Salta": "America/Argentina/Salta",
		"": "UTC",
	} {
		t.Run(tz, func(t *testing.T) {
			t.Setenv("TZ", tz)
			if got, err := automation.MachineTimeZone(); err != nil || got != want {
				t.Errorf("with TZ=%q the machine's time zone is %q (%v), want %q", tz, got, err, want)
			}
		})
	}
}
