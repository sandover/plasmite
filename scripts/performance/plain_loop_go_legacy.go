//go:build plain_go_legacy

package main

import (
	"context"
	"path/filepath"
	"time"

	"github.com/sandover/plasmite/bindings/go/local"
)

func run(ctx context.Context, path string, items []map[string]any, handoff bool, tags []string) time.Duration {
	client, err := local.NewClient(filepath.Dir(path))
	must(err)
	defer client.Close()
	pool, err := client.OpenPool(local.PoolRefPath(path))
	must(err)
	defer pool.Close()
	if handoff {
		started := time.Now()
		for _, expected := range items {
			receipt, err := pool.Append(expected, tags)
			must(err)
			message, err := pool.Get(receipt.Seq)
			must(err)
			if receipt.Seq != message.Seq {
				panic("receipt sequence differs")
			}
			check(message.Seq, message.Data, message.Tags(), expected, tags)
		}
		return time.Since(started)
	}
	first, count := uint64(1), uint64(len(items))
	tail, errors := pool.Tail(ctx, local.TailOptions{
		SinceSeq: &first, MaxMessages: &count, ErrorOnGap: true, Timeout: 100 * time.Millisecond,
	})
	started := time.Now()
	checked := 0
	for message := range tail {
		check(message.Seq, message.Data, message.Tags(), items[checked], tags)
		checked++
	}
	if checked != len(items) {
		panic("retained read ended early")
	}
	must(<-errors)
	return time.Since(started)
}
