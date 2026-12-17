#![forbid(unsafe_code)]
use leptos_config::LeptosOptions;
use realms_core::{ExposureMode, validate_sovereign_bind};
use realms_service::{
    CustodyStore, Database, public_internet_router, router_with_options, sovereign_router,
};
use std::{
    env,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::net::TcpListener;

fn default_vault_dir() -> PathBuf {
    if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join(".local/share/moiric/realms")
    } else {
        PathBuf::from(".realms-vault")
    }
}

fn load_bearer_token(path: &Path) -> Result<Arc<String>, Box<dyn std::error::Error>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode() & 0o777;
        if mode != 0o400 && mode != 0o600 {
            return Err(format!(
                "bearer token file {} must have 0400 or 0600 permissions (found {:04o})",
                path.display(),
                mode
            )
            .into());
        }
    }
    let token = std::fs::read_to_string(path)?.trim().to_string();
    if token.len() < 16 {
        return Err("bearer token must be at least 16 characters".into());
    }
    Ok(Arc::new(token))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() == 1 && args[0] == "seed" {
        let database =
            Database::open(env::var("REALMS_DB").unwrap_or_else(|_| "realms.sqlite3".into()))?;
        database.seed_demo().await?;
        println!("Demo library is ready.");
        return Ok(());
    }

    let mut exposure = ExposureMode::Sovereign;
    let mut vault_dir: Option<PathBuf> = None;
    let mut public_db: Option<PathBuf> = None;
    let mut bearer_file: Option<PathBuf> = None;
    let mut bind_override: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--exposure" if i + 1 < args.len() => {
                exposure = ExposureMode::parse(&args[i + 1])?;
                i += 2;
            }
            "--vault-dir" if i + 1 < args.len() => {
                vault_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--public-db" if i + 1 < args.len() => {
                public_db = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--bearer-token-file" if i + 1 < args.len() => {
                bearer_file = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--bind" if i + 1 < args.len() => {
                bind_override = Some(args[i + 1].clone());
                i += 2;
            }
            other => {
                return Err(format!(
                    "unexpected argument '{other}'; usage: realms-service [seed | --exposure sovereign|public-internet --vault-dir <dir> --public-db <path> --bearer-token-file <path> --bind <addr>]"
                )
                .into());
            }
        }
    }

    let mut options = LeptosOptions::builder()
        .output_name("realms")
        .site_root(env::var("LEPTOS_SITE_ROOT").unwrap_or_else(|_| "target/site".into()))
        .build();
    let address: SocketAddr = bind_override
        .or_else(|| env::var("REALMS_BIND").ok())
        .or_else(|| env::var("LEPTOS_SITE_ADDR").ok())
        .unwrap_or_else(|| "127.0.0.1:3000".into())
        .parse()?;
    options.site_addr = address;
    if let Ok(port) = env::var("LEPTOS_RELOAD_PORT") {
        options.reload_port = port.parse()?;
    }

    let app = match exposure {
        ExposureMode::Sovereign => {
            let token = bearer_file.as_deref().map(load_bearer_token).transpose()?;
            validate_sovereign_bind(address.ip(), token.is_some())?;
            if let Ok(legacy_db) = env::var("REALMS_DB")
                && vault_dir.is_none()
            {
                let database = Database::open(legacy_db)?;
                router_with_options(database, options)
            } else {
                let dir = vault_dir.unwrap_or_else(default_vault_dir);
                let store = CustodyStore::open_sovereign(&dir)?;
                sovereign_router(store, options, token)
            }
        }
        ExposureMode::PublicInternet => {
            let db_path = public_db.unwrap_or_else(|| {
                vault_dir
                    .unwrap_or_else(default_vault_dir)
                    .join("public.sqlite3")
            });
            let store = CustodyStore::open_public_internet(&db_path)?;
            public_internet_router(store, options)
        }
    };

    let listener = TcpListener::bind(address).await?;
    eprintln!("Realms listening on {}", listener.local_addr()?);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
