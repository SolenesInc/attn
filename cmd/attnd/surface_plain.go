package main

import (
	"fmt"
	"io"
	"os"

	"github.com/victorarias/attn/internal/surface"
)

func runSurfacePlain(args []string) {
	var data []byte
	var err error
	if len(args) > 0 && args[0] != "" && args[0] != "-" {
		data, err = os.ReadFile(args[0])
	} else {
		data, err = io.ReadAll(os.Stdin)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		exit(1)
	}
	frames, _, err := surface.ParseInput(data)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		exit(1)
	}
	tree := surface.Load(nil)
	refused := surface.ApplyFrames(tree, frames)
	for _, r := range refused {
		fmt.Fprintf(os.Stderr, "refused: %s\n", r.Reason)
	}
	fmt.Print(surface.Plain(tree))
}
