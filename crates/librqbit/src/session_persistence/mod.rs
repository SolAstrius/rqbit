pub mod json;
#[cfg(feature = "postgres")]
pub mod postgres;

use std::{collections::HashSet, path::PathBuf};

use anyhow::Context;
use async_trait::async_trait;
use bytes::Bytes;
use futures::stream::BoxStream;
use librqbit_core::Id20;
use librqbit_core::magnet::Magnet;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    AddTorrent, AddTorrentOptions, bitv_factory::BitVFactory, session::TorrentId,
    torrent_state::ManagedTorrentHandle,
};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct SerializedTorrent {
    #[serde(
        serialize_with = "serialize_info_hash",
        deserialize_with = "deserialize_info_hash"
    )]
    info_hash: Id20,
    #[serde(skip)]
    torrent_bytes: Bytes,
    trackers: HashSet<String>,
    output_folder: PathBuf,
    only_files: Option<Vec<usize>>,
    is_paused: bool,
    #[serde(default)]
    tags: HashSet<String>,
    #[serde(default)]
    finished_at: Option<u64>,
    // Persisted so a provisional torrent's expiry survives a restart rather than being
    // renewed by it -- otherwise a session that restarts more often than the TTL would
    // never expire anything, which is the exact failure this is meant to prevent.
    #[serde(default)]
    expires_at: Option<u64>,
    // Unix timestamp (seconds) at which the torrent was added.
    //
    // Absent on records written before this field existed. The JSON store
    // backfills those from the .torrent file's mtime, which is written once when
    // the torrent is added and so is a real date rather than a guess; stores that
    // cannot do that leave it None and the API reports it as unknown.
    #[serde(default)]
    added_at: Option<u64>,
    #[serde(default)]
    ratelimits: Option<crate::limits::LimitsConfig>,
    #[serde(default)]
    file_priorities: Option<Vec<usize>>,
}

impl SerializedTorrent {
    pub fn info_hash(&self) -> &Id20 {
        &self.info_hash
    }

    /// True for records written before `added_at` existed. The store may then
    /// supply a date from whatever evidence it has.
    pub fn added_at_missing(&self) -> bool {
        self.added_at.is_none()
    }

    pub fn set_added_at(&mut self, added_at: u64) {
        self.added_at = Some(added_at);
    }
    pub fn into_add_torrent(self) -> anyhow::Result<(AddTorrent<'static>, AddTorrentOptions)> {
        let add_torrent = if !self.torrent_bytes.is_empty() {
            AddTorrent::TorrentFileBytes(self.torrent_bytes)
        } else {
            let magnet = Magnet::from_id20(
                self.info_hash,
                self.trackers.into_iter().collect(),
                self.only_files.clone(),
            )
            .to_string();
            AddTorrent::from_url(magnet)
        };

        let opts = AddTorrentOptions {
            paused: self.is_paused,
            output_folder: Some(
                self.output_folder
                    .to_str()
                    .context("broken path")?
                    .to_owned(),
            ),
            only_files: self.only_files,
            overwrite: true,
            tags: if self.tags.is_empty() {
                None
            } else {
                Some(self.tags.into_iter().collect())
            },
            finished_at: self.finished_at,
            expires_at: self.expires_at,
            added_at: self.added_at,
            file_priorities: self.file_priorities,
            ratelimits: self.ratelimits.unwrap_or_default(),
            ..Default::default()
        };

        Ok((add_torrent, opts))
    }
}

// TODO: make this info_hash first, ID-second.
#[async_trait]
pub trait SessionPersistenceStore: core::fmt::Debug + Send + Sync + BitVFactory {
    async fn next_id(&self) -> anyhow::Result<TorrentId>;
    async fn store(&self, id: TorrentId, torrent: &ManagedTorrentHandle) -> anyhow::Result<()>;
    async fn delete(&self, id: TorrentId) -> anyhow::Result<()>;
    async fn get(&self, id: TorrentId) -> anyhow::Result<SerializedTorrent>;
    async fn update_metadata(
        &self,
        id: TorrentId,
        torrent: &ManagedTorrentHandle,
    ) -> anyhow::Result<()>;
    async fn stream_all(
        &self,
    ) -> anyhow::Result<BoxStream<'_, anyhow::Result<(TorrentId, SerializedTorrent)>>>;
}

fn serialize_info_hash<S>(id: &Id20, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    id.as_string().serialize(serializer)
}

fn deserialize_info_hash<'de, D>(deserializer: D) -> Result<Id20, D::Error>
where
    D: Deserializer<'de>,
{
    Id20::deserialize(deserializer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_json(extra: &str) -> String {
        format!(
            r#"{{
                "info_hash": "f182cdfda25dbf7720498a0446552795783b4971",
                "trackers": [],
                "output_folder": "/tmp/out",
                "only_files": null,
                "is_paused": false,
                "tags": []{extra}
            }}"#
        )
    }

    /// Every session file written before expiries existed lacks the field entirely. Those
    /// records must still load, as torrents that never expire -- a stricter requirement than
    /// "it round-trips", and the one that decides whether an upgrade eats someone's session.
    #[test]
    fn deserializes_record_written_before_expiries_existed() {
        let st: SerializedTorrent = serde_json::from_str(&record_json("")).unwrap();
        assert_eq!(st.expires_at, None);
        assert_eq!(st.finished_at, None);

        let (_, opts) = st.into_add_torrent().unwrap();
        assert_eq!(opts.expires_at, None);
    }

    #[test]
    fn expiry_survives_a_round_trip_and_reaches_add_options() {
        let st: SerializedTorrent =
            serde_json::from_str(&record_json(r#", "expires_at": 1750000000"#)).unwrap();
        assert_eq!(st.expires_at, Some(1750000000));

        // Re-serializing and reading it back is what a restart actually does.
        let reloaded: SerializedTorrent =
            serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
        assert_eq!(reloaded.expires_at, Some(1750000000));

        // The absolute instant must reach the session unchanged: if this were converted to
        // a duration anywhere along the way, every restart would renew the expiry and a
        // provisional torrent would outlive the crash it exists to survive.
        let (_, opts) = reloaded.into_add_torrent().unwrap();
        assert_eq!(opts.expires_at, Some(1750000000));
    }
}
