package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"context"
	"encoding/binary"
	"encoding/json"
	"io"
	"runtime"
	"strings"
	"sync"
	"unsafe"

	"github.com/sandover/plasmite/bindings/go/v2/api"
	"github.com/sandover/plasmite/bindings/go/v2/internal/message"
)

// messageView owns an immutable snapshot in the Go heap. Children retain its
// buffers even if the caller reassigns the wrapper or the pool overwrites a record.
// JSON, Decode and scalar/string extraction create independent requested values.
// Ordinary messages need no Close.
type messageView struct {
	seq    uint64
	timeNS uint64
	valueSnapshot
	dataNode C.size_t
	metaNode C.size_t
}

// valueSnapshot copies immutable slice headers, not their bytes. Children bind
// offsets to these buffers rather than to a caller-reassignable message wrapper.
type valueSnapshot struct {
	encoded    []byte
	duplicates []C.size_t
	text       textBody
}

func (v valueSnapshot) pointer() *C.uint8_t { return (*C.uint8_t)(unsafe.Pointer(&v.encoded[0])) }
func (v valueSnapshot) bytes() []byte       { return v.encoded }
func (v valueSnapshot) proofPointer() *C.size_t {
	if len(v.duplicates) == 0 {
		return nil
	}
	return &v.duplicates[0]
}

func (p *Pool) getView(seq uint64) (*messageView, error) {
	stream, err := p.fetchView(Since(seq))
	if err != nil {
		return nil, err
	}
	defer stream.Close()
	view, err := stream.Next(context.Background())
	if err == io.EOF {
		return nil, &Error{Kind: ErrorNotFound, Message: "message not found", Seq: &seq}
	}
	return view, err
}
func (view *messageView) validate() error {
	if len(view.encoded) == 0 {
		return invalidArgumentError("empty encoded view")
	}
	if uintptr(unsafe.Pointer(&view.encoded[0]))%4 != 0 {
		words := make([]uint32, (len(view.encoded)+3)/4)
		aligned := unsafe.Slice((*byte)(unsafe.Pointer(&words[0])), len(view.encoded))
		copy(aligned, view.encoded)
		view.encoded = aligned
	}
	result := C.plsm_go_validate_result(view.pointer(), C.size_t(len(view.encoded)))
	runtime.KeepAlive(view)
	if result.status != 0 {
		return fromCError(result.error)
	}
	view.dataNode = result.data
	view.metaNode = result.meta
	proof := result.proof
	if proof.len != 0 {
		count := int(proof.len) / int(unsafe.Sizeof(C.size_t(0)))
		view.duplicates = make([]C.size_t, count)
		raw := unsafe.Slice((*byte)(unsafe.Pointer(proof.data)), int(proof.len))
		for i := range view.duplicates {
			if unsafe.Sizeof(C.size_t(0)) == 8 {
				view.duplicates[i] = C.size_t(binary.NativeEndian.Uint64(raw[i*8:]))
			} else {
				view.duplicates[i] = C.size_t(binary.NativeEndian.Uint32(raw[i*4:]))
			}
		}
	}
	if proof.len != 0 {
		C.plsm_go_free_buffer(proof)
	}
	return nil
}

// Time constructs the UTC time only when requested.
func (v *messageView) Seq() uint64  { return v.seq }
func (v *messageView) Time() uint64 { return v.timeNS }

// Lite3 returns a mutable copy of the complete encoded snapshot.
func (v *messageView) Lite3() []byte { return append([]byte(nil), v.bytes()...) }

// Data returns a borrowed reference to the data object.
func (v *messageView) Data() viewValue {
	if v != nil && v.text != nil {
		return viewValue{owner: v.valueSnapshot, node: v.dataNode, kind: kindObject}
	}
	if v == nil || len(v.encoded) == 0 {
		return viewValue{}
	}
	return viewValue{owner: v.valueSnapshot, node: v.dataNode, kind: 7}
}

// Meta returns the complete stored metadata, including unknown fields.
func (v *messageView) Meta() viewValue {
	if v != nil && v.text != nil {
		return viewValue{owner: v.valueSnapshot, node: v.metaNode, kind: kindObject}
	}
	if v == nil || len(v.encoded) == 0 {
		return viewValue{}
	}
	return viewValue{owner: v.valueSnapshot, node: v.metaNode, kind: 7}
}

// DataJSON formats the data object directly, without a native object tree.
func (v *messageView) DataJSON() ([]byte, error) { return v.Data().JSON() }

func (v *messageView) MetaJSON() ([]byte, error) { return v.Meta().JSON() }

func (v *messageView) message() *api.Message {
	return message.New(v.seq, v.timeNS, v.bytes(), v)
}

// JSON formats the complete message envelope. The returned bytes are mutable.
func (v *messageView) JSON() ([]byte, error) {
	if v != nil && v.text != nil {
		owner, err := v.text.view(v.seq, v.timeNS)
		if err != nil {
			return nil, err
		}
		defer C.plsm_view_release(owner)
		var out C.plsm_buf_t
		var nativeErr *C.plsm_error_t
		status := C.plsm_view_to_json(owner, &out, &nativeErr)
		if status != 0 {
			return nil, fromCError(nativeErr)
		}
		return copyNativeJSON(out), nil
	}
	if v == nil || len(v.encoded) == 0 {
		return nil, invalidArgumentError("missing view")
	}
	result := C.plsm_go_message_result(v.pointer(), C.size_t(len(v.encoded)), v.proofPointer(), C.size_t(len(v.duplicates)), v.dataNode, C.uint64_t(v.seq), C.uint64_t(v.timeNS))
	runtime.KeepAlive(v)
	if result.status != 0 {
		return nil, fromCError(result.error)
	}
	return copyNativeJSON(result.buffer), nil
}

// Decode builds the requested ordinary Go value using encoding/json semantics.
func (v *messageView) Decode(destination any) error { return v.Data().Decode(destination) }

// selector prepares JSON Pointer paths relative to data for repeated reads.
// Close releases its small native path plan; messages and values need no Close.
type selector struct {
	mu      sync.RWMutex
	pointer *C.plsm_selector_t
	count   int
}

func prepareSelector(paths ...string) (*selector, error) {
	for _, path := range paths {
		if strings.ContainsRune(path, '\x00') {
			return nil, invalidArgumentError("selector path contains NUL")
		}
	}
	input, free := cStringArray(paths)
	defer free()
	var pointer *C.plsm_selector_t
	var cErr *C.plsm_error_t
	if C.plsm_selector_new(input, C.size_t(len(paths)), &pointer, &cErr) != 0 {
		return nil, fromCError(cErr)
	}
	result := &selector{pointer: pointer, count: len(paths)}
	runtime.SetFinalizer(result, (*selector).Close)
	return result, nil
}
func (s *selector) Close() {
	if s == nil {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.pointer != nil {
		C.plsm_selector_free(s.pointer)
		s.pointer = nil
	}
	runtime.SetFinalizer(s, nil)
}
func (s *selector) read(v valueSnapshot, root C.size_t) ([]C.plsm_go_value, error) {
	if s == nil || len(v.encoded) == 0 {
		return nil, invalidArgumentError("selector and view are required")
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.pointer == nil {
		return nil, closedError("selector")
	}
	slots := make([]C.plsm_go_value, s.count)
	var output *C.plsm_go_value
	if len(slots) > 0 {
		output = &slots[0]
	}
	result := C.plsm_go_select_result(v.pointer(), C.size_t(len(v.encoded)), v.proofPointer(), C.size_t(len(v.duplicates)), root, s.pointer, output, C.size_t(len(slots)))
	runtime.KeepAlive(v)
	runtime.KeepAlive(s)
	if result.status != 0 {
		return nil, fromCError(result.error)
	}
	return slots, nil
}
func (s *selector) Read(v *messageView) ([]viewValue, error) {
	if v != nil && v.text != nil {
		return s.selectText(v)
	}
	if v == nil || len(v.encoded) == 0 {
		return nil, invalidArgumentError("view is required")
	}
	snapshot := v.valueSnapshot
	slots, err := s.read(snapshot, v.dataNode)
	if err != nil {
		return nil, err
	}
	values := make([]viewValue, len(slots))
	for i, slot := range slots {
		values[i] = viewValue{owner: snapshot, node: slot.node, kind: viewKind(slot.kind), integer: int64(slot.integer), real: float64(slot.real), offset: int(slot.offset), length: int(slot.len)}
	}
	return values, nil
}

// viewKind identifies a selected Lite3 value. Missing and null remain distinct.
type viewKind uint32

const (
	kindMissing viewKind = iota
	kindNull
	kindBool
	kindInt64
	kindFloat64
	kindString
	kindBytes
	kindObject
	kindArray
)

// viewValue retains its original immutable buffers through copied slice headers.
// Kind follows the C value kinds: missing,
// null, bool, integer, real, string, bytes, object and array (0 through 8).
type viewValue struct {
	owner          valueSnapshot
	node           C.size_t
	kind           viewKind
	integer        int64
	real           float64
	offset, length int
	textSpan       []byte
}

func (v viewValue) Kind() viewKind           { return v.kind }
func (v viewValue) Int64() (int64, bool)     { return v.integer, v.kind == 3 }
func (v viewValue) Float64() (float64, bool) { return v.real, v.kind == 4 }
func (v viewValue) Bool() (bool, bool)       { return v.integer != 0, v.kind == 2 }
func (v viewValue) String() (string, bool) {
	if v.kind != 5 {
		return "", false
	}
	if v.owner.text != nil {
		result := string(v.textSpan)
		runtime.KeepAlive(v.owner.text)
		return result, true
	}
	return string(v.owner.bytes()[v.offset : v.offset+v.length]), true
}
func (v viewValue) Bytes() ([]byte, bool) {
	if v.kind != 6 {
		return nil, false
	}
	if v.owner.text != nil {
		result := append([]byte{}, v.textSpan...)
		runtime.KeepAlive(v.owner.text)
		return result, true
	}
	output := make([]byte, v.length)
	copy(output, v.owner.bytes()[v.offset:v.offset+v.length])
	return output, true
}
func (v viewValue) JSON() ([]byte, error) {
	if v.owner.text != nil && v.kind != kindMissing {
		owner, err := v.owner.text.view(0, 0)
		if err != nil {
			return nil, err
		}
		defer C.plsm_view_release(owner)
		var out C.plsm_buf_t
		var nativeErr *C.plsm_error_t
		status := C.plsm_value_to_json(C.plsm_value_ref_t{owner: owner, offset: v.node}, &out, &nativeErr)
		if status != 0 {
			return nil, fromCError(nativeErr)
		}
		return copyNativeJSON(out), nil
	}
	if len(v.owner.encoded) == 0 || v.kind == 0 {
		return nil, invalidArgumentError("missing value")
	}
	result := C.plsm_go_json_result(v.owner.pointer(), C.size_t(len(v.owner.encoded)), v.node)
	runtime.KeepAlive(v.owner)
	if result.status != 0 {
		return nil, fromCError(result.error)
	}
	return copyNativeJSON(result.buffer), nil
}
func (v viewValue) Decode(destination any) error {
	if v.kind == kindBytes {
		if target, ok := destination.(*[]byte); ok && target != nil {
			*target, _ = v.Bytes()
			return nil
		}
	}
	if (len(v.owner.encoded) == 0 && v.owner.text == nil) || v.kind == 0 {
		return invalidArgumentError("missing value")
	}
	if handled, err := v.decodeStruct(destination); handled {
		return err
	}
	raw, err := v.JSON()
	if err != nil {
		return err
	}
	return json.Unmarshal(raw, destination)
}

func (v viewValue) selectedBytes(slot C.plsm_go_value) []byte {
	if v.owner.text != nil {
		return unsafe.Slice((*byte)(unsafe.Pointer(slot.text)), int(slot.len))
	}
	return v.owner.bytes()[int(slot.offset):int(slot.offset+slot.len)]
}

func copyNativeJSON(buffer C.plsm_buf_t) []byte {
	output := C.GoBytes(unsafe.Pointer(buffer.data), C.int(buffer.len))
	C.plsm_go_free_buffer(buffer)
	return output
}

// Struct plans contain only native field metadata; they retain no record bytes.
// The type cache owns them, just as encoding/json retains its type plans.
type structDecoder struct {
	pointer *C.plsm_go_decoder_t
	count   int
}

func prepareStructDecoder(selector *selector, objects []byte) (*structDecoder, error) {
	result := C.plsm_go_prepare_decoder(selector.pointer, (*C.uint8_t)(unsafe.Pointer(&objects[0])), C.size_t(len(objects)))
	runtime.KeepAlive(selector)
	runtime.KeepAlive(objects)
	if result.status != 0 {
		return nil, fromCError(result.error)
	}
	decoder := &structDecoder{pointer: result.decoder, count: len(objects)}
	runtime.SetFinalizer(decoder, (*structDecoder).close)
	return decoder, nil
}
func (d *structDecoder) close() {
	if d.pointer != nil {
		C.plsm_go_decoder_free(d.pointer)
		d.pointer = nil
	}
	runtime.SetFinalizer(d, nil)
}
func (d *structDecoder) read(view valueSnapshot, root C.size_t, text *C.plsm_message_t) ([]C.plsm_go_value, bool, error) {
	slots := make([]C.plsm_go_value, d.count)
	var result C.plsm_go_status_t
	if text != nil {
		result = C.plsm_go_decode_text_result(text, root, d.pointer, &slots[0], C.size_t(len(slots)))
	} else {
		result = C.plsm_go_decode_result(view.pointer(), C.size_t(len(view.encoded)), view.proofPointer(), C.size_t(len(view.duplicates)), root, d.pointer, &slots[0], C.size_t(len(slots)))
	}
	runtime.KeepAlive(view)
	runtime.KeepAlive(d)
	if result.status == 1 {
		return nil, false, nil
	}
	if result.status != 0 {
		return nil, false, fromCError(result.error)
	}
	return slots, true, nil
}

// MarshalJSON lets standard Go JSON operations format views directly.
func (v viewValue) MarshalJSON() ([]byte, error)    { return v.JSON() }
func (v *messageView) MarshalJSON() ([]byte, error) { return v.JSON() }
