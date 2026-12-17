#![forbid(unsafe_code)]
//! Physical dual-database split-custody store (`Sovereign` vs `PublicInternet`).

mod service;

use crate::{Database, Error, Result};
use realms_core::*;
use std::{collections::BTreeMap, path::Path};

#[derive(Clone)]
pub enum CustodyStore {
    Sovereign { private: Database, public: Database },
    PublicInternet { public: Database },
}

impl CustodyStore {
    /// Open or initialize a `0700` sovereign vault with `private.sqlite3` (`0600`) and `public.sqlite3`.
    pub fn open_sovereign(vault_dir: impl AsRef<Path>) -> Result<Self> {
        let dir = vault_dir.as_ref();
        std::fs::create_dir_all(dir).map_err(|_| Error::Internal)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|_| Error::Internal)?;
        }
        let priv_path = dir.join("private.sqlite3");
        let pub_path = dir.join("public.sqlite3");
        let private = Database::open(&priv_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&priv_path, std::fs::Permissions::from_mode(0o600))
                .map_err(|_| Error::Internal)?;
        }
        let public = Database::open(&pub_path)?;
        Ok(Self::Sovereign { private, public })
    }

    pub fn open_public_internet(public_db_path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self::PublicInternet {
            public: Database::open_readonly(public_db_path)?,
        })
    }

    pub fn is_public_internet(&self) -> bool {
        matches!(self, Self::PublicInternet { .. })
    }

    pub fn private_db(&self) -> Option<&Database> {
        match self {
            Self::Sovereign { private, .. } => Some(private),
            Self::PublicInternet { .. } => None,
        }
    }

    pub fn public_db(&self) -> &Database {
        match self {
            Self::Sovereign { public, .. } | Self::PublicInternet { public } => public,
        }
    }

    pub(crate) fn write_target(
        &self,
        vis: Visibility,
    ) -> std::result::Result<&Database, realms_app::Error> {
        match self {
            Self::PublicInternet { .. } => Err(realms_app::Error::Invalid("read-only".into())),
            Self::Sovereign { private, public } => match vis {
                Visibility::Private => Ok(private),
                Visibility::Public => Ok(public),
            },
        }
    }

    pub(crate) fn private_write(&self) -> std::result::Result<&Database, realms_app::Error> {
        self.private_db()
            .ok_or_else(|| realms_app::Error::Invalid("read-only".into()))
    }
}

pub(crate) fn require_public(
    vis: Visibility,
    id: &str,
) -> std::result::Result<(), realms_app::Error> {
    if vis == Visibility::Public {
        Ok(())
    } else {
        Err(realms_app::Error::Missing(id.into()))
    }
}

pub(crate) fn merge_lists<T, F: Fn(&T) -> &str>(
    a: List<T>,
    b: List<T>,
    key: F,
    page: &ListRequest,
) -> List<T> {
    let mut map: BTreeMap<String, T> = BTreeMap::new();
    for item in a.items {
        map.insert(key(&item).to_string(), item);
    }
    for item in b.items {
        map.entry(key(&item).to_string()).or_insert(item);
    }
    let after = page.after.as_deref().unwrap_or("");
    let limit = usize::from(page.limit);
    let mut out: Vec<T> = map
        .into_iter()
        .filter(|(k, _)| k.as_str() > after)
        .map(|(_, v)| v)
        .collect();
    let more = out.len() > limit || a.next_after.is_some() || b.next_after.is_some();
    out.truncate(limit);
    let next_after = (more && out.len() == limit)
        .then(|| out.last().map(|x| key(x).to_string()))
        .flatten();
    List {
        items: out,
        next_after,
    }
}
