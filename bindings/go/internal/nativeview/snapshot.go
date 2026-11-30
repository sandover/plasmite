// Package nativeview transfers checked transport owners into private Go storage.
// Only binding packages can import this implementation seam.
package nativeview

/*
#cgo pkg-config: plasmite
#cgo CFLAGS: -I${SRCDIR}/../../../../include
#cgo darwin LDFLAGS: -lplasmite.2
#cgo linux LDFLAGS: -l:libplasmite.so.2
#cgo windows LDFLAGS: -lplasmite2
#include <stdlib.h>
#include "plasmite.h"
*/
import "C"

import (
	"runtime"
	"unsafe"
)

// TagSpans preserves embedded NUL and keeps each span valid until cleanup.
func TagSpans(tags []string) (unsafe.Pointer, func()) {
	if len(tags) == 0 {
		return nil, func() {}
	}
	var bytes []byte
	for _, tag := range tags {
		bytes = append(bytes, tag...)
	}
	storage := C.CBytes(append(bytes, 0))
	spans := make([]C.pls_text_t, len(tags))
	offset := 0
	for i, tag := range tags {
		spans[i].data = (*C.uint8_t)(unsafe.Add(storage, offset))
		spans[i].len = C.size_t(len(tag))
		offset += len(tag)
	}
	var pin runtime.Pinner
	pin.Pin(&spans[0])
	return unsafe.Pointer(&spans[0]), func() {
		pin.Unpin()
		C.free(storage)
	}
}
