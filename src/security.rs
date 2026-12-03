//! Security requirements and schemes from an OpenAPI document.

use std::collections::BTreeMap;

use serde::Deserialize;

/// One security alternative, mapping required scheme names to scopes or roles.
pub type SecurityRequirement = BTreeMap<String, Vec<String>>;

/// How credentials for a security scheme are sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecurityScheme<'f> {
    /// An API key with the wire name and location its scheme declares.
    ApiKey {
        name: &'f str,
        location: &'f str,
    },
    /// An HTTP authentication scheme, such as `bearer` or `basic`.
    Http(&'f str),
    OAuth2,
    OpenIdConnect,
    MutualTls,
    /// A scheme with another type.
    Other(&'f str),
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct SecuritySchemeData {
    #[serde(rename = "$ref")]
    pub(crate) reference: Option<String>,
    #[serde(rename = "type")]
    ty: String,
    name: String,
    #[serde(rename = "in")]
    location: String,
    scheme: String,
}

impl SecuritySchemeData {
    pub(crate) fn get(&self) -> SecurityScheme<'_> {
        match self.ty.as_str() {
            "apiKey" => SecurityScheme::ApiKey {
                name: &self.name,
                location: &self.location,
            },
            "http" => SecurityScheme::Http(&self.scheme),
            "oauth2" => SecurityScheme::OAuth2,
            "openIdConnect" => SecurityScheme::OpenIdConnect,
            "mutualTLS" => SecurityScheme::MutualTls,
            ty => SecurityScheme::Other(ty),
        }
    }
}

/// The transport settings shared by native SDKs.
pub(crate) enum Credential<'f> {
    Bearer,
    Basic,
    Header(&'f str),
    Query(&'f str),
    Cookie(&'f str),
    MutualTls,
}

impl<'f> SecurityScheme<'f> {
    pub(crate) fn credential(self) -> Option<Credential<'f>> {
        match self {
            Self::Http(scheme) if scheme.eq_ignore_ascii_case("bearer") => Some(Credential::Bearer),
            Self::Http(scheme) if scheme.eq_ignore_ascii_case("basic") => Some(Credential::Basic),
            Self::OAuth2 | Self::OpenIdConnect => Some(Credential::Bearer),
            Self::ApiKey {
                name,
                location: "header",
            } => Some(Credential::Header(name)),
            Self::ApiKey {
                name,
                location: "query",
            } => Some(Credential::Query(name)),
            Self::ApiKey {
                name,
                location: "cookie",
            } => Some(Credential::Cookie(name)),
            Self::MutualTls => Some(Credential::MutualTls),
            _ => None,
        }
    }
}
