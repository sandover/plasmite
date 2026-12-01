package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"runtime"
	"unsafe"

	"github.com/sandover/plasmite/bindings/go/v2/api"
)

// Go owns the immutable text, so its collector sees the memory retained by
// messages. View operations use a short-lived native owner.
type textBody []byte

func (body textBody) view(seq, time uint64) (*C.pls_message_t, error) {
	var pointer *C.pls_message_t
	var nativeErr *C.pls_error_t
	status := C.pls_go_text_view((*C.uint8_t)(unsafe.Pointer(unsafe.SliceData(body))), C.size_t(len(body)),
		C.uint64_t(seq), C.uint64_t(time), &pointer, &nativeErr)
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	return pointer, nil
}

func adoptText(pointer *C.pls_message_t, snapshot C.pls_go_text_snapshot_t) (*messageView, error) {
	if pointer == nil {
		return nil, &Error{Kind: ErrorInternal, Message: "missing native message owner"}
	}
	defer C.pls_message_release(pointer)
	if snapshot.body == nil {
		return nil, &Error{Kind: ErrorInternal, Message: "missing native message body"}
	}
	return &messageView{
		seq:       uint64(snapshot.seq),
		timeNS:    uint64(snapshot.timestamp),
		text:      textBody(C.GoBytes(unsafe.Pointer(snapshot.body), C.int(snapshot.len))),
		dataNode:  snapshot.data,
		metaNode:  snapshot.meta,
		metaStart: int(snapshot.meta_start),
		metaLen:   int(snapshot.meta_len),
	}, nil
}

func adoptOwner(pointer *C.pls_message_t) (*messageView, error) {
	return adoptText(pointer, C.pls_go_text_snapshot(pointer))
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
	owner, err := v.text.view(v.seq, v.timeNS)
	if err != nil {
		return nil, err
	}
	defer C.pls_message_release(owner)
	refs := make([]C.pls_value_ref_t, s.count)
	var nativeErr *C.pls_error_t
	status := C.pls_view_select(owner, s.pointer, (*C.pls_value_ref_t)(unsafe.Pointer(unsafe.SliceData(refs))), C.size_t(len(refs)), &nativeErr)
	defer runtime.KeepAlive(s)
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	values := make([]viewValue, len(refs))
	for i, ref := range refs {
		var value C.pls_view_value_t
		if C.pls_value_read(ref, &value, &nativeErr) != 0 {
			return nil, fromCError(nativeErr)
		}
		values[i] = viewValue{
			body: v.text, node: ref.offset, kind: viewKind(value.kind),
			integer: int64(value.integer), real: float64(value.real),
			textSpan: C.GoBytes(unsafe.Pointer(value.bytes), C.int(valueLength(value))),
		}
	}
	return values, nil
}

func valueLength(value C.pls_view_value_t) C.size_t {
	if value.bytes == nil {
		return 0
	}
	return value.len
}

func (p *Pool) forwardText(source *messageView, durability Durability) (*messageView, error) {
	input, err := source.text.view(source.seq, source.timeNS)
	if err != nil {
		return nil, err
	}
	defer C.pls_message_release(input)
	owner, err := p.forwardOwner(input, durability)
	if err != nil {
		return nil, err
	}
	if bool(C.pls_internal_views_share_storage(input, owner)) {
		defer C.pls_message_release(owner)
		forwarded := *source
		forwarded.seq = uint64(C.pls_message_seq(owner))
		forwarded.timeNS = uint64(C.pls_message_time(owner))
		return &forwarded, nil
	}
	return adoptOwner(owner)
}

func (p *Pool) forwardReceipt(source *messageView, durability Durability) (api.Receipt, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return api.Receipt{}, closedError("pool")
	}
	options := C.pls_feed_options_t{
		struct_size: C.uint32_t(C.sizeof_pls_feed_options_t),
		durability:  C.uint32_t(durability),
	}
	var receipt C.pls_feed_receipt_t
	var nativeErr *C.pls_error_t
	body := (*C.uint8_t)(unsafe.Pointer(unsafe.SliceData(source.text)))
	if C.pls_go_forward_body(p.ptr, body, C.size_t(len(source.text)), &options, &receipt, &nativeErr) != 0 {
		return api.Receipt{}, fromCError(nativeErr)
	}
	return makeReceipt(uint64(receipt.seq), uint64(receipt.time)), nil
}

func (p *Pool) forwardOwner(input *C.pls_message_t, durability Durability) (*C.pls_message_t, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return nil, closedError("pool")
	}
	options := C.pls_feed_options_t{
		struct_size: C.uint32_t(C.sizeof_pls_feed_options_t),
		durability:  C.uint32_t(durability),
	}
	var owner *C.pls_message_t
	var nativeErr *C.pls_error_t
	status := C.pls_pool_feed_view(p.ptr, input, nil, &options, &owner, nil, &nativeErr)
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	return owner, nil
}
