package sdk

import (
	"encoding/json"
	"fmt"
	"net/http"
)

// APIError is an unsuccessful HTTP response. Body contains the bytes read
// from the server, and Headers includes any retry or request identifiers.
type APIError struct {
	StatusCode int
	Body       []byte
	Headers    http.Header
	readErr    error
}

// Error reports the HTTP status without including response body contents.
func (e *APIError) Error() string {
	return fmt.Sprintf("API request failed with HTTP status %d", e.StatusCode)
}

// Unwrap returns the underlying body read error, if any.
func (e *APIError) Unwrap() error { return e.readErr }

// Decode unmarshals the error body into dst.
func (e *APIError) Decode(dst any) error { return json.Unmarshal(e.Body, dst) }
