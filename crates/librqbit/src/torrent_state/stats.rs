use std::time::Duration;

use serde::Serialize;

use super::{TorrentStateLive, live::stats::snapshot::StatsSnapshot};
use size_format::SizeFormatterBinary as SF;

#[derive(Serialize, Default, Debug)]
pub struct LiveStats {
    pub snapshot: StatsSnapshot,
    pub average_piece_download_time: Option<Duration>,
    pub download_speed: Speed,
    pub upload_speed: Speed,
    pub time_remaining: Option<DurationWithHumanReadable>,
}

impl std::fmt::Display for LiveStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "down speed: {}", self.download_speed)?;
        if let Some(time_remaining) = &self.time_remaining {
            write!(f, ", eta: {time_remaining}")?;
        }
        write!(f, ", up speed: {}", self.upload_speed)?;
        Ok(())
    }
}

impl From<&TorrentStateLive> for LiveStats {
    fn from(live: &TorrentStateLive) -> Self {
        let snapshot = live.stats_snapshot();
        let down_estimator = live.down_speed_estimator();
        let up_estimator = live.up_speed_estimator();

        Self {
            average_piece_download_time: snapshot.average_piece_download_time(),
            snapshot,
            download_speed: down_estimator.mbps().into(),
            upload_speed: up_estimator.mbps().into(),
            time_remaining: down_estimator
                .time_remaining()
                .map(DurationWithHumanReadable),
        }
    }
}

#[derive(Clone, Copy, Serialize, Debug)]
pub enum TorrentStatsState {
    #[serde(rename = "initializing")]
    Initializing,
    #[serde(rename = "live")]
    Live,
    #[serde(rename = "paused")]
    Paused,
    #[serde(rename = "error")]
    Error,
}

impl std::fmt::Display for TorrentStatsState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TorrentStatsState::Initializing => f.write_str("initializing"),
            TorrentStatsState::Live => f.write_str("live"),
            TorrentStatsState::Paused => f.write_str("paused"),
            TorrentStatsState::Error => f.write_str("error"),
        }
    }
}

#[derive(Serialize, Debug)]
pub struct TorrentStats {
    pub state: TorrentStatsState,
    pub file_progress: Vec<u64>,
    pub error: Option<String>,
    pub progress_bytes: u64,
    pub uploaded_bytes: u64,
    /// Bytes of the SELECTED files — what "progress" is measured against, and
    /// 0 when nothing is selected. Not the size of the torrent; see
    /// `torrent_bytes`.
    pub total_bytes: u64,
    /// Size of the whole torrent, regardless of what is selected. Always the
    /// same number for a given torrent.
    ///
    /// Without this a consumer has no way to tell "a 0-byte torrent" from "a
    /// 1.5 GB torrent with nothing selected": both report total_bytes 0,
    /// progress 0/0, and therefore finished. Renderers that divide by
    /// total_bytes then show a large torrent as "0 Bytes, 100%, Done", which is
    /// three wrong answers in a row.
    #[serde(default)]
    pub torrent_bytes: u64,
    /// True when the selection is empty — nothing is being downloaded and
    /// `finished` is vacuously true. Peek reads still work against it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nothing_selected: bool,
    pub finished: bool,
    /// Upload/download ratio (uploaded_bytes / progress_bytes), 0 if nothing downloaded yet.
    /// Provided so API consumers don't have to recompute it (and divide-by-zero).
    pub ratio: f64,
    /// Estimated seconds until completion, if known. Mirrors `live.time_remaining` as a
    /// plain number so consumers don't have to parse a human-readable string, and is
    /// present regardless of which state field carries the estimate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_seconds: Option<u64>,
    /// Unix timestamp (seconds) at which the torrent finished downloading, if known.
    /// Enables seed-time based removal in downstream clients.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// Unix timestamp (seconds) after which the session removes this torrent by itself, if
    /// an expiry was set. Present only on provisional torrents -- something added to be
    /// inspected before anyone committed to keeping it. Absent once committed (or never set).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// Number of pieces with an outstanding sparse read (torrent_state::peek).
    /// Peeked bytes deliberately do NOT move progress_bytes or file_progress —
    /// they are unverified and are never counted as downloaded — so without
    /// this a client would see peers active on a "finished" torrent and have no
    /// way to explain it. Zero for every torrent nobody is peeking.
    #[serde(skip_serializing_if = "crate::torrent_state::stats::is_zero")]
    #[serde(default)]
    pub peek_pieces: usize,
    pub live: Option<LiveStats>,
}

pub(crate) fn is_zero(v: &usize) -> bool {
    *v == 0
}

impl std::fmt::Display for TorrentStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: ", self.state)?;
        if let Some(error) = &self.error {
            return write!(f, "{error}");
        }
        write!(
            f,
            "{} ({})",
            self.progress_percent_human_readable(),
            self.progress_bytes_human_readable()
        )?;
        if let Some(live) = &self.live {
            write!(f, " [{live}]")?;
        }
        Ok(())
    }
}

impl TorrentStats {
    pub fn progress_percent_human_readable(&self) -> impl std::fmt::Display {
        struct Percents {
            progress: u64,
            total: u64,
        }
        impl std::fmt::Display for Percents {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                if self.total == 0 {
                    return write!(f, "N/A");
                }
                let pct = self.progress as f64 / self.total as f64 * 100f64;
                write!(f, "{pct:.2}%")
            }
        }
        Percents {
            progress: self.progress_bytes,
            total: self.total_bytes,
        }
    }

    pub fn progress_bytes_human_readable(&self) -> impl std::fmt::Display {
        struct Progress {
            progress: u64,
            total: u64,
        }
        impl std::fmt::Display for Progress {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{} / {}", SF::new(self.progress), SF::new(self.total))
            }
        }
        Progress {
            progress: self.progress_bytes,
            total: self.total_bytes,
        }
    }
}

fn format_seconds_to_time(seconds: u64, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;

    if hours > 0 {
        write!(f, "{hours}h {minutes}m")
    } else if minutes > 0 {
        write!(f, "{minutes}m {seconds}s")
    } else {
        write!(f, "{seconds}s")
    }
}

pub struct DurationWithHumanReadable(Duration);

impl DurationWithHumanReadable {
    pub fn as_secs(&self) -> u64 {
        self.0.as_secs()
    }
}

impl core::fmt::Display for DurationWithHumanReadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> core::fmt::Result {
        format_seconds_to_time(self.0.as_secs(), f)
    }
}

impl core::fmt::Debug for DurationWithHumanReadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self}")
    }
}

impl Serialize for DurationWithHumanReadable {
    fn serialize<S>(&self, serializer: S) -> core::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        struct Tmp {
            duration: Duration,
            human_readable: String,
        }
        Tmp {
            duration: self.0,
            human_readable: self.to_string(),
        }
        .serialize(serializer)
    }
}

#[derive(Default)]
pub struct Speed {
    pub mbps: f64,
}

impl Speed {
    fn new(mbps: f64) -> Self {
        Self { mbps }
    }

    #[allow(clippy::cast_possible_truncation)]
    pub const fn as_bytes(&self) -> u64 {
        (self.mbps * 1024f64 * 1024f64) as u64
    }
}

impl From<f64> for Speed {
    fn from(mbps: f64) -> Self {
        Self::new(mbps)
    }
}

impl core::fmt::Display for Speed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:.2} MiB/s", self.mbps)
    }
}

impl core::fmt::Debug for Speed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self}")
    }
}

impl Serialize for Speed {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        struct Tmp {
            mbps: f64,
            // Plain bytes/sec, so consumers don't have to convert from mbps.
            bytes: u64,
            human_readable: String,
        }
        Tmp {
            mbps: self.mbps,
            bytes: self.as_bytes(),
            human_readable: self.to_string(),
        }
        .serialize(serializer)
    }
}
