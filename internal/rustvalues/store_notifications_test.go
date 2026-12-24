package rustvalues

import (
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

const (
	noonOfNotifications  = "2025-01-01T12:00:00Z"
	laterOfNotifications = "2025-01-02T12:00:00.000000007Z"
	aCreatedFact         = "notification.created"
	aReadFact            = "notification.read"
)

var escapedInNotifications = "<&> é " + string(rune(0x2028))

func TestTheStoresNotificationsAreAsRustsTestsSay(t *testing.T) {
	matchesScenes(t, "notifications",
		profileNotificationScene(t), namedNotificationScene(t), resolveNotificationScene(t),
		damagedNotificationScene(t), refusedNotificationScene(t))
}

func aNotification(id, profile, severity, title string) made {
	return made{"ID": id, "ProfileID": profile, "Severity": severity, "Title": title, "Kind": "k <1>", "Body": escapedInNotifications, "SourceKind": "s", "SourceID": "src"}
}

func someActions() []made {
	return []made{{"kind": "open_session", "label": "Open " + escapedInNotifications, "target_id": "here"}, {}}
}

func profileNotificationScene(t *testing.T) scene {
	do := storeplay.Do
	add := func(profile, severity, title, at string, facts ...any) storeplay.Call {
		return do("AddNotification", append([]any{aNotification("ignored", profile, severity, title), at}, facts...)...)
	}
	full := aNotification("", workOfActivity, "critical", "everything")
	full["Detail"], full["Trigger"], full["Impact"], full["Cause"], full["Diagnostic"], full["Actions"] = "d", "t <1>", "i", "c", "line\nline", someActions()
	return aScene(t, "notifications of two profiles and of none", inHome(aWorkProfileOfActivity),
		do("ListNotifications", mine), do("UnreadNotificationCount", mine), do("UnreadCriticalNotifications", mine), do("MarkAllNotificationsRead", mine, noonOfNotifications, aReadFact),
		add("", " CRITICAL ", "everywhere", beforeOfActivity, aCreatedFact), add(mine, "warning", "mine", noonOfNotifications), add(mine, "nonsense", "mine too", "2025-01-01T12:00:01Z", "", aCreatedFact),
		add(workOfActivity, "", "work's", "2025-01-01T12:00:02Z", ""), add(workOfActivity, "WARNİNG", "dotted", "2025-01-01T12:00:03Z"), do("AddNotification", full, laterOfNotifications, aCreatedFact),
		do("ListNotifications", mine), do("ListNotifications", workOfActivity), do("ListNotifications", ""), do("ListNotifications", "nobody"),
		do("UnreadNotificationCount", mine), do("UnreadNotificationCount", workOfActivity), do("UnreadNotificationCount", ""),
		do("UnreadCriticalNotifications", mine), do("UnreadCriticalNotifications", workOfActivity), do("UnreadCriticalNotifications", ""),
		do("MarkAllNotificationsRead", mine, laterOfNotifications, aReadFact), do("MarkAllNotificationsRead", mine, laterOfNotifications, aReadFact),
		do("UnreadNotificationCount", mine), do("UnreadNotificationCount", workOfActivity), do("UnreadCriticalNotifications", workOfActivity), do("ListNotifications", mine),
		do("MarkAllNotificationsRead", workOfActivity, laterOfNotifications), do("ListNotifications", workOfActivity))
}

func namedNotificationScene(t *testing.T) scene {
	do := storeplay.Do
	named := func(method, id, profile, title, at string) storeplay.Call {
		return do(method, aNotification(id, profile, "Warning", title), at, aCreatedFact)
	}
	return aScene(t, "notifications with a name of their own", inHome(aWorkProfileOfActivity),
		do("EnsureNotification", aNotification("", mine, "info", "none"), noonOfNotifications), do("RaiseNotification", aNotification("", mine, "info", "none"), noonOfNotifications),
		do("GetNotification", "n <1>"), do("GetNotification", ""),
		named("EnsureNotification", "n <1>", workOfActivity, "first", noonOfNotifications), named("EnsureNotification", "n <1>", mine, "second", laterOfNotifications), do("GetNotification", "n <1>"),
		named("RaiseNotification", "n <1>", mine, "while unread", laterOfNotifications), do("GetNotification", "n <1>"),
		do("MarkNotificationRead", mine, "n <1>", laterOfNotifications, aReadFact), do("MarkNotificationRead", workOfActivity, "nothing", laterOfNotifications, aReadFact),
		do("MarkNotificationRead", workOfActivity, "n <1>", laterOfNotifications, aReadFact), do("MarkNotificationRead", workOfActivity, "n <1>", laterOfNotifications, aReadFact),
		named("EnsureNotification", "n <1>", mine, "after it was read", laterOfNotifications), do("GetNotification", "n <1>"),
		named("RaiseNotification", "n <1>", mine, "raised again", laterOfNotifications), do("GetNotification", "n <1>"),
		named("RaiseNotification", "n2", "", "raised new", beforeOfActivity), do("MarkNotificationRead", mine, "n2", noonOfNotifications), do("GetNotification", "n2"),
		named("EnsureNotification", "tie-a", mine, "tie a", noonOfNotifications), named("EnsureNotification", "tie-c", mine, "tie c", noonOfNotifications), named("EnsureNotification", "tie-b", "", "tie b", noonOfNotifications),
		do("ListNotifications", mine), do("UnreadCriticalNotifications", mine))
}

func resolveNotificationScene(t *testing.T) scene {
	do := storeplay.Do
	with := func(id string, actions any) storeplay.Call {
		rec := aNotification(id, workOfActivity, "info", id)
		rec["Actions"] = actions
		return do("EnsureNotification", rec, noonOfNotifications)
	}
	resolve := func(id string) storeplay.Call { return do("ResolveNotification", id, laterOfNotifications, aReadFact) }
	mark := func(id string) storeplay.Call {
		return do("MarkNotificationRead", workOfActivity, id, noonOfNotifications)
	}
	return aScene(t, "resolving notifications", inHome(aWorkProfileOfActivity),
		resolve("nothing"), with("no-actions", nil), with("empty-actions", []made{}), with("actions", someActions()), with("read", someActions()), with("read-empty", []made{}), with("quiet", someActions()),
		mark("read"), mark("read-empty"), do("GetNotification", "read"), do("GetNotification", "empty-actions"),
		resolve("no-actions"), resolve("no-actions"), resolve("empty-actions"), resolve("actions"), resolve("actions"), resolve("read"), resolve("read"), resolve("read-empty"),
		do("ResolveNotification", "quiet", laterOfNotifications),
		do("GetNotification", "no-actions"), do("GetNotification", "actions"), do("GetNotification", "read"), do("ListNotifications", workOfActivity))
}

func damagedNotificationScene(t *testing.T) scene {
	do := storeplay.Do
	row := func(id, profile, severity, actions, created, read string) string {
		return `INSERT INTO notifications (id, kind, severity, title, actions_json, profile_id, created_at, read_at) VALUES ('` + id + `', 'k', '` + severity + `', CAST(x'74ff' AS TEXT), '` + actions + `', '` + profile + `', '` + created + `', '` + read + `')`
	}
	return aScene(t, "stored notifications that do not read well", inHome(aWorkProfileOfActivity,
		row("odd", mine, " CRITICAL", "", "soon", "once"),
		row("nulls", mine, "critical", `[null,{"kind":null,"more":1},{"target_id":null}]`, "2025-01-01T05:00:00+05:00", ""),
		row("null", mine, "loud", "null", "0001-01-01T00:00:00Z", ""),
		row("empty", mine, "warning", "[]", "", ""),
		row("text", workOfActivity, "critical", "nope", "2025-01-01T00:00:00.000000000Z", ""),
		row("object", workOfActivity, "critical", "{}", "2025-01-02T00:00:00.000000000Z", "2025-01-03T00:00:00.000000000Z"),
		row("number", "profile-other", "critical", `[{"label":1}]`, "2025-01-02T00:00:00.000000000Z", "")),
		do("ListNotifications", mine), do("ListNotifications", workOfActivity), do("ListNotifications", "profile-other"),
		do("GetNotification", "odd"), do("GetNotification", "nulls"), do("GetNotification", "text"), do("GetNotification", "object"), do("GetNotification", "number"),
		do("UnreadNotificationCount", mine), do("UnreadCriticalNotifications", mine), do("UnreadCriticalNotifications", workOfActivity),
		do("ResolveNotification", "null", noonOfNotifications), do("ResolveNotification", "text", noonOfNotifications), do("GetNotification", "text"),
		do("MarkAllNotificationsRead", workOfActivity, noonOfNotifications, aReadFact), do("ResolveNotification", "object", noonOfNotifications), do("ListNotifications", workOfActivity))
}

func refusedNotificationScene(t *testing.T) scene {
	do := storeplay.Do
	refuse := func(name, on, when string) string {
		return `CREATE TRIGGER ` + name + ` BEFORE ` + on + ` WHEN ` + when + ` BEGIN SELECT RAISE(ABORT, 'refused <` + name + `>'); END`
	}
	read := `INSERT INTO notifications (id, kind, created_at, read_at) VALUES ('stuck', 'k', '', 'x'), ('open', 'k', '', '')`
	rec := func(id, kind string) made { return made{"ID": id, "Kind": kind} }
	return aScene(t, "writes that the database refuses", inHome(read,
		refuse("no_insert", "INSERT ON notifications", "NEW.kind = 'refused'"),
		refuse("no_delete", "DELETE ON notifications", "OLD.id = 'stuck'"),
		refuse("no_update", "UPDATE ON notifications", "OLD.id = 'open'"),
		refuse("no_event", "INSERT ON bus_events", "NEW.name = 'refused'")),
		do("AddNotification", rec("", "refused"), noonOfNotifications), do("AddNotification", rec("", "k"), noonOfNotifications, "refused"),
		do("EnsureNotification", rec("e", "refused"), noonOfNotifications), do("EnsureNotification", rec("e", "k"), noonOfNotifications, "refused"),
		do("RaiseNotification", rec("stuck", "k"), noonOfNotifications), do("RaiseNotification", rec("r", "refused"), noonOfNotifications), do("RaiseNotification", rec("r", "k"), noonOfNotifications, "refused"),
		do("ResolveNotification", "open", noonOfNotifications), do("MarkNotificationRead", mine, "open", noonOfNotifications), do("MarkAllNotificationsRead", mine, noonOfNotifications),
		do("EnsureNotification", rec("fine", "k"), noonOfNotifications), do("ResolveNotification", "fine", noonOfNotifications, "refused"), do("MarkNotificationRead", mine, "fine", noonOfNotifications, "refused"),
		do("GetNotification", "fine"), do("GetNotification", "e"), do("GetNotification", "r"))
}
