package local

import (
	"bytes"
	"encoding/json"
	"os"
	"os/exec"
	"reflect"
	"strings"
	"sync"
	"testing"
)

func TestLargeMessageDataKeepsFormattingAndReturnsACopy(t *testing.T) {
	pool := newTestPool(t, newTestClient(t), "large-data")
	text := strings.Repeat(`café\npipe\"quote\\slash `, 3500)
	for _, fixture := range []struct {
		name   string
		data   string
		borrow bool
	}{
		{"sorted", `{"id":-7,"log":"` + text + `","ok":true}`, true},
		{"unsorted", `{"log":"` + text + `","id":7}`, false},
		{"duplicate", `{"id":1,"id":2,"log":"` + text + `"}`, false},
		{"escaped key", `{"\u0069d":1,"log":"` + text + `"}`, false},
		{"unicode escape", `{"log":"` + text + `\u00e9"}`, false},
		{"float", `{"id":1.0,"log":"` + text + `"}`, false},
		{"nested", `{"id":[1],"log":"` + text + `"}`, false},
	} {
		t.Run(fixture.name, func(t *testing.T) {
			receiptJSON, err := pool.feedJSON([]byte(fixture.data), nil)
			if err != nil {
				t.Fatal(err)
			}
			var receipt struct{ Seq uint64 }
			if err := json.Unmarshal(receiptJSON, &receipt); err != nil {
				t.Fatal(err)
			}
			view, err := pool.getView(receipt.Seq)
			if err != nil {
				t.Fatal(err)
			}
			snapshot := view.text[view.dataStart : view.dataStart+view.dataLen]
			borrowed, err := view.ImmutableDataJSON()
			if err != nil {
				t.Fatal(err)
			}
			if got := &borrowed[0] == &snapshot[0]; got != fixture.borrow {
				t.Fatalf("borrowed snapshot = %v, want %v", got, fixture.borrow)
			}
			want, err := view.DataJSON()
			if err != nil {
				t.Fatal(err)
			}
			message := view.message()
			exported := message.Data()
			if !bytes.Equal(exported, want) {
				t.Fatal("public data export changed JSON formatting")
			}
			exported[0] = 'x'
			if !bytes.Equal(message.Data(), want) {
				t.Fatal("editing the export changed the cached message")
			}
		})
	}
}

func TestManagedViewRetainsSnapshotAndCopiesExports(t *testing.T) {
	client := newTestClient(t)
	pool := newTestPool(t, client, "views")
	original, err := pool.feedJSON([]byte(`{"sensor":"north","metrics":{"power":6,"power":7},"large":9223372036854775807,"zero":-0.0,"values":[1,null,"é"]}`), []string{"test"})
	if err != nil {
		t.Fatal(err)
	}
	var receipt struct{ Seq uint64 }
	if err = json.Unmarshal(original, &receipt); err != nil {
		t.Fatal(err)
	}
	view, err := pool.getView(receipt.Seq)
	if err != nil {
		t.Fatal(err)
	}
	selector, err := prepareSelector("/sensor", "/metrics/power", "/large", "/values/2", "/missing")
	if err != nil {
		t.Fatal(err)
	}
	defer selector.Close()
	values, err := selector.Read(view)
	if err != nil {
		t.Fatal(err)
	}
	if got, ok := values[0].String(); !ok || got != "north" {
		t.Fatalf("sensor %q %v", got, ok)
	}
	if got, ok := values[1].Int64(); !ok || got != 7 {
		t.Fatalf("power %d %v", got, ok)
	}
	if got, ok := values[2].Int64(); !ok || got != 9223372036854775807 {
		t.Fatalf("large %d %v", got, ok)
	}
	if got, ok := values[3].String(); !ok || got != "é" {
		t.Fatalf("Unicode %q %v", got, ok)
	}
	if values[4].Kind() != 0 {
		t.Fatal("missing value present")
	}
	detached, err := view.DataJSON()
	if err != nil {
		t.Fatal(err)
	}
	want := `{"large":9223372036854775807,"metrics":{"power":7},"sensor":"north","values":[1,null,"é"],"zero":-0.0}`
	if string(detached) != want {
		t.Fatalf("data JSON was %s, want %s", detached, want)
	}
	for i := range detached {
		detached[i] = 0
	}
	pool.Close()
	if _, err = pool.getView(receipt.Seq); !isUsage(err) {
		t.Fatalf("closed %v", err)
	}
	var decoded struct {
		Sensor  string
		Metrics struct{ Power int }
		Large   int64
		Values  []any
	}
	if err = view.Decode(&decoded); err != nil {
		t.Fatal(err)
	}
	if decoded.Sensor != "north" || decoded.Metrics.Power != 7 || decoded.Large != 9223372036854775807 {
		t.Fatalf("decoded %#v", decoded)
	}
	raw, err := view.JSON()
	if err != nil {
		t.Fatal(err)
	}
	var envelope struct {
		Seq  uint64
		Time string
		Meta struct{ Tags []string }
		Data map[string]json.RawMessage
	}
	if err = json.Unmarshal(raw, &envelope); err != nil {
		t.Fatalf("%s: %v", raw, err)
	}
	if envelope.Seq != view.Seq() || len(envelope.Meta.Tags) != 1 || envelope.Meta.Tags[0] != "test" || !strings.HasSuffix(envelope.Time, "Z") {
		t.Fatalf("envelope %#v", envelope)
	}
	if string(envelope.Data["zero"]) != "-0.0" {
		t.Fatalf("negative zero %s", envelope.Data["zero"])
	}
	raw[0] = 'x'
	if _, err = view.JSON(); err != nil {
		t.Fatal(err)
	}
	var sensor string
	if err = values[0].Decode(&sensor); err != nil || sensor != "north" {
		t.Fatalf("retained child %q %v", sensor, err)
	}
}

func TestManagedViewRetriesCapacityAndAllowsConcurrentReads(t *testing.T) {
	pool := newTestPool(t, newTestClient(t), "large-views")
	text := strings.Repeat("é", 40_000)
	receipt, err := pool.feedNativeReceipt(map[string]any{"text": text, "power": 7}, nil)
	if err != nil {
		t.Fatal(err)
	}
	view, err := pool.getView(receipt.Seq)
	if err != nil {
		t.Fatal(err)
	}
	selector, err := prepareSelector("/text", "/power")
	if err != nil {
		t.Fatal(err)
	}
	defer selector.Close()
	var group sync.WaitGroup
	for i := 0; i < 8; i++ {
		group.Add(1)
		go func() {
			defer group.Done()
			for j := 0; j < 20; j++ {
				values, err := selector.Read(view)
				if err != nil {
					t.Error(err)
					return
				}
				if got, ok := values[0].String(); !ok || got != text {
					t.Error("text mismatch")
					return
				}
			}
		}()
	}
	group.Wait()
	selector.Close()
	if _, err = selector.Read(view); !isUsage(err) {
		t.Fatalf("closed selector %v", err)
	}
}

type typedReading struct {
	Sensor  string `json:"sensor"`
	Metrics struct {
		Power int64 `json:"power"`
	} `json:"metrics"`
	Active bool    `json:"active"`
	Zero   float64 `json:"zero"`
}

func TestManagedViewTypedDecodeMatchesStandardJSON(t *testing.T) {
	checkTypedDecode(t, newTestPool(t, newTestClient(t), "typed-views"))
}

func TestPlaintextViewTypedDecodeMatchesStandardJSON(t *testing.T) {
	bin := os.Getenv("PLASMITE_BIN")
	if bin == "" {
		t.Skip("set PLASMITE_BIN to the local Plasmite executable")
	}
	dir := t.TempDir()
	if out, err := exec.Command(bin, "--dir", dir, "pool", "create", "typed").CombinedOutput(); err != nil {
		t.Fatalf("create plaintext pool: %v\n%s", err, out)
	}
	client, err := NewClient(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	pool, err := client.OpenPool("typed")
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	checkTypedDecode(t, pool)
}

func checkTypedDecode(t *testing.T, pool *Pool) {
	t.Helper()
	for _, text := range []string{
		`{"sensor":"north","metrics":{"power":9223372036854775807},"active":true,"zero":-0.0}`,
		`{"sensor":"north","SENSOR":"later","metrics":{"power":7},"zero":1}`,
		`{"sensor":"north","SENSOR":123,"metrics":{"power":7},"zero":1}`,
		`{"sensor":"north","METRICS":{"power":7},"metrics":{},"zero":1}`,
		`{"ſensor":"unicode","metrics":{"power":7},"zero":1}`,
		`{"sensor":"north","metrics":{"power":7},"zero":1,"extra":true}`,
		`{"sensor":"north","metrics":{},"zero":1}`,
		`{"sensor":null,"metrics":{"power":null},"zero":1}`,
		`{"sensor":"north","metrics":{"power":1.5},"zero":1}`,
		`{"sensor":"north","metrics":{"power":7},"zero":"bad"}`,
	} {
		receipt, err := pool.feedJSONReceipt([]byte(text), nil, DurabilityFast)
		if err != nil {
			t.Fatal(err)
		}
		view, err := pool.getView(receipt.Seq)
		if err != nil {
			t.Fatal(err)
		}
		raw, err := view.DataJSON()
		if err != nil {
			t.Fatal(err)
		}
		want, got := typedReading{Sensor: "keep"}, typedReading{Sensor: "keep"}
		want.Metrics.Power = 41
		got.Metrics.Power = 41
		wantErr := json.Unmarshal(raw, &want)
		gotErr := view.Decode(&got)
		if (wantErr == nil) != (gotErr == nil) || !reflect.DeepEqual(want, got) {
			t.Fatalf("%s: got %#v/%v want %#v/%v", raw, got, gotErr, want, wantErr)
		}
	}
	if planFor(reflect.TypeOf(typedReading{})) == nil {
		t.Fatal("ordinary nested struct has no direct plan")
	}
}

func TestManagedViewSelectsLastDuplicateField(t *testing.T) {
	pool := newTestPool(t, newTestClient(t), "duplicate-views")
	receipt, err := pool.feedJSONReceipt([]byte(`{"ab":1,"ab":2}`), nil, DurabilityFast)
	if err != nil {
		t.Fatal(err)
	}
	view, err := pool.getView(receipt.Seq)
	if err != nil {
		t.Fatal(err)
	}
	last, err := prepareSelector("/ab")
	if err != nil {
		t.Fatal(err)
	}
	defer last.Close()
	selected, err := last.Read(view)
	if err != nil {
		t.Fatal(err)
	}
	if n, ok := selected[0].Int64(); !ok || n != 2 {
		t.Fatalf("duplicate %d %v", n, ok)
	}
	json, err := view.DataJSON()
	if err != nil || string(json) != `{"ab":2}` {
		t.Fatalf("canonical %s %v", json, err)
	}
}

func TestManagedViewPartialASCIIAndCaseInsensitiveFieldsStayNative(t *testing.T) {
	pool := newTestPool(t, newTestClient(t), "partial-ascii")
	receipt, err := pool.feedNativeReceipt(map[string]any{"SENSOR": "north", "metrics": map[string]any{"POWER": 7, "unused": "ignore"}, "ignored": strings.Repeat("x", 64*1024)}, nil)
	if err != nil {
		t.Fatal(err)
	}
	view, err := pool.getView(receipt.Seq)
	if err != nil {
		t.Fatal(err)
	}
	result := typedReading{Zero: 23}
	handled, err := view.Data().decodeStruct(&result)
	if !handled || err != nil || result.Sensor != "north" || result.Metrics.Power != 7 || result.Zero != 23 {
		t.Fatalf("direct partial %#v %v %v", result, handled, err)
	}
	type ambiguous struct {
		First  string `json:"sensor"`
		Second string `json:"SENSOR"`
	}
	if planFor(reflect.TypeOf(ambiguous{})) != nil {
		t.Fatal("ambiguous field plan bypasses standard JSON")
	}
}
