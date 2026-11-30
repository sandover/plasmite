package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"reflect"
	"runtime"
	"time"
	"unsafe"

	"github.com/sandover/plasmite/bindings/go/v2/api"
	"github.com/sandover/plasmite/bindings/go/v2/internal/message"
)

// feedView encodes native values or forwards a message with its original tags.
func (p *Pool) feedView(value any, tags []string, options ...FeedOption) (*messageView, error) {
	if p == nil {
		return nil, closedError("pool")
	}
	switch message := value.(type) {
	case messageView:
		return p.feedView(&message, tags, options...)
	case *messageView:
		if message == nil || message.text == nil {
			return nil, invalidArgumentError("missing message view")
		}
		if tags != nil {
			return nil, invalidArgumentError("cannot supply tags when forwarding a message")
		}
		snapshot := *message // options may reassign the caller's view variable
		durability := api.ApplyFeedOptions(options...).Durability
		return p.forwardText(&snapshot, durability)
	}
	input := nativeInput{}
	defer input.pin.Unpin()
	if err := input.collect(reflect.ValueOf(value), ^uintptr(0), "", false, 1); err != nil {
		return nil, err
	}
	cfg := api.ApplyFeedOptions(options...)
	if err := input.tagValues(tags); err != nil {
		return nil, err
	}
	result, err := p.appendNative(&input, cfg.Durability)
	runtime.KeepAlive(value)
	if err != nil {
		return nil, err
	}
	return adoptText(result.owner), nil
}

func (p *Pool) feedMessage(input *api.Message, tags []string, options ...FeedOption) (*messageView, error) {
	if p == nil {
		return nil, closedError("pool")
	}
	source, ok := message.StoredEncoding(input).(*messageView)
	if !ok || source.text == nil {
		return nil, invalidArgumentError("missing message")
	}
	if tags != nil {
		return nil, invalidArgumentError("cannot supply tags when forwarding a message")
	}
	durability := api.ApplyFeedOptions(options...).Durability
	return p.forwardText(source, durability)
}

// feedJSONView parses explicit JSON once under the strict integer-token policy.
func (p *Pool) feedJSONView(raw []byte, tags []string, options ...FeedOption) (*messageView, error) {
	if p == nil {
		return nil, closedError("pool")
	}
	input := nativeInput{}
	defer input.pin.Unpin()
	if len(options) > 0 {
		raw = append([]byte(nil), raw...)
	} // options may mutate caller input
	index := input.add(^uintptr(0), "", false, 1, inputJSON)
	input.nodes[index].text = input.bytes(raw)
	cfg := api.ApplyFeedOptions(options...)
	if err := input.tagValues(tags); err != nil {
		return nil, err
	}
	result, err := p.appendNative(&input, cfg.Durability)
	runtime.KeepAlive(raw)
	if err != nil {
		return nil, err
	}
	return adoptText(result.owner), nil
}

// FeedMany encodes the entire slice before handing it to the pool.
func (p *Pool) FeedMany(values any, tags []string, durability Durability) ([]api.Receipt, error) {
	items := reflect.ValueOf(values)
	if items.Kind() != reflect.Array && items.Kind() != reflect.Slice {
		return nil, invalidArgumentError("batch values must be an array or slice")
	}
	count := items.Len()
	if count == 0 {
		return []api.Receipt{}, nil
	}
	spans := make([]C.pls_text_t, count)
	bodies := make([][]byte, count)
	var pinned runtime.Pinner
	defer pinned.Unpin()
	for index := range count {
		body, err := encodeBatchValue(items.Index(index), tags)
		if err != nil {
			return nil, err
		}
		pinned.Pin(&body[0])
		bodies[index] = body
		spans[index].data = (*C.uint8_t)(unsafe.Pointer(&body[0]))
		spans[index].len = C.size_t(len(body))
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return nil, closedError("pool")
	}
	options := C.pls_feed_options_t{struct_size: C.uint32_t(C.sizeof_pls_feed_options_t), durability: C.uint32_t(durability)}
	native := make([]C.pls_receipt_t, count)
	var nativeErr *C.pls_error_t
	status := C.pls_internal_pool_feed_many_json_messages(p.ptr, &spans[0], C.size_t(count), &options, &native[0], &nativeErr)
	runtime.KeepAlive(bodies)
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	receipts := make([]api.Receipt, count)
	for index, receipt := range native {
		receipts[index] = api.Receipt{
			Seq:  uint64(receipt.seq),
			Time: time.Unix(int64(receipt.time/1_000_000_000), int64(receipt.time%1_000_000_000)).UTC(),
		}
	}
	return receipts, nil
}

func encodeBatchValue(value reflect.Value, tags []string) ([]byte, error) {
	var input nativeInput
	defer input.pin.Unpin()
	if err := input.collect(value, ^uintptr(0), "", false, 1); err != nil {
		return nil, err
	}
	if err := input.tagValues(tags); err != nil {
		return nil, err
	}
	var tagSpans *C.pls_go_input_span_t
	if len(input.tags) > 0 {
		tagSpans = &input.tags[0]
	}
	result := C.pls_go_append_input(nil, &input.nodes[0], C.size_t(len(input.nodes)), tagSpans, C.size_t(len(input.tags)), 0)
	runtime.KeepAlive(input)
	if result.status != 0 {
		return nil, fromCError(result.error)
	}
	return adoptText(result.owner).JSON()
}

func (p *Pool) appendNative(input *nativeInput, durability Durability) (C.pls_go_input_result_t, error) {
	p.mu.Lock()
	if p.ptr == nil {
		p.mu.Unlock()
		return C.pls_go_input_result_t{}, closedError("pool")
	}
	var tags *C.pls_go_input_span_t
	if len(input.tags) > 0 {
		tags = &input.tags[0]
	}
	result := C.pls_go_append_input(p.ptr, &input.nodes[0], C.size_t(len(input.nodes)), tags, C.size_t(len(input.tags)), C.uint32_t(durability))
	p.mu.Unlock() // result owns its bytes independently of the pool
	runtime.KeepAlive(input)
	if result.status != 0 {
		return result, fromCError(result.error)
	}
	return result, nil
}
