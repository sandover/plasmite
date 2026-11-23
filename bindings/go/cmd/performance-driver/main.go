// A local live-load process using the public Go binding.
package main

import (
	"bufio"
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

type payload struct {
	Device  string `json:"device"`
	ID      *int64 `json:"id,omitempty"`
	Reading int    `json:"reading"`
}

func intArg(text string) int64 {
	value, err := strconv.ParseInt(text, 10, 64)
	if err != nil {
		log.Fatal(err)
	}
	return value
}

func writes(pool poolHandle, timer clock, ready string, args []string) (any, error) {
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
		identifier := current
		sequence, err := feed(pool, payload{Device: "roof", ID: &identifier, Reading: 21}, flush)
		if err != nil {
			return nil, err
		}
		written = append(written, [4]int64{current, int64(sequence), began, timer.now()})
	}
	return map[string]any{"scheduled": <-all, "written": written}, nil
}

func reads(pool poolHandle, timer clock, ready string, expected int64) (any, error) {
	next, closeReader, err := pull(pool)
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
		sequence, raw, err := next()
		if err != nil {
			if err == io.EOF {
				failure = "reader ended before sentinel"
			} else {
				failure = err.Error()
			}
			break
		}
		var fields map[string]json.RawMessage
		if err := json.Unmarshal(raw, &fields); err != nil {
			return nil, err
		}
		if len(fields) == 1 && string(fields["end"]) == "true" {
			break
		}
		var identifier *int64
		if len(fields) != 3 || string(fields["device"]) != `"roof"` ||
			string(fields["reading"]) != "21" || json.Unmarshal(fields["id"], &identifier) != nil || identifier == nil {
			return nil, fmt.Errorf("unexpected payload: %s", raw)
		}
		verified = append(verified, [3]int64{*identifier, int64(sequence), timer.now()})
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
	var result any
	switch role {
	case "read":
		result, err = reads(pool, timer, args[2], intArg(args[4]))
	case "write":
		result, err = writes(pool, timer, args[2], args[4:])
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
