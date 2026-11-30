package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"context"

	"github.com/sandover/plasmite/bindings/go/v2/api"
)

// viewStream pulls one independent immutable message at a time. Close releases
// the stream; previously returned views stay in the Go heap without Close.
type viewStream struct {
	stream *stream
}

func (s *viewStream) nextWait(wait uint64) (*messageView, int, error) {
	if s == nil || s.stream == nil {
		return nil, -1, closedError("stream")
	}
	return s.stream.nextView(wait)
}

func (s *stream) nextView(wait uint64) (*messageView, int, error) {
	s.mu.Lock()
	if s.ptr == nil {
		s.mu.Unlock()
		return nil, -1, closedError("stream")
	}
	result := C.pls_go_next_view(s.ptr, C.uint64_t(wait))
	s.mu.Unlock()
	status := int(result.status)
	if status < 0 {
		if result.owner != nil {
			C.pls_message_release(result.owner)
		}
		return nil, status, fromCError(result.error)
	}
	if status != 1 {
		return nil, status, nil
	}
	if bool(result.text) {
		return adoptText(result.owner), status, nil
	}
	view, err := copyBinaryOwner(result.owner)
	if err != nil {
		return nil, -1, err
	}
	return view, status, nil
}

func (s *stream) nextMessage(wait uint64) (*api.Message, int, error) {
	view, status, err := s.nextView(wait)
	if view == nil {
		return nil, status, err
	}
	return view.message(), status, nil
}

func (s *stream) NextMany(ctx context.Context, max int) ([]*api.Message, error) {
	if s == nil {
		return nil, closedError("stream")
	}
	if max < 1 {
		return nil, invalidArgumentError("batch count must be positive")
	}
	messages, err := readStream(ctx, s.reading, func(wait uint64) (*[]*api.Message, int, error) {
		owners := make([]*C.pls_message_t, max)
		var count C.size_t
		var nativeErr *C.pls_error_t
		s.mu.Lock()
		if s.ptr == nil {
			s.mu.Unlock()
			return nil, -1, closedError("stream")
		}
		status := int(C.pls_reader_next_many(s.ptr, C.uint64_t(wait), C.size_t(max),
			&owners[0], &count, &nativeErr))
		s.mu.Unlock()
		owners = owners[:int(count)]
		if status < 0 {
			for _, owner := range owners {
				C.pls_message_release(owner)
			}
			return nil, status, fromCError(nativeErr)
		}
		if status != 1 {
			return nil, status, nil
		}
		messages := make([]*api.Message, 0, len(owners))
		for index, owner := range owners {
			view, err := adoptOwner(owner)
			if err != nil {
				for _, pending := range owners[index+1:] {
					C.pls_message_release(pending)
				}
				return nil, -1, err
			}
			messages = append(messages, view.message())
		}
		return &messages, status, nil
	})
	if err != nil {
		return nil, err
	}
	return *messages, nil
}

// Next blocks until a view arrives, the context ends, or this finite stream
// finishes. Close interrupts an idle read. A cancellable context bounds each wait.
func (s *viewStream) Next(ctx context.Context) (*messageView, error) {
	if s == nil || s.stream == nil {
		return nil, closedError("stream")
	}
	return readStream(ctx, s.stream.reading, s.nextWait)
}
func (s *viewStream) Close() {
	if s != nil && s.stream != nil {
		s.stream.Close()
	}
}
