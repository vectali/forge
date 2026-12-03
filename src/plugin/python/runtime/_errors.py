import json
from email.message import Message


class SDKError(Exception):
    """Base class for SDK errors."""


class MissingCredentialsError(SDKError):
    """No configured credentials satisfy the operation's security."""


class TransportError(SDKError):
    """The HTTP exchange could not be completed."""


class ResponseError(SDKError):
    """An HTTP response with its status, headers, and original body."""

    def __init__(
        self,
        message: str,
        status_code: int,
        headers: Message,
        body: bytes,
    ) -> None:
        super().__init__(message)
        self.status_code = status_code
        self.headers = headers
        self.body = body

    def json(self) -> object:
        """Decode the response body as JSON."""
        return json.loads(self.body)


class UnexpectedResponseError(ResponseError):
    """A successful HTTP response the SDK could not decode."""


class APIError(ResponseError):
    """The API returned a non-success status."""

    def __init__(
        self,
        status_code: int,
        headers: Message,
        body: bytes,
    ) -> None:
        super().__init__(f"HTTP {status_code}", status_code, headers, body)


class RedirectError(APIError):
    """The API returned a redirect or another 3xx status."""


class ClientError(APIError):
    """The API returned a 4xx status."""


class UnauthorizedError(ClientError):
    """The API returned HTTP 401."""


class ForbiddenError(ClientError):
    """The API returned HTTP 403."""


class NotFoundError(ClientError):
    """The API returned HTTP 404."""


class RateLimitError(ClientError):
    """The API returned HTTP 429."""


class ServerError(APIError):
    """The API returned a 5xx status."""


_CLIENT_ERRORS: dict[int, type[ClientError]] = {
    401: UnauthorizedError,
    403: ForbiddenError,
    404: NotFoundError,
    429: RateLimitError,
}


def api_error(status: int, headers: Message, body: bytes) -> APIError:
    error: type[APIError] = APIError
    if 300 <= status < 400:
        error = RedirectError
    elif 400 <= status < 500:
        error = _CLIENT_ERRORS.get(status, ClientError)
    elif 500 <= status < 600:
        error = ServerError
    return error(status, headers, body)
