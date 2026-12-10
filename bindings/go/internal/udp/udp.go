// Package udp wraps Plasmite's best-effort UDP sender and follower through the
// shared libplasmite C ABI.
package udp

/*
#cgo pkg-config: plasmite
#cgo CFLAGS: -I${SRCDIR}/../../../../include
#cgo darwin LDFLAGS: -lplasmite.2
#cgo linux LDFLAGS: -l:libplasmite.so.2
#cgo windows LDFLAGS: -lplasmite2
#include "events.h"
#include <stdlib.h>
*/
import "C"

import (
	"context"
	"errors"
	"fmt"
	"io"
	"strings"
	"sync"
	"time"
	"unsafe"

	"github.com/sandover/plasmite/bindings/go/v2/api"
	"github.com/sandover/plasmite/bindings/go/v2/internal/local"
	"github.com/sandover/plasmite/bindings/go/v2/internal/nativeview"
)

type Error = api.Error
type Event = api.UDPEvent
type Frame = api.UDPFrame

type Message = api.Message
type JSON = api.JSON

// Skip reports a range the server explicitly skipped.
type Skip = api.UDPSkip
type Progress = api.UDPProgress

func Since(selection any) api.ReadOption { return api.Since(selection) }
func At(timeNS uint64) api.Instant       { return api.At(timeNS) }
func Last(count uint64) api.ReadOption   { return api.Last(count) }
func Tags(tags ...string) api.ReadOption { return api.Tags(tags...) }

type Client struct {
	mu  sync.Mutex
	ptr *C.pls_udp_client_t
}

type Pool struct {
	mu  sync.Mutex
	ptr *C.pls_udp_pool_t
}

type Follow struct {
	stateMu sync.Mutex
	reading chan struct{}
	ptr     *C.pls_udp_follow_t
	closing bool
}

func NewClient(endpoint string) (*Client, error) {
	if major := C.pls_abi_major(); major != 2 {
		return nil, &Error{Kind: api.ErrorUsage, Message: fmt.Sprintf("Plasmite requires ABI major 2; found %d", major)}
	}
	if endpoint == "" || strings.ContainsRune(endpoint, '\x00') {
		return nil, invalidArgument("endpoint is required and cannot contain NUL")
	}
	cEndpoint := C.CString(endpoint)
	defer C.free(unsafe.Pointer(cEndpoint))
	var out *C.pls_udp_client_t
	var cErr *C.pls_error_t
	if rc := C.pls_udp_client_new(cEndpoint, &out, &cErr); rc != 0 {
		return nil, fromCError(cErr)
	}
	return &Client{ptr: out}, nil
}

func (c *Client) OpenPool(name string) (*Pool, error) {
	return c.OpenPoolWithSource(name, nil)
}

func (c *Client) OpenPoolWithSource(name string, source *string) (*Pool, error) {
	if c == nil {
		return nil, closedError("UDP client")
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.ptr == nil {
		return nil, closedError("UDP client")
	}
	if name == "" || strings.ContainsRune(name, '\x00') {
		return nil, invalidArgument("pool name is required and cannot contain NUL")
	}
	cName := C.CString(name)
	defer C.free(unsafe.Pointer(cName))
	var cSource *C.char
	if source != nil {
		if strings.ContainsRune(*source, '\x00') {
			return nil, invalidArgument("source cannot contain NUL")
		}
		cSource = C.CString(*source)
		defer C.free(unsafe.Pointer(cSource))
	}
	var out *C.pls_udp_pool_t
	var cErr *C.pls_error_t
	if rc := C.pls_internal_udp_client_open_pool(c.ptr, cName, cSource, &out, &cErr); rc != 0 {
		return nil, fromCError(cErr)
	}
	return &Pool{ptr: out}, nil
}

func (c *Client) Close() {
	if c == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.ptr != nil {
		C.pls_udp_client_free(c.ptr)
		c.ptr = nil
	}
}

// Feed sends one datagram. A nil error means the OS accepted the send.
func (p *Pool) Feed(value any, tags []string, opts ...api.FeedOption) error {
	var payload []byte
	switch input := value.(type) {
	case api.Message:
		return p.Feed(&input, tags, opts...)
	case *api.Message:
		if tags != nil {
			return invalidArgument("cannot supply tags when forwarding a message")
		}
		return p.forwardMessage(input, opts...)
	case api.JSON:
		payload = input
		if len(opts) > 0 {
			payload = append([]byte(nil), payload...)
		}
	default:
		owner, err := local.OpenValueOwner(value, tags)
		if err != nil {
			var native *api.Error
			if errors.As(err, &native) {
				return err
			}
			return invalidArgument(err.Error())
		}
		view := (*C.pls_message_t)(owner)
		defer C.pls_message_release(view)
		if p == nil {
			return closedError("UDP pool")
		}
		if err := checkViewDurability(opts); err != nil {
			return err
		}
		return p.sendView(view, true)
	}
	if p == nil {
		return closedError("UDP pool")
	}
	durability := api.ApplyFeedOptions(opts...).Durability
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return closedError("UDP pool")
	}
	cTags, free := nativeview.TagSpans(tags)
	defer free()
	options := C.pls_feed_options_t{
		struct_size: C.uint32_t(C.sizeof_pls_feed_options_t),
		durability:  C.uint32_t(durability),
		tags:        (*C.pls_text_t)(cTags),
		tags_len:    C.size_t(len(tags)),
	}
	var nativeErr *C.pls_error_t
	if C.pls_udp_pool_feed_json(p.ptr, (*C.uint8_t)(unsafe.Pointer(unsafe.SliceData(payload))),
		C.size_t(len(payload)), &options, &nativeErr) != 0 {
		return fromCError(nativeErr)
	}
	return nil
}

func (p *Pool) forwardMessage(input *api.Message, opts ...api.FeedOption) error {
	if p == nil {
		return closedError("UDP pool")
	}
	if input == nil {
		return invalidArgument("message is required")
	}
	if err := checkViewDurability(opts); err != nil {
		return err
	}
	owner, err := local.OpenMessageOwner(input)
	if err != nil {
		return err
	}
	view := (*C.pls_message_t)(owner)
	defer C.pls_message_release(view)
	return p.sendView(view, false)
}

func checkViewDurability(opts []api.FeedOption) error {
	if api.ApplyFeedOptions(opts...).Durability != api.DurabilityFast {
		return invalidArgument("UDP feed supports fast durability only")
	}
	return nil
}

func (p *Pool) sendView(view *C.pls_message_t, applySource bool) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return closedError("UDP pool")
	}
	var nativeErr *C.pls_error_t
	if C.pls_internal_udp_pool_feed_view(p.ptr, view, C.bool(applySource), &nativeErr) != 0 {
		return fromCError(nativeErr)
	}
	return nil
}

func (p *Pool) Follow(opts ...api.ReadOption) (*Follow, error) {
	return p.read(true, opts)
}

func (p *Pool) Fetch(opts ...api.ReadOption) (*Follow, error) {
	return p.read(false, opts)
}

func (p *Pool) read(live bool, opts []api.ReadOption) (*Follow, error) {
	if p == nil {
		return nil, closedError("UDP pool")
	}
	var cfg api.ReadConfig
	for _, opt := range opts {
		if err := opt(&cfg); err != nil {
			return nil, err
		}
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return nil, closedError("UDP pool")
	}
	tags, free := nativeview.TagSpans(cfg.Tags)
	defer free()
	options := C.pls_read_options_t{
		struct_size: C.uint32_t(C.sizeof_pls_read_options_t),
		start_kind:  C.uint32_t(cfg.Kind),
		start_value: C.uint64_t(cfg.Value),
		tags:        (*C.pls_text_t)(tags),
		tags_len:    C.size_t(len(cfg.Tags)),
	}
	var out *C.pls_udp_follow_t
	var nativeErr *C.pls_error_t
	var status C.int
	if live {
		status = C.pls_udp_pool_follow(p.ptr, &options, &out, &nativeErr)
	} else {
		status = C.pls_udp_pool_fetch(p.ptr, &options, &out, &nativeErr)
	}
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	return &Follow{ptr: out, reading: make(chan struct{}, 1)}, nil
}

func (p *Pool) Close() {
	if p == nil {
		return
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr != nil {
		C.pls_udp_pool_free(p.ptr)
		p.ptr = nil
	}
}

// Next blocks until one event arrives or ctx ends. Finite follows return io.EOF.
func (f *Follow) Next(ctx context.Context) (api.UDPEvent, error) {
	if f == nil {
		return nil, closedError("UDP follow")
	}
	if ctx == nil {
		return nil, invalidArgument("context is nil")
	}
	if f.reading == nil {
		return nil, closedError("UDP follow")
	}
	select {
	case f.reading <- struct{}{}:
		defer func() { <-f.reading }()
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	f.stateMu.Lock()
	if f.ptr == nil || f.closing {
		f.stateMu.Unlock()
		return nil, closedError("UDP follow")
	}
	ptr := f.ptr
	f.stateMu.Unlock()

	if udpSupportsAsync() {
		result, err := readAsync(ctx, ptr)
		if err != nil {
			return nil, err
		}
		return decodeNext(ctx, result)
	}
	for {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		wait := 50 * time.Millisecond
		if deadline, ok := ctx.Deadline(); ok {
			remaining := time.Until(deadline)
			if remaining <= 0 {
				// Deadline time can pass before the context timer publishes Err.
				if err := ctx.Err(); err != nil {
					return nil, err
				}
				return nil, context.DeadlineExceeded
			}
			if remaining < wait {
				wait = remaining
			}
		}
		result := C.pls_go_udp_next(ptr, C.uint64_t(durationMillisCeil(wait)))
		if result.status != 0 {
			return decodeNext(ctx, result)
		}
	}
}

func decodeNext(ctx context.Context, result C.pls_go_udp_next_t) (api.UDPEvent, error) {
	switch result.status {
	case 1:
		if result.event.kind == C.PLS_UDP_EVENT_FRAME {
			message, err := local.AdoptMessage(unsafe.Pointer(result.owner))
			C.pls_go_udp_event_destroy(result.event)
			if err != nil {
				return nil, err
			}
			return &Frame{Message: message}, nil
		}
		return eventFromC(result.event)
	case 2:
		return nil, io.EOF
	case 3:
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		return nil, context.Canceled
	default:
		return nil, fromCError(result.error)
	}
}

func (f *Follow) Cancel() {
	if f == nil {
		return
	}
	f.stateMu.Lock()
	defer f.stateMu.Unlock()
	if f.ptr != nil {
		C.pls_udp_follow_cancel(f.ptr)
	}
}

func (f *Follow) Close() {
	if f == nil {
		return
	}
	f.stateMu.Lock()
	ptr := f.ptr
	if ptr == nil {
		f.stateMu.Unlock()
		return
	}
	f.closing = true
	C.pls_udp_follow_cancel(ptr)
	f.stateMu.Unlock()
	f.reading <- struct{}{}
	defer func() { <-f.reading }()
	f.stateMu.Lock()
	defer f.stateMu.Unlock()
	if f.ptr != nil {
		C.pls_udp_follow_free(f.ptr)
		f.ptr = nil
	}
}

func eventFromC(event C.pls_udp_event_t) (api.UDPEvent, error) {
	defer C.pls_go_udp_event_destroy(event)
	switch event.kind {
	case C.PLS_UDP_EVENT_SKIP:
		reasons := [...]string{"unknown", "oversized", "retention", "pressure"}
		reason := "unknown"
		if event.reason < C.uint32_t(len(reasons)) {
			reason = reasons[int(event.reason)]
		}
		return &api.UDPSkip{First: uint64(event.first), Last: uint64(event.last), Reason: reason}, nil
	case C.PLS_UDP_EVENT_PROGRESS:
		progress := &api.UDPProgress{
			StartSeq: uint64(event.start_seq),
			NextSeq:  uint64(event.next_seq),
			Terminal: event.terminal != 0,
		}
		if event.has_end != 0 {
			end := uint64(event.end_seq)
			progress.EndSeq = &end
		}
		return progress, nil
	default:
		return nil, &Error{Kind: api.ErrorInternal, Message: fmt.Sprintf("unknown UDP event kind %d", uint32(event.kind))}
	}
}

func fromCError(cErr *C.pls_error_t) *api.Error {
	if cErr == nil {
		return &api.Error{Kind: api.ErrorInternal, Message: "unknown error"}
	}
	defer C.pls_error_free(cErr)
	out := &api.Error{Kind: api.ErrorKind(cErr.kind), Missing: uint64(cErr.missing), NextSeq: uint64(cErr.next_seq)}
	if cErr.message != nil {
		out.Message = C.GoString(cErr.message)
	}
	if cErr.path != nil {
		out.Path = C.GoString(cErr.path)
	}
	if cErr.has_seq != 0 {
		seq := uint64(cErr.seq)
		out.Seq = &seq
	}
	if cErr.has_offset != 0 {
		offset := uint64(cErr.offset)
		out.Offset = &offset
	}
	if out.Message == "" {
		out.Message = "unknown error"
	}
	return out
}

func invalidArgument(message string) error {
	return api.InvalidArgumentError(message)
}

func closedError(target string) error {
	return api.ClosedError(target)
}

func durationMillisCeil(value time.Duration) uint64 {
	if value <= 0 {
		return 0
	}
	return uint64((value + time.Millisecond - 1) / time.Millisecond)
}
