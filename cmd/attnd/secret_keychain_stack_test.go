package main_test

import (
	"database/sql"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func keychainItem(t *testing.T, s *testworld.Stack, key string) string {
	t.Helper()
	id, err := os.ReadFile(filepath.Join(s.Dir, enrollment.DaemonIDFileName))
	if err != nil {
		t.Fatal(err)
	}
	return "attn/" + strings.TrimSpace(string(id)) + "/" + key
}

func requireShown(t *testing.T, s *testworld.Stack, key, want string) {
	t.Helper()
	if got := s.Attn("settings", "get", key); got.Code != 0 || got.Stdout != want+"\n" {
		t.Fatalf("settings get %s = %+v, want %q", key, got, want)
	}
}

func storedSecrets(t *testing.T, s *testworld.Stack) map[string]string {
	t.Helper()
	db, err := sql.Open("sqlite3", "file:"+filepath.Join(s.Dir, "attn.db")+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	rows, err := db.Query(`SELECT key, value FROM secrets`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	stored := map[string]string{}
	for rows.Next() {
		var key, value string
		if err := rows.Scan(&key, &value); err != nil {
			t.Fatal(err)
		}
		stored[key] = value
	}
	return stored
}

func TestASecretGoesToTheKeychainWhenTheHomeFindsOneAndToTheDatabaseWhenItFindsNone(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithoutAgentKit())
	keychain := home.UseKeychain()
	typesafe := testworld.StartSystemOne(t)
	home.Start()
	key := setting.BroutSecrets.Key
	item := keychainItem(t, home, key)
	const inKeychain, refused, inDatabase = "ts-keychain-4e1a9c7b2d", "ts-refused-0b6d3f8e1c", "ts-database-7c2e5a9d4f"
	cleared := "routing = []\n"

	requireApplied(t, applyBroutAt(home, typeSafeDocument(typesafe.URL, inKeychain)))
	requireShown(t, home, key, setting.SecretInKeychain)
	if got := home.App().Initial.Settings[key]; got != setting.SecretInKeychain {
		t.Fatalf("the app's settings payload shows %s as %v", key, got)
	}
	if items := keychain.Items(); len(items) != 1 || items[item] != typeSafeSecrets(inKeychain) {
		t.Fatalf("the keychain holds %v, want %s", items, item)
	}

	keychain.Refuse("the login keyring is locked")
	if set := applyBroutAt(home, typeSafeDocument(typesafe.URL, refused)); set.Code == 0 || !strings.Contains(set.Stderr, "the login keyring is locked") {
		t.Fatalf("an apply the keychain refuses: %+v", set)
	}
	requireShown(t, home, key, setting.SecretInKeychain)
	if set := applyBroutAt(home, cleared); set.Code == 0 || !strings.Contains(set.Stderr, "the login keyring is locked") {
		t.Fatalf("a clear the keychain refuses: %+v", set)
	}
	if items := keychain.Items(); items[item] != typeSafeSecrets(inKeychain) {
		t.Fatalf("the keychain holds %v after it refused", items)
	}
	if shown := home.Attn("brout", "show"); !strings.Contains(shown.Stdout, "typesafe/jev-latest") {
		t.Fatalf("after the refused applies, attn brout show prints\n%s\nwant the document applied before", shown.Stdout)
	}
	keychain.Restore()

	requireApplied(t, applyBroutAt(home, cleared))
	requireShown(t, home, key, "")
	if items := keychain.Items(); len(items) != 0 {
		t.Fatalf("removing the key left %v in the keychain", items)
	}

	keychain.Remove()
	requireApplied(t, applyBroutAt(home, typeSafeDocument(typesafe.URL, refused)))
	requireShown(t, home, key, setting.SecretInDatabase)
	requireApplied(t, applyBroutAt(home, cleared))
	requireApplied(t, applyBroutAt(home, typeSafeDocument(typesafe.URL, inDatabase)))
	requireShown(t, home, key, setting.SecretInDatabase)
	if items := keychain.Items(); len(items) != 0 {
		t.Fatalf("with no keychain found, the keychain holds %v", items)
	}

	home.Stop()
	if held := filesHolding(t, home.Dir, inKeychain); len(held) != 0 {
		t.Fatalf("the key applied into the keychain is in %v", held)
	}
	if stored := storedSecrets(t, home); len(stored) != 1 || stored[key] != typeSafeSecrets(inDatabase) {
		t.Fatalf("the database's secrets: %v", stored)
	}
}

func TestAHomeMoveCarriesTheSecretAndEachNewHomeKeepsItWhereItKeepsSecrets(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	keychain := home.UseKeychain()
	typesafe := testworld.StartSystemOne(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	pair.Start()
	homeMachine := role(t, home).MachineID
	key := setting.BroutSecrets.Key
	item := keychainItem(t, home, key)
	const value = "ts-moving-9d3b7e1f5a"
	requireApplied(t, applyBroutAt(home, typeSafeDocument(typesafe.URL, value)))
	requireShown(t, home, key, setting.SecretInKeychain)

	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	moving := home.Attn("home", "move", "outpost", "--via", "oldhome", "--json")
	var move protocol.HomeMove
	if err := json.Unmarshal([]byte(moving.Stdout), &move); err != nil || move.Step != "committed" || move.Error != nil {
		t.Fatalf("move: %+v (%v)", moving, err)
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	finished := home.PauseAt(pausepoint.HomeMoveFinished)
	home.Start()
	if stored := storedSecrets(t, home); len(stored) != 0 {
		t.Fatalf("the old home's live database holds %v", stored)
	}
	if items := keychain.Items(); items[item] != typeSafeSecrets(value) {
		t.Fatalf("the old home's keychain item, which a rollback restores before bridging, is gone: %v", items)
	}
	outpost.Start()
	if !role(t, outpost).IsHome() {
		t.Fatalf("the outpost is not the home after the move: %+v", role(t, outpost))
	}
	requireShown(t, outpost, key, setting.SecretInDatabase)
	if stored := storedSecrets(t, outpost); stored[key] != typeSafeSecrets(value) {
		t.Fatalf("the new home's database holds %v", stored)
	}

	app := outpost.App()
	finished.Await()
	finished.Release()
	awaitConnected(t, app, homeMachine)
	if items := keychain.Items(); len(items) != 0 {
		t.Fatalf("the old home kept %v in its keychain after bridging to the new home", items)
	}
	awaitMachineNotebook(t, app, homeMachine, protocol.OutpostNotebookStateInSync)
	result := testworld.Request(app, protocol.HomeMoveMessage{Cmd: protocol.CmdHomeMove, Machine: homeMachine, Via: protocol.Ptr("outpost"), RequestID: protocol.Ptr("back")},
		protocol.EventHomeMoveResult, func(r protocol.HomeMoveResultMessage) bool { return r.RequestID == "back" })
	if !result.Success || result.HomeMove == nil || result.HomeMove.Step != "committed" || result.HomeMove.Error != nil {
		t.Fatalf("move back: %+v", result)
	}
	back := protocol.Deref(result.HomeMove.ID)
	outpost.AwaitStopped()
	home.AwaitStopped()
	outpost.Start()
	home.Start()
	if !role(t, home).IsHome() {
		t.Fatalf("the home did not move back: %+v", role(t, home))
	}
	requireShown(t, home, key, setting.SecretInKeychain)
	if items := keychain.Items(); len(items) != 1 || items[item] != typeSafeSecrets(value) {
		t.Fatalf("the keychain after the move back holds %v", items)
	}
	if stored := storedSecrets(t, home); len(stored) != 0 {
		t.Fatalf("the home that keeps the key in its keychain holds %v in its database", stored)
	}

	home.Stop()
	outpost.Stop()
	if held := filesHolding(t, home.Dir, value); len(held) != 0 {
		t.Fatalf("the home that keeps the key in its keychain holds it in %v", held)
	}
	rollback := filepath.Join("home-move", back, "pre-move") + string(filepath.Separator)
	for _, file := range filesHolding(t, outpost.Dir, value) {
		if !strings.HasPrefix(file, rollback) && !strings.HasPrefix(file, "backups"+string(filepath.Separator)) {
			t.Errorf("the former home holds the key in %s, outside the database a rollback restores and its backups", file)
		}
	}
}

func TestAMoveTheTargetNeverKeepsLeavesNoSecretInItsKeychain(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	keychain := outpost.UseKeychain()
	typesafe := testworld.StartSystemOne(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	outpost.Start()
	home.StartCrashingAt("home-move-staged")
	pair.Connect()
	key := setting.BroutSecrets.Key
	const value = "ts-rolled-back-4c8a2e"
	requireApplied(t, applyBroutAt(home, typeSafeDocument(typesafe.URL, value)))
	requireShown(t, home, key, setting.SecretInDatabase)
	item := keychainItem(t, outpost, key)

	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	_ = home.Attn("home", "move", "outpost", "--via", "oldhome")
	home.AwaitCrash()
	if items := keychain.Items(); len(items) != 0 {
		t.Fatalf("the target's keychain holds %v after it only staged the move", items)
	}

	home.Start()
	m := &movingPair{OutpostPair: pair, t: t}
	m.requireRoles(t, true)
	awaitConnected(t, home.App(), pair.Host)
	awaitMachineNotebook(t, home.App(), pair.Host, protocol.OutpostNotebookStateInSync)
	if move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
		t.Fatalf("move: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	outpost.CrashWhileStartingAt("home-move-apply-files")
	if items := keychain.Items(); items[item] != typeSafeSecrets(value) {
		t.Fatalf("the target's keychain holds %v once the move committed", items)
	}
	home.Start()
	if back := homeMoveJSON(t, home, "rollback"); back.Step != "rolling-back" {
		t.Fatalf("rollback: %s", describeMove(back))
	}
	m.restartAfterRollback()
	m.requireRoles(t, true)
	if items := keychain.Items(); len(items) != 0 {
		t.Fatalf("the target that rolled the move back holds %v in its keychain", items)
	}
	requireShown(t, home, key, setting.SecretInDatabase)
	if stored := storedSecrets(t, home); stored[key] != typeSafeSecrets(value) {
		t.Fatalf("the home that rolled back holds %v", stored)
	}
}
