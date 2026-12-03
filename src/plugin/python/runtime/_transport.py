import json
import re
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from email.message import Message
from http.client import HTTPException
from urllib.error import HTTPError
from urllib.parse import quote, quote_plus, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

from ._errors import (
    MissingCredentialsError,
    TransportError,
    UnexpectedResponseError,
    api_error,
)
from ._multipart import multipart
from ._types import UNSET, BinaryResponse, Unset, decode, to_wire


@dataclass(frozen=True)
class Operation:
    method: str
    path: str
    # Successful statuses (exact or range) and their media types and schemas.
    responses: Mapping[str, Mapping[str, object]] = field(default_factory=dict)
    accept: str = ""
    # Alternatives of (credential kind, security scheme name, wire name).
    security: tuple[tuple[tuple[str, str, str], ...], ...] = ()


class _NoRedirect(HTTPRedirectHandler):
    def redirect_request(
        self,
        req: Request,
        fp: object,
        code: int,
        msg: str,
        headers: Message,
        newurl: str,
    ) -> None:
        return None


def _media_type(value: str) -> str:
    return value.split(";", 1)[0].strip().lower()


def _is_json(media_type: str) -> bool:
    return media_type == "application/json" or media_type.endswith("+json")


def _parameter(value: object) -> str:
    if isinstance(value, str):
        return value
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False)


def _simple(value: object, *, escape: bool = False) -> str:
    def item(value: object) -> str:
        text = _parameter(value)
        if escape and text in (".", ".."):
            return "%2E" * len(text)
        return quote(text, safe="") if escape else text

    if isinstance(value, (list, tuple)):
        return ",".join(item(element) for element in value)
    if isinstance(value, Mapping):
        return ",".join(item(part) for pair in value.items() for part in pair)
    return item(value)


def _query(name: str, value: object, exploded: bool) -> list[str]:
    key = quote_plus(name)
    if isinstance(value, Mapping):
        if exploded:
            return [
                f"{quote_plus(_parameter(k))}={quote_plus(_parameter(v))}"
                for k, v in value.items()
            ]
        values = [part for pair in value.items() for part in pair]
    elif isinstance(value, (list, tuple)):
        if exploded:
            return [f"{key}={quote_plus(_parameter(item))}" for item in value]
        values = list(value)
    else:
        return [f"{key}={quote_plus(_parameter(value))}"]
    return [f"{key}=" + ",".join(quote_plus(_parameter(v)) for v in values)]


_PLACEHOLDER = re.compile(r"\{([^{}]+)\}")


def _path(template: str, values: Mapping[str, object]) -> str:
    parts = _PLACEHOLDER.split(template)
    for i, part in enumerate(parts):
        if i % 2:
            parts[i] = _simple(values[part], escape=True)
        else:
            parts[i] = quote(part, safe="/:@!$&'()*+,;=-._~%")
    return "".join(parts)


def _encode_body(value: object, content_type: str) -> tuple[bytes, str]:
    media_type = _media_type(content_type)
    value = to_wire(value)
    if _is_json(media_type):
        return json.dumps(
            value, ensure_ascii=False, allow_nan=False
        ).encode(), content_type
    if media_type == "multipart/form-data":
        if not isinstance(value, Mapping):
            raise TypeError("A multipart body must be a mapping")
        return multipart(value)
    if media_type == "application/x-www-form-urlencoded":
        if not isinstance(value, Mapping):
            raise TypeError("A form body must be a mapping")
        pairs = [
            pair
            for key, item in value.items()
            for pair in _query(key, item, exploded=True)
        ]
        return "&".join(pairs).encode(), content_type
    if isinstance(value, bytes):
        return value, content_type
    if isinstance(value, str):
        return value.encode(), content_type
    raise TypeError("A raw request body must be bytes or text")


def _decode(operation: Operation, status: int, headers: Message, data: bytes) -> object:
    responses = operation.responses
    media = responses.get(str(status), responses.get(f"{status // 100}XX"))
    if media is None:
        raise UnexpectedResponseError(
            f"Undocumented HTTP status {status}", status, headers, data
        )
    if not media or status in (204, 205) or operation.method == "HEAD":
        return None
    content_type = headers.get("Content-Type")
    if content_type is None and len(media) == 1:
        content_type = next(iter(media))
    actual = _media_type(content_type or "")
    declared = {_media_type(name): annotation for name, annotation in media.items()}
    match = next(
        (name for name in (actual, actual.partition("/")[0] + "/*", "*/*") if name in declared),
        None,
    )
    if match is None:
        raise UnexpectedResponseError(
            f"Undocumented response content type {content_type!r}",
            status,
            headers,
            data,
        )
    if not _is_json(actual):
        return BinaryResponse(data, status, headers)
    try:
        value = json.loads(data)
    except ValueError as error:
        raise UnexpectedResponseError(
            "Invalid JSON response", status, headers, data
        ) from error
    try:
        return decode(value, declared[match])
    except TypeError as error:
        raise UnexpectedResponseError(
            "JSON response does not match the declared schema", status, headers, data
        ) from error


class Transport:
    def __init__(
        self,
        base_url: str,
        timeout: float,
        token: str | None,
        api_keys: Mapping[str, str] | None,
        headers: Mapping[str, str] | None,
    ) -> None:
        parts = urlsplit(base_url)
        if (
            parts.scheme not in ("http", "https")
            or not parts.hostname
            or parts.username is not None
            or parts.password is not None
            or "?" in base_url
            or "#" in base_url
        ):
            raise ValueError("base_url must be an absolute HTTP(S) URL")
        self._base_url = base_url.rstrip("/")
        self._timeout = timeout
        self._token = token
        self._api_keys = dict(api_keys or {})
        self._headers = {k.lower(): v for k, v in (headers or {}).items()}
        self._opener = build_opener(_NoRedirect())

    def _authorize(
        self,
        operation: Operation,
        headers: dict[str, str],
        query: list[str],
    ) -> None:
        if not operation.security:
            return
        for alternative in operation.security:
            if not alternative:
                continue
            auth_headers: dict[str, str] = {}
            auth_query: list[str] = []
            authorization = headers.get("authorization", "")
            for kind, scheme, name in alternative:
                if kind == "bearer" and authorization.lower().startswith("bearer "):
                    continue
                elif kind == "bearer" and self._token and not authorization:
                    auth_headers["authorization"] = f"Bearer {self._token}"
                elif kind == "http" and headers.get(
                    "authorization", ""
                ).lower().startswith(name.lower() + " "):
                    continue
                elif kind == "header" and (
                    headers.get(name.lower()) or scheme in self._api_keys
                ):
                    auth_headers[name.lower()] = headers.get(
                        name.lower(), self._api_keys.get(scheme, "")
                    )
                elif kind == "query":
                    prefix = quote_plus(name) + "="
                    if any(
                        pair.startswith(prefix) and pair != prefix for pair in query
                    ):
                        continue
                    if scheme not in self._api_keys:
                        break
                    auth_query.extend(_query(name, self._api_keys[scheme], False))
                else:
                    break
            else:
                headers.update(auth_headers)
                query.extend(auth_query)
                return
        if () not in operation.security:
            raise MissingCredentialsError(
                f"Missing credentials for {operation.method} {operation.path}"
            )

    def request(
        self,
        operation: Operation,
        *,
        path: Mapping[str, object] | None = None,
        query: Sequence[tuple[str, object, bool]] = (),
        header_params: Mapping[str, object] | None = None,
        headers: Mapping[str, str] | None = None,
        body: object = UNSET,
        content_type: str = "",
    ) -> object:
        url = self._base_url + _path(
            operation.path, {key: to_wire(value) for key, value in (path or {}).items()}
        )
        pairs = [
            pair
            for name, value, exploded in query
            if value is not None
            for pair in _query(name, to_wire(value), exploded)
        ]
        request_headers = {"accept": operation.accept} if operation.accept else {}
        request_headers.update(self._headers)
        request_headers.update(
            (key.lower(), _simple(to_wire(value)))
            for key, value in (header_params or {}).items()
            if value is not None
        )
        request_headers.update(
            (key.lower(), val) for key, val in (headers or {}).items()
        )
        self._authorize(operation, request_headers, pairs)
        if pairs:
            url += "?" + "&".join(pairs)
        data = None
        if not isinstance(body, Unset):
            data, request_headers["content-type"] = _encode_body(body, content_type)
        request = Request(url, data, request_headers, method=operation.method)
        try:
            try:
                response = self._opener.open(request, timeout=self._timeout)
            except HTTPError as error:
                response = error
            with response:
                status = response.getcode()
                response_headers = response.headers
                response_data = response.read()
        except (OSError, HTTPException) as error:
            raise TransportError("HTTP exchange failed") from error
        if 200 <= status < 300:
            return _decode(operation, status, response_headers, response_data)
        raise api_error(status, response_headers, response_data)
