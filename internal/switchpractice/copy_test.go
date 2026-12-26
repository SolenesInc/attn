package switchpractice_test

import (
	"bytes"
	"database/sql"
	"encoding/json"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/switchpractice"
)

const (
	planted = "planted-key-0123456789"
	pasted  = "sk-ant-planted0123456789abcdefghij"
)

func TestACopyHoldsNoKeyOfTheOriginal(t *testing.T) {
	from := t.TempDir()
	opened, _, err := store.Open(filepath.Join(from, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	for key, value := range map[string]string{"analytics.subject_secret": planted, "your_name": "Someone"} {
		if err := opened.SetSettingChecked(key, value); err != nil {
			t.Fatal(err)
		}
	}
	opened.Close()
	db, err := sql.Open("sqlite3", filepath.Join(from, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	for _, secret := range switchpractice.Secrets {
		if secret.Table != "settings" {
			plant(t, db, secret.Table)
		}
	}
	for _, before := range []string{"Use ", `{"text":"My key:\n`, `{"text":"My key:\u000a`, "\x1b[1;32m"} {
		if _, err := db.Exec("INSERT INTO authors (author, muted) VALUES (?, 0)", before+pasted+`"}`); err != nil {
			t.Fatal(err)
		}
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"agent-key", "bridge_host_key", "client-token", "cloud_sign_key", "backups/home.db"} {
		path := filepath.Join(from, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(planted), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	manifest := filepath.Join(from, "modules", "profile-1", "board", "module.toml")
	for path, text := range map[string]string{
		manifest: "name = \"board\"\n# " + pasted + "\n",
		filepath.Join(filepath.Dir(manifest), "main.luau"):                                 "return {}\n",
		filepath.Join(filepath.Dir(manifest), ".env"):                                      planted,
		filepath.Join(filepath.Dir(manifest), "data.json"):                                 planted,
		filepath.Join(from, "modules", "profile-1", ".data", "board", "notes.json"):        planted,
		filepath.Join(from, "modules", "profile-1", ".versions", "board", "versions.json"): `{"versions":[{"number":1,"files":{"module.toml":{"hash":"aa"},".env":{"hash":"bb"}}}]}`,
		filepath.Join(from, "modules", "profile-1", ".versions", "board", "files", "aa"):   "name = \"board\"\n",
		filepath.Join(from, "modules", "profile-1", ".versions", "board", "files", "bb"):   planted,
		filepath.Join(from, "modules", "profile-1", ".files", "board", "session"):          planted,
	} {
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	before := contents(t, from)
	if !holds(before, planted) || !holds(before, pasted) {
		t.Fatal("the original holds no planted key, so this test proves nothing")
	}

	private := filepath.Join(t.TempDir(), "private")
	if _, err := switchpractice.New(t.Context(), from, private); err != nil {
		t.Fatal(err)
	}

	copied := contents(t, private)
	for path, raw := range copied {
		for _, key := range []string{planted, pasted} {
			if at := bytes.Index(raw, []byte(key)); at >= 0 {
				t.Errorf("%s holds a planted key at byte %d: %q", path, at, raw[max(0, at-80):at+len(key)])
			}
		}
		if name := filepath.Base(path); name != "CACHEDIR.TAG" && !slices.Contains(append(switchpractice.Databases, switchpractice.Files...), name) &&
			!strings.HasPrefix(path, filepath.Join(private, "original", "modules", "profile-1")) {
			t.Errorf("the copy holds the file %s", path)
		}
	}
	for path, raw := range contents(t, from) {
		if was, there := before[path]; !there && !strings.HasSuffix(path, "-shm") && len(raw) > 0 || there && !bytes.Equal(was, raw) {
			t.Errorf("the copy changed %s of the original", path)
		}
	}
	if raw := string(copied[filepath.Join(private, "original", "modules", "profile-1", "board", "module.toml")]); !strings.HasPrefix(raw, "name = \"board\"\n") {
		t.Errorf("the copied module.toml is %q", raw)
	}
	if raw, there := copied[filepath.Join(private, "original", "modules", "profile-1", "board", "data.json")]; !there || len(raw) > 0 {
		t.Errorf("the copy holds another file of a module: %t, with %q, want it empty", there, raw)
	}
	if raw := string(copied[filepath.Join(private, "original", "modules", "profile-1", ".versions", "board", "files", "aa")]); raw != "name = \"board\"\n" {
		t.Errorf("the copied module.toml of a kept version is %q", raw)
	}
	info, err := os.Stat(private)
	if err != nil {
		t.Fatal(err)
	}
	if info.Mode().Perm() != 0o700 {
		t.Errorf("the private folder has mode %v", info.Mode())
	}
	kept, err := switchpractice.Read(filepath.Join(private, "original"), switchpractice.Printed)
	if err != nil {
		t.Fatal(err)
	}
	if len(kept["home.db authors"].Rows) != 4 || len(kept["home.db settings"].Rows) != 1 || len(kept["home.db delegation_operations"].Rows) != 1 {
		t.Error("the copy lost rows that hold no key")
	}
	if err := switchpractice.Delete(private); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(private); !os.IsNotExist(err) {
		t.Errorf("after the delete the private folder is there: %v", err)
	}
}

func TestACopyHoldsNoPartOfAKeyThatWasPastedIntoAnIndexedDocument(t *testing.T) {
	const tail = "Kwyjibo0123456789Zyxwvut98Qponmlk"
	parts := []string{"kwyji", "zyxwv", "qponm"}
	from := t.TempDir()
	opened, _, err := store.Open(filepath.Join(from, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	collection := docstore.CollectionSchema{Namespace: "core/practice", Collection: "notes", Text: []string{"title", "body"}}
	if _, err := opened.DefineDocumentCollection(collection, time.Now()); err != nil {
		t.Fatal(err)
	}
	stored, _, err := opened.DocumentCollection(collection.Namespace, collection.Collection)
	if err != nil {
		t.Fatal(err)
	}
	for i, form := range []string{"sk-ant-%s", "ghp_%s", "github_pat_%s", "npm_%s", "glpat-%s", "xoxb-%s", "tskey-%s", "hvs.%s",
		"Bearer %s", "Bearer\n%s", "Bearer\\n%s", "sk-XXXXXXXXXXXXXXXXXXXXXXXX %.0s", "ghp_xxxxxxxxxxxxxxxxxxxxxxxx %.0s", "-----BEGIN PRIVATE KEY-----\n%s\n-----END PRIVATE KEY-----"} {
		key := fmt.Sprintf(form, tail)
		body, err := json.Marshal(map[string]string{"title": "Harmless " + key, "body": "The key is\n" + key + "\nand it is harmless"})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := opened.PutDocument(*stored, fmt.Sprint("note-", i), body, time.Now(), nil); err != nil {
			t.Fatal(err)
		}
	}
	opened.Close()
	held := func(folder string) (out []string) {
		for path, raw := range contents(t, folder) {
			for _, part := range parts {
				if bytes.Contains(bytes.ToLower(raw), []byte(part)) {
					out = append(out, filepath.Base(path)+" holds "+part)
				}
			}
		}
		return out
	}
	if len(held(from)) < len(parts) {
		t.Fatal("the original holds no planted key, so this test proves nothing")
	}

	private := filepath.Join(t.TempDir(), "private")
	if _, err := switchpractice.New(t.Context(), from, private); err != nil {
		t.Fatal(err)
	}

	if left := held(private); len(left) > 0 {
		t.Errorf("the copy holds parts of a pasted key: %v", left)
	}
	copied, _, err := store.Open(filepath.Join(private, "original", "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer copied.Close()
	for word, want := range map[string]int{"harmless": 14, "kwyjibo0123456789": 0, "zyxwvut98": 0, "qponmlk": 0} {
		found, err := copied.MatchText(collection, []string{word}, "")
		if err != nil {
			t.Fatal(err)
		}
		if len(found) != want {
			t.Errorf("a search of the copy for %q finds %d documents, want %d", word, len(found), want)
		}
	}
}

func TestACopyIsRefusedWhenAKeyIsLeftInAnotherForm(t *testing.T) {
	from := t.TempDir()
	opened, _, err := store.Open(filepath.Join(from, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	opened.Close()
	db, err := sql.Open("sqlite3", filepath.Join(from, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	for _, author := range []string{"the key ghp_Kwyjibo0123456789Zyxwvut98", "a branch kwyjibo0123456789zyxwvut98"} {
		if _, err := db.Exec("INSERT INTO authors (author, muted) VALUES (?, 0)", author); err != nil {
			t.Fatal(err)
		}
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}

	private := filepath.Join(t.TempDir(), "private")
	_, err = switchpractice.New(t.Context(), from, private)

	if err == nil || !strings.Contains(err.Error(), "authors.author") || strings.Contains(strings.ToLower(err.Error()), "kwyj") {
		t.Errorf("the copy ends with %v, want a refusal that names the column and not its text", err)
	}
	if _, err := os.Stat(private); !os.IsNotExist(err) {
		t.Errorf("after the refusal the private folder is there: %v", err)
	}
}

// plant writes one row in which every column that may hold text holds the planted key.
func plant(t *testing.T, db *sql.DB, table string) {
	t.Helper()
	rows, err := db.Query("SELECT name, type FROM pragma_table_info(?)", table)
	if err != nil {
		t.Fatal(err)
	}
	var names, values []string
	for rows.Next() {
		var name, kind string
		if err := rows.Scan(&name, &kind); err != nil {
			t.Fatal(err)
		}
		value := "'" + planted + "'"
		if strings.Contains(kind, "INT") {
			value = "0"
		}
		if strings.HasSuffix(table, "_settings") && name == "key" {
			value = "'service_token'"
		}
		if table == "machines" && name == "transport" {
			value = "'ssh'"
		}
		names, values = append(names, name), append(values, value)
	}
	if len(names) == 0 {
		return
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	statement := fmt.Sprintf("INSERT INTO %q (%s) VALUES (%s)", table, strings.Join(names, ","), strings.Join(values, ","))
	if _, err := db.Exec(statement); err != nil {
		t.Fatalf("%s: %v", statement, err)
	}
	if table == "machines" || table == "delegation_operations" {
		for _, name := range names {
			if name != "host_key" && name != "worktree_token" {
				_, _ = db.Exec(fmt.Sprintf("UPDATE %q SET %q = 'other' WHERE %[2]q = '%s'", table, name, planted))
			}
		}
	}
}

func contents(t *testing.T, folder string) map[string][]byte {
	t.Helper()
	out := map[string][]byte{}
	err := filepath.WalkDir(folder, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		out[path], err = os.ReadFile(path)
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	return out
}

func holds(files map[string][]byte, text string) bool {
	for _, raw := range files {
		if bytes.Contains(raw, []byte(text)) {
			return true
		}
	}
	return false
}
