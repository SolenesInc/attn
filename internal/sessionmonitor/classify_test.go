package sessionmonitor

import (
	"errors"
	"fmt"
	"testing"

	"github.com/victorarias/attn/internal/classifier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/protocol"
)

func TestClassifyPreTranscript(t *testing.T) {
	cases := []struct {
		name              string
		transcriptEnabled bool
		classifierEnabled bool
		stop              StopClassification
		wantAction        classifyAction
		wantState         string
	}{
		{
			name:              "a yield with a classifier reads the transcript",
			transcriptEnabled: true,
			classifierEnabled: true,
			stop:              StopClassification{Yielded: true},
			wantAction:        classifyReadTranscript,
		},
		{
			name:              "a yield with no classifier files nothing",
			transcriptEnabled: true,
			classifierEnabled: false,
			stop:              StopClassification{Yielded: true},
			wantAction:        classifySkip,
		},
		{
			name:              "transcript disabled settles idle",
			transcriptEnabled: false,
			classifierEnabled: true,
			wantAction:        classifyApply,
			wantState:         protocol.StateIdle,
		},
		{
			name:              "classifier disabled settles idle",
			transcriptEnabled: true,
			classifierEnabled: false,
			wantAction:        classifyApply,
			wantState:         protocol.StateIdle,
		},
		{
			name:              "nothing decided yet reads the transcript",
			transcriptEnabled: true,
			classifierEnabled: true,
			wantAction:        classifyReadTranscript,
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := classifyPreTranscript(tc.transcriptEnabled, tc.classifierEnabled, tc.stop)
			if got.action != tc.wantAction || got.state != tc.wantState {
				t.Fatalf("classifyPreTranscript() = %+v, want action %v state %q", got, tc.wantAction, tc.wantState)
			}
			if got.reason == "" && got.action == classifyApply {
				t.Fatal("an applied state must carry a reason")
			}
		})
	}
}

func TestClassifyPostTranscript(t *testing.T) {
	cases := []struct {
		name        string
		lastMessage string
		err         error
		stop        StopClassification
		wantAction  classifyAction
		wantState   string
		wantReason  string
	}{
		{
			name:       "no new assistant turn writes nothing",
			err:        fmt.Errorf("wrapped: %w", harness.ErrNoNewAssistantTurn),
			wantAction: classifySkip,
			wantReason: "no_new_assistant_turn",
		},
		{
			name:       "a yield's read error files nothing",
			err:        errors.New("permission denied"),
			stop:       StopClassification{Yielded: true},
			wantAction: classifySkip,
			wantReason: "yield_transcript_parse_error",
		},
		{
			name:       "a yield's empty message files nothing",
			stop:       StopClassification{Yielded: true},
			wantAction: classifySkip,
			wantReason: "yield_empty_message",
		},
		{
			name:       "any other read error is unknown",
			err:        errors.New("permission denied"),
			wantAction: classifyApply,
			wantState:  protocol.StateUnknown,
			wantReason: "transcript_parse_error",
		},
		{
			name:       "empty message settles idle without a classifier call",
			wantAction: classifyApply,
			wantState:  protocol.StateIdle,
			wantReason: "empty_last_message",
		},
		{
			name:        "whitespace-only message counts as empty",
			lastMessage: "  \n\t ",
			wantAction:  classifyApply,
			wantState:   protocol.StateIdle,
			wantReason:  "empty_last_message",
		},
		{
			name:        "real message goes to the classifier",
			lastMessage: "Done. Want me to open the PR?",
			wantAction:  classifyRunClassifier,
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := classifyPostTranscript(tc.lastMessage, tc.err, tc.stop)
			if got.action != tc.wantAction || got.state != tc.wantState || got.reason != tc.wantReason {
				t.Fatalf("classifyPostTranscript() = %+v, want action %v state %q reason %q",
					got, tc.wantAction, tc.wantState, tc.wantReason)
			}
		})
	}
}

func TestAnEarlierTurnsVerdictLeavesTheTurnThatIsClassifiedAlone(t *testing.T) {
	var m Monitor
	m.beginClassifyingTurn("first")
	m.beginClassifyingTurn("second")
	m.finishClassifyingTurn("first")
	m.clearClassifyingTurn("first")

	if m.beginClassifyingTurn("second") {
		t.Fatal("the second turn is classified a second time while its classifier still runs")
	}
	m.finishClassifyingTurn("second")
	m.clearClassifyingTurn("second")
	if m.beginClassifyingTurn("second") {
		t.Fatal("the second turn is classified again after its verdict")
	}
}

func TestClassifyVerdict(t *testing.T) {
	cases := []struct {
		name       string
		state      string
		err        error
		stop       StopClassification
		wantState  string
		wantReason string
	}{
		{
			name:       "a parked verdict on a yield passes through",
			state:      classifier.VerdictParked,
			stop:       StopClassification{Yielded: true},
			wantState:  classifier.VerdictParked,
			wantReason: "classifier",
		},
		{
			name:       "a parked verdict without a yield is no verdict",
			state:      classifier.VerdictParked,
			wantState:  protocol.StateUnknown,
			wantReason: "classifier_parked_without_yield",
		},
		{
			name:       "classifier failure is unknown, attributed to us",
			state:      "",
			err:        errors.New("timeout"),
			wantState:  protocol.StateUnknown,
			wantReason: "classifier_error",
		},
		{
			name:       "an unknown answer is attributed to the classifier",
			state:      protocol.StateUnknown,
			wantState:  protocol.StateUnknown,
			wantReason: "classifier_unknown_response",
		},
		{
			name:       "a real answer passes through",
			state:      protocol.StateWaitingInput,
			wantState:  protocol.StateWaitingInput,
			wantReason: "classifier",
		},
		{
			name:       "a failed call outranks whatever state came back with it",
			state:      protocol.StateIdle,
			err:        errors.New("timeout"),
			wantState:  protocol.StateUnknown,
			wantReason: "classifier_error",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := classifyVerdict(tc.state, tc.err, tc.stop)
			if got.action != classifyApply || got.state != tc.wantState || got.reason != tc.wantReason {
				t.Fatalf("classifyVerdict() = %+v, want state %q reason %q", got, tc.wantState, tc.wantReason)
			}
		})
	}
}

func TestClassifyFromMarkerLeavesQuestionWithoutMarkerUnknown(t *testing.T) {
	noopLog := func(string, ...any) {}
	cases := []string{
		"Should I merge this PR now? Please confirm.",
		"Which option do you prefer? (A or B)?",
		"Please reply yes or no.",
	}
	for _, msg := range cases {
		got, err := ClassifyFromMarker(noopLog, "test-session", msg)
		if got != protocol.StateUnknown || !errors.Is(err, headless.ErrRefused) {
			t.Fatalf("ClassifyFromMarker(%q) = (%q, %v), want (%q, ErrRefused)", msg, got, err, protocol.StateUnknown)
		}
	}
}
