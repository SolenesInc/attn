package bridge

import (
	"bytes"
	"crypto/ed25519"
	"crypto/mldsa"
	"crypto/x509"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"fmt"
	"math"
	"math/rand/v2"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"golang.org/x/crypto/ssh"

	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/rustvalues"
)

type rustValues struct {
	Paths     []rustPath    `json:"paths"`
	Hellos    [][2]string   `json:"hellos"`
	Refusals  []rustRefusal `json:"refusals"`
	Frames    []string      `json:"frames"`
	BadFrames [][2]string   `json:"bad_frames"`
	HostKeys  [][2]string   `json:"host_keys"`
	Keys      []rustKey     `json:"keys"`
}

// rustPath is what was sent and reported read on a way, and what the way was taken for after each.
type rustPath struct {
	Events []string `json:"events"`
	After  []string `json:"after"`
}

type rustRefusal struct {
	Home, Outpost   Identity
	Instance, Build string
}

type rustKey struct {
	Pinned     string    `json:"pinned"`
	HandedOver string    `json:"handed_over"`
	Order      [2]string `json:"order"`
	Takes      string    `json:"takes"`
}

const (
	rustSent = iota
	rustReturned
	rustForgotten
)

func rustPathOf(seed uint64) rustPath {
	random := rand.New(rand.NewPCG(seed, 1))
	began := time.Unix(1_000, 0)
	flows := []*outputFlow{{}, {}}
	var path outputPath
	var said rustPath
	var now int64
	rate := []float64{200e3, 2e6, 10e6, 200e6}[seed%4]
	delay := []int64{1e6, 27e6, 54e6}[seed%3]
	after := func(op, flow, n, outstanding int64) {
		said.Events = append(said.Events, fmt.Sprint(op, flow, n, now, outstanding))
		next, learning := "never", "none"
		if !path.next.IsZero() {
			next = fmt.Sprint(path.next.Sub(began).Nanoseconds())
		}
		for i, flow := range flows {
			if path.learning == flow {
				learning = fmt.Sprint(i)
			}
		}
		said.After = append(said.After, fmt.Sprintf("%016x %s %d %t %s", math.Float64bits(path.rate), next, path.phase, path.drained, learning))
	}
	for range 300 {
		i := random.IntN(2)
		flow := flows[i]
		if flow.outstanding < 256<<10 && random.IntN(3) > 0 {
			n := 1 + random.IntN(outputChunkBytes)
			if random.IntN(4) > 0 {
				n = outputChunkBytes
			}
			path.sent(flow, n, began.Add(time.Duration(now)))
			flow.outstanding += n
			after(rustSent, int64(i), int64(n), int64(flow.outstanding))
			now += int64(float64(n) / rate * 1e9)
		} else if flow.outstanding > 0 {
			n := 1 + random.IntN(flow.outstanding)
			now += random.Int64N(delay)
			outstanding := flow.outstanding
			path.returned(flow, n, began.Add(time.Duration(now)))
			after(rustReturned, int64(i), int64(n), int64(outstanding))
			flow.outstanding -= n
			if flow.outstanding == 0 && path.learning == flow {
				path = outputPath{}
				after(rustForgotten, int64(i), 0, 0)
			}
		}
		if random.IntN(40) == 0 {
			now += random.Int64N(7e9)
		}
	}
	return said
}

func rustHellos(t *testing.T) [][2]string {
	whole := greeting(Identity{DaemonID: "d-1", Name: "<box> & é", Instance: "default", Build: Build{"1", "git:a", "p"}, Home: "h", HomeID: "d-h", ProjectsDirectory: "/p", MachineID: "m", Move: &MoveState{ID: "x", Step: "copy"}})
	whole.HostKey = "ssh-mldsa-65 AAAA"
	refused := greeting(Identity{DaemonID: "d-1"})
	refused.Refused = &Refusal{Reason: "build", Detail: "it is another"}
	var lines []string
	for _, said := range []hello{whole, refused, {Bridge: 1, Identity: Identity{DaemonID: "d"}}, {Bridge: 2}} {
		line, err := json.Marshal(said)
		if err != nil {
			t.Fatal(err)
		}
		lines = append(lines, string(line))
	}
	lines = append(lines, `{"bridge":2,"daemon_id":"d","move":null,"refused":null,"build":null,"more":[1]}`, `{"bridge":2,"daemon_id":7}`, `{"bridge":"2"}`, `[]`, `null`, `{`, "", `{"bridge":2.5}`, `{"bridge":2,"daemon_id":"d","build":{"version":1}}`)
	var said [][2]string
	for _, line := range lines {
		var read hello
		answer := "unreadable"
		if err := json.Unmarshal([]byte(line), &read); err == nil {
			again, err := json.Marshal(read)
			if err != nil {
				t.Fatal(err)
			}
			answer = string(again)
			if err := read.check(); err != nil {
				answer = "error: " + err.Error()
			}
		}
		said = append(said, [2]string{line, answer})
	}
	return said
}

func rustRefusals() []rustRefusal {
	said := []rustRefusal{
		{Home: Identity{DaemonID: "h", Instance: "a"}, Outpost: Identity{DaemonID: "o", Instance: "a"}},
		{Home: Identity{DaemonID: "h", Instance: "a\"b"}, Outpost: Identity{DaemonID: "o"}},
		{Home: Identity{DaemonID: "h", Instance: "a"}, Outpost: Identity{DaemonID: "o", Instance: "b\n"}},
		{Home: Identity{DaemonID: "h"}, Outpost: Identity{DaemonID: "o", Instance: "b"}},
		{Home: Identity{DaemonID: "h"}, Outpost: Identity{DaemonID: "o"}},
		{Home: Identity{DaemonID: "h", Build: Build{"1", "git:a", "p"}}, Outpost: Identity{DaemonID: "o", Build: Build{"1", "git:b", "p"}}},
	}
	for i := range said {
		if refusal := instanceRefusal(said[i].Home, said[i].Outpost); refusal != nil {
			said[i].Instance = refusal.Reason + ": " + refusal.Detail
		}
		if refusal := buildRefusal(said[i].Home, said[i].Outpost); refusal != nil {
			said[i].Build = refusal.Reason + ": " + refusal.Detail
		}
	}
	return said
}

func rustFrames(t *testing.T) (frames []string, bad [][2]string) {
	placement := pty.KittyPlacement{ImageID: 1, PlacementID: 2, Virtual: true, Z: -3, PixelWidth: 4, PixelHeight: 5, GridCols: 6, GridRows: 7, ViewportCol: -8, ViewportRow: 9, ViewportVisible: true, SourceX: 10, SourceY: 11, SourceWidth: 12, SourceHeight: 13, ImageGeneration: math.MaxUint64}
	for _, event := range []ptybackend.OutputEvent{
		{Kind: ptybackend.OutputEventKindOutput, Seq: math.MaxUint32, Data: []byte("a\x00\xff")},
		{Kind: ptybackend.OutputEventKindOutput},
		{Kind: "desync", Reason: "fell <behind> & \"so\""},
		{Kind: "resize", Cols: 80, Rows: 24, XPixel: 640, YPixel: 65535},
		{Kind: "kitty_placements", Seq: 5, Placements: []pty.KittyPlacement{placement, {}}},
	} {
		frame, err := encodeOutputEvent(event)
		if err != nil {
			t.Fatal(err)
		}
		frames = append(frames, hex.EncodeToString(frame))
	}
	for _, frame := range []string{"0000000101", "000000040100ff00", "0000000102", "00000003007b7d", "00000003005b5d"} {
		raw, err := hex.DecodeString(frame)
		if err != nil {
			t.Fatal(err)
		}
		event, taken, err := readOutputEvent(bytes.NewReader(raw))
		answer := fmt.Sprintf("%d %q", taken, event.Kind)
		var syntax *json.SyntaxError
		var mistyped *json.UnmarshalTypeError
		if errorAs(err, &syntax) || errorAs(err, &mistyped) {
			answer = "unreadable"
		} else if err != nil {
			answer = "error: " + err.Error()
		}
		bad = append(bad, [2]string{frame, answer})
	}
	return frames, bad
}

func errorAs[T error](err error, target *T) bool {
	as, ok := err.(T)
	if ok {
		*target = as
	}
	return ok
}

// oldHostKey is an Ed25519 key in the format of OpenSSH, which attn wrote until v0.18.0.
func oldHostKey(key ed25519.PrivateKey) []byte {
	public := []byte(key.Public().(ed25519.PublicKey))
	named := ssh.Marshal(struct {
		Name string
		Key  []byte
	}{ssh.KeyAlgoED25519, public})
	private := ssh.Marshal(struct {
		Check1, Check2 uint32
		Name           string
		Public, Pair   []byte
		Comment        string
	}{7, 7, ssh.KeyAlgoED25519, public, key, "attn"})
	for i := byte(1); len(private)%8 != 0; i++ {
		private = append(private, i)
	}
	block := append([]byte("openssh-key-v1\x00"), ssh.Marshal(struct {
		Cipher, KDF, Options string
		Keys                 uint32
		Public, Private      []byte
	}{"none", "none", "", 1, named, private})...)
	return pem.EncodeToMemory(&pem.Block{Type: "OPENSSH PRIVATE KEY", Bytes: block})
}

func rustHostKeys(t *testing.T) (files [][2]string, keys []rustKey) {
	der := func(key any) []byte {
		raw, err := x509.MarshalPKCS8PrivateKey(key)
		if err != nil {
			t.Fatal(err)
		}
		return pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: raw})
	}
	line := func(key any) string {
		signer, err := ssh.NewSignerFromKey(key)
		if err != nil {
			t.Fatal(err)
		}
		return authorizedKey(signer.PublicKey())
	}
	old := ed25519.NewKeyFromSeed(bytes.Repeat([]byte{5}, ed25519.SeedSize))
	now, err := mldsa.NewPrivateKey(mldsa.MLDSA65(), bytes.Repeat([]byte{9}, 32))
	if err != nil {
		t.Fatal(err)
	}
	windows := bytes.ReplaceAll(der(now), []byte("\n"), []byte("\r\n"))
	for _, data := range [][]byte{
		der(now), append(oldHostKey(old), der(now)...), append(der(old), der(now)...), append(der(now), oldHostKey(old)...),
		append([]byte("a remark\n\n"), der(now)...), windows, der(old), oldHostKey(old), []byte("no key\n"), nil,
		bytes.Replace(der(now), []byte("-----END"), []byte("-----FIN"), 1),
	} {
		path := filepath.Join(t.TempDir(), "key")
		if err := os.WriteFile(path, data, 0o600); err != nil {
			t.Fatal(err)
		}
		public, err := PublicHostKey(path)
		switch {
		case err != nil:
			public = "error"
		case public != line(now):
			kept, err := os.ReadFile(path)
			if err != nil || !bytes.HasPrefix(kept, data) {
				t.Fatalf("a new key replaced what the file held: %v", err)
			}
			public = "made"
		}
		files = append(files, [2]string{string(data), public})
	}
	for _, pinned := range []string{line(old), line(now), line(old) + " a comment", "", "# x\n\n" + line(old) + "\n", "ssh-ed25519 AAAA", "ssh-ed25519", "nothing at all", line(old)[:40], strings.Replace(line(old), " ", " \t ", 1)} {
		for _, handed := range []string{line(now), line(old), "", line(now) + " x"} {
			order := hostKeyAlgorithms(pinned)
			takes, _ := handedOverKey(pinned, handed)
			keys = append(keys, rustKey{pinned, handed, [2]string(order), takes})
		}
	}
	return files, keys
}

func TestTheRustDaemonsBridgeReckonsAsGos(t *testing.T) {
	if runtime.GOARCH != "amd64" {
		t.Skip("other processors round a product and a sum at once")
	}
	var values rustValues
	for seed := range uint64(12) {
		values.Paths = append(values.Paths, rustPathOf(seed))
	}
	values.Hellos, values.Refusals = rustHellos(t), rustRefusals()
	values.Frames, values.BadFrames = rustFrames(t)
	values.HostKeys, values.Keys = rustHostKeys(t)
	rustvalues.Matches(t, "../../rust/attn-links/testdata/bridge.json", values)
}
