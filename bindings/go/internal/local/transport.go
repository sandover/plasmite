package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"github.com/sandover/plasmite/bindings/go/v2/api"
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
