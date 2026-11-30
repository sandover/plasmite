package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"github.com/sandover/plasmite/bindings/go/v2/api"
	"github.com/sandover/plasmite/bindings/go/v2/internal/nativeview"
	"runtime"
	"unsafe"
)

// AdoptMessage copies a checked native message and releases its owner.
func AdoptMessage(owner unsafe.Pointer) (*api.Message, error) {
	view, err := adoptOwner((*C.pls_message_t)(owner))
	if err != nil {
		return nil, err
	}
	return view.message(), nil
}

// AdoptSnapshot is transport glue. Its internal parameter type prevents external
// callers from claiming that arbitrary mutable bytes have a validation proof.
func adoptSnapshot(snapshot nativeview.Snapshot) *messageView {
	proof := snapshot.Duplicates()
	var duplicates []C.size_t
	if len(proof) > 0 {
		duplicates = unsafe.Slice((*C.size_t)(unsafe.Pointer(&proof[0])), len(proof))
	}
	data, meta := snapshot.Offsets()
	seq, timestamp := snapshot.Identity()
	return &messageView{seq: seq, timeNS: timestamp, valueSnapshot: valueSnapshot{encoded: snapshot.Bytes(), duplicates: duplicates}, dataNode: C.size_t(data), metaNode: C.size_t(meta)}
}

// forwardView shares immutable Go storage/proof and assigns destination identity.
func (p *Pool) forwardView(source *messageView, durability Durability) (*messageView, error) {
	p.mu.Lock()
	if p.ptr == nil {
		p.mu.Unlock()
		return nil, closedError("pool")
	}
	if bool(C.pls_internal_pool_is_text(p.ptr)) {
		p.mu.Unlock()
		return p.feedEncodedWithDurability(C.PLS_FEED_LITE3, source.bytes(), nil, durability)
	}
	defer p.mu.Unlock()
	result := C.pls_go_forward_view(p.ptr, source.pointer(), C.size_t(len(source.encoded)), C.uint32_t(durability))
	runtime.KeepAlive(source)
	if result.status != 0 {
		return nil, fromCError(result.error)
	}
	forwarded := *source
	forwarded.seq = uint64(result.seq)
	forwarded.timeNS = uint64(result.timestamp)
	return &forwarded, nil
}
