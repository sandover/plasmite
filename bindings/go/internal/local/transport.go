package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"github.com/sandover/plasmite/bindings/go/v2/api"
	"unsafe"
)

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
