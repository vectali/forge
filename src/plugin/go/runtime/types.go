package sdk

import (
	"bytes"
	"encoding/json"
	"fmt"
	"slices"
)

// Ptr returns a pointer to value for use with optional fields.
func Ptr[T any](value T) *T { return &value }

// Nullable represents an optional value that can also be explicitly null.
// Its zero value is omitted from fields with the json omitempty tag.
type Nullable[T any] map[bool]T

// Some returns a present, non-null value.
func Some[T any](value T) Nullable[T] { return Nullable[T]{true: value} }

// Null returns a present null value.
func Null[T any]() Nullable[T] {
	var zero T
	return Nullable[T]{false: zero}
}

// Value returns the value and whether it is present and non-null.
func (n Nullable[T]) Value() (T, bool) {
	value, ok := n[true]
	return value, ok
}

// IsNull reports whether the value is explicitly null.
func (n Nullable[T]) IsNull() bool {
	_, ok := n[false]
	return ok
}

// MarshalJSON encodes the value or null.
func (n Nullable[T]) MarshalJSON() ([]byte, error) {
	if value, ok := n.Value(); ok {
		return json.Marshal(value)
	}
	return []byte("null"), nil
}

// UnmarshalJSON records an explicit null or decodes the value.
func (n *Nullable[T]) UnmarshalJSON(data []byte) error {
	if bytes.Equal(data, []byte("null")) {
		*n = Null[T]()
		return nil
	}
	var value T
	if err := json.Unmarshal(data, &value); err != nil {
		return err
	}
	*n = Some(value)
	return nil
}

func decodeVariant[T any](raw json.RawMessage) (T, error) {
	var value T
	err := json.Unmarshal(raw, &value)
	return value, err
}

func checkDiscriminator(data []byte, name string, tags ...string) error {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(data, &fields); err != nil {
		return err
	}
	var tag string
	if err := json.Unmarshal(fields[name], &tag); err != nil {
		return fmt.Errorf("decode discriminator %q: %w", name, err)
	}
	for _, want := range tags {
		if tag == want {
			return nil
		}
	}
	return fmt.Errorf("unexpected discriminator %q for %q", tag, name)
}

func checkRequired(data []byte, names ...string) error {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(data, &fields); err != nil {
		return err
	}
	for _, name := range names {
		if _, ok := fields[name]; !ok {
			return fmt.Errorf("union member requires property %q", name)
		}
	}
	return nil
}

func encodeObject(value any) (map[string]json.RawMessage, error) {
	data, err := json.Marshal(value)
	if err != nil {
		return nil, err
	}
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(data, &fields); err != nil {
		return nil, err
	}
	return fields, nil
}

func decodeObject(data []byte, value any) (map[string]json.RawMessage, error) {
	if err := json.Unmarshal(data, value); err != nil {
		return nil, err
	}
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(data, &fields); err != nil {
		return nil, err
	}
	return fields, nil
}

func encodeProperty(fields map[string]json.RawMessage, name string, value any, optional bool) error {
	data, err := json.Marshal(value)
	if err != nil {
		return err
	}
	if !optional || !bytes.Equal(data, []byte("null")) || presentNull(value) {
		fields[name] = data
	}
	return nil
}

func presentNull(value any) bool {
	switch value := value.(type) {
	case interface{ IsNull() bool }:
		return value.IsNull()
	case json.RawMessage:
		return len(value) != 0
	}
	return false
}

func addProperties[T any](fields map[string]json.RawMessage, extra map[string]T, known ...string) error {
	for _, name := range sortedKeys(extra) {
		if slices.Contains(known, name) {
			continue
		}
		if err := encodeProperty(fields, name, extra[name], false); err != nil {
			return err
		}
	}
	return nil
}

func decodeProperties[T any](fields map[string]json.RawMessage, known ...string) (map[string]T, error) {
	for _, name := range known {
		delete(fields, name)
	}
	if len(fields) == 0 {
		return nil, nil
	}
	result := make(map[string]T, len(fields))
	for _, name := range sortedKeys(fields) {
		var value T
		if err := json.Unmarshal(fields[name], &value); err != nil {
			return nil, err
		}
		result[name] = value
	}
	return result, nil
}
