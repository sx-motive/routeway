//! Share links and subscriptions: turning what a provider publishes into servers.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use percent_encoding::percent_decode_str;

use crate::settings::{Server, Subscription};

/// Parameters the flat `Server` fields already hold; the rest stay in `params`.
const LIFTED: &[&str] = &["flow", "sni", "peer", "pbk", "sid", "fp"];

/// Parses a `vless://` share link:
/// `vless://<uuid>@<host>:<port>?security=reality&sni=…&pbk=…&sid=…&type=…#<label>`
pub fn parse_vless(input: &str) -> Result<Server, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err(t!("link.empty"));
    }
    if !raw.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("vless://")) {
        return Err(t!("link.scheme"));
    }
    let url = url::Url::parse(raw).map_err(|_| t!("link.parse"))?;

    let uuid = decode(url.username());
    if uuid.is_empty() {
        return Err(t!("link.no_uuid"));
    }
    let address = url
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_string();
    if address.is_empty() {
        return Err(t!("link.no_address"));
    }
    let port = url.port().unwrap_or(443);

    let mut params: BTreeMap<String, String> = BTreeMap::new();
    for (key, value) in url.query_pairs() {
        params.insert(key.into_owned(), value.into_owned());
    }
    let take = |key: &str| params.get(key).cloned().unwrap_or_default();
    let label = url.fragment().map(decode).unwrap_or_default().trim().to_string();
    let sni = match take("sni") {
        s if s.is_empty() => take("peer"),
        s => s,
    };
    let fingerprint = match take("fp") {
        f if f.is_empty() => "chrome".to_string(),
        f => f,
    };

    let server = Server {
        label: if label.is_empty() { address.clone() } else { label },
        address,
        port,
        uuid,
        flow: take("flow"),
        sni,
        public_key: take("pbk"),
        short_id: take("sid"),
        fingerprint,
        params: params
            .into_iter()
            .filter(|(k, v)| !LIFTED.contains(&k.as_str()) && !v.is_empty())
            .collect(),
    };
    Ok(server)
}

fn decode(value: &str) -> String {
    percent_decode_str(value).decode_utf8_lossy().into_owned()
}

/// Subscriptions are usually base64 of newline-separated links, sometimes plain.
fn decode_body(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.contains("://") {
        return trimmed.to_string();
    }
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    let engines = [
        base64::engine::general_purpose::STANDARD,
        base64::engine::general_purpose::STANDARD_NO_PAD,
        base64::engine::general_purpose::URL_SAFE,
        base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ];
    for engine in engines {
        if let Ok(bytes) = engine.decode(compact.trim_end_matches('=')).or_else(|_| engine.decode(&compact)) {
            if let Ok(text) = String::from_utf8(bytes) {
                return text;
            }
        }
    }
    trimmed.to_string()
}

/// Servers in a subscription body. Links of other protocols are skipped: only
/// VLESS is supported.
pub fn parse_subscription(body: &str) -> Vec<Server> {
    decode_body(body)
        .lines()
        .filter_map(|line| parse_vless(line).ok())
        .collect()
}

/// `profile-title` may be plain or `base64:…`.
fn header_text(value: &str) -> String {
    match value.strip_prefix("base64:") {
        Some(encoded) => base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default(),
        None => value.to_string(),
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

async fn download(url: &str, via: Option<u16>) -> Result<reqwest::Response, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Routeway/", env!("CARGO_PKG_VERSION")));
    builder = match via {
        Some(port) => builder.proxy(
            reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))
                .map_err(|err| t!("err.bad_proxy", err = err))?,
        ),
        None => builder.no_proxy(),
    };
    let client = builder
        .build()
        .map_err(|err| t!("err.http_client", err = err))?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|err| t!("err.request", err = err))?;
    if !response.status().is_success() {
        return Err(t!("sub.http_status", status = response.status()));
    }
    Ok(response)
}

/// Downloads a subscription. `via` is the probe port of a running core, tried
/// when the provider cannot be reached directly.
pub async fn fetch(url: &str, via: Option<u16>) -> Result<Subscription, String> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(t!("sub.bad_url"));
    }
    let response = match download(url, None).await {
        Ok(response) => response,
        Err(direct) => match via {
            Some(port) => download(url, Some(port)).await.map_err(|_| direct)?,
            None => return Err(direct),
        },
    };

    let headers = response.headers().clone();
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let title = header("profile-title").map(|v| header_text(&v)).unwrap_or_default();
    let interval_hours = header("profile-update-interval")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);

    let body = response
        .text()
        .await
        .map_err(|err| t!("err.read_response", err = err))?;
    let servers = parse_subscription(&body);
    if servers.is_empty() {
        return Err(t!("sub.empty"));
    }
    Ok(Subscription {
        url: url.to_string(),
        title,
        servers,
        updated_at: now_secs(),
        interval_hours,
    })
}

/// Hours between automatic refreshes: what the provider asks for, kept within
/// sane bounds, or twelve when it does not say.
pub fn refresh_interval_secs(sub: &Subscription) -> u64 {
    let hours = match sub.interval_hours {
        0 => 12,
        h => h.clamp(1, 24),
    };
    u64::from(hours) * 3600
}

pub fn is_due(sub: &Subscription, now: u64) -> bool {
    now.saturating_sub(sub.updated_at) >= refresh_interval_secs(sub)
}

/// Time to open a TCP connection to `address:port`, in milliseconds. It says
/// how far the server is and whether it answers at all; it does not prove the
/// VLESS handshake would succeed.
pub async fn tcp_latency(address: String, port: u16) -> Option<u32> {
    let started = std::time::Instant::now();
    let connect = tokio::net::TcpStream::connect((address.trim(), port));
    match tokio::time::timeout(Duration::from_secs(3), connect).await {
        Ok(Ok(_stream)) => Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32),
        _ => None,
    }
}

/// The server to use after a refresh: the fresh copy of the current entry, or
/// the first server when the current one is gone or none was chosen.
pub fn pick(fresh: &Subscription, current: Option<&Server>) -> Option<Server> {
    if let Some(current) = current {
        if let Some(found) = fresh.servers.iter().find(|s| s.same_entry(current)) {
            return Some(found.clone());
        }
    }
    fresh.servers.first().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REALITY: &str = "vless://11111111-2222-3333-4444-555555555555@85.208.3.101:443?encryption=none&flow=xtls-rprx-vision&security=reality&sni=192.0.2.1&fp=firefox&pbk=PUBKEY&sid=6210858c&spx=%2Fabc&type=tcp&headerType=none#%F0%9F%87%AB%F0%9F%87%AE%20Finland";
    const XHTTP: &str = "vless://11111111-2222-3333-4444-555555555555@188.225.78.113:443?encryption=none&security=tls&type=xhttp&headerType=none&path=%2Fapi%2Fv2%2F&host=download.example.com&mode=packet-up&sni=download.example.com&fp=firefox&alpn=h2%2Chttp%2F1.1#EU%20%7C%20LTE";

    #[test]
    fn parses_reality_link_and_keeps_extra_params() {
        let s = parse_vless(REALITY).unwrap();
        assert_eq!(s.label, "🇫🇮 Finland");
        assert_eq!(s.address, "85.208.3.101");
        assert_eq!(s.port, 443);
        assert_eq!(s.flow, "xtls-rprx-vision");
        assert_eq!(s.sni, "192.0.2.1");
        assert_eq!(s.public_key, "PUBKEY");
        assert_eq!(s.short_id, "6210858c");
        assert_eq!(s.fingerprint, "firefox");
        assert_eq!(s.param("security"), Some("reality"));
        assert_eq!(s.param("spx"), Some("/abc"));
        assert_eq!(s.param("type"), Some("tcp"));
        assert!(s.param("pbk").is_none(), "lifted fields are not duplicated");
    }

    #[test]
    fn parses_xhttp_link() {
        let s = parse_vless(XHTTP).unwrap();
        assert_eq!(s.label, "EU | LTE");
        assert_eq!(s.param("type"), Some("xhttp"));
        assert_eq!(s.param("path"), Some("/api/v2/"));
        assert_eq!(s.param("mode"), Some("packet-up"));
        assert_eq!(s.param("alpn"), Some("h2,http/1.1"));
    }

    #[test]
    fn rejects_bad_links() {
        assert!(parse_vless("").is_err());
        assert!(parse_vless("vmess://abc").is_err());
        assert!(parse_vless("vless://@host:443").is_err());
    }

    #[test]
    fn decodes_base64_and_plain_subscriptions_and_skips_other_protocols() {
        let plain = format!("{REALITY}\ntrojan://pw@host:443#x\n\n{XHTTP}\n");
        assert_eq!(parse_subscription(&plain).len(), 2);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&plain);
        assert_eq!(parse_subscription(&encoded).len(), 2);
        let unpadded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&plain);
        assert_eq!(parse_subscription(&unpadded).len(), 2);
    }

    #[test]
    fn reads_base64_titles() {
        assert_eq!(header_text("base64:VkxFU1MgU1BBQ0U="), "VLESS SPACE");
        assert_eq!(header_text("Plain"), "Plain");
    }

    #[test]
    fn refresh_keeps_the_chosen_entry_and_takes_its_new_parameters() {
        let mut old = parse_vless(REALITY).unwrap();
        old.sni = "old.example.com".into();
        let xhttp = parse_vless(XHTTP).unwrap();
        let fresh = Subscription {
            servers: vec![xhttp.clone(), parse_vless(REALITY).unwrap()],
            ..Subscription::default()
        };
        assert_eq!(pick(&fresh, Some(&old)).unwrap().sni, "192.0.2.1");
        assert_eq!(pick(&fresh, None).unwrap(), xhttp);
        let mut gone = old.clone();
        gone.label = "Mars".into();
        gone.address = "203.0.113.1".into();
        assert_eq!(pick(&fresh, Some(&gone)).unwrap(), xhttp);
    }

    #[test]
    fn latency_is_measured_for_listening_servers_only() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let open = listener.local_addr().unwrap().port();
        let closed = {
            let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            probe.local_addr().unwrap().port()
        };
        tauri::async_runtime::block_on(async {
            assert!(tcp_latency("127.0.0.1".into(), open).await.is_some());
            assert!(tcp_latency("127.0.0.1".into(), closed).await.is_none());
        });
    }

    #[test]
    fn refresh_interval_follows_the_provider_within_bounds() {
        let mut sub = Subscription { updated_at: 1_000, ..Subscription::default() };
        assert_eq!(refresh_interval_secs(&sub), 12 * 3600);
        sub.interval_hours = 1;
        assert!(!is_due(&sub, 1_000 + 3599));
        assert!(is_due(&sub, 1_000 + 3600));
        sub.interval_hours = 500;
        assert_eq!(refresh_interval_secs(&sub), 24 * 3600);
    }
}
