// Check the Python-generated artifact with Go's independent CRC32C library.
package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"hash/crc32"
	"os"
	"runtime"
	"strconv"
)

var table = crc32.MakeTable(crc32.Castagnoli)

func need(ok bool) {
	if !ok {
		panic("artifact check failed")
	}
}
func object(raw []byte) map[string]json.RawMessage {
	var out map[string]json.RawMessage
	need(json.Unmarshal(raw, &out) == nil)
	return out
}
func str(value json.RawMessage) string {
	var s string
	need(json.Unmarshal(value, &s) == nil)
	return s
}
func num(value json.RawMessage) int {
	v := str(value)
	need(len(v) == 20)
	for _, c := range v {
		need(c >= '0' && c <= '9')
	}
	n, e := strconv.ParseUint(v, 10, 64)
	need(e == nil && n <= uint64(^uint(0)>>1))
	return int(n)
}
func checksum(raw []byte, key string) {
	value := object(raw)
	saved := str(value[key])
	need(len(saved) == 8)
	need(fmt.Sprintf("%08x", crc32.Checksum([]byte("123456789"), table)) == "e3069283")
	pattern := []byte(`"` + key + `":"` + saved + `"`)
	at := bytes.Index(raw, pattern)
	need(at >= 0)
	normalized := append([]byte(nil), raw...)
	start := at + len(key) + 4
	copy(normalized[start:start+8], []byte("00000000"))
	need(fmt.Sprintf("%08x", crc32.Checksum(normalized, table)) == saved)
}
func main() {
	raw, e := os.ReadFile(os.Args[1])
	need(e == nil)
	g := object(raw[:8192])
	need(num(g["file_bytes"]) == len(raw) && num(g["control_bytes"]) == 256 && num(g["prefix_bytes"]) == 180)
	controls := []map[string]json.RawMessage{}
	for i := 0; i < 2; i++ {
		r := raw[8192+i*256 : 8192+(i+1)*256]
		checksum(r, "crc32c")
		controls = append(controls, object(r))
	}
	selected := controls[0]
	if num(controls[1]["generation"]) > num(selected["generation"]) {
		selected = controls[1]
	}
	start, size, n := num(g["ring_start"]), num(g["ring_bytes"]), num(g["index_entries"])
	need(start == 9280 && size == 23488 && n == 4 && num(g["index_start"]) == 8768)
	ringEnd := start + size
	at := num(selected["tail"])
	records := 0
	positions := map[int]int{}
	for seq := num(selected["oldest"]); seq <= num(selected["newest"]); seq++ {
		positions[seq] = at
		prefix := raw[at : at+180]
		stub := append(append([]byte(nil), prefix...), []byte("{}}")...)
		header := object(stub)
		// The CRC covers the unfinished prefix, not the appended parse stub.
		saved := str(header["header_crc32c"])
		zero := bytes.Replace(prefix, []byte(`"header_crc32c":"`+saved+`"`), []byte(`"header_crc32c":"00000000"`), 1)
		need(fmt.Sprintf("%08x", crc32.Checksum(zero, table)) == saved)
		need(num(header["seq"]) == seq)
		length := num(header["body_bytes"])
		body := raw[at+180 : at+180+length]
		need(fmt.Sprintf("%08x", crc32.Checksum(body, table)) == str(header["body_crc32c"]))
		value := object(body)
		data := object(value["data"])
		var repeated int
		need(json.Unmarshal(data["i"], &repeated) == nil && repeated == seq)
		width := 64 * ((180 + length + 2 + 63) / 64)
		need(bytes.Equal(raw[at+width-2:at+width], []byte("}\n")))
		need(len(bytes.Trim(raw[at+180+length:at+width-2], " ")) == 0)
		at += width
		if at == ringEnd {
			at = start
		}
		records++
	}
	need(at == num(selected["head"]))
	for i := 0; i < n; i++ {
		offset := 8768 + i*128
		r := raw[offset : offset+128]
		checksum(r, "crc32c")
		v := object(r)
		seq := num(v["seq"])
		if seq > 0 {
			need(positions[seq] == num(v["at"]) && (seq/32)%n == i)
		}
	}
	need(positions[128] == 31232 && positions[151] == 13632 && positions[180] == 21120)
	_, source, _, _ := runtime.Caller(0)
	code, e := os.ReadFile(source)
	need(e == nil)
	out := map[string]any{"records": records, "controls": 2, "checkpoints": n, "pool_sha256": fmt.Sprintf("%x", sha256.Sum256(raw)), "checker_sha256": fmt.Sprintf("%x", sha256.Sum256(code)), "runtime": runtime.Version(), "independent_crc32c": true}
	need(json.NewEncoder(os.Stdout).Encode(out) == nil)
}
