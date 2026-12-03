import json
from collections.abc import Mapping
from uuid import uuid4

from ._types import Upload


def _disposition(value: str) -> str:
    if any(ord(char) < 32 or ord(char) == 127 for char in value):
        raise ValueError("Invalid character in multipart name or filename")
    return value.replace("\\", "\\\\").replace('"', '\\"')


def _part(name: str, value: object) -> bytes:
    disposition = f'form-data; name="{_disposition(name)}"'
    if isinstance(value, Upload):
        disposition += f'; filename="{_disposition(value.filename)}"'
        content_type = value.content_type
        data = value.data if isinstance(value.data, bytes) else value.data.read()
        if not isinstance(data, bytes):
            raise TypeError("Upload streams must return bytes")
    elif isinstance(value, str):
        content_type, data = "text/plain; charset=utf-8", value.encode()
    elif isinstance(value, (dict, list)):
        content_type, data = "application/json", json.dumps(value).encode()
    else:
        content_type, data = "text/plain", json.dumps(value).encode()

    if any(ord(char) < 32 or ord(char) >= 127 for char in content_type):
        raise ValueError("Invalid character in multipart content type")
    return (
        f"Content-Disposition: {disposition}\r\nContent-Type: {content_type}\r\n\r\n"
    ).encode() + data


def multipart(fields: Mapping[str, object]) -> tuple[bytes, str]:
    parts = [
        _part(name, item)
        for name, value in fields.items()
        for item in (value if isinstance(value, (list, tuple)) else (value,))
    ]
    while True:
        boundary = uuid4().hex
        delimiter = b"--" + boundary.encode()
        if all(delimiter not in part for part in parts):
            break
    body = b"".join(delimiter + b"\r\n" + part + b"\r\n" for part in parts)
    return body + delimiter + b"--\r\n", f"multipart/form-data; boundary={boundary}"
