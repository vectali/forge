//! Media types supported by the TypeScript SDK.

use std::collections::HashSet;

use crate::{Body, Content, Method, Scalar, Type};

/// Selects JSON when offered and multipart form data otherwise.
pub fn request_body(body: Body<'_>) -> Option<Content<'_>> {
    body.json().or_else(|| {
        body.contents().find(|content| {
            let media = content.media_type().split(';').next().unwrap_or_default();
            media.trim().eq_ignore_ascii_case("multipart/form-data")
        })
    })
}

/// How the TypeScript SDK reads successful responses.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ResponseBody {
    /// JSON or no body.
    Json,
    /// Raw bytes, with optional empty responses.
    Binary,
    /// An unsupported media type or a mix of JSON and binary responses.
    Unsupported,
}

/// Selects JSON within each status when available. For a binary method,
/// every success status with content must offer only binary schemas.
pub fn response_body(method: Method<'_>) -> ResponseBody {
    let mut kind = None;
    for response in method.responses() {
        let current = if response.json().is_some() {
            ResponseBody::Json
        } else if response.contents().len() == 0 {
            continue;
        } else if response.contents().all(|content| is_binary(content.ty())) {
            ResponseBody::Binary
        } else {
            return ResponseBody::Unsupported;
        };
        if kind.is_some_and(|kind| kind != current) {
            return ResponseBody::Unsupported;
        }
        kind = Some(current);
    }
    kind.unwrap_or(ResponseBody::Json)
}

fn is_binary(mut ty: Type<'_>) -> bool {
    let mut seen = HashSet::new();
    while let Type::Model(model) = ty {
        if !seen.insert(model) {
            return false;
        }
        ty = model.ty();
    }
    matches!(ty, Type::Scalar(Scalar::Binary))
}
