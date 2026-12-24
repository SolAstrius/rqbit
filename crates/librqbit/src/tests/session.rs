use std::{net::Ipv4Addr, path::Path, sync::Arc, time::Duration};

use librqbit_dualstack_sockets::{BindOpts, TcpListener};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

use crate::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, CreateTorrentOptions, Session,
    SessionOptions, SessionPersistenceConfig, create_torrent, spawn_utils::BlockingSpawner,
    tests::test_util::create_default_random_dir_with_torrents,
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
