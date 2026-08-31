use std::net::SocketAddr;
use std::str::FromStr;

use anyhow::Context;

use crate::hash_id::{Id20, Id32};

/// A parsed magnet link.
pub struct Magnet {
    id20: Option<Id20>,
    id32: Option<Id32>,
    pub trackers: Vec<String>,
    pub name: Option<String>,
    /// `ws`: BEP 19 web seeds, the same thing a .torrent puts in `url-list`.
    pub webseeds: Vec<String>,
    /// `as`: "acceptable source", a plain HTTP link to the same content.
    ///
    /// Kept separate from `ws` so the link round-trips, but it is fed to the same fetcher:
    /// the distinction is BEP 17 (HTTP seeding) vs BEP 19 (GetRight), and only BEP 19 is
    /// implemented, which is what nearly every `as` in the wild actually is.
    pub acceptable_sources: Vec<String>,
    /// `x.pe`: peer addresses carried in the link itself. The only way to bootstrap a swarm
    /// with no tracker and no DHT.
    pub peers: Vec<SocketAddr>,
    select_only: Option<Vec<usize>>,
}

impl Magnet {
    /// Every HTTP source in the link, whether it arrived as `ws` or as `as`.
    pub fn http_sources(&self) -> impl Iterator<Item = &str> {
        self.webseeds
            .iter()
            .chain(self.acceptable_sources.iter())
            .map(|s| s.as_str())
    }
}

#[derive(thiserror::Error, Debug)]
pub enum MagnetError {
    #[error("magnet link has neither v1 (btih) nor v2 (btmh) info hash")]
    NoInfoHash,
}

impl Magnet {
    pub fn as_id20(&self) -> Option<Id20> {
        self.id20
    }

    pub fn as_id32(&self) -> Option<Id32> {
        self.id32
    }
    pub fn get_select_only(&self) -> Option<Vec<usize>> {
        self.select_only.clone()
    }

    pub fn from_id20(id20: Id20, trackers: Vec<String>, select_only: Option<Vec<usize>>) -> Self {
        Self {
            id20: Some(id20),
            id32: None,
            trackers,
            name: None,
            webseeds: Vec::new(),
            acceptable_sources: Vec::new(),
            peers: Vec::new(),
            select_only,
        }
    }

    pub fn new(
        id20: Option<Id20>,
        id32: Option<Id32>,
        trackers: Vec<String>,
        select_only: Option<Vec<usize>>,
    ) -> Result<Self, MagnetError> {
        if id20.is_none() && id32.is_none() {
            return Err(MagnetError::NoInfoHash);
        }
        Ok(Self {
            id20,
            id32,
            trackers,
            name: None,
            webseeds: Vec::new(),
            acceptable_sources: Vec::new(),
            peers: Vec::new(),
            select_only,
        })
    }

    /// Parse a magnet link.
    pub fn parse(url: &str) -> anyhow::Result<Magnet> {
        if url.len() == 40
            && let Ok(id20) = Id20::from_str(url)
        {
            return Ok(Magnet {
                id20: Some(id20),
                id32: None,
                name: None,
                trackers: vec![],
                webseeds: vec![],
                acceptable_sources: vec![],
                peers: vec![],
                select_only: None,
            });
        }
        let url = url::Url::parse(url).context("magnet link must be a valid URL")?;
        if url.scheme() != "magnet" {
            anyhow::bail!("expected scheme magnet");
        }
        let mut info_hash_found = false;
        let mut id20: Option<Id20> = None;
        let mut id32: Option<Id32> = None;
        let mut name: Option<String> = None;
        let mut trackers = Vec::<String>::new();
        let mut webseeds = Vec::<String>::new();
        let mut acceptable_sources = Vec::<String>::new();
        let mut peers = Vec::<SocketAddr>::new();
        let mut files = Vec::<usize>::new();
        for (key, value) in url.query_pairs() {
            match key.as_ref() {
                "xt" => {
                    if let Some(ih) = value.as_ref().strip_prefix("urn:btih:") {
                        let i = Id20::from_str(ih)?;
                        id20.replace(i);
                        info_hash_found = true;
                    } else if let Some(ih) = value.as_ref().strip_prefix("urn:btmh:1220") {
                        let i = Id32::from_str(ih)?;
                        id32.replace(i);
                        info_hash_found = true;
                    } else {
                        // A magnet may carry several xt values - links that also address ed2k,
                        // sha1 or aich networks are common. Failing on the ones we do not speak
                        // would throw away a perfectly good BitTorrent link that happens to sit
                        // next to them. If none of them turn out to be ours, the check below
                        // still rejects the link.
                        tracing::debug!(xt = %value, "ignoring unrecognized xt in magnet link");
                    }
                }
                "tr" => trackers.push(value.into()),
                "ws" => {
                    if !value.is_empty() {
                        webseeds.push(value.into_owned())
                    }
                }
                "as" => {
                    if !value.is_empty() {
                        acceptable_sources.push(value.into_owned())
                    }
                }
                // A malformed address is not worth failing the whole link over - the peer is a
                // hint, and the tracker and DHT are still there.
                "x.pe" => match SocketAddr::from_str(value.as_ref()) {
                    Ok(addr) => peers.push(addr),
                    Err(_) => {
                        tracing::debug!(value = %value, "ignoring unparseable x.pe in magnet link")
                    }
                },
                "dn" => {
                    if !value.is_empty() {
                        name = Some(value.into_owned())
                    }
                }
                "so" => {
                    // Process 'so' values, but silently ignore any which fail parsing
                    for file_desc in value.split(',') {
                        if file_desc.is_empty() {
                            continue;
                        }
                        // Handling ranges of file indices
                        if let Some((start, end)) = file_desc.split_once('-') {
                            let maybe_start_idx: Result<usize, _> = start.parse();
                            let maybe_end_idx: Result<usize, _> = end.parse();
                            if let (Ok(start_idx), Ok(end_idx)) = (maybe_start_idx, maybe_end_idx) {
                                files.extend(start_idx..=end_idx);
                            }
                        } else {
                            // Handling single file index
                            let idx = file_desc.parse();
                            if let Ok(idx) = idx {
                                files.push(idx);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        match info_hash_found {
            true => Ok(Magnet {
                id20,
                id32,
                trackers,
                name,
                webseeds,
                acceptable_sources,
                peers,
                select_only: if files.is_empty() { None } else { Some(files) },
            }),
            false => {
                anyhow::bail!("did not find infohash")
            }
        }
    }
}

impl std::fmt::Display for Magnet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "magnet:")?;
        let mut write_ampersand = {
            let mut written_so_far = 0;
            move |f: &mut std::fmt::Formatter<'_>| -> core::fmt::Result {
                if written_so_far == 0 {
                    write!(f, "?")?;
                } else {
                    write!(f, "&")?;
                }
                written_so_far += 1;
                Ok(())
            }
        };
        if let Some(id20) = self.id20 {
            write_ampersand(f)?;
            write!(f, "xt=urn:btih:{}", id20.as_string(),)?;
        }
        if let Some(id32) = self.id32 {
            write_ampersand(f)?;
            write!(f, "xt=urn:btmh:1220{}", id32.as_string(),)?;
        }
        // Emitted before the rest so a truncated link still identifies itself.
        if let Some(name) = self.name.as_deref() {
            write_ampersand(f)?;
            write!(f, "dn={name}")?;
        }
        for tracker in self.trackers.iter() {
            write_ampersand(f)?;
            write!(f, "tr={tracker}")?;
        }
        for ws in self.webseeds.iter() {
            write_ampersand(f)?;
            write!(f, "ws={ws}")?;
        }
        for src in self.acceptable_sources.iter() {
            write_ampersand(f)?;
            write!(f, "as={src}")?;
        }
        for peer in self.peers.iter() {
            write_ampersand(f)?;
            write!(f, "x.pe={peer}")?;
        }
        if let Some(select_only) = &self.select_only
            && !select_only.is_empty()
        {
            write_ampersand(f)?;
            write!(f, "so=")?;
            for (index, file) in select_only.iter().enumerate() {
                if index > 0 {
                    write!(f, ",")?; // Add a comma before all but the first index
                }
                write!(f, "{file}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use crate::Id20;

    use super::Magnet;

    #[test]
    fn test_parse_magnet_as_url() {
        let magnet = "magnet:?xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5&dn=rutor.info_%D0%92%D0%BE%D0%B9%D0%BD%D0%B0+%D0%B1%D1%83%D0%B4%D1%83%D1%89%D0%B5%D0%B3%D0%BE+%2F+The+Tomorrow+War+%282021%29+WEB-DLRip+%D0%BE%D1%82+MegaPeer+%7C+P+%7C+NewComers&tr=udp://opentor.org:2710&tr=udp://opentor.org:2710&tr=http://retracker.local/announce";
        dbg!(url::Url::parse(magnet).unwrap());
    }

    #[test]
    fn test_parse_magnet_v2() {
        use super::Magnet;
        use crate::magnet::Id32;
        use std::str::FromStr;
        let magnet = "magnet:?xt=urn:btmh:1220caf1e1c30e81cb361b9ee167c4aa64228a7fa4fa9f6105232b28ad099f3a302e&dn=bittorrent-v2-test
";
        let info_hash =
            Id32::from_str("caf1e1c30e81cb361b9ee167c4aa64228a7fa4fa9f6105232b28ad099f3a302e")
                .unwrap();
        let m = Magnet::parse(magnet).unwrap();
        assert!(m.as_id32() == Some(info_hash));
    }

    #[test]
    fn test_magnet_to_string() {
        let id20 = Id20::from_str("a621779b5e3d486e127c3efbca9b6f8d135f52e5").unwrap();
        assert_eq!(
            &Magnet::from_id20(id20, Default::default(), None).to_string(),
            "magnet:?xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5"
        );

        assert_eq!(
            &Magnet::from_id20(id20, vec!["foo".to_string(), "bar".to_string()], None).to_string(),
            "magnet:?xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5&tr=foo&tr=bar"
        );

        assert_eq!(
            &Magnet::from_id20(id20, Default::default(), Some(vec![1, 2, 3])).to_string(),
            "magnet:?xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5&so=1,2,3"
        );
    }

    #[test]
    fn test_parse_ws_as_and_xpe() {
        let m = Magnet::parse(concat!(
            "magnet:?xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5",
            "&dn=archive",
            "&ws=https%3A%2F%2Fmirror.example%2Fpub%2F",
            "&ws=http%3A%2F%2Fother.example%2Fpub%2F",
            "&as=https%3A%2F%2Ffallback.example%2Ffile.iso",
            "&x.pe=1.2.3.4:51413",
            "&x.pe=%5B2001%3Adb8%3A%3A1%5D%3A6881",
        ))
        .unwrap();

        assert_eq!(
            m.webseeds,
            vec!["https://mirror.example/pub/", "http://other.example/pub/"]
        );
        assert_eq!(
            m.acceptable_sources,
            vec!["https://fallback.example/file.iso"]
        );
        assert_eq!(m.http_sources().count(), 3);
        assert_eq!(
            m.peers,
            vec![
                "1.2.3.4:51413".parse::<std::net::SocketAddr>().unwrap(),
                "[2001:db8::1]:6881"
                    .parse::<std::net::SocketAddr>()
                    .unwrap(),
            ]
        );
    }

    #[test]
    fn test_unparseable_xpe_is_skipped_not_fatal() {
        // A bad peer hint must not cost you the whole link - the tracker and DHT still work.
        let m = Magnet::parse(concat!(
            "magnet:?xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5",
            "&x.pe=not-an-address",
            "&x.pe=9.9.9.9:1234",
        ))
        .unwrap();
        assert_eq!(
            m.peers,
            vec!["9.9.9.9:1234".parse::<std::net::SocketAddr>().unwrap()]
        );
    }

    #[test]
    fn test_magnet_without_the_new_params_is_unchanged() {
        let m =
            Magnet::parse("magnet:?xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5").unwrap();
        assert!(m.webseeds.is_empty());
        assert!(m.acceptable_sources.is_empty());
        assert!(m.peers.is_empty());
    }

    #[test]
    fn test_display_round_trips_the_new_params() {
        let original = concat!(
            "magnet:?xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5",
            "&dn=archive&tr=udp://tracker.example:1337",
            "&ws=https://mirror.example/pub/&as=https://fallback.example/f.iso",
            "&x.pe=1.2.3.4:51413"
        );
        let m = Magnet::parse(original).unwrap();
        let rendered = m.to_string();
        let reparsed = Magnet::parse(&rendered).unwrap();

        assert_eq!(reparsed.as_id20(), m.as_id20());
        assert_eq!(reparsed.name, m.name);
        assert_eq!(reparsed.trackers, m.trackers);
        assert_eq!(reparsed.webseeds, m.webseeds);
        assert_eq!(reparsed.acceptable_sources, m.acceptable_sources);
        assert_eq!(reparsed.peers, m.peers);
    }

    #[test]
    fn test_extra_xt_urns_do_not_break_the_link() {
        // Multi-network links carry several xt values. The btih one is still ours.
        let m = Magnet::parse(concat!(
            "magnet:?xt=urn:ed2k:31d6cfe0d16ae931b73c59d7e0c089c0",
            "&xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5",
            "&xt=urn:sha1:QRSTUVWXYZABCDEFGHIJKLMNOPQRSTUV",
        ))
        .unwrap();
        assert_eq!(
            m.as_id20().unwrap(),
            Id20::from_str("a621779b5e3d486e127c3efbca9b6f8d135f52e5").unwrap()
        );
    }

    #[test]
    fn test_link_with_no_bittorrent_xt_is_still_rejected() {
        assert!(
            Magnet::parse("magnet:?xt=urn:ed2k:31d6cfe0d16ae931b73c59d7e0c089c0&dn=x").is_err()
        );
    }

    // Specimens collected from the wild rather than invented, so the parser is pinned against
    // what people actually published rather than against my idea of the format.
    //
    // Note what is NOT here: a link carrying btih alongside ed2k/sha1/tiger. The two eras barely
    // overlap - Shareaza-era links predate widespread btih, and BitTorrent indexes never had a
    // reason to emit an ed2k hash - so the multi-network case the parser must tolerate is close
    // to theoretical in practice. It still must not be fatal.

    /// Shareaza wiki, "Magnet link". sha1 + tigertree + ed2k, no BitTorrent hash at all.
    const WILD_SHAREAZA_TRIPLE: &str = "magnet:?xt=urn:sha1:M7NGH3VSANBU6GAGVSI76CN5HY6USUXC&xt=urn:tree:tiger:QOFYMEPCP5YCUDSRRTDSUC4H4C3YBOBQ22BSWPQ&xt=urn:ed2k:722f1b86bd1ed1d72389e5bfb4e7901a&dn=dicaprio%20-%20cyrille%20coppet.wma&xl=6069864";

    /// Shareaza wiki, "Magnet URI scheme". bitprint + ed2khash - note ed2kHASH, a different
    /// spelling from the ed2k above - plus an xs source we do not parse.
    const WILD_SHAREAZA_BITPRINT: &str = "magnet:?xt=urn:bitprint:XZBS763P4HBFYVEMU5OXQ44XK32OMLIN.HGX3CO3BVF5AG2G34MVO3OHQLRSUF4VJXQNLQ7A&xt=urn:ed2khash:aa52fb210465bddd679d6853b491ccce&xl=6745696&dn=Shareaza_2.4.0.0.exe&xs=http%3A//195.123.7.32%3A6344/uri-res/N2R%3Furn%3Asha1%3AXZBS763P4HBFYVEMU5OXQ44XK32OMLIN";

    /// ivan386/magnet-converter. Tigertree only, with a percent-encoded Cyrillic name.
    const WILD_TIGER_ONLY: &str = "magnet:?xl=41412&xt=urn:tree:tiger:maxvzvawiidymg3uj5ihzijou35il4wzcqicpoa&dn=Magnet-%D1%81%D1%81%D1%8B%D0%BB%D0%BA%D0%B0.txt";

    /// raven-magnet's test corpus. **The specimen worth having**: a published link carrying
    /// `btih` alongside `tree:tiger`, which is exactly the multi-network shape that used to
    /// abort the whole parse. Its btih is base32, so it exercises that path too.
    const WILD_TIGER_PLUS_BTIH: &str = "magnet:?xt=urn:tree:tiger:7N5OAMRNGMSSEUE3ORHOKWN4WWIQ5X4EBOOTLJY&xt=urn:btih:QHQXPYWMACKDWKP47RRVIV7VOURXFE5Q";

    /// raven-magnet's test corpus. ed2k + bitprint + md5 with no BitTorrent hash. Every hash in
    /// it is a real hash - of the zero-length file.
    const WILD_ZERO_LEN: &str = "magnet:?xt=urn:ed2k:31D6CFE0D16AE931B73C59D7E0C089C0&xl=0&dn=zero_len.fil&xt=urn:bitprint:3I42H3S6NNFQ2MSVX7XZKYAYSCX5QBYJ.LWPNACQDBZRYXW3VHJVCJ64QBZNGHOHHHZWCLNQ&xt=urn:md5:D41D8CD98F00B204E9800998ECF8427E";

    /// Wikipedia, "Magnet URI scheme". A hybrid v1+v2 link. The shape is genuinely common; this
    /// particular link is not a real torrent - btih is SHA1("") and btmh is SHA256(""), i.e. the
    /// hashes of the empty file, which is what documentation placeholders tend to be.
    const WILD_HYBRID_V1V2: &str = "magnet:?xt=urn:btih:da39a3ee5e6b4b0d3255bfef95601890afd80709&xt=urn:btmh:1220e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    #[test]
    fn test_wild_non_bittorrent_links_are_rejected_cleanly() {
        // No BitTorrent hash means there is nothing we can do with the link. It must fail, but
        // it must fail on "no infohash" rather than on the first URN we did not recognise.
        for link in [
            WILD_SHAREAZA_TRIPLE,
            WILD_SHAREAZA_BITPRINT,
            WILD_TIGER_ONLY,
            WILD_ZERO_LEN,
        ] {
            let err = match Magnet::parse(link) {
                Ok(_) => panic!("{link} should not have parsed as a BitTorrent magnet"),
                Err(e) => e.to_string(),
            };
            assert!(err.contains("infohash"), "{link} -> {err}");
        }
    }

    #[test]
    fn test_wild_hybrid_v1_v2_link() {
        let m = Magnet::parse(WILD_HYBRID_V1V2).unwrap();
        assert_eq!(
            m.as_id20().unwrap(),
            Id20::from_str("da39a3ee5e6b4b0d3255bfef95601890afd80709").unwrap()
        );
        assert!(m.as_id32().is_some(), "the v2 hash should be kept too");
    }

    #[test]
    fn test_wild_foreign_urn_alongside_a_real_infohash() {
        // The regression this guards: before, ANY unrecognised xt aborted the whole parse, so
        // the btih sitting next to that tigertree hash would have been thrown away.
        let m = Magnet::parse(WILD_TIGER_PLUS_BTIH).unwrap();
        assert_eq!(
            m.as_id20().unwrap(),
            Id20::from_str("81e177e2cc00943b29fcfc635457f575237293b0").unwrap(),
            "base32 btih should decode to the same hash as its hex form"
        );
    }
}
