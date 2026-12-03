import sys
from collections.abc import Mapping
from dataclasses import MISSING, Field, dataclass, fields
from email.message import Message
from types import UnionType
from typing import (
    Any,
    BinaryIO,
    ForwardRef,
    Literal,
    TypeVar,
    Union,
    cast,
    get_args,
    get_origin,
    get_type_hints,
)


class Unset:
    """The marker for an omitted request body or field."""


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


_Model = TypeVar("_Model", bound="Model")


@dataclass(frozen=True)
class Model:
    @classmethod
    def from_dict(cls: type[_Model], data: Mapping[str, object]) -> _Model:
        """Create a model from its wire fields."""
        model, _ = _decode_model(cls, data)
        return model

    def to_dict(self) -> dict[str, object]:
        """Serialize fields under their wire names."""
        result: dict[str, object] = {}
        declared = set()
        extras: Mapping[str, object] = {}
        for field in fields(self):
            value = getattr(self, field.name)
            if field.metadata.get("additional_properties"):
                extras = value
                continue
            wire_name = field.metadata.get("wire_name", field.name)
            declared.add(wire_name)
            if not isinstance(value, Unset):
                result[wire_name] = to_wire(value)
        result.update(
            (key, to_wire(value)) for key, value in extras.items() if key not in declared
        )
        return result


def to_wire(value: object) -> object:
    if isinstance(value, Model):
        return value.to_dict()
    if isinstance(value, Mapping):
        return {key: to_wire(item) for key, item in value.items()}
    if isinstance(value, (list, tuple)):
        return [to_wire(item) for item in value]
    return value


class _ShapeError(TypeError):
    pass


# Prefer known literals, then branches with the most recognized object fields.
_Score = tuple[int, int]


def _score(scores: list[_Score], fields: int = 0) -> _Score:
    return sum(literals for literals, _ in scores), fields + sum(
        matched for _, matched in scores
    )


_Fields = tuple[tuple[Field[object], object], ...]
_field_cache: dict[type[Model], _Fields] = {}


def _model_fields(cls: type[Model]) -> _Fields:
    cached = _field_cache.get(cls)
    if cached is None:
        # Field names can also be Python built-ins such as "list" and "str".
        hints = get_type_hints(cls, localns=vars(sys.modules[cls.__module__]))
        cached = tuple((field, hints[field.name]) for field in fields(cls))
        _field_cache[cls] = cached
    return cached


def _decode_model(
    cls: type[_Model], data: Mapping[str, object]
) -> tuple[_Model, _Score]:
    values: dict[str, Any] = {}
    declared = set()
    extras = None
    scores = []
    for field, annotation in _model_fields(cls):
        if field.metadata.get("additional_properties"):
            extras = field.name, get_args(annotation)[1]
            continue
        wire_name = field.metadata.get("wire_name", field.name)
        declared.add(wire_name)
        if wire_name in data:
            values[field.name], score = _decode(data[wire_name], annotation)
            scores.append(score)
        elif field.default is MISSING and field.default_factory is MISSING:
            raise _ShapeError(f"Missing field {wire_name!r}")
    if extras is not None:
        name, annotation = extras
        values[name] = {}
        for key, value in data.items():
            if key not in declared:
                try:
                    values[name][key], _ = _decode(value, annotation)
                except _ShapeError:
                    continue
    return cls(**values), _score(scores, len(scores) + 1)


def decode(value: object, annotation: object) -> object:
    return _decode(value, annotation)[0]


def _decode(value: object, annotation: object) -> tuple[object, _Score]:
    if isinstance(annotation, ForwardRef):
        annotation = annotation.__forward_arg__
    if isinstance(annotation, str):
        # Type aliases can refer to models declared later in the module.
        from . import models

        return _decode(value, getattr(models, annotation.removeprefix("models.")))
    origin = get_origin(annotation)
    args = get_args(annotation)
    if origin is Union or origin is UnionType:
        matches = []
        for member in args:
            try:
                matches.append(_decode(value, member))
            except _ShapeError:
                continue
        if matches:
            return max(matches, key=lambda match: match[1])
    elif origin is Literal:
        for known in args:
            if type(value) is type(known) and value == known:
                return value, (1, 0)
        if type(value) in (str, int) and any(type(value) is type(known) for known in args):
            return value, (0, 0)
    elif origin is list and isinstance(value, list):
        items = [_decode(item, args[0]) for item in value]
        return [item for item, _ in items], _score([score for _, score in items])
    elif origin is dict and isinstance(value, Mapping):
        entries = {key: _decode(item, args[1]) for key, item in value.items()}
        return {key: item for key, (item, _) in entries.items()}, _score(
            [score for _, score in entries.values()]
        )
    elif isinstance(annotation, type) and issubclass(annotation, Model):
        if isinstance(value, Mapping):
            return _decode_model(annotation, cast(Mapping[str, object], value))
    elif (
        annotation is Any
        or annotation is object
        or (annotation is None and value is None)
        or annotation is type(value)
        or (annotation is float and type(value) is int)
    ):
        return value, (0, 0)
    raise _ShapeError(f"Value does not match {annotation!r}")
