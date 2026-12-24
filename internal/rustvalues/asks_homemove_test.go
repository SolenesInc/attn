package rustvalues

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"syscall"
	"testing"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/homemove"
	"github.com/victorarias/attn/internal/setting"
)

const homeMoveChild = "HOME_MOVE_CHILD"

type homeMoveScene struct {
	Files map[string]string `json:"files"`
	Steps []string          `json:"steps"`
}

var homeMoveCrashes = []string{"home-move-apply-database", "home-move-apply-enrollment", "home-move-apply-files", "home-move-apply-roots"}

func TestHomeMoveChild(t *testing.T) {
	root := os.Getenv(homeMoveChild)
	if root == "" {
		return
	}
	dbPath := filepath.Join(root, "home.db")
	var err error
	if strings.HasPrefix(os.Getenv("ATTN_CRASH_AT"), "home-move-rollback") {
		_, err = homemove.Rollback(root, dbPath, "m-1")
	} else {
		_, _, err = homemove.Apply(root, dbPath, homemove.ApplyHooks{})
	}
	t.Fatalf("the move passed its crash point: %v", err)
}

func askHomeMove(t *testing.T, ask func(string, func(string) string, ...string)) {
	ask("homemove roots", func(question string) string {
		return fmt.Sprint(homemove.CheckRoots(strings.Split(question, ",")))
	}, slices.Concat(homemove.MovingRoots, homemove.NeverMoves, homemove.RewrittenFiles, []string{
		"", ".", "..", "/crew", "crew/", "./crew", "crew,asks", "crew,home.db", "../crew", "automation", "automation/runs/x", "plugins,daemon-id", "a \"b\" é\t",
	})...)
	ask("homemove paths", func(id string) string {
		return strings.Join([]string{
			homemove.Dir("/data", id), homemove.StagedDatabase("/data", id), homemove.StagedMirror("/data", id), homemove.Snapshot("/data", id),
			homemove.StagedChatLog("/data", id), homemove.ChatLogSnapshot("/data", id), homemove.StagedFiles("/data", id),
			homemove.PreMoveDatabase("/data", id), homemove.PreMoveMirror("/data", id),
		}, "\n")
	}, "m-1", "", "../x")
	ask("homemove records", func(question string) string {
		root := t.TempDir()
		buildHomeMove(t, root, map[string]string{"home-move/m-1/move.json": question})
		record, err := homemove.Read(root, "m-1")
		if err != nil {
			return "refused"
		}
		record.ID = "m-1"
		if err := homemove.Write(root, record); err != nil {
			return err.Error()
		}
		written, err := os.ReadFile(filepath.Join(homemove.Dir(root, "m-1"), "move.json"))
		if err != nil {
			t.Fatal(err)
		}
		return maskHomeMoveTimes(string(written))
	}, homeMoveRecords...)
	ask("homemove scenes", func(question string) string {
		var scene homeMoveScene
		if err := json.Unmarshal([]byte(question), &scene); err != nil {
			t.Fatal(err)
		}
		return actHomeMove(t, scene)
	}, homeMoveScenes(t)...)
}

var homeMoveRecords = []string{
	"{}", "null", "[]", "", "{", "3", `{"side":3}`, `{"step":"later","side":"beside"}`,
	`{"displaced":null}`, `{"displaced":[]}`, `{"displaced":["crew"],"roots":[],"files":[],"notebook":[],"paths":[],"stopped_runs":[],"closed_chiefs":[]}`,
	`{"displaced_disabled_plugins":""}`, `{"displaced_disabled_plugins":null}`, `{"displaced_disabled_plugins":"[\"a\"]","unknown":{"deep":[1]}}`,
	`{"roots":null,"files":null,"from":null,"enrollment":null,"started_at":null,"settled":null}`,
	`{"started_at":"2001-02-03T04:05:06.7Z","updated_at":"2001-02-03T04:05:06.7Z"}`,
	`{"id":"m-1","side":"from","home_id":"home-1","from":{"id":"ma","name":"laptop <&> é","daemon_id":"da"},"to":{"id":"mb","name":"desk","daemon_id":"db"},"step":"rolling-back","enrollment":{"role":"outpost","home_id":"home-1","home_daemon_id":"db","machine_id":"ma","home_machine_id":"mb","recorded_at":"2001-02-03T04:05:06Z"},"roots":["crew","plugins"],"files":[{"path":"crew/a","sha256":"ab","size":12,"mode":493},{"path":"crew/l","size":0,"link":"a"},{"path":"","size":-1,"mode":0}],"displaced":["crew"],"disabled_plugins":"[\"x\"]","displaced_disabled_plugins":"","notebook":[{"from":"a","to":"b"},{}],"paths":[{"kind":"seed","id":"s-1","title":"One","path":"/x"}],"target_returned":true,"stopped_runs":[{"automation":"a","definition_id":3,"run_id":"r","session_id":"s","profile_id":"p"},{"automation":"b","definition_id":0,"run_id":"","profile_id":""}],"closed_chiefs":["c-1"],"settled":true,"error":"it \t broke","started_at":"2001-02-03T04:05:06Z"}`,
}

func homeMoveScenes(t *testing.T) []string {
	record := func(id string, side homemove.Side, step homemove.Step, more string) string {
		return fmt.Sprintf(`{"id":%q,"side":%q,"home_id":"home-1","step":%q,"enrollment":{"role":"home","home_id":"home-1","home_daemon_id":"db","machine_id":"mb","recorded_at":"2001-02-03T04:05:06Z"},"started_at":"2001-02-03T04:05:06Z"%s}`, id, side, step, more)
	}
	const move = "home-move/m-1/"
	from := map[string]string{
		move + "move.json":           record("m-1", homemove.SideFrom, homemove.StepCommitted, `,"roots":["crew","plugins","asks","automation/runs","cloud_sign_key"]`),
		move + "mirror.db":           "db:the new mirror",
		move + "chatlog.db":          "db:the new chats",
		move + "snapshot.db":         "secrets",
		move + "chatlog-snapshot.db": "secrets",
		"home.db":                    "wal:the old home",
		"mirror.db":                  "db:an old mirror",
		"mirror.db-shm":              "stale",
		"machine.db":                 `db:machine:["own"]`,
		"chatlog.db":                 "wal:the old chats",
		"chatlog.db-shm":             "stale",
		"enrollment.json":            "{\"role\":\"home\"}\n",
		"notebook-sync/state.json":   "{\"at\":1}\n",
		"notebook-sync/other":        "stays",
		"crew/ada/letter.md":         "Dear crew",
		"crew/link":                  "link:ada/letter.md",
		"plugins/own/plugin.json":    "{}",
		"automation/runs/r-1/log":    "ran",
		"cloud_sign_key":             "key",
		"daemon-id":                  "da",
	}
	to := map[string]string{
		move + "move.json":                       record("m-1", homemove.SideTo, homemove.StepCommitted, `,"roots":["crew","plugins","asks","automation/runs","cloud_sign_key","attention-decisions.jsonl"],"disabled_plugins":"[\"brought\"]"`),
		move + "home.db":                         "db:the new home",
		move + "chatlog.db":                      "db:the new chats",
		move + "snapshot.db":                     "secrets",
		move + "files/crew/ada/letter.md":        "Dear crew",
		move + "files/plugins/new/plugin.json":   "{}",
		move + "files/automation/runs/r-1/log":   "ran",
		move + "files/cloud_sign_key":            "link:elsewhere",
		move + "files/attention-decisions.jsonl": "{}\n",
		"home.db":                                "wal:a home of its own",
		"mirror.db":                              "wal:the old mirror",
		"machine.db":                             `db:machine:["own"]`,
		"enrollment.json":                        "{\"role\":\"outpost\"}\n",
		"crew/bob/letter.md":                     "Dear me",
		"plugins/own/plugin.json":                "{}",
		"asks/a-1/shot.png":                      "png",
		"cloud_sign_key":                         "own key",
	}
	fresh := map[string]string{
		move + "move.json":       record("m-1", homemove.SideTo, homemove.StepCommitted, `,"roots":["crew","plugins"],"disabled_plugins":""`),
		move + "home.db":         "db:the new home",
		move + "files/crew/a":    "a",
		move + "files/plugins/b": "b",
	}
	with := func(files map[string]string, name, content string) map[string]string {
		files = maps.Clone(files)
		files[name] = content
		return files
	}
	without := func(files map[string]string, name string) map[string]string {
		files = maps.Clone(files)
		delete(files, name)
		return files
	}
	var scenes []string
	add := func(files map[string]string, steps ...string) {
		scene, err := json.Marshal(homeMoveScene{Files: files, Steps: steps})
		if err != nil {
			t.Fatal(err)
		}
		scenes = append(scenes, string(scene))
	}
	for _, files := range []map[string]string{from, to, fresh} {
		add(files, "apply", "apply", "rollback", "rollback", "apply")
		add(files, "apply, notebook fails", "apply", "abort")
		add(files, "rollback", "apply")
		add(files, "apply", "crash at home-move-rollback-mirror", "rollback")
		add(files, "crash at home-move-rollback-mirror", "rollback")
		for i, point := range homeMoveCrashes {
			add(files, "crash at "+point, "apply", "rollback")
			add(files, "crash at "+point, "rollback")
			for _, next := range homeMoveCrashes[i:] {
				add(files, "crash at "+point, "crash at "+next, "apply")
			}
		}
	}
	add(to, "apply, database fails", "apply, database fails", "rollback")
	add(to, "apply, database fails", "apply")
	add(without(from, "machine.db"), "apply", "rollback")
	add(without(to, "machine.db"), "apply", "rollback")
	add(without(from, move+"mirror.db"), "apply")
	add(without(to, move+"home.db"), "apply", "rollback")
	add(with(from, "home.db", strings.Repeat("not a database ", 100)), "apply", "rollback")
	add(with(to, "machine.db", "db:no such table"), "apply", "rollback")
	add(with(from, "asks", "a file where a folder belongs"), "apply", "rollback")
	add(with(to, move+"pre-move", "a file"), "apply")
	add(with(without(from, "mirror.db"), "mirror.db-wal/", "folder:"), "apply")
	for _, step := range []homemove.Step{homemove.StepStaged, homemove.StepCommitted, homemove.StepApplied, homemove.StepRolledBack, homemove.StepAborted, homemove.StepCommitting, homemove.StepRollingBack, homemove.StepDone, "later", ""} {
		files := map[string]string{move + "move.json": record("m-1", homemove.SideTo, step, ""), move + "snapshot.db": "secrets"}
		add(files, "latest", "apply")
		add(files, "abort", "latest")
		add(files, "rollback", "latest")
	}
	add(nil, "latest", "apply", "abort", "rollback")
	add(map[string]string{"home-move": "a file"}, "latest", "apply")
	add(map[string]string{move + "move.json/x": "a folder"}, "latest", "apply", "abort", "rollback")
	begun := func(id, at string) string { return fmt.Sprintf(`{"id":%q,"step":"staged","started_at":%q}`, id, at) }
	add(map[string]string{
		"home-move/a/move.json": begun("a", "2001"), "home-move/b/move.json": begun("b", "2003"), "home-move/c/move.json": begun("c", "2003"),
		"home-move/d/move.json": begun("d", "2002"), "home-move/e/other": "no record", "home-move/f": "a file", "home-move/g/move.json": begun("0", "2003"),
	}, "latest")
	return scenes
}

func actHomeMove(t *testing.T, scene homeMoveScene) string {
	t.Helper()
	root := t.TempDir()
	dbPath := filepath.Join(root, "home.db")
	buildHomeMove(t, root, scene.Files)
	var told []string
	tell := func(record homemove.Record, err error) {
		if err != nil {
			told = append(told, "failed: "+err.Error())
			return
		}
		told = append(told, fmt.Sprintf("%q %q", record.ID, record.Step))
	}
	for _, step := range scene.Steps {
		told = append(told, "== "+step)
		point, crashes := strings.CutPrefix(step, "crash at ")
		switch {
		case crashes:
			child := exec.Command(os.Args[0], "-test.run=^TestHomeMoveChild$")
			child.Env = append(os.Environ(), homeMoveChild+"="+root, "ATTN_CRASH_AT="+point)
			said, err := child.CombinedOutput()
			var exit *exec.ExitError
			killed := errors.As(err, &exit) && exit.Sys().(syscall.WaitStatus).Signal() == syscall.SIGKILL
			if !killed && !strings.Contains(string(said), "passed its crash point") {
				t.Fatalf("%s: %v: %s", step, err, said)
			}
			told = append(told, fmt.Sprintf("killed: %v", killed))
		case step == "latest":
			record, found, err := homemove.Latest(root)
			told = append(told, fmt.Sprintf("found: %v", found))
			tell(record, err)
		case step == "abort":
			tell(homemove.Record{}, homemove.Abort(root, "m-1"))
		case step == "rollback":
			tell(homemove.Rollback(root, dbPath, "m-1"))
		default:
			record, applied, err := homemove.Apply(root, dbPath, homemove.ApplyHooks{
				PrepareDatabase: func(record homemove.Record, ownHomeDB, ownMirrorDB string) error {
					told = append(told, fmt.Sprintf("prepare %s: %q %q", record.ID, ownHomeDB, ownMirrorDB))
					if step == "apply, database fails" {
						return errors.New("the database fails")
					}
					return nil
				},
				BeforeApplied: func(record homemove.Record) error {
					told = append(told, fmt.Sprintf("before applied: %s", record.Step))
					if step == "apply, notebook fails" {
						return errors.New("the notebook fails")
					}
					return nil
				},
			})
			told = append(told, fmt.Sprintf("applied: %v", applied))
			tell(record, err)
		}
		told = append(told, listHomeMove(t, root))
	}
	return maskHomeMoveTimes(strings.ReplaceAll(strings.Join(told, "\n"), root, "<root>"))
}

var homeMoveNow = regexp.MustCompile(`"20(2[4-9]|[3-9]\d)-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d*[1-9])?Z"`)

func maskHomeMoveTimes(text string) string {
	return homeMoveNow.ReplaceAllString(text, `"<now>"`)
}

func buildHomeMove(t *testing.T, root string, files map[string]string) {
	t.Helper()
	must := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	for _, name := range slices.Sorted(maps.Keys(files)) {
		content, path := files[name], filepath.Join(root, name)
		must(os.MkdirAll(filepath.Dir(path), 0o700))
		if content == "folder:" {
			must(os.MkdirAll(path, 0o700))
			continue
		}
		if target, ok := strings.CutPrefix(content, "link:"); ok {
			must(os.Symlink(target, path))
			continue
		}
		kind, note, _ := strings.Cut(content, ":")
		if kind != "db" && kind != "wal" {
			must(os.WriteFile(path, []byte(content), 0o600))
			continue
		}
		made := filepath.Join(t.TempDir(), "made.db")
		db, err := sql.Open("sqlite3", "file:"+made+"?_journal_mode=WAL")
		must(err)
		db.SetMaxOpenConns(1)
		_, err = db.Exec("PRAGMA wal_autocheckpoint = 0")
		must(err)
		if disabled, isMachine := strings.CutPrefix(note, "machine:"); isMachine {
			_, err = db.Exec("CREATE TABLE machine_settings (key TEXT PRIMARY KEY, value TEXT)")
			must(err)
			_, err = db.Exec("INSERT INTO machine_settings VALUES (?, ?), ('other', 'kept')", setting.DisabledPlugins.Key, disabled)
		} else {
			_, err = db.Exec("CREATE TABLE notes (v TEXT)")
			must(err)
			_, err = db.Exec("INSERT INTO notes VALUES (?)", note)
		}
		must(err)
		suffixes := []string{"", "-wal"}
		if kind == "db" {
			must(db.Close())
			suffixes = suffixes[:1]
		}
		for _, suffix := range suffixes {
			data, err := os.ReadFile(made + suffix)
			must(err)
			must(os.WriteFile(path+suffix, data, 0o600))
		}
		must(db.Close())
	}
}

func listHomeMove(t *testing.T, root string) string {
	t.Helper()
	var listed []string
	err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || path == root {
			return err
		}
		name, _ := filepath.Rel(root, path)
		info, err := entry.Info()
		if err != nil {
			return err
		}
		content := ""
		switch {
		case entry.IsDir():
			content = "folder"
		case info.Mode()&fs.ModeSymlink != 0:
			target, err := os.Readlink(path)
			listed = append(listed, name+" -> "+target)
			return err
		case strings.HasSuffix(name, "-wal"):
			content = "a log"
		default:
			data, err := os.ReadFile(path)
			if err != nil {
				return err
			}
			content = string(data)
			if strings.HasPrefix(content, "SQLite format 3\x00") {
				content = readHomeMoveDatabase(t, path)
			}
		}
		listed = append(listed, fmt.Sprintf("%s %o %s", name, info.Mode().Perm(), content))
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	slices.Sort(listed)
	return strings.Join(listed, "\n")
}

func readHomeMoveDatabase(t *testing.T, path string) string {
	t.Helper()
	copied := filepath.Join(t.TempDir(), "copied.db")
	for _, suffix := range []string{"", "-wal"} {
		data, err := os.ReadFile(path + suffix)
		if errors.Is(err, os.ErrNotExist) {
			continue
		}
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(copied+suffix, data, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	db, err := sql.Open("sqlite3", copied)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var machine bool
	if err := db.QueryRow("SELECT count(*) FROM sqlite_master WHERE name = 'machine_settings'").Scan(&machine); err != nil {
		t.Fatal(err)
	}
	query := "SELECT group_concat(v) FROM notes"
	if machine {
		query = "SELECT group_concat(row) FROM (SELECT key || '=' || value AS row FROM machine_settings ORDER BY key)"
	}
	var read string
	if err := db.QueryRow(query).Scan(&read); err != nil {
		t.Fatal(err)
	}
	return "database of " + read
}
