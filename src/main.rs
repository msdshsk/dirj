mod entry;
mod list;
mod registry;
mod server;
mod watch;

use clap::{Parser, Subcommand};
use list::{list_dir, ListOptions};
use std::path::PathBuf;
use std::time::Duration;

/// dirj: list a directory as JSON, with an optional live-watch HTTP server.
#[derive(Parser)]
#[command(name = "dirj", version)]
struct Cli {
    /// Directory to list (defaults to the current directory)
    path: Option<PathBuf>,

    /// Include hidden (dotfile) entries
    #[arg(short, long)]
    all: bool,

    /// Pretty-print the JSON output
    #[arg(long)]
    pretty: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Start (or no-op if already running) the shared local daemon.
    ///
    /// The daemon serves any number of directories at once, multiplexed by the
    /// `path` query parameter — no need to run one process per project:
    ///   GET /list?path=<dir>&all=<bool>
    ///   GET /watch?path=<dir>&recursive=<bool>   (Server-Sent Events)
    Daemon {
        /// Port to listen on
        #[arg(short, long, default_value_t = 7878)]
        port: u16,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    match cli.command {
        None => run_list(cli.path, cli.all, cli.pretty),
        Some(Commands::Daemon { port }) => run_daemon(port).await,
    }
}

fn run_list(path: Option<PathBuf>, all: bool, pretty: bool) -> anyhow::Result<()> {
    let root = path.unwrap_or_else(|| PathBuf::from("."));
    let entries = list_dir(&root, &ListOptions { all })?;

    let output = if pretty {
        serde_json::to_string_pretty(&entries)?
    } else {
        serde_json::to_string(&entries)?
    };
    println!("{output}");
    Ok(())
}

async fn run_daemon(port: u16) -> anyhow::Result<()> {
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // A daemon is presumably already listening on this port; treat this
            // as success so callers can blindly "ensure the daemon is running".
            println!("dirj daemon already running on http://127.0.0.1:{port}");
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };

    let registry = registry::WatchRegistry::new();
    registry.spawn_sweeper(Duration::from_secs(5));

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    let state = server::AppState {
        registry,
        shutdown: shutdown_rx,
    };
    let app = server::build_router(state);

    println!(
        "dirj daemon v{} listening on http://127.0.0.1:{port}  (GET /list?path=..., GET /watch?path=..., GET /health)",
        env!("CARGO_PKG_VERSION")
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(wait_for_shutdown_signal(shutdown_tx))
        .await?;
    Ok(())
}

/// Waits for SIGTERM (or Ctrl-C) and, once received, flips the shutdown watch so
/// axum stops accepting new connections and open SSE streams close themselves.
async fn wait_for_shutdown_signal(tx: tokio::sync::watch::Sender<bool>) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(e) => eprintln!("failed to install SIGTERM handler: {e}"),
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    println!("dirj daemon shutting down (signal received)...");
    let _ = tx.send(true);
}
