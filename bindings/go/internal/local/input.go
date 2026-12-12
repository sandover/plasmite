package local

/*
#include "borrowed.h"
*/
import "C"

import (
	"reflect"
	"runtime"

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
	result, err := p.appendValue(value, tags, false, options...)
	if err != nil {
		return nil, err
	}
	return adoptOwner(result.owner)
}

func (p *Pool) feedMessage(input *api.Message, tags []string, options ...FeedOption) (*messageView, error) {
	if p == nil {
		return nil, closedError("pool")
	}
	source, err := forwardSource(input, tags)
	if err != nil {
		return nil, err
	}
	return p.forwardText(source, api.ApplyFeedOptions(options...).Durability)
}

func forwardSource(input *api.Message, tags []string) (*messageView, error) {
	source, ok := message.StoredEncoding(input).(*messageView)
	if !ok || source.text == nil {
		return nil, invalidArgumentError("missing message")
	}
	if tags != nil {
		return nil, invalidArgumentError("cannot supply tags when forwarding a message")
	}
	return source, nil
}

// feedJSONView parses explicit JSON once under the strict integer-token policy.
func (p *Pool) feedJSONView(raw []byte, tags []string, options ...FeedOption) (*messageView, error) {
	if p == nil {
		return nil, closedError("pool")
	}
	input := nativeInput{}
	defer input.pin.Unpin()
	if len(options) > 0 {
		// A caller-supplied option can close over the input slice.
		raw = append([]byte(nil), raw...)
	}
	index := input.add(^uintptr(0), "", false, 1, inputJSON)
	input.nodes[index].text = input.bytes(raw)
	cfg := api.ApplyFeedOptions(options...)
	if err := input.tagValues(tags); err != nil {
		return nil, err
	}
	result, err := p.appendNative(&input, cfg.Durability, false)
	runtime.KeepAlive(raw)
	if err != nil {
		return nil, err
	}
	return adoptOwner(result.owner)
}

// FeedMany captures the entire slice before handing it to the pool.
func (p *Pool) FeedMany(values any, tags []string, durability Durability) ([]api.Receipt, error) {
	items := reflect.ValueOf(values)
	if items.Kind() != reflect.Array && items.Kind() != reflect.Slice {
		return nil, invalidArgumentError("batch values must be an array or slice")
	}
	count := items.Len()
	if count == 0 {
		return []api.Receipt{}, nil
	}
	builders := make([]*C.pls_builder_t, 0, count)
	defer func() {
		for _, builder := range builders {
			C.pls_builder_free(builder)
		}
	}()
	for index := range count {
		builder, err := captureBatchValue(items.Index(index), tags)
		if err != nil {
			return nil, err
		}
		builders = append(builders, builder)
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ptr == nil {
		return nil, closedError("pool")
	}
	options := C.pls_feed_options_t{struct_size: C.uint32_t(C.sizeof_pls_feed_options_t), durability: C.uint32_t(durability)}
	native := make([]C.pls_feed_receipt_t, count)
	var nativeErr *C.pls_error_t
	status := C.pls_internal_pool_feed_many_builders(p.ptr, &builders[0], C.size_t(count), &options, &native[0], &nativeErr)
	if status != 0 {
		return nil, fromCError(nativeErr)
	}
	receipts := make([]api.Receipt, count)
	for index, receipt := range native {
		receipts[index] = makeReceipt(uint64(receipt.seq), uint64(receipt.time))
	}
	return receipts, nil
}

func captureBatchValue(value reflect.Value, tags []string) (*C.pls_builder_t, error) {
	// A Message marshals its entire envelope, which would nest it under data.
	switch value.Interface().(type) {
	case api.Message, *api.Message:
		return nil, invalidArgumentError("use Feed to forward a message")
	}
	var input nativeInput
	defer input.pin.Unpin()
	tagSpans, err := input.collectTaggedValue(value, tags)
	if err != nil {
		return nil, err
	}
	result := C.pls_go_capture_input(&input.nodes[0], C.size_t(len(input.nodes)), tagSpans, C.size_t(len(input.tags)))
	runtime.KeepAlive(input)
	if result.status != 0 {
		return nil, fromCError(result.error)
	}
	return result.builder, nil
}

func (in *nativeInput) collectTaggedValue(value reflect.Value, tags []string) (*C.pls_go_input_span_t, error) {
	if err := in.collect(value, ^uintptr(0), "", false, 1); err != nil {
		return nil, err
	}
	if err := in.tagValues(tags); err != nil {
		return nil, err
	}
	if len(in.tags) > 0 {
		return &in.tags[0], nil
	}
	return nil, nil
}

func (p *Pool) appendValue(value any, tags []string, receiptOnly bool, options ...FeedOption) (C.pls_go_input_result_t, error) {
	input := nativeInput{}
	defer input.pin.Unpin()
	if err := input.collect(reflect.ValueOf(value), ^uintptr(0), "", false, 1); err != nil {
		return C.pls_go_input_result_t{}, err
	}
	cfg := api.ApplyFeedOptions(options...)
	if err := input.tagValues(tags); err != nil {
		return C.pls_go_input_result_t{}, err
	}
	result, err := p.appendNative(&input, cfg.Durability, receiptOnly)
	runtime.KeepAlive(value)
	return result, err
}

func (p *Pool) appendNative(input *nativeInput, durability Durability, receiptOnly bool) (C.pls_go_input_result_t, error) {
	p.mu.Lock()
	if p.ptr == nil {
		p.mu.Unlock()
		return C.pls_go_input_result_t{}, closedError("pool")
	}
	var tags *C.pls_go_input_span_t
	if len(input.tags) > 0 {
		tags = &input.tags[0]
	}
	result := C.pls_go_append_input(p.ptr, &input.nodes[0], C.size_t(len(input.nodes)), tags, C.size_t(len(input.tags)), C.uint32_t(durability), C.bool(receiptOnly))
	p.mu.Unlock() // result owns its bytes independently of the pool
	runtime.KeepAlive(input)
	if result.status != 0 {
		return result, fromCError(result.error)
	}
	return result, nil
}
