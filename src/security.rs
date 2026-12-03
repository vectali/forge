//! Security requirements and schemes from an OpenAPI document.

use std::collections::BTreeMap;

use crate::Forge;

pub(crate) type Requirement = BTreeMap<String, Vec<String>>;

/// One alternative in an operation's security requirements.
#[derive(Clone, Copy)]
pub struct SecurityRequirement<'f> {
    pub(crate) forge: &'f Forge,
    pub(crate) data: &'f Requirement,
}

impl<'f> SecurityRequirement<'f> {
    /// Returns the scheme names, their definitions if present, and the scopes
    /// or roles each requires. All schemes in this alternative are required.
    /// An alternative with no schemes allows anonymous access.
    pub fn schemes(self) -> impl ExactSizeIterator<Item = (&'f str, Option<SecurityScheme<'f>>, &'f [String])> {
        self.data
            .iter()
            .map(move |(name, scopes)| (name.as_str(), self.forge.security_scheme(name), scopes.as_slice()))
    }
}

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

pub(crate) struct SchemeData {
    pub(crate) ty: String,
    pub(crate) name: String,
    pub(crate) location: String,
    pub(crate) scheme: String,
}

impl SchemeData {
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
