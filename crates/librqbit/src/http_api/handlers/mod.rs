mod configure;
mod dht;
mod logging;
mod other;
mod playlist;
mod streaming;
mod torrents;

use std::sync::Arc;

#[cfg(feature = "webui")]
use axum::response::Redirect;

use axum::{
    Router,
    extract::{DefaultBodyLimit, State},
    response::IntoResponse,
    routing::{get, post},
};
use http::request::Parts;

use super::HttpApi;
type ApiState = Arc<HttpApi>;

#[allow(unused_variables)]
async fn h_api_root(State(state): State<ApiState>, parts: Parts) -> impl IntoResponse {
    // If browser, and webui enabled, redirect to web
    #[cfg(feature = "webui")]
    {
        if parts
            .headers
            .get("Accept")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|h| h.contains("text/html"))
        {
            return Redirect::temporary("./web/").into_response();
        }
    }

    let json = serde_json::json!({
        "apis": {
            "GET /": "list all available APIs",
            "GET /dht/stats": "DHT stats",
            "GET /dht/table": "DHT routing table",
            "GET /torrents": "List torrents",
            "GET /torrents/playlist": "Generate M3U8 playlist for all files in all torrents",
            "GET /stats": "Global session stats",
            "GET /metrics": "Prometheus metrics",
            "GET /stream_logs": "Continuously stream logs",
            "GET /web/": "Web UI",
            "GET /torrents/playlist": "Playlist for supported players",
            "GET /torrents/{id_or_infohash}": "Torrent details",
            "GET /torrents/{id_or_infohash}/metadata": "Download the corresponding torrent file",
            "GET /torrents/{id_or_infohash}/haves": "The bitfield of have pieces",
            "GET /torrents/{id_or_infohash}/piece_map": "Piece map. Accept: application/octet-stream returns the have/selected/partial bitfields back to back (see x-bitfield-planes); ?fill=true and ?availability=true append one byte per piece each (x-byte-planes) for how full each piece is and how many connected peers advertise it.",
            "GET /torrents/{id_or_infohash}/playlist": "Generate M3U8 playlist for this torrent",
            "GET /torrents/{id_or_infohash}/stats/v1": "Torrent stats",
            "GET|POST /torrents/{id_or_infohash}/limits": "Per-torrent rate limits, on top of the session-wide ones. POST {\"upload_bps\": N|null, \"download_bps\": N|null}.",
            "GET|POST /torrents/{id_or_infohash}/file_priorities": "The order files are downloaded in, as file indices. POST {\"order\": [..]|null}; null restores the default (by name).",
            "GET /torrents/{id_or_infohash}/peer_stats": "Per peer stats",
            "GET /torrents/{id_or_infohash}/peer_stats/prometheus": "Per peer stats in prometheus format",
            "GET /torrents/{id_or_infohash}/stream/{file_idx}": "Stream a file. Accepts Range header to seek.",
            "POST /torrents/{id_or_infohash}/peek": "Sparse read: fetch only the chunks covering the given byte ranges. POST {\"file_id\": 0, \"ranges\": [[offset, len], ...]}. Bytes may be UNVERIFIED - see the x-rqbit-verified response header.",
            "GET /torrents/{id_or_infohash}/playlist": "Playlist for supported players",
            "POST /torrents": "Add a torrent here. magnet: or http:// or a local file.",
            "POST /torrents/create": "Create a torrent and start seeding. Body should be a local folder",
            "POST /torrents/resolve_magnet": "Resolve a magnet to torrent file bytes",
            "POST /torrents/{id_or_infohash}/pause": "Pause torrent",
            "POST /torrents/{id_or_infohash}/start": "Resume torrent",
            "POST /torrents/{id_or_infohash}/forget": "Forget about the torrent, keep the files",
            "POST /torrents/{id_or_infohash}/delete": "Forget about the torrent, remove the files",
            "POST /torrents/{id_or_infohash}/add_peers": "Add peers (newline-delimited)",
            "POST /torrents/{id_or_infohash}/update_only_files": "Change the selection of files to download. You need to POST json of the following form {\"only_files\": [0, 1, 2]}",
            "POST /torrents/{id_or_infohash}/update_tags": "Set the torrent's tags/labels. POST json of the form {\"tags\": [\"foo\", \"bar\"]}",
            "POST /torrents/{id_or_infohash}/update_expiry": "Set or clear when the session may remove this torrent by itself. POST {\"expires_at\": <unix seconds>} or {\"expire_after_secs\": N}; null clears it, committing a provisional torrent permanently.",
            "POST /rust_log": "Set RUST_LOG to this post launch (for debugging)",
        },
        "server": "rqbit",
        "version": env!("CARGO_PKG_VERSION"),
        "default_output_folder": state.api.session().output_folder().to_string_lossy(),
    });

    ([("Content-Type", "application/json")], axum::Json(json)).into_response()
}

/// Cap on a `.torrent` posted to `POST /torrents` as raw bytes. See the route.
const TORRENT_BODY_LIMIT: usize = 64 * 1024 * 1024;

pub fn make_api_router(state: ApiState) -> Router {
    let mut api_router = Router::new()
        .route("/", get(h_api_root))
        .route("/stream_logs", get(logging::h_stream_logs))
        .route("/rust_log", post(logging::h_set_rust_log))
        .route("/dht/stats", get(dht::h_dht_stats))
        .route("/dht/table", get(dht::h_dht_table))
        .route("/stats", get(torrents::h_session_stats))
        .route("/torrents", get(torrents::h_torrents_list))
        .route("/torrents/{id}", get(torrents::h_torrent_details))
        .route("/torrents/{id}/haves", get(torrents::h_torrent_haves))
        .route(
            "/torrents/{id}/piece_map",
            get(torrents::h_torrent_piece_map),
        )
        .route("/torrents/{id}/metadata", get(torrents::h_metadata))
        .route("/torrents/{id}/stats", get(torrents::h_torrent_stats_v0))
        .route("/torrents/{id}/stats/v1", get(torrents::h_torrent_stats_v1))
        .route("/torrents/{id}/peer_stats", get(torrents::h_peer_stats))
        .route(
            "/torrents/{id}/peer_stats/prometheus",
            get(torrents::h_peer_stats_prometheus),
        )
        .route("/torrents/{id}/peek", post(streaming::h_torrent_peek))
        .route("/torrents/{id}/playlist", get(playlist::h_torrent_playlist))
        .route("/torrents/playlist", get(playlist::h_global_playlist))
        .route("/torrents/resolve_magnet", post(other::h_resolve_magnet))
        .route(
            "/torrents/{id}/stream/{file_id}",
            get(streaming::h_torrent_stream_file),
        )
        .route(
            "/torrents/{id}/stream/{file_id}/{*filename}",
            get(streaming::h_torrent_stream_file),
        )
        .route("/torrents/limits", get(configure::h_get_session_ratelimits))
        .route("/torrents/{id}/limits", get(torrents::h_torrent_limits_get))
        .route(
            "/torrents/{id}/file_priorities",
            get(torrents::h_torrent_file_priorities_get),
        );

    if !state.opts.read_only {
        api_router = api_router
            // A .torrent posted as raw bytes can be far larger than axum's
            // 2 MB default: the piece hashes are small, but the FILE LIST is
            // not, and archive collection torrents carry hundreds of thousands
            // of entries. Anna's Archive ships ~3 MB ones routinely, and they
            // came back as "Failed to buffer the request body: length limit
            // exceeded" — a 413 that reads as a rejected torrent rather than a
            // framework default. The body is buffered only for as long as it
            // takes to parse.
            .route(
                "/torrents",
                post(torrents::h_torrents_post).layer(DefaultBodyLimit::max(TORRENT_BODY_LIMIT)),
            )
            .route(
                "/torrents/limits",
                post(configure::h_update_session_ratelimits),
            )
            .route(
                "/torrents/{id}/pause",
                post(torrents::h_torrent_action_pause),
            )
            .route(
                "/torrents/{id}/start",
                post(torrents::h_torrent_action_start),
            )
            .route(
                "/torrents/{id}/forget",
                post(torrents::h_torrent_action_forget),
            )
            .route(
                "/torrents/{id}/delete",
                post(torrents::h_torrent_action_delete),
            )
            .route(
                "/torrents/{id}/update_only_files",
                post(torrents::h_torrent_action_update_only_files),
            )
            .route(
                "/torrents/{id}/update_tags",
                post(torrents::h_torrent_action_update_tags),
            )
            .route(
                "/torrents/{id}/update_expiry",
                post(torrents::h_torrent_action_update_expiry),
            )
            .route(
                "/torrents/{id}/limits",
                post(torrents::h_torrent_limits_set),
            )
            .route(
                "/torrents/{id}/file_priorities",
                post(torrents::h_torrent_file_priorities_set),
            )
            .route("/torrents/{id}/add_peers", post(torrents::h_add_peers))
            .route("/torrents/create", post(torrents::h_create_torrent));
    }

    api_router.with_state(state)
}
