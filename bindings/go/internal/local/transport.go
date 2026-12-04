package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"reflect"
	"runtime"
	"unsafe"

	"github.com/sandover/plasmite/bindings/go/v2/api"
)

// OpenValueOwner encodes a Go value and its tags for a transport call.
// The caller releases the native owner after the call.
func OpenValueOwner(value any, tags []string) (unsafe.Pointer, error) {
	var input nativeInput
	defer input.pin.Unpin()
	tagSpans, err := input.collectTaggedValue(reflect.ValueOf(value), tags)
	if err != nil {
		return nil, err
	}
	// With no destination pool, the encoder returns the checked message.
	result := C.pls_go_append_input(nil, &input.nodes[0], C.size_t(len(input.nodes)),
		tagSpans, C.size_t(len(input.tags)), C.uint32_t(DurabilityFast), false)
	runtime.KeepAlive(input)
	if result.status != 0 {
		return nil, fromCError(result.error)
	}
	return unsafe.Pointer(result.owner), nil
}

// OpenMessageOwner checks a detached Go message for a transport call.
// The caller releases the native owner after the call.
func OpenMessageOwner(input *api.Message) (unsafe.Pointer, error) {
	source, err := forwardSource(input, nil)
	if err != nil {
		return nil, err
	}
	owner, err := source.text.view(source.seq, source.timeNS)
	return unsafe.Pointer(owner), err
}

// AdoptMessage copies a checked native message and releases its owner.
func AdoptMessage(owner unsafe.Pointer) (*api.Message, error) {
	view, err := adoptOwner((*C.pls_message_t)(owner))
	if err != nil {
		return nil, err
	}
	return view.message(), nil
}
