package enginecompare_test

import (
	"encoding/json"
	"fmt"
	"math/rand"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/docstore"
)

const madeUpDocuments = 400

var texts = []string{
	"", " ", "open", "growing", "Growing", "the quick brown fox jumps over the lazy dog",
	"parseHTTPRequest2 snake_case_name kebab-case-name __init__ HTMLParser iPhone15Pro x86_64",
	"<b>bold</b> & \"quoted\" 'single' \\ back/slash", "line one\nline two\r\n\ttabbed",
	"Straße STRASSE İstanbul ıspanak ΟΔΟΣ ὈΔΥΣΣΕΎΣ ǅ ﬁne", "日本語のテキスト 漢字かな交じり文 中文字符", "한국어 텍스트",
	"שלום עולם مرحبا بالعالم", "नमस्ते दुनिया ๓๔๕ ٣٤٥", "👩‍👩‍👧‍👦 🇸🇪 👍🏽 ❤️", "e\u0301 \u00e9 a\u0308\u0323",
	"zero\u200bwidth\u200dand\ufeffmarks\u2028line\u2029paragraph", "\u0001\u001f\u007f\u0085 controls",
	"𝕏𝕐 math", "s-7k3f9m", "2026-12-23T12:00:00Z", "null", "true", "0", "-0", "1e3", "007",
}

// raws are values as they stand in a body, among them some that no encoder writes.
var raws = []string{
	"null", "true", "false", "0", "-0", "0.0", "1", "-1", "3.14159", "1e3", "1E-7", "1e308", "9007199254740993",
	"9223372036854775807", "9223372036854775808", "12345678901234567890", "0.1000000000000000055511151231257827",
	"[]", "{}", `[1, [2, {"a": null}]]`, `{"nested": {"deep": ["x", 1.50, true]}}`,
	`"\ud800 alone"`, `"\ud83d\ude00 pair"`, `"\u003cb\u003e\/"`, `"nul \u0000 inside"`,
}

func encoded(text string) string {
	out, err := json.Marshal(text)
	if err != nil {
		panic(err)
	}
	return string(out)
}

func words(rng *rand.Rand, n int) string {
	var out strings.Builder
	for range n {
		out.WriteString(texts[rng.Intn(len(texts))])
		out.WriteString([]string{" ", ". ", "\n", ", ", "-", "_"}[rng.Intn(6)])
	}
	return out.String()
}

// value is mostly one that fits the type of its field, and sometimes any other.
func value(rng *rand.Rand, kind docstore.FieldType) string {
	if rng.Intn(6) == 0 {
		return raws[rng.Intn(len(raws))]
	}
	switch kind {
	case docstore.FieldNumber:
		return []string{fmt.Sprint(rng.Intn(50)), fmt.Sprint(rng.NormFloat64()), fmt.Sprint(rng.Int63()), fmt.Sprintf("%.17g", rng.ExpFloat64()*1e5)}[rng.Intn(4)]
	case docstore.FieldBool:
		return fmt.Sprint(rng.Intn(2) == 0)
	default:
		if rng.Intn(3) == 0 {
			return encoded(words(rng, 1+rng.Intn(4)))
		}
		return encoded(texts[rng.Intn(len(texts))])
	}
}

func madeUpBody(rng *rand.Rand, c collection) string {
	var members []string
	member := func(name, value string) {
		space := []string{"", " ", "\n  "}[rng.Intn(3)]
		members = append(members, encoded(name)+":"+space+value)
	}
	for _, field := range c.fields {
		if rng.Intn(5) > 0 {
			member(field.Name, value(rng, field.Type))
		}
	}
	for _, name := range c.text {
		const long = 3000
		switch rng.Intn(20) {
		case 0:
		case 1:
			member(name, "null")
		case 2:
			member(name, encoded(words(rng, long)))
		default:
			member(name, encoded(words(rng, 5+rng.Intn(60))))
		}
	}
	for range rng.Intn(4) {
		member(fmt.Sprintf("extra %d <&>", rng.Intn(5)), raws[rng.Intn(len(raws))])
	}
	rng.Shuffle(len(members), func(i, j int) { members[i], members[j] = members[j], members[i] })
	return "{" + strings.Join(members, ",") + "}"
}

func makeUp(seed int64, c collection) []document {
	rng := rand.New(rand.NewSource(seed))
	start := time.Date(2026, 3, 1, 9, 0, 0, 0, time.UTC)
	out := make([]document, madeUpDocuments)
	for n := range out {
		created := start.Add(time.Duration(rng.Int63n(int64(200 * 24 * time.Hour))))
		if n%7 == 0 {
			created = start
		}
		updated := created.Add(time.Duration(rng.Int63n(int64(time.Hour))))
		out[n] = document{
			id:      fmt.Sprintf("%s%04d", []string{"s-", "S.", "d_", ""}[n%4], n),
			body:    madeUpBody(rng, c),
			rev:     1 + rng.Int63n(9),
			created: created.Format(docstore.TimeFormat),
			updated: updated.Format(docstore.TimeFormat),
		}
	}
	return out
}
