use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    io::Read,
    net::SocketAddr,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use crate::{
    ApiError, CreateTorrentOptions, FileInfos, ManagedTorrent, ManagedTorrentShared,
    api::TorrentIdOrHash,
    api_error::WithStatus,
    bitv_factory::{BitVFactory, NonPersistentBitVFactory},
    create_torrent,
    create_torrent_file::CreateTorrentResult,
    dht_utils::{ReadMetainfoResult, read_metainfo_from_peer_receiver},
    ip_ranges::IpRanges,
    limits::{Limits, LimitsConfig},
    listen::{Accept, ListenerOptions},
    merge_streams::merge_streams,
    peer_connection::PeerConnectionOptions,
    read_buf::ReadBuf,
    session_persistence::{SessionPersistenceStore, json::JsonSessionPersistenceStore},
    session_stats::SessionStats,
    spawn_utils::BlockingSpawner,
    storage::{
        BoxStorageFactory, StorageFactoryExt, TorrentStorage, filesystem::FilesystemStorageFactory,
    },
    stream_connect::{
        ConnectionKind, ConnectionOptions, SocksProxyConfig, StreamConnector, StreamConnectorArgs,
    },
    torrent_state::{
        ManagedTorrentHandle, ManagedTorrentLocked, ManagedTorrentOptions, ManagedTorrentState,
        TorrentMetadata, TorrentStateLive, initializing::TorrentStateInitializing, now_unix_secs,
    },
    type_aliases::{BoxAsyncReadVectored, BoxAsyncWrite, PeerStream},
};
use anyhow::{Context, bail};
use arc_swap::ArcSwapOption;
use bencode::bencode_serialize_to_writer;
use buffers::{ByteBuf, ByteBufOwned};
use bytes::Bytes;
use clone_to_owned::CloneToOwned;
use dht::{Dht, DhtBuilder, DhtConfig, Id20, PersistentDht, PersistentDhtConfig};
use futures::{
    FutureExt, Stream, StreamExt, TryFutureExt,
    future::BoxFuture,
    stream::{BoxStream, FuturesUnordered},
};
use http::StatusCode;
use itertools::Itertools;
use librqbit_core::{
    crate_version,
    directories::get_configuration_directory,
    magnet::Magnet,
    peer_id::generate_azereus_style,
    spawn_utils::spawn_with_cancel,
    torrent_metainfo::{TorrentMetaV1Owned, ValidatedTorrentMetaV1Info},
};
use librqbit_lsd::{LocalServiceDiscovery, LocalServiceDiscoveryOptions};
use librqbit_utp::BindDevice;
use parking_lot::RwLock;
use peer_binary_protocol::Handshake;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio_util::sync::{CancellationToken, DropGuard};
use tracing::{Instrument, debug, debug_span, error, info, trace, warn};
use tracker_comms::{TrackerComms, TrackerResolveCache, UdpTrackerClient};

pub const SUPPORTED_SCHEMES: [&str; 3] = ["http:", "https:", "magnet:"];

/// How often the session looks for torrents whose expiry has lapsed. Expiries are set in
/// minutes (a client inspecting a torrent before committing to it), so this only has to be
/// small relative to that; the sweep itself is a read of the torrent map.
const EXPIRY_SWEEP_INTERVAL: Duration = Duration::from_secs(10);

pub type TorrentId = usize;

struct ParsedTorrentFile {
    meta: TorrentMetaV1Owned,
    torrent_bytes: Bytes,
}

fn torrent_from_bytes(bytes: Bytes) -> anyhow::Result<ParsedTorrentFile> {
    trace!(
        "all fields in torrent: {:#?}",
        bencode::dyn_from_bytes::<ByteBuf>(&bytes)
    );
    let parsed = librqbit_core::torrent_metainfo::torrent_from_bytes(&bytes)?;
    Ok(ParsedTorrentFile {
        meta: parsed.clone_to_owned(Some(&bytes)),
        torrent_bytes: bytes,
    })
}

#[derive(Default)]
pub struct SessionDatabase {
    torrents: HashMap<TorrentId, ManagedTorrentHandle>,
}

impl SessionDatabase {
    fn add_torrent(&mut self, torrent: ManagedTorrentHandle, id: TorrentId) {
        self.torrents.insert(id, torrent);
    }

    fn get_by_info_hash(&self, info_hash: Id20) -> Option<&ManagedTorrentHandle> {
        self.torrents.values().find(|t| t.info_hash() == info_hash)
    }
}

/// Re-opens the startup peer gate when dropped, so the gate can never stay closed
/// (which would wedge all peer connectivity) if the reload task exits early via an
/// error or panic. Belt-and-suspenders alongside the explicit open on the happy path.
struct OpenLatchOnDrop(Arc<Session>);
impl Drop for OpenLatchOnDrop {
    fn drop(&mut self) {
        let _ = self.0.peers_unblocked_tx.send_replace(true);
    }
}

pub struct Session {
    // Core state and services
    pub(crate) db: RwLock<SessionDatabase>,
    // Serializes adding torrents, so that storage can be initialized (disk I/O) between the
    // duplicate check and the insert without holding the "db" lock.
    add_lock: tokio::sync::Mutex<()>,
    next_id: AtomicUsize,
    pub(crate) bitv_factory: Arc<dyn BitVFactory>,
    pub(crate) trust_fastresume: bool,
    // Startup peer-activity gate. `false` while the initial persistence reload's
    // checks are draining, then `true`. Live torrents wait on it before connecting
    // out to peers, so startup disk I/O isn't contended. Default `true` (no gating).
    pub(crate) peers_unblocked_tx: tokio::sync::watch::Sender<bool>,
    // In-flight initial checks; lets the reload know when it has drained.
    pub(crate) pending_inits: AtomicUsize,
    spawner: BlockingSpawner,

    // Network
    peer_id: Id20,
    announce_port: Option<u16>,
    listen_addr: Option<SocketAddr>,
    dht: Option<Dht>,
    pub(crate) connector: Arc<StreamConnector>,
    reqwest_client: reqwest::Client,
    udp_tracker_client: UdpTrackerClient,
    // Shared across all torrents so that the same tracker hostname isn't
    // resolved once per (torrent, tracker) announce loop.
    tracker_resolve_cache: TrackerResolveCache,
    // When set, udp:// trackers are skipped (a proxy is configured but UDP-over-SOCKS5
    // couldn't be established, so using them would leak the real IP).
    skip_udp_trackers: bool,
    disable_trackers: bool,

    // Lifecycle management
    cancellation_token: CancellationToken,
    _cancellation_token_drop_guard: DropGuard,

    // Runtime settings
    output_folder: PathBuf,
    peer_opts: PeerConnectionOptions,
    default_storage_factory: Option<BoxStorageFactory>,
    persistence: Option<Arc<dyn SessionPersistenceStore>>,
    trackers: HashSet<url::Url>,

    lsd: Option<LocalServiceDiscovery>,

    // Limits and throttling
    pub(crate) concurrent_initialize_semaphore: Arc<tokio::sync::Semaphore>,
    pub ratelimits: Limits,

    pub blocklist: IpRanges,
    pub allowlist: Option<IpRanges>,

    // Monitoring / tracing / logging
    pub(crate) stats: Arc<SessionStats>,
    root_span: Option<tracing::Span>,

    // Feature flags
    #[cfg(feature = "disable-upload")]
    _disable_upload: bool,
    pub ipv4_only: bool,
    pub peer_limit: Option<usize>,
    pub seeding_peer_limit: Option<usize>,
    pub max_peer_states: Option<usize>,
    client_name_and_version: String,
}

async fn torrent_from_url(
    reqwest_client: &reqwest::Client,
    url: &str,
) -> anyhow::Result<ParsedTorrentFile> {
    let response = reqwest_client
        .get(url)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .context("error downloading torrent metadata")?;
    if !response.status().is_success() {
        bail!("GET {} returned {}", url, response.status())
    }
    let b = response
        .bytes()
        .await
        .with_context(|| format!("error reading response body from {url}"))?;
    torrent_from_bytes(b).context("error decoding torrent")
}

fn compute_only_files_regex<ByteBuf: AsRef<[u8]>>(
    torrent: &ValidatedTorrentMetaV1Info<ByteBuf>,
    filename_re: &str,
) -> anyhow::Result<Vec<usize>> {
    let filename_re = regex::Regex::new(filename_re).context("filename regex is incorrect")?;
    let mut only_files = Vec::new();
    for (idx, fd) in torrent.iter_file_details().enumerate() {
        let full_path = fd.filename.to_pathbuf();
        if filename_re.is_match(full_path.to_str().unwrap()) {
            only_files.push(idx);
        }
    }
    if only_files.is_empty() {
        bail!("none of the filenames match the given regex")
    }
    Ok(only_files)
}

fn compute_only_files(
    info: &ValidatedTorrentMetaV1Info<ByteBufOwned>,
    only_files: Option<Vec<usize>>,
    only_files_regex: Option<String>,
    list_only: bool,
) -> anyhow::Result<Option<Vec<usize>>> {
    match (only_files, only_files_regex) {
        (Some(_), Some(_)) => {
            bail!("only_files and only_files_regex are mutually exclusive");
        }
        (Some(only_files), None) => {
            let total_files = info.iter_file_lengths().count();
            for id in only_files.iter().copied() {
                if id >= total_files {
                    bail!("file id {} is out of range", id);
                }
            }
            // An EMPTY list is legal and means "select nothing": add the torrent,
            // resolve its metadata, download none of it. That is the honest way
            // to say "I only want to peek at this" — the alternative people
            // reach for otherwise is selecting the smallest file as a decoy,
            // which downloads a file nobody asked for and misreports progress.
            Ok(Some(only_files))
        }
        (None, Some(filename_re)) => {
            let only_files = compute_only_files_regex(info, &filename_re)?;
            for (idx, fd) in info.iter_file_details().enumerate() {
                if !only_files.contains(&idx) {
                    continue;
                }
                if !list_only {
                    info!(filename=?fd.filename, "will download");
                }
            }
            Ok(Some(only_files))
        }
        (None, None) => Ok(None),
    }
}

fn merge_two_optional_streams<T>(
    s1: Option<impl Stream<Item = T> + Unpin + Send + 'static>,
    s2: Option<impl Stream<Item = T> + Unpin + Send + 'static>,
) -> Option<BoxStream<'static, T>> {
    match (s1, s2) {
        (Some(s1), None) => Some(Box::pin(s1)),
        (None, Some(s2)) => Some(Box::pin(s2)),
        (Some(s1), Some(s2)) => Some(Box::pin(merge_streams(s1, s2))),
        (None, None) => None,
    }
}

/// Options for adding new torrents to the session.
//
// Serialize/deserialize is for Tauri.
#[derive(Default, Serialize, Deserialize)]
pub struct AddTorrentOptions {
    /// Start in paused state.
    #[serde(default)]
    pub paused: bool,
    /// A regex to only download files matching it.
    pub only_files_regex: Option<String>,
    /// An explicit list of file IDs to download.
    /// To see the file indices, run with "list_only".
    pub only_files: Option<Vec<usize>>,
    /// Allow writing on top of existing files, including when resuming a torrent.
    /// You probably want to set it, however for safety it's not default.
    ///
    /// Even when all the torrent pieces have been written, `overwrite` needs to
    /// be enabled in order to resume/seed the torrent.
    #[serde(default)]
    pub overwrite: bool,
    /// Only list the files in the torrent without starting it.
    #[serde(default)]
    pub list_only: bool,
    /// The output folder for the torrent. If not set, the session's default one will be used.
    pub output_folder: Option<String>,
    /// Sub-folder within session's default output folder. Will error if "output_folder" if also set.
    /// By default, multi-torrent files are downloaded to a sub-folder.
    pub sub_folder: Option<String>,
    /// Peer connection options, timeouts etc. If not set, session's defaults will be used.
    pub peer_opts: Option<PeerConnectionOptions>,

    /// Force a refresh interval for polling trackers.
    pub force_tracker_interval: Option<Duration>,

    #[serde(default)]
    pub disable_trackers: bool,

    #[serde(default)]
    pub ratelimits: LimitsConfig,

    /// Extra BEP 19 web seeds (HTTP mirrors) on top of any the torrent declares. Useful for
    /// magnets, which carry no url-list.
    pub webseeds: Option<Vec<String>>,

    /// Initial peers to start of with.
    pub initial_peers: Option<Vec<SocketAddr>>,

    /// Max concurrent connected peers while still downloading.
    pub peer_limit: Option<usize>,

    /// Max concurrent connected peers once the torrent is finished. Defaults to `peer_limit`
    /// when unset, i.e. the previous behaviour of one limit for both states.
    pub seeding_peer_limit: Option<usize>,

    /// Max retained peer-state entries per torrent (live + idle). Bounds memory growth from
    /// peer discovery; idle (dead/not-needed) entries are reaped down to this. Defaults to 2000.
    pub max_peer_states: Option<usize>,

    /// This is used to restore the session from serialized state.
    pub preferred_id: Option<usize>,

    #[serde(skip)]
    pub storage_factory: Option<BoxStorageFactory>,

    // Custom trackers
    pub trackers: Option<Vec<String>>,

    /// Tags/labels to assign to the torrent. Used to restore the session from serialized state.
    #[serde(default)]
    pub tags: Option<Vec<String>>,

    /// Unix timestamp (seconds) at which the torrent finished downloading.
    /// Used to restore the session from serialized state.
    #[serde(default)]
    pub finished_at: Option<u64>,

    /// Unix timestamp (seconds) after which the session may remove this torrent by itself.
    ///
    /// Add a torrent with this set when it is *provisional* -- added only so it can be
    /// inspected (metadata resolved, a range `peek`ed) before anyone commits to keeping it.
    /// If the decision never arrives the session drops it instead of retaining it forever.
    /// Clear it with [`Session::update_expiry`] to commit the torrent permanently.
    ///
    /// Absolute rather than a duration so it survives a restart without the clock resetting:
    /// a torrent reloaded from persistence expires at the instant it was always going to.
    #[serde(default)]
    pub expires_at: Option<u64>,

    /// Unix timestamp (seconds) at which this torrent was added.
    ///
    /// Used to restore the session: a reloaded torrent keeps the date it was
    /// originally added rather than the date the process last started. Left unset
    /// for a genuinely new torrent, which then gets "now".
    #[serde(default)]
    pub added_at: Option<u64>,

    /// Explicit file download order, as file indices. `None` is the default
    /// (by name). Used to restore the session.
    #[serde(default)]
    pub file_priorities: Option<Vec<usize>>,
}

pub struct ListOnlyResponse {
    pub info_hash: Id20,
    pub info: ValidatedTorrentMetaV1Info<ByteBufOwned>,
    pub only_files: Option<Vec<usize>>,
    pub output_folder: PathBuf,
    pub seen_peers: Vec<SocketAddr>,
    pub torrent_bytes: Bytes,
}

#[allow(clippy::large_enum_variant)]
pub enum AddTorrentResponse {
    AlreadyManaged(TorrentId, ManagedTorrentHandle),
    ListOnly(ListOnlyResponse),
    Added(TorrentId, ManagedTorrentHandle),
}

impl AddTorrentResponse {
    pub fn into_handle(self) -> Option<ManagedTorrentHandle> {
        match self {
            Self::AlreadyManaged(_, handle) => Some(handle),
            Self::ListOnly(_) => None,
            Self::Added(_, handle) => Some(handle),
        }
    }
}

pub fn read_local_file_including_stdin(filename: &str) -> anyhow::Result<Vec<u8>> {
    let mut buf = Vec::new();
    if filename == "-" {
        std::io::stdin()
            .read_to_end(&mut buf)
            .context("error reading stdin")?;
    } else {
        std::fs::File::open(filename)
            .context("error opening")?
            .read_to_end(&mut buf)
            .context("error reading")?;
    }
    Ok(buf)
}

pub enum AddTorrent<'a> {
    Url(Cow<'a, str>),
    TorrentFileBytes(Bytes),
}

impl<'a> AddTorrent<'a> {
    // Don't call this from HTTP API.
    #[inline(never)]
    pub fn from_cli_argument(path: &'a str) -> anyhow::Result<Self> {
        if SUPPORTED_SCHEMES.iter().any(|s| path.starts_with(s)) {
            return Ok(Self::Url(Cow::Borrowed(path)));
        }
        if path.len() == 40 && !Path::new(path).exists() && Magnet::parse(path).is_ok() {
            return Ok(Self::Url(Cow::Borrowed(path)));
        }
        Self::from_local_filename(path)
    }

    pub fn from_url(url: impl Into<Cow<'a, str>>) -> Self {
        Self::Url(url.into())
    }

    pub fn from_bytes(bytes: impl Into<Bytes>) -> Self {
        Self::TorrentFileBytes(bytes.into())
    }

    // Don't call this from HTTP API.
    #[inline(never)]
    pub fn from_local_filename(filename: &str) -> anyhow::Result<Self> {
        let file = read_local_file_including_stdin(filename)
            .with_context(|| format!("error reading local file {filename:?}"))?;
        Ok(Self::TorrentFileBytes(file.into()))
    }

    pub fn into_bytes(self) -> Bytes {
        match self {
            Self::Url(s) => s.into_owned().into_bytes().into(),
            Self::TorrentFileBytes(b) => b,
        }
    }
}

pub enum SessionPersistenceConfig {
    /// The filename for persistence. By default uses an OS-specific folder.
    Json { folder: Option<PathBuf> },
    #[cfg(feature = "postgres")]
    Postgres { connection_string: String },
}

impl SessionPersistenceConfig {
    pub fn default_json_persistence_folder() -> anyhow::Result<PathBuf> {
        let dir = get_configuration_directory("session")?;
        Ok(dir.data_dir().to_owned())
    }
}

#[derive(Default)]
pub struct SessionOptions {
    /// Turn on to disable DHT.
    pub disable_dht: bool,
    /// Turn on to disable DHT persistence. By default it will re-use stored DHT
    /// configuration, including the port it listens on.
    pub disable_dht_persistence: bool,
    /// Pass in to configure DHT persistence filename. This can be used to run multiple
    /// librqbit instances at a time.
    pub dht_config: Option<PersistentDhtConfig>,
    /// A list o DHT bootstrap nodes as strings of the form host:port or ip:port
    pub dht_bootstrap_addrs: Option<Vec<String>>,

    /// What network device to bind to for DHT, BT-UDP, BT-TCP, trackers and LSD.
    /// On OSX will use IP(V6)_BOUND_IF, on Linux will use SO_BINDTODEVICE.
    pub bind_device_name: Option<String>,

    /// Disable tracker communication
    pub disable_trackers: bool,

    /// Enable fastresume, to restore state quickly after restart.
    pub fastresume: bool,

    /// When fastresume is enabled, trust on-disk data whose size+mtime are
    /// unchanged since the bitfield was last persisted, skipping the full
    /// checksum spot-check (a few random pieces are still verified). Intended
    /// for integrity-checking filesystems (ZFS, btrfs). No effect without
    /// fastresume.
    pub trust_fastresume: bool,

    /// Turn on to dump session contents into a file periodically, so that on next start
    /// all remembered torrents will continue where they left off.
    pub persistence: Option<SessionPersistenceConfig>,

    /// The peer ID to use. If not specified, a random one will be generated.
    pub peer_id: Option<Id20>,

    /// Options for listening on TCP and/or uTP for incoming connections.
    pub listen: Option<ListenerOptions>,
    /// Options for connecting to peers (for outgiong connections).
    pub connect: Option<ConnectionOptions>,

    pub default_storage_factory: Option<BoxStorageFactory>,

    pub cancellation_token: Option<CancellationToken>,

    /// how many concurrent torrent initializations can happen
    pub concurrent_init_limit: Option<usize>,

    /// How many blocking threads does the tokio runtime have.
    /// Will limit blocking work to that number to avoid starving the runtime.
    pub runtime_worker_threads: Option<usize>,

    /// the root span to use. If not set will be None.
    pub root_span: Option<tracing::Span>,

    pub ratelimits: LimitsConfig,

    pub blocklist_url: Option<String>,
    pub allowlist_url: Option<String>,

    // The list of tracker URLs to always use for each torrent.
    pub trackers: HashSet<url::Url>,

    /// Default peer limit per torrent while downloading.
    pub peer_limit: Option<usize>,

    /// Default peer limit per torrent once finished. Falls back to `peer_limit`.
    pub seeding_peer_limit: Option<usize>,

    /// Default max retained peer-state entries per torrent.
    pub max_peer_states: Option<usize>,

    #[cfg(feature = "disable-upload")]
    pub disable_upload: bool,

    /// Disable LSD multicast
    pub disable_local_service_discovery: bool,

    /// Force IPv4 only.
    pub ipv4_only: bool,

    /// Override the client name and version used in User-Agent headers and
    /// peer extended handshakes. Defaults to "rqbit X.Y.Z".
    pub client_name_and_version: Option<String>,
}

fn torrent_file_from_info_bytes(info_bytes: &[u8], trackers: &[url::Url]) -> anyhow::Result<Bytes> {
    #[derive(Serialize)]
    struct Tmp<'a> {
        announce: &'a str,
        #[serde(rename = "announce-list")]
        announce_list: &'a [&'a [url::Url]],
        info: bencode::raw_value::RawValue<&'a [u8]>,
    }

    let mut w = Vec::new();
    let v = Tmp {
        info: bencode::raw_value::RawValue(info_bytes),
        announce: trackers.first().map(|s| s.as_str()).unwrap_or(""),
        announce_list: &[trackers],
    };
    bencode_serialize_to_writer(&v, &mut w)?;
    Ok(w.into())
}

pub(crate) struct CheckedIncomingConnection {
    pub kind: ConnectionKind,
    pub addr: SocketAddr,
    pub reader: BoxAsyncReadVectored,
    pub writer: BoxAsyncWrite,
    pub read_buf: ReadBuf,
    pub handshake: Handshake,
}

struct InternalAddResult {
    info_hash: Id20,
    metadata: Option<TorrentMetadata>,
    trackers: Vec<url::Url>,
    webseeds: Vec<url::Url>,
    name: Option<String>,
}

impl Session {
    /// The session's HTTP client. Proxy- and bind-device-aware, so anything using it (tracker
    /// announces, web seeds) egresses the same way peer traffic does.
    pub(crate) fn reqwest_client(&self) -> &reqwest::Client {
        &self.reqwest_client
    }

    /// Create a new session with default options.
    /// The passed in folder will be used as a default unless overridden per torrent.
    /// It will run a DHT server/client, a TCP listener and .
    #[inline(never)]
    pub fn new(default_output_folder: PathBuf) -> BoxFuture<'static, anyhow::Result<Arc<Self>>> {
        Self::new_with_opts(default_output_folder, SessionOptions::default())
    }

    pub fn cancellation_token(&self) -> &CancellationToken {
        &self.cancellation_token
    }

    /// The session's default output folder, where torrents are downloaded unless overridden.
    pub fn output_folder(&self) -> &Path {
        &self.output_folder
    }

    pub fn client_name_and_version(&self) -> &str {
        &self.client_name_and_version
    }

    /// Create a new session with options.
    #[inline(never)]
    pub fn new_with_opts(
        default_output_folder: PathBuf,
        mut opts: SessionOptions,
    ) -> BoxFuture<'static, anyhow::Result<Arc<Self>>> {
        async move {
            let peer_id = opts
                .peer_id
                .unwrap_or_else(|| generate_azereus_style(*b"rQ", crate_version!()));
            let token = opts.cancellation_token.take().unwrap_or_default();

            #[cfg(feature = "disable-upload")]
            if opts.disable_upload {
                warn!("uploading disabled");
            }

            let bind_device = match opts.bind_device_name.as_ref() {
                Some(name) => Some(
                    BindDevice::new_from_name(name)
                        .with_context(|| format!("error creating bind device {name}"))?,
                ),
                None => None,
            };

            let listen_result = if let Some(listen_opts) = opts.listen.take() {
                Some(
                    listen_opts
                        .start(
                            opts.root_span.as_ref().and_then(|s| s.id()),
                            token.child_token(),
                            bind_device.as_ref(),
                        )
                        .await
                        .context("error starting listeners")?,
                )
            } else {
                None
            };

            let proxy_url: Option<String> = opts
                .connect
                .as_ref()
                .and_then(|s| s.proxy_url.clone());
            let proxy_config = match proxy_url.as_ref() {
                Some(pu) => Some(
                    SocksProxyConfig::parse(pu)
                        .with_context(|| format!("error parsing proxy url {pu}"))?
                        .with_ipv4_only(opts.ipv4_only),
                ),
                None => None,
            };

            let dht = if opts.disable_dht {
                None
            } else {
                // DHT runs over UDP. With a SOCKS5 proxy configured, tunnel it through a
                // UDP ASSOCIATE so we don't leak the real IP. If the proxy can't do UDP,
                // disable DHT entirely rather than sending queries directly.
                let injected_socket: Option<Box<dyn dht::DhtSocket>> = match proxy_config.as_ref()
                {
                    Some(proxy) => match proxy.udp_associate(bind_device.as_ref()).await {
                        Ok(sock) => Some(Box::new(sock)),
                        Err(e) => {
                            warn!(
                                "disabling DHT: couldn't establish UDP-over-SOCKS5 association: {e:#}"
                            );
                            None
                        }
                    },
                    None => None,
                };

                if proxy_config.is_some() && injected_socket.is_none() {
                    // Proxy set but UDP association failed - skip DHT.
                    None
                } else {
                    let dht = if opts.disable_dht_persistence {
                        DhtBuilder::with_config(DhtConfig {
                            bootstrap_addrs: opts.dht_bootstrap_addrs.clone(),
                            cancellation_token: Some(token.child_token()),
                            bind_device: bind_device.as_ref(),
                            socket: injected_socket,
                            ..Default::default()
                        })
                        .await
                        .context("error initializing DHT")?
                    } else {
                        let pdht_config = opts.dht_config.take().unwrap_or_default();
                        PersistentDht::create(
                            Some(pdht_config),
                            Some(token.clone()),
                            bind_device.as_ref(),
                            injected_socket,
                        )
                        .await
                        .context("error initializing persistent DHT")?
                    };

                    Some(dht)
                }
            };
            let peer_opts = opts
                .connect
                .as_ref()
                .and_then(|p| p.peer_opts)
                .unwrap_or_default();

            async fn persistence_factory(
                opts: &SessionOptions,
                spawner: BlockingSpawner,
            ) -> anyhow::Result<(
                Option<Arc<dyn SessionPersistenceStore>>,
                Arc<dyn BitVFactory>,
            )> {
                macro_rules! make_result {
                    ($store:expr) => {
                        if opts.fastresume {
                            Ok((Some($store.clone()), $store))
                        } else {
                            Ok((Some($store), Arc::new(NonPersistentBitVFactory {})))
                        }
                    };
                }

                match &opts.persistence {
                    Some(SessionPersistenceConfig::Json { folder }) => {
                        let folder = match folder.as_ref() {
                            Some(f) => f.clone(),
                            None => SessionPersistenceConfig::default_json_persistence_folder()?,
                        };

                        let s = Arc::new(
                            JsonSessionPersistenceStore::new(folder, spawner)
                                .await
                                .context("error initializing JsonSessionPersistenceStore")?,
                        );

                        make_result!(s)
                    }
                    #[cfg(feature = "postgres")]
                    Some(SessionPersistenceConfig::Postgres { connection_string }) => {
                        use crate::session_persistence::postgres::PostgresSessionStorage;
                        let p = Arc::new(PostgresSessionStorage::new(connection_string).await?);
                        make_result!(p)
                    }
                    None => Ok((None, Arc::new(NonPersistentBitVFactory {}))),
                }
            }

            const DEFAULT_BLOCKING_THREADS_IF_NOT_SET: usize = 8;
            let spawner = BlockingSpawner::new(
                opts.runtime_worker_threads
                    .unwrap_or(DEFAULT_BLOCKING_THREADS_IF_NOT_SET),
            );

            let (persistence, bitv_factory) = persistence_factory(&opts, spawner.clone())
                .await
                .context("error initializing session persistence store")?;

            let client_name_and_version = opts
                .client_name_and_version
                .unwrap_or_else(|| crate::client_name_and_version().to_owned());

            let http_proxy_rules: Vec<crate::HttpProxyRule> = opts
                .connect
                .as_ref()
                .map(|c| c.http_proxy_rules.clone())
                .unwrap_or_default();
            let reqwest_client = {
                let builder = if !http_proxy_rules.is_empty() {
                    let default_proxy = proxy_url
                        .as_deref()
                        .map(url::Url::parse)
                        .transpose()
                        .context("error parsing proxy url for HTTP")?;
                    for rule in &http_proxy_rules {
                        info!(%rule, "HTTP proxy rule");
                    }
                    let proxy = reqwest::Proxy::custom(move |url| {
                        crate::http_proxy::route(&http_proxy_rules, default_proxy.as_ref(), url)
                    });
                    #[allow(unused_mut)]
                    let mut b = reqwest::Client::builder().proxy(proxy);
                    // Only matters for requests a rule sends direct.
                    #[cfg(not(windows))]
                    if proxy_url.is_none()
                        && let Some(bd) = opts.bind_device_name.as_ref()
                    {
                        b = b.interface(bd);
                    }
                    b
                } else if let Some(proxy_url) = proxy_url {
                    let proxy = reqwest::Proxy::all(proxy_url)
                        .context("error creating socks5 proxy for HTTP")?;
                    reqwest::Client::builder().proxy(proxy)
                } else {
                    #[allow(unused_mut)]
                    let mut b = reqwest::Client::builder();
                    #[cfg(not(windows))]
                    if let Some(bd) = opts.bind_device_name.as_ref() {
                        b = b.interface(bd);
                    }
                    b
                };

                builder
                    .user_agent(&client_name_and_version)
                    .build()
                    .context("error building HTTP(S) client")?
            };

            // Experimental: outbound uTP relayed through the SOCKS5 proxy. Off by
            // default (see ConnectionOptions::experimental_utp_over_socks). Builds a
            // dedicated, self-healing UDP ASSOCIATE just for uTP, mirroring the DHT
            // socket injection above.
            // Returns (the uTP-over-SOCKS socket, its STUN-discovered external mapping).
            let (utp_socket_socks, utp_external_addr) = {
                let enabled = opts
                    .connect
                    .as_ref()
                    .map(|c| c.experimental_utp_over_socks)
                    .unwrap_or(false);
                match (enabled, proxy_config.as_ref()) {
                    (true, Some(proxy)) => {
                        match crate::stream_connect::SocksUtpTransport::new(
                            proxy.clone(),
                            bind_device.clone(),
                        )
                        .await
                        {
                            Ok(transport) => {
                                // Capture the STUN-discovered mapping before the
                                // transport is moved into the UtpSocket.
                                let external = transport.external_addr();
                                let utp_opts = librqbit_utp::SocketOpts {
                                    cancellation_token: token.child_token(),
                                    dont_wait_for_lastack: true,
                                    parent_span: opts.root_span.as_ref().and_then(|s| s.id()),
                                    ..Default::default()
                                };
                                match librqbit_utp::UtpSocket::new_with_opts(
                                    transport,
                                    librqbit_utp::DefaultUtpEnvironment::default(),
                                    utp_opts,
                                ) {
                                    Ok(s) => {
                                        info!(
                                            "enabled experimental uTP-over-SOCKS for outbound peers"
                                        );
                                        (Some(s), external)
                                    }
                                    Err(e) => {
                                        warn!("couldn't create uTP-over-SOCKS socket: {e:#}");
                                        (None, None)
                                    }
                                }
                            }
                            Err(e) => {
                                warn!("couldn't establish uTP-over-SOCKS association: {e:#}");
                                (None, None)
                            }
                        }
                    }
                    _ => (None, None),
                }
            };

            let stream_connector = Arc::new(
                StreamConnector::new(StreamConnectorArgs {
                    enable_tcp: opts.connect.as_ref().map(|c| c.enable_tcp).unwrap_or(true),
                    socks_proxy_config: proxy_config.clone(),
                    utp_socket: listen_result.as_ref().and_then(|l| l.utp_socket.clone()),
                    utp_socket_socks,
                    utp_race_delay: opts.connect.as_ref().and_then(|c| c.utp_race_delay),
                    utp_external_addr,
                    bind_device: bind_device.clone(),
                    ipv4_only: opts.ipv4_only,
                    encryption: opts
                        .connect
                        .as_ref()
                        .map(|c| c.encryption)
                        .unwrap_or_default(),
                })
                .await
                .context("error creating stream connector")?,
            );

            let blocklist = if let Some(blocklist_url) = opts.blocklist_url {
                info!(url = blocklist_url, "loading p2p blocklist");
                let bl = IpRanges::load_from_url(&reqwest_client, &blocklist_url)
                    .await
                    .with_context(|| format!("error reading blocklist from {blocklist_url}"))?;
                info!(len = bl.len(), "loaded blocklist");
                bl
            } else {
                IpRanges::default()
            };

            let allowlist = if let Some(allowlist_url) = opts.allowlist_url {
                info!(url = allowlist_url, "loading p2p allowlist");
                let al = IpRanges::load_from_url(&reqwest_client, &allowlist_url)
                    .await
                    .with_context(|| format!("error reading allowlist from {allowlist_url}"))?;
                info!(len = al.len(), "loaded allowlist");
                Some(al)
            } else {
                None
            };

            // UDP trackers also run over UDP. Tunnel them through SOCKS5 UDP ASSOCIATE
            // when a proxy is set; if that fails, skip udp:// trackers entirely (the
            // udp client still binds a direct socket, but `skip_udp_trackers` keeps any
            // udp:// announce from being attempted, avoiding an IP leak).
            let (udp_tracker_socket, skip_udp_trackers) = match proxy_config.as_ref() {
                Some(proxy) => match proxy.udp_associate(bind_device.as_ref()).await {
                    Ok(sock) => (Some(Box::new(sock) as Box<dyn tracker_comms::UdpTransport>), false),
                    Err(e) => {
                        warn!(
                            "skipping UDP trackers: couldn't establish UDP-over-SOCKS5 association: {e:#}"
                        );
                        (None, true)
                    }
                },
                None => (None, false),
            };

            let udp_tracker_client =
                UdpTrackerClient::new(token.clone(), bind_device.as_ref(), udp_tracker_socket)
                    .await
                    .context("error creating UDP tracker client")?;

            let lsd = {
                if opts.disable_local_service_discovery {
                    None
                } else {
                    LocalServiceDiscovery::new(LocalServiceDiscoveryOptions {
                        cancel_token: token.clone(),
                        bind_device: bind_device.as_ref(),
                        ..Default::default()
                    })
                    .await
                    .inspect_err(|e| warn!("error starting local service discovery: {e:#}"))
                    .ok()
                }
            };

            let session = Arc::new(Self {
                persistence,
                bitv_factory,
                trust_fastresume: opts.trust_fastresume,
                peers_unblocked_tx: tokio::sync::watch::channel(true).0,
                pending_inits: AtomicUsize::new(0),
                peer_id,
                dht,
                peer_opts,
                spawner: spawner.clone(),
                output_folder: default_output_folder,
                next_id: AtomicUsize::new(0),
                db: RwLock::new(Default::default()),
                add_lock: tokio::sync::Mutex::new(()),
                _cancellation_token_drop_guard: token.clone().drop_guard(),
                cancellation_token: token,
                // Prefer the STUN-discovered uTP-over-SOCKS external port so peers/
                // rendezvous learn the endpoint they should hole-punch toward (the
                // exit IP is implied by our DHT/tracker query source — same Mullvad
                // exit). Falls back to the listener's announce port.
                announce_port: utp_external_addr
                    .map(|a| a.port())
                    .or_else(|| listen_result.as_ref().and_then(|l| l.announce_port)),
                listen_addr: listen_result.as_ref().map(|l| l.addr),
                default_storage_factory: opts.default_storage_factory,
                reqwest_client,
                connector: stream_connector,
                root_span: opts.root_span,
                stats: Arc::new(SessionStats::new()),
                concurrent_initialize_semaphore: Arc::new(tokio::sync::Semaphore::new(
                    opts.concurrent_init_limit.unwrap_or(3),
                )),
                udp_tracker_client,
                tracker_resolve_cache: TrackerResolveCache::new(),
                skip_udp_trackers,
                ratelimits: Limits::new(opts.ratelimits),
                ipv4_only: opts.ipv4_only,
                trackers: opts.trackers,
                disable_trackers: opts.disable_trackers,
                peer_limit: opts.peer_limit,
                seeding_peer_limit: opts.seeding_peer_limit,
                max_peer_states: opts.max_peer_states,
                client_name_and_version,

                #[cfg(feature = "disable-upload")]
                _disable_upload: opts.disable_upload,
                blocklist,
                allowlist,
                lsd,
            });

            if let Some(mut listen) = listen_result {
                if let Some(tcp) = listen.tcp_socket.take() {
                    let max_pending_incoming_handshake_checks =
                        listen.max_pending_incoming_handshake_checks;
                    session.spawn(
                        debug_span!(parent: session.rs(), "tcp_listen", addr = ?listen.addr),
                        "tcp_listen",
                        {
                            let this = session.clone();
                            async move {
                                this.task_listener(tcp, max_pending_incoming_handshake_checks)
                                    .await
                            }
                        },
                    );
                }
                if let Some(utp) = listen.utp_socket.take() {
                    let max_pending_incoming_handshake_checks =
                        listen.max_pending_incoming_handshake_checks;
                    session.spawn(
                        debug_span!(parent: session.rs(), "utp_listen", addr = ?listen.addr),
                        "utp_listen",
                        {
                            let this = session.clone();
                            async move {
                                this.task_listener(utp, max_pending_incoming_handshake_checks)
                                    .await
                            }
                        },
                    );
                }
                if listen.enable_upnp_port_forwarding
                    && let Some(announce_port) = listen.announce_port
                {
                    info!(port = announce_port, "starting UPnP port forwarder");
                    let bind_device = bind_device.clone();
                    session.spawn(
                        debug_span!(parent: session.rs(), "upnp_forward", port = announce_port),
                        "upnp_forward",
                        Self::task_upnp_port_forwarder(announce_port, bind_device),
                    );
                }
            }

            // Load persisted torrents in the background so session creation (and
            // therefore the HTTP API listener, which starts after it) doesn't block
            // until every torrent has been re-checked. With many torrents on slow
            // storage that reload can take minutes; doing it inline made the API
            // unreachable (502) for the whole window. Torrents now populate as they
            // load.
            if session.persistence.is_some() {
                // Close the peer gate until the reload's checks drain (re-opened at
                // the end of the spawned task below), so startup disk I/O isn't
                // contended by seeding/downloading.
                let _ = session.peers_unblocked_tx.send_replace(false);
                session.spawn(
                    debug_span!(parent: session.rs(), "load_persisted_torrents"),
                    "load_persisted_torrents",
                    {
                        let session = session.clone();
                        async move {
                            // Guarantee the gate re-opens however this task exits
                            // (success, early `?` error, or panic) - never wedge peers.
                            let _open_latch_guard = OpenLatchOnDrop(session.clone());
                            let persistence = session
                                .persistence
                                .as_ref()
                                .context("bug: persistence missing")?;
                            info!("will use {persistence:?} for session persistence");

                            let mut ps = persistence.stream_all().await?;
                            let mut added_all = false;
                            let mut futs = FuturesUnordered::new();

                            while !added_all || !futs.is_empty() {
                                // NOTE: this closure exists purely to workaround rustfmt screwing up when inlining it.
                                let add_torrent_span = |info_hash: &Id20| -> tracing::Span {
                                    debug_span!(parent: session.rs(), "add_torrent", info_hash=?info_hash)
                                };
                                tokio::select! {
                                    Some(res) = futs.next(), if !futs.is_empty() => {
                                        if let Err(e) = res {
                                            error!("error adding torrent to session: {e:#}");
                                        }
                                    }
                                    st = ps.next(), if !added_all => {
                                        match st {
                                            // One unreadable record must not stop the others
                                            // from loading.
                                            Some(Err(e)) => {
                                                error!("error reading persisted torrent: {e:#}");
                                            }
                                            Some(Ok((id, st))) => {
                                                let span = add_torrent_span(st.info_hash());
                                                let (add_torrent, mut opts) = match st.into_add_torrent() {
                                                    Ok(r) => r,
                                                    Err(e) => {
                                                        error!(id, "error restoring persisted torrent: {e:#}");
                                                        continue;
                                                    }
                                                };
                                                opts.preferred_id = Some(id);
                                                let fut = session.add_torrent(add_torrent, Some(opts));
                                                let fut = fut.instrument(span);
                                                futs.push(fut);
                                            },
                                            None => added_all = true
                                        };
                                    }
                                };
                            }

                            // All torrents added; wait for their initial checks to
                            // drain so the disk is free for fast checks, then allow
                            // peer connections. Hard timeout so a bug in the drain
                            // logic can never permanently wedge connectivity.
                            let started = tokio::time::Instant::now();
                            while session.pending_inits.load(Ordering::Acquire) > 0 {
                                if started.elapsed() >= Duration::from_secs(300) {
                                    warn!(
                                        "startup peer-block timeout reached; unblocking peers with checks still pending"
                                    );
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(200)).await;
                            }
                            let _ = session.peers_unblocked_tx.send_replace(true);
                            info!("startup reload drained; peer connections unblocked");
                            Ok(())
                        }
                    },
                );
            }

            session.start_speed_estimator_updater();
            session.start_expiry_sweeper();

            Ok(session)
        }
        .boxed()
    }

    async fn check_incoming_connection(
        self: Arc<Self>,
        addr: SocketAddr,
        kind: ConnectionKind,
        mut reader: BoxAsyncReadVectored,
        writer: BoxAsyncWrite,
    ) -> anyhow::Result<(Arc<TorrentStateLive>, CheckedIncomingConnection)> {
        let rwtimeout = self
            .peer_opts
            .read_write_timeout
            .unwrap_or_else(|| Duration::from_secs(10));

        let incoming_ip = addr.ip();
        if self.blocklist.has(incoming_ip) {
            self.stats
                .counters
                .blocked_incoming
                .fetch_add(1, Ordering::Relaxed);
            bail!("Incoming ip {incoming_ip} is in blocklist");
        }
        if self.allowlist.as_ref().is_some_and(|l| !l.has(incoming_ip)) {
            self.stats
                .counters
                .blocked_incoming
                .fetch_add(1, Ordering::Relaxed);
            bail!("Incoming ip {incoming_ip} is not in allowlist");
        }

        // MSE/PE: when obfuscation is enabled for incoming connections, peek the
        // first byte to distinguish a legacy plaintext BT handshake (pstrlen
        // 0x13 == "19") from an MSE Diffie-Hellman exchange (high-entropy first
        // byte), and run the obfuscation handshake before the BT handshake. The
        // wrapped streams transparently (de)obfuscate everything after.
        let mut writer = writer;
        let mut mse_info_hash = None;
        let encryption = self.connector.encryption();
        if encryption.enabled() {
            use tokio::io::AsyncReadExt;
            let mut first = [0u8; 1];
            let n = tokio::time::timeout(rwtimeout, reader.read(&mut first))
                .await
                .context("timeout peeking incoming connection")?
                .context("error peeking incoming connection")?;
            if n == 0 {
                bail!("peer disconnected before sending anything");
            }
            if first[0] == 0x13 {
                if matches!(encryption, crate::Encryption::Required) {
                    bail!("rejecting plaintext incoming peer: encryption required");
                }
                // Legacy plaintext peer: push the peeked byte back in front.
                reader = crate::mse::prepend(reader, vec![first[0]]);
            } else {
                let known: Vec<Id20> = self
                    .db
                    .read()
                    .torrents
                    .values()
                    .map(|t| t.info_hash())
                    .collect();
                let mse = tokio::time::timeout(
                    rwtimeout,
                    crate::mse::handshake_incoming(
                        reader,
                        writer,
                        first[0],
                        &known,
                        encryption.allow_plaintext(),
                    ),
                )
                .await
                .context("timeout during MSE handshake")?
                .context("error during MSE handshake")?;
                debug!(%addr, method = %mse.method, "accepted obfuscated (MSE) incoming connection");
                mse_info_hash = Some(mse.info_hash);
                reader = mse.reader;
                writer = mse.writer;
            }
        }

        let mut read_buf = ReadBuf::new();
        let h = read_buf
            .read_handshake(&mut reader, rwtimeout)
            .await
            .context("error reading handshake")?;
        trace!("received handshake from {addr}: {:?}", h);

        // Defend against a peer that completed the MSE handshake against one
        // torrent's SKEY but sends a BT handshake for a different info-hash.
        if let Some(mse_ih) = mse_info_hash
            && mse_ih != h.info_hash
        {
            bail!(
                "MSE SKEY info-hash {mse_ih:?} does not match BT handshake {:?}",
                h.info_hash
            );
        }

        if h.peer_id == self.peer_id {
            bail!("seems like we are connecting to ourselves, ignoring");
        }

        let torrent = self
            .db
            .read()
            .get_by_info_hash(h.info_hash)
            .cloned()
            .with_context(|| format!("didn't find a matching torrent {:?}", h.info_hash))?;

        let live = torrent
            .live_wait_initializing(Duration::from_secs(5))
            .await
            .with_context(|| {
                format!("torrent {} is not live, ignoring connection", torrent.id())
            })?;

        Ok((
            live,
            CheckedIncomingConnection {
                addr,
                reader,
                writer,
                kind,
                handshake: h,
                read_buf,
            },
        ))
    }

    pub(crate) async fn task_listener<A: Accept>(
        self: Arc<Self>,
        l: A,
        max_pending_incoming_handshake_checks: usize,
    ) -> anyhow::Result<()> {
        const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_secs(10);

        let mut futs = FuturesUnordered::new();
        let session = Arc::downgrade(&self);
        drop(self);

        // Set after accept() fails, so that we don't spin on a persistent error. It's a branch
        // of select! rather than an inline sleep so that pending checks progress meanwhile.
        let mut accept_backoff = None;

        loop {
            tokio::select! {
                _ = async { tokio::time::sleep_until(accept_backoff.unwrap()).await }, if accept_backoff.is_some() => {
                    accept_backoff = None;
                },
                r = l.accept(), if accept_backoff.is_none() && futs.len() < max_pending_incoming_handshake_checks => {
                    match r {
                        Ok((addr, (read, write))) => {
                            trace!("accepted connection from {addr}");
                            let session = session.upgrade().context("session is dead")?;
                            let span = debug_span!(parent: session.rs(), "incoming", addr=%addr);
                            futs.push(
                                session.check_incoming_connection(addr, A::KIND, Box::new(read), Box::new(write))
                                    .map_err(|e| {
                                        debug!("error checking incoming connection: {e:#}");
                                        e
                                    })
                                    .instrument(span)
                            );
                        }
                        Err(e) => {
                            warn!("error accepting: {e:#}");
                            accept_backoff = Some(tokio::time::Instant::now() + ACCEPT_ERROR_BACKOFF);
                        }
                    }
                },
                // The pattern must also match failed checks: at the pending limit accept() is
                // disabled, and a refuted pattern would leave select! with no branches (a panic).
                Some(res) = futs.next(), if !futs.is_empty() => {
                    // Errors were already logged by map_err above.
                    if let Ok((live, checked)) = res {
                        let (addr, kind) = (checked.addr, checked.kind);
                        if let Err(e) = live.add_incoming_peer(checked) {
                            warn!(?addr, ?kind, "error handing over incoming connection: {e:#}");
                        }
                    }
                },
            }
        }
    }

    async fn task_upnp_port_forwarder(
        port: u16,
        bind_device: Option<BindDevice>,
    ) -> anyhow::Result<()> {
        let pf = librqbit_upnp::UpnpPortForwarder::new(vec![port], None, bind_device)?;
        pf.run_forever().await
    }

    pub fn get_dht(&self) -> Option<&Dht> {
        self.dht.as_ref()
    }

    fn merge_peer_opts(&self, other: Option<PeerConnectionOptions>) -> PeerConnectionOptions {
        let other = match other {
            Some(o) => o,
            None => self.peer_opts,
        };
        PeerConnectionOptions {
            connect_timeout: other.connect_timeout.or(self.peer_opts.connect_timeout),
            read_write_timeout: other
                .read_write_timeout
                .or(self.peer_opts.read_write_timeout),
            keep_alive_interval: other
                .keep_alive_interval
                .or(self.peer_opts.keep_alive_interval),
        }
    }

    /// Spawn a task in the context of the session.
    #[track_caller]
    pub fn spawn(
        &self,
        span: tracing::Span,
        name: impl Into<Cow<'static, str>>,
        fut: impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    ) {
        spawn_with_cancel(span, name, self.cancellation_token.clone(), fut);
    }

    pub(crate) fn rs(&self) -> Option<tracing::Id> {
        self.root_span.as_ref().and_then(|s| s.id())
    }

    /// Stop the session and all managed tasks.
    pub async fn stop(&self) {
        let torrents = self
            .db
            .read()
            .torrents
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for torrent in torrents {
            if let Err(e) = torrent.pause() {
                debug!("error pausing torrent: {e:#}");
            }
        }
        self.cancellation_token.cancel();
        // this sucks, but hopefully will be enough
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    /// Run a callback given the currently managed torrents.
    pub fn with_torrents<R>(
        &self,
        callback: impl Fn(&mut dyn Iterator<Item = (TorrentId, &ManagedTorrentHandle)>) -> R,
    ) -> R {
        callback(&mut self.db.read().torrents.iter().map(|(id, t)| (*id, t)))
    }

    /// Add a torrent to the session.
    #[inline(never)]
    pub fn add_torrent<'a>(
        self: &'a Arc<Self>,
        add: AddTorrent<'a>,
        opts: Option<AddTorrentOptions>,
    ) -> BoxFuture<'a, anyhow::Result<AddTorrentResponse>> {
        async move {
            let mut opts = opts.unwrap_or_default();
            let add_res = match add {
                AddTorrent::Url(magnet) if magnet.starts_with("magnet:") || magnet.len() == 40 => {
                    let magnet = Magnet::parse(&magnet)
                        .context("provided path is not a valid magnet URL")?;
                    let info_hash = magnet
                        .as_id20()
                        .context("magnet link didn't contain a BTv1 infohash")?;
                    if let Some(so) = magnet.get_select_only() {
                        // Only overwrite opts.only_files if user didn't specify
                        if opts.only_files.is_none() {
                            opts.only_files = Some(so);
                        }
                    }

                    // x.pe carries peers in the link itself - the only way to bootstrap when
                    // there is no tracker and no DHT. Additive: an explicit initial_peers list
                    // is extended, not replaced.
                    if !magnet.peers.is_empty() {
                        opts.initial_peers
                            .get_or_insert_with(Vec::new)
                            .extend(magnet.peers.iter().copied());
                    }

                    // ws and as both name an HTTP copy of the content; only BEP 19 is
                    // implemented, which is what nearly every one of them is in practice.
                    let webseeds = magnet
                        .http_sources()
                        .filter_map(|u| match url::Url::parse(u) {
                            Ok(u) if matches!(u.scheme(), "http" | "https") => Some(u),
                            Ok(u) => {
                                warn!(%u, "ignoring magnet web seed with unsupported scheme");
                                None
                            }
                            Err(e) => {
                                warn!(url = u, "ignoring unparseable magnet web seed: {e:#}");
                                None
                            }
                        })
                        .collect::<Vec<_>>();

                    InternalAddResult {
                        info_hash,
                        trackers: magnet
                            .trackers
                            .iter()
                            .filter_map(|t| url::Url::parse(t).ok())
                            .collect(),
                        metadata: None,
                        webseeds,
                        name: magnet.name.clone(),
                    }
                }
                other => {
                    let torrent = match other {
                        AddTorrent::Url(url)
                            if url.starts_with("http://") || url.starts_with("https://") =>
                        {
                            torrent_from_url(&self.reqwest_client, &url).await?
                        }
                        AddTorrent::Url(url) => {
                            bail!(
                                "unsupported URL {:?}. Supporting magnet:, http:, and https",
                                url
                            )
                        }
                        AddTorrent::TorrentFileBytes(bytes) => {
                            torrent_from_bytes(bytes).context("error decoding torrent")?
                        }
                    };

                    let mut trackers = torrent
                        .meta
                        .iter_announce()
                        .unique()
                        .filter_map(|tracker| match std::str::from_utf8(tracker.as_ref()) {
                            Ok(url) => Some(url.to_owned()),
                            Err(_) => {
                                warn!("cannot parse tracker url as utf-8, ignoring");
                                None
                            }
                        })
                        .collect::<Vec<_>>();
                    if let Some(custom_trackers) = opts.trackers.clone() {
                        trackers.extend(custom_trackers);
                    }

                    InternalAddResult {
                        info_hash: torrent.meta.info_hash,
                        metadata: Some(TorrentMetadata::new(
                            torrent.meta.info.data.validate()?,
                            torrent.torrent_bytes,
                            torrent.meta.info.raw_bytes.0,
                        )?),
                        trackers: trackers
                            .iter()
                            .filter_map(|t| url::Url::parse(t).ok())
                            .collect(),
                        webseeds: torrent
                            .meta
                            .url_list
                            .iter()
                            .filter_map(|u| std::str::from_utf8(u.as_ref()).ok())
                            .filter_map(|u| match url::Url::parse(u) {
                                Ok(u) if matches!(u.scheme(), "http" | "https") => Some(u),
                                Ok(u) => {
                                    warn!(%u, "ignoring web seed with unsupported scheme");
                                    None
                                }
                                Err(e) => {
                                    warn!(url = u, "ignoring unparseable web seed: {e:#}");
                                    None
                                }
                            })
                            .collect(),
                        name: None,
                    }
                }
            };

            self.add_torrent_internal(add_res, opts).await
        }
        .instrument(debug_span!(parent: self.rs(), "add_torrent"))
        .boxed()
    }

    fn get_default_subfolder_for_torrent(
        &self,
        info: &ValidatedTorrentMetaV1Info<ByteBufOwned>,
        magnet_name: Option<&str>,
    ) -> anyhow::Result<Option<PathBuf>> {
        let files = info
            .iter_file_details()
            .map(|fd| Ok((fd.filename.to_pathbuf(), fd.len)))
            .collect::<anyhow::Result<Vec<(PathBuf, u64)>>>()?;
        if files.len() < 2 {
            return Ok(None);
        }

        fn check_valid(pb: &Path) -> anyhow::Result<()> {
            if pb.components().any(|x| !matches!(x, Component::Normal(_))) {
                bail!("path traversal in torrent name detected")
            }
            Ok(())
        }

        if let Some(name) = info.name()
            && !name.is_empty()
        {
            let pb = PathBuf::from(name.as_ref());
            check_valid(&pb)?;
            return Ok(Some(pb));
        };
        if let Some(name) = magnet_name {
            let pb = PathBuf::from(name);
            check_valid(&pb)?;
            return Ok(Some(pb));
        }
        // Let the subfolder name be the longest filename
        let longest = files
            .iter()
            .max_by_key(|(_, l)| l)
            .unwrap()
            .0
            .file_stem()
            .context("can't determine longest filename")?;
        Ok::<_, anyhow::Error>(Some(PathBuf::from(longest)))
    }

    async fn add_torrent_internal(
        self: &Arc<Self>,
        add_res: InternalAddResult,
        mut opts: AddTorrentOptions,
    ) -> anyhow::Result<AddTorrentResponse> {
        let InternalAddResult {
            info_hash,
            metadata,
            trackers,
            mut webseeds,
            name,
        } = add_res;

        if let Some(extra) = opts.webseeds.clone() {
            webseeds.extend(extra.iter().filter_map(|u| url::Url::parse(u).ok()));
        }

        // Resolving a magnet needs live peers and may never finish, so don't start if the
        // torrent is already here. Races are caught by the check under add_lock below.
        if metadata.is_none()
            && !opts.list_only
            && let Some(handle) = self.get(TorrentIdOrHash::Hash(info_hash))
        {
            return Ok(AddTorrentResponse::AlreadyManaged(handle.id(), handle));
        }

        let private = metadata.as_ref().is_some_and(|m| m.info.info().private);

        let make_peer_rx = || {
            self.make_peer_rx(
                info_hash,
                trackers.clone(),
                !opts.paused && !opts.list_only,
                opts.force_tracker_interval,
                opts.initial_peers.clone().unwrap_or_default(),
                private,
            )
        };

        let mut seen_peers = Vec::new();

        let (metadata, peer_rx) = {
            match metadata {
                Some(metadata) => {
                    let mut peer_rx = None;
                    if !opts.paused && !opts.list_only {
                        peer_rx = make_peer_rx();
                    }
                    (metadata, peer_rx)
                }
                None => {
                    let peer_rx = make_peer_rx().context(
                        "no known way to resolve peers (no DHT, no trackers, no initial_peers)",
                    )?;
                    let resolved_magnet = self
                        .resolve_magnet(info_hash, peer_rx, &trackers, opts.peer_opts)
                        .await?;

                    // Add back seen_peers into the peer stream, as we consumed some peers
                    // while resolving the magnet.
                    seen_peers = resolved_magnet.seen_peers.clone();
                    let peer_rx = Some(
                        merge_streams(
                            resolved_magnet.peer_rx,
                            futures::stream::iter(resolved_magnet.seen_peers),
                        )
                        .boxed(),
                    );
                    (resolved_magnet.metadata, peer_rx)
                }
            }
        };

        trace!("Torrent metadata: {:#?}", &metadata.info.info());

        let only_files = compute_only_files(
            &metadata.info,
            opts.only_files,
            opts.only_files_regex,
            opts.list_only,
        )?;

        let output_folder = match (opts.output_folder, opts.sub_folder) {
            (None, None) => self.output_folder.join(
                self.get_default_subfolder_for_torrent(&metadata.info, name.as_deref())?
                    .unwrap_or_default(),
            ),
            (Some(o), None) => PathBuf::from(o),
            (Some(_), Some(_)) => {
                bail!("you can't provide both output_folder and sub_folder")
            }
            (None, Some(s)) => self.output_folder.join(s),
        };

        if opts.list_only {
            return Ok(AddTorrentResponse::ListOnly(ListOnlyResponse {
                info_hash,
                info: metadata.info,
                only_files,
                output_folder,
                seen_peers,
                torrent_bytes: metadata.torrent_bytes,
            }));
        }

        let storage_factory = opts
            .storage_factory
            .take()
            .or_else(|| self.default_storage_factory.as_ref().map(|f| f.clone_box()))
            .unwrap_or_else(|| FilesystemStorageFactory::default().boxed());

        let id = if let Some(id) = opts.preferred_id {
            id
        } else if let Some(p) = self.persistence.as_ref() {
            p.next_id().await?
        } else {
            self.next_id
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        };

        let _permit = self.spawner.semaphore().acquire_owned().await?;

        let (managed_torrent, metadata) = {
            let _add_guard = self.add_lock.lock().await;
            let existing = {
                let g = self.db.read();
                g.get_by_info_hash(info_hash)
                    .or_else(|| g.torrents.get(&id))
                    .cloned()
            };
            if let Some(handle) = existing {
                return Ok(AddTorrentResponse::AlreadyManaged(handle.id(), handle));
            }

            let span = debug_span!(parent: self.rs(), "torrent", id);
            let peer_opts = self.merge_peer_opts(opts.peer_opts);
            let metadata = Arc::new(metadata);
            let minfo = Arc::new(ManagedTorrentShared {
                id,
                span,
                info_hash,
                trackers: trackers.into_iter().collect(),
                webseeds,
                spawner: self.spawner.clone(),
                peer_id: self.peer_id,
                storage_factory,
                options: ManagedTorrentOptions {
                    force_tracker_interval: opts.force_tracker_interval,
                    peer_connect_timeout: peer_opts.connect_timeout,
                    peer_read_write_timeout: peer_opts.read_write_timeout,
                    allow_overwrite: opts.overwrite,
                    output_folder,
                    initial_peers: opts.initial_peers.clone().unwrap_or_default(),
                    peer_limit: opts.peer_limit.or(self.peer_limit),
                    seeding_peer_limit: opts.seeding_peer_limit.or(self.seeding_peer_limit),
                    max_peer_states: opts.max_peer_states.or(self.max_peer_states),
                    #[cfg(feature = "disable-upload")]
                    _disable_upload: self._disable_upload,
                },
                connector: self.connector.clone(),
                session: Arc::downgrade(self),
                magnet_name: name,
                client_name_and_version: self.client_name_and_version.clone(),
                added_at: opts
                    .added_at
                    .unwrap_or_else(crate::torrent_state::now_unix_secs),
                ratelimits: Arc::new(crate::limits::Limits::new(opts.ratelimits)),
                peek: Default::default(),
            });

            let initializing = Arc::new(TorrentStateInitializing::new(
                minfo.clone(),
                metadata.clone(),
                only_files.clone(),
                self.spawner
                    .block_in_place(|| minfo.storage_factory.create_and_init(&minfo, &metadata))?,
                false,
            ));
            let handle = Arc::new(ManagedTorrent {
                locked: RwLock::new(ManagedTorrentLocked {
                    paused: opts.paused,
                    state: ManagedTorrentState::Initializing(initializing),
                    only_files,
                    finished_at: opts.finished_at,
                    tags: opts.tags.clone().unwrap_or_default().into_iter().collect(),
                    expires_at: opts.expires_at,
                    file_priorities: opts.file_priorities.clone(),
                }),
                state_change_notify: Notify::new(),
                shared: minfo,
                metadata: ArcSwapOption::new(Some(metadata.clone())),
            });

            self.db.write().add_torrent(handle.clone(), id);
            (handle, metadata)
        };

        if let Some(p) = self.persistence.as_ref()
            && let Err(e) = p.store(id, &managed_torrent).await
        {
            self.db.write().torrents.remove(&id);
            return Err(e);
        }

        let _e = managed_torrent.shared.span.clone().entered();

        managed_torrent
            .start(peer_rx, opts.paused)
            .context("error starting torrent")?;

        if let Some(name) = metadata.info.name() {
            info!(?name, "added torrent");
        }

        Ok(AddTorrentResponse::Added(id, managed_torrent))
    }

    pub fn get(&self, id: TorrentIdOrHash) -> Option<ManagedTorrentHandle> {
        match id {
            TorrentIdOrHash::Id(id) => self.db.read().torrents.get(&id).cloned(),
            TorrentIdOrHash::Hash(h) => self.db.read().get_by_info_hash(h).cloned(),
        }
    }

    pub async fn delete(&self, id: TorrentIdOrHash, delete_files: bool) -> anyhow::Result<()> {
        let id = match id {
            TorrentIdOrHash::Id(id) => id,
            TorrentIdOrHash::Hash(h) => self
                .db
                .read()
                .get_by_info_hash(h)
                .map(|t| t.id())
                .context("no such torrent in db")?,
        };
        let removed = self
            .db
            .write()
            .torrents
            .remove(&id)
            .with_context(|| format!("torrent with id {id} did not exist"))?;

        if let Err(e) = removed.pause() {
            debug!("error pausing torrent before deletion: {e:#}")
        }

        let metadata = removed.metadata.load_full().expect("TODO");

        let storage = removed
            .with_state_mut(|s| match s.take() {
                ManagedTorrentState::Initializing(p) => p.files.take().ok(),
                ManagedTorrentState::Paused(p) => Some(p.files),
                ManagedTorrentState::Live(l) => l
                    .pause()
                    // inspect_err not available in 1.75
                    .map_err(|e| {
                        warn!(?id, "error pausing torrent: {e:#}");
                        e
                    })
                    .ok()
                    .map(|p| p.files),
                _ => None,
            })
            .map(Ok)
            .unwrap_or_else(|| {
                removed
                    .shared
                    .storage_factory
                    .create(removed.shared(), &metadata)
            });

        if let Some(p) = self.persistence.as_ref() {
            if let Err(e) = p.delete(id).await {
                error!(
                    ?id,
                    "error deleting torrent from persistence database: {e:#}"
                );
            } else {
                debug!(?id, "deleted torrent from persistence database")
            }
        }

        match (storage, delete_files) {
            (Err(e), true) => return Err(e).context("torrent deleted, but could not delete files"),
            (Ok(storage), true) => {
                debug!("will delete files");
                remove_files_and_dirs(&metadata.file_infos, &storage);
                if removed.shared().options.output_folder != self.output_folder
                    && let Err(e) = storage.remove_directory_if_empty(Path::new(""))
                {
                    warn!(
                        ?id,
                        "error removing {:?}: {e:#}",
                        removed.shared().options.output_folder
                    )
                }
            }
            (_, false) => {
                debug!("not deleting files")
            }
        };

        info!(id, "deleted torrent");
        Ok(())
    }

    pub fn make_peer_rx_managed_torrent(
        self: &Arc<Self>,
        t: &Arc<ManagedTorrent>,
        announce: bool,
    ) -> Option<PeerStream> {
        let is_private = t.with_metadata(|m| m.info.info().private).unwrap_or(false);
        self.make_peer_rx(
            t.info_hash(),
            t.shared().trackers.iter().cloned().collect(),
            announce,
            t.shared().options.force_tracker_interval,
            t.shared().options.initial_peers.clone(),
            is_private,
        )
    }

    // Get a peer stream from both DHT and trackers.
    fn make_peer_rx(
        self: &Arc<Self>,
        info_hash: Id20,
        mut trackers: Vec<url::Url>,
        announce: bool,
        force_tracker_interval: Option<Duration>,
        initial_peers: Vec<SocketAddr>,
        is_private: bool,
    ) -> Option<PeerStream> {
        let dht_rx = if is_private {
            None
        } else {
            self.dht.as_ref().map(|dht| {
                dht.get_peers(info_hash, if announce { self.announce_port } else { None })
            })
        };

        let lsd_rx = if is_private {
            None
        } else {
            self.lsd.as_ref().map(|lsd| {
                lsd.announce(info_hash, if announce { self.announce_port } else { None })
            })
        };

        if self.disable_trackers {
            trackers.clear();
        } else if is_private {
            // Never add the session-wide trackers here: announcing a private torrent to them
            // would leak it.
            if trackers.len() > 1 {
                warn!(
                    ?info_hash,
                    "private trackers are not fully implemented, so using only the first tracker"
                );
                trackers.truncate(1);
            }
        } else {
            trackers.extend(self.trackers.iter().cloned());
        }

        let tracker_rx_stats = PeerRxTorrentInfo {
            info_hash,
            session: self.clone(),
        };
        let tracker_rx = TrackerComms::start(
            info_hash,
            self.peer_id,
            trackers.into_iter().collect(),
            Box::new(tracker_rx_stats),
            force_tracker_interval,
            self.announce_port().unwrap_or(4240),
            self.reqwest_client.clone(),
            self.udp_tracker_client.clone(),
            self.tracker_resolve_cache.clone(),
            self.skip_udp_trackers,
        );

        let initial_peers_rx = if initial_peers.is_empty() {
            None
        } else {
            Some(futures::stream::iter(initial_peers))
        };
        merge_two_optional_streams(
            merge_two_optional_streams(
                merge_two_optional_streams(dht_rx, tracker_rx),
                initial_peers_rx,
            ),
            lsd_rx,
        )
    }

    pub(crate) async fn try_update_persistence_metadata(&self, handle: &ManagedTorrentHandle) {
        if let Some(p) = self.persistence.as_ref()
            && let Err(e) = p.update_metadata(handle.id(), handle).await
        {
            warn!(storage=?p, error=?e, "error updating metadata")
        }
    }

    pub async fn pause(&self, handle: &ManagedTorrentHandle) -> anyhow::Result<()> {
        handle.pause()?;
        self.try_update_persistence_metadata(handle).await;
        Ok(())
    }

    pub async fn unpause(self: &Arc<Self>, handle: &ManagedTorrentHandle) -> anyhow::Result<()> {
        let peer_rx = self.make_peer_rx_managed_torrent(handle, true);
        handle.start(peer_rx, false)?;
        self.try_update_persistence_metadata(handle).await;
        Ok(())
    }

    pub async fn update_only_files(
        self: &Arc<Self>,
        handle: &ManagedTorrentHandle,
        only_files: &HashSet<usize>,
    ) -> anyhow::Result<()> {
        handle.update_only_files(only_files)?;
        self.try_update_persistence_metadata(handle).await;
        Ok(())
    }

    /// Set this torrent's rate limits and persist them.
    pub async fn update_ratelimits(
        self: &Arc<Self>,
        handle: &ManagedTorrentHandle,
        limits: crate::limits::LimitsConfig,
    ) -> anyhow::Result<()> {
        let shared = handle.shared();
        if shared.ratelimits.get_config() == limits {
            return Ok(());
        }
        shared.ratelimits.set_upload_bps(limits.upload_bps);
        shared.ratelimits.set_download_bps(limits.download_bps);
        self.try_update_persistence_metadata(handle).await;
        Ok(())
    }

    /// Set the file download order and persist it.
    pub async fn update_file_priorities(
        self: &Arc<Self>,
        handle: &ManagedTorrentHandle,
        order: Option<Vec<usize>>,
    ) -> anyhow::Result<()> {
        if handle.set_file_priorities(order) {
            self.try_update_persistence_metadata(handle).await;
        }
        Ok(())
    }

    pub async fn update_tags(
        self: &Arc<Self>,
        handle: &ManagedTorrentHandle,
        tags: HashSet<String>,
    ) -> anyhow::Result<()> {
        if handle.set_tags(tags) {
            self.try_update_persistence_metadata(handle).await;
        }
        Ok(())
    }

    /// Remove every torrent whose expiry has passed.
    ///
    /// Files are deleted along with the torrent: an expiry that lapsed means nobody ever
    /// committed to keeping this, and leaving its partial data on disk is precisely the
    /// litter the mechanism exists to prevent. In the canonical case -- added with nothing
    /// selected purely so it could be inspected -- there is nothing on disk to delete.
    async fn sweep_expired_torrents(self: &Arc<Self>) {
        let now = now_unix_secs();

        // Collect before deleting: `delete` takes the same lock this iterates under.
        let expired: Vec<ManagedTorrentHandle> = self
            .db
            .read()
            .torrents
            .values()
            .filter(|handle| handle.expires_at().is_some_and(|e| e <= now))
            .cloned()
            .collect();

        for handle in expired {
            // The expiry may have been cleared or extended while earlier deletions ran, and
            // deleting removes files, so check again.
            if handle.expires_at().is_none_or(|e| e > now) {
                continue;
            }
            let (id, info_hash) = (handle.id(), handle.info_hash());
            match self.delete(id.into(), true).await {
                Ok(()) => info!(id, ?info_hash, "removed expired torrent"),
                Err(e) => warn!(id, ?info_hash, "error removing expired torrent: {e:#}"),
            }
        }
    }

    pub(crate) fn start_expiry_sweeper(self: &Arc<Self>) {
        self.spawn(
            debug_span!(parent: self.rs(), "expiry_sweeper"),
            "expiry_sweeper",
            {
                let s = Arc::downgrade(self);
                async move {
                    let mut i = tokio::time::interval(EXPIRY_SWEEP_INTERVAL);
                    loop {
                        i.tick().await;
                        let s = s.upgrade().context("session is dead")?;
                        s.sweep_expired_torrents().await;
                    }
                }
            },
        )
    }

    /// Set or clear when the session may remove this torrent on its own.
    ///
    /// `None` commits a provisional torrent permanently -- the sweep will no longer consider
    /// it. This is the second half of inspect-then-commit: add with an expiry, read what you
    /// need, then either clear the expiry to keep it or just let it lapse.
    pub async fn update_expiry(
        self: &Arc<Self>,
        handle: &ManagedTorrentHandle,
        expires_at: Option<u64>,
    ) -> anyhow::Result<()> {
        if handle.set_expires_at(expires_at) {
            self.try_update_persistence_metadata(handle).await;
        }
        Ok(())
    }

    pub fn listen_addr(&self) -> Option<SocketAddr> {
        self.listen_addr
    }

    pub fn announce_port(&self) -> Option<u16> {
        self.announce_port
    }

    async fn resolve_magnet(
        self: &Arc<Self>,
        info_hash: Id20,
        peer_rx: PeerStream,
        trackers: &[url::Url],
        peer_opts: Option<PeerConnectionOptions>,
    ) -> anyhow::Result<ResolveMagnetResult> {
        match read_metainfo_from_peer_receiver(
            self.peer_id,
            info_hash,
            Default::default(),
            peer_rx,
            Some(self.merge_peer_opts(peer_opts)),
            self.connector.clone(),
            self.client_name_and_version.clone(),
        )
        .await
        {
            ReadMetainfoResult::Found {
                info,
                info_bytes,
                rx,
                seen,
            } => {
                trace!(?info, "received result from DHT");
                let info = info.validate()?;
                Ok(ResolveMagnetResult {
                    metadata: TorrentMetadata::new(
                        info,
                        torrent_file_from_info_bytes(info_bytes.as_ref(), trackers)?,
                        info_bytes.0,
                    )?,
                    peer_rx: rx,
                    seen_peers: {
                        let seen = seen.into_iter().collect_vec();
                        for peer in &seen {
                            trace!(?peer, "seen")
                        }
                        seen
                    },
                })
            }
            ReadMetainfoResult::ChannelClosed { .. } => {
                bail!("input address stream exhausted, no way to discover torrent metainfo")
            }
        }
    }

    pub async fn create_and_serve_torrent(
        self: &Arc<Self>,
        path: &Path,
        opts: CreateTorrentOptions<'_>,
    ) -> Result<(CreateTorrentResult, ManagedTorrentHandle), ApiError> {
        if !path.exists() {
            return Err(ApiError::from((
                StatusCode::BAD_REQUEST,
                "path doesn't exist",
            )));
        }

        let torrent = create_torrent(path, opts, &self.spawner)
            .await
            .with_status(StatusCode::BAD_REQUEST)?;

        let bytes = torrent.as_bytes()?;

        let handle = self
            .add_torrent(
                AddTorrent::TorrentFileBytes(bytes.clone()),
                Some(AddTorrentOptions {
                    paused: false,
                    overwrite: true,
                    output_folder: Some(
                        torrent
                            .output_folder
                            .to_str()
                            .context("invalid utf-8")?
                            .to_owned(),
                    ),
                    ..Default::default()
                }),
            )
            .await?
            .into_handle()
            .context("error adding to session")?;

        Ok((torrent, handle))
    }
}

pub(crate) struct ResolveMagnetResult {
    pub metadata: TorrentMetadata,
    pub peer_rx: PeerStream,
    pub seen_peers: Vec<SocketAddr>,
}

fn remove_files_and_dirs(infos: &FileInfos, files: &dyn TorrentStorage) {
    let mut all_dirs = HashSet::new();
    for (id, fi) in infos.iter().enumerate() {
        if fi.attrs.padding {
            continue;
        }
        let mut fname = &*fi.relative_filename;
        if let Err(e) = files.remove_file(id, fname) {
            warn!(?fi.relative_filename, error=?e, "could not delete file");
        } else {
            debug!(?fi.relative_filename, "deleted the file")
        }
        while let Some(parent) = fname.parent() {
            if parent != Path::new("") {
                all_dirs.insert(parent);
            }
            fname = parent;
        }
    }

    let all_dirs = {
        let mut v = all_dirs.into_iter().collect::<Vec<_>>();
        v.sort_unstable_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
        v
    };
    for dir in all_dirs {
        if let Err(e) = files.remove_directory_if_empty(dir) {
            warn!("error removing {dir:?}: {e:#}");
        } else {
            debug!("removed {dir:?}")
        }
    }
}

// Ad adapter for converting stats into the format that tracker_comms accepts.
struct PeerRxTorrentInfo {
    info_hash: Id20,
    session: Arc<Session>,
}

impl tracker_comms::TorrentStatsProvider for PeerRxTorrentInfo {
    fn get(&self) -> tracker_comms::TrackerCommsStats {
        let mt = self.session.get(TorrentIdOrHash::Hash(self.info_hash));
        let mt = match mt {
            Some(mt) => mt,
            None => {
                trace!(info_hash=?self.info_hash, "can't find torrent in the session, using default stats");
                return Default::default();
            }
        };
        let stats = mt.stats();

        use crate::torrent_state::stats::TorrentStatsState as TS;
        use tracker_comms::TrackerCommsStatsState as S;

        tracker_comms::TrackerCommsStats {
            downloaded_bytes: stats.progress_bytes,
            total_bytes: stats.total_bytes,
            uploaded_bytes: stats.uploaded_bytes,
            torrent_state: match stats.state {
                TS::Initializing => S::Initializing,
                TS::Live => S::Live,
                TS::Paused => S::Paused,
                TS::Error => S::None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use buffers::ByteBuf;
    use itertools::Itertools;
    use librqbit_core::torrent_metainfo::{TorrentMetaV1, torrent_from_bytes};

    use super::torrent_file_from_info_bytes;

    #[test]
    fn test_torrent_file_from_info_and_bytes() {
        fn get_trackers(info: &TorrentMetaV1<ByteBuf>) -> Vec<url::Url> {
            info.iter_announce()
                .filter_map(|t| std::str::from_utf8(t.as_ref()).ok().map(|t| t.to_owned()))
                .filter_map(|t| t.parse().ok())
                .collect_vec()
        }

        let orig_full_torrent =
            include_bytes!("../resources/ubuntu-21.04-desktop-amd64.iso.torrent");
        let parsed = torrent_from_bytes(&orig_full_torrent[..]).unwrap();
        let parsed_trackers = get_trackers(&parsed);

        let generated_torrent =
            torrent_file_from_info_bytes(parsed.info.raw_bytes.as_ref(), &parsed_trackers).unwrap();
        let generated_parsed = torrent_from_bytes(generated_torrent.as_ref()).unwrap();
        assert_eq!(parsed.info_hash, generated_parsed.info_hash);
        assert_eq!(parsed.info, generated_parsed.info);
        assert_eq!(parsed_trackers, get_trackers(&generated_parsed));
    }
}
