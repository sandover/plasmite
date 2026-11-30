/*
Purpose: Go bindings for the libplasmite C ABI (major 2).
Key Exports: Client, Pool, stream, Durability, Error.
Role: Minimal, ergonomic wrapper around include/plasmite.h for Go users.
Invariants: Caller must Close resources; JSON bytes in/out; errors returned as Go error.
Notes: Uses cgo and links to -lplasmite; caller configures library search path.
*/
package local

/*
#cgo pkg-config: plasmite
#cgo CFLAGS: -I${SRCDIR}/../../../../include
#cgo darwin LDFLAGS: -lplasmite.2
#cgo linux LDFLAGS: -l:libplasmite.so.2
#cgo windows LDFLAGS: -lplasmite2
#define PLS_INTERNAL_ABI
#include "plasmite.h"
#include <stdlib.h>
*/
import "C"

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/user"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"unsafe"

	"github.com/sandover/plasmite/bindings/go/v2/api"
	"github.com/sandover/plasmite/bindings/go/v2/internal/message"
)

type ErrorKind = api.ErrorKind

const (
	ErrorInternal      ErrorKind = api.ErrorInternal
	ErrorUsage         ErrorKind = api.ErrorUsage
	ErrorNotFound      ErrorKind = api.ErrorNotFound
	ErrorAlreadyExists ErrorKind = api.ErrorAlreadyExists
	ErrorBusy          ErrorKind = api.ErrorBusy
	ErrorPermission    ErrorKind = api.ErrorPermission
	ErrorCorrupt       ErrorKind = api.ErrorCorrupt
	ErrorIO            ErrorKind = api.ErrorIO
	ErrorRetentionGap  ErrorKind = api.ErrorRetentionGap
)

type Error = api.Error

// Client serializes native handle access, including Close.
// A Client must not be copied.
type Client struct {
	mu  sync.Mutex
	ptr *C.pls_client_t
}

// Pool serializes native handle access, including Close and stream creation.
// A Pool must not be copied; streams own separate handles.
type Pool struct {
	mu  sync.Mutex
	ptr *C.pls_pool_t
}

// stream serializes native reads and Close. A stream must not be copied.
// Pass a context to Next to bound its wait. Close interrupts an idle read and stops subsequent reads.
type stream struct {
	closeMu sync.Mutex
	mu      sync.Mutex
	reading chan struct{}
	ptr     *C.pls_reader_t
}

// lite3Stream serializes native reads and Close. A lite3Stream must not be copied.
// Pass a context to Next to bound its wait. Close interrupts an idle read and stops subsequent reads.
type lite3Stream struct {
	closeMu sync.Mutex
	mu      sync.Mutex
	reading chan struct{}
	ptr     *C.pls_lite3_stream_t
}

type Durability = api.Durability

const (
	DurabilityFast  Durability = api.DurabilityFast
	DurabilityFlush Durability = api.DurabilityFlush
)

type PoolRef = api.PoolRef

func PoolRefName(name string) PoolRef { return api.PoolRefName(name) }

func PoolRefPath(path string) PoolRef { return api.PoolRefPath(path) }

func PoolRefURI(uri string) PoolRef { return api.PoolRefURI(uri) }

type Message = api.Message
type JSON = api.JSON
type Lite3 = message.Lite3
type PoolDescription = api.PoolDescription

type lite3Frame struct {
	Seq, Time uint64
	Flags     uint32
	Payload   []byte
}

type FeedOption = api.FeedOption

func WithDurability(d Durability) FeedOption { return api.WithDurability(d) }

var (
	_ api.Pool = (*Pool)(nil)
)

func NewClient(poolDir string) (*Client, error) {
	if major := C.pls_abi_major(); major != 2 {
		return nil, &Error{Kind: ErrorUsage, Message: fmt.Sprintf("Plasmite requires ABI major 2; found %d", major)}
	}
	if poolDir == "" || strings.ContainsRune(poolDir, 0) {
		return nil, invalidArgumentError("pool directory must be nonempty and contain no NUL")
	}
	cPoolDir := C.CString(poolDir)
	defer C.free(unsafe.Pointer(cPoolDir))

	var cClient *C.pls_client_t
	var cErr *C.pls_error_t
	rc := C.pls_client_new(cPoolDir, &cClient, &cErr)
	if rc != 0 {
		return nil, fromCError(cErr)
	}
	return &Client{ptr: cClient}, nil
}

func NewDefaultClient() (*Client, error) {
	directory, err := DefaultPoolDir()
	if err != nil {
		return nil, err
	}
	return NewClient(directory)
}

func DefaultPoolDir() (string, error) {
	var home string
	if runtime.GOOS == "windows" {
		home, _ = os.UserHomeDir()
		if !filepath.IsAbs(home) {
			if account, err := user.Current(); err == nil {
				home = account.HomeDir
			}
		}
	} else {
		home = os.Getenv("HOME")
		if !filepath.IsAbs(home) {
			if account, err := user.Current(); err == nil {
				home = account.HomeDir
			}
		}
	}
	if !filepath.IsAbs(home) {
		return "", invalidArgumentError("cannot determine the user home directory; supply an explicit pool directory")
	}
	return filepath.Join(home, ".plasmite", "pools"), nil
}

func (c *Client) Close() {
	if c == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.ptr == nil {
		return
	}
	C.pls_client_free(c.ptr)
	c.ptr = nil
}

type CreateOption func(*PoolDescription)

// WithDescription sets the description and example shown when people inspect a pool.
func WithDescription(description PoolDescription) CreateOption {
	return func(target *PoolDescription) { *target = description }
}

func (c *Client) CreatePool(ref PoolRef, sizeBytes uint64, options ...CreateOption) (*Pool, error) {
	if c == nil {
		return nil, closedError("client")
	}
	if ref == "" || strings.ContainsRune(string(ref), 0) {
		return nil, invalidArgumentError("pool reference must be nonempty and contain no NUL")
	}
	if sizeBytes == 0 {
		sizeBytes = api.DefaultPoolSizeBytes
	}
	cRef := C.CString(string(ref))
	defer C.free(unsafe.Pointer(cRef))

	var description PoolDescription
	for _, option := range options {
		option(&description)
	}
	raw, err := descriptionJSON(description)
	if err != nil {
		return nil, err
	}

	c.mu.Lock()
	defer c.mu.Unlock()
	if c.ptr == nil {
		return nil, closedError("client")
	}
	var cPool *C.pls_pool_t
	var cErr *C.pls_error_t
	rc := C.pls_pool_create_described(c.ptr, cRef, C.uint64_t(sizeBytes),
		(*C.uint8_t)(unsafe.Pointer(unsafe.SliceData(raw))), C.size_t(len(raw)), &cPool, &cErr)
	if rc != 0 {
		return nil, fromCError(cErr)
	}
	return &Pool{ptr: cPool}, nil
}

func descriptionJSON(description PoolDescription) ([]byte, error) {
	raw, err := json.Marshal(description)
	if err != nil {
		return nil, invalidArgumentError(err.Error())
	}
	return raw, nil
}

// SetDescription replaces both fields. Use a zero value to clear them.
func (p *Pool) SetDescription(description PoolDescription) error {
	if p == nil {
		return closedError("pool")
	}
	raw, err := descriptionJSON(description)
	if err != nil {
		return err
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return closedError("pool")
	}
	var nativeErr *C.pls_error_t
	if C.pls_pool_set_description(p.ptr, (*C.uint8_t)(unsafe.Pointer(unsafe.SliceData(raw))),
		C.size_t(len(raw)), &nativeErr) != 0 {
		return fromCError(nativeErr)
	}
	return nil
}

func (c *Client) OpenPool(ref PoolRef, opts ...api.OpenOption) (*Pool, error) {
	if c == nil {
		return nil, closedError("client")
	}
	var cfg api.OpenConfig
	for _, opt := range opts {
		opt(&cfg)
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.ptr == nil {
		return nil, closedError("client")
	}
	if ref == "" || strings.ContainsRune(string(ref), 0) {
		return nil, invalidArgumentError("pool reference must be nonempty and contain no NUL")
	}
	cRef := C.CString(string(ref))
	defer C.free(unsafe.Pointer(cRef))

	var cPool *C.pls_pool_t
	var cErr *C.pls_error_t
	options := C.pls_open_options_t{struct_size: C.uint32_t(C.sizeof_pls_open_options_t)}
	if cfg.Create {
		options.create = 1
	}
	if cfg.Source != nil {
		if strings.ContainsRune(*cfg.Source, 0) {
			return nil, invalidArgumentError("source must not contain NUL")
		}
		options.source = C.CString(*cfg.Source)
		defer C.free(unsafe.Pointer(options.source))
	}
	rc := C.pls_pool_open(c.ptr, cRef, &options, &cPool, &cErr)
	if rc != 0 {
		return nil, fromCError(cErr)
	}
	return &Pool{ptr: cPool}, nil
}

func (p *Pool) Close() {
	if p == nil {
		return
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return
	}
	C.pls_pool_free(p.ptr)
	p.ptr = nil
}

func (p *Pool) getJSON(seq uint64) ([]byte, error) {
	stream, err := p.Fetch(Since(seq))
	if err != nil {
		return nil, err
	}
	defer stream.Close()
	message, err := stream.Next(context.Background())
	if err == io.EOF {
		return nil, &Error{Kind: ErrorNotFound, Message: "message not found", Seq: &seq}
	}
	if err != nil {
		return nil, err
	}
	return json.Marshal(message)
}

func (p *Pool) getLite3(seq uint64) (*lite3Frame, error) {
	stream, err := p.fetchLite3(Since(seq))
	if err != nil {
		return nil, err
	}
	defer stream.Close()
	frame, err := stream.Next(context.Background())
	if err == io.EOF {
		return nil, &Error{Kind: ErrorNotFound, Message: "message not found", Seq: &seq}
	}
	return frame, err
}

func (s *stream) Close() {
	if s == nil {
		return
	}
	// Serialize close calls so the handle stays alive while we cancel a read.
	s.closeMu.Lock()
	defer s.closeMu.Unlock()
	if s.ptr == nil {
		return
	}
	C.pls_reader_cancel(s.ptr)
	s.mu.Lock()
	defer s.mu.Unlock()
	C.pls_reader_free(s.ptr)
	s.ptr = nil
}

func (s *lite3Stream) Close() {
	if s == nil {
		return
	}
	// Serialize close calls so the handle stays alive while we cancel a read.
	s.closeMu.Lock()
	defer s.closeMu.Unlock()
	if s.ptr == nil {
		return
	}
	C.pls_lite3_stream_cancel(s.ptr)
	s.mu.Lock()
	defer s.mu.Unlock()
	C.pls_lite3_stream_free(s.ptr)
	s.ptr = nil
}

func (s *stream) nextWait(wait uint64) ([]byte, int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.ptr == nil {
		return nil, -1, closedError("stream")
	}
	var buf C.pls_buf_t
	var err *C.pls_error_t
	status := int(C.pls_stream_next_wait(s.ptr, C.uint64_t(wait), &buf, &err))
	if status < 0 {
		return nil, status, fromCError(err)
	}
	if status == 1 {
		return copyAndFreeBuf(&buf), status, nil
	}
	return nil, status, nil
}

func (s *lite3Stream) nextWait(wait uint64) (*lite3Frame, int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.ptr == nil {
		return nil, -1, closedError("stream")
	}
	var frame C.pls_lite3_frame_t
	var err *C.pls_error_t
	status := int(C.pls_lite3_stream_next_wait(s.ptr, C.uint64_t(wait), &frame, &err))
	if status < 0 {
		return nil, status, fromCError(err)
	}
	if status == 1 {
		return copyAndFreeLite3Frame(&frame), status, nil
	}
	return nil, status, nil
}

func copyAndFreeBuf(buf *C.pls_buf_t) []byte {
	if buf == nil {
		return nil
	}
	defer C.pls_buf_free(buf)
	if buf.data == nil || buf.len == 0 {
		return nil
	}
	data := C.GoBytes(unsafe.Pointer(buf.data), C.int(buf.len))
	return data
}

func copyAndFreeLite3Frame(frame *C.pls_lite3_frame_t) *lite3Frame {
	if frame == nil {
		return nil
	}
	var payload []byte
	if frame.payload.data != nil && frame.payload.len != 0 {
		payload = C.GoBytes(unsafe.Pointer(frame.payload.data), C.int(frame.payload.len))
	}
	out := &lite3Frame{
		Seq:     uint64(frame.seq),
		Time:    uint64(frame.time),
		Flags:   uint32(frame.flags),
		Payload: payload,
	}
	C.pls_lite3_frame_free(frame)
	return out
}

func fromCError(cErr *C.pls_error_t) *Error {
	if cErr == nil {
		return &Error{Kind: ErrorInternal, Message: "unknown error"}
	}
	defer C.pls_error_free(cErr)

	err := &Error{Kind: ErrorKind(cErr.kind), Missing: uint64(cErr.missing), NextSeq: uint64(cErr.next_seq)}
	if cErr.message != nil {
		err.Message = C.GoString(cErr.message)
	}
	if cErr.path != nil {
		err.Path = C.GoString(cErr.path)
	}
	if cErr.has_seq != 0 {
		seq := uint64(cErr.seq)
		err.Seq = &seq
	}
	if cErr.has_offset != 0 {
		offset := uint64(cErr.offset)
		err.Offset = &offset
	}
	if err.Message == "" {
		err.Message = "unknown error"
	}
	return err
}

func cStringArray(values []string) (**C.char, func()) {
	if len(values) == 0 {
		return nil, func() {}
	}
	// One C allocation owns all tag bytes. The pointer array contains only C
	// pointers and remains pinned for the duration of the native call.
	var data []byte
	for _, value := range values {
		data = append(data, value...)
		data = append(data, 0)
	}
	base := C.CBytes(data)
	cValues := make([]*C.char, len(values))
	offset := 0
	for i, value := range values {
		cValues[i] = (*C.char)(unsafe.Add(base, offset))
		offset += len(value) + 1
	}
	cleanup := func() { C.free(base) }
	return (**C.char)(unsafe.Pointer(&cValues[0])), cleanup
}

func closedError(target string) error {
	return api.ClosedError(target)
}

func invalidArgumentError(message string) error {
	return api.InvalidArgumentError(message)
}
