package local

/*
#define PLS_INTERNAL_ABI
#include "plasmite.h"
#include <stdlib.h>
*/
import "C"

import (
	"context"
	"encoding/json"
	"io"
	"math"
	"strings"
	"time"
	"unsafe"

	"github.com/sandover/plasmite/bindings/go/v2/api"
	"github.com/sandover/plasmite/bindings/go/v2/internal/nativeview"
)

func Create(create bool) api.OpenOption  { return api.Create(create) }
func Since(selection any) api.ReadOption { return api.Since(selection) }
func At(timeNS uint64) api.Instant       { return api.At(timeNS) }
func Last(count uint64) api.ReadOption   { return api.Last(count) }
func Tags(tags ...string) api.ReadOption { return api.Tags(tags...) }

func (p *Pool) Follow(opts ...api.ReadOption) (api.Reader, error) {
	stream, err := p.openRead(false, opts)
	if err != nil {
		return nil, err
	}
	return stream, nil
}

func (p *Pool) Fetch(opts ...api.ReadOption) (api.Reader, error) {
	stream, err := p.openRead(true, opts)
	if err != nil {
		return nil, err
	}
	return stream, nil
}

func (p *Pool) followView(opts ...api.ReadOption) (*viewStream, error) {
	stream, err := p.openRead(false, opts)
	if err != nil {
		return nil, err
	}
	return &viewStream{stream: stream}, nil
}

func (p *Pool) fetchView(opts ...api.ReadOption) (*viewStream, error) {
	stream, err := p.openRead(true, opts)
	if err != nil {
		return nil, err
	}
	return &viewStream{stream: stream}, nil
}

func nativeReadOptions(opts []api.ReadOption) (C.pls_read_options_t, func(), error) {
	var cfg api.ReadConfig
	for _, opt := range opts {
		if err := opt(&cfg); err != nil {
			return C.pls_read_options_t{}, nil, err
		}
	}
	tags, free := nativeview.TagSpans(cfg.Tags)
	return C.pls_read_options_t{
		struct_size: C.uint32_t(C.sizeof_pls_read_options_t),
		start_kind:  C.uint32_t(cfg.Kind),
		start_value: C.uint64_t(cfg.Value),
		tags:        (*C.pls_text_t)(tags),
		tags_len:    C.size_t(len(cfg.Tags)),
	}, free, nil
}

func (p *Pool) openRead(finite bool, opts []api.ReadOption) (*stream, error) {
	if p == nil {
		return nil, closedError("pool")
	}
	options, free, err := nativeReadOptions(opts)
	if err != nil {
		return nil, err
	}
	defer free()
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return nil, closedError("pool")
	}
	var reader *C.pls_reader_t
	var nativeErr *C.pls_error_t
	var status C.int
	if finite {
		status = C.pls_pool_fetch(p.ptr, &options, &reader, &nativeErr)
	} else {
		status = C.pls_pool_follow(p.ptr, &options, &reader, &nativeErr)
	}
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	return &stream{ptr: reader, reading: make(chan struct{}, 1), closed: make(chan struct{})}, nil
}

func (s *stream) Next(ctx context.Context) (*api.Message, error) {
	if s == nil {
		return nil, closedError("stream")
	}
	return readStream(ctx, s, s.nextMessage)
}

func readStream[T any](ctx context.Context, s *stream, poll func(uint64) (*T, int, error)) (*T, error) {
	if ctx == nil {
		return nil, invalidArgumentError("context is nil")
	}
	if s.reading == nil {
		return nil, closedError("stream")
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	select {
	case s.reading <- struct{}{}:
		defer func() { <-s.reading }()
	default:
		return nil, &Error{Kind: ErrorBusy, Message: "another read is pending"}
	}

	// A reader that always finds a message needs no wake-up callback.
	wake := s.wake
	tryWatch := !s.watchAttempted && ctx.Done() != nil
	for {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		waitMS := uint64(math.MaxUint64)
		if wake != nil && wake.removed.Load() {
			// Keep using the opened reader if its pathname stopped resolving.
			wake = nil
		}
		deadline, hasDeadline := ctx.Deadline()
		if wake != nil {
			select {
			case <-wake.changed:
			default:
			}
			waitMS = 0
		} else if tryWatch {
			waitMS = 0
		} else if hasDeadline || ctx.Done() != nil {
			// Older libraries and unavailable watchers still bound the native wait.
			wait := 50 * time.Millisecond
			if hasDeadline {
				remaining := time.Until(deadline)
				if remaining <= 0 {
					return nil, context.DeadlineExceeded
				}
				wait = min(wait, remaining)
			}
			waitMS = uint64((wait + time.Millisecond - 1) / time.Millisecond)
		}
		value, status, err := poll(waitMS)
		if err != nil {
			return nil, err
		}
		switch status {
		case 1:
			return value, nil
		case 2:
			return nil, io.EOF
		case 3:
			return nil, closedError("stream")
		}
		if tryWatch {
			wake = s.watch()
			tryWatch = false
			// Poll again in case a writer published while we subscribed.
			continue
		}
		if wake != nil {
			if wake.removed.Load() {
				continue
			}
			select {
			case <-wake.changed:
			case <-ctx.Done():
				return nil, ctx.Err()
			case <-s.closed:
				return nil, closedError("stream")
			}
		}
	}
}

func (p *Pool) Info() (api.PoolInfo, error) {
	var info api.PoolInfo
	if p == nil {
		return info, closedError("pool")
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return info, closedError("pool")
	}
	var buf C.pls_buf_t
	var nativeErr *C.pls_error_t
	if C.pls_internal_pool_info_json(p.ptr, &buf, &nativeErr) != 0 {
		return info, fromCError(nativeErr)
	}
	err := json.Unmarshal(copyAndFreeBuf(&buf), &info)
	return info, err
}

func (c *Client) ListPools() ([]api.PoolInfo, error) {
	if c == nil {
		return nil, closedError("client")
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.ptr == nil {
		return nil, closedError("client")
	}
	var buf C.pls_buf_t
	var nativeErr *C.pls_error_t
	if C.pls_internal_pool_list_json(c.ptr, &buf, &nativeErr) != 0 {
		return nil, fromCError(nativeErr)
	}
	var pools []api.PoolInfo
	err := json.Unmarshal(copyAndFreeBuf(&buf), &pools)
	return pools, err
}

func (c *Client) DeletePool(ref PoolRef) error {
	if c == nil {
		return closedError("client")
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.ptr == nil {
		return closedError("client")
	}
	if ref == "" || strings.ContainsRune(string(ref), 0) {
		return &Error{Kind: ErrorUsage, Message: "pool reference must be nonempty and contain no NUL"}
	}
	cRef := C.CString(string(ref))
	defer C.free(unsafe.Pointer(cRef))
	var nativeErr *C.pls_error_t
	if C.pls_pool_delete(c.ptr, cRef, &nativeErr) != 0 {
		return fromCError(nativeErr)
	}
	return nil
}

func (p *Pool) Feed(value any, tags []string, opts ...FeedOption) (*api.Message, error) {
	var view *messageView
	var err error
	switch input := value.(type) {
	case api.Message:
		return p.Feed(&input, tags, opts...)
	case *api.Message:
		view, err = p.feedMessage(input, tags, opts...)
	case api.JSON:
		view, err = p.feedJSONView(input, tags, opts...)
	default:
		view, err = p.feedView(value, tags, opts...)
	}
	if err != nil {
		return nil, err
	}
	return view.message(), nil
}

// FeedReceipt appends a Go value, JSON object, or forwarded message.
func (p *Pool) FeedReceipt(value any, tags []string, opts ...FeedOption) (api.Receipt, error) {
	if p == nil {
		return api.Receipt{}, closedError("pool")
	}
	switch input := value.(type) {
	case api.Message:
		return p.FeedReceipt(&input, tags, opts...)
	case *api.Message:
		source, err := forwardSource(input, tags)
		if err != nil {
			return api.Receipt{}, err
		}
		return p.forwardReceipt(source, api.ApplyFeedOptions(opts...).Durability)
	case api.JSON:
		if len(opts) > 0 {
			// A caller-supplied option can close over the input slice.
			input = append(api.JSON(nil), input...)
		}
		receipt, err := p.feedJSONReceipt(input, tags, api.ApplyFeedOptions(opts...).Durability)
		if err != nil {
			return api.Receipt{}, err
		}
		return makeReceipt(receipt.Seq, receipt.Time), nil
	default:
		result, err := p.appendValue(value, tags, true, opts...)
		if err != nil {
			return api.Receipt{}, err
		}
		return makeReceipt(uint64(result.receipt.seq), uint64(result.receipt.time)), nil
	}
}

func makeReceipt(seq, timeNS uint64) api.Receipt {
	return api.Receipt{Seq: seq, Time: time.Unix(int64(timeNS/1_000_000_000), int64(timeNS%1_000_000_000)).UTC()}
}

func (p *Pool) feedNativeReceipt(value any, tags []string, opts ...FeedOption) (*feedReceipt, error) {
	if view, ok := value.(messageView); ok {
		return p.feedNativeReceipt(&view, tags, opts...)
	}
	if view, ok := value.(*messageView); ok {
		if view == nil || view.text == nil {
			return nil, invalidArgumentError("missing message view")
		}
		if tags != nil {
			return nil, invalidArgumentError("cannot supply tags when forwarding a message")
		}
		forwarded, err := p.forwardText(view, api.ApplyFeedOptions(opts...).Durability)
		if err != nil {
			return nil, err
		}
		return &feedReceipt{Seq: forwarded.seq, Time: forwarded.timeNS}, nil
	}
	payload, err := json.Marshal(value)
	if err != nil {
		return nil, invalidArgumentError(err.Error())
	}
	return p.feedJSONReceipt(payload, tags, api.ApplyFeedOptions(opts...).Durability)
}

type feedReceipt struct{ Seq, Time uint64 }

func (p *Pool) feedJSONReceipt(payload []byte, tags []string, durability Durability) (*feedReceipt, error) {
	if p == nil {
		return nil, closedError("pool")
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return nil, closedError("pool")
	}
	if len(payload) == 0 {
		return nil, invalidArgumentError("payload is required")
	}
	cTags, free := nativeview.TagSpans(tags)
	defer free()
	options := C.pls_feed_options_t{
		struct_size: C.uint32_t(C.sizeof_pls_feed_options_t),
		durability:  C.uint32_t(durability),
		tags:        (*C.pls_text_t)(cTags),
		tags_len:    C.size_t(len(tags)),
	}
	var receipt C.pls_feed_receipt_t
	var nativeErr *C.pls_error_t
	bytes := (*C.uint8_t)(unsafe.Pointer(unsafe.SliceData(payload)))
	status := C.pls_pool_feed_json(p.ptr, bytes, C.size_t(len(payload)), &options, &receipt, &nativeErr)
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	return &feedReceipt{Seq: uint64(receipt.seq), Time: uint64(receipt.time)}, nil
}

func (p *Pool) feedJSON(payload []byte, tags []string, opts ...FeedOption) ([]byte, error) {
	durability := api.ApplyFeedOptions(opts...).Durability
	if p == nil {
		return nil, closedError("pool")
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return nil, closedError("pool")
	}
	if len(payload) == 0 {
		return nil, invalidArgumentError("payload is required")
	}
	cTags, free := nativeview.TagSpans(tags)
	defer free()
	options := C.pls_feed_options_t{
		struct_size: C.uint32_t(C.sizeof_pls_feed_options_t),
		durability:  C.uint32_t(durability),
		tags:        (*C.pls_text_t)(cTags),
		tags_len:    C.size_t(len(tags)),
	}
	var buf C.pls_buf_t
	var nativeErr *C.pls_error_t
	bytes := (*C.uint8_t)(unsafe.Pointer(unsafe.SliceData(payload)))
	status := C.pls_pool_feed_json_message(p.ptr, bytes, C.size_t(len(payload)), &options, &buf, &nativeErr)
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	return copyAndFreeBuf(&buf), nil
}
