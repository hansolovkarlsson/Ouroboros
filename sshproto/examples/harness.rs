//! The host harness for `sshproto` (step 3 of `docs/roadmap/roadmap-ssh.md`):
//! the engine served on `127.0.0.1`, so the Mac's own `ssh` can be run
//! against it. `scripts/test-sshproto.py` drives it; it is not a server
//! for anything else.
//!
//! `harness <authorized_keys> <host-key-out>`: makes a fresh host key, writes
//! its public half to `<host-key-out>` as a `known_hosts` key (`ssh-ed25519
//! <base64>`), listens on a port the system picks, prints `port N` on
//! stdout, and serves connections one at a time until killed. Only the user
//! `test` may log in, with a key in `<authorized_keys>`. A second port,
//! printed as `refuse-port N` on the next line, answers every connection
//! with `sshproto::refusal` (too many connections) and closes it: what
//! `sshd` sends a third connection (SSH step 6, S2).
//!
//! **It runs no host command.** A session's command is one of four
//! built-ins, enough to check what the protocol carries:
//! - `echo WORDS`: the words and a newline, status 0;
//! - `exit N`: no output, status N;
//! - `count N`: N bytes, byte i being `i % 251`, status 0;
//! - `bytes`: reads its input to the end and prints how many bytes it had;
//! - `keepalive`: sends the engine's `keepalive@openssh.com` request, and
//!   prints `keepalive answered` once the client has answered it (D8);
//! - anything else: `harness: CMD: not found` on stderr, status 127.
//!
//! **A shell, with a terminal** (SSH step 7e): after a `pty-req` and a
//! `shell` it prints `harness$ `, echoes each byte typed, and at a CR runs
//! the line: `size` prints the terminal's size as the client last gave it,
//! `COLSxROWS`, `exit` ends the session with status 0, and any other line is
//! printed back. Each answer starts on a new line (CR LF), as a terminal's
//! would.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

use sshproto::{base64, wire, Event, Host, Server};

struct HarnessHost {
    urandom: std::fs::File,
    authorized_keys: Vec<u8>,
}

impl Host for HarnessHost {
    fn random(&mut self, out: &mut [u8]) {
        self.urandom.read_exact(out).expect("/dev/urandom");
    }

    fn authorized(&mut self, user: &[u8], key: &[u8; 32]) -> bool {
        user == b"test" && sshproto::authkeys::contains(&self.authorized_keys, key)
    }
}

/// What a session's command produces, worked out when it is asked for.
struct Command {
    out: Vec<u8>,
    err: Vec<u8>,
    status: u32,
    /// `bytes`: the output waits for the input's end.
    counting: Option<usize>,
    /// `keepalive`: the output waits for the client's answer.
    waiting: bool,
}

fn command(line: &[u8]) -> Command {
    let text = String::from_utf8_lossy(line).into_owned();
    let mut words = text.split_whitespace();
    let name = words.next().unwrap_or("");
    let rest: Vec<&str> = words.collect();
    let mut c = Command { out: Vec::new(), err: Vec::new(), status: 0, counting: None, waiting: false };
    match (name, rest.as_slice()) {
        ("echo", w) => {
            c.out = format!("{}\n", w.join(" ")).into_bytes();
        }
        ("exit", [n]) if n.parse::<u32>().is_ok() => c.status = n.parse().unwrap(),
        ("count", [n]) if n.parse::<usize>().is_ok() => {
            c.out = (0..n.parse::<usize>().unwrap()).map(|i| (i % 251) as u8).collect();
        }
        ("bytes", []) => c.counting = Some(0),
        // Its line is set once the client answers (see `session`).
        ("keepalive", []) => c.waiting = true,
        _ => {
            c.err = format!("harness: {text}: not found\n").into_bytes();
            c.status = 127;
        }
    }
    c
}

fn flush(server: &mut Server, stream: &mut TcpStream) -> std::io::Result<()> {
    while !server.output().is_empty() {
        let n = stream.write(server.output())?;
        server.consume_output(n);
    }
    Ok(())
}

fn session(stream: &mut TcpStream, host: &mut HarnessHost, secret: &[u8; 32]) {
    let mut server = Server::new();
    server.start(secret, host);
    let mut cmd: Option<Command> = None;
    // A keepalive asked and not yet answered.
    let mut asked = false;
    // The terminal's size from `pty-req` and `window-change`, and the shell
    // session: its line so far and what it has still to send.
    let mut size = (0u32, 0u32);
    let mut shell: Option<(Vec<u8>, Vec<u8>)> = None;
    let (mut out_sent, mut err_sent, mut finished) = (0, 0, false);
    let mut buf = vec![0u8; 65536];
    loop {
        if let Err(e) = flush(&mut server, stream) {
            eprintln!("harness: write: {e}");
            return;
        }
        let n = match stream.read(&mut buf) {
            Ok(0) => {
                eprintln!("harness: the client closed the connection");
                return;
            }
            Ok(n) => n,
            Err(e) => {
                eprintln!("harness: read: {e}");
                return;
            }
        };
        let mut off = 0;
        while off < n {
            off += server.receive(&buf[off..n]);
            loop {
                match server.poll(host) {
                    Ok(None) => break,
                    Ok(Some(Event::Exec(line))) => {
                        let line = line.to_vec();
                        eprintln!("harness: exec {:?} as {:?}", String::from_utf8_lossy(&line),
                            String::from_utf8_lossy(server.user().unwrap_or(b"?")));
                        cmd = Some(command(&line));
                        if line == b"keepalive" {
                            asked = server.keepalive();
                            eprintln!("harness: keepalive sent: {asked}");
                        }
                    }
                    Ok(Some(Event::Data(d))) => {
                        if let Some(Command { counting: Some(k), .. }) = cmd.as_mut() {
                            *k += d.len();
                        }
                        if let Some((line, out)) = shell.as_mut() {
                            for &b in d {
                                if b != b'\r' {
                                    line.push(b);
                                    out.push(b);
                                    continue;
                                }
                                let typed = std::mem::take(line);
                                if typed == b"exit" {
                                    out.extend_from_slice(b"\r\n");
                                    cmd = Some(Command { out: std::mem::take(out), err: Vec::new(), status: 0, counting: None, waiting: false });
                                    break;
                                }
                                let answer = if typed == b"size" { format!("{}x{}", size.0, size.1).into_bytes() } else { typed };
                                out.extend_from_slice(b"\r\n");
                                out.extend_from_slice(&answer);
                                out.extend_from_slice(b"\r\nharness$ ");
                            }
                        }
                    }
                    Ok(Some(Event::Pty { cols, rows })) => {
                        size = (cols, rows);
                        eprintln!("harness: pty {cols}x{rows}");
                    }
                    Ok(Some(Event::Shell)) => {
                        eprintln!("harness: shell as {:?}", String::from_utf8_lossy(server.user().unwrap_or(b"?")));
                        shell = Some((Vec::new(), b"harness$ ".to_vec()));
                    }
                    Ok(Some(Event::WindowChange { cols, rows })) => {
                        size = (cols, rows);
                        eprintln!("harness: window-change {cols}x{rows}");
                    }
                    Ok(Some(Event::Eof)) => {
                        if let Some(c) = cmd.as_mut() {
                            if let Some(k) = c.counting.take() {
                                c.out = format!("{k}\n").into_bytes();
                            }
                        }
                    }
                    Ok(Some(Event::Closed)) => eprintln!("harness: the channel closed"),
                    Err(e) => {
                        eprintln!("harness: refused: {}", e.0);
                        let _ = flush(&mut server, stream);
                        return;
                    }
                }
            }
        }
        if asked && server.unanswered_keepalives() == 0 {
            asked = false;
            eprintln!("harness: keepalive answered");
            if let Some(c) = cmd.as_mut() {
                c.waiting = false;
                c.out = b"keepalive answered\n".to_vec();
            }
        }
        // The shell's output, until `exit` turns the rest into a command's.
        if cmd.is_none() {
            if let Some((_, out)) = shell.as_mut() {
                let n = server.send_data(out);
                out.drain(..n);
            }
        }
        if let Some(c) = cmd.as_mut() {
            // As much as the window lets through, flushing as it goes; a
            // read waits only once the window (or a rekey) stops it.
            while c.counting.is_none() && !c.waiting && !finished {
                let e = server.send_stderr(&c.err[err_sent..]);
                let o = server.send_data(&c.out[out_sent..]);
                err_sent += e;
                out_sent += o;
                if out_sent == c.out.len() && err_sent == c.err.len() && server.finish(c.status) {
                    finished = true;
                }
                if e + o == 0 {
                    break;
                }
                if let Err(e) = flush(&mut server, stream) {
                    eprintln!("harness: write: {e}");
                    return;
                }
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: harness <authorized_keys> <host-key-out>");
        std::process::exit(2);
    }
    let mut host = HarnessHost {
        urandom: std::fs::File::open("/dev/urandom").expect("/dev/urandom"),
        authorized_keys: std::fs::read(&args[1]).expect("authorized_keys"),
    };
    let mut secret = [0u8; 32];
    host.random(&mut secret);
    let blob = wire::key_blob(&ed25519::public_key(&secret));
    let mut text = [0u8; base64::encoded_len(wire::KEY_BLOB_LEN)];
    let len = base64::encode(&blob, &mut text).unwrap();
    std::fs::write(&args[2], format!("ssh-ed25519 {}\n", String::from_utf8_lossy(&text[..len])))
        .expect("host key out");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let refuser = TcpListener::bind("127.0.0.1:0").expect("bind");
    println!("port {}", listener.local_addr().unwrap().port());
    println!("refuse-port {}", refuser.local_addr().unwrap().port());
    std::io::stdout().flush().unwrap();
    std::thread::spawn(move || {
        for stream in refuser.incoming().flatten() {
            let mut out = [0u8; 256];
            let n = sshproto::refusal(&mut out, sshproto::DISCONNECT_TOO_MANY_CONNECTIONS, b"too many connections")
                .expect("a refusal fits");
            let mut s = stream;
            let _ = s.write_all(&out[..n]);
            // Our half closed, then the client read to its end: closing with
            // its bytes unread resets the connection, and the reset can
            // overtake the DISCONNECT (one run in three lost it).
            let _ = s.shutdown(std::net::Shutdown::Write);
            let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let mut sink = [0u8; 1024];
            while matches!(s.read(&mut sink), Ok(k) if k > 0) {}
            eprintln!("harness: refused a connection: too many connections");
        }
    });
    for stream in listener.incoming() {
        match stream {
            Ok(mut s) => {
                eprintln!("harness: connection from {}", s.peer_addr().map(|a| a.to_string()).unwrap_or_default());
                session(&mut s, &mut host, &secret);
                eprintln!("harness: connection over");
            }
            Err(e) => eprintln!("harness: accept: {e}"),
        }
    }
}
