package main

/*
#cgo CFLAGS: -I${SRCDIR}/../native
#cgo LDFLAGS: -L${SRCDIR}/../build -lscan -Wl,-rpath,${SRCDIR}/../build
#include "index.h"
*/
import "C"
import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"encoding/json/jsontext"
	"fmt"
	"io"
	"math"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"
	"unsafe"
)

var hookCalls int

type hooked int

func (v *hooked) UnmarshalJSON(raw []byte) error {
	hookCalls++
	var n int
	if e := json.Unmarshal(raw, &n); e != nil {
		return e
	}
	*v = hooked(n)
	return nil
}

type span struct{ Start, End int }
type fixture struct {
	Name, File string
	Queries    [][]string
}

var sink any

func must(err error) {
	if err != nil {
		panic(err)
	}
}
func require(ok bool) {
	if !ok {
		panic("check failed")
	}
}
func nativeCheck(raw []byte) error {
	var count C.size_t
	if len(raw) == 0 || C.ix_measure((*C.char)(unsafe.Pointer(&raw[0])), C.size_t(len(raw)), &count) != 0 {
		return fmt.Errorf("native invalid")
	}
	return nil
}

type scan struct {
	d     *jsontext.Decoder
	raw   []byte
	paths [][]string
	found []*span
	full  bool
}

func checkNumber(s string) error {
	if strings.ContainsAny(s, ".eE") || s == "-0" {
		f, e := strconv.ParseFloat(s, 64)
		if e != nil || math.IsNaN(f) || math.IsInf(f, 0) {
			return fmt.Errorf("float")
		}
		return nil
	}
	_, e := strconv.ParseInt(s, 10, 64)
	return e
}
func (s *scan) walk(depth, segment int, mask uint16) error {
	if mask != 0 {
		for i := range s.paths {
			if mask&(1<<i) != 0 {
				s.found[i] = nil
			}
		}
	}
	if !s.full && mask == 0 {
		_, e := s.d.ReadValue()
		return e
	}
	start := int(s.d.InputOffset())
	for start < len(s.raw) && strings.ContainsRune(" \r\n\t,:", rune(s.raw[start])) {
		start++
	}
	t, e := s.d.ReadToken()
	if e != nil {
		return e
	}
	kind := t.Kind()
	if kind == '{' || kind == '[' {
		if depth >= 32 {
			return fmt.Errorf("depth")
		}
		close := jsontext.Kind(']')
		if kind == '{' {
			close = '}'
		}
		ordinal := 0
		var wantedIndex [16]int
		for i := range s.paths {
			if mask&(1<<i) == 0 {
				continue
			}
			wantedIndex[i] = -1
			if segment < len(s.paths[i]) {
				wantedIndex[i], _ = strconv.Atoi(s.paths[i][segment])
				if strconv.Itoa(wantedIndex[i]) != s.paths[i][segment] {
					wantedIndex[i] = -1
				}
			}
		}
		for s.d.PeekKind() != close {
			key := ""
			if kind == '{' {
				k, e := s.d.ReadToken()
				if e != nil {
					return e
				}
				key = k.String()
				if strings.IndexByte(key, 0) >= 0 {
					return fmt.Errorf("NUL key")
				}
			}
			var matched uint16
			if mask != 0 {
				for i := range s.paths {
					if mask&(1<<i) != 0 && segment < len(s.paths[i]) && ((kind == '{' && key == s.paths[i][segment]) || (kind == '[' && ordinal == wantedIndex[i])) {
						matched |= 1 << i
					}
				}
			}
			if e := s.walk(depth+1, segment+1, matched); e != nil {
				return e
			}
			ordinal++
		}
		if _, e = s.d.ReadToken(); e != nil {
			return e
		}
	} else if kind == '0' && s.full {
		if e := checkNumber(t.String()); e != nil {
			return e
		}
	}
	if mask != 0 {
		for i := range s.paths {
			if mask&(1<<i) != 0 && segment == len(s.paths[i]) {
				s.found[i] = &span{start, int(s.d.InputOffset())}
			}
		}
	}
	return nil
}
func scanPlan(raw []byte, paths [][]string, full bool) ([]*span, error) {
	if len(paths) > 16 {
		panic("bounded probe plan")
	}
	d := jsontext.NewDecoder(bytes.NewBuffer(raw), jsontext.AllowDuplicateNames(true))
	if d.PeekKind() != '{' {
		return nil, fmt.Errorf("root")
	}
	s := scan{d: d, raw: raw, paths: paths, found: make([]*span, len(paths)), full: full}
	if e := s.walk(0, 0, uint16((uint32(1)<<len(paths))-1)); e != nil {
		return nil, e
	}
	if _, e := d.ReadToken(); e != io.EOF {
		return nil, fmt.Errorf("trailing: %v", e)
	}
	return s.found, nil
}
func scanGo(raw []byte, paths [][]string) ([]*span, error) { return scanPlan(raw, paths, true) }
func goCheck(raw []byte) error                             { _, e := scanGo(raw, nil); return e }

// The validator checks every byte first. Projection then skips unrequested
// values and retains only positions into the independent Go owner.
func project(raw []byte, path []string) *span {
	d := jsontext.NewDecoder(bytes.NewBuffer(raw), jsontext.AllowDuplicateNames(true))
	var walk func([]string) *span
	walk = func(wanted []string) *span {
		if len(wanted) == 0 {
			v, e := d.ReadValue()
			must(e)
			end := int(d.InputOffset())
			return &span{end - len(v), end}
		}
		t, e := d.ReadToken()
		must(e)
		if t.Kind() != '{' && t.Kind() != '[' {
			return nil
		}
		object := t.Kind() == '{'
		close := jsontext.Kind(']')
		if object {
			close = '}'
		}
		ordinal := 0
		var found *span
		for d.PeekKind() != close {
			key := strconv.Itoa(ordinal)
			ordinal++
			if object {
				k, e := d.ReadToken()
				must(e)
				key = k.String()
			}
			if key == wanted[0] {
				found = walk(wanted[1:])
			} else {
				_, e = d.ReadValue()
				must(e)
			}
		}
		_, e = d.ReadToken()
		must(e)
		return found
	}
	return walk(path)
}
func get(raw []byte, path []string) []byte {
	s := project(raw, path)
	if s == nil {
		return nil
	}
	return raw[s.Start:s.End]
}
func text(raw []byte) string { var s string; must(json.Unmarshal(raw, &s)); return s }
func checkEnvelope(raw []byte) error {
	spans, e := scanPlan(raw, metaPaths, false)
	if e != nil {
		return e
	}
	return envelopeSpans(raw, spans)
}

var metaPaths = [][]string{{"meta"}, {"data"}, {"meta", "tags"}, {"meta", "types"}}

func slice(raw []byte, s *span) []byte {
	if s == nil {
		return nil
	}
	return raw[s.Start:s.End]
}
func envelopeSpans(raw []byte, spans []*span) error {
	m, d, t := slice(raw, spans[0]), slice(raw, spans[1]), slice(raw, spans[2])
	if len(m) == 0 || m[0] != '{' || len(d) == 0 || d[0] != '{' || len(t) == 0 || t[0] != '[' {
		return fmt.Errorf("envelope")
	}
	var tags []json.RawMessage
	if e := json.Unmarshal(t, &tags); e != nil {
		return e
	}
	for _, tag := range tags {
		if len(tag) == 0 || tag[0] != '"' {
			return fmt.Errorf("tag")
		}
	}
	ty := slice(raw, spans[3])
	if len(ty) == 0 {
		return nil
	}
	if ty[0] != '{' {
		return fmt.Errorf("types")
	}
	var markers map[string]string
	if e := json.Unmarshal(ty, &markers); e != nil {
		return e
	}
	for p, kind := range markers {
		if kind != "bytes/base64" || !strings.HasPrefix(p, "/data/") {
			return fmt.Errorf("marker")
		}
		parts := strings.Split(p[1:], "/")
		for i, k := range parts {
			for at := 0; at < len(k); at++ {
				if k[at] == '~' {
					if at+1 >= len(k) || (k[at+1] != '0' && k[at+1] != '1') {
						return fmt.Errorf("pointer")
					}
					at++
				}
			}
			parts[i] = strings.ReplaceAll(strings.ReplaceAll(k, "~1", "/"), "~0", "~")
		}
		target := get(raw, parts)
		if len(target) == 0 || target[0] != '"' {
			return fmt.Errorf("target")
		}
		s := text(target)
		decoded, e := base64.StdEncoding.Strict().DecodeString(s)
		if e != nil || base64.StdEncoding.EncodeToString(decoded) != s {
			return fmt.Errorf("base64")
		}
	}
	return nil
}
func scalar(raw []byte) any {
	if len(raw) == 0 {
		panic("missing")
	}
	switch raw[0] {
	case '"':
		return text(raw)
	case 't':
		return true
	case 'f':
		return false
	case 'n':
		return nil
	}
	if bytes.ContainsAny(raw, ".eE") || string(raw) == "-0" {
		f, e := strconv.ParseFloat(string(raw), 64)
		must(e)
		return f
	}
	i, e := strconv.ParseInt(string(raw), 10, 64)
	must(e)
	return i
}
func values(raw []byte, spans []*span) []any {
	out := make([]any, len(spans))
	for i, s := range spans {
		require(s != nil)
		out[i] = scalar(slice(raw, s))
	}
	return out
}
func selected(raw []byte, paths [][]string) []any {
	spans, e := scanPlan(raw, paths, false)
	must(e)
	return values(raw, spans)
}
func preparePlan(paths [][]string) []C.probe_query {
	out := make([]C.probe_query, len(paths))
	for i, path := range paths {
		require(len(path) <= 32)
		out[i].depth = C.uint32_t(len(path))
		for d, k := range path {
			require(len(k) < 128)
			out[i].lengths[d] = C.uint32_t(len(k))
			idx, e := strconv.Atoi(k)
			out[i].indices[d] = C.uint32_t(0xffffffff)
			if e == nil && idx >= 0 && strconv.Itoa(idx) == k {
				out[i].indices[d] = C.uint32_t(idx)
			}
			copy(unsafe.Slice((*byte)(unsafe.Pointer(&out[i].names[d][0])), 128), k)
		}
	}
	return out
}
func nativePlan(raw []byte, plan []C.probe_query) ([]*span, error) {
	out := make([]C.probe_span, len(plan))
	if C.probe_select((*C.char)(unsafe.Pointer(&raw[0])), C.size_t(len(raw)), &plan[0], C.size_t(len(plan)), &out[0]) != 0 {
		return nil, fmt.Errorf("native projection")
	}
	spans := make([]*span, len(out))
	for i, v := range out {
		if v.found != 0 {
			spans[i] = &span{int(v.start), int(v.end)}
		}
	}
	return spans, nil
}
func tape(raw []byte, capacity int) (int, int, int) {
	tokens := make([]C.ix_token, capacity)
	var count C.size_t
	calls := 1
	code := C.ix_fill((*C.char)(unsafe.Pointer(&raw[0])), C.size_t(len(raw)), &tokens[0], C.size_t(len(tokens)), &count)
	if code == -2 {
		tokens = make([]C.ix_token, int(count))
		calls++
		code = C.ix_fill((*C.char)(unsafe.Pointer(&raw[0])), C.size_t(len(raw)), &tokens[0], C.size_t(len(tokens)), &count)
	}
	require(code == 0)
	runtime.KeepAlive(tokens)
	return int(count), len(tokens) * int(unsafe.Sizeof(tokens[0])), calls
}

type row struct {
	Fixture, Job                     string
	Trial, Iterations                int
	Ns, BytesPerOp, AllocationsPerOp float64
}

func measure(fn func() any) (float64, int) {
	for i := 0; i < 3; i++ {
		sink = fn()
	}
	n := 1
	for {
		start := time.Now()
		for i := 0; i < n; i++ {
			sink = fn()
		}
		elapsed := time.Since(start)
		if elapsed >= 20*time.Millisecond {
			return float64(elapsed.Nanoseconds()) / float64(n), n
		}
		n *= 2
	}
}
func main() {
	checks := 0
	valid := []string{`{"meta":{"tags":[]},"data":{"x":1,"x":2}}`, `{"meta":{"tags":[]},"data":{"x":{"a":1},"x":{"b":2}}}`, `{"meta":{"tags":[],"types":{"/data/b":"bytes/base64"}},"data":{"b":"AP8=","s":"AP8="}}`}
	bad := []string{`{"meta":{"tags":[]},"data":{"x":9223372036854775808,"x":1}}`, `{"meta":{"tags":[]},"data":{"x":"\ud800","x":1}}`, `{"meta":{"tags":[null]},"data":{}}`, `{"meta":{"tags":[],"types":{"/data/b":"bytes/base64"}},"data":{"b":"AB=="}}`}
	for _, check := range []func([]byte) error{goCheck, nativeCheck} {
		for _, s := range valid {
			raw := []byte(s)
			must(check(raw))
			must(checkEnvelope(raw))
			checks++
		}
		for _, s := range bad {
			raw := []byte(s)
			e := check(raw)
			if e == nil {
				e = checkEnvelope(raw)
			}
			require(e != nil)
			checks++
		}
	}
	require(get([]byte(valid[1]), []string{"data", "x", "a"}) == nil)
	require(string(get([]byte(valid[1]), []string{"data", "x", "b"})) == "2")
	checks += 2
	cp := preparePlan([][]string{{"data", "x", "a"}, {"data", "x", "b"}})
	sp, e := nativePlan([]byte(valid[1]), cp)
	must(e)
	require(sp[0] == nil && sp[1] != nil && string(slice([]byte(valid[1]), sp[1])) == "2")
	checks++
	// A standard typed decoder merges a repeated ancestor; the last span avoids it.
	var naive, winner struct{ X struct{ A, B int } }
	must(json.Unmarshal([]byte(`{"x":{"a":1},"x":{"b":2}}`), &naive))
	must(json.Unmarshal(get([]byte(valid[1]), []string{"data", "x"}), &winner.X))
	require(naive.X.A == 1 && winner.X.A == 0 && winner.X.B == 2)
	checks++

	hookPlan := preparePlan([][]string{{"data", "x"}})
	hookCalls = 0
	hs, err := nativePlan([]byte(valid[0]), hookPlan)
	must(err)
	var hv hooked
	must(json.Unmarshal(slice([]byte(valid[0]), hs[0]), &hv))
	require(hookCalls == 1 && hv == 2)
	checks++
	hookCalls = 0
	_, err = nativePlan([]byte(bad[0]), hookPlan)
	require(err != nil && hookCalls == 0)
	checks++
	br := []byte(valid[2])
	bs, err := nativePlan(br, preparePlan([][]string{{"data", "b"}, {"data", "s"}}))
	must(err)
	bv, e := base64.StdEncoding.Strict().DecodeString(text(slice(br, bs[0])))
	must(e)
	require(bytes.Equal(bv, []byte{0, 255}) && text(slice(br, bs[1])) == "AP8=")
	checks++
	var fixtures []fixture
	raw, e := os.ReadFile("../fixtures/manifest.json")
	must(e)
	must(json.Unmarshal(raw, &fixtures))
	var rows []row
	var tapes []map[string]any
	for _, f := range fixtures {
		if f.Name == "escaped" || f.Name == "mixed" || f.Name == "semantics" {
			continue
		}
		raw, e := os.ReadFile(filepath.Join("..", f.File))
		must(e)
		must(goCheck(raw))
		must(nativeCheck(raw))
		must(checkEnvelope(raw))
		checks++
		count, mem, calls := tape(raw, 128)
		tapes = append(tapes, map[string]any{"fixture": f.Name, "entries": count, "retained_index_bytes": mem, "fill_calls": calls})
		plan := append(append([][]string{}, metaPaths...), f.Queries...)
		cplan := preparePlan(plan)
		jobs := []struct {
			name string
			fn   func() any
		}{
			{"go/fused-selected", func() any {
				owner := append([]byte(nil), raw...)
				spans, e := scanPlan(owner, plan, true)
				must(e)
				must(envelopeSpans(owner, spans))
				return values(owner, spans[4:])
			}},
			{"native/checked-selected", func() any {
				owner := append([]byte(nil), raw...)
				must(nativeCheck(owner))
				spans, e := scanPlan(owner, plan, false)
				must(e)
				must(envelopeSpans(owner, spans))
				return values(owner, spans[4:])
			}},
			{"native/coarse-selected", func() any {
				owner := append([]byte(nil), raw...)
				spans, e := nativePlan(owner, cplan)
				must(e)
				must(envelopeSpans(owner, spans))
				return values(owner, spans[4:])
			}},
			{"native/full-tape", func() any {
				owner := append([]byte(nil), raw...)
				_, _, _ = tape(owner, 128)
				spans, e := scanPlan(owner, plan, false)
				must(e)
				must(envelopeSpans(owner, spans))
				return values(owner, spans[4:])
			}},
		}
		require(fmt.Sprint(jobs[0].fn()) == fmt.Sprint(jobs[1].fn()))
		require(fmt.Sprint(jobs[0].fn()) == fmt.Sprint(jobs[2].fn()))
		checks += 2
		// Keep each job's measured allocations outside its elapsed-time sample.
		for trial := 0; trial < 5; trial++ {
			for j := 0; j < len(jobs); j++ {
				at := j
				if trial%2 != 0 {
					at = len(jobs) - 1 - j
				}
				job := jobs[at]
				runtime.GC()
				ns, n := measure(job.fn)
				var before, after runtime.MemStats
				runtime.ReadMemStats(&before)
				for k := 0; k < 10; k++ {
					sink = job.fn()
				}
				runtime.ReadMemStats(&after)
				rows = append(rows, row{f.Name, job.name, trial, n, ns, float64(after.TotalAlloc-before.TotalAlloc) / 10, float64(after.Mallocs-before.Mallocs) / 10})
			}
		}
	}
	out := map[string]any{"runtime": runtime.Version(), "checks": checks, "rows": rows, "tapes": tapes, "limits": []string{"Go-specific capsule, no pool or network.", "Go fuses domain checks and positions; the native path uses a single shared Go projection after native validation. Both borrow jsontext input through bytes.Buffer.", "Full tape is a construction-cost control; it does not accelerate this control's selection.", "Byte conformance currently uses decode-and-reencode validation, excluded from timed ordinary fixtures."}}
	must(json.NewEncoder(os.Stdout).Encode(out))
}
