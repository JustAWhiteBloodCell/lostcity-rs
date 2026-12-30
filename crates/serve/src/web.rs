//! The website of a world: the page to play on, the archives that clients start with, and play over WebSockets.

use crate::{
    Result,
    net::{Net, address_of},
    wire::Wire,
};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, FromRequestParts, Request, State, WebSocketUpgrade},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::any,
};
use percent_encoding::percent_decode_str;
use std::{
    net::{IpAddr, SocketAddr},
    path::{Component, Path, PathBuf},
    sync::{Arc, PoisonError},
};
use tokio::net::TcpListener;

/// More than a client sends at once.
const MESSAGE: usize = 1600;
/// The largest file that the map editor may save.
const UPLOAD: usize = 16 << 20;

/// The archives by their names in addresses. The first one is the list of checksums itself.
const ARCHIVES: [&str; 8] = ["title", "config", "interface", "media", "versionlist", "textures", "wordenc", "sounds"];

pub struct Site {
    pub net: Arc<Net>,
    /// The folder of the engine.
    pub engine: PathBuf,
    pub content: PathBuf,
    proxies: Proxies,
}

/// Whose word to take for where somebody connects from.
#[derive(Debug, PartialEq)]
enum Proxies {
    Nobody,
    Everybody,
    /// This many in a row.
    Hops(usize),
    /// Networks, by an address and how many of its bits count.
    These(Vec<(IpAddr, u8)>),
}

impl Proxies {
    fn parse(text: &str) -> Result<Self> {
        let network = |part: &str| {
            let (address, bits) = part.split_once('/').map_or((part, None), |(a, b)| (a, Some(b)));
            let named: &[(&str, u8)] = match address {
                "loopback" => &[("127.0.0.0", 8), ("::1", 128)],
                "linklocal" => &[("169.254.0.0", 16), ("fe80::", 10)],
                "uniquelocal" => &[("10.0.0.0", 8), ("172.16.0.0", 12), ("192.168.0.0", 16), ("fc00::", 7)],
                _ => {
                    let address: IpAddr = address.parse().ok()?;
                    let most = if address.is_ipv4() { 32 } else { 128 };
                    let bits = bits.map_or(Some(most), |b| b.parse().ok())?;
                    return (bits <= most).then(|| vec![(address, bits)]);
                }
            };
            Some(named.iter().map(|(a, bits)| (a.parse().expect("these are addresses"), *bits)).collect())
        };
        Ok(match text.trim() {
            "" | "false" => Proxies::Nobody,
            "true" => Proxies::Everybody,
            text => match text.parse() {
                Ok(hops) => Proxies::Hops(hops),
                Err(_) => {
                    let networks = text.split(',').map(|p| network(p.trim()).ok_or_else(|| format!("web.trustProxy: {p:?} is no address")));
                    Proxies::These(networks.collect::<std::result::Result<Vec<_>, _>>()?.concat())
                }
            },
        })
    }
    fn trusts(&self, address: &str, hop: usize) -> bool {
        match self {
            Proxies::Nobody => false,
            Proxies::Everybody => true,
            Proxies::Hops(hops) => hop < *hops,
            Proxies::These(networks) => address.parse::<IpAddr>().is_ok_and(|address| networks.iter().any(|n| within(address, *n))),
        }
    }
    /// Where a request really comes from, by what those on the way added to it.
    fn origin(&self, peer: String, headers: &HeaderMap) -> String {
        let forwarded = headers.get_all("x-forwarded-for").iter().filter_map(|h| h.to_str().ok()).collect::<Vec<_>>().join(",");
        let mut chain = forwarded.split(',').rev().map(|a| a.trim().to_owned()).filter(|a| !a.is_empty());
        let (mut address, mut hop) = (peer, 0);
        while self.trusts(&address, hop)
            && let Some(before) = chain.next()
        {
            (address, hop) = (before, hop + 1);
        }
        address
    }
}

fn within(address: IpAddr, (network, bits): (IpAddr, u8)) -> bool {
    let bytes = |a: IpAddr| match a {
        IpAddr::V4(a) => a.octets().to_vec(),
        IpAddr::V6(a) => a.octets().to_vec(),
    };
    let (a, b) = (bytes(address.to_canonical()), bytes(network));
    a.len() == b.len() && (0..bits as usize).all(|bit| (a[bit / 8] ^ b[bit / 8]) & 0x80 >> (bit % 8) == 0)
}

/// Whether an address is of this computer or the network around it.
pub fn is_near(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

impl Site {
    pub fn new(net: Arc<Net>, engine: PathBuf, content: PathBuf) -> Result<Arc<Self>> {
        let proxies = Proxies::parse(&net.config.trust_proxy)?;
        Ok(Arc::new(Site { net, engine, content, proxies }))
    }
}

pub async fn listen(site: Arc<Site>, listener: TcpListener) -> Result {
    let router = Router::new().fallback(any(answer)).with_state(site);
    Ok(axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await?)
}

/// A file under `folder`, but nothing that is not, and nothing hidden.
fn inside(folder: &Path, path: &str) -> Option<PathBuf> {
    let path = percent_decode_str(path).decode_utf8().ok()?;
    if path.contains(['\\', '\0', ':']) {
        return None;
    }
    let path = Path::new(path.as_ref());
    let good = path.components().all(|c| matches!(c, Component::Normal(name) if !name.to_string_lossy().starts_with('.')));
    (good && path.components().next().is_some()).then(|| folder.join(path))
}

fn kind_of(file: &Path) -> &'static str {
    match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn status(code: StatusCode) -> Response {
    code.into_response()
}

async fn file(file: Option<PathBuf>, headers: &HeaderMap) -> Response {
    let read = async {
        let file = file?;
        let about = tokio::fs::metadata(&file).await.ok().filter(|m| m.is_file())?;
        let changed = about.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
        let tag = format!("\"{:x}-{changed:x}\"", about.len());
        if headers.get(header::IF_NONE_MATCH).is_some_and(|t| t.as_bytes() == tag.as_bytes()) {
            return Some((StatusCode::NOT_MODIFIED, [(header::ETAG, tag)]).into_response());
        }
        let data = tokio::fs::read(&file).await.ok()?;
        let headers = [(header::CONTENT_TYPE, kind_of(&file).to_owned()), (header::ETAG, tag), (header::CACHE_CONTROL, "no-cache".into())];
        Some((headers, data).into_response())
    };
    read.await.unwrap_or_else(|| status(StatusCode::NOT_FOUND))
}

fn bytes(data: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "application/octet-stream")], data).into_response()
}

/// A page of the original, with its gaps filled in.
async fn page(engine: &Path, name: &str, values: &[(&str, String)]) -> Response {
    let Ok(mut page) = tokio::fs::read_to_string(engine.join("view").join(name)).await else {
        return (StatusCode::NOT_FOUND, format!("There is no view/{name} in the folder of the engine.")).into_response();
    };
    for (key, value) in values {
        page = page.replace(&format!("<%= {key} %>"), value);
    }
    axum::response::Html(page).into_response()
}

fn number(query: &str, key: &str) -> i32 {
    query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == key).and_then(|p| p.1.parse().ok()).unwrap_or(0)
}

async fn answer(State(site): State<Arc<Site>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    let config = &site.net.config;
    let (mut parts, body) = request.into_parts();
    let path = parts.uri.path().to_owned();
    let address = site.proxies.origin(address_of(peer), &parts.headers);
    if path == "/" {
        return match WebSocketUpgrade::from_request_parts(&mut parts, &site).await {
            Ok(upgrade) => play(&site, address, &parts.headers, upgrade),
            Err(_) => Redirect::to("/rs2.cgi").into_response(),
        };
    }
    // Only the map editor changes anything, or needs the files that everything is made from. That is work for
    // the one who runs the world, not for its players.
    let near = config.debug && address.parse().is_ok_and(is_near);
    if parts.method == Method::PUT {
        let Some(file) = path.strip_prefix("/content/").filter(|_| near).and_then(|p| inside(&site.content, p)) else {
            return status(StatusCode::FORBIDDEN);
        };
        return save(&file, body).await;
    }
    if !matches!(parts.method, Method::GET | Method::HEAD) {
        return status(StatusCode::METHOD_NOT_ALLOWED);
    }

    let query = parts.uri.query().unwrap_or("");
    match path.as_str() {
        "/rs2.cgi" => {
            let mut values = vec![
                ("nodeid", config.node.to_string()),
                ("members", config.members.to_string()),
                ("lowmem", number(query, "lowmem").to_string()),
            ];
            let java = config.debug && number(query, "plugin") == 1;
            values.push(("portoff", (i32::from(config.port) - 43594).to_string()));
            return page(&site.engine, if java { "java.ejs" } else { "client.ejs" }, &values).await;
        }
        "/maped" if near => return page(&site.engine, "maped.ejs", &[]).await,
        "/worldmap.jag" if config.debug => return file(Some(site.engine.join("data/pack/mapview/worldmap.jag")), &parts.headers).await,
        _ => {}
    }
    if path.starts_with("/crc") {
        return bytes(site.net.archives().table.clone());
    }
    for (at, name) in ARCHIVES.iter().enumerate() {
        let sum = path.strip_prefix('/').and_then(|p| p.strip_prefix(name)).and_then(|sum| sum.parse::<i64>().ok());
        let Some(sum) = sum else { continue };
        if sum as u32 != site.net.archives().sums[at + 1] {
            return status(StatusCode::NOT_FOUND);
        }
        let files = site.net.files.read().unwrap_or_else(PoisonError::into_inner).clone();
        return files.read(0, at + 1).map_or_else(|| status(StatusCode::NOT_FOUND), |data| bytes(data.to_vec()));
    }
    if let Some(path) = path.strip_prefix("/content/").filter(|_| near) {
        return file(inside(&site.content, path), &parts.headers).await;
    }
    // The original shows all of `data`, with the key, the passwords and the saves in it.
    if let Some(path) = path.strip_prefix("/data/pack/").filter(|_| near) {
        return file(inside(&site.engine.join("data/pack"), path), &parts.headers).await;
    }
    file(inside(&site.engine.join("public"), &path[1..]), &parts.headers).await
}

fn play(site: &Site, address: String, headers: &HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let allowed = &site.net.config.allowed_origin;
    if !allowed.is_empty() && headers.get(header::ORIGIN).is_none_or(|o| o.as_bytes() != allowed.as_bytes()) {
        return status(StatusCode::UNAUTHORIZED);
    }
    let net = site.net.clone();
    upgrade.protocols(["binary"]).max_message_size(MESSAGE).max_frame_size(MESSAGE).on_upgrade(move |socket| async move {
        let wire = Wire::new(address);
        tokio::spawn(net.welcome(wire.clone()));
        wire.run_web(socket).await;
    })
}

async fn save(file: &Path, body: Body) -> Response {
    let Ok(data): std::result::Result<Bytes, _> = axum::body::to_bytes(body, UPLOAD).await else {
        return status(StatusCode::PAYLOAD_TOO_LARGE);
    };
    let write = async {
        if let Some(folder) = file.parent() {
            tokio::fs::create_dir_all(folder).await?;
        }
        tokio::fs::write(file, data).await
    };
    match write.await {
        Ok(()) => status(StatusCode::OK),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_hold() {
        let folder = Path::new("/srv");
        assert_eq!(inside(folder, "maps/m50%5F50.jm2"), Some("/srv/maps/m50_50.jm2".into()));
        for path in ["", "../x", "a/../../x", "%2e%2e/x", "/etc/passwd", "%2Fetc", "a\\..\\x", ".git/config", "c:x", "a%00"] {
            assert_eq!(inside(folder, path), None, "{path}");
        }
    }

    #[test]
    fn proxies() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "6.6.6.6, 1.2.3.4, 10.0.0.2".parse().unwrap());
        let from = |trust: &str| Proxies::parse(trust).unwrap().origin("10.0.0.1".into(), &headers);
        assert_eq!(from(""), "10.0.0.1");
        assert_eq!(from("true"), "6.6.6.6");
        assert_eq!(from("1"), "10.0.0.2");
        assert_eq!(from("10.0.0.0/8, ::1"), "1.2.3.4");
        assert_eq!(from("uniquelocal"), "1.2.3.4");
        assert_eq!(from("10.0.0.1"), "10.0.0.2");
        assert!(Proxies::parse("somewhere").is_err() && Proxies::parse("1.2.3.4/33").is_err());
    }
}
