// Read a stopped Plasmite plaintext pool using only the Go standard library.
package main

import (
	"bytes"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"hash/crc32"
	"io"
	"math"
	"os"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"
)

const (
	guideBytes    = 8192
	controlAt     = 16384
	controlSize   = 256
	checkpointAt  = 16960
	prefixBytes   = 168
	recordAlign   = 64
	minimumRecord = 256
	maxMessage    = 256 * 1024 * 1024
)

var castagnoli = crc32.MakeTable(crc32.Castagnoli)

type control struct {
	Kind       string `json:"kind"`
	Generation string `json:"generation"`
	Oldest     string `json:"oldest"`
	Newest     string `json:"newest"`
	Head       string `json:"head"`
	Tail       string `json:"tail"`
	Last       string `json:"last"`
	CRC        string `json:"crc32c"`
}

type prefix struct {
	Kind string `json:"kind"`
	Seq  string `json:"seq"`
	Time string `json:"time_ns"`
	Size string `json:"body_bytes"`
	Body string `json:"body_crc32c"`
	CRC  string `json:"header_crc32c"`
}

func decimal(value string) (uint64, error) {
	if len(value) == 20 && strings.Trim(value, "0123456789") == "" {
		return strconv.ParseUint(value, 10, 64)
	}
	return 0, fmt.Errorf("invalid decimal field %q", value)
}

func checksum(data []byte) string {
	return fmt.Sprintf("%08x", crc32.Checksum(data, castagnoli))
}

func checkedCRC(data []byte, key, stored string) bool {
	if len(stored) != 8 {
		return false
	}
	label := []byte(`"` + key + `":"` + stored + `"`)
	at := bytes.LastIndex(data, label)
	if at < 0 {
		return false
	}
	zeroed := bytes.Clone(data)
	start := at + len(label) - len(stored) - 1
	copy(zeroed[start:], "00000000")
	return checksum(zeroed) == stored
}

func readAt(file *os.File, at, width uint64) ([]byte, error) {
	data := make([]byte, int(width))
	_, err := file.ReadAt(data, int64(at))
	return data, err
}

func layout(file *os.File, size uint64) (base, end uint64, err error) {
	if size < 32_768 {
		return 0, 0, fmt.Errorf("pool is smaller than 32768 bytes")
	}
	guide, err := readAt(file, 0, guideBytes)
	if err != nil {
		return 0, 0, err
	}
	var fields map[string]json.RawMessage
	if err := strictJSON(guide, &fields); err != nil {
		return 0, 0, err
	}
	var name, id, crc string
	var required []string
	if json.Unmarshal(fields["format"], &name) != nil || name != "plasmite-text-2" ||
		json.Unmarshal(fields["pool_id"], &id) != nil || len(id) != 32 ||
		id != strings.ToLower(id) || json.Unmarshal(fields["crc32c"], &crc) != nil ||
		bytes.IndexByte(guide, '\n') != guideBytes-1 || !checkedCRC(guide, "crc32c", crc) {
		return 0, 0, fmt.Errorf("invalid guide or unsupported format")
	}
	if _, err := hex.DecodeString(id); err != nil {
		return 0, 0, fmt.Errorf("invalid pool identity")
	}
	if features, present := fields["requires"]; present &&
		(json.Unmarshal(features, &required) != nil || required == nil || len(required) != 0) {
		return 0, 0, fmt.Errorf("unsupported required feature")
	}
	const span = 32*minimumRecord + 128
	entries := (size-checkpointAt+span-1)/span + 1
	if entries > math.MaxUint32 {
		return 0, 0, fmt.Errorf("checkpoint table exceeds the format limit")
	}
	base = checkpointAt + entries*128
	ring := (size - base) / recordAlign * recordAlign
	for key, expected := range map[string]uint64{
		"file_bytes": size, "description_at": guideBytes, "description_bytes": guideBytes,
		"control_at": controlAt, "control_bytes": controlSize, "wake_at": 16896, "wake_word": 16920,
		"index_start": checkpointAt, "index_entries": entries, "entry_bytes": 128,
		"checkpoint_stride": 32, "ring_start": base, "ring_bytes": ring,
		"prefix_bytes": prefixBytes, "minimum_record_bytes": minimumRecord,
	} {
		var actual string
		if json.Unmarshal(fields[key], &actual) != nil || actual != fmt.Sprintf("%020d", expected) {
			return 0, 0, fmt.Errorf("invalid guide field %s", key)
		}
	}
	return base, base + ring, nil
}

type publication struct {
	generation, oldest, newest, head, tail, last uint64
}

func readControl(file *os.File, at, base, end uint64) (publication, error) {
	var pub publication
	data, err := readAt(file, at, controlSize)
	if err != nil {
		return pub, err
	}
	var fields control
	if err := json.Unmarshal(data, &fields); err != nil {
		return pub, err
	}
	canonical, err := json.Marshal(fields)
	if err != nil {
		return pub, err
	}
	if fields.Kind != "control" || !bytes.HasPrefix(data, canonical) ||
		data[len(data)-1] != '\n' || !spaces(data[len(canonical):len(data)-1]) ||
		!checkedCRC(data, "crc32c", fields.CRC) {
		return pub, fmt.Errorf("invalid control format or checksum")
	}
	for _, field := range []struct {
		text string
		to   *uint64
	}{
		{fields.Generation, &pub.generation}, {fields.Oldest, &pub.oldest},
		{fields.Newest, &pub.newest}, {fields.Head, &pub.head},
		{fields.Tail, &pub.tail}, {fields.Last, &pub.last},
	} {
		if *field.to, err = decimal(field.text); err != nil {
			return pub, err
		}
	}
	address := func(value uint64) bool {
		return value >= base && value < end && (value-base)%recordAlign == 0
	}
	if !address(pub.head) {
		return pub, fmt.Errorf("head outside ring")
	}
	if pub.oldest == 0 {
		if pub.tail != 0 || pub.last != 0 {
			return pub, fmt.Errorf("empty pool has retained addresses")
		}
	} else if pub.oldest > pub.newest || pub.newest-pub.oldest >= (end-base)/minimumRecord ||
		!address(pub.tail) || !address(pub.last) {
		return pub, fmt.Errorf("invalid retained range")
	}
	return pub, nil
}

func chooseControl(file *os.File, base, end uint64) (publication, bool, error) {
	left, leftErr := readControl(file, controlAt, base, end)
	right, rightErr := readControl(file, controlAt+controlSize, base, end)
	switch {
	case leftErr != nil && rightErr != nil:
		return publication{}, false, fmt.Errorf("no valid controls: %v; %v", leftErr, rightErr)
	case leftErr != nil:
		return right, true, nil
	case rightErr != nil:
		return left, true, nil
	case left == right:
		return left, false, nil
	case left.generation > right.generation && left.newest >= right.newest:
		return left, false, nil
	case right.generation > left.generation && right.newest >= left.newest:
		return right, false, nil
	default:
		return publication{}, false, fmt.Errorf("conflicting publication controls")
	}
}

func spaces(data []byte) bool {
	return len(bytes.Trim(data, " ")) == 0
}

func wrap(file *os.File, at, end uint64) (bool, error) {
	if at == end {
		return true, nil
	}
	first, err := readAt(file, at, 1)
	if err != nil || first[0] != ' ' {
		return false, err
	}
	for at < end {
		block, err := readAt(file, at, min(end-at, 65536))
		if err != nil {
			return false, err
		}
		if !spaces(block) {
			return false, fmt.Errorf("wrap contains extra bytes")
		}
		at += uint64(len(block))
	}
	return true, nil
}

func readRecord(file *os.File, at, end, seq uint64) (prefix, []byte, uint64, error) {
	var fields prefix
	bad := func(message string) (prefix, []byte, uint64, error) {
		return prefix{}, nil, 0, fmt.Errorf("%s", message)
	}
	if at >= end || end-at < minimumRecord {
		return bad("record begins outside the ring")
	}
	header, err := readAt(file, at, prefixBytes)
	if err != nil {
		return prefix{}, nil, 0, err
	}
	if json.Unmarshal(header, &fields) != nil {
		return bad("invalid record prefix")
	}
	normal, err := json.Marshal(fields)
	if err != nil || !bytes.Equal(normal, header) || fields.Kind != "message" ||
		fields.Seq != fmt.Sprintf("%020d", seq) || !checkedCRC(header, "header_crc32c", fields.CRC) {
		return bad("record header or checksum mismatch")
	}
	instant, err := decimal(fields.Time)
	size, sizeErr := decimal(fields.Size)
	if err != nil || sizeErr != nil || size == 0 || size > maxMessage {
		return bad("invalid record time or message size")
	}
	width := (prefixBytes + size + 2 + recordAlign - 1) / recordAlign * recordAlign
	if width > end-at {
		return bad("record extends past the ring")
	}
	lineAt := at + width - size - 1
	padding, err := readAt(file, at+prefixBytes, lineAt-at-prefixBytes)
	if err != nil || padding[len(padding)-1] != '\n' || !spaces(padding[:len(padding)-1]) {
		return bad("invalid integrity line ending")
	}
	line, err := readAt(file, lineAt, size+1)
	if err != nil || line[len(line)-1] != '\n' {
		return bad("invalid message line ending")
	}
	line = line[:size]
	stamp := time.Unix(int64(instant/1e9), int64(instant%1e9)).UTC().Format("2006-01-02T15:04:05.000000000Z")
	identity := []byte(fmt.Sprintf(`{"seq":%d,"time":"%s",`, seq, stamp))
	if !bytes.HasPrefix(line, identity) || !bytes.HasPrefix(line[len(identity):], []byte(`"meta":`)) ||
		bytes.IndexAny(line, "\r\n") >= 0 || checksum(line) != fields.Body {
		return bad("message identity or checksum mismatch")
	}
	body := append([]byte{'{'}, line[len(identity):]...)
	if err := checkMessage(body); err != nil {
		return prefix{}, nil, 0, err
	}
	return fields, body, at + width, nil
}

func strictJSON(raw []byte, into any) error {
	if !json.Valid(raw) || !utf8.Valid(raw) {
		return fmt.Errorf("invalid UTF-8 JSON")
	}
	// encoding/json replaces lone surrogates. Reject them before decoding.
	for i := 0; i < len(raw); i++ {
		if raw[i] != '\\' {
			continue
		}
		i++
		if raw[i] != 'u' {
			continue
		}
		n, _ := strconv.ParseUint(string(raw[i+1:i+5]), 16, 16)
		i += 4
		if n >= 0xd800 && n <= 0xdbff {
			if i+6 >= len(raw) || raw[i+1] != '\\' || raw[i+2] != 'u' {
				return fmt.Errorf("unpaired high surrogate")
			}
			low, _ := strconv.ParseUint(string(raw[i+3:i+7]), 16, 16)
			if low < 0xdc00 || low > 0xdfff {
				return fmt.Errorf("invalid surrogate pair")
			}
			i += 6
		} else if n >= 0xdc00 && n <= 0xdfff {
			return fmt.Errorf("unpaired low surrogate")
		}
	}
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	return decoder.Decode(into)
}

func checkValue(value any, depth int) error {
	switch value := value.(type) {
	case map[string]any:
		if depth == 32 {
			return fmt.Errorf("data exceeds 31 container levels")
		}
		for key, child := range value {
			if strings.ContainsRune(key, '\x00') {
				return fmt.Errorf("data key contains NUL")
			}
			if err := checkValue(child, depth+1); err != nil {
				return err
			}
		}
	case []any:
		if depth == 32 {
			return fmt.Errorf("data exceeds 31 container levels")
		}
		for _, child := range value {
			if err := checkValue(child, depth+1); err != nil {
				return err
			}
		}
	case json.Number:
		if strings.ContainsAny(string(value), ".eE") {
			if _, err := value.Float64(); err != nil {
				return fmt.Errorf("number exceeds finite binary64 range")
			}
		} else if _, err := value.Int64(); err != nil {
			return fmt.Errorf("integer exceeds signed 64-bit range")
		}
	}
	return nil
}

// Keep raw values here so only the envelope and metadata require unique keys.
type uniqueFields map[string]json.RawMessage

func (fields *uniqueFields) UnmarshalJSON(raw []byte) error {
	decoder := json.NewDecoder(bytes.NewReader(raw))
	if first, err := decoder.Token(); err != nil || first != json.Delim('{') {
		return fmt.Errorf("expected a JSON object")
	}
	*fields = make(uniqueFields)
	for decoder.More() {
		token, err := decoder.Token()
		if err != nil {
			return err
		}
		key := token.(string)
		if _, exists := (*fields)[key]; exists {
			return fmt.Errorf("duplicate field %q", key)
		}
		var value json.RawMessage
		if err := decoder.Decode(&value); err != nil {
			return err
		}
		(*fields)[key] = value
	}
	_, err := decoder.Token()
	return err
}

func checkMessage(raw []byte) error {
	var fields uniqueFields
	if err := strictJSON(raw, &fields); err != nil {
		return err
	}
	if len(fields) != 2 {
		return fmt.Errorf("invalid message body")
	}
	var metaFields uniqueFields
	if err := json.Unmarshal(fields["meta"], &metaFields); err != nil {
		return err
	}
	var meta map[string]any
	if err := json.Unmarshal(fields["meta"], &meta); err != nil {
		return err
	}
	var data map[string]any
	decoder := json.NewDecoder(bytes.NewReader(fields["data"]))
	decoder.UseNumber()
	if err := decoder.Decode(&data); err != nil || data == nil {
		return fmt.Errorf("invalid message data")
	}
	if tags, ok := meta["tags"].([]any); ok {
		for _, v := range tags {
			if _, ok := v.(string); !ok {
				return fmt.Errorf("tag must be a string")
			}
		}
	} else {
		return fmt.Errorf("message needs a tag array")
	}
	for key, value := range meta {
		switch key {
		case "tags":
		case "sender", "source":
			if _, ok := value.(string); !ok {
				return fmt.Errorf("%s must be a string", key)
			}
		case "types":
			markers, ok := value.(map[string]any)
			if !ok {
				return fmt.Errorf("types must be an object")
			}
			for pointer, kind := range markers {
				target, ok := pointerValue(data, pointer).(string)
				if !ok || kind != "bytes/base64" {
					return fmt.Errorf("invalid byte marker %q", pointer)
				}
				decoded, err := base64.StdEncoding.Strict().DecodeString(target)
				if err != nil || base64.StdEncoding.EncodeToString(decoded) != target {
					return fmt.Errorf("noncanonical Base64 at %q", pointer)
				}
			}
		default:
			return fmt.Errorf("unknown metadata field %q", key)
		}
	}
	return checkValue(data, 1)
}

func pointerValue(data map[string]any, pointer string) any {
	tail, ok := strings.CutPrefix(pointer, "/data/")
	if !ok {
		return nil
	}
	var value any = data
	for _, segment := range strings.Split(tail, "/") {
		key := strings.ReplaceAll(strings.ReplaceAll(segment, "~1", "/"), "~0", "~")
		if strings.ReplaceAll(strings.ReplaceAll(key, "~", "~0"), "/", "~1") != segment {
			return nil
		}
		switch container := value.(type) {
		case map[string]any:
			value = container[key]
		case []any:
			index, err := strconv.Atoi(key)
			if err != nil || index < 0 || index >= len(container) || strconv.Itoa(index) != key {
				return nil
			}
			value = container[index]
		default:
			return nil
		}
	}
	return value
}

func export(file *os.File, out io.Writer) (bool, error) {
	info, err := file.Stat()
	if err != nil {
		return false, err
	}
	base, end, err := layout(file, uint64(info.Size()))
	if err != nil {
		return false, err
	}
	control, degraded, err := chooseControl(file, base, end)
	if err != nil || control.oldest == 0 {
		return degraded, err
	}
	at, wrapped := control.tail, false
	for seq := control.oldest; ; seq++ {
		needWrap, err := wrap(file, at, end)
		if err != nil || needWrap && (wrapped || at == base) {
			return degraded, fmt.Errorf("invalid wrap before sequence %d", seq)
		}
		if needWrap {
			at, wrapped = base, true
		}
		fields, body, next, err := readRecord(file, at, end, seq)
		if err != nil {
			return degraded, fmt.Errorf("sequence %d at byte %d: %w", seq, at, err)
		}
		last := seq == control.newest
		if last && (at != control.last || next != control.head && (next != end || control.head != base)) {
			return degraded, fmt.Errorf("last record disagrees with the control")
		}
		if _, err := fmt.Fprintf(out, "{\"seq\":%q,\"time_ns\":%q,\"message\":%s}\n",
			fields.Seq, fields.Time, body); err != nil {
			return degraded, err
		}
		if last {
			return degraded, nil
		}
		at = next
	}
}

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: read_plaintext_pool STOPPED-POOL")
		os.Exit(1)
	}
	file, err := os.Open(os.Args[1])
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	degraded, err := export(file, os.Stdout)
	file.Close()
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	if degraded {
		fmt.Fprintln(os.Stderr, "only one valid control; newest published history is uncertain")
		os.Exit(2)
	}
}
