package sdk

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"slices"
	"strings"
)

func parameterValue(value any) (any, error) {
	data, err := json.Marshal(value)
	if err != nil {
		return nil, err
	}
	var result any
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()
	err = decoder.Decode(&result)
	return result, err
}

func parameterParts(value any, escape func(string) string) []string {
	var parts []string
	switch v := value.(type) {
	case []any:
		for _, item := range v {
			parts = append(parts, escape(parameterText(item)))
		}
	case map[string]any:
		for _, key := range sortedKeys(v) {
			parts = append(parts, escape(key), escape(parameterText(v[key])))
		}
	default:
		parts = append(parts, escape(parameterText(v)))
	}
	return parts
}

func parameterText(value any) string {
	if value == nil {
		return "null"
	}
	switch v := value.(type) {
	case []any, map[string]any:
		data, _ := json.Marshal(v) // Values came from a JSON decoder.
		return string(data)
	default:
		return fmt.Sprint(v)
	}
}

func sortedKeys[V any](values map[string]V) []string {
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	slices.Sort(keys)
	return keys
}

func pathParameter(value any) (string, error) {
	v, err := parameterValue(value)
	if err != nil {
		return "", err
	}
	part := strings.Join(parameterParts(v, url.PathEscape), ",")
	if part == "." || part == ".." {
		part = strings.ReplaceAll(part, ".", "%2E")
	}
	return part, nil
}

func queryParameter(query url.Values, name string, value any, explode bool) error {
	v, err := parameterValue(value)
	if err != nil {
		return err
	}
	if explode {
		switch v := v.(type) {
		case []any:
			for _, item := range v {
				query.Add(name, parameterText(item))
			}
			return nil
		case map[string]any:
			for _, key := range sortedKeys(v) {
				query.Add(key, parameterText(v[key]))
			}
			return nil
		}
	}
	query.Add(name, strings.Join(parameterParts(v, asIs), ","))
	return nil
}

func headerParameter(headers http.Header, name string, value any) error {
	v, err := parameterValue(value)
	if err != nil {
		return err
	}
	headers.Set(name, strings.Join(parameterParts(v, asIs), ","))
	return nil
}

func asIs(s string) string { return s }
