//! Config for the Xray core that holds the connection to the server.
//!
//! sing-box keeps doing what it is good at here — the system proxy, TUN, rules
//! and DNS — and hands everything bound for the server to a local Xray over
//! SOCKS. Providers increasingly accept only Xray's own REALITY handshake, and
//! Xray understands every transport they publish (xhttp, ws, grpc…).

use serde_json::{json, Map, Value};

use crate::settings::{Server, Settings};

pub const TAG: &str = "proxy";

fn csv(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect()
}

fn network(server: &Server) -> String {
    match server.param("type").unwrap_or("tcp") {
        "raw" => "tcp".into(),
        "splithttp" => "xhttp".into(),
        other => other.to_string(),
    }
}

fn security(server: &Server) -> String {
    match server.param("security") {
        Some(sec) => sec.to_string(),
        // Manually entered servers carry no params: a public key means REALITY.
        None if !server.public_key.trim().is_empty() => "reality".into(),
        None => "tls".into(),
    }
}

fn fingerprint(server: &Server) -> String {
    if server.fingerprint.is_empty() {
        "chrome".into()
    } else {
        server.fingerprint.clone()
    }
}

fn transport(server: &Server, net: &str) -> Option<(String, Value)> {
    let path = server.param("path").unwrap_or("/").to_string();
    let host = server.param("host").unwrap_or_default().to_string();
    let settings = match net {
        "tcp" => {
            if server.param("headerType") != Some("http") {
                return None;
            }
            let mut request = json!({ "path": csv(&path) });
            if !host.is_empty() {
                request["headers"] = json!({ "Host": csv(&host) });
            }
            ("tcpSettings", json!({ "header": { "type": "http", "request": request } }))
        }
        "xhttp" => {
            let mut s = json!({ "path": path });
            if !host.is_empty() {
                s["host"] = json!(host);
            }
            if let Some(mode) = server.param("mode") {
                s["mode"] = json!(mode);
            }
            if let Some(extra) = server
                .param("extra")
                .and_then(|e| serde_json::from_str::<Value>(e).ok())
                .filter(Value::is_object)
            {
                s["extra"] = extra;
            }
            ("xhttpSettings", s)
        }
        "ws" | "httpupgrade" => {
            let mut s = json!({ "path": path });
            if !host.is_empty() {
                s["host"] = json!(host);
            }
            (if net == "ws" { "wsSettings" } else { "httpupgradeSettings" }, s)
        }
        "grpc" => {
            let mut s = json!({
                "serviceName": server.param("serviceName").unwrap_or_default(),
                "multiMode": server.param("mode") == Some("multi"),
            });
            if let Some(authority) = server.param("authority") {
                s["authority"] = json!(authority);
            }
            ("grpcSettings", s)
        }
        _ => return None,
    };
    Some((settings.0.to_string(), settings.1))
}

/// The VLESS outbound for `server`, in Xray's format.
pub fn outbound(server: &Server) -> Value {
    let net = network(server);
    let sec = security(server);

    let mut user = json!({
        "id": server.uuid.trim(),
        "encryption": server.param("encryption").unwrap_or("none"),
    });
    if !server.flow.trim().is_empty() {
        user["flow"] = json!(server.flow.trim());
    }

    let mut stream = Map::new();
    stream.insert("network".into(), json!(net));
    stream.insert("security".into(), json!(sec));
    match sec.as_str() {
        "reality" => {
            let mut r = json!({
                "serverName": server.sni,
                "fingerprint": fingerprint(server),
                "publicKey": server.public_key.trim(),
                "shortId": server.short_id.trim(),
            });
            if let Some(spider) = server.param("spx") {
                r["spiderX"] = json!(spider);
            }
            if let Some(pqv) = server.param("pqv") {
                r["mldsa65Verify"] = json!(pqv);
            }
            stream.insert("realitySettings".into(), r);
        }
        "tls" => {
            let name = if !server.sni.is_empty() {
                server.sni.clone()
            } else {
                server.param("host").unwrap_or(&server.address).to_string()
            };
            let mut t = json!({ "serverName": name, "fingerprint": fingerprint(server) });
            if let Some(alpn) = server.param("alpn") {
                t["alpn"] = json!(csv(alpn));
            }
            stream.insert("tlsSettings".into(), t);
        }
        _ => {}
    }
    if let Some((key, value)) = transport(server, &net) {
        stream.insert(key, value);
    }

    json!({
        "tag": TAG,
        "protocol": "vless",
        "settings": {
            "vnext": [{
                "address": server.address.trim(),
                "port": server.port,
                "users": [user]
            }]
        },
        "streamSettings": Value::Object(stream)
    })
}

pub fn build_config(settings: &Settings) -> Result<Value, String> {
    let server = settings
        .server
        .as_ref()
        .ok_or_else(|| t!("err.no_server"))?;
    Ok(json!({
        "log": { "loglevel": if settings.verbose_log { "info" } else { "warning" } },
        "inbounds": [{
            "tag": "in",
            "protocol": "socks",
            "listen": "127.0.0.1",
            "port": settings.xray_port(),
            "settings": { "udp": true, "ip": "127.0.0.1" }
        }],
        "outbounds": [outbound(server)]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::share::parse_vless;

    #[test]
    fn reality_over_tcp() {
        let s = parse_vless("vless://u@1.2.3.4:443?security=reality&sni=192.0.2.1&fp=firefox&pbk=K&sid=ab&spx=%2Fx&type=tcp&flow=xtls-rprx-vision#Fi").unwrap();
        let o = outbound(&s);
        assert_eq!(o["settings"]["vnext"][0]["users"][0]["flow"], "xtls-rprx-vision");
        assert_eq!(o["settings"]["vnext"][0]["users"][0]["encryption"], "none");
        let st = &o["streamSettings"];
        assert_eq!(st["network"], "tcp");
        assert_eq!(st["realitySettings"]["serverName"], "192.0.2.1");
        assert_eq!(st["realitySettings"]["publicKey"], "K");
        assert_eq!(st["realitySettings"]["spiderX"], "/x");
        assert!(st["tcpSettings"].is_null());
    }

    #[test]
    fn xhttp_over_tls_with_extra() {
        let s = parse_vless("vless://u@h:443?security=tls&type=xhttp&path=%2Fapi&host=a.example&mode=packet-up&sni=a.example&alpn=h2%2Chttp%2F1.1&extra=%7B%22scMaxEachPostBytes%22%3A1000%7D#EU").unwrap();
        let st = &outbound(&s)["streamSettings"];
        assert_eq!(st["network"], "xhttp");
        assert_eq!(st["tlsSettings"]["serverName"], "a.example");
        assert_eq!(st["tlsSettings"]["alpn"][1], "http/1.1");
        assert_eq!(st["xhttpSettings"]["path"], "/api");
        assert_eq!(st["xhttpSettings"]["mode"], "packet-up");
        assert_eq!(st["xhttpSettings"]["extra"]["scMaxEachPostBytes"], 1000);
    }

    #[test]
    fn manual_server_without_params_is_reality_tcp() {
        let s = Server {
            address: "1.2.3.4".into(),
            port: 443,
            uuid: "u".into(),
            public_key: "K".into(),
            ..Server::default()
        };
        let st = &outbound(&s)["streamSettings"];
        assert_eq!(st["network"], "tcp");
        assert_eq!(st["security"], "reality");
        assert_eq!(st["realitySettings"]["fingerprint"], "chrome");
    }

    #[test]
    fn listens_on_loopback_socks_above_the_ssh_port() {
        let settings = Settings {
            server: Some(Server { address: "h".into(), uuid: "u".into(), port: 1, ..Server::default() }),
            ..Settings::default()
        };
        let cfg = build_config(&settings).unwrap();
        assert_eq!(cfg["inbounds"][0]["listen"], "127.0.0.1");
        assert_eq!(cfg["inbounds"][0]["port"].as_u64().unwrap(), settings.listen_port as u64 + 3);
        assert_eq!(cfg["inbounds"][0]["protocol"], "socks");
    }
}

