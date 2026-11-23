package main

import (
	"context"

	"github.com/sandover/plasmite/bindings/go/v2"
)

type poolHandle = *plasmite.Pool

var contextForDriver = context.Background()

func open(path string) (poolHandle, error) { return plasmite.Open(contextForDriver, path) }
func closePool(pool poolHandle)            { pool.Close() }

func feed(pool poolHandle, data any, flush bool) (uint64, error) {
	durability := plasmite.Fast
	if flush {
		durability = plasmite.Flush
	}
	message, err := pool.Feed(contextForDriver, data, durability)
	if err != nil {
		return 0, err
	}
	return message.Seq(), nil
}

func pull(pool poolHandle) (func() (uint64, []byte, error), func(), error) {
	reader, err := pool.Follow(contextForDriver)
	if err != nil {
		return nil, nil, err
	}
	return func() (uint64, []byte, error) {
		message, err := reader.Next(contextForDriver)
		if err != nil {
			return 0, nil, err
		}
		return message.Seq(), message.Data(), nil
	}, func() { reader.Close() }, nil
}
