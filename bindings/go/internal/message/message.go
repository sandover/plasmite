// Package message holds immutable messages shared by the Go transports.
package message

import (
	"encoding/json"
	"errors"
	"slices"
	"sync"
	"time"
)

// Encoding reads an immutable message without changing its backing storage.
type Encoding interface {
	DataJSON() ([]byte, error)
	MetaJSON() ([]byte, error)
	Decode(any) error
}

type metadata struct {
	Tags   []string `json:"tags"`
	Sender string   `json:"sender,omitempty"`
	Source string   `json:"source,omitempty"`
}

type record struct {
	seq, time uint64
	raw       []byte
	encoding  Encoding

	dataOnce sync.Once
	data     json.RawMessage
	dataErr  error
	metaOnce sync.Once
	meta     metadata
	metaErr  error
}

// Message owns an immutable record and remains valid after its reader or pool
// closes. Copies of a Message share the record and its decoded data cache.
type Message struct{ record *record }

func New(seq, time uint64, raw []byte, encoding Encoding) *Message {
	return &Message{record: &record{seq: seq, time: time, raw: raw, encoding: encoding}}
}

func (m *Message) Seq() uint64 { return m.record.seq }

// Time returns the stored instant with nanosecond precision.
func (m *Message) Time() time.Time {
	return messageTime(m.record.time)
}

func messageTime(ns uint64) time.Time {
	const nsPerSecond = 1_000_000_000
	return time.Unix(int64(ns/nsPerSecond), int64(ns%nsPerSecond)).UTC()
}

// Lite3 is the former encoding used by internal compatibility paths.
type Lite3 []byte

func Binary(m *Message) ([]byte, error) {
	if m == nil || m.record == nil {
		return nil, errors.New("plasmite: empty message")
	}
	if encoded := Bytes(m); encoded != nil {
		return slices.Clone(encoded), nil
	}
	if encoder, ok := m.record.encoding.(interface{ Lite3Bytes() ([]byte, error) }); ok {
		return encoder.Lite3Bytes()
	}
	return nil, errors.New("plasmite: message has no binary representation")
}

// Bytes gives binding code a read-only borrow for forwarding.
func Bytes(m *Message) []byte {
	if m == nil || m.record == nil {
		return nil
	}
	return m.record.raw
}

func StoredEncoding(m *Message) Encoding {
	if m == nil || m.record == nil {
		return nil
	}
	return m.record.encoding
}

// Data returns the JSON object. The message formats the object once, on demand,
// and gives each caller a copy it can modify.
func (m *Message) Data() json.RawMessage {
	data, _ := m.record.dataJSON()
	return slices.Clone(data)
}

// Decode reads the data into a Go value through encoding/json-compatible rules.
func (m *Message) Decode(destination any) error {
	return m.record.encoding.Decode(destination)
}

func (m *Message) Tags() []string { return slices.Clone(m.record.metadata().Tags) }

// Sender is the name of the server access key that wrote this message, or empty
// for a write without a key.
func (m *Message) Sender() string { return m.record.metadata().Sender }

// Source is the process's declared label, or empty when none was supplied.
func (m *Message) Source() string { return m.record.metadata().Source }

func (r *record) dataJSON() (json.RawMessage, error) {
	r.dataOnce.Do(func() { r.data, r.dataErr = r.encoding.DataJSON() })
	return r.data, r.dataErr
}

func (r *record) metadata() metadata {
	r.metaOnce.Do(func() {
		var raw []byte
		raw, r.metaErr = r.encoding.MetaJSON()
		if r.metaErr == nil {
			r.metaErr = json.Unmarshal(raw, &r.meta)
		}
	})
	return r.meta
}

// MarshalJSON writes the standard message envelope, with a UTC timestamp.
func (m Message) MarshalJSON() ([]byte, error) {
	r := m.record
	if r == nil {
		return nil, errors.New("plasmite: empty message")
	}
	if envelope, ok := r.encoding.(interface{ JSON() ([]byte, error) }); ok {
		return envelope.JSON()
	}
	data, err := r.dataJSON()
	if err != nil {
		return nil, err
	}
	meta := r.metadata()
	if r.metaErr != nil {
		return nil, r.metaErr
	}
	instant := messageTime(r.time)
	return json.Marshal(struct {
		Seq  uint64          `json:"seq"`
		Time string          `json:"time"`
		Meta metadata        `json:"meta"`
		Data json.RawMessage `json:"data"`
	}{r.seq, instant.Format("2006-01-02T15:04:05.000000000Z"), meta, data})
}

// JSON returns a complete message envelope in JSON.
func (m Message) JSON() ([]byte, error) { return m.MarshalJSON() }

func (m Message) String() string {
	data, err := m.JSON()
	if err != nil {
		return err.Error()
	}
	return string(data)
}
