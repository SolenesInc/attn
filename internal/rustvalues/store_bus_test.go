package rustvalues

import (
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

func TestTheStoresEventsAreAsRustsTestsSay(t *testing.T) {
	do := storeplay.Do
	fact := func(name, subject string) made {
		return made{"name": name, "subject": subject, "payload": "{}", "source": "test"}
	}
	at := func(second string) string { return "2025-01-01T00:00:" + second + "Z" }
	matchesScenes(t, "bus",
		aScene(t, "the event log", nil,
			do("BusBounds"), do("NewestBusEventAt"), do("AppendBusEvents", []made{}, at("01")), do("AppendBusEvents", []made{fact("a.one", "x"), {"name": "a.two", "subject": "y", "CreatedAt": at("09")}, fact("b", "x"), {"name": "a.one", "subject": "x", "payload": `{"text":"é 日本"}`}}, at("01.5")),
			do("NewestBusEventAt"), do("BusBounds"), do("BusEventsSince", 1, 2), do("BusEventsNamedBetween", 0, 3, "a.*", 10), do("BusEventsNamedBetween", 0, 4, "a.*", 1),
			do("BusEventsAbout", "a.one", []string{"x", "y"}, 0, 9), do("BusEventsAbout", "a.one", []string{}, 0, 9), do("BusPendingBytes", 2), do("BusPendingBytes", 9), do("BusEventTimeAt", 2), do("BusEventTimeAt", 9),
			do("BusProducers", []string{at("05"), at("00")}), do("BusProducers", []string{}), do("CompactBusEvents", []string{}, 9), do("CompactBusEvents", []string{"a.one", "a.two"}, 3), do("BusEventsSince", 0, 10), do("BusBounds")),
		aScene(t, "consumers and trimming", inHome("INSERT INTO garden_seed_event_receipts VALUES (1, ''), (3, ''), (99, '')", "INSERT INTO bus_consumers (name, cursor, filter, enabled, updated_at) VALUES ('odd', 0, CAST(x'61ff' AS TEXT), 0, '2025-01-01T00:00:00Z')"),
			do("SaveBusConsumer", made{"name": "one", "cursor": 1, "filter": "a.*", "enabled": true}, at("01")), do("SaveBusConsumer", made{"name": "one", "cursor": 5, "filter": "b", "enabled": false}, at("02")), do("SaveBusConsumer", made{"name": "off"}, at("02")),
			do("GetBusConsumer", "one"), do("GetBusConsumer", "nobody"), do("ListBusConsumers"), do("AppendBusEvents", []made{fact("a", "x"), fact("a", "y"), fact("a", "z")}, at("03")),
			do("TrimBusEvents", at("03")), do("TrimBusEvents", at("04")), do("SetBusConsumerCursor", "one", 2, at("05")), do("SetBusConsumerCursor", "off", 2, at("05")), do("SetBusConsumerCursor", "nobody", 2, at("05")),
			do("SetBusConsumerEnabled", "one", false, at("06")), do("SetBusConsumerEnabled", "nobody", true, at("06")), do("TrimBusEvents", at("04")), do("BusBounds"), do("DeleteBusConsumer", "one"), do("DeleteBusConsumer", "one"), do("ListBusConsumers")),
		aScene(t, "events that a source causes once", nil,
			do("AppendBusEventOnce", " ", "s", fact("a", "x"), at("01")), do("AppendBusEventOnce", "note", "s-1", fact("a", "x"), at("01")), do("AppendBusEventOnce", "note", "s-1", fact("a", "y"), at("02")), do("AppendBusEventOnce", "note", "s-1", fact("b", "y"), at("02")),
			do("AppendBusEventOnceReplacingSource", "note", "s-2", " s-1 ", made{"name": "a", "CreatedAt": at("30")}, at("03")), do("AppendBusEventOnceReplacingSource", "note", "s-2", "s-2", fact("a", "x"), at("03")), do("AppendBusEventOnce", "note", "s-1", fact("a", "x"), at("04"))),
		aScene(t, "files of seeds", nil,
			do("GardenSeedsWithFileObservation"), do("AppendGardenSeedFileObservation", "", fact("a", "x"), at("01")), do("AppendGardenSeedFileObservation", "c1", fact("a", ""), at("01")),
			do("AppendGardenSeedFileObservation", "c1", fact("a", "x"), at("01")), do("AppendGardenSeedFileObservation", "c1", fact("a", "x"), at("02")), do("AppendGardenSeedFileObservation", "c2", fact("a", "x"), at("03")),
			do("AppendGardenSeedFileTransferObservation", "", "", "c", fact("a", "x"), at("04")), do("AppendGardenSeedFileTransferObservation", "m-1", "", "c3", fact("a", "x"), at("04")), do("AppendGardenSeedFileTransferObservation", "m-1", "", "c4", fact("a", "x"), at("05")),
			do("AppendGardenSeedFileTransferObservation", "m-1", "", "c4", fact("a", "y"), at("05")), do("AppendGardenSeedFileTransferObservation", "m-2", "m-1", "c5", fact("a", "z"), at("06")), do("GardenSeedsWithFileObservation")))
}
