use serde_json::{json, Value};

use crate::settings::Settings;

/// Executable name of the bundled Xray core, as the OS reports it.
pub const XRAY_PROCESS: &str = if cfg!(windows) { "xray.exe" } else { "xray" };

/// IP addresses of the current server and every subscription server, as
/// host prefixes. Hostnames are left to the process rule.
fn server_addresses(settings: &Settings) -> Vec<String> {
    let subscription = settings.subscription.iter().flat_map(|s| s.servers.iter());
    let mut seen = std::collections::HashSet::new();
    settings
        .server
        .iter()
        .chain(subscription)
        .filter_map(|s| s.address.trim().parse::<std::net::IpAddr>().ok())
        .filter(|ip| seen.insert(*ip))
        .map(|ip| format!("{ip}/{}", if ip.is_ipv4() { 32 } else { 128 }))
        .collect()
}

/// Builds a sing-box 1.14 config implementing selective or route-all routing,
/// with always-direct domain exceptions in either mode.
///
/// The shape is deliberately conservative — a `mixed` inbound on loopback plus
/// domain-suffix routing — so the same config works whether traffic arrives from
/// the system proxy or from an app pointed at the port manually.
pub fn build_config(settings: &Settings) -> Result<Value, String> {
    let server = settings
        .server
        .as_ref()
        .ok_or_else(|| t!("err.no_server"))?;

    if server.address.trim().is_empty() {
        return Err(t!("err.no_address"));
    }
    if server.uuid.trim().is_empty() {
        return Err(t!("err.no_uuid"));
    }

    // Four consecutive ports: main, probe, SSH and the Xray link to the server.
    if !(1025..=65532).contains(&settings.listen_port) {
        return Err(t!("err.port_range"));
    }

    let domains = settings.normalized_domains();

    // The server itself is reached by the local Xray core; sing-box only hands
    // it the traffic.
    let proxy_outbound = json!({
        "type": "socks",
        "tag": "proxy",
        "server": "127.0.0.1",
        "server_port": settings.xray_port(),
        "version": "5"
    });

    // Route rules are ordered: sniff first so later rules can see the hostname,
    // then DNS hijack, then private IPs direct, then the user's domain list.
    let mut route_rules = vec![json!({ "action": "sniff" })];
    if settings.tun {
        // Windows broadcasts NetBIOS, mDNS and multicast on every adapter; under
        // auto_route that chatter would otherwise churn through the core.
        route_rules.push(json!({ "network": ["udp"], "port": [135, 137, 138, 139, 5353], "action": "reject" }));
        route_rules.push(json!({ "ip_cidr": ["224.0.0.0/3", "ff00::/8"], "action": "reject" }));
    }
    route_rules.extend([
        json!({ "protocol": "dns", "action": "hijack-dns" }),
        // SSH tunnels the user marked "through the server" go there whatever the
        // destination, including addresses private to the server's network.
        json!({ "inbound": "ssh", "outbound": "proxy" }),
        json!({ "ip_is_private": true, "outbound": "direct" }),
        // Anything arriving on the probe port is forced through the server. The UI
        // uses it to answer "is the server alive" without touching the domain list.
        json!({ "inbound": "probe", "outbound": "proxy" }),
    ]);
    if settings.tun {
        // Xray's own connection to the server must leave through the physical
        // interface, not loop back into the tunnel and to itself.
        route_rules.push(json!({ "process_name": [XRAY_PROCESS], "outbound": "direct" }));
    }
    let mut dns_rules: Vec<Value> = Vec::new();

    let direct = settings.normalized_direct();
    if !direct.is_empty() {
        route_rules.push(json!({ "domain_suffix": direct.clone(), "outbound": "direct" }));
        if settings.route_all {
            dns_rules.push(json!({ "domain_suffix": direct, "server": "dns-direct" }));
        }
    }

    // Process rules come before domain rules: "this app always goes through the
    // server" is a stronger statement than "this domain does".
    let (process_names, process_paths) = settings.process_rules();
    if !process_names.is_empty() {
        route_rules.push(json!({ "process_name": process_names, "outbound": "proxy" }));
    }
    if !process_paths.is_empty() {
        route_rules.push(json!({ "process_path": process_paths, "outbound": "proxy" }));
    }

    if !domains.is_empty() {
        route_rules.push(json!({ "domain_suffix": domains.clone(), "outbound": "proxy" }));
        // Resolve proxied names through the tunnel so a poisoned local resolver
        // cannot answer for them.
        dns_rules.push(json!({ "domain_suffix": domains, "server": "dns-proxy" }));
    }

    let mut inbounds = vec![
        json!({
            "type": "mixed",
            "tag": "in",
            "listen": "127.0.0.1",
            "listen_port": settings.listen_port
        }),
        json!({
            "type": "mixed",
            "tag": "probe",
            "listen": "127.0.0.1",
            "listen_port": settings.listen_port + 1
        }),
        json!({
            "type": "socks",
            "tag": "ssh",
            "listen": "127.0.0.1",
            "listen_port": settings.ssh_port()
        }),
    ];
    if settings.tun {
        let mut tun = json!({
            "type": "tun",
            "tag": "tun",
            "address": ["172.19.0.1/30", "fdfe:dcba:9876::1/126"],
            "mtu": 9000,
            "auto_route": true,
            // strict_route would also firewall off DNS servers reached through
            // other adapters, which breaks name resolution inside corporate VPNs.
            "strict_route": false,
            "stack": "mixed"
        });
        // Keep server addresses out of the tunnel's routes altogether: Xray
        // reaches the current one directly even before process matching kicks
        // in, and latency checks of the others measure the real network.
        let excluded = server_addresses(settings);
        if !excluded.is_empty() {
            tun["route_exclude_address"] = json!(excluded);
        }
        inbounds.push(tun);
    }

    // In TUN mode apps resolve through us and pick whatever family we answer
    // with. Servers without IPv6 egress would silently fail AAAA-first clients.
    let dns_strategy = if settings.tun { "ipv4_only" } else { "prefer_ipv4" };
    // In proxy mode keep the network's working DNS (including VPN/corporate
    // resolvers), rather than making every direct connection depend on UDP/53
    // to Cloudflare. TUN must use an external resolver to avoid DNS recursion.
    let direct_dns = if settings.tun {
        json!({ "type": "udp", "tag": "dns-direct", "server": "1.1.1.1" })
    } else {
        json!({ "type": "local", "tag": "dns-direct" })
    };

    Ok(json!({
        // Info carries the per-connection process and destination that explain a
        // failure, but logs every connection, so it is opt-in.
        "log": { "level": if settings.verbose_log { "info" } else { "warning" }, "timestamp": true },
        "dns": {
            "servers": [
                { "type": "https", "tag": "dns-proxy", "server": "1.1.1.1", "detour": "proxy" },
                direct_dns
            ],
            "rules": dns_rules,
            // In selective mode unmatched DNS stays independent of the server.
            "final": if settings.route_all { "dns-proxy" } else { "dns-direct" },
            "strategy": dns_strategy
        },
        "inbounds": inbounds,
        "outbounds": [
            proxy_outbound,
            { "type": "direct", "tag": "direct" }
        ],
        "route": {
            "rules": route_rules,
            "final": if settings.route_all { "proxy" } else { "direct" },
            "default_domain_resolver": "dns-direct",
            "find_process": true,
            // Direct and server-bound sockets must bind the physical interface,
            // otherwise auto_route sends them straight back into the tunnel.
            "auto_detect_interface": settings.tun
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::build_config;
    use crate::settings::{Server, Settings};

    fn settings_with(domains: &[&str]) -> Settings {
        Settings {
            server: Some(Server {
                label: "Estonia".into(),
                address: "203.0.113.10".into(),
                port: 47443,
                uuid: "11111111-2222-3333-4444-555555555555".into(),
                flow: "xtls-rprx-vision".into(),
                sni: "www.cloudflare.com".into(),
                public_key: "pk".into(),
                short_id: "ab".into(),
                fingerprint: "chrome".into(),
                params: Default::default(),
            }),
            domains: domains.iter().map(|d| d.to_string()).collect(),
            ..Settings::default()
        }
    }

    #[test]
    fn routes_listed_domains_to_proxy_and_rest_direct() {
        let cfg = build_config(&settings_with(&["youtube.com"])).unwrap();
        assert_eq!(cfg["route"]["final"], "direct");
        let rules = cfg["route"]["rules"].as_array().unwrap();
        let domain_rule = rules.last().unwrap();
        assert_eq!(domain_rule["outbound"], "proxy");
        assert_eq!(domain_rule["domain_suffix"][0], "youtube.com");
    }

    #[test]
    fn route_all_uses_proxy_by_default_and_preserves_direct_exceptions() {
        let mut settings = settings_with(&[]);
        settings.route_all = true;
        settings.direct = vec!["intranet.example.com".into()];
        let cfg = build_config(&settings).unwrap();

        assert_eq!(cfg["route"]["final"], "proxy");
        assert_eq!(cfg["dns"]["final"], "dns-proxy");
        let dns_rules = cfg["dns"]["rules"].as_array().unwrap();
        assert_eq!(dns_rules[0]["domain_suffix"][0], "intranet.example.com");
        assert_eq!(dns_rules[0]["server"], "dns-direct");
        let route_rules = cfg["route"]["rules"].as_array().unwrap();
        assert!(route_rules.iter().any(|rule| {
            rule["domain_suffix"][0] == "intranet.example.com" && rule["outbound"] == "direct"
        }));
        assert!(route_rules.iter().any(|rule| rule["ip_is_private"] == true));
    }

    #[test]
    fn ssh_inbound_always_reaches_the_server_ahead_of_direct_rules() {
        let mut settings = settings_with(&[]);
        settings.direct = vec!["intranet.example.com".into()];
        let cfg = build_config(&settings).unwrap();
        let ssh = cfg["inbounds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["tag"] == "ssh")
            .unwrap();
        assert_eq!(ssh["listen"], "127.0.0.1");
        assert_eq!(ssh["listen_port"].as_u64().unwrap(), settings.listen_port as u64 + 2);
        let rules = cfg["route"]["rules"].as_array().unwrap();
        let by_inbound = rules
            .iter()
            .position(|r| r["inbound"] == "ssh" && r["outbound"] == "proxy")
            .unwrap();
        let first_direct = rules.iter().position(|r| r["outbound"] == "direct").unwrap();
        assert!(by_inbound < first_direct);
    }

    #[test]
    fn rejects_ports_that_leave_no_room_for_the_extra_inbounds() {
        let mut settings = settings_with(&[]);
        settings.listen_port = 65533;
        assert!(build_config(&settings).is_err());
        settings.listen_port = 65532;
        assert!(build_config(&settings).is_ok());
    }

    #[test]
    fn server_traffic_goes_to_the_local_xray() {
        let settings = settings_with(&["youtube.com"]);
        let cfg = build_config(&settings).unwrap();
        let proxy = &cfg["outbounds"][0];
        assert_eq!(proxy["tag"], "proxy");
        assert_eq!(proxy["type"], "socks");
        assert_eq!(proxy["server"], "127.0.0.1");
        assert_eq!(proxy["server_port"].as_u64().unwrap(), settings.xray_port() as u64);
    }

    #[test]
    fn tun_lets_xray_reach_the_server_directly() {
        let mut settings = settings_with(&["youtube.com"]);
        let plain = build_config(&settings).unwrap();
        assert!(plain["route"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["process_name"][0] != super::XRAY_PROCESS));

        settings.tun = true;
        let cfg = build_config(&settings).unwrap();
        let tun = cfg["inbounds"].as_array().unwrap().iter().find(|i| i["type"] == "tun").unwrap();
        assert_eq!(tun["route_exclude_address"][0], "203.0.113.10/32");

        let mut other = settings.server.clone().unwrap();
        other.address = "198.51.100.5".into();
        let mut named = other.clone();
        named.address = "edge.example.com".into();
        settings.subscription = Some(crate::settings::Subscription {
            servers: vec![settings.server.clone().unwrap(), other, named],
            ..Default::default()
        });
        let cfg = build_config(&settings).unwrap();
        let tun = cfg["inbounds"].as_array().unwrap().iter().find(|i| i["type"] == "tun").unwrap();
        assert_eq!(tun["route_exclude_address"], serde_json::json!(["203.0.113.10/32", "198.51.100.5/32"]));
        let rules = cfg["route"]["rules"].as_array().unwrap();
        let xray = rules
            .iter()
            .position(|r| r["process_name"][0] == super::XRAY_PROCESS && r["outbound"] == "direct")
            .unwrap();
        let hijack = rules.iter().position(|r| r["action"] == "hijack-dns").unwrap();
        let proxied = rules.iter().position(|r| r["outbound"] == "proxy" && !r["domain_suffix"].is_null()).unwrap();
        assert!(hijack < xray && xray < proxied);
    }

    #[test]
    fn empty_domain_list_sends_no_user_traffic_through_the_server() {
        let cfg = build_config(&settings_with(&[])).unwrap();
        let rules = cfg["route"]["rules"].as_array().unwrap();

        // The probe inbound is allowed to reach the server — it exists precisely
        // to test the server. Nothing arriving on the main inbound may.
        let user_rules_to_proxy: Vec<_> = rules
            .iter()
            .filter(|r| r["outbound"] == "proxy" && r["inbound"] != "probe" && r["inbound"] != "ssh")
            .collect();
        assert!(user_rules_to_proxy.is_empty(), "{user_rules_to_proxy:?}");

        assert_eq!(cfg["route"]["final"], "direct");
        assert!(cfg["dns"]["rules"].as_array().unwrap().is_empty());
    }

    #[test]
    fn probe_inbound_always_reaches_the_server() {
        let cfg = build_config(&settings_with(&["youtube.com"])).unwrap();
        let inbounds = cfg["inbounds"].as_array().unwrap();
        assert_eq!(inbounds[1]["tag"], "probe");
        assert_eq!(
            inbounds[1]["listen_port"].as_u64().unwrap(),
            inbounds[0]["listen_port"].as_u64().unwrap() + 1
        );
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert!(rules
            .iter()
            .any(|r| r["inbound"] == "probe" && r["outbound"] == "proxy"));
    }

    #[test]
    fn process_rules_split_by_shape_and_outrank_domains() {
        let mut settings = settings_with(&["youtube.com"]);
        settings.processes = vec!["codex".into(), "/usr/bin/curl".into(), "claude".into()];
        let cfg = build_config(&settings).unwrap();

        assert_eq!(cfg["route"]["find_process"], true);
        let rules = cfg["route"]["rules"].as_array().unwrap();

        let by_name = rules.iter().position(|r| !r["process_name"].is_null()).unwrap();
        let by_path = rules.iter().position(|r| !r["process_path"].is_null()).unwrap();
        let by_domain = rules.iter().position(|r| !r["domain_suffix"].is_null()).unwrap();

        assert_eq!(rules[by_name]["process_name"][0], "codex");
        assert_eq!(rules[by_name]["process_name"][1], "claude");
        assert_eq!(rules[by_path]["process_path"][0], "/usr/bin/curl");
        assert!(by_name < by_domain && by_path < by_domain);
    }

    #[test]
    fn direct_domains_outrank_process_and_domain_rules() {
        let mut settings = settings_with(&["argustelecom.ru"]);
        settings.processes = vec!["claude.exe".into()];
        settings.direct = vec!["jira.argustelecom.ru".into()];
        let cfg = build_config(&settings).unwrap();
        let rules = cfg["route"]["rules"].as_array().unwrap();

        let direct = rules
            .iter()
            .position(|r| r["outbound"] == "direct" && !r["domain_suffix"].is_null())
            .unwrap();
        let by_name = rules.iter().position(|r| !r["process_name"].is_null()).unwrap();
        let proxied = rules
            .iter()
            .position(|r| r["outbound"] == "proxy" && !r["domain_suffix"].is_null())
            .unwrap();

        assert_eq!(rules[direct]["domain_suffix"][0], "jira.argustelecom.ru");
        assert!(direct < by_name && direct < proxied);
    }

    #[test]
    fn process_lookup_is_on_so_the_log_can_name_apps() {
        let cfg = build_config(&settings_with(&["youtube.com"])).unwrap();
        assert_eq!(cfg["route"]["find_process"], true);
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert!(rules.iter().all(|r| r["process_name"].is_null()));
    }

    #[test]
    fn per_connection_logging_is_opt_in() {
        let mut settings = settings_with(&["youtube.com"]);
        assert_eq!(build_config(&settings).unwrap()["log"]["level"], "warning");
        settings.verbose_log = true;
        assert_eq!(build_config(&settings).unwrap()["log"]["level"], "info");
    }

    #[test]
    fn tun_rejects_broadcast_chatter_before_dns_hijack() {
        let mut settings = settings_with(&["youtube.com"]);
        let proxy_rules = build_config(&settings).unwrap()["route"]["rules"].clone();
        assert!(proxy_rules.as_array().unwrap().iter().all(|r| r["action"] != "reject"));

        settings.tun = true;
        let cfg = build_config(&settings).unwrap();
        let rules = cfg["route"]["rules"].as_array().unwrap();
        let hijack = rules.iter().position(|r| r["action"] == "hijack-dns").unwrap();
        let rejects: Vec<usize> = rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r["action"] == "reject")
            .map(|(i, _)| i)
            .collect();
        assert_eq!(rejects.len(), 2);
        assert!(rejects.iter().all(|&i| i < hijack));
        assert!(rules.iter().any(|r| r["port"].as_array().is_some_and(|p| p.contains(&5353.into()))));
        assert!(rules.iter().any(|r| r["ip_cidr"][0] == "224.0.0.0/3"));
    }

    #[test]
    fn proxy_mode_has_no_tun_inbound() {
        let cfg = build_config(&settings_with(&["youtube.com"])).unwrap();
        let inbounds = cfg["inbounds"].as_array().unwrap();
        assert!(inbounds.iter().all(|i| i["type"] != "tun"));
        assert_eq!(cfg["dns"]["strategy"], "prefer_ipv4");
        assert_eq!(cfg["route"]["auto_detect_interface"], false);
        assert_eq!(cfg["dns"]["final"], "dns-direct");
        assert_eq!(cfg["dns"]["servers"][1]["type"], "local");
    }

    #[test]
    fn tun_mode_captures_everything_but_keeps_the_split() {
        let mut settings = settings_with(&["youtube.com"]);
        settings.tun = true;
        let cfg = build_config(&settings).unwrap();

        let inbounds = cfg["inbounds"].as_array().unwrap();
        let tun = inbounds.iter().find(|i| i["type"] == "tun").unwrap();
        assert_eq!(tun["auto_route"], true);
        assert_eq!(tun["strict_route"], false);
        assert_eq!(cfg["dns"]["strategy"], "ipv4_only");
        assert_eq!(cfg["route"]["auto_detect_interface"], true);
        assert_eq!(cfg["dns"]["final"], "dns-direct");
        assert_eq!(cfg["dns"]["servers"][1]["type"], "udp");

        assert!(inbounds.iter().any(|i| i["tag"] == "in"));
        assert!(inbounds.iter().any(|i| i["tag"] == "probe"));

        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert_eq!(rules[0]["action"], "sniff");
        assert!(rules.iter().any(|r| r["action"] == "hijack-dns"));
        assert_eq!(cfg["route"]["final"], "direct");
    }

    #[test]
    fn missing_server_is_an_error() {
        let settings = Settings::default();
        assert!(build_config(&settings).is_err());
    }
}
