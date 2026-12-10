package udp

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sandover/plasmite/bindings/go/v2/api"
	"github.com/sandover/plasmite/bindings/go/v2/internal/local"
)

func fetchStored(pool *local.Pool, seq uint64) (*api.Message, error) {
	reader, err := pool.Fetch(api.Since(seq))
	if err != nil {
		return nil, err
	}
	defer reader.Close()
	return reader.Next(context.Background())
}

const testPoolSizeBytes uint64 = 1024 * 1024

// Next calls Err after it holds the read lock and takes the native pointer.
type observedContext struct {
	context.Context
	entered chan struct{}
}

func (c observedContext) Err() error {
	select {
	case <-c.entered:
	default:
		close(c.entered)
	}
	return c.Context.Err()
}

func TestSDKSendsJSONAndForwardsAMessageThroughServer(t *testing.T) {
	repoRoot := repositoryRoot(t)
	binary := os.Getenv("PLASMITE_BIN")
	if binary == "" {
		binary = filepath.Join(repoRoot, "target", "debug", "plasmite")
	}
	if _, err := os.Stat(binary); err != nil {
		t.Skipf("Plasmite CLI is not built: %s", binary)
	}

	temp := t.TempDir()
	poolDir := filepath.Join(temp, "pools")
	home := filepath.Join(temp, "home")
	if err := os.MkdirAll(poolDir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(home, 0o755); err != nil {
		t.Fatal(err)
	}

	localClient, err := local.NewClient(poolDir)
	if err != nil {
		t.Fatalf("open local client: %v", err)
	}
	t.Cleanup(localClient.Close)
	localPool, err := localClient.CreatePool(local.PoolRefName("udp-sdk"), testPoolSizeBytes)
	if err != nil {
		t.Fatalf("create test pool: %v", err)
	}
	t.Cleanup(localPool.Close)
	original, err := localPool.Feed(map[string]any{
		"origin": "stored", "value": 7, "bytes": []byte{0, 255},
	}, []string{"source"})
	if err != nil {
		t.Fatalf("append original message: %v", err)
	}

	port, err := reserveUDPPort()
	if err != nil {
		t.Fatalf("reserve UDP port: %v", err)
	}
	ready := filepath.Join(temp, "server-ready")
	var stderr bytes.Buffer
	server := exec.Command(binary,
		"--dir", poolDir,
		"serve",
		"--bind", "127.0.0.1:0",
		"--remote-bind", "127.0.0.1:0",
		"--udp=127.0.0.1:"+port,
		"--udp-follow", "--ready-file", ready,
	)
	server.Env = append(os.Environ(),
		"HOME="+home,
		"APPDATA="+home,
		"XDG_CONFIG_HOME="+filepath.Join(home, ".config"),
	)
	server.Stderr = &stderr
	if err := server.Start(); err != nil {
		t.Fatalf("start server: %v", err)
	}
	exited := make(chan struct{})
	var serverErr error
	go func() {
		serverErr = server.Wait()
		close(exited)
	}()
	t.Cleanup(func() {
		select {
		case <-exited:
		default:
			_ = server.Process.Kill()
			<-exited
		}
	})

	deadline := time.Now().Add(10 * time.Second)
	for {
		if _, err := os.Stat(ready); err == nil {
			break
		}
		select {
		case <-exited:
			t.Fatalf("server exited before readiness: %v\n%s", serverErr, stderr.String())
		default:
		}
		if time.Now().After(deadline) {
			t.Fatalf("server did not become ready\n%s", stderr.String())
		}
		time.Sleep(20 * time.Millisecond)
	}

	udpClient, err := NewClient("udp://127.0.0.1:" + port)
	if err != nil {
		t.Fatalf("open UDP client: %v", err)
	}
	t.Cleanup(udpClient.Close)
	contents, err := os.ReadFile(filepath.Join(repoRoot, "tests", "fixtures", "conformance", "udp-source.json"))
	if err != nil {
		t.Fatal(err)
	}
	var sourceCase struct {
		Source         string   `json:"source"`
		InvalidSources []string `json:"invalid_sources"`
	}
	if err := json.Unmarshal(contents, &sourceCase); err != nil {
		t.Fatal(err)
	}
	for _, source := range sourceCase.InvalidSources {
		if _, err := udpClient.OpenPoolWithSource("udp-sdk", &source); !isUsage(err) {
			t.Fatalf("open with invalid source %q returned %v", source, err)
		}
	}
	udpPool, err := udpClient.OpenPoolWithSource("udp-sdk", &sourceCase.Source)
	if err != nil {
		t.Fatalf("open UDP pool: %v", err)
	}
	t.Cleanup(udpPool.Close)
	since := Since(original.Seq() + 1)
	follow, err := udpPool.Follow(since)
	if err != nil {
		t.Fatalf("open UDP follow: %v", err)
	}
	t.Cleanup(follow.Close)
	if err := udpPool.Feed(JSON(`{"origin":"json","value":8}`), []string{"sensor"}); err != nil {
		t.Fatalf("send JSON: %v", err)
	}
	fromJSON := nextFrame(t, follow).Message
	var jsonData map[string]any
	if err := fromJSON.Decode(&jsonData); err != nil {
		t.Fatalf("decode followed JSON: %v", err)
	}
	if jsonData["origin"] != "json" || jsonData["value"] != float64(8) {
		t.Fatalf("unexpected JSON message: %s", fromJSON.Data())
	}
	if got := fromJSON.Tags(); len(got) != 1 || got[0] != "sensor" {
		t.Fatalf("unexpected JSON tags: %#v", got)
	}
	if got := fromJSON.Source(); got != sourceCase.Source {
		t.Fatalf("unexpected JSON source: %q", got)
	}
	typedInput := map[string]any{"value": 9, "bytes": []byte{0, 255}, "text": "AP8="}
	if err := udpPool.Feed(typedInput, nil, api.WithDurability(api.DurabilityFlush)); !isUsage(err) {
		t.Fatalf("typed UDP feed with flush returned %v", err)
	}
	if err := udpPool.Feed(typedInput, []string{"typed"}); err != nil {
		t.Fatal(err)
	}
	typed := nextFrame(t, follow).Message
	if got := typed.Source(); got != sourceCase.Source {
		t.Fatalf("unexpected typed input source: %q", got)
	}
	if got := typed.Tags(); !slices.Equal(got, []string{"typed"}) {
		t.Fatalf("unexpected typed input tags: %v", got)
	}
	encoded, err := typed.JSON()
	if err != nil {
		t.Fatal(err)
	}
	var envelope struct {
		Meta struct{ Types map[string]string }
	}
	if err := json.Unmarshal(encoded, &envelope); err != nil {
		t.Fatal(err)
	}
	if types := envelope.Meta.Types; len(types) != 1 || types["/data/bytes"] != "bytes/base64" {
		t.Fatalf("typed UDP feed lost its byte marker or marked the plain string: %#v", types)
	}
	storedJSON, err := fetchStored(localPool, fromJSON.Seq())
	if err != nil {
		t.Fatalf("read stored JSON message: %v", err)
	}
	if !bytes.Equal(storedJSON.Data(), fromJSON.Data()) || fromJSON.Time() != storedJSON.Time() || fromJSON.Time().UnixNano() <= 1<<53 {
		t.Fatal("followed record changed its stored bytes or timestamp")
	}

	if err := udpPool.Feed(original, []string{}); !isUsage(err) {
		t.Fatalf("expected Usage for a tag override, got %v", err)
	}
	if err := udpPool.Feed(&api.Message{}, nil, api.WithDurability(api.DurabilityFlush)); !isUsage(err) ||
		!strings.Contains(err.Error(), "fast durability only") {
		t.Fatalf("forward with flush must reject durability before opening the message: %v", err)
	}
	if err := udpPool.Feed(original, nil); err != nil {
		t.Fatalf("forward message: %v", err)
	}
	forwarded := nextFrame(t, follow).Message
	var data, originalData map[string]any
	if err := forwarded.Decode(&data); err != nil {
		t.Fatal(err)
	}
	if err := original.Decode(&originalData); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(data, originalData) || !reflect.DeepEqual(forwarded.Tags(), original.Tags()) ||
		forwarded.Source() != original.Source() {
		t.Fatal("forwarded record differs from source")
	}
	exported, err := forwarded.JSON()
	if err != nil || !bytes.Contains(exported, []byte(`"/data/bytes":"bytes/base64"`)) {
		t.Fatalf("forwarded record lost its byte type: %s, %v", exported, err)
	}
	follow.Close()
	if !bytes.Equal(storedJSON.Data(), fromJSON.Data()) {
		t.Fatal("owned bytes changed after follow close")
	}

	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	largeStart := (uint64(1) << 53) + 1
	_, err = udpPool.Fetch(Since(largeStart))
	var usage *Error
	if !errors.As(err, &usage) || usage.Kind != api.ErrorUsage {
		t.Fatalf("future sequence must report Usage, got %v", err)
	}

	cancelFollow, err := udpPool.Follow()
	if err != nil {
		t.Fatalf("open cancellation follow: %v", err)
	}
	defer cancelFollow.Close()
	if _, err := cancelFollow.Next(ctx); err != nil {
		t.Fatalf("read opening progress: %v", err)
	}
	ctx, cancelWait := context.WithCancel(context.Background())
	defer cancelWait()
	observed := observedContext{ctx, make(chan struct{})}
	done := make(chan error, 1)
	go func() {
		_, err := cancelFollow.Next(observed)
		done <- err
	}()
	select {
	case <-observed.entered:
	case <-time.After(time.Second):
		t.Fatal("follow did not start reading")
	}
	overlap := make(chan error, 1)
	queued, cancelQueued := context.WithTimeout(context.Background(), 10*time.Millisecond)
	defer cancelQueued()
	go func() {
		_, err := cancelFollow.Next(queued)
		overlap <- err
	}()
	select {
	case err := <-overlap:
		if !errors.Is(err, context.DeadlineExceeded) {
			t.Fatalf("overlapping read: %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("overlapping read blocked")
	}
	cancelWait()
	select {
	case err := <-done:
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("canceled wait returned %v, want context.Canceled", err)
		}
	case <-time.After(time.Second):
		t.Fatal("canceled wait did not return promptly")
	}

	t.Run("concurrent close cancels a read and leaves the handle closed", func(t *testing.T) {
		follow, err := udpPool.Follow()
		if err != nil {
			t.Fatal(err)
		}
		defer follow.Close()
		ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
		defer cancel()
		if event, err := follow.Next(ctx); err != nil {
			t.Fatalf("read opening progress: %v", err)
		} else if _, ok := event.(*api.UDPProgress); !ok {
			t.Fatalf("expected opening progress, got %#v", event)
		}

		wait := observedContext{ctx, make(chan struct{})}
		read := make(chan error, 1)
		go func() {
			_, err := follow.Next(wait)
			read <- err
		}()
		select {
		case <-wait.entered:
		case <-ctx.Done():
			t.Fatal("follow did not start reading")
		}
		closed := make(chan struct{}, 2)
		for range 2 {
			go func() {
				follow.Close()
				closed <- struct{}{}
			}()
		}
		select {
		case err := <-read:
			if !errors.Is(err, context.Canceled) {
				t.Fatalf("close interrupted read with %v, want context.Canceled", err)
			}
		case <-ctx.Done():
			t.Fatal("close did not interrupt the read")
		}
		for range 2 {
			select {
			case <-closed:
			case <-ctx.Done():
				t.Fatal("close did not return")
			}
		}
		follow.Cancel()
		if _, err := follow.Next(context.Background()); !isUsage(err) {
			t.Fatalf("read after close returned %v, want ErrClosed", err)
		}
	})
}

func nextFrame(t *testing.T, follow *Follow) *api.UDPFrame {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	for {
		event, err := follow.Next(ctx)
		if err != nil {
			t.Fatalf("wait for UDP frame: %v", err)
		}
		if frame, ok := event.(*api.UDPFrame); ok {
			return frame
		}
	}
}

func reserveUDPPort() (string, error) {
	conn, err := net.ListenUDP("udp", &net.UDPAddr{IP: net.ParseIP("127.0.0.1")})
	if err != nil {
		return "", err
	}
	defer conn.Close()
	address, ok := conn.LocalAddr().(*net.UDPAddr)
	if !ok {
		return "", errors.New("UDP listener has an unexpected address type")
	}
	return strconv.Itoa(address.Port), nil
}

func repositoryRoot(t *testing.T) string {
	t.Helper()
	_, file, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("could not locate test source")
	}
	root := filepath.Clean(filepath.Join(filepath.Dir(file), "../../../.."))
	return root
}

func TestNativeFramesRetainArrivalOrderAndDuplicates(t *testing.T) {
	peer, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	defer peer.Close()
	const base uint64 = 1 << 53
	const timestamp uint64 = 1700000000000000001
	finished := make(chan error, 1)
	go func() {
		finished <- func() error {
			if err := peer.SetDeadline(time.Now().Add(3 * time.Second)); err != nil {
				return err
			}
			buffer := make([]byte, 4096)
			_, address, err := peer.ReadFromUDP(buffer)
			if err != nil {
				return err
			}
			id := append([]byte(nil), buffer[8:24]...)
			send := func(op byte, body []byte) error {
				packet := append([]byte{0, 'P', 'U', 'D', 'P', 2, op, 0}, id...)
				_, err := peer.WriteToUDP(append(packet, body...), address)
				return err
			}
			if err := send(3, []byte(`{"cookie":{"expires_ms":10000,"mac":"test-cookie"}}`)); err != nil {
				return err
			}
			if _, _, err := peer.ReadFromUDP(buffer); err != nil {
				return err
			}
			data := func(seq uint64) error {
				body := fmt.Sprintf(`{"seq":%d,"time":"2023-11-14T22:13:20.000000001Z","meta":{"tags":[],"types":{"/data/blob":"bytes/base64"}},"data":{"blob":"AP8=","exact":9223372036854775807,"negative":-0.0,"value":17}}`, seq)
				return send(7, []byte(body+"\n"))
			}
			progress := func(terminal bool) error {
				return send(4, []byte(fmt.Sprintf(`{"start_seq":%d,"next_seq":%d,"end_seq":%d,"lease_ms":30000,"terminal":%t}`, base+10, base+13, base+12, terminal)))
			}
			if err := data(base + 10); err != nil {
				return err
			}
			if err := progress(false); err != nil {
				return err
			}
			if err := send(5, []byte(fmt.Sprintf(`{"first":%d,"last":%d,"reason":"pressure"}`, base+11, base+11))); err != nil {
				return err
			}
			for _, seq := range []uint64{base + 12, base + 11, base + 12} {
				if err := data(seq); err != nil {
					return err
				}
			}
			return progress(true)
		}()
	}()
	client, err := NewClient("udp://" + peer.LocalAddr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	pool, err := client.OpenPool("sensors")
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	follow, err := pool.Fetch(Last(4))
	if err != nil {
		t.Fatal(err)
	}
	defer follow.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	var retained []*Message
	var sequences []uint64
	var skips []*Skip
	var progress []*Progress
	for {
		event, err := follow.Next(ctx)
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		switch event := event.(type) {
		case *Frame:
			message := event.Message
			sequences = append(sequences, message.Seq())
			if uint64(message.Time().UnixNano()) != timestamp {
				t.Fatal("message timestamp changed")
			}
			retained = append(retained, message)
		case *Skip:
			skips = append(skips, event)
		case *Progress:
			progress = append(progress, event)
		}
	}
	if !slices.Equal(sequences, []uint64{base + 10, base + 12, base + 11, base + 12}) {
		t.Fatalf("arrival order changed: %v", sequences)
	}
	if len(skips) != 1 || skips[0].First != base+11 || skips[0].Last != base+11 || skips[0].Reason != "pressure" {
		t.Fatalf("unexpected skips: %#v", skips)
	}
	if len(progress) != 2 || progress[0].NextSeq != base+13 || !progress[1].Terminal {
		t.Fatalf("unexpected progress: %#v", progress)
	}
	if err := <-finished; err != nil {
		t.Fatal(err)
	}
	follow.Close()
	pool.Close()
	client.Close()
	for _, view := range retained {
		var out struct {
			Value    int
			Exact    int64
			Negative float64
			Blob     []byte
		}
		if err := view.Decode(&out); err != nil || out.Value != 17 || out.Exact != math.MaxInt64 || !math.Signbit(out.Negative) || !bytes.Equal(out.Blob, []byte{0, 255}) {
			t.Fatalf("retained DATA changed: %+v %v", out, err)
		}
	}
}

func TestFollowCancelsAndClosesWhileIdle(t *testing.T) {
	peer, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	defer peer.Close()
	ready := make(chan error, 1)
	var subscriber *net.UDPAddr
	var subscription []byte
	go func() {
		buffer := make([]byte, 4096)
		n, address, e := peer.ReadFromUDP(buffer)
		if e != nil {
			ready <- e
			return
		}
		if n < 24 {
			ready <- fmt.Errorf("short request")
			return
		}
		subscriber = address
		subscription = append([]byte(nil), buffer[8:24]...)
		packet := append([]byte{0, 'P', 'U', 'D', 'P', 2, 4, 0}, buffer[8:24]...)
		_, e = peer.WriteToUDP(append(packet, []byte(`{"start_seq":1,"next_seq":1,"lease_ms":30000,"terminal":false}`)...), address)
		ready <- e
	}()
	client, err := NewClient("udp://" + peer.LocalAddr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	pool, err := client.OpenPool("idle")
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	follow, err := pool.Follow()
	if err != nil {
		t.Fatal(err)
	}
	defer follow.Close()
	if err = <-ready; err != nil {
		t.Fatal(err)
	}
	if _, err = follow.Next(context.Background()); err != nil {
		t.Fatal(err)
	} // opening progress
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Millisecond)
	defer cancel()
	if _, err = follow.Next(ctx); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("wrong timeout: %v", err)
	}
	packet := append([]byte{0, 'P', 'U', 'D', 'P', 2, 4, 0}, subscription...)
	if _, err := peer.WriteToUDP(append(packet, []byte(`{"start_seq":1,"next_seq":2,"lease_ms":30000,"terminal":false}`)...), subscriber); err != nil {
		t.Fatal(err)
	}
	resume, stop := context.WithTimeout(context.Background(), time.Second)
	defer stop()
	event, err := follow.Next(resume)
	if progress, ok := event.(*Progress); err != nil || !ok || progress.NextSeq != 2 {
		t.Fatalf("follow after timeout: %v, %v", event, err)
	}
	entered := make(chan struct{})
	done := make(chan error, 1)
	go func() {
		_, e := follow.Next(observedContext{Context: context.Background(), entered: entered})
		done <- e
	}()
	<-entered
	follow.Close()
	select {
	case err = <-done:
		if !errors.Is(err, context.Canceled) && !isUsage(err) {
			t.Fatalf("wrong close: %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("close blocked")
	}
}

func isUsage(err error) bool {
	var typed *api.Error
	return errors.As(err, &typed) && typed.Kind == api.ErrorUsage
}
