#![forbid(unsafe_code)]
//! Split-custody visibility lattice, epistemic kinds, and exposure/promotion policies.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// Split-custody visibility lattice: `Private` is the default; `Public` is explicitly promoted.
/// Confidentiality non-interference requires that `Public` never cites `Private`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    #[default]
    Private,
    Public,
}

impl Visibility {
    /// Returns true iff a record with `self` visibility may cite a record with `target` visibility.
    #[must_use]
    pub const fn can_cite(self, target: Self) -> bool {
        matches!(
            (self, target),
            (Self::Private, _) | (Self::Public, Self::Public)
        )
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
        }
    }

    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Private => "PRIVATE · VAULT",
            Self::Public => "PUBLIC",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "private" => Ok(Self::Private),
            "public" => Ok(Self::Public),
            other => Err(format!(
                "unknown visibility '{other}'; expected private or public"
            )),
        }
    }
}

/// Structured epistemic classification for scientific and systems assertions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EpistemicKind {
    ConfirmedLaw,
    FalsifiedHypothesis,
    HardwareConstraint,
    ExternalSynthesis,
}

impl EpistemicKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ConfirmedLaw => "ConfirmedLaw",
            Self::FalsifiedHypothesis => "FalsifiedHypothesis",
            Self::HardwareConstraint => "HardwareConstraint",
            Self::ExternalSynthesis => "ExternalSynthesis",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "ConfirmedLaw" => Ok(Self::ConfirmedLaw),
            "FalsifiedHypothesis" => Ok(Self::FalsifiedHypothesis),
            "HardwareConstraint" => Ok(Self::HardwareConstraint),
            "ExternalSynthesis" => Ok(Self::ExternalSynthesis),
            other => Err(format!(
                "unknown epistemic kind '{other}'; expected ConfirmedLaw, FalsifiedHypothesis, HardwareConstraint, or ExternalSynthesis"
            )),
        }
    }
}

/// Runtime exposure boundary for `realms-service`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExposureMode {
    #[default]
    Sovereign,
    PublicInternet,
}

impl ExposureMode {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "sovereign" => Ok(Self::Sovereign),
            "public-internet" => Ok(Self::PublicInternet),
            other => Err(format!(
                "unknown exposure '{other}'; expected sovereign or public-internet"
            )),
        }
    }
}

/// Promotion mode for `realms promote`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PromoteMode {
    #[default]
    Full,
    CommitmentOnly,
}

impl PromoteMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::CommitmentOnly => "commitment-only",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "full" => Ok(Self::Full),
            "commitment-only" => Ok(Self::CommitmentOnly),
            other => Err(format!(
                "unknown promote mode '{other}'; expected full or commitment-only"
            )),
        }
    }
}

/// Returns true iff `ip` belongs to the RFC 6598 CGNAT / Tailscale private mesh (`100.64.0.0/10`)
/// or RFC 4193 IPv6 Unique Local Address range (`fc00::/7`).
#[must_use]
pub fn is_private_mesh_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 100 && (b & 0b1100_0000) == 64
        }
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// Sovereign exposure may bind only to loopback, or to a private mesh address with a bearer token.
pub fn validate_sovereign_bind(ip: IpAddr, has_bearer_token: bool) -> Result<(), String> {
    if ip.is_loopback() {
        return Ok(());
    }
    if is_private_mesh_ip(ip) {
        if has_bearer_token {
            return Ok(());
        }
        return Err(
            "sovereign exposure on private mesh (100.64.0.0/10 or fc00::/7) requires a 0400/0600 bearer token file"
                .into(),
        );
    }
    Err(format!(
        "sovereign exposure cannot bind to non-loopback/non-mesh IP {ip}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn visibility_lattice_forbids_public_citing_private() {
        assert!(Visibility::Private.can_cite(Visibility::Private));
        assert!(Visibility::Private.can_cite(Visibility::Public));
        assert!(Visibility::Public.can_cite(Visibility::Public));
        assert!(!Visibility::Public.can_cite(Visibility::Private));
    }

    #[test]
    fn sovereign_bind_enforces_loopback_or_authenticated_mesh() {
        assert!(validate_sovereign_bind(IpAddr::V4(Ipv4Addr::LOCALHOST), false).is_ok());
        assert!(
            validate_sovereign_bind(IpAddr::V4(Ipv4Addr::new(100, 78, 218, 56)), false).is_err()
        );
        assert!(validate_sovereign_bind(IpAddr::V4(Ipv4Addr::new(100, 78, 218, 56)), true).is_ok());
        assert!(
            validate_sovereign_bind(IpAddr::V6(Ipv6Addr::new(0xfd7a, 0, 0, 0, 0, 0, 0, 1)), true)
                .is_ok()
        );
        assert!(validate_sovereign_bind(IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)), true).is_err());
    }
}
