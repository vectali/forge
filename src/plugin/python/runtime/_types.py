import sys
from dataclasses import dataclass
from email.message import Message
from typing import TYPE_CHECKING, BinaryIO, Generic, TypeVar


class Unset:
    """The marker for an omitted request body."""


UNSET = Unset()


@dataclass(frozen=True)
class Upload:
    """A multipart file. Streams are read from their current position."""

    data: bytes | BinaryIO
    filename: str
    content_type: str = "application/octet-stream"


@dataclass(frozen=True)
class BinaryResponse:
    """An HTTP response with its original body bytes."""

    data: bytes
    status_code: int
    headers: Message

    @property
    def content_type(self) -> str | None:
        return self.headers.get("Content-Type")


# Type checkers provide the typing_extensions definitions on Python 3.10.
if TYPE_CHECKING:
    from typing_extensions import NotRequired as NotRequired
elif sys.version_info >= (3, 11):
    from typing import NotRequired as NotRequired
else:
    _T = TypeVar("_T")

    class NotRequired(Generic[_T]):
        """Mark an optional TypedDict key on Python 3.10."""


def set_optional_keys(model: type, *keys: str) -> None:
    if sys.version_info < (3, 11):
        # Python 3.10's TypedDict does not recognize the NotRequired marker.
        model.__optional_keys__ = frozenset(keys)  # type: ignore[attr-defined]
        model.__required_keys__ = frozenset(  # type: ignore[attr-defined]
            model.__annotations__.keys() - model.__optional_keys__  # type: ignore[attr-defined]
        )
