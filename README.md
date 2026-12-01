# Routeway

Desktop traffic routing for **Windows and macOS**. Send selected websites and apps—or all traffic—through your own VLESS/REALITY server, with always-direct exceptions. Built with Tauri, React and sing-box.

## Features

- Selective domain and process rules or route-all mode, with always-direct exceptions.
- System proxy and TUN modes; TUN supports TCP/UDP and requires administrator privileges.
- A light tunnel check once a minute, with latency shown next to the server; the core restarts automatically only if its process exits.
- Process diagnostics, core restart and cleanup controls.
- Tray operation, optional launch at login and auto-connect, signed automatic updates.
- SSH port forwards with independent connection controls, status, logs and automatic reconnection on Windows and macOS.

## Get started

Download a build from [Releases](https://github.com/sx-motive/routeway/releases), add your server, choose domains or apps, and connect. Installers are unsigned; update artifacts are signed.

System proxy mode handles traffic from apps that use the proxy. Use TUN for apps that ignore it or need UDP. Closing the window keeps routing active; use **Quit** in the tray to exit.

## SSH tunnels

The SSH tab uses the system OpenSSH client (Windows OpenSSH Client or `/usr/bin/ssh` on macOS). Configure key authentication and verify the host fingerprint in a terminal first. Use a host alias from `~/.ssh/config` or `user@hostname`; an optional absolute SSH config path is supported. Encrypted keys can use an existing SSH agent. Routeway never stores private keys or passwords.

Each profile forwards one or more ports on `127.0.0.1` to services reachable from the SSH server. “Connected” means SSH authenticated and all configured local listeners opened; it does not check the remote applications. Occupied ports and connection failures appear in the profile, with a retry every ten seconds. OpenSSH keepalives detect broken connections.

SSH profiles are stored separately in `ssh-tunnels.json` in the Routeway configuration directory. Autoconnect runs when Routeway starts; enable launch at login in Settings to also start after signing in. Proxy disconnect, cleanup and core restart do not stop SSH. Closing the window leaves tunnels in the tray; fully quitting or restarting Routeway stops them. Changes to forwarding rules stop the affected profile; reconnect to use the new settings. Stop other tunnel managers before connecting profiles that use the same local ports.

By default SSH connects over your own network, independent of the proxy. Turn on “Through the Routeway server” in a profile to send that SSH connection through the VLESS server instead, in proxy and TUN mode alike. Routeway passes OpenSSH a `ProxyCommand` that runs Routeway itself as a SOCKS client of a dedicated loopback inbound on the main port + 2 (2082 by default), which always exits through the server. Such a tunnel waits until Routeway is connected, drops when the proxy disconnects and reconnects once it is back. The option replaces any `ProxyCommand` or `ProxyJump` configured for that host.

Launching Routeway with `--connect` also connects routing for that launch without changing the saved auto-connect preference.

## Development

Requires Node.js, stable Rust and the [Tauri platform prerequisites](https://v2.tauri.app/start/prerequisites/).

```sh
npm ci
npm run tauri:dev
```

The dev command downloads the pinned sing-box core automatically. For a fresh desktop build, run `npm run core` first.

```sh
npm run tauri:build                              # Desktop packages
npm run build                                    # Frontend build and typecheck
npm test                                         # Frontend tests
cargo test --manifest-path src-tauri/Cargo.toml    # Rust tests
```

Core version: `CORE_VERSION` in `scripts/fetch-core.mjs`. Regenerate platform icons and theme-aware UI logos with `node scripts/make-icon.mjs`.

## License

[GPL-3.0-or-later](LICENSE), without warranty. Copyright (C) 2026 Routeway contributors.

Bundled sing-box retains its [upstream license](licenses/sing-box-LICENSE.txt). See [NOTICE](NOTICE) for its exact version, source code and build instructions.
