use std::{net::Ipv4Addr, path::Path, sync::Arc, time::Duration};

use librqbit_dualstack_sockets::{BindOpts, TcpListener};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

use crate::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, CreateTorrentOptions,
    Encryption, ListenerOptions, Session, SessionOptions, SessionPersistenceConfig, create_torrent,
    spawn_utils::BlockingSpawner, tests::test_util::create_default_random_dir_with_torrents,
};

async fn offline_session(output: &Path, persistence: Option<&Path>) -> Arc<Session> {
    Session::new_with_opts(
        output.to_owned(),
        SessionOptions {
            disable_dht: true,
            disable_trackers: true,
            disable_local_service_discovery: true,
            persistence: persistence.map(|p| SessionPersistenceConfig::Json {
                folder: Some(p.to_owned()),
            }),
            ..Default::default()
        },
    )
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn test_listener_survives_failed_checks_at_pending_limit() {
    let dir = tempfile::tempdir().unwrap();
    let session = offline_session(dir.path(), None).await;
    let listener =
        TcpListener::bind_tcp((Ipv4Addr::LOCALHOST, 0).into(), BindOpts::default()).unwrap();
    let addr = listener.bind_addr();
    let task = tokio::spawn(session.clone().task_listener(listener, 1));

    // Each check fails while it's the only one allowed. If the listener dies, the connection is
    // refused or never answered.
    for _ in 0..3 {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(&[0u8; 68]).await.unwrap();
        stream.shutdown().await.unwrap();
        // EOF or reset, depending on whether the listener had read everything.
        let _ = timeout(Duration::from_secs(5), stream.read(&mut [0u8; 1]))
            .await
            .expect("listener didn't close the connection");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!task.is_finished(), "listener died");
    }
    task.abort();
}

/// With encryption enabled (but not required) the first byte is peeked and pushed back, so the
/// handshake arrives in at least 2 reads. The peer also doesn't support extended messages, so it
/// must not be sent any.
#[tokio::test(flavor = "multi_thread")]
async fn test_plaintext_incoming_peer_with_encryption_enabled() {
    let files = create_default_random_dir_with_torrents(1, 1000, None);
    let torrent = create_torrent(
        files.path(),
        CreateTorrentOptions::default(),
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let session = Session::new_with_opts(
        files.path().to_owned(),
        SessionOptions {
            disable_dht: true,
            disable_trackers: true,
            disable_local_service_discovery: true,
            listen: Some(ListenerOptions {
                listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
                ..Default::default()
            }),
            connect: Some(ConnectionOptions {
                encryption: Encryption::Enabled,
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    session
        .add_torrent(
            AddTorrent::from_bytes(torrent.as_bytes().unwrap()),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(files.path().to_str().unwrap().to_owned()),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap()
        .wait_until_initialized()
        .await
        .unwrap();

    let mut handshake = [0u8; 68];
    handshake[0] = 19;
    handshake[1..20].copy_from_slice(b"BitTorrent protocol");
    handshake[28..48].copy_from_slice(&torrent.info_hash().0);
    handshake[48..68].copy_from_slice(b"-XX0000-abcdefghijkl");

    let mut stream = TcpStream::connect(session.listen_addr().unwrap())
        .await
        .unwrap();
    stream.write_all(&handshake).await.unwrap();

    // Handshake, then the length and the id of the first message.
    let mut reply = [0u8; 68 + 5];
    timeout(Duration::from_secs(5), stream.read_exact(&mut reply))
        .await
        .expect("timeout")
        .expect("peer was rejected");
    assert_eq!(&reply[28..48], &torrent.info_hash().0);
    const MSGID_BITFIELD: u8 = 5;
    assert_eq!(reply[72], MSGID_BITFIELD);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_readding_managed_magnet_does_not_resolve_it() {
    let files = create_default_random_dir_with_torrents(1, 1000, None);
    let session = offline_session(files.path(), None).await;
    let torrent = create_torrent(
        files.path(),
        CreateTorrentOptions::default(),
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let add_opts = || AddTorrentOptions {
        paused: true,
        overwrite: true,
        output_folder: Some(files.path().to_str().unwrap().to_owned()),
        ..Default::default()
    };
    session
        .add_torrent(
            AddTorrent::from_bytes(torrent.as_bytes().unwrap()),
            Some(add_opts()),
        )
        .await
        .unwrap();

    // There's no DHT, tracker or peer to resolve it from.
    let magnet = format!("magnet:?xt=urn:btih:{}", torrent.info_hash().as_string());
    let res = session
        .add_torrent(AddTorrent::from_url(magnet), Some(add_opts()))
        .await
        .unwrap();
    assert!(matches!(res, AddTorrentResponse::AlreadyManaged(..)));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_reload_does_not_rewrite_unchanged_state() {
    let files = create_default_random_dir_with_torrents(1, 1000, None);
    let state = tempfile::tempdir().unwrap();
    let torrent = create_torrent(
        files.path(),
        CreateTorrentOptions::default(),
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();

    let session = offline_session(files.path(), Some(state.path())).await;
    session
        .add_torrent(
            AddTorrent::from_bytes(torrent.as_bytes().unwrap()),
            Some(AddTorrentOptions {
                paused: true,
                overwrite: true,
                output_folder: Some(files.path().to_str().unwrap().to_owned()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    session.stop().await;
    drop(session);

    let tracked = [
        state.path().join("session.json"),
        state
            .path()
            .join(format!("{}.torrent", torrent.info_hash().as_string())),
    ];
    let mtimes = || {
        tracked
            .iter()
            .map(|f| std::fs::metadata(f).unwrap().modified().unwrap())
            .collect::<Vec<_>>()
    };
    let before = mtimes();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let session = offline_session(files.path(), Some(state.path())).await;
    let handle = timeout(Duration::from_secs(10), async {
        loop {
            if let Some(h) = session.get(torrent.info_hash().into()) {
                break h;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("torrent wasn't reloaded");
    handle.wait_until_initialized().await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(before, mtimes());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_file_priorities_survive_pause() {
    let files = create_default_random_dir_with_torrents(2, 1000, None);
    let session = offline_session(files.path(), None).await;
    let torrent = create_torrent(
        files.path(),
        CreateTorrentOptions::default(),
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let handle = session
        .add_torrent(
            AddTorrent::from_bytes(torrent.as_bytes().unwrap()),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(files.path().to_str().unwrap().to_owned()),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    handle.wait_until_initialized().await.unwrap();

    let live_order = || {
        handle
            .live()
            .unwrap()
            .lock_read("test")
            .file_priorities
            .clone()
    };
    let mut order = live_order();
    order.reverse();
    handle.set_file_priorities(Some(order.clone()));
    assert_eq!(live_order(), order);

    session.pause(&handle).await.unwrap();
    session.unpause(&handle).await.unwrap();
    assert_eq!(live_order(), order);
}
