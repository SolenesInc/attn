package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"math/rand/v2"
	"os"
	"path/filepath"
)

func writeCorpus(directory string) error {
	random := rand.New(rand.NewPCG(20261108, 1))
	instanceTable, err := instanceCases()
	if err != nil {
		return err
	}
	for _, table := range []struct {
		file  string
		cases []any
	}{
		{"instance.jsonl", instanceTable},
		{"step_slug.jsonl", stepSlugCases(random)},
		{"check_id.jsonl", checkIDCases(random)},
	} {
		var out bytes.Buffer
		encoder := json.NewEncoder(&out)
		encoder.SetEscapeHTML(false)
		for _, c := range table.cases {
			if err := encoder.Encode(c); err != nil {
				return fmt.Errorf("%s: %w", table.file, err)
			}
		}
		if err := os.WriteFile(filepath.Join(directory, table.file), out.Bytes(), 0o644); err != nil {
			return err
		}
	}
	return nil
}

func pick[T any](random *rand.Rand, choices []T) T { return choices[random.IntN(len(choices))] }
