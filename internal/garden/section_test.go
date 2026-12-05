package garden

import (
	"bufio"
	"encoding/json"
	"os"
	"testing"
)

func TestSectionResolvesTheCorpus(t *testing.T) {
	file, err := os.Open("testdata/section.jsonl")
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	scanner := bufio.NewScanner(file)
	scanner.Buffer(nil, 1<<20)
	cases, wrong := 0, 0
	for scanner.Scan() {
		var c struct{ Body, Ref, Text, Error string }
		if err := json.Unmarshal(scanner.Bytes(), &c); err != nil {
			t.Fatal(err)
		}
		cases++
		got, err := Section(c.Body, c.Ref)
		problem := ""
		if err != nil {
			problem = err.Error()
		}
		if got != c.Text || problem != c.Error {
			wrong++
			if wrong <= 5 {
				t.Errorf("%q ref %q\n  want %q %q\n  got  %q %q", c.Body, c.Ref, c.Text, c.Error, got, problem)
			}
		}
	}
	if err := scanner.Err(); err != nil {
		t.Fatal(err)
	}
	if cases < 300 {
		t.Fatalf("the corpus holds %d cases", cases)
	}
	if wrong > 0 {
		t.Fatalf("%d of %d differ", wrong, cases)
	}
}
