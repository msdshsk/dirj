use crate::entry::DirEntryJson;
use crate::list::{list_dir, list_dir_recursive, ListOptions};
use crate::registry::WatchRegistry;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use futures_util::stream::Stream;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;
use tokio_stream::wrappers::BroadcastStream;

#[derive(Clone)]
pub struct AppState {
    pub registry: WatchRegistry,
    pub shutdown: watch::Receiver<bool>,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/list", get(list_handler))
        .route("/watch", get(watch_handler))
        .route("/health", get(health_handler))
        .with_state(Arc::new(state))
}

#[derive(Serialize)]
struct HealthResponse {
    version: &'static str,
}

async fn health_handler() -> impl IntoResponse {
    Json(HealthResponse {
        version: env!("CARGO_PKG_VERSION"),
    })
}

#[derive(Deserialize)]
struct ListQuery {
    path: String,
    all: Option<bool>,
}

async fn list_handler(Query(q): Query<ListQuery>) -> impl IntoResponse {
    let root = match PathBuf::from(&q.path).canonicalize() {
        Ok(p) => p,
        Err(e) => return (StatusCode::BAD_REQUEST, format!("invalid path: {e}")).into_response(),
    };

    let opts = ListOptions {
        all: q.all.unwrap_or(false),
    };
    match list_dir(&root, &opts) {
        Ok(entries) => Json(entries).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct WatchQuery {
    path: String,
    recursive: Option<bool>,
}

#[derive(Serialize)]
struct SyncEvent {
    event: &'static str,
    path: String,
    entries: Vec<DirEntryJson>,
}

async fn watch_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<WatchQuery>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, (StatusCode, String)> {
    let root = PathBuf::from(&q.path)
        .canonicalize()
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("invalid path: {e}")))?;
    let recursive = q.recursive.unwrap_or(true);

    // Snapshot the current contents first so the client has a baseline before any
    // delta events arrive. Matches the watch's scope: recursive sync for a recursive
    // watch, top-level-only sync for a non-recursive one, since change events won't
    // reach further than that scope either. Includes hidden entries since deltas aren't filtered.
    let opts = ListOptions { all: true };
    let entries = if recursive {
        list_dir_recursive(&root, &opts).unwrap_or_default()
    } else {
        list_dir(&root, &opts).unwrap_or_default()
    };
    let sync = SyncEvent {
        event: "sync",
        path: root.to_string_lossy().into_owned(),
        entries,
    };
    let sync_json = serde_json::to_string(&sync).unwrap();
    let sync_stream = futures_util::stream::once(async move { Ok(Event::default().data(sync_json)) });

    let rx = state
        .registry
        .subscribe(root, recursive)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let change_stream = BroadcastStream::new(rx).filter_map(|msg| {
        futures_util::future::ready(match msg {
            Ok(json) => Some(Ok(Event::default().data(json))),
            Err(_lagged) => None,
        })
    });

    // On daemon shutdown, end the stream (closing the SSE connection cleanly /
    // sending EOF) instead of letting axum's graceful shutdown wait forever on
    // a connection that never completes on its own.
    let mut shutdown_rx = state.shutdown.clone();
    let shutdown = async move {
        let _ = shutdown_rx.wait_for(|done| *done).await;
    };
    let stream = sync_stream.chain(change_stream).take_until(shutdown);

    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}
