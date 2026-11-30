use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use tracing_subscriber::EnvFilter;

mod admin;
mod api;
mod cache;
mod config;
mod delete;
mod emoji;
mod fetch;
mod files;
mod games;
mod gifs;
mod meeting;
mod oauth;
mod redact;
mod routes;
mod sounds;
mod stream;

use config::Config;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let path: PathBuf = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("CHADD_CONFIG"))
        .unwrap_or_else(|| "chadd.toml".into())
        .into();
    let config = Config::load(&path)?;
    let listen = config.listen;
    let state = Arc::new(routes::AppState::new(config)?);
    if state.config.discord_games {
        tokio::spawn(games::refresh(state.clone()));
    }
    tokio::spawn(delete::worker(state.clone()));
    let app = routes::router(state.clone());

    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .with_context(|| format!("binding {listen}"))?;
    tracing::info!(%listen, "chadd listening");
    let restarting = Arc::new(AtomicBool::new(false));
    axum::serve(listener, app)
        .with_graceful_shutdown({
            let restarting = restarting.clone();
            async move {
                let restart = tokio::select! {
                    _ = tokio::signal::ctrl_c() => false,
                    () = state.restart.notified() => true,
                    () = hangup(&path) => true,
                };
                if restart {
                    restarting.store(true, Ordering::Relaxed);
                    // Open requests get a moment to finish; then they're cut.
                    tokio::spawn(async {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        start_over();
                    });
                }
            }
        })
        .await?;
    if restarting.load(Ordering::Relaxed) {
        start_over();
    }
    Ok(())
}

/// Resolves on a SIGHUP (`systemctl reload`, `rc-service chadd reload`) once
/// the config at `path` loads; a broken one is logged and chadd stays up.
async fn hangup(path: &Path) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::hangup()) {
            Ok(mut hup) => {
                while hup.recv().await.is_some() {
                    match Config::load(path) {
                        Ok(_) => return tracing::info!("SIGHUP: reloading config"),
                        Err(e) => tracing::error!("SIGHUP: not reloading: {e:#}"),
                    }
                }
            }
            Err(e) => tracing::warn!("no SIGHUP reload: {e}"),
        }
    }
    let _ = path;
    std::future::pending().await
}

/// Runs chadd again from the top, with the same arguments, so it reads its
/// config anew (D110). In place where it can be, so a container's PID 1 stays.
fn start_over() -> ! {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let exe = std::env::current_exe();
    tracing::warn!("restarting");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        if let Ok(exe) = &exe {
            let e = std::process::Command::new(exe).args(&args).exec();
            tracing::error!("restarting {}: {e}", exe.display());
        }
        // Whatever supervises chadd starts it again.
        std::process::exit(1);
    }
    #[cfg(not(unix))]
    {
        let started = exe.and_then(|exe| std::process::Command::new(exe).args(&args).spawn());
        if let Err(e) = started {
            tracing::error!("restarting: {e}");
            std::process::exit(1);
        }
        std::process::exit(0);
    }
}

/// Locks `m`, recovering from poisoning: one panicked request mustn't
/// take every later one down with it.
fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
