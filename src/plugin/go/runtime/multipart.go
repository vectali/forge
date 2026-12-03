package sdk

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"mime/multipart"
	"net/textproto"
	"strings"
)

// File is a multipart upload part. Use Contents with a streaming reader or
// NewFile with a byte slice. The SDK reads Contents once during the request.
type File struct {
	Filename    string
	ContentType string
	Contents    io.Reader
}

// NewFile creates a multipart upload from bytes.
func NewFile(filename, contentType string, contents []byte) File {
	return File{Filename: filename, ContentType: contentType, Contents: bytes.NewReader(contents)}
}

func multipartBody(write func(*multipart.Writer) error) (io.ReadCloser, string) {
	reader, writer := io.Pipe()
	form := multipart.NewWriter(writer)
	go func() {
		err := write(form)
		if err == nil {
			err = form.Close()
		}
		writer.CloseWithError(err)
	}()
	return reader, form.FormDataContentType()
}

func filePart(form *multipart.Writer, name, declaredType string, file File) error {
	if file.Contents == nil || file.Filename == "" {
		return errors.New("upload needs a filename and a reader")
	}
	contentType := file.ContentType
	if contentType == "" {
		contentType = declaredType
	}
	part, err := createPart(form, name, file.Filename, contentType)
	if err != nil {
		return err
	}
	_, err = io.Copy(part, file.Contents)
	return err
}

func valuePart(form *multipart.Writer, name, contentType string, value any) error {
	data, err := json.Marshal(value)
	if err != nil {
		return err
	}
	mediaType, _, _ := mime.ParseMediaType(contentType)
	if mediaType != "application/json" && !strings.HasSuffix(mediaType, "+json") && len(data) > 0 && data[0] == '"' {
		var text string
		if err := json.Unmarshal(data, &text); err != nil {
			return err
		}
		data = []byte(text)
	}
	part, err := createPart(form, name, "", contentType)
	if err != nil {
		return err
	}
	_, err = part.Write(data)
	return err
}

func createPart(form *multipart.Writer, name, filename, contentType string) (io.Writer, error) {
	if strings.ContainsAny(name+filename+contentType, "\r\n\x00") {
		return nil, errors.New("invalid multipart header value")
	}
	if _, _, err := mime.ParseMediaType(contentType); err != nil {
		return nil, fmt.Errorf("invalid multipart content type: %w", err)
	}
	quote := strings.NewReplacer(`\`, `\\`, `"`, `\"`)
	disposition := `form-data; name="` + quote.Replace(name) + `"`
	if filename != "" {
		disposition += `; filename="` + quote.Replace(filename) + `"`
	}
	header := make(textproto.MIMEHeader)
	header.Set("Content-Disposition", disposition)
	header.Set("Content-Type", contentType)
	return form.CreatePart(header)
}
