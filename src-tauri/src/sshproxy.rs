//! `routeway --ssh-proxy <port> <host> <port>`: an OpenSSH ProxyCommand that
//! carries the SSH stream through the core's dedicated `ssh` inbound.
//!
//! Windows OpenSSH has no `nc`, and SSH ignores the system proxy, so the app
//! binary itself speaks SOCKS5 to loopback and pumps stdin/stdout.
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Shutdown, TcpStream},
    thread,
    time::Duration,
};

pub const FLAG: &str = "--ssh-proxy";

pub fn run(args: &[String]) -> i32 {
    let [port, host, target_port] = args else {
        eprintln!("Routeway: usage: {FLAG} <core-port> <host> <port>");
        return 2;
    };
    let (Ok(port), Ok(target_port)) = (port.parse::<u16>(), target_port.parse::<u16>()) else {
        eprintln!("Routeway: invalid port.");
        return 2;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let stream = match connect(port, host, target_port) {
        Ok(stream) => stream,
        Err(err) => {
            eprintln!("Routeway: {err}");
            return 1;
        }
    };
    pump(stream)
}

fn connect(port: u16, host: &str, target_port: u16) -> Result<TcpStream, String> {
    let mut stream = TcpStream::connect_timeout(
        &([127, 0, 0, 1], port).into(),
        Duration::from_secs(5),
    )
    .map_err(|err| {
        format!(
            "cannot reach the Routeway core on 127.0.0.1:{port} ({err}). Is Routeway connected?"
        )
    })?;
    let _ = stream.set_nodelay(true);
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|e| e.to_string())?;
    let io_err = |err: io::Error| format!("SOCKS handshake with the core failed: {err}");

    stream.write_all(&[5, 1, 0]).map_err(io_err)?;
    let mut reply = [0u8; 2];
    stream.read_exact(&mut reply).map_err(io_err)?;
    if reply != [5, 0] {
        return Err("the core refused the SOCKS handshake.".into());
    }

    stream
        .write_all(&request(host, target_port)?)
        .map_err(io_err)?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).map_err(io_err)?;
    if head[1] != 0 {
        return Err(format!(
            "the server could not open {host}:{target_port} (SOCKS error {}).",
            head[1]
        ));
    }
    let rest = match head[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).map_err(io_err)?;
            len[0] as usize + 2
        }
        _ => return Err("malformed SOCKS reply from the core.".into()),
    };
    let mut skip = vec![0u8; rest];
    stream.read_exact(&mut skip).map_err(io_err)?;
    stream.set_read_timeout(None).map_err(|e| e.to_string())?;
    Ok(stream)
}

fn request(host: &str, port: u16) -> Result<Vec<u8>, String> {
    let mut out = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            out.push(1);
            out.extend(ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            out.push(4);
            out.extend(ip.octets());
        }
        Err(_) => {
            if host.is_empty() || host.len() > 255 {
                return Err(format!("invalid SSH host name \"{host}\"."));
            }
            out.push(3);
            out.push(host.len() as u8);
            out.extend(host.as_bytes());
        }
    }
    out.extend(port.to_be_bytes());
    Ok(out)
}

/// Copy both directions until the server side closes. Stdout is written
/// unbuffered: std's stdout is line-buffered, which would stall a binary stream.
fn pump(stream: TcpStream) -> i32 {
    let Ok(mut upstream) = stream.try_clone() else {
        return 1;
    };
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut buf = [0u8; 32 * 1024];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if upstream.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = upstream.shutdown(Shutdown::Write);
    });
    let mut downstream = stream;
    let mut stdout = io::stdout().lock();
    let mut buf = [0u8; 32 * 1024];
    loop {
        match downstream.read(&mut buf) {
            Ok(0) => return 0,
            Err(_) => return 1,
            Ok(n) => {
                if stdout
                    .write_all(&buf[..n])
                    .and_then(|_| stdout.flush())
                    .is_err()
                {
                    return 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn encodes_every_address_kind() {
        assert_eq!(
            request("10.0.0.1", 22).unwrap(),
            [5, 1, 0, 1, 10, 0, 0, 1, 0, 22]
        );
        let v6 = request("::1", 2222).unwrap();
        assert_eq!(v6[3], 4);
        assert_eq!(v6.len(), 4 + 16 + 2);
        assert_eq!(&v6[20..], &2222u16.to_be_bytes());
        assert_eq!(
            request("ex.org", 22).unwrap(),
            [5, 1, 0, 3, 6, b'e', b'x', b'.', b'o', b'r', b'g', 0, 22]
        );
        assert!(request(&"a".repeat(256), 22).is_err());
    }

    #[test]
    fn completes_a_socks_handshake() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut greet = [0u8; 3];
            s.read_exact(&mut greet).unwrap();
            s.write_all(&[5, 0]).unwrap();
            let mut req = [0u8; 4 + 1 + 7 + 2];
            s.read_exact(&mut req).unwrap();
            assert_eq!(&req[5..12], b"example");
            s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            s.write_all(b"SSH-2.0-test").unwrap();
        });
        let mut stream = connect(port, "example", 22).unwrap();
        let mut banner = [0u8; 12];
        stream.read_exact(&mut banner).unwrap();
        assert_eq!(&banner, b"SSH-2.0-test");
        server.join().unwrap();
    }

    #[test]
    fn reports_a_missing_core() {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(connect(port, "example", 22)
            .unwrap_err()
            .contains("Is Routeway connected"));
    }
}
