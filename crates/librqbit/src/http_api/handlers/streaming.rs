use std::{io::SeekFrom, sync::Arc};

use anyhow::Context;
use axum::{
    extract::{Path, State},
    response::IntoResponse,
};
use bytes::Bytes;
use http::{HeaderMap, HeaderValue, StatusCode};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt};
use tracing::{debug, trace};

use super::ApiState;
use crate::{
    WithStatus,
    api::{Result, TorrentIdOrHash},
};

#[derive(Deserialize)]
pub struct StreamPathParams {
    id: TorrentIdOrHash,
    file_id: usize,
    #[serde(rename = "filename")]
    _filename: Option<Arc<str>>,
}

pub async fn h_torrent_stream_file(
    State(state): State<ApiState>,
    Path(StreamPathParams { id, file_id, .. }): Path<StreamPathParams>,
    headers: http::HeaderMap,
) -> Result<impl IntoResponse> {
    trace!(?id, ?file_id, "acquiring stream");
    let mut stream = state.api.api_stream(id, file_id).await?;
    let mut status = StatusCode::OK;
    let mut output_headers = HeaderMap::new();
    output_headers.insert("Accept-Ranges", HeaderValue::from_static("bytes"));

    const DLNA_TRANSFER_MODE: &str = "transferMode.dlna.org";
    const DLNA_GET_CONTENT_FEATURES: &str = "getcontentFeatures.dlna.org";
    const DLNA_CONTENT_FEATURES: &str = "contentFeatures.dlna.org";

    if headers
        .get(DLNA_TRANSFER_MODE)
        .map(|v| matches!(v.as_bytes(), b"Streaming" | b"streaming"))
        .unwrap_or(false)
    {
        output_headers.insert(DLNA_TRANSFER_MODE, HeaderValue::from_static("Streaming"));
    }

    if headers
        .get(DLNA_GET_CONTENT_FEATURES)
        .map(|v| v.as_bytes() == b"1")
        .unwrap_or(false)
    {
        output_headers.insert(
            DLNA_CONTENT_FEATURES,
            HeaderValue::from_static("DLNA.ORG_OP=01"),
        );
    }

    if let Ok(mime) = state.api.torrent_file_mime_type(id, file_id) {
        output_headers.insert(http::header::CONTENT_TYPE, HeaderValue::from_static(mime));
    }

    let range_header = headers.get(http::header::RANGE);
    debug!(torrent_id=%id, file_id=file_id, range=?range_header, "request for HTTP stream");

    let range = range_header
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes="))
        .and_then(|v| v.split_once('-'))
        .and_then(|(start, end)| {
            let start = start.parse::<u64>().ok()?;
            let end = if end.is_empty() {
                None
            } else {
                Some(end.parse::<u64>().ok()?.saturating_add(1))
            };
            Some((start, end))
        });

    let stream: Box<dyn AsyncRead + Send + Unpin> = if let Some((start, end)) = range {
        status = StatusCode::PARTIAL_CONTENT;

        if start >= stream.len() || end.is_some_and(|end| end <= start || end > stream.len()) {
            return Err(anyhow::anyhow!("bad range"))
                .with_status(StatusCode::RANGE_NOT_SATISFIABLE);
        }

        let end = end.unwrap_or(stream.len());

        stream
            .seek(SeekFrom::Start(start))
            .await
            .context("error seeking")?;

        let to_take = end - start;

        output_headers.insert(
            http::header::CONTENT_LENGTH,
            HeaderValue::from_maybe_shared(Bytes::from(to_take.to_string())).unwrap(),
        );
        output_headers.insert(
            http::header::CONTENT_RANGE,
            HeaderValue::from_maybe_shared(Bytes::from(format!(
                "bytes {}-{}/{}",
                start,
                end.saturating_sub(1),
                stream.len()
            )))
            .unwrap(),
        );
        Box::new(stream.take(to_take))
    } else {
        output_headers.insert(
            http::header::CONTENT_LENGTH,
            HeaderValue::from_maybe_shared(Bytes::from(stream.len().to_string())).unwrap(),
        );
        Box::new(stream)
    };

    let s = tokio_util::io::ReaderStream::with_capacity(stream, 65536);
    Ok((status, (output_headers, axum::body::Body::from_stream(s))))
}

// -----------------------------------------------------------------------------
// Sparse reads
// -----------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct PeekRequest {
    file_id: usize,
    /// `[[offset, len], ...]` within the file. May overlap, need not be sorted.
    ranges: Vec<(u64, u64)>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

/// `POST /torrents/{id}/peek`
///
/// Body is [`PeekRequest`]; the response body is the requested ranges
/// concatenated in request order, as `application/octet-stream`. The caller
/// knows each range's length, so no framing is sent.
///
/// `x-rqbit-verified` is the header that matters: `false` means at least one
/// range came out of a partial piece and its hash was never checked, so the
/// bytes are whatever a peer supplied. `x-rqbit-unverified-ranges` lists the
/// indices of those ranges. Both are always present.
pub async fn h_torrent_peek(
    State(state): State<ApiState>,
    Path(id): Path<TorrentIdOrHash>,
    axum::Json(req): axum::Json<PeekRequest>,
) -> Result<impl IntoResponse> {
    const DEFAULT_TIMEOUT_MS: u64 = 60_000;
    const MAX_TIMEOUT_MS: u64 = 600_000;
    let timeout = std::time::Duration::from_millis(
        req.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS).min(MAX_TIMEOUT_MS),
    );
    if req.ranges.is_empty() {
        return Err(crate::ApiError::from(anyhow::anyhow!("no ranges requested"))
            .with_status(StatusCode::BAD_REQUEST));
    }
    let result = state
        .api
        .api_peek(id, req.file_id, &req.ranges, timeout)
        .await?;

    let unverified: Vec<usize> = result
        .ranges
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.verified && r.len > 0)
        .map(|(i, _)| i)
        .collect();

    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(
        "x-rqbit-verified",
        HeaderValue::from_static(if result.all_verified { "true" } else { "false" }),
    );
    if let Ok(v) = HeaderValue::from_str(&serde_json::to_string(&unverified).unwrap_or_default()) {
        headers.insert("x-rqbit-unverified-ranges", v);
    }
    if let Ok(v) = HeaderValue::from_str(&result.waited.as_millis().to_string()) {
        headers.insert("x-rqbit-waited-ms", v);
    }
    Ok((headers, result.data))
}
