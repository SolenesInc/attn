package main

import (
	"context"
	"log"
	"os"
	"os/signal"
	"syscall"

	"github.com/victorarias/attn/internal/ingest"
)

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if err := ingest.RunFromEnv(ctx, os.Stderr); err != nil {
		log.Printf("attn-ingest: %v", err)
		os.Exit(1)
	}
}
