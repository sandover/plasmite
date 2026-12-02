//go:build plain_go_current || plain_go_legacy

// Compare the public Go loops with matching JSON fixtures.
package main

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"reflect"
	"slices"
	"time"
)

func check(sequence uint64, data []byte, tags []string, expected map[string]any, expectedTags []string) {
	var actual map[string]any
	must(json.Unmarshal(data, &actual))
	if sequence != uint64(expected["id"].(float64)) || !slices.Equal(tags, expectedTags) || !reflect.DeepEqual(actual, expected) {
		panic(fmt.Sprintf("unexpected payload at sequence %d", sequence))
	}
}

func must(err error) {
	if err != nil {
		panic(err)
	}
}

func main() {
	if len(os.Args) < 4 {
		panic("expected operation, pool file and fixture")
	}
	fixture, err := os.Open(os.Args[3])
	must(err)
	defer fixture.Close()
	lines := bufio.NewScanner(fixture)
	lines.Buffer(make([]byte, 512), 1024*1024)
	var items []map[string]any
	for lines.Scan() {
		var item map[string]any
		must(json.Unmarshal(lines.Bytes(), &item))
		items = append(items, item)
	}
	must(lines.Err())
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	elapsed := run(ctx, os.Args[2], items, os.Args[1] == "handoff", os.Args[4:])
	fmt.Printf("{\"verified\":%d,\"elapsed_ns\":%d}\n", len(items), elapsed.Nanoseconds())
}
