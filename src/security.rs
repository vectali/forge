use std::collections::BTreeMap;

use serde::Deserialize;

/// One OpenAPI security alternative. Every named scheme in the map is
/// required and its value lists the scopes or roles required by the API.
/// An empty map permits an anonymous request.
pub type SecurityRequirement = BTreeMap<String, Vec<String>>;

/// How credentials for a declared OpenAPI security scheme are sent.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SecurityScheme {
    /// An HTTP bearer token, including OAuth 2.0 and OpenID Connect access tokens.
    Bearer,
    /// An HTTP Basic username and password.
    Basic,
    /// An API key sent in a header.
    Header(String),
    /// An API key sent in the query string.
    Query(String),
    /// An API key sent as a cookie.
    Cookie(String),
    /// A scheme without a supported credential format.
    Unsupported,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Scheme {
    #[serde(rename = "$ref")]
    pub(crate) reference: String,
    #[serde(rename = "type")]
    ty: String,
    #[serde(rename = "in")]
    location: String,
    name: String,
    scheme: String,
}

impl Scheme {
    pub(crate) fn kind(&self) -> SecurityScheme {
        match (self.ty.as_str(), self.location.as_str()) {
            ("http", _) if self.scheme.eq_ignore_ascii_case("bearer") => SecurityScheme::Bearer,
            ("http", _) if self.scheme.eq_ignore_ascii_case("basic") => SecurityScheme::Basic,
            ("oauth2" | "openIdConnect", _) => SecurityScheme::Bearer,
            ("apiKey", "header") if !self.name.is_empty() => SecurityScheme::Header(self.name.clone()),
            ("apiKey", "query") if !self.name.is_empty() => SecurityScheme::Query(self.name.clone()),
            ("apiKey", "cookie") if !self.name.is_empty() => SecurityScheme::Cookie(self.name.clone()),
            _ => SecurityScheme::Unsupported,
        }
    }
}
