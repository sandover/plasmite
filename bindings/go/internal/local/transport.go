package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"github.com/sandover/plasmite/bindings/go/v2/api"
	"github.com/sandover/plasmite/bindings/go/v2/internal/nativeview"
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
