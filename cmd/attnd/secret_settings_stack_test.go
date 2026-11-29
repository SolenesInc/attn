package main_test

import (
	"bytes"
	"database/sql"
	"encoding/json"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func setSecretFromStdin(s *testworld.Stack, key, stdin string) testworld.Result {
	s.T.Helper()
	return s.Run(testworld.Invocation{Args: []string{"settings", "set", key, "-"}, Stdin: stdin})
}

func filesHolding(t *testing.T, dir string, values ...string) []string {
	t.Helper()
	var holding []string
	err := filepath.WalkDir(dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || !entry.Type().IsRegular() {
			return err
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		for _, value := range values {
			if bytes.Contains(data, []byte(value)) {
				rel, _ := filepath.Rel(dir, path)
				holding = append(holding, rel)
				break
			}
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return holding
}

func onlyTheDatabase(files []string) bool {
	return !slices.ContainsFunc(files, func(file string) bool {
		return !strings.HasPrefix(file, "attn.db") && !strings.HasPrefix(file, "backups"+string(filepath.Separator))
	})
}

func settingEntry(t *testing.T, s *testworld.Stack, key string) protocol.SettingEntry {
	t.Helper()
	var list protocol.SettingsListResult
	s.Attn("settings", "list", "--json").JSON(t, &list)
	for _, entry := range list.Entries {
		if entry.Key == key {
			return entry
		}
	}
	t.Fatalf("settings list --json has no %s", key)
	return protocol.SettingEntry{}
}

func TestASecretSettingShowsOnlyAsSetAndItsValueStaysInTheHomesDatabase(t *testing.T) {
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithoutAgentKit())
	home.UseTypeSafe()
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	requireStdout(t, home.Attn("settings", "set", "analytics.enabled", "true"), "true")
	key := setting.BroutTypeSafeKey.Key
	const fromHome, fromOutpost, homeWire, outpostWire = "ts-home-3f9a1c7e5d", "ts-outpost-8b2d4e6f0a", "ts-home-wire-71d0c3e9b4", "ts-outpost-wire-2a6f8c1e3d"
	values := []string{fromHome, fromOutpost, homeWire, outpostWire}
	setOverTheWire := func(app *testworld.Peer, value string) {
		t.Helper()
		answer := testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: key, Value: value, RequestID: protocol.Ptr(value)},
			protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == value })
		if !protocol.Deref(answer.Success) {
			t.Fatalf("set_setting %s over the wire: %s", key, protocol.Deref(answer.Error))
		}
	}
	remote := outpost.App()
	shownOnOutpost := func(want string) {
		t.Helper()
		testworld.Await(remote, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return m.Settings[key] == want })
		if got := outpost.Attn("settings", "get", key); got.Stdout != want+"\n" {
			t.Fatalf("settings get %s on the outpost = %+v, want %q", key, got, want)
		}
	}

	requireStdout(t, setSecretFromStdin(home, key, fromHome+"\n"), key+" = set")
	requireShown(t, home, key, setting.SecretInDatabase)
	if entry := settingEntry(t, home, key); protocol.Deref(entry.Value) != setting.SecretInDatabase {
		t.Fatalf("settings list --json shows %s as %+v", key, entry)
	}
	if table := home.Attn("settings", "list"); !strings.Contains(table.Stdout, key) || strings.Contains(table.Stdout, fromHome) {
		t.Fatalf("settings list:\n%s", table.Stdout)
	}
	if got := home.App().Initial.Settings[key]; got != setting.SecretInDatabase {
		t.Fatalf("the app's settings payload shows %s as %v", key, got)
	}
	shownOnOutpost(setting.SecretInDatabase)
	if entry := settingEntry(t, outpost, key); protocol.Deref(entry.Value) != setting.SecretInDatabase || !protocol.Deref(entry.SetAtHome) {
		t.Fatalf("settings list --json on the outpost shows %s as %+v", key, entry)
	}

	requireStdout(t, setSecretFromStdin(outpost, key, fromOutpost), key+" = set")
	setOverTheWire(remote, outpostWire)
	setOverTheWire(pair.App, homeWire)
	requireStdout(t, home.Attn("settings", "get", key), "set")
	if empty := setSecretFromStdin(home, key, ""); empty.Code == 0 || !strings.Contains(empty.Stderr, "read nothing from stdin") {
		t.Fatalf("an empty stdin must not clear the key: %+v", empty)
	}
	requireStdout(t, home.Attn("settings", "get", key), "set")
	requireStdout(t, home.Attn("settings", "set", "reviewer_model", "-"), "reviewer_model = -")

	records, err := json.Marshal(analyticsRows(t, pair.App))
	if err != nil {
		t.Fatal(err)
	}
	if len(records) < 10 || slices.ContainsFunc(values, func(value string) bool { return bytes.Contains(records, []byte(value)) }) {
		t.Fatalf("analytics records:\n%s", records)
	}

	requireStdout(t, home.Attn("settings", "set", key, ""), key+" = ")
	shownOnOutpost("")

	home.Stop()
	outpost.Stop()
	if held := filesHolding(t, outpost.Dir, values...); len(held) != 0 {
		t.Fatalf("the outpost holds the key in %v", held)
	}
	if held := filesHolding(t, home.Dir, homeWire); len(held) == 0 || !onlyTheDatabase(held) {
		t.Fatalf("the key the home's app set is in %v at the home, want only its database", held)
	}
	if held := filesHolding(t, home.Dir, values...); !onlyTheDatabase(held) {
		t.Fatalf("the home holds a key outside its database, in %v", held)
	}
	db, err := sql.Open("sqlite3", "file:"+filepath.Join(home.Dir, "attn.db")+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var events int
	if err := db.QueryRow(`SELECT count(*) FROM bus_events WHERE name = 'setting.changed' AND subject = ?`, key).Scan(&events); err != nil || events < len(values)+1 {
		t.Fatalf("the bus recorded %d changes of %s: %v", events, key, err)
	}
	for _, value := range values {
		var leaked int
		if err := db.QueryRow(`SELECT count(*) FROM bus_events WHERE instr(subject || payload, ?) > 0`, value).Scan(&leaked); err != nil || leaked != 0 {
			t.Fatalf("%d bus events hold %s: %v", leaked, value, err)
		}
	}
}
