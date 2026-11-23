package plasmite_test

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"path/filepath"
	"testing"
	"time"

	"github.com/sandover/plasmite/bindings/go/v2"
)

var _ io.Closer = (*plasmite.Pool)(nil)
var _ io.Closer = (*plasmite.Reader)(nil)
var _ io.Closer = (*plasmite.Client)(nil)

func TestPublicPoolWorkflow(t *testing.T) {
	ctx := context.Background()
	client, err := plasmite.NewClient(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()

	_, err = client.Open(ctx, "missing")
	if !errors.Is(err, plasmite.ErrNotFound) {
		t.Fatalf("missing pool returned %v", err)
	}
	pool, err := client.Open(ctx, "events", plasmite.Create())
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()

	reader, err := pool.Follow(ctx, plasmite.Tags("deploy"))
	if err != nil {
		t.Fatal(err)
	}
	defer reader.Close()
	short, cancel := context.WithTimeout(ctx, 20*time.Millisecond)
	defer cancel()
	if _, err := reader.Next(short); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("idle read returned %v", err)
	}
	written, err := pool.Feed(ctx, map[string]string{"hello": "world"}, plasmite.Tags("deploy"))
	if err != nil {
		t.Fatal(err)
	}
	read, err := reader.Next(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if read.Seq() != written.Seq() || !read.Time().Equal(written.Time()) ||
		string(read.Data()) != `{"hello":"world"}` || !json.Valid([]byte(read.String())) {
		t.Fatalf("feed did not round-trip: %v", read)
	}

	history, err := pool.Fetch(ctx, plasmite.Since(written.Seq()), plasmite.Tags("deploy"))
	if err != nil {
		t.Fatal(err)
	}
	defer history.Close()
	var sequences []uint64
	for message, err := range history.All() {
		if err != nil {
			t.Fatal(err)
		}
		sequences = append(sequences, message.Seq())
	}
	if len(sequences) != 1 || sequences[0] != written.Seq() {
		t.Fatalf("fetch returned %v", sequences)
	}
}

func TestOpenFileAndUDPOptions(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "direct.plasmite")
	pool, err := plasmite.Open(ctx, path, plasmite.Create())
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	if _, err := plasmite.Open(ctx, "udp://127.0.0.1:9701/events", plasmite.Create()); !errors.Is(err, plasmite.ErrUsage) {
		t.Fatalf("UDP open with creation returned %v", err)
	}
	udp, err := plasmite.Open(ctx, "udp://127.0.0.1:9701/does-not-exist")
	if err != nil {
		t.Fatal(err)
	}
	defer udp.Close()
	if _, err := udp.Info(); !errors.Is(err, plasmite.ErrUsage) {
		t.Fatalf("UDP pool info returned %v", err)
	}
}

func TestPoolSourceIsDeclaredAndSurvivesForwarding(t *testing.T) {
	ctx := context.Background()
	client, err := plasmite.NewClient(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()

	source, err := client.Open(ctx, "source", plasmite.Create(), plasmite.Source("kitchen-pi"))
	if err != nil {
		t.Fatal(err)
	}
	defer source.Close()
	message, err := source.Feed(ctx, map[string]int{"value": 21})
	if err != nil {
		t.Fatal(err)
	}
	if message.Source() != "kitchen-pi" || message.Sender() != "" {
		t.Fatalf("fresh message declaration missing: %v", message)
	}

	destination, err := client.Open(ctx, "destination", plasmite.Create(), plasmite.Source("archiver"))
	if err != nil {
		t.Fatal(err)
	}
	defer destination.Close()
	forwarded, err := destination.Feed(ctx, message)
	if err != nil {
		t.Fatal(err)
	}
	if forwarded.Source() != "kitchen-pi" || forwarded.Sender() != "" {
		t.Fatalf("forwarded message lost its declaration: %v", forwarded)
	}

	if _, err := client.Open(ctx, "source", plasmite.Source("bad\x00label")); !errors.Is(err, plasmite.ErrUsage) {
		t.Fatalf("open accepted a source containing NUL: %v", err)
	}
}
