package testworld

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/machinevitals"
)

// calmMachine is the machine every world's daemons read in place of the computer running the test, as the
// routed-start outposts report theirs: 4 idle cores, half of 64 GB available, no pressure and no watched volumes.
func calmMachine() string {
	none := 0.0
	described, err := json.Marshal(machinevitals.Vitals{
		Capacity:        machinevitals.Capacity{Cores: 4, Memory: 64_000_000_000},
		MemoryAvailable: 32_000_000_000,
		Pressure:        machinevitals.Pressure{CPU: &none, Memory: &none, IO: &none},
	})
	if err != nil {
		panic(err)
	}
	return string(described)
}
