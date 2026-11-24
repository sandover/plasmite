// A local live-load process using the public Go binding.
package main

import (
	"bufio"
	"bytes"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"os"
	"runtime"
	"strconv"
	"time"
)

const warmupID = 9007199254740991

type clock struct {
	start time.Time
}

func (c clock) now() int64 { return c.start.UnixNano() + time.Since(c.start).Nanoseconds() }

func (c clock) waitFor(due int64) {
	for {
		delay := due - c.now()
		if delay <= 0 {
			return
		}
		if delay > 60_000 {
			time.Sleep(time.Duration(delay - 50_000))
		}
	}
}

type reading struct {
	Device  string `json:"device"`
	ID      *int64 `json:"id,omitempty"`
	Reading int    `json:"reading"`
}

type fixture struct {
	name string
	text string
	raw  []byte
}

func loadFixture() (fixture, error) {
	name := os.Getenv("PLASMITE_BENCH_FIXTURE")
	switch name {
	case "", "small-json":
		return fixture{name: "small-json"}, nil
	case "agent-diff":
		raw, err := os.ReadFile(os.Getenv("PLASMITE_BENCH_DIFF"))
		return fixture{name: name, text: string(raw)}, err
	case "small-binary", "image", "small-native-bytes", "image-native-bytes":
		raw, err := os.ReadFile(os.Getenv("PLASMITE_BENCH_BYTES"))
		if err != nil {
			return fixture{}, err
		}
		if name == "small-native-bytes" || name == "image-native-bytes" {
			return fixture{name: name, raw: raw}, nil
		}
		return fixture{name: name, text: base64.StdEncoding.EncodeToString(raw)}, nil
	default:
		return fixture{}, fmt.Errorf("unknown benchmark fixture: %s", name)
	}
}

type nativePayload struct {
	ID    int64  `json:"id"`
	Bytes []byte `json:"bytes"`
}

func (f fixture) data(id int64) any {
	switch f.name {
	case "small-json":
		return reading{Device: "roof", ID: &id, Reading: 21}
	case "agent-diff":
		return struct {
			ID   int64  `json:"id"`
			Path string `json:"path"`
			Diff string `json:"diff"`
		}{id, "service/checks.py", f.text}
	case "small-binary", "image":
		return struct {
			ID       int64  `json:"id"`
			Encoding string `json:"encoding"`
			Bytes    string `json:"bytes"`
		}{id, "base64", f.text}
	default:
		return nativePayload{id, f.raw}
	}
}

type nativeRead struct {
	ID    int64  `json:"id"`
	Bytes []byte `json:"bytes"`
	End   bool   `json:"end"`
}

func (f fixture) checkNative(data nativeRead) (*int64, error) {
	if data.End && data.ID == -1 && data.Bytes == nil {
		return nil, nil
	}
	if data.ID < 0 || data.End || !bytes.Equal(data.Bytes, f.raw) {
		return nil, errors.New("invalid native bytes fixture payload")
	}
	return &data.ID, nil
}

var errInvalidFixture = errors.New("invalid JSON fixture payload")

func (f fixture) checkJSON(raw []byte) (*int64, error) {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(raw, &fields); err != nil {
		return nil, err
	}
	if len(fields) == 1 && string(fields["end"]) == "true" {
		return nil, nil
	}
	var id *int64
	if len(fields) != 3 || json.Unmarshal(fields["id"], &id) != nil || id == nil || *id < 0 {
		return nil, errInvalidFixture
	}
	switch {
	case f.name == "small-json" || *id == warmupID:
		if string(fields["device"]) != `"roof"` || string(fields["reading"]) != "21" {
			return nil, errInvalidFixture
		}
	case f.name == "agent-diff":
		var diff string
		if string(fields["path"]) != `"service/checks.py"` ||
			json.Unmarshal(fields["diff"], &diff) != nil || diff != f.text {
			return nil, errInvalidFixture
		}
	default:
		var text string
		if string(fields["encoding"]) != `"base64"` ||
			json.Unmarshal(fields["bytes"], &text) != nil || text != f.text {
			return nil, errInvalidFixture
		}
	}
	return id, nil
}

func intArg(text string) int64 {
	value, err := strconv.ParseInt(text, 10, 64)
	if err != nil {
		log.Fatal(err)
	}
	return value
}

func writes(pool poolHandle, timer clock, ready string, args []string, fixture fixture) (any, error) {
	id, writers := intArg(args[0]), intArg(args[1])
	rate, count := intArg(args[2]), intArg(args[2])*intArg(args[3])
	flush := args[4] == "flush"
	if err := os.WriteFile(ready, nil, 0600); err != nil {
		return nil, err
	}
	input := bufio.NewScanner(os.Stdin)
	if !input.Scan() {
		return nil, errors.New("missing schedule start time")
	}
	epoch := intArg(input.Text())
	queue := make(chan int64, 1024)
	all := make(chan [][4]any, 1)
	go func() {
		assigned := (count + writers - id - 1) / writers
		scheduled := make([][4]any, 0, assigned)
		for current := id; current < count; current += writers {
			due := epoch + current*1_000_000_000/rate
			timer.waitFor(due)
			queued := timer.now()
			admitted := false
			select {
			case queue <- current:
				admitted = true
			default:
			}
			scheduled = append(scheduled, [4]any{current, due, queued, admitted})
		}
		close(queue)
		all <- scheduled
	}()
	written := make([][4]int64, 0, (count+writers-id-1)/writers)
	for current := range queue {
		began := timer.now()
		sequence, err := feed(pool, fixture.data(current), flush)
		if err != nil {
			return nil, err
		}
		written = append(written, [4]int64{current, int64(sequence), began, timer.now()})
	}
	return map[string]any{"scheduled": <-all, "written": written}, nil
}

func reads(pool poolHandle, timer clock, ready string, expected int64, fixture fixture) (any, error) {
	next, closeReader, err := pull(pool, fixture)
	if err != nil {
		return nil, err
	}
	defer closeReader()
	if err := os.WriteFile(ready, nil, 0600); err != nil {
		return nil, err
	}
	verified := make([][3]int64, 0, expected)
	failure := ""
	for {
		sequence, identifier, err := next()
		if err != nil {
			if err == io.EOF {
				failure = "reader ended before sentinel"
			} else {
				failure = err.Error()
			}
			break
		}
		if identifier == nil {
			break
		}
		if *identifier != warmupID {
			verified = append(verified, [3]int64{*identifier, int64(sequence), timer.now()})
		}
	}
	return map[string]any{"verified": verified, "error": failure}, nil
}

func run(args []string) error {
	timer := clock{start: time.Now()}
	pool, err := open(args[1])
	if err != nil {
		return err
	}
	defer closePool(pool)
	role := args[0]
	if role == "finish" {
		_, err := feed(pool, map[string]bool{"end": true}, false)
		return err
	}
	fixture, err := loadFixture()
	if err != nil {
		return err
	}
	if fixture.raw != nil && !supportsNativeBytes {
		return errors.New("the 1.3 driver accepts JSON only")
	}
	var result any
	switch role {
	case "read":
		result, err = reads(pool, timer, args[2], intArg(args[4]), fixture)
	case "write":
		result, err = writes(pool, timer, args[2], args[4:], fixture)
	default:
		return fmt.Errorf("unknown role: %s", role)
	}
	if err != nil {
		return err
	}
	data, err := json.Marshal(result)
	if err != nil {
		return err
	}
	return os.WriteFile(args[3], data, 0600)
}

func main() {
	if len(os.Args) == 2 && os.Args[1] == "--version" {
		fmt.Println(runtime.Version())
		return
	}
	if err := run(os.Args[1:]); err != nil {
		log.Fatal(err)
	}
}
