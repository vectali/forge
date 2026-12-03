package sdk

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"net/http"
	"net/url"
	"strings"
	"time"
)

type transport struct {
	base        *url.URL
	http        http.Client
	headers     http.Header
	credentials map[string]string
	bearer      string
}

type config struct {
	base        string
	http        *http.Client
	headers     http.Header
	credentials map[string]string
	bearer      string
	timeout     *time.Duration
	redirect    func(*http.Request, []*http.Request) error
}

// Option configures a client at construction.
type Option func(*config)

// WithBaseURL overrides the server URL in the API description.
func WithBaseURL(baseURL string) Option {
	return func(c *config) { c.base = baseURL }
}

// WithHTTPClient uses a shallow copy of the supplied client, including its
// transport, cookie jar, and timeout.
func WithHTTPClient(client *http.Client) Option {
	return func(c *config) { c.http = client }
}

// WithTimeout overrides the HTTP client's timeout. Zero disables it.
func WithTimeout(timeout time.Duration) Option {
	return func(c *config) { c.timeout = &timeout }
}

// WithHeader adds a default request header. An operation's header parameter
// or configured security scheme takes precedence.
func WithHeader(name, value string) Option {
	return func(c *config) { c.headers.Add(name, value) }
}

// WithBearerToken supplies a token for bearer schemes without a named credential.
func WithBearerToken(token string) Option {
	return func(c *config) { c.bearer = token }
}

// WithCredential supplies a token or API key for the named OpenAPI scheme.
func WithCredential(scheme, value string) Option {
	return func(c *config) { c.credentials[scheme] = value }
}

// WithAPIKey supplies a key for the named OpenAPI API key scheme.
func WithAPIKey(scheme, key string) Option {
	return WithCredential(scheme, key)
}

// WithBasicAuth supplies credentials for the named OpenAPI HTTP Basic scheme.
func WithBasicAuth(scheme, username, password string) Option {
	return func(c *config) {
		req := http.Request{Header: make(http.Header)}
		req.SetBasicAuth(username, password)
		c.credentials[scheme] = req.Header.Get("Authorization")
	}
}

// WithRedirectPolicy enables redirects under the supplied policy. By default
// the client returns redirects as HTTP errors and sends no follow-up request.
func WithRedirectPolicy(policy func(*http.Request, []*http.Request) error) Option {
	return func(c *config) { c.redirect = policy }
}

func newTransport(baseURL string, options []Option) (*transport, error) {
	c := config{
		base:        baseURL,
		headers:     make(http.Header),
		credentials: make(map[string]string),
	}
	for _, option := range options {
		option(&c)
	}
	base, err := url.Parse(c.base)
	if err != nil || base.Hostname() == "" || (base.Scheme != "https" && base.Scheme != "http") || base.Fragment != "" || base.User != nil {
		return nil, errors.New("base URL must be an absolute HTTP or HTTPS URL without user info or a fragment")
	}
	var client http.Client
	if c.http != nil {
		client = *c.http
	}
	if c.timeout != nil {
		client.Timeout = *c.timeout
	}
	client.CheckRedirect = c.redirect
	if client.CheckRedirect == nil {
		client.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	}
	return &transport{base: base, http: client, headers: c.headers, credentials: c.credentials, bearer: c.bearer}, nil
}

// BinaryResponse contains the response bytes and HTTP metadata.
type BinaryResponse struct {
	Body        []byte
	ContentType string
	Headers     http.Header
	StatusCode  int
}

// RawRequest sends a reader as a non-JSON, non-multipart request body.
// ContentType overrides a single declared media type or selects one of several.
type RawRequest struct {
	Body        io.Reader
	ContentType string
}

type outgoing struct {
	path, accept, contentType string
	query                     url.Values
	headers                   http.Header
	body                      io.Reader
}

type authKind uint8

const (
	authBearer authKind = iota
	authBasic
	authHeader
	authQuery
	authCookie
	authTransport
	authUnsupported
)

type authScheme struct {
	kind authKind
	name string
	wire string
}

func (t *transport) applyAuth(req *http.Request, query url.Values, alternatives [][]authScheme) {
	for _, alternative := range alternatives {
		if !t.hasCredentials(alternative) {
			continue
		}
		for _, scheme := range alternative {
			value := t.credential(scheme)
			switch scheme.kind {
			case authBearer:
				req.Header.Set("Authorization", "Bearer "+value)
			case authBasic:
				req.Header.Set("Authorization", value)
			case authHeader:
				req.Header.Set(scheme.wire, value)
			case authQuery:
				query.Set(scheme.wire, value)
			case authCookie:
				req.AddCookie(&http.Cookie{Name: scheme.wire, Value: value})
			}
		}
		return
	}
}

func (t *transport) hasCredentials(alternative []authScheme) bool {
	for _, scheme := range alternative {
		if scheme.kind != authTransport && (scheme.kind == authUnsupported || t.credential(scheme) == "") {
			return false
		}
	}
	return true
}

func (t *transport) credential(scheme authScheme) string {
	if value, ok := t.credentials[scheme.name]; ok {
		return value
	}
	if scheme.kind == authBearer {
		return t.bearer
	}
	return ""
}

func (t *transport) do(ctx context.Context, method string, params outgoing, security [][]authScheme) (*BinaryResponse, error) {
	endpoint := *t.base
	endpoint.RawPath = strings.TrimSuffix(endpoint.EscapedPath(), "/") + params.path
	path, err := url.PathUnescape(endpoint.RawPath)
	if err != nil {
		return nil, fmt.Errorf("decode request path: %w", err)
	}
	endpoint.Path = path
	query := endpoint.Query()
	for name, values := range params.query {
		query[name] = values
	}
	req, err := http.NewRequestWithContext(ctx, method, endpoint.String(), params.body)
	if err != nil {
		return nil, err
	}
	req.Header = t.headers.Clone()
	for name, values := range params.headers {
		req.Header[name] = values
	}
	if params.contentType != "" {
		req.Header.Set("Content-Type", params.contentType)
	}
	if params.accept != "" && req.Header.Get("Accept") == "" {
		req.Header.Set("Accept", params.accept)
	}
	t.applyAuth(req, query, security)
	req.URL.RawQuery = query.Encode()

	resp, err := t.http.Do(req)
	if err != nil {
		// net/http includes the request URL in its error, which may contain a query key.
		var requestErr *url.Error
		if errors.As(err, &requestErr) {
			return nil, fmt.Errorf("%s request: %w", method, requestErr.Err)
		}
		return nil, err
	}
	defer resp.Body.Close()
	body, err := io.ReadAll(resp.Body)
	result := BinaryResponse{
		Body:        body,
		ContentType: resp.Header.Get("Content-Type"),
		Headers:     resp.Header,
		StatusCode:  resp.StatusCode,
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return nil, &APIError{StatusCode: result.StatusCode, Body: result.Body, Headers: result.Headers, readErr: err}
	}
	if err != nil {
		return nil, fmt.Errorf("read response: %w", err)
	}
	return &result, nil
}

func jsonBody(value any) (io.Reader, error) {
	data, err := json.Marshal(value)
	if err != nil {
		return nil, fmt.Errorf("encode request body: %w", err)
	}
	return bytes.NewReader(data), nil
}

func decodeJSON[T any](response *BinaryResponse) (T, error) {
	var result T
	if err := json.Unmarshal(response.Body, &result); err != nil {
		return result, fmt.Errorf("decode response body: %w", err)
	}
	return result, nil
}

func matchesMediaType(actual, expected string) bool {
	got, _, err := mime.ParseMediaType(actual)
	if err != nil {
		return false
	}
	want, _, err := mime.ParseMediaType(expected)
	if err != nil {
		return false
	}
	return got == want || want == "*/*" || (strings.HasSuffix(want, "/*") && strings.HasPrefix(got, strings.TrimSuffix(want, "*")))
}

func rawBody(request RawRequest, mediaTypes ...string) (io.Reader, string, error) {
	if request.Body == nil {
		return nil, "", errors.New("raw request body needs a reader")
	}
	if request.ContentType == "" && len(mediaTypes) == 1 && !strings.Contains(mediaTypes[0], "*") {
		return request.Body, mediaTypes[0], nil
	}
	for _, mediaType := range mediaTypes {
		if matchesMediaType(request.ContentType, mediaType) {
			return request.Body, request.ContentType, nil
		}
	}
	return nil, "", fmt.Errorf("unsupported request content type %q", request.ContentType)
}
