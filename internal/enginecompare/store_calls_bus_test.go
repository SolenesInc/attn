package enginecompare_test

import "maps"

func (p picker) event() map[string]any {
	return map[string]any{"name": p.one("a.one", "a.two", "b", ""), "subject": p.one("x", "y", ""), "payload": p.text(), "source": p.one("test", ""), "CreatedAt": p.at()}
}

// plainEvents have no time of their own: Go uses that of one among several, and not that of a single one.
func (p picker) plainEvents() []any {
	return p.some(4, func() any {
		event := p.event()
		delete(event, "CreatedAt")
		return event
	})
}

// at is a moment that is always there.
func (p picker) at() string {
	for {
		if at := p.moment(); at != "" {
			return at
		}
	}
}

func (p picker) consumer() string { return p.one("one", "two", "nobody") }

func init() {
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"AppendBusEvents":  func(p picker) []any { return []any{p.plainEvents(), p.at()} },
		"NewestBusEventAt": nothing,
		"BusEventsSince":   func(p picker) []any { return []any{p.Intn(800), 1 + p.Intn(5)} },
		"BusEventsNamedBetween": func(p picker) []any {
			return []any{p.Intn(800), p.Intn(800), p.one("a.*", "b", "*", "?.one"), p.Intn(5)}
		},
		"BusEventsAbout": func(p picker) []any {
			return []any{p.one("a.one", "b"), p.some(3, func() any { return p.one("x", "y", "") }), p.Intn(800), p.Intn(800)}
		},
		"BusBounds":      nothing,
		"GetBusConsumer": func(p picker) []any { return []any{p.consumer()} },
		"SaveBusConsumer": func(p picker) []any {
			return []any{map[string]any{"name": p.one("one", "two"), "cursor": p.Intn(100), "filter": p.one("a.*", ""), "enabled": p.flip()}, p.at()}
		},
		"SetBusConsumerCursor":  func(p picker) []any { return []any{p.consumer(), p.Intn(800), p.at()} },
		"SetBusConsumerEnabled": func(p picker) []any { return []any{p.consumer(), p.flip(), p.at()} },
		"DeleteBusConsumer":     func(p picker) []any { return []any{p.consumer()} },
		"ListBusConsumers":      nothing,
		"TrimBusEvents":         func(p picker) []any { return []any{p.at()} },
		"CompactBusEvents":      func(p picker) []any { return []any{p.some(2, func() any { return p.one("a.one", "b") }), p.Intn(800)} },
		"BusProducers":          func(p picker) []any { return []any{p.some(3, func() any { return p.at() })} },
		"BusPendingBytes":       func(p picker) []any { return []any{p.Intn(800)} },
		"BusEventTimeAt":        func(p picker) []any { return []any{p.Intn(800)} },
		"AppendBusEventOnce":    func(p picker) []any { return []any{p.one("note", "ask"), p.one("s-1", "s-2", ""), p.event(), p.at()} },
		"AppendBusEventOnceReplacingSource": func(p picker) []any {
			return []any{p.one("note", "ask"), p.one("s-1", "s-2", "s-3"), p.one("s-1", " s-2 ", ""), p.event(), p.at()}
		},
		"AppendGardenSeedFileObservation": func(p picker) []any { return []any{p.one("c-1", "c-2", ""), p.event(), p.at()} },
		"AppendGardenSeedFileTransferObservation": func(p picker) []any {
			return []any{p.one("m-1", "m-2", "m-3", ""), p.one("m-1", "m-2", ""), p.one("c-1", "c-2"), p.event(), p.at()}
		},
		"GardenSeedsWithFileObservation": nothing,
	})
}
