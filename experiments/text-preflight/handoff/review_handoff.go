package main

import (
	"context"
	"fmt"
	"os"
	"strconv"
	"time"

	"github.com/sandover/plasmite/bindings/go/v2/local"
)

func require(err error) {
	if err != nil {
		panic(err)
	}
}
func main() {
	args := os.Args
	input, err := os.ReadFile(args[2])
	require(err)
	count, err := strconv.ParseUint(args[3], 10, 64)
	require(err)
	client, err := local.NewClient(args[1])
	require(err)
	defer client.Close()
	writer, err := client.OpenPool("events")
	require(err)
	defer writer.Close()
	pool, err := client.OpenPool("events")
	require(err)
	defer pool.Close()
	reader, err := pool.Follow()
	require(err)
	defer reader.Close()
	start := time.Now()
	for seq := uint64(1); seq <= count; seq++ {
		written, err := writer.Feed(local.JSON(input), nil)
		require(err)
		message, err := reader.Next(context.Background())
		require(err)
		var data struct {
			Value int64 `json:"value"`
		}
		require(message.Decode(&data))
		if written.Seq() != seq || message.Seq() != seq || data.Value != 21 {
			panic("unexpected message")
		}
	}
	fmt.Println(time.Since(start).Nanoseconds())
}
