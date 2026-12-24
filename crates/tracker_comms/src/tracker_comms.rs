use std::collections::HashMap;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::net::SocketAddrV4;
use std::net::SocketAddrV6;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context;
use anyhow::bail;
use backon::ExponentialBuilder;
use backon::Retryable;
use futures::FutureExt;
use futures::StreamExt;
use futures::future::Either;
use futures::stream::BoxStream;
use futures::stream::FuturesUnordered;
use parking_lot::RwLock;
use rand::Rng;
use tracing::Instrument;
use tracing::debug;
use tracing::debug_span;
use tracing::trace;
use tracing::trace_span;
use url::Url;

use crate::tracker_comms_http;
use crate::tracker_comms_udp;
use crate::tracker_comms_udp::UdpTrackerClient;
use librqbit_core::hash_id::Id20;

pub struct TrackerComms {
    info_hash: Id20,
    peer_id: Id20,
    stats: Box<dyn TorrentStatsProvider>,
    force_tracker_interval: Option<Duration>,
    tx: Sender,
    // This MUST be set as trackers don't work with 0 port.
    announce_port: u16,
    reqwest_client: reqwest::Client,
    resolve_cache: TrackerResolveCache,
    key: u32,
}

#[derive(Default)]
pub enum TrackerCommsStatsState {
    #[default]
    None,
    Initializing,
    Paused,
    Live,
}

#[derive(Default)]
pub struct TrackerCommsStats {
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub torrent_state: TrackerCommsStatsState,
}

impl TrackerCommsStats {
    pub fn get_left_to_download_bytes(&self) -> u64 {
        let total = self.total_bytes;
        let down = self.downloaded_bytes;
        if total >= down {
            return total - down;
        }
        0
    }

    pub fn is_completed(&self) -> bool {
        self.downloaded_bytes >= self.total_bytes
    }
}

pub trait TorrentStatsProvider: Send + Sync {
    fn get(&self) -> TrackerCommsStats;
}

impl TorrentStatsProvider for () {
    fn get(&self) -> TrackerCommsStats {
        Default::default()
    }
}

type Sender = tokio::sync::mpsc::Sender<SocketAddr>;

enum SupportedTracker {
    Udp(Url),
    Http(Url),
}

impl std::fmt::Debug for SupportedTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SupportedTracker::Udp(u) => std::fmt::Display::fmt(u, f),
            SupportedTracker::Http(u) => std::fmt::Display::fmt(u, f),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum UdpTrackerResolveResult {
    One(SocketAddr),
    Two(SocketAddrV4, SocketAddrV6),
}

async fn udp_tracker_to_socket_addrs(
    host: url::Host<&str>,
    port: u16,
) -> anyhow::Result<UdpTrackerResolveResult> {
    let res = match host {
        url::Host::Domain(name) => {
            // Use the first IPv4 and the first IPv6 addresses only.

            let mut v4: Option<SocketAddrV4> = None;
            let mut v6: Option<SocketAddrV6> = None;
            for addr in tokio::net::lookup_host((name, port))
                .await
                .with_context(|| format!("error looking up hostname {name}"))?
            {
                match (v4, v6, addr) {
                    (None, _, SocketAddr::V4(addr)) => v4 = Some(addr),
                    (_, None, SocketAddr::V6(addr)) => v6 = Some(addr),
                    _ => continue,
                }
            }
            let res = match (v4, v6) {
                (Some(v4), Some(v6)) => UdpTrackerResolveResult::Two(v4, v6),
                (Some(v4), None) => UdpTrackerResolveResult::One(v4.into()),
                (None, Some(v6)) => UdpTrackerResolveResult::One(v6.into()),
                _ => anyhow::bail!("zero addresses returned looking up {name}"),
            };
            trace!(?res, "resolved");
            res
        }
        url::Host::Ipv4(addr) => UdpTrackerResolveResult::One((addr, port).into()),
        url::Host::Ipv6(addr) => UdpTrackerResolveResult::One((addr, port).into()),
    };
    Ok(res)
}

/// How long a resolved UDP tracker hostname is reused before we hit the
/// resolver again. getaddrinfo doesn't hand back the record's TTL, so this is a
/// flat floor rather than something we can honour exactly.
const RESOLVE_CACHE_TTL: Duration = Duration::from_secs(600);

/// How long a *failed* lookup is remembered. Public torrents are full of
/// trackers whose domains have since expired outright, and without this every
/// announce attempt against one costs a fresh NXDOMAIN round trip. Kept well
/// below the success TTL so a transient resolver blip clears quickly - and the
/// caller falls back to the last known addresses meanwhile, so pinning a
/// failure costs us nothing but the retry.
const RESOLVE_CACHE_NEGATIVE_TTL: Duration = Duration::from_secs(300);

/// Above this many distinct (host, port) keys, drop the expired ones on insert.
const RESOLVE_CACHE_PRUNE_AT: usize = 256;

#[derive(Default)]
struct ResolveSlot {
    resolved: Option<(UdpTrackerResolveResult, Instant)>,
    failed_at: Option<Instant>,
}

impl ResolveSlot {
    fn is_live(&self) -> bool {
        self.resolved
            .is_some_and(|(_, at)| at.elapsed() < RESOLVE_CACHE_TTL)
            || self
                .failed_at
                .is_some_and(|at| at.elapsed() < RESOLVE_CACHE_NEGATIVE_TTL)
    }
}

type ResolveSlots = HashMap<(String, u16), Arc<tokio::sync::Mutex<ResolveSlot>>>;

/// A session-wide cache in front of UDP tracker hostname resolution.
///
/// Each (torrent, tracker) pair runs its own announce loop, and without this
/// every one of them resolves independently on every announce. A few hundred
/// torrents sharing the same handful of public trackers turn that into
/// thousands of identical getaddrinfo calls an hour, most fired in the same
/// instant. The per-key mutex also collapses a cold miss into one in-flight
/// lookup that the rest wait on.
#[derive(Clone, Default)]
pub struct TrackerResolveCache {
    slots: Arc<RwLock<ResolveSlots>>,
}

impl TrackerResolveCache {
    pub fn new() -> Self {
        Default::default()
    }

    async fn resolve(
        &self,
        host: url::Host<&str>,
        port: u16,
    ) -> anyhow::Result<UdpTrackerResolveResult> {
        let name = match host {
            url::Host::Domain(name) => name.to_owned(),
            // Literal addresses never touch the resolver.
            _ => return udp_tracker_to_socket_addrs(host, port).await,
        };

        let slot = self.slot((name.clone(), port));
        let mut g = slot.lock().await;
        if let Some((res, at)) = g.resolved
            && at.elapsed() < RESOLVE_CACHE_TTL
        {
            trace!(?res, "resolved from cache");
            return Ok(res);
        }

        if g.failed_at
            .is_some_and(|at| at.elapsed() < RESOLVE_CACHE_NEGATIVE_TTL)
        {
            bail!("{name} failed to resolve recently, not retrying yet");
        }

        match udp_tracker_to_socket_addrs(host, port).await {
            Ok(res) => {
                g.resolved = Some((res, Instant::now()));
                g.failed_at = None;
                Ok(res)
            }
            Err(e) => {
                g.failed_at = Some(Instant::now());
                Err(e)
            }
        }
    }

    fn slot(&self, key: (String, u16)) -> Arc<tokio::sync::Mutex<ResolveSlot>> {
        if let Some(slot) = self.slots.read().get(&key) {
            return slot.clone();
        }
        let mut g = self.slots.write();
        if g.len() >= RESOLVE_CACHE_PRUNE_AT {
            g.retain(|_, slot| match slot.try_lock() {
                Ok(slot) => slot.is_live(),
                // Locked means someone is resolving it right now.
                Err(_) => true,
            });
        }
        g.entry(key).or_default().clone()
    }
}

/// Covers the whole request. Without it a tracker that accepts the connection and never
/// answers would stop its announce loop for good.
const HTTP_ANNOUNCE_TIMEOUT: Duration = Duration::from_secs(60);

/// Trackers may return any interval, including 0.
const MIN_ANNOUNCE_INTERVAL_SECS: u64 = 5;

/// Floor and ceiling for the retry delay after a failed UDP announce.
const ANNOUNCE_FAILURE_MIN_RETRY: Duration = Duration::from_secs(60);
const ANNOUNCE_FAILURE_MAX_RETRY: Duration = Duration::from_secs(1800);

/// 60s doubling up to 30 minutes, with +/-12.5% jitter so the torrents sharing
/// a dead tracker don't line up into one thundering herd.
fn announce_failure_backoff(consecutive_failures: u32) -> Duration {
    let shift = consecutive_failures.saturating_sub(1).min(5);
    let base = ANNOUNCE_FAILURE_MIN_RETRY
        .saturating_mul(1u32 << shift)
        .min(ANNOUNCE_FAILURE_MAX_RETRY);
    base.mul_f64(1.0 + rand::rng().random_range(-0.125f64..0.125))
}

impl TrackerComms {
    // TODO: fix too many args
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        info_hash: Id20,
        peer_id: Id20,
        trackers: HashSet<Url>,
        stats: Box<dyn TorrentStatsProvider>,
        force_interval: Option<Duration>,
        announce_port: u16,
        reqwest_client: reqwest::Client,
        udp_client: UdpTrackerClient,
        resolve_cache: TrackerResolveCache,
        // Set when UDP trackers must be skipped - i.e. a SOCKS5 proxy is
        // configured but UDP-over-SOCKS couldn't be established, so using UDP
        // trackers would leak the real IP. When UDP-over-SOCKS works, the udp
        // client is already proxied and this stays false.
        skip_udp_trackers: bool,
    ) -> Option<BoxStream<'static, SocketAddr>> {
        let trackers = trackers
            .into_iter()
            .filter_map(|t| match t.scheme() {
                "http" | "https" => Some(SupportedTracker::Http(t)),
                "udp" if skip_udp_trackers => {
                    debug!("skipping UDP tracker {t}: UDP-over-SOCKS5 unavailable");
                    None
                }
                "udp" => Some(SupportedTracker::Udp(t)),
                _ => {
                    debug!("unsupported tracker URL: {}", t);
                    None
                }
            })
            .collect::<Vec<_>>();
        if trackers.is_empty() {
            debug!(?info_hash, "trackers list is empty");
            return None;
        }

        tracing::trace!(?trackers);

        let (tx, mut rx) = tokio::sync::mpsc::channel::<SocketAddr>(16);

        let s = async_stream::stream! {
            use futures::StreamExt;
            let comms = Arc::new(Self {
                info_hash,
                peer_id,
                stats,
                force_tracker_interval: force_interval,
                tx,
                announce_port,
                reqwest_client,
                resolve_cache,
                key: rand::random(),
            });
            let mut futures = FuturesUnordered::new();
            for tracker in trackers {
                futures.push(comms.add_tracker(tracker, &udp_client))
            }
            while !(futures.is_empty()) {
                tokio::select! {
                    addr = rx.recv() => {
                        if let Some(addr) = addr {
                            yield addr;
                        }
                    }
                    e = futures.next(), if !futures.is_empty() => {
                        if let Some(Err(e)) = e {
                            debug!("error: {e}");
                        }
                    }
                }
            }
        };

        Some(s.boxed())
    }

    fn add_tracker(
        &self,
        url: SupportedTracker,
        client: &UdpTrackerClient,
    ) -> Either<
        impl std::future::Future<Output = anyhow::Result<()>> + '_ + Send,
        impl std::future::Future<Output = anyhow::Result<()>> + '_ + Send,
    > {
        let info_hash = self.info_hash;
        match url {
            SupportedTracker::Udp(url) => {
                let span = debug_span!(parent: None, "udp_tracker", tracker = %url, info_hash = ?info_hash);
                self.task_single_tracker_monitor_udp(url, client.clone())
                    .instrument(span)
                    .right_future()
            }
            SupportedTracker::Http(url) => {
                let span = debug_span!(
                    parent: None,
                    "http_tracker",
                    tracker = %url,
                    info_hash = ?info_hash
                );
                self.task_single_tracker_monitor_http(url)
                    .instrument(span)
                    .left_future()
            }
        }
    }

    async fn task_single_tracker_monitor_http(&self, tracker_url: Url) -> anyhow::Result<()> {
        trace!(url=%tracker_url, "starting monitor");
        let mut event = Some(tracker_comms_http::TrackerRequestEvent::Started);

        loop {
            let interval = (|| self.tracker_one_request_http(&tracker_url, event))
                .retry(
                    ExponentialBuilder::new()
                        .without_max_times()
                        .with_jitter()
                        .with_factor(2.)
                        .with_min_delay(Duration::from_secs(10))
                        .with_max_delay(Duration::from_secs(600)),
                )
                .notify(|err, retry_in| debug!(?retry_in, "error calling tracker: {err:#}"))
                .await
                .context("this shouldn't fail")?;

            event = None;
            let interval = self.force_tracker_interval.unwrap_or(interval);
            debug!("sleeping for {:?} after calling tracker", interval);
            tokio::time::sleep(interval).await;
        }
    }

    async fn tracker_one_request_http(
        &self,
        tracker_url: &Url,
        event: Option<tracker_comms_http::TrackerRequestEvent>,
    ) -> anyhow::Result<Duration> {
        let stats = self.stats.get();
        let request = tracker_comms_http::TrackerRequest {
            info_hash: &self.info_hash,
            peer_id: &self.peer_id,
            port: self.announce_port,
            uploaded: stats.uploaded_bytes,
            downloaded: stats.downloaded_bytes,
            left: stats.get_left_to_download_bytes(),
            compact: true,
            no_peer_id: false,
            event,
            ip: None,
            numwant: None,
            key: Some(self.key),
            trackerid: None,
        };

        let mut url = tracker_url.clone();

        let mut queries = request.as_querystring();
        if let Some(url_query) = url.query() {
            queries.push_str(&format!("&{}", url_query));
        }
        url.set_query(Some(&queries));

        let response: reqwest::Response = self
            .reqwest_client
            .get(url)
            .timeout(HTTP_ANNOUNCE_TIMEOUT)
            .send()
            .await?;
        if !response.status().is_success() {
            anyhow::bail!("tracker responded with {:?}", response.status());
        }
        let bytes = response.bytes().await?;
        if let Ok((error, _)) =
            bencode::from_bytes_with_rest::<tracker_comms_http::TrackerError>(&bytes)
        {
            anyhow::bail!(
                "tracker returned failure. Failure reason: {}",
                error.failure_reason
            )
        };
        let response = bencode::from_bytes_with_rest::<tracker_comms_http::TrackerResponse>(&bytes)
            .map_err(|e| {
                tracing::trace!("error deserializing TrackerResponse: {e:#}");
                e.into_kind()
            })?
            .0;

        for peer in response.iter_peers() {
            self.tx.send(peer).await?;
        }
        Ok(Duration::from_secs(
            response
                .min_interval
                .unwrap_or(response.interval)
                .max(MIN_ANNOUNCE_INTERVAL_SECS),
        ))
    }

    async fn task_single_tracker_monitor_udp(
        &self,
        url: Url,
        client: UdpTrackerClient,
    ) -> anyhow::Result<()> {
        if url.scheme() != "udp" {
            bail!("expected UDP scheme in {}", url);
        }
        let (host, port) = (
            url.host().context("missing host")?,
            url.port().context("missing port")?,
        );

        let mut sleep_interval: Option<Duration> = None;
        let mut consecutive_failures: u32 = 0;
        let mut prev_addrs: Option<UdpTrackerResolveResult> = None;
        loop {
            if let Some(i) = sleep_interval {
                trace!(interval=?sleep_interval, "sleeping");
                tokio::time::sleep(i).await;
            }

            // This should retry forever until the addrs are resolved.
            let addrs = (async || {
                self.resolve_cache
                    .resolve(host.clone(), port)
                    .instrument(trace_span!("resolve", ?host))
                    .await
                    .or_else(|err| prev_addrs.ok_or(err))
            })
            .retry(
                ExponentialBuilder::new()
                    .without_max_times()
                    .with_max_delay(Duration::from_secs(60))
                    .with_jitter(),
            )
            .notify(|err, retry| debug!(retry_in=?retry, "error resolving tracker: {err:#}"))
            .await
            .context("this shouldn't happen: failed resolving tracker addrs")?;

            prev_addrs = Some(addrs);

            let announced = match addrs {
                UdpTrackerResolveResult::One(addr) => self
                    .tracker_one_request_udp(addr, &client)
                    .instrument(trace_span!("udp request", ?addr))
                    .await
                    .ok(),
                UdpTrackerResolveResult::Two(v4, v6) => {
                    let (r4, r6) = tokio::join!(
                        self.tracker_one_request_udp(v4.into(), &client)
                            .instrument(trace_span!("udp request", addr=?v4)),
                        self.tracker_one_request_udp(v6.into(), &client)
                            .instrument(trace_span!("udp request", addr=?v6))
                    );
                    r4.or(r6).ok()
                }
            };

            sleep_interval = Some(match announced {
                Some(interval) => {
                    consecutive_failures = 0;
                    interval
                }
                None => {
                    // Dead trackers stay in torrent files forever. Retrying one
                    // every ~60s for the lifetime of the torrent, times every
                    // torrent that lists it, is most of what a large session
                    // does all day - so back off instead of holding the last
                    // known interval.
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    let backoff = announce_failure_backoff(consecutive_failures);
                    debug!(consecutive_failures, retry_in=?backoff, "announce failed");
                    backoff
                }
            });
        }
    }

    async fn tracker_one_request_udp(
        &self,
        addr: SocketAddr,
        client: &UdpTrackerClient,
    ) -> anyhow::Result<Duration> {
        use tracker_comms_udp::*;

        let stats = self.stats.get();
        let request = AnnounceFields {
            info_hash: self.info_hash,
            peer_id: self.peer_id,
            downloaded: stats.downloaded_bytes,
            left: stats.get_left_to_download_bytes(),
            uploaded: stats.uploaded_bytes,
            event: match stats.torrent_state {
                TrackerCommsStatsState::None => EVENT_NONE,
                TrackerCommsStatsState::Initializing => EVENT_STARTED,
                TrackerCommsStatsState::Paused => EVENT_STOPPED,
                TrackerCommsStatsState::Live => {
                    if stats.is_completed() {
                        EVENT_COMPLETED
                    } else {
                        EVENT_STARTED
                    }
                }
            },
            key: self.key,
            port: self.announce_port,
        };

        match client.announce(addr, request).await {
            Ok(response) => {
                trace!(len = response.addrs.len(), "received announce response");
                for addr in response.addrs {
                    self.tx.send(addr).await.context("rx closed")?;
                }
                let sleep = (response.interval as u64).max(MIN_ANNOUNCE_INTERVAL_SECS);
                let sleep = Duration::from_secs(sleep);
                Ok(sleep)
            }
            Err(e) => {
                debug!(?addr, "error reading announce response: {e:#}");
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_then_caps() {
        // Nominal delays, ignoring jitter: 60, 120, 240, 480, 960, then capped.
        for (failures, expected) in [
            (1u32, 60u64),
            (2, 120),
            (3, 240),
            (4, 480),
            (5, 960),
            (6, 1800),
            (100, 1800),
        ] {
            let got = announce_failure_backoff(failures).as_secs_f64();
            let expected = expected as f64;
            assert!(
                got >= expected * 0.875 && got <= expected * 1.125,
                "failures={failures}: {got}s not within jitter of {expected}s"
            );
        }
    }

    #[test]
    fn backoff_is_jittered() {
        let delays: HashSet<u128> = (0..32)
            .map(|_| announce_failure_backoff(6).as_micros())
            .collect();
        assert!(delays.len() > 1, "backoff should not be a fixed delay");
    }

    #[tokio::test]
    async fn resolve_cache_serves_repeats_without_resolving() {
        let cache = TrackerResolveCache::new();
        // Nothing resolvable, so a miss is guaranteed to fail. If a second call
        // returned Ok it would mean we'd cached and re-served an error.
        let host = url::Host::Domain("nonexistent.invalid");
        assert!(cache.resolve(host.clone(), 6969).await.is_err());
        assert!(cache.resolve(host.clone(), 6969).await.is_err());
        assert_eq!(cache.slots.read().len(), 1);

        // Literal addresses resolve without ever taking a cache slot.
        let v4 = url::Host::Ipv4("1.2.3.4".parse().unwrap());
        assert!(matches!(
            cache.resolve(v4, 6969).await.unwrap(),
            UdpTrackerResolveResult::One(SocketAddr::V4(_))
        ));
        assert_eq!(cache.slots.read().len(), 1);
    }

    #[tokio::test]
    async fn resolve_cache_suppresses_a_recent_failure() {
        let cache = TrackerResolveCache::new();
        let host = url::Host::Domain("expired.invalid");

        // First miss actually hits the resolver and records the failure.
        assert!(cache.resolve(host.clone(), 6969).await.is_err());
        let slot = cache.slot(("expired.invalid".to_owned(), 6969));
        assert!(slot.lock().await.failed_at.is_some());

        // Second call is refused from cache rather than re-queried. The wording
        // is what distinguishes the two paths.
        let err = cache.resolve(host, 6969).await.unwrap_err();
        assert!(
            format!("{err:#}").contains("not retrying yet"),
            "expected a cached refusal, got: {err:#}"
        );
    }

    #[tokio::test]
    async fn resolve_cache_success_clears_a_previous_failure() {
        let cache = TrackerResolveCache::new();
        let slot = cache.slot(("flaky.invalid".to_owned(), 6969));
        slot.lock().await.failed_at = Some(Instant::now() - RESOLVE_CACHE_NEGATIVE_TTL);

        // Stale failure doesn't suppress, and a literal address never consults
        // the slot at all - so seed a success the way a real lookup would.
        let addr: SocketAddrV4 = "10.0.0.2:6969".parse().unwrap();
        {
            let mut g = slot.lock().await;
            g.resolved = Some((UdpTrackerResolveResult::One(addr.into()), Instant::now()));
            g.failed_at = None;
        }
        assert!(matches!(
            cache
                .resolve(url::Host::Domain("flaky.invalid"), 6969)
                .await
                .unwrap(),
            UdpTrackerResolveResult::One(SocketAddr::V4(a)) if a == addr
        ));
    }

    #[tokio::test]
    async fn resolve_cache_reuses_a_fresh_entry() {
        let cache = TrackerResolveCache::new();
        let host = url::Host::Domain("cached.invalid");
        let addr: SocketAddrV4 = "10.0.0.1:6969".parse().unwrap();
        cache
            .slot(("cached.invalid".to_owned(), 6969))
            .lock()
            .await
            .resolved = Some((UdpTrackerResolveResult::One(addr.into()), Instant::now()));

        // Would fail if it hit the resolver; the fresh entry is served instead.
        assert!(matches!(
            cache.resolve(host.clone(), 6969).await.unwrap(),
            UdpTrackerResolveResult::One(SocketAddr::V4(a)) if a == addr
        ));

        // A different port is a different key, so it misses and fails.
        assert!(cache.resolve(host, 80).await.is_err());
    }
}
