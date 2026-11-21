package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"runtime"
	"unsafe"

	"github.com/sandover/plasmite/bindings/go/v2/internal/nativeview"
)

// A text snapshot keeps its checked native owner. Children keep the owner
// alive, as binary values keep their Go-owned Lite3 buffer alive.
type textOwner struct {
	pointer *C.plsm_message_t
}

func (o *textOwner) release() { C.plsm_view_release(o.pointer) }

func adoptText(pointer *C.plsm_message_t) *messageView {
	owner := &textOwner{pointer: pointer}
	runtime.SetFinalizer(owner, (*textOwner).release)
	root := C.plsm_view_root(pointer)
	var meta C.plsm_value_ref_t
	// Every checked owner has a metadata object.
	C.plsm_value_get(root, (*C.uint8_t)(unsafe.Pointer(unsafe.StringData("meta"))), 4, &meta, nil)
	return &messageView{
		seq:           uint64(C.plsm_view_seq(pointer)),
		timeNS:        uint64(C.plsm_view_time(pointer)),
		valueSnapshot: valueSnapshot{text: owner},
		dataNode:      C.plsm_view_data(pointer).offset,
		metaNode:      meta.offset,
	}
}

func adoptOwner(pointer *C.plsm_message_t) (*messageView, error) {
	if bool(C.plsm_internal_view_is_text(pointer)) {
		return adoptText(pointer), nil
	}
	return copyBinaryOwner(pointer)
}

func copyBinaryOwner(pointer *C.plsm_message_t) (*messageView, error) {
	snapshot, err := nativeview.CopyAndRelease(unsafe.Pointer(pointer))
	if err != nil {
		return nil, err
	}
	return adoptSnapshot(snapshot), nil
}

func (v *messageView) Lite3Bytes() ([]byte, error) {
	if v.text == nil {
		return v.encoded, nil
	}
	var bytes *C.uint8_t
	var size C.size_t
	var nativeErr *C.plsm_error_t
	status := C.plsm_message_to_lite3(v.text.pointer, &bytes, &size, &nativeErr)
	if status != 0 {
		runtime.KeepAlive(v.text)
		return nil, fromCError(nativeErr)
	}
	output := C.GoBytes(unsafe.Pointer(bytes), C.int(size))
	runtime.KeepAlive(v.text)
	return output, nil
}

func (s *selector) selectText(v *messageView) ([]viewValue, error) {
	if s == nil {
		return nil, invalidArgumentError("selector is required")
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.pointer == nil {
		return nil, closedError("selector")
	}
	refs := make([]C.plsm_value_ref_t, s.count)
	var nativeErr *C.plsm_error_t
	status := C.plsm_view_select(v.text.pointer, s.pointer, (*C.plsm_value_ref_t)(unsafe.Pointer(unsafe.SliceData(refs))), C.size_t(len(refs)), &nativeErr)
	defer runtime.KeepAlive(v.text)
	defer runtime.KeepAlive(s)
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	values := make([]viewValue, len(refs))
	for i, ref := range refs {
		var value C.plsm_view_value_t
		if C.plsm_value_read(ref, &value, &nativeErr) != 0 {
			return nil, fromCError(nativeErr)
		}
		values[i] = viewValue{
			owner: v.valueSnapshot, node: ref.offset, kind: viewKind(value.kind),
			integer: int64(value.integer), real: float64(value.real),
			textSpan: unsafe.Slice((*byte)(unsafe.Pointer(value.bytes)), int(valueLength(value))),
		}
	}
	return values, nil
}

func valueLength(value C.plsm_view_value_t) C.size_t {
	if value.bytes == nil {
		return 0
	}
	return value.len
}

func (p *Pool) forwardText(source *messageView, durability Durability) (*messageView, error) {
	p.mu.Lock()
	if p.ptr == nil {
		p.mu.Unlock()
		return nil, closedError("pool")
	}
	options := C.plsm_feed_options_t{
		struct_size: C.uint32_t(C.sizeof_plsm_feed_options_t),
		durability:  C.uint32_t(durability),
	}
	var owner *C.plsm_message_t
	var nativeErr *C.plsm_error_t
	status := C.plsm_pool_feed(p.ptr, C.PLSM_FEED_MESSAGE, unsafe.Pointer(source.text.pointer), 0, &options, &owner, &nativeErr)
	p.mu.Unlock()
	runtime.KeepAlive(source)
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	return adoptOwner(owner)
}
