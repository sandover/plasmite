package udp

/*
#cgo linux LDFLAGS: -ldl
#include "events.h"
*/
import "C"

import (
	"context"
	"sync"
	"sync/atomic"
	"unsafe"
)

var udpSupportsAsync = sync.OnceValue(func() bool { return bool(C.pls_go_udp_supports_async()) })
var udpReads sync.Map
var nextUDPRead atomic.Uint64

func readAsync(ctx context.Context, ptr *C.pls_udp_follow_t) (C.pls_go_udp_next_t, error) {
	if err := ctx.Err(); err != nil {
		return C.pls_go_udp_next_t{}, err
	}
	token := nextUDPRead.Add(1)
	completed := make(chan C.pls_go_udp_next_t, 1)
	udpReads.Store(token, completed)
	defer udpReads.Delete(token)
	var job unsafe.Pointer
	var nativeErr *C.pls_error_t
	if C.pls_go_udp_start(ptr, C.uint64_t(token), &job, &nativeErr) != 0 {
		return C.pls_go_udp_next_t{}, fromCError(nativeErr)
	}
	select {
	case result := <-completed:
		C.pls_go_udp_stop(job)
		return result, nil
	case <-ctx.Done():
		C.pls_go_udp_stop(job)
		// A completed read owns its result even when cancellation races it.
		return <-completed, nil
	}
}

//export plsGoUdpEvent
func plsGoUdpEvent(token C.uint64_t, result *C.pls_go_udp_next_t) {
	if value, ok := udpReads.Load(uint64(token)); ok {
		value.(chan C.pls_go_udp_next_t) <- *result
	}
}
