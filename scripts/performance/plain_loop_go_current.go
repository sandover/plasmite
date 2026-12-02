//go:build plain_go_current

package main

import (
	"context"
	"path/filepath"
	"time"

	"github.com/sandover/plasmite/bindings/go/v2"
)

func run(ctx context.Context, path string, items []map[string]any, handoff bool, tags []string) time.Duration {
	client, err := plasmite.NewClient(filepath.Dir(path))
	must(err)
	defer client.Close()
	pool, err := client.Open(ctx, path)
	must(err)
	defer pool.Close()
	var reader *plasmite.Reader
	if handoff {
		reader, err = pool.Follow(ctx)
	} else {
		reader, err = pool.Fetch(ctx)
	}
	must(err)
	defer reader.Close()
	started := time.Now()
	if handoff {
		for _, expected := range items {
			receipt, err := pool.Feed(ctx, expected, plasmite.Tags(tags...))
			must(err)
			message, err := reader.Next(ctx)
			must(err)
			if receipt.Seq != message.Seq() {
				panic("receipt sequence differs")
			}
			check(message.Seq(), message.Data(), message.Tags(), expected, tags)
		}
	} else {
		count := 0
		for message, err := range reader.All() {
			must(err)
			check(message.Seq(), message.Data(), message.Tags(), items[count], tags)
			count++
		}
		if count != len(items) {
			panic("retained read ended early")
		}
	}
	return time.Since(started)
}
