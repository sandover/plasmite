package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"bytes"
	"context"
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
	seq                uint64
	timeNS             uint64
	text               textBody
	dataNode           C.size_t
	metaNode           C.size_t
	metaStart, metaLen int
	dataStart, dataLen int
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

// Time constructs the UTC time only when requested.
func (v *messageView) Seq() uint64  { return v.seq }
func (v *messageView) Time() uint64 { return v.timeNS }

// Data returns a borrowed reference to the data object.
func (v *messageView) Data() viewValue {
	if v == nil || v.text == nil {
		return viewValue{}
	}
	return viewValue{body: v.text, node: v.dataNode, kind: kindObject}
}

// Meta returns the complete stored metadata, including unknown fields.
func (v *messageView) Meta() viewValue {
	if v == nil || v.text == nil {
		return viewValue{}
	}
	return viewValue{body: v.text, node: v.metaNode, kind: kindObject}
}

// DataJSON formats the data object directly, without a native object tree.
func (v *messageView) DataJSON() ([]byte, error) {
	if v == nil || v.dataLen == 0 {
		return v.Data().JSON()
	}
	body := v.text[v.dataStart : v.dataStart+v.dataLen]
	var output C.pls_buf_t
	var nativeErr *C.pls_error_t
	if C.pls_go_data_json((*C.uint8_t)(unsafe.Pointer(unsafe.SliceData(body))),
		C.size_t(len(body)), &output, &nativeErr) != 0 {
		return nil, fromCError(nativeErr)
	}
	return copyNativeJSON(output), nil
}

// ImmutableDataJSON may borrow the already checked snapshot. Message.Data
// still returns an independent slice, as does DataJSON above.
func (v *messageView) ImmutableDataJSON() ([]byte, error) {
	if v != nil && v.dataLen >= 64*1024 {
		end := v.dataStart + v.dataLen
		body := v.text[v.dataStart:end:end]
		if alreadyFormattedData(body) {
			return body, nil
		}
	}
	return v.DataJSON()
}

// Prove that the formatter would emit these same bytes. The snapshot parser
// has already checked the JSON. Nested values, floats, and other spellings
// follow the normal formatting path.
func alreadyFormattedData(body []byte) bool {
	if len(body) < 2 || body[0] != '{' {
		return false
	}
	rest := body[1:]
	var previous []byte
	for {
		if len(rest) == 0 || rest[0] != '"' {
			return false
		}
		end := bytes.IndexAny(rest[1:], "\"\\") + 1
		if end == 0 || rest[end] != '"' || len(rest) <= end+1 || rest[end+1] != ':' {
			return false
		}
		key := rest[1:end]
		if previous != nil && bytes.Compare(previous, key) >= 0 {
			return false
		}
		after := afterFormattedValue(rest[end+2:])
		if len(after) == 1 && after[0] == '}' {
			return true
		}
		if len(after) == 0 || after[0] != ',' {
			return false
		}
		previous, rest = key, after[1:]
	}
}

func afterFormattedValue(value []byte) []byte {
	if len(value) > 0 && value[0] == '"' {
		rest := value[1:]
		for {
			quote := bytes.IndexByte(rest, '"')
			if quote < 0 {
				return nil
			}
			segment := rest[:quote]
			for {
				escape := bytes.IndexByte(segment, '\\')
				if escape < 0 {
					return rest[quote+1:]
				}
				if escape+1 == len(segment) {
					break // The quote ends an escape, so the string continues.
				}
				if !strings.ContainsRune("\\bfnrt", rune(segment[escape+1])) {
					return nil
				}
				segment = segment[escape+2:]
			}
			rest = rest[quote+1:]
		}
	}
	end := bytes.IndexAny(value, ",}")
	if end < 0 {
		return nil
	}
	switch string(value[:end]) {
	case "true", "false", "null", "0":
		return value[end:]
	}
	digits := value[:end]
	if len(digits) > 0 && digits[0] == '-' {
		digits = digits[1:]
	}
	if len(digits) == 0 || digits[0] < '1' || digits[0] > '9' {
		return nil
	}
	for _, digit := range digits {
		if digit < '0' || digit > '9' {
			return nil
		}
	}
	return value[end:]
}

// MetaJSON borrows immutable bytes for the message metadata decoder.
func (v *messageView) MetaJSON() ([]byte, error) {
	if v != nil && v.metaLen != 0 {
		end := v.metaStart + v.metaLen
		return v.text[v.metaStart:end:end], nil
	}
	return v.Meta().JSON()
}

func (v *messageView) message() *api.Message {
	return message.New(v.seq, v.timeNS, v)
}

// JSON formats the complete message envelope. The returned bytes are mutable.
func (v *messageView) JSON() ([]byte, error) {
	if v == nil || v.text == nil {
		return nil, invalidArgumentError("missing view")
	}
	owner, err := v.text.view(v.seq, v.timeNS)
	if err != nil {
		return nil, err
	}
	defer C.pls_message_release(owner)
	var out C.pls_buf_t
	var nativeErr *C.pls_error_t
	if C.pls_message_to_json(owner, &out, &nativeErr) != 0 {
		return nil, fromCError(nativeErr)
	}
	return copyNativeJSON(out), nil
}

// Decode builds the requested ordinary Go value using encoding/json semantics.
func (v *messageView) Decode(destination any) error { return v.Data().Decode(destination) }

// selector prepares JSON Pointer paths relative to data for repeated reads.
// Close releases its small native path plan; messages and values need no Close.
type selector struct {
	mu      sync.RWMutex
	pointer *C.pls_selector_t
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
	var pointer *C.pls_selector_t
	var cErr *C.pls_error_t
	if C.pls_selector_new(input, C.size_t(len(paths)), &pointer, &cErr) != 0 {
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
		C.pls_selector_free(s.pointer)
		s.pointer = nil
	}
	runtime.SetFinalizer(s, nil)
}
func (s *selector) Read(v *messageView) ([]viewValue, error) {
	if v == nil || v.text == nil {
		return nil, invalidArgumentError("view is required")
	}
	return s.selectText(v)
}

// viewKind identifies a selected value. Missing and null remain distinct.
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
	body     textBody
	node     C.size_t
	kind     viewKind
	integer  int64
	real     float64
	textSpan []byte
}

func (v viewValue) Kind() viewKind           { return v.kind }
func (v viewValue) Int64() (int64, bool)     { return v.integer, v.kind == 3 }
func (v viewValue) Float64() (float64, bool) { return v.real, v.kind == 4 }
func (v viewValue) Bool() (bool, bool)       { return v.integer != 0, v.kind == 2 }
func (v viewValue) String() (string, bool) {
	if v.kind != kindString {
		return "", false
	}
	return string(v.textSpan), true
}
func (v viewValue) Bytes() ([]byte, bool) {
	if v.kind != kindBytes {
		return nil, false
	}
	return append([]byte{}, v.textSpan...), true
}
func (v viewValue) JSON() ([]byte, error) {
	if v.body == nil || v.kind == kindMissing {
		return nil, invalidArgumentError("missing value")
	}
	owner, err := v.body.view(0, 0)
	if err != nil {
		return nil, err
	}
	defer C.pls_message_release(owner)
	var out C.pls_buf_t
	var nativeErr *C.pls_error_t
	ref := C.pls_value_ref_t{owner: owner, offset: v.node}
	if C.pls_value_to_json(ref, &out, &nativeErr) != 0 {
		return nil, fromCError(nativeErr)
	}
	return copyNativeJSON(out), nil
}
func (v viewValue) Decode(destination any) error {
	if v.kind == kindBytes {
		if target, ok := destination.(*[]byte); ok && target != nil {
			*target, _ = v.Bytes()
			return nil
		}
	}
	if v.body == nil || v.kind == kindMissing {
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

func copyNativeJSON(buffer C.pls_buf_t) []byte {
	output := C.GoBytes(unsafe.Pointer(buffer.data), C.int(buffer.len))
	C.pls_go_free_buffer(buffer)
	return output
}

// Struct plans contain only native field metadata; they retain no record bytes.
// The type cache owns them, just as encoding/json retains its type plans.
type structDecoder struct {
	pointer *C.pls_go_decoder_t
	count   int
}

func prepareStructDecoder(selector *selector, objects []byte) (*structDecoder, error) {
	result := C.pls_go_prepare_decoder(selector.pointer, (*C.uint8_t)(unsafe.Pointer(&objects[0])), C.size_t(len(objects)))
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
		C.pls_go_decoder_free(d.pointer)
		d.pointer = nil
	}
	runtime.SetFinalizer(d, nil)
}
func (d *structDecoder) read(owner *C.pls_message_t, root C.size_t) ([]C.pls_go_value, bool, error) {
	slots := make([]C.pls_go_value, d.count)
	result := C.pls_go_decode_text_result(owner, root, d.pointer, &slots[0], C.size_t(len(slots)))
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
