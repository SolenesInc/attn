package rustvalues

import "testing"

const askValues = "../../rust/attn-asks/testdata/values.json"

func TestTheRustDaemonsAsksReviewsAndAutomationsAnswerAsGos(t *testing.T) {
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}
	askAsks(ask)
	askAutomation(ask)
	askHomeMove(t, ask)
	askReview(t, ask)
	askReading(ask)
	matches(t, askValues, values)
}
