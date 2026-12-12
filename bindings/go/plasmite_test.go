package plasmite_test

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sandover/plasmite/bindings/go/v2"
)

var _ io.Closer = (*plasmite.Pool)(nil)
var _ io.Closer = (*plasmite.Reader)(nil)
var _ io.Closer = (*plasmite.Client)(nil)

func TestPlaintextBatch(t *testing.T) {
	ctx := context.Background()
	client, err := plasmite.NewClient(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	pool, err := client.CreatePool("samples", 65536)
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	type sample struct {
		Reading []byte `json:"reading"`
	}
	if _, err = pool.FeedMany(ctx, []any{sample{[]byte{42}}, 3}); !errors.Is(err, plasmite.ErrUsage) {
		t.Fatalf("invalid batch returned %v", err)
	}
	values := []sample{{[]byte{42}}, {[]byte{0, 255}}}
	receipts, err := pool.FeedMany(ctx, values)
	if err != nil {
		t.Fatal(err)
	}
	reader, err := pool.Fetch(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer reader.Close()
	messages, err := reader.NextMany(ctx, 10)
	if err != nil || len(messages) != len(values) || len(receipts) != len(values) {
		t.Fatalf("batch returned %d receipts, %d messages and %v", len(receipts), len(messages), err)
	}
	for index, message := range messages {
		var decoded sample
		if err = message.Decode(&decoded); err != nil {
			t.Fatal(err)
		}
		receipt := receipts[index]
		if receipt.Seq != uint64(index+1) || message.Seq() != receipt.Seq ||
			!message.Time().Equal(receipt.Time) || !slices.Equal(decoded.Reading, values[index].Reading) {
			t.Fatalf("message %d did not match its receipt and payload", index)
		}
	}
	for _, source := range []any{messages[0], *messages[0]} {
		if _, err := pool.FeedMany(ctx, []any{values[0], source}); !errors.Is(err, plasmite.ErrUsage) {
			t.Fatalf("batch containing %T returned %v", source, err)
		}
	}
	next, err := pool.Feed(ctx, values[0])
	if err != nil || next.Seq != receipts[len(receipts)-1].Seq+1 {
		t.Fatalf("rejected batch changed sequence: %v, %v", next, err)
	}
}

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
	pool, err := client.Open(ctx, "events", plasmite.Create)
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
	if read.Seq() != written.Seq || !read.Time().Equal(written.Time) ||
		string(read.Data()) != `{"hello":"world"}` || !json.Valid([]byte(read.String())) {
		t.Fatalf("feed did not round-trip: %v", read)
	}

	history, err := pool.Fetch(ctx, plasmite.After(written.Seq-1), plasmite.Tags("deploy"))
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
	if len(sequences) != 1 || sequences[0] != written.Seq {
		t.Fatalf("fetch returned %v", sequences)
	}
	raw := []byte(`{"id":9223372036854775808}`)
	if _, err := pool.FeedJSON(ctx, raw); !errors.Is(err, plasmite.ErrUsage) ||
		!strings.Contains(err.Error(), "9223372036854775808") || !strings.Contains(err.Error(), "/data/id") {
		t.Fatalf("out-of-range integer returned %v", err)
	}
	raw = []byte(`{"id":9223372036854775807, "value":-0.0}`)
	receipt, err := pool.FeedJSON(ctx, raw, plasmite.Tags("explicit"))
	if err != nil {
		t.Fatal(err)
	}
	stored := fetchOne(t, ctx, pool, receipt.Seq)
	if receipt.Seq != written.Seq+1 || !stored.Time().Equal(receipt.Time) ||
		!strings.HasSuffix(stored.String(), `"data":`+string(raw)+"}") ||
		!slices.Equal(stored.Tags(), []string{"explicit"}) {
		t.Fatalf("JSON feed did not match its receipt, original bytes, or tags: %v", stored)
	}
}

func TestOpenFileAndUDPOptions(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "direct.plasmite")
	pool, err := plasmite.Open(ctx, path, plasmite.Create)
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	if _, err := plasmite.Open(ctx, "udp://127.0.0.1:9701/events", plasmite.Create); !errors.Is(err, plasmite.ErrUsage) {
		t.Fatalf("UDP open with creation returned %v", err)
	}
	udp, err := plasmite.Open(ctx, "udp://127.0.0.1:9701/does-not-exist", plasmite.Source("gateway"))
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

	source, err := client.Open(ctx, "source", plasmite.Create, plasmite.Source("kitchen-pi"))
	if err != nil {
		t.Fatal(err)
	}
	defer source.Close()
	type sample struct {
		Value int    `json:"value"`
		Bytes []byte `json:"bytes"`
	}
	receipt, err := source.Feed(ctx, sample{21, []byte{0, 1, 255}})
	if err != nil {
		t.Fatal(err)
	}
	message := fetchOne(t, ctx, source, receipt.Seq)
	if !message.Time().Equal(receipt.Time) || message.Source() != "kitchen-pi" || message.Sender() != "" {
		t.Fatalf("fresh message declaration missing: %v", message)
	}

	destination, err := client.Open(ctx, "destination", plasmite.Create, plasmite.Source("archiver"))
	if err != nil {
		t.Fatal(err)
	}
	defer destination.Close()
	if _, err := destination.Feed(ctx, message, plasmite.Tags()); !errors.Is(err, plasmite.ErrUsage) {
		t.Fatalf("forward with an explicit empty tag list returned %v", err)
	}
	forwarded, err := destination.Feed(ctx, message)
	if err != nil {
		t.Fatal(err)
	}
	copy := fetchOne(t, ctx, destination, forwarded.Seq)
	if !copy.Time().Equal(forwarded.Time) || copy.Source() != "kitchen-pi" || copy.Sender() != "" {
		t.Fatalf("forwarded message lost its declaration: %v", copy)
	}
	var decoded sample
	if err := copy.Decode(&decoded); err != nil || decoded.Value != 21 || string(decoded.Bytes) != "\x00\x01\xff" {
		t.Fatalf("forwarded bytes differ: %v, %v", decoded, err)
	}

	if _, err := client.Open(ctx, "source", plasmite.Source("bad\x00label")); !errors.Is(err, plasmite.ErrUsage) {
		t.Fatalf("open accepted a source containing NUL: %v", err)
	}
}

func fetchOne(t *testing.T, ctx context.Context, pool *plasmite.Pool, seq uint64) *plasmite.Message {
	t.Helper()
	reader, err := pool.Fetch(ctx, plasmite.Since(seq))
	if err != nil {
		t.Fatal(err)
	}
	defer reader.Close()
	message, err := reader.Next(ctx)
	if err != nil {
		t.Fatal(err)
	}
	return message
}
