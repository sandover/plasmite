// Package plasmite opens local, HTTPS, and UDP pools.
package plasmite

import (
	"context"
	"io"
	"iter"
	"net/url"
	"strings"
	"time"

	"github.com/sandover/plasmite/bindings/go/v2/api"
	"github.com/sandover/plasmite/bindings/go/v2/internal/local"
	"github.com/sandover/plasmite/bindings/go/v2/internal/udp"
)

type (
	Error           = api.Error
	ErrorKind       = api.ErrorKind
	Message         = api.Message
	PoolInfo        = api.PoolInfo
	PoolDescription = api.PoolDescription
	UDPEvent        = api.UDPEvent
	UDPFrame        = api.UDPFrame
	UDPSkip         = api.UDPSkip
	UDPProgress     = api.UDPProgress
	OpenOption      = api.OpenOption
	CreateOption    = local.CreateOption
)

const (
	ErrorInternal        = api.ErrorInternal
	ErrorUsage           = api.ErrorUsage
	ErrorNotFound        = api.ErrorNotFound
	ErrorAlreadyExists   = api.ErrorAlreadyExists
	ErrorBusy            = api.ErrorBusy
	ErrorPermission      = api.ErrorPermission
	ErrorCorrupt         = api.ErrorCorrupt
	ErrorIO              = api.ErrorIO
	ErrorRetentionGap    = api.ErrorRetentionGap
	DefaultPoolSizeBytes = api.DefaultPoolSizeBytes
)

var (
	ErrInternal      = api.ErrInternal
	ErrUsage         = api.ErrUsage
	ErrNotFound      = api.ErrNotFound
	ErrAlreadyExists = api.ErrAlreadyExists
	ErrBusy          = api.ErrBusy
	ErrPermission    = api.ErrPermission
	ErrCorrupt       = api.ErrCorrupt
	ErrIO            = api.ErrIO
	ErrRetentionGap  = api.ErrRetentionGap
)

// Create opens an existing pool or creates a missing one with defaults.
var Create = api.Create(true)

// Source gives newly written messages a self-declared label.
func Source(name string) OpenOption {
	return func(cfg *api.OpenConfig) { cfg.Source = &name }
}

// Description supplies the purpose and example shown by Pool.Info.
func Description(description PoolDescription) CreateOption {
	return local.WithDescription(description)
}

func DefaultPoolDir() (string, error) { return local.DefaultPoolDir() }

// Client opens pools using a specific local pool directory.
type Client struct{ native *local.Client }

func NewClient(directory string) (*Client, error) {
	client, err := local.NewClient(directory)
	if err != nil {
		return nil, err
	}
	return &Client{native: client}, nil
}

func (c *Client) Close() error {
	if c != nil {
		c.native.Close()
	}
	return nil
}

// Open resolves a pool name in the default directory, a file path, or a URL.
func Open(ctx context.Context, ref string, options ...OpenOption) (*Pool, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if len(ref) >= len("udp://") && strings.EqualFold(ref[:len("udp://")], "udp://") {
		return openUDP(ref, options)
	}
	directory, err := DefaultPoolDir()
	if err != nil {
		return nil, err
	}
	client, err := NewClient(directory)
	if err != nil {
		return nil, err
	}
	defer client.Close()
	return client.Open(ctx, ref, options...)
}

// Open resolves a pool relative to the client directory or opens a URL.
func (c *Client) Open(ctx context.Context, ref string, options ...OpenOption) (*Pool, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if c == nil || c.native == nil {
		return nil, api.ClosedError("client")
	}
	if len(ref) >= len("udp://") && strings.EqualFold(ref[:len("udp://")], "udp://") {
		return openUDP(ref, options)
	}
	native, err := c.native.OpenPool(api.PoolRef(ref), options...)
	if err != nil {
		return nil, err
	}
	return &Pool{native: native}, nil
}

func openUDP(ref string, options []OpenOption) (*Pool, error) {
	var config api.OpenConfig
	for _, option := range options {
		option(&config)
	}
	if config.Create {
		return nil, api.InvalidArgumentError("UDP cannot create a pool")
	}
	if config.Source != nil {
		return nil, api.InvalidArgumentError("UDP does not support a source option")
	}
	address, err := url.Parse(ref)
	if err != nil || address.Hostname() == "" || address.Port() == "" ||
		address.User != nil || address.RawQuery != "" || address.ForceQuery || address.Fragment != "" {
		return nil, api.InvalidArgumentError("expected a UDP pool URL with port and pool name")
	}
	pool := strings.TrimPrefix(address.Path, "/")
	if pool == "" || strings.Contains(pool, "/") {
		return nil, api.InvalidArgumentError("expected one pool name in UDP URL")
	}
	client, err := udp.NewClient("udp://" + address.Host)
	if err != nil {
		return nil, err
	}
	defer client.Close()
	unreliable, err := client.OpenPool(pool)
	if err != nil {
		return nil, err
	}
	return &Pool{unreliable: unreliable}, nil
}

func (c *Client) CreatePool(ref string, sizeBytes uint64, options ...CreateOption) (*Pool, error) {
	native, err := c.native.CreatePool(api.PoolRef(ref), sizeBytes, options...)
	if err != nil {
		return nil, err
	}
	return &Pool{native: native}, nil
}

func (c *Client) ListPools() ([]PoolInfo, error) { return c.native.ListPools() }
func (c *Client) DeletePool(ref string) error    { return c.native.DeletePool(api.PoolRef(ref)) }

// Pool owns a native pool handle.
type Pool struct {
	native     *local.Pool
	unreliable *udp.Pool
}

func (p *Pool) Close() error {
	if p != nil {
		if p.unreliable != nil {
			p.unreliable.Close()
		} else {
			p.native.Close()
		}
	}
	return nil
}

func (p *Pool) Info() (PoolInfo, error) {
	if p.unreliable != nil {
		return PoolInfo{}, api.InvalidArgumentError("UDP does not support pool info")
	}
	return p.native.Info()
}

func (p *Pool) SetDescription(description PoolDescription) error {
	if p.unreliable != nil {
		return api.InvalidArgumentError("UDP does not support pool descriptions")
	}
	return p.native.SetDescription(description)
}

// FeedOption changes the tags or durability of a write.
type FeedOption interface{ applyFeed(*feedOptions) }

type feedOptions struct {
	tags       []string
	durability api.Durability
}

type Durability api.Durability

const (
	Fast  Durability = Durability(api.DurabilityFast)
	Flush Durability = Durability(api.DurabilityFlush)
)

func (option Durability) applyFeed(config *feedOptions) {
	config.durability = api.Durability(option)
}

type tagsOption []string

// Tags attaches tags to new data or selects messages that have all these tags.
func Tags(tags ...string) tagsOption { return tagsOption(tags) }

func (option tagsOption) applyFeed(config *feedOptions) {
	config.tags = append(config.tags, option...)
}

func (option tagsOption) read() api.ReadOption { return api.Tags(option...) }

// Receipt gives the sequence and time a pool assigned to a write.
type Receipt = api.Receipt

// Feed stores data and returns its receipt. A UDP send returns a zero Receipt.
func (p *Pool) Feed(ctx context.Context, value any, options ...FeedOption) (Receipt, error) {
	if err := ctx.Err(); err != nil {
		return Receipt{}, err
	}
	var config feedOptions
	for _, option := range options {
		option.applyFeed(&config)
	}
	var durability []api.FeedOption
	if config.durability != api.DurabilityFast {
		durability = append(durability, api.WithDurability(config.durability))
	}
	if p.unreliable != nil {
		return Receipt{}, p.unreliable.Feed(value, config.tags, durability...)
	}
	message, err := p.native.Feed(value, config.tags, durability...)
	if err != nil {
		return Receipt{}, err
	}
	return Receipt{Seq: message.Seq(), Time: message.Time()}, nil
}

// FeedMany publishes every value in the batch together.
func (p *Pool) FeedMany(ctx context.Context, values any, options ...FeedOption) ([]Receipt, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if p.unreliable != nil {
		return nil, api.InvalidArgumentError("UDP does not support batched feed")
	}
	var config feedOptions
	for _, option := range options {
		option.applyFeed(&config)
	}
	return p.native.FeedMany(values, config.tags, config.durability)
}

func (p *Pool) FeedJSON(ctx context.Context, value []byte, options ...FeedOption) (Receipt, error) {
	return p.Feed(ctx, api.JSON(value), options...)
}

// ReadOption selects a starting position or matching tags.
type ReadOption interface{ read() api.ReadOption }
type selection api.ReadOption

func (option selection) read() api.ReadOption { return api.ReadOption(option) }

func After(seq uint64) ReadOption                { return selection(api.After(seq)) }
func Since(seq uint64) ReadOption                { return selection(api.Since(seq)) }
func SinceTime(instant time.Time) ReadOption     { return selection(api.Since(instant)) }
func SinceAgo(duration time.Duration) ReadOption { return selection(api.Since(duration)) }
func Oldest() ReadOption                         { return selection(api.Since("oldest")) }
func Last(count uint64) ReadOption               { return selection(api.Last(count)) }

// Reader consumes messages in order from a bounded fetch or live follow.
type Reader struct {
	native     api.Reader
	unreliable *udp.Follow
	ctx        context.Context
	reading    chan struct{}
}

func (p *Pool) Follow(ctx context.Context, options ...ReadOption) (*Reader, error) {
	return p.openRead(ctx, false, options)
}

func (p *Pool) Fetch(ctx context.Context, options ...ReadOption) (*Reader, error) {
	return p.openRead(ctx, true, options)
}

func (p *Pool) openRead(ctx context.Context, finite bool, options []ReadOption) (*Reader, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	readOptions := make([]api.ReadOption, 0, len(options))
	for _, option := range options {
		readOptions = append(readOptions, option.read())
	}
	result := &Reader{ctx: ctx, reading: make(chan struct{}, 1)}
	var err error
	switch {
	case p.unreliable != nil && finite:
		result.unreliable, err = p.unreliable.Fetch(readOptions...)
	case p.unreliable != nil:
		result.unreliable, err = p.unreliable.Follow(readOptions...)
	case finite:
		result.native, err = p.native.Fetch(readOptions...)
	default:
		result.native, err = p.native.Follow(readOptions...)
	}
	if err != nil {
		return nil, err
	}
	return result, nil
}

func (r *Reader) Next(ctx context.Context) (*Message, error) {
	if r.unreliable == nil {
		return r.native.Next(ctx)
	}
	if err := r.beginUDPRead(); err != nil {
		return nil, err
	}
	defer func() { <-r.reading }()
	for {
		event, err := r.unreliable.Next(ctx)
		if err != nil {
			return nil, err
		}
		if frame, ok := event.(*UDPFrame); ok {
			return frame.Message, nil
		}
	}
}

// NextMany waits for one message, then returns up to max available messages.
func (r *Reader) NextMany(ctx context.Context, max int) ([]*Message, error) {
	if r.unreliable != nil {
		return nil, api.InvalidArgumentError("batched reads require an ordered reader")
	}
	return r.native.NextMany(ctx, max)
}

// NextEvent reads a received message, skip notice, or progress event on UDP.
func (r *Reader) NextEvent(ctx context.Context) (UDPEvent, error) {
	if r.unreliable == nil {
		return nil, api.InvalidArgumentError("transport events require a UDP reader")
	}
	if err := r.beginUDPRead(); err != nil {
		return nil, err
	}
	defer func() { <-r.reading }()
	return r.unreliable.Next(ctx)
}

func (r *Reader) beginUDPRead() error {
	select {
	case r.reading <- struct{}{}:
		return nil
	default:
		return &Error{Kind: ErrorBusy, Message: "another read is pending"}
	}
}

// All iterates through the reader using the context provided to Follow or Fetch.
// Stop iteration to leave the reader open at its next message.
func (r *Reader) All() iter.Seq2[Message, error] {
	return func(yield func(Message, error) bool) {
		for {
			value, err := r.Next(r.ctx)
			if err == io.EOF {
				return
			}
			if err != nil {
				yield(Message{}, err)
				return
			}
			if !yield(*value, nil) {
				return
			}
		}
	}
}

func (r *Reader) Close() error {
	if r != nil {
		if r.unreliable != nil {
			r.unreliable.Close()
		} else if r.native != nil {
			r.native.Close()
		}
	}
	return nil
}
