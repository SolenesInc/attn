//go:build race

package testworld

var raceBuildFlags = []string{"-race"}

// RaceEnv has a daemon built with the race detector end at its first race, so that its test sees the race.
var RaceEnv = []string{"GORACE=halt_on_error=1"}
