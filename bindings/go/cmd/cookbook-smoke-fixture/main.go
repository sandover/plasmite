/*
Purpose: Exercise the Go cookbook snippet path in smoke automation.
Key Exports: main (command entrypoint).
Role: Validate create-on-open, the feed result, and missing-pool errors.
Invariants: Runs against local pool directories only; no network usage.
Invariants: Produces deterministic JSON output for shell assertions.
Notes: Designed for scripts/cookbook_smoke.sh integration.
*/
package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"

	"github.com/sandover/plasmite/bindings/go/v2"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func run() error {
	if len(os.Args) != 2 {
		return errors.New("usage: cookbook-smoke-fixture <pool-dir>")
	}
	poolDir := os.Args[1]
	if err := os.RemoveAll(poolDir); err != nil {
		return fmt.Errorf("clear pool dir: %w", err)
	}
	if err := os.MkdirAll(poolDir, 0o755); err != nil {
		return fmt.Errorf("create pool dir: %w", err)
	}

	client, err := plasmite.NewClient(poolDir)
	if err != nil {
		return fmt.Errorf("new client: %w", err)
	}
	defer client.Close()

	ctx := context.Background()
	pool, err := client.Open(ctx, "cookbook-smoke", plasmite.Create)
	if err != nil {
		return fmt.Errorf("pool open/create: %w", err)
	}
	defer pool.Close()

	receipt, err := pool.Feed(ctx, map[string]any{"task": "resize", "id": 1}, plasmite.Tags("cookbook"))
	if err != nil {
		return fmt.Errorf("feed: %w", err)
	}
	reader, err := pool.Fetch(ctx, plasmite.Since(receipt.Seq))
	if err != nil {
		return err
	}
	msg, err := reader.Next(ctx)
	reader.Close()
	if err != nil {
		return err
	}
	if msg.Seq() < 1 {
		return errors.New("expected positive seq")
	}
	if len(msg.Tags()) != 1 || msg.Tags()[0] != "cookbook" {
		return fmt.Errorf("unexpected tags: %#v", msg.Tags())
	}
	var payload map[string]any
	if err := json.Unmarshal(msg.Data(), &payload); err != nil {
		return fmt.Errorf("decode payload: %w", err)
	}
	if payload["task"] != "resize" {
		return fmt.Errorf("unexpected data: %#v", payload)
	}

	_, err = client.Open(ctx, "missing-cookbook-smoke-pool")
	if err == nil {
		return errors.New("expected not-found error")
	}
	if !errors.Is(err, plasmite.ErrNotFound) {
		return fmt.Errorf("unexpected error for missing pool: %w", err)
	}

	out, err := json.Marshal(map[string]any{
		"seq":  msg.Seq(),
		"tags": msg.Tags(),
		"data": payload,
	})
	if err != nil {
		return fmt.Errorf("encode output: %w", err)
	}
	fmt.Println(string(out))
	return nil
}
