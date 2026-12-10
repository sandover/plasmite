package local

/*
#cgo linux LDFLAGS: -ldl
#include "plasmite.h"
bool pls_go_watch_reader(pls_reader_t *, uint64_t);
*/
import "C"

import (
	"context"
	"sync"
	"sync/atomic"
)

type readerWake struct {
	token   uint64
	changed chan struct{}
	removed atomic.Bool
}

var readerWatches sync.Map
var nextReaderWatch atomic.Uint64

func (s *stream) watch(ctx context.Context) *readerWake {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.ptr == nil || s.watchAttempted || s.closed == nil || ctx.Done() == nil {
		return s.wake
	}
	s.watchAttempted = true
	wake := &readerWake{token: nextReaderWatch.Add(1), changed: make(chan struct{}, 1)}
	readerWatches.Store(wake.token, wake)
	if !C.pls_go_watch_reader(s.ptr, C.uint64_t(wake.token)) {
		readerWatches.Delete(wake.token)
		return nil
	}
	s.wake = wake
	return wake
}

//export plsGoReaderChanged
func plsGoReaderChanged(token C.uint64_t, removed C.bool) {
	value, ok := readerWatches.Load(uint64(token))
	if !ok {
		return
	}
	wake := value.(*readerWake)
	if removed {
		wake.removed.Store(true)
	}
	select {
	case wake.changed <- struct{}{}:
	default:
	}
}
