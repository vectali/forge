package assets_test

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"reflect"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	sdk "example.com/assets"
)

func newClient(t *testing.T, server *httptest.Server, options ...sdk.Option) *sdk.Client {
	t.Helper()
	options = append([]sdk.Option{sdk.WithBaseURL(server.URL + "/v1?tenant=example"), sdk.WithHTTPClient(server.Client())}, options...)
	client, err := sdk.NewClient(options...)
	if err != nil {
		t.Fatal(err)
	}
	return client
}

func TestJSONParametersAndModels(t *testing.T) {
	createdAt := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	details, err := sdk.NewDetailsFromVector(sdk.Vector{Kind: sdk.VectorKindVector, Width: 12})
	if err != nil {
		t.Fatal(err)
	}
	var calls atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		call := calls.Add(1)
		query := url.Values{
			"labels": {"first,part", "a & b"},
			"ids":    {"0,5"},
			"color":  {"red"},
			"tenant": {"example"},
		}
		switch call {
		case 1:
			query.Set("api_key", "query + key")
			if r.Header.Get("X-API-Key") != "header key" || r.Header.Get("Authorization") != "" {
				t.Errorf("first request authentication = %v", r.Header)
			}
		case 2:
			if r.Header.Get("Authorization") != "Bearer fallback" || r.Header.Get("X-API-Key") != "" {
				t.Errorf("fallback authentication = %v", r.Header)
			}
		}
		if r.Method != http.MethodPost || r.URL.Path != "/v1/assets" || !reflect.DeepEqual(r.URL.Query(), query) {
			t.Errorf("request = %s %s, want query %v", r.Method, r.URL, query)
		}
		if r.Header.Get("Content-Type") != "application/vnd.asset+json" || r.Header.Get("Idempotency-Key") != "operation-key" ||
			r.Header.Get("X-Client") != "custom" || r.Header.Get("Accept") != "application/json" {
			t.Errorf("request headers = %v", r.Header)
		}
		var fields map[string]json.RawMessage
		if err := json.NewDecoder(r.Body).Decode(&fields); err != nil {
			t.Error(err)
			w.WriteHeader(http.StatusBadRequest)
			return
		}
		for name, want := range map[string]string{
			"id": "9007199254740993", "active": "false", "status": `"needs-review"`,
			"created_at": `"2026-01-02T03:04:05Z"`, "data": `"AAH/"`, "label": "null",
			"counter": "12", "list": "[]", "odd,key": "null",
		} {
			if string(fields[name]) != want {
				t.Errorf("%s = %s, want %s", name, fields[name], want)
			}
		}
		if _, ok := fields["note"]; ok {
			t.Error("omitted note was sent")
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusCreated)
		w.Write([]byte(`{"id":9007199254740993,"active":false,"created_at":"2026-01-02T03:04:05Z","data":"AAH/","label":"asset","note":null,"status":"new-status","counter":72,"details":{"kind":"vector","width":12,"future":true}}`))
	}))
	defer server.Close()

	options := []sdk.Option{sdk.WithHeader("Idempotency-Key", "default"), sdk.WithHeader("X-Client", "custom"), sdk.WithAPIKey("HeaderKey", "header key")}
	request := sdk.AssetsCreateRequest{
		IdempotencyKey: sdk.Ptr("operation-key"),
		Labels:         sdk.Ptr([]string{"first,part", "a & b"}),
		IDs:            sdk.Ptr([]int64{0, 5}),
		Filter:         sdk.Ptr(map[string]string{"color": "red"}),
		Body: sdk.Asset{
			ID:                   9007199254740993,
			CreatedAt:            createdAt,
			Data:                 []byte{0, 1, 255},
			Label:                sdk.Null[string](),
			Details:              &details,
			List:                 sdk.Ptr([]string{}),
			OddKey:               sdk.Null[string](),
			Status:               sdk.Ptr(sdk.StatusNeedsReview),
			AdditionalProperties: map[string]int64{"counter": 12, "note": 99},
		},
	}
	client := newClient(t, server, append(options, sdk.WithAPIKey("QueryKey", "query + key"))...)
	result, err := client.Assets.Create(context.Background(), request)
	if err != nil {
		t.Fatal(err)
	}
	label, present := result.Label.Value()
	if !present || label != "asset" || !result.Note.IsNull() || result.OddKey.IsNull() ||
		result.ID != request.Body.ID || !result.CreatedAt.Equal(createdAt) || !bytes.Equal(result.Data, request.Body.Data) ||
		result.Status == nil || *result.Status != "new-status" || result.AdditionalProperties["counter"] != 72 {
		t.Fatalf("decoded model = %+v", result)
	}
	vec, err := result.Details.AsVector()
	if err != nil || vec.Width != 12 || !bytes.Contains([]byte(*result.Details), []byte(`"future":true`)) {
		t.Fatalf("decoded union = %+v, %v", vec, err)
	}
	if _, err := result.Details.AsRaster(); err == nil {
		t.Fatal("wrong discriminator accepted")
	}
	fallback := newClient(t, server, append(options, sdk.WithBearerToken("fallback"))...)
	if _, err := fallback.Assets.Create(context.Background(), request); err != nil {
		t.Fatal(err)
	}
}

type readerFunc func([]byte) (int, error)

func (f readerFunc) Read(p []byte) (int, error) { return f(p) }

func TestStreamingMultipart(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	first := bytes.Repeat([]byte{0, 255, 17, 200}, 8192)
	last := []byte{7, 0, 8}
	received := make(chan struct{})
	stream := io.MultiReader(bytes.NewReader(first), readerFunc(func([]byte) (int, error) {
		select {
		case <-received:
			return 0, io.EOF
		case <-ctx.Done():
			return 0, ctx.Err()
		}
	}), bytes.NewReader(last))
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.URL.Path != "/v1/files" || r.Header.Get("Authorization") != "Bearer upload" {
			t.Errorf("upload request = %s %s, headers %v", r.Method, r.URL, r.Header)
		}
		form, err := r.MultipartReader()
		if err != nil {
			t.Error(err)
			w.WriteHeader(http.StatusBadRequest)
			return
		}
		seen := map[string][]string{}
		for {
			part, err := form.NextPart()
			if err == io.EOF {
				break
			}
			if err != nil {
				t.Error(err)
				return
			}
			name := part.FormName()
			seen[name] = append(seen[name], part.Header.Get("Content-Type"))
			if name == "file" {
				chunk := make([]byte, 8192)
				_, err := io.ReadFull(part, chunk)
				close(received)
				tail, tailErr := io.ReadAll(part)
				if err != nil || tailErr != nil || part.FileName() != `a"b.png` ||
					!bytes.Equal(append(chunk, tail...), append(bytes.Clone(first), last...)) {
					t.Errorf("streamed file %q has wrong data: %v / %v", part.FileName(), err, tailErr)
				}
				continue
			}
			data, err := io.ReadAll(part)
			if err != nil {
				t.Error(err)
			}
			switch name {
			case "caption":
				if string(data) != "a file" {
					t.Errorf("caption = %q", data)
				}
			case "settings":
				if string(data) != `{"visible":false}` {
					t.Errorf("settings = %q", data)
				}
			case "extra_files":
				if part.FileName() == "" || !bytes.Equal(data, []byte{0, 255}) {
					t.Errorf("extra file = %q %v", part.FileName(), data)
				}
			case "thumbnail":
				if part.FileName() != "thumbnail.svg" || string(data) != "<svg/>" {
					t.Errorf("thumbnail = %q %v", part.FileName(), data)
				}
			}
		}
		want := map[string][]string{
			"caption": {"text/plain"}, "file": {"image/png"}, "extra_files": {"application/pdf", "application/octet-stream"},
			"thumbnail": {"image/svg+xml"}, "settings": {"application/json"},
		}
		if !reflect.DeepEqual(seen, want) {
			t.Errorf("multipart types = %v, want %v", seen, want)
		}
		w.WriteHeader(http.StatusNoContent)
	}))
	defer server.Close()

	client := newClient(t, server, sdk.WithBearerToken("upload"))
	result, err := client.Assets.Files.Upload(ctx, sdk.AssetsFilesUploadRequest{Body: sdk.AssetsFilesUploadBody{
		Caption: "a file",
		File:    sdk.File{Filename: `a"b.png`, Contents: stream},
		ExtraFiles: []sdk.File{
			sdk.NewFile("document.pdf", "", []byte{0, 255}),
			sdk.NewFile("raw.bin", "application/octet-stream", []byte{0, 255}),
		},
		Thumbnail: sdk.Ptr(sdk.NewFile("thumbnail.svg", "", []byte("<svg/>"))),
		Settings:  sdk.Ptr(map[string]bool{"visible": false}),
	}})
	if err != nil || result.StatusCode != http.StatusNoContent || result.Status2XX != nil {
		t.Fatalf("upload = %+v, %v", result, err)
	}
}

func TestBinaryErrorsAndRedirects(t *testing.T) {
	files := map[string]string{
		"svg": "image/svg+xml", "pdf": "application/pdf", "eps": "application/postscript",
		"dxf": "image/vnd.dxf", "raw": "application/octet-stream",
	}
	payload := []byte{0, 255, 128, '\r', '\n', 1}
	var followed atomic.Int32
	destination := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		followed.Add(1)
		w.Header().Set("Content-Type", "application/octet-stream")
		w.Write(payload)
	}))
	defer destination.Close()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/v1/health" {
			if r.Header.Get("Authorization") != "" {
				t.Error("credentials on public operation")
			}
			w.WriteHeader(http.StatusNoContent)
			return
		}
		if r.Header.Get("Authorization") != "Bearer token" {
			t.Errorf("missing bearer token on %s", r.URL)
		}
		id := strings.TrimPrefix(r.URL.EscapedPath(), "/v1/assets/")
		switch id {
		case "redirect":
			http.Redirect(w, r, destination.URL, http.StatusTemporaryRedirect)
		case "limit":
			w.Header().Set("Retry-After", "8")
			w.Header().Set("X-Request-Id", "req-42")
			w.WriteHeader(http.StatusTooManyRequests)
			w.Write([]byte(`{"code":"busy"}`))
		default:
			ext := strings.TrimPrefix(id, "a%2Fb%25%20")
			contentType, ok := files[ext]
			if !ok {
				t.Errorf("escaped path = %q", r.URL.EscapedPath())
				w.WriteHeader(http.StatusNotFound)
				return
			}
			if accept := r.Header.Get("Accept"); !strings.Contains(accept, contentType) {
				t.Errorf("Accept = %q, want %q", accept, contentType)
			}
			w.Header().Set("Content-Type", contentType)
			w.Header().Set("X-Checksum", "checksum")
			w.Write(payload)
		}
	}))
	defer server.Close()
	client := newClient(t, server, sdk.WithBearerToken("token"))
	ctx := context.Background()
	if err := client.Health(ctx); err != nil {
		t.Fatal(err)
	}
	for ext, contentType := range files {
		t.Run(ext, func(t *testing.T) {
			response, err := client.Assets.Files.Download(ctx, sdk.AssetsFilesDownloadRequest{AssetID: "a/b% " + ext})
			if err != nil {
				t.Fatal(err)
			}
			if !bytes.Equal(response.Body, payload) || response.ContentType != contentType ||
				response.Headers.Get("X-Checksum") != "checksum" || response.StatusCode != http.StatusOK {
				t.Fatalf("download = %+v", response)
			}
		})
	}
	_, err := client.Assets.Files.Download(ctx, sdk.AssetsFilesDownloadRequest{AssetID: "limit"})
	var apiErr *sdk.APIError
	var detail struct{ Code string }
	if !errors.As(err, &apiErr) || apiErr.StatusCode != http.StatusTooManyRequests ||
		apiErr.Headers.Get("Retry-After") != "8" || apiErr.Headers.Get("X-Request-Id") != "req-42" ||
		string(apiErr.Body) != `{"code":"busy"}` || apiErr.Decode(&detail) != nil || detail.Code != "busy" {
		t.Fatalf("error response = %#v, %v", apiErr, err)
	}
	redirect := sdk.AssetsFilesDownloadRequest{AssetID: "redirect"}
	_, err = client.Assets.Files.Download(ctx, redirect)
	if !errors.As(err, &apiErr) || apiErr.StatusCode != http.StatusTemporaryRedirect || followed.Load() != 0 {
		t.Fatalf("default redirect = %v, follow-ups = %d", err, followed.Load())
	}
	optIn := newClient(t, server, sdk.WithBearerToken("token"), sdk.WithRedirectPolicy(func(req *http.Request, via []*http.Request) error {
		if req.URL.String() != destination.URL || len(via) != 1 {
			return http.ErrUseLastResponse
		}
		req.Header.Del("Authorization")
		return nil
	}))
	response, err := optIn.Assets.Files.Download(ctx, redirect)
	if err != nil || !bytes.Equal(response.Body, payload) || followed.Load() != 1 {
		t.Fatalf("opt-in redirect = %v, %v", response, err)
	}
}

func TestMultipleMediaTypes(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		data, err := io.ReadAll(r.Body)
		if err != nil {
			t.Error(err)
		}
		switch r.Header.Get("Content-Type") {
		case "application/json":
			w.Header().Set("Content-Type", "application/vnd.receipt+json; charset=UTF-8")
			w.Write([]byte("false"))
		case "application/octet-stream":
			w.Header().Set("Content-Type", "application/pdf")
			w.Write(data)
		default:
			t.Errorf("unexpected media type %q", r.Header.Get("Content-Type"))
			w.WriteHeader(http.StatusBadRequest)
		}
	}))
	defer server.Close()
	client := newClient(t, server)
	ctx := context.Background()
	req := sdk.AssetsAlternateRequest{JSON: &sdk.Asset{}}
	first, err := client.Assets.Alternate(ctx, req)
	if err != nil || first.Status200ApplicationVndReceiptJSON == nil || *first.Status200ApplicationVndReceiptJSON || first.Status200 != nil {
		t.Fatalf("JSON result = %+v, %v", first, err)
	}
	raw := &sdk.RawRequest{Body: bytes.NewReader([]byte{0, 255}), ContentType: "application/octet-stream"}
	req.Raw = raw
	if _, err := client.Assets.Alternate(ctx, req); err == nil {
		t.Fatal("ambiguous request media type accepted")
	}
	result, err := client.Assets.Alternate(ctx, sdk.AssetsAlternateRequest{Raw: raw})
	if err != nil || !bytes.Equal(result.Body, []byte{0, 255}) || result.ContentType != "application/pdf" {
		t.Fatalf("raw result = %+v, %v", result, err)
	}
}

func TestClientTimeoutAndContext(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		<-r.Context().Done()
	}))
	defer server.Close()
	client := newClient(t, server, sdk.WithTimeout(20*time.Millisecond))
	if err := client.Health(context.Background()); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("timeout error = %v", err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if err := client.Health(ctx); !errors.Is(err, context.Canceled) {
		t.Fatalf("cancellation error = %v", err)
	}
	if server.Client().Timeout != 0 || server.Client().CheckRedirect != nil {
		t.Fatal("generated client modified the application's HTTP client")
	}
}
