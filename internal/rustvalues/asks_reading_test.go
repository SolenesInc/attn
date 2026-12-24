package rustvalues

import (
	"context"
	"errors"
	"fmt"

	"github.com/victorarias/attn/docs/guide"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/reading"
)

func askReading(ask func(string, func(string) string, ...string)) {
	handlers := reading.Handlers(func(name string) (string, bool) { return "rules of seed", name == "seed" })
	run := func(name, args string, throughTools bool) string {
		answer, err := handlers[name](context.Background(), command.Caller{ThroughTools: throughTools}, []byte(args))
		if err != nil {
			var refusal *command.Refusal
			if !errors.As(err, &refusal) {
				return "failed: " + err.Error()
			}
			return refusal.Code + ": " + refusal.Message
		}
		if text, ok := answer.(command.Teaching); ok {
			return fmt.Sprintf("true %q", string(text))
		}
		return fmt.Sprintf("false %q", answer)
	}
	ask("reading skill", func(args string) string {
		return run("skill", args, false) + "\n" + run("skill", args, true)
	}, "", "{}", "null", `{"list":true}`, `{"reference":"delegation"}`, `{"reference":" delegation.md "}`, `{"reference":"delegation.md.md"}`, `{"reference":"nope\""}`, `{"reference":"../SKILL"}`, `{"reference":"../../x"}`,
		`{"reference":"  "}`, `{"command":"seed"}`, `{"command":" seed "}`, `{"command":"no such"}`, `{"command":"seed","list":true}`, `{"command":"seed","reference":"x"}`, `{"list":true,"reference":"x"}`, `{"list":true,"reference":" "}`)
	ask("reading guide", func(args string) string { return run("guide", args, false) },
		"", `{"topic":""}`, `{"topic":"`+guide.Topics()[0]+`"}`, `{"topic":"nope"}`)
	ask("reading pages", func(topic string) string {
		if topic == "" {
			return string(guide.Index())
		}
		page, err := guide.Topic(topic)
		if err != nil {
			return "failed: " + err.Error()
		}
		return string(page)
	}, "", guide.Topics()[0], "nope")
}
