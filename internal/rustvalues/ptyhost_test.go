package rustvalues

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyworker"
)

func TestTheRustDaemonsHostPackagesAnswerAsGos(t *testing.T) {
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}
	must := func(err error) {
		if err != nil {
			t.Fatal(err)
		}
	}
	marshal := func(value any) string {
		text, err := json.Marshal(value)
		must(err)
		return string(text)
	}
	orRefusal := func(value string, err error) string {
		if err != nil {
			return "refused: " + err.Error()
		}
		return value
	}

	messages := map[string]any{
		"ResponseEnvelope": ptyworker.ResponseEnvelope{}, "EventEnvelope": ptyworker.EventEnvelope{},
		"HelloParams": ptyworker.HelloParams{}, "HelloResult": ptyworker.HelloResult{}, "InfoResult": ptyworker.InfoResult{},
		"AttachResult": ptyworker.AttachResult{}, "ScreenSnapshotResult": ptyworker.ScreenSnapshotResult{}, "AttachParams": ptyworker.AttachParams{},
		"InputParams": ptyworker.InputParams{}, "ResizeParams": ptyworker.ResizeParams{}, "ResizeResult": ptyworker.ResizeResult{},
		"SignalParams": ptyworker.SignalParams{}, "SetThemeParams": ptyworker.SetThemeParams{}, "KittyImageParams": ptyworker.KittyImageParams{},
		"KittyImageResult": ptyworker.KittyImageResult{}, "ReadTextParams": ptyworker.ReadTextParams{},
		"HandoverParams": ptyhost.HandoverParams{}, "HandoverResult": ptyhost.HandoverResult{}, "SpawnParams": ptyhost.SpawnParams{},
		"CommitParams": ptyhost.CommitParams{}, "SpawnResult": ptyhost.SpawnResult{}, "HostInfoResult": ptyhost.HostInfoResult{},
		"RegistryEntry": ptyworker.RegistryEntry{}, "HostRegistry": ptyhost.HostRegistry{}, "ArtifactReceipt": ptyhost.ArtifactReceipt{},
		"Exit": harnesshost.Exit{},
	}
	var names []string
	for name := range messages {
		names = append(names, name)
	}
	ask("messages.empty", func(name string) string { return marshal(messages[name]) }, names...)
	ask("messages.full", func(name string) string {
		value := reflect.New(reflect.TypeOf(messages[name])).Elem()
		n := 0
		fill(value, &n)
		return marshal(value.Interface())
	}, names...)
	ask("request", func(params string) string {
		return marshal(ptyworker.RequestEnvelope{Type: "req", ID: "a-1", Method: "input", Params: json.RawMessage(params)})
	}, "null", "{}", "{\"data\":\"<&>\xe2\x80\xa8\"}")

	paths := func(root string) string {
		return marshal([]string{
			ptyhost.Root(root, "d-1"), ptyhost.RegistryDir(root, "d-1"), ptyhost.SessionRegistryPath(root, "d-1", "s 1"),
			ptyhost.HostRegistryDir(root, "d-1"), ptyhost.HostRegistryPath(root, "d-1", "i1"), ptyhost.LogPath(root, "d-1"),
			ptyhost.ArtifactsDir(root, "d-1"), ptyhost.ArtifactPath(root, "a1"),
			harnesshost.Root(root, "d-1"), harnesshost.AgentDir(root, "d-1", "a"), harnesshost.JournalPath(root), harnesshost.ExitPath(root),
		})
	}
	ask("paths", paths, "/data", "/data/", "", "rel/../x", "/ü")
	ask("socket_names", func(name string) string { return orRefusal(ptyhost.SocketPathIn("/data/sock", name)) },
		"abc", " abc\n", "", " ", "a/b", `a\b`, "..", "0123456789abcdef")
	ask("socket_roots", func(root string) string {
		path, err := ptyhost.SocketPathIn(root, strings.Repeat("0123456789", 12))
		if err != nil {
			return orRefusal("", err)
		}
		limit := 104
		if len(path) > limit {
			limit = 108
		}
		return marshal([]bool{len(path) == limit-1, strings.HasSuffix(path, ".sock")})
	}, "/data/sock", "/"+strings.Repeat("r", 60), "/"+strings.Repeat("r", 120))
	ask("socket_inside", func(path string) string {
		return orRefusal("inside", ptyhost.ValidateSocketPathIn("/data/sock/", path))
	}, "/data/sock/a.sock", "/data/sock//a.sock", "/data/sock/x/../a.sock", "/data/sock/x/a.sock", "/data/sock", "/data/a.sock", "/data/sock/..a.sock",
		"/data/sock/a.socket", "/data/sock/.sock", "/data/sock/a", "a.sock", "", "/data/sock2/a.sock")

	dir := t.TempDir()
	ask("artifact_ids", func(content string) string {
		path := filepath.Join(dir, "binary")
		must(os.WriteFile(path, []byte(content), 0o600))
		return orRefusal(ptyhost.HashArtifact(path))
	}, "", "a", "attn-pty-host", strings.Repeat("long ", 1_000))
	ask("changed", func(string) string {
		must(os.WriteFile(filepath.Join(dir, "binary"), []byte("a"), 0o600))
		_, err := ptyhost.ImportArtifact(filepath.Join(dir, "kept"), filepath.Join(dir, "binary"), "other")
		if !errors.Is(err, ptyhost.ErrArtifactChanged) {
			t.Fatal(err)
		}
		return err.Error()
	}, "")
	ask("written", func(string) string {
		at := time.Date(2026, 12, 24, 13, 0, 0, 120_000_000, time.UTC)
		must(ptyhost.WriteArtifactReceipt(dir, "a1", ptyhost.ArtifactReceipt{Reason: "<no>", CheckedAt: at}))
		must(ptyworker.WriteRegistryAtomic(filepath.Join(dir, "r", "s.json"), ptyworker.RegistryEntry{Version: 1, CWD: "/a&b"}))
		receipt, err := os.ReadFile(filepath.Join(dir, "a1", "receipt.json"))
		must(err)
		entry, err := os.ReadFile(filepath.Join(dir, "r", "s.json"))
		must(err)
		return string(receipt) + string(entry)
	}, "")

	folder := filepath.Join(dir, "folder")
	ask("refused", func(what string) string {
		must(os.RemoveAll(folder))
		must(os.MkdirAll(filepath.Join(folder, "a1", ptyhost.BinaryName, "full"), 0o700))
		must(os.MkdirAll(filepath.Join(folder, "s.json.tmp"), 0o700))
		var err error
		switch what {
		case "hash no file":
			_, err = ptyhost.HashArtifact(filepath.Join(folder, "none"))
		case "hash a folder":
			_, err = ptyhost.HashArtifact(folder)
		case "import a folder":
			_, err = ptyhost.ImportArtifact(folder, folder, "a1")
		case "write a record over a folder":
			err = ptyworker.WriteRegistryAtomic(filepath.Join(folder, "s.json"), ptyworker.RegistryEntry{})
		case "read no record":
			_, err = ptyworker.ReadRegistry(filepath.Join(folder, "none.json"))
		case "read a folder as a record":
			_, err = ptyworker.ReadRegistry(filepath.Join(folder, "a1"))
		}
		return strings.ReplaceAll(regexp.MustCompile(`host\.\d+\.tmp`).ReplaceAllString(err.Error(), "host.N.tmp"), dir, "T")
	}, "hash no file", "hash a folder", "import a folder", "write a record over a folder", "read no record", "read a folder as a record")
	ask("checked_at", func(at string) string {
		must(os.WriteFile(filepath.Join(dir, "a1", "receipt.json"), []byte(`{"checked_at":`+at+`}`), 0o600))
		receipt, err := ptyhost.ReadArtifactReceipt(dir, "a1")
		if err != nil {
			return "refused"
		}
		return receipt.CheckedAt.UTC().Format(time.RFC3339Nano)
	}, `"2026-12-24T13:00:00.5Z"`, `"2026-12-24T13:00:00+02:00"`, `""`, `"yesterday"`, "5")

	matches(t, "../../rust/attn-ptyhost/testdata/values.json", values)
}

// fill gives every field a value of its own that is not zero.
func fill(value reflect.Value, n *int) {
	*n++
	if value.Type() == reflect.TypeFor[time.Time]() {
		value.Set(reflect.ValueOf(time.Unix(1_800_000_000+int64(*n), 5_000_000).UTC()))
		return
	}
	if value.Type() == reflect.TypeFor[json.RawMessage]() {
		value.SetBytes([]byte(`{"n":[1,"x"]}`))
		return
	}
	switch value.Kind() {
	case reflect.String:
		value.SetString("<é>" + strings.Repeat("x", *n%7))
	case reflect.Bool:
		value.SetBool(true)
	case reflect.Int, reflect.Int32, reflect.Int64:
		value.SetInt(-int64(*n))
	case reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		value.SetUint(uint64(*n % 256))
	case reflect.Pointer:
		value.Set(reflect.New(value.Type().Elem()))
		fill(value.Elem(), n)
	case reflect.Slice:
		value.Set(reflect.MakeSlice(value.Type(), 2, 2))
		fill(value.Index(0), n)
		fill(value.Index(1), n)
	case reflect.Array:
		for i := range value.Len() {
			fill(value.Index(i), n)
		}
	case reflect.Struct:
		for i := range value.NumField() {
			fill(value.Field(i), n)
		}
	default:
		panic("no value for " + value.Type().String())
	}
}
