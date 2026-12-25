package rustvalues

import (
	"bytes"
	endian "encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"hash/crc32"
	"image/png"
	"math"
	"math/rand/v2"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"unicode"
)

type golangValues struct {
	Lowered  string            `json:"lowered"`
	Folds    string            `json:"folds"`
	Errors   map[string]string `json:"errors"`
	Paths    string            `json:"paths"`
	Relative string            `json:"relative"`
	Joined   string            `json:"joined"`
	Lists    map[string]int    `json:"lists"`
	Tree     map[string]string `json:"tree"`
	Resolved map[string]string `json:"resolved"`
	Made     map[string]string `json:"made"`
	Letters  string            `json:"letters"`
	Digits   string            `json:"digits"`
	Uppers   string            `json:"uppers"`
	Lowers   string            `json:"lowers"`
	Floats   map[string]string `json:"floats"`
	Detected map[string]string `json:"detected"`
	Pictures map[string]string `json:"pictures"`
}

func TestTheRustDaemonsPathsAndTextsAreGos(t *testing.T) {
	values := golangValues{
		Lowered:  lowered(),
		Folds:    folds(),
		Errors:   map[string]string{"linux": systemErrors(t, "linux_amd64"), "macos": systemErrors(t, "darwin_arm64")},
		Paths:    paths(),
		Relative: relative(),
		Joined:   joined(),
		Lists:    map[string]int{},
		Tree:     tree,
		Resolved: map[string]string{},
		Made:     map[string]string{},
		Letters:  ranges(unicode.IsLetter),
		Digits:   ranges(unicode.IsDigit),
		Uppers:   ranges(unicode.IsUpper),
		Lowers:   ranges(unicode.IsLower),
		Floats:   floats(t),
		Detected: detected(),
		Pictures: pictures(),
	}
	for _, list := range []string{"", ":", "/a", "/a:/b", "/a::/b", ":/a"} {
		values.Lists[list] = len(filepath.SplitList(list))
	}
	root := planted(t)
	named := func(path string, err error) string {
		if err != nil {
			path = "error: " + err.Error()
		}
		return strings.ReplaceAll(path, root, "ROOT")
	}
	for _, path := range []string{
		"", "file", "dir", "dir/", "dir//sub/./inner", "file/x", "file/", "missing", "dir/missing/x", "to-dir/sub", "to-dir/..", "to-dir/sub/../..",
		"absolute/sub", "up/dir", "chain/sub/inner", "loop", "broken", "dir/sub/back/file", "to-file/x", "dir/../missing", "absolute/../file",
	} {
		values.Resolved[path] = named(filepath.EvalSymlinks(root + "/" + path))
	}
	t.Chdir(root)
	for _, path := range []string{"dir/../dir/sub", "to-dir/..", "to-dir/../file", "../nobody-has-this/..", ".", "./file", "up/../dir", "up/../../nobody-has-this", "dir/sub/back", "absolute", "absolute/sub/../missing", "chain/sub/inner"} {
		values.Resolved["./"+path] = named(filepath.EvalSymlinks(path))
	}
	for _, path := range []string{"new/one/two", "dir", "dir/new/", "file", "file/new", "to-dir/made", "to-file", "broken", "broken/x", "loop/x"} {
		values.Made[path] = named("made", os.MkdirAll(root+"/"+path, 0o755))
	}
	t.Chdir(filepath.Join(sourceFolder, "../.."))
	Matches(t, "rust/attn-rt/testdata/golang.json", values)
}

func pictures() map[string]string {
	sizes := map[string]string{}
	add := func(file []byte) {
		size, err := png.DecodeConfig(bytes.NewReader(file))
		sizes[hex.EncodeToString(file)] = fmt.Sprintf("%dx%d", size.Width, size.Height)
		if err != nil {
			sizes[hex.EncodeToString(file)] = err.Error()
		}
	}
	header := func(width, height uint32, rest ...byte) []byte {
		chunk := endian.BigEndian.AppendUint32([]byte("IHDR"), width)
		chunk = append(endian.BigEndian.AppendUint32(chunk, height), rest...)
		file := endian.BigEndian.AppendUint32([]byte("\x89PNG\r\n\x1a\n"), uint32(len(chunk)-4))
		return endian.BigEndian.AppendUint32(append(file, chunk...), crc32.ChecksumIEEE(chunk))
	}
	good := header(640, 480, 8, 6, 0, 0, 0)
	for cut := range len(good) + 1 {
		add(good[:cut])
	}
	broken := slices.Clone(good)
	broken[32]++
	add(broken)
	add([]byte("\xff\xd8\xff\xe0 a photo that is no PNG"))
	add(header(1, 1, 8, 6, 0, 0, 0, 0))
	for _, file := range [][]byte{header(0, 1, 8, 6, 0, 0, 0), header(1, 1<<31, 8, 6, 0, 0, 0), header(1<<31-1, 1<<31-1, 8, 6, 0, 0, 0), header(1, 1, 8, 6, 1, 0, 0), header(1, 1, 8, 6, 0, 1, 0), header(1, 1, 8, 6, 0, 0, 1), header(1, 1, 8, 6, 0, 0, 2)} {
		add(file)
	}
	chunk := func(kind string, body ...byte) []byte {
		chunk := append([]byte(kind), body...)
		return endian.BigEndian.AppendUint32(append(endian.BigEndian.AppendUint32(nil, uint32(len(body))), chunk...), crc32.ChecksumIEEE(chunk))
	}
	signature, plain := good[:8], good[8:]
	paletted := header(3, 2, 2, 3, 0, 0, 0)
	palette, clear, data, end := chunk("PLTE", 1, 2, 3, 4, 5, 6), chunk("tRNS", 9), chunk("IDAT", 7), chunk("IEND")
	own := chunk("CgBI", 1, 2, 3, 4)
	wrong := slices.Clone(palette)
	wrong[len(wrong)-1]++
	for _, chunks := range [][][]byte{
		{signature, own, plain}, {signature, own[:13]}, {signature, palette, plain}, {signature, data}, {signature, end},
		{signature, {0xff, 0, 0, 0}, []byte("CgBI")},
		{paletted}, {paletted, palette}, {paletted, palette, data}, {paletted, palette, data[:8]}, {paletted, palette, clear},
		{paletted, palette, clear[:9]}, {paletted, palette, own, clear}, {paletted, wrong, data}, {paletted, clear}, {paletted, data},
		{paletted, palette, palette}, {paletted, palette, end}, {paletted, paletted[8:]}, {paletted, chunk("PLTE")},
		{paletted, chunk("PLTE", 1, 2)}, {paletted, chunk("PLTE", make([]byte, 15)...)}, {paletted, palette, chunk("tRNS", make([]byte, 257)...)},
	} {
		add(bytes.Join(chunks, nil))
	}
	for _, depth := range []byte{0, 1, 2, 4, 8, 16} {
		for _, color := range []byte{0, 1, 2, 4, 6, 7} {
			add(header(3, 2, depth, color, 0, 0, 0))
		}
	}
	return sizes
}

func detected() map[string]string {
	random := rand.New(rand.NewPCG(3, 4))
	kinds := map[string]string{}
	add := func(data []byte) { kinds[hex.EncodeToString(data)] = http.DetectContentType(data) }
	ends := []string{"", " ", ">", "x", "\x00", "\x1b[0m", "\x0b", " text \xff\xfe"}
	for _, start := range []string{
		"", "plain", "<!DOCTYPE HTML", "<!doctype html", "<HTML", "<head", "<script", "<iframe", "<h1", "<div", "<font", "<table", "<a", "<style", "<title", "<b", "<body", "<br", "<p", "<!--", "<?xml", "<?XML",
		"%PDF-", "%!PS-Adobe-", "\xfe\xff", "\xff\xfe", "\xef\xbb\xbf", "\x00\x00\x01\x00", "\x00\x00\x02\x00", "BM", "GIF87a", "GIF89a", "GIF88a", "RIFF1234WEBPVP", "RIFF1234WEBPV", "\x89PNG\r\n\x1a\n", "\xff\xd8\xff",
		"FORM1234AIFF", "ID3", "OggS\x00", "MThd\x00\x00\x00\x06", "RIFF1234AVI ", "RIFF1234WAVE", "\x1a\x45\xdf\xa3", strings.Repeat("z", 34) + "LP", strings.Repeat("\x00", 34) + "LP", "\x00\x01\x00\x00", "OTTO", "ttcf", "wOFF", "wOF2",
		"\x1f\x8b\x08", "PK\x03\x04", "Rar!\x1a\x07\x00", "Rar!\x1a\x07\x01\x00", "Rar! ", "\x00asm",
		"\x00\x00\x00\x10ftypmp42\x00\x00\x00\x00", "\x00\x00\x00\x14ftypisom\x00\x00\x00\x00mp41", "\x00\x00\x00\x14ftypisommp41isom", "\x00\x00\x00\x10ftypisom\x00\x00\x00\x00", "\x00\x00\x00\x0fftypmp42\x00\x00\x00", "\x00\x00\x00\x00ftypmp42", "\x00\x00\x00\x08ftypmp42", "\x00\x00\x00\x0cftypmp4",
		strings.Repeat("a", 511) + "\x00", strings.Repeat("a", 512) + "\x00", strings.Repeat(" ", 511) + "<p>",
	} {
		for _, end := range ends {
			add([]byte(start + end))
			add([]byte("\t\n\x0c\r " + start + end))
		}
		if start != "" {
			add([]byte(start[:len(start)-1]))
		}
	}
	for range 300 {
		data := make([]byte, random.IntN(24))
		for i := range data {
			data[i] = byte(random.IntN(256))
			if random.IntN(2) == 0 {
				data[i] = byte(' ' + random.IntN(95))
			}
		}
		add(data)
	}
	return kinds
}

func floats(t *testing.T) map[string]string {
	random := rand.New(rand.NewPCG(1, 2))
	values := []float64{0, math.Copysign(0, -1), 1, -1.5, 0.1, 1e-6, 9e-7, 1e-7, 123456, 1234567, 1e20, 1e21, 1.5e300, 5e-324, math.MaxFloat64, 265849078712861.12, 616560266667929.2}
	for range 300 {
		tie := float64(random.Int64N(1<<53)) / float64(int64(1)<<random.IntN(12))
		values = append(values, tie, math.Float64frombits(random.Uint64()&^(1<<62)), -random.Float64()*1000)
	}
	spelled := map[string]string{}
	for _, value := range values {
		written, err := json.Marshal(value)
		if err != nil {
			t.Fatal(err)
		}
		spelled[strconv.FormatUint(math.Float64bits(value), 16)] = fmt.Sprintf("%s %v", written, value)
	}
	return spelled
}

var sourceFolder = func() string {
	folder, err := os.Getwd()
	if err != nil {
		panic(err)
	}
	return folder
}()

func lowered() string {
	var pairs strings.Builder
	for r := range unicode.MaxRune + 1 {
		if low := []rune(strings.ToLower(string(r))); valid(r) && low[0] != r {
			pairs.WriteRune(r)
			pairs.WriteRune(low[0])
		}
	}
	return pairs.String()
}

func ranges(is func(rune) bool) string {
	var ends strings.Builder
	for r := range unicode.MaxRune + 1 {
		if is(r) && (r == 0 || !is(r-1)) {
			ends.WriteRune(r)
		}
		if is(r) && (r == unicode.MaxRune || !is(r+1)) {
			ends.WriteRune(r)
		}
	}
	return ends.String()
}

func folds() string {
	var orbits []string
	for r := range unicode.MaxRune + 1 {
		orbit := []rune{r}
		for next := unicode.SimpleFold(r); next != r; next = unicode.SimpleFold(next) {
			orbit = append(orbit, next)
		}
		if valid(r) && len(orbit) > 1 && slices.Min(orbit) == r {
			orbits = append(orbits, string(orbit))
		}
	}
	return strings.Join(orbits, " ")
}

func valid(r rune) bool { return r < 0xD800 || r > 0xDFFF }

func systemErrors(t *testing.T, system string) string {
	root, err := exec.Command("go", "env", "GOROOT").Output()
	if err != nil {
		t.Fatal(err)
	}
	source := filepath.Join(strings.TrimSpace(string(root)), "src/syscall/zerrors_"+system+".go")
	file, err := parser.ParseFile(token.NewFileSet(), source, nil, 0)
	if err != nil {
		t.Fatal(err)
	}
	var lines []string
	ast.Inspect(file, func(node ast.Node) bool {
		spec, ok := node.(*ast.ValueSpec)
		if !ok || spec.Names[0].Name != "errors" {
			return true
		}
		for _, element := range spec.Values[0].(*ast.CompositeLit).Elts {
			entry := element.(*ast.KeyValueExpr)
			text, err := strconv.Unquote(entry.Value.(*ast.BasicLit).Value)
			if err != nil {
				t.Fatal(err)
			}
			lines = append(lines, entry.Key.(*ast.BasicLit).Value+" "+text)
		}
		return false
	})
	if len(lines) == 0 {
		t.Fatalf("%s names no errors", source)
	}
	return strings.Join(lines, "\n")
}

func spelled(alphabet string, longest int) []string {
	all, last := []string{""}, []string{""}
	for range longest {
		var longer []string
		for _, start := range last {
			for _, letter := range alphabet {
				longer = append(longer, start+string(letter))
			}
		}
		all, last = append(all, longer...), longer
	}
	return all
}

func paths() string {
	var lines []string
	for _, path := range append(spelled("/.a", 5), "/home/v/notes.tar.gz", "a.b/c", "é/ü.TXT", ".bashrc", "../../a/../b", "/../a") {
		lines = append(lines, strings.Join([]string{path, filepath.Clean(path), filepath.Dir(path), filepath.Base(path), filepath.Ext(path)}, "|"))
	}
	return strings.Join(lines, "\n")
}

func relative() string {
	var lines []string
	all := append(spelled("/.a", 3), "/a/b/c", "/a/b", "/a/bc", "a/b/c", "a/../b", "../a", "../../b")
	for _, from := range all {
		for _, to := range all {
			way, err := filepath.Rel(from, to)
			if err != nil {
				way = "error: " + err.Error()
			}
			lines = append(lines, from+"|"+to+"|"+way)
		}
	}
	return strings.Join(lines, "\n")
}

func joined() string {
	var lines []string
	parts := []string{"", "/", "a", "../b", "/c/", "."}
	for _, a := range parts {
		for _, b := range parts {
			for _, c := range parts {
				lines = append(lines, strings.Join([]string{a, b, c, filepath.Join(a, b, c)}, "|"))
			}
		}
	}
	return strings.Join(lines, "\n")
}

var tree = map[string]string{
	"file":          "",
	"dir/sub/inner": "",
	"dir/sub/back":  "-> ../..",
	"to-dir":        "-> dir",
	"to-file":       "-> file",
	"absolute":      "-> ROOT/dir",
	"up":            "-> ./dir/../",
	"chain":         "-> to-dir",
	"loop":          "-> loop",
	"broken":        "-> nowhere",
}

func planted(t *testing.T) string {
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	for name, content := range tree {
		path := filepath.Join(root, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		plant := func() error { return os.WriteFile(path, nil, 0o644) }
		if link, ok := strings.CutPrefix(content, "-> "); ok {
			plant = func() error { return os.Symlink(strings.ReplaceAll(link, "ROOT", root), path) }
		}
		if err := plant(); err != nil {
			t.Fatal(err)
		}
	}
	return root
}
