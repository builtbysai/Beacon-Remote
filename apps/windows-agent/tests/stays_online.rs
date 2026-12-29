//! The program itself, in a folder of its own, against a small server on this computer: one answer that is cut off, or
//! one request it cannot open, must not take the computer offline for good.
#![cfg(windows)]
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Reads one request and gives its path.
fn read(stream: &TcpStream) -> String {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
            break;
        }
        if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
    }
    reader.read_exact(&mut vec![0; length]).unwrap();
    first.split(' ').nth(1).unwrap_or_default().to_owned()
}
fn answer(mut stream: TcpStream, body: &str, announced: usize) {
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {announced}\r\nConnection: close\r\n\r\n{body}"
    );
}

#[test]
fn a_broken_answer_and_a_bad_request_do_not_end_being_online() {
    let folder = std::env::temp_dir().join(format!("beacon-online-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (told, heartbeats) = mpsc::channel();
    thread::spawn(move || {
        let mut count = 0;
        for stream in listener.incoming().flatten() {
            let path = read(&stream);
            if path == "/api/agent/enroll" {
                let body = r#"{"machineId":"11111111-1111-4111-8111-111111111111"}"#;
                answer(stream, body, body.len());
            } else if path.starts_with("/api/agent/heartbeat") {
                count += 1;
                match count {
                    // Cut off on the way.
                    1 => answer(stream, "{\"sessions\":", 400),
                    // Whole, but with a request that means nothing.
                    2 => {
                        let body = r#"{"pollAfterMillis":0,"sessions":[{"id":"not an id"}]}"#;
                        answer(stream, body, body.len());
                    }
                    _ => {
                        let body = r#"{"pollAfterMillis":15000}"#;
                        answer(stream, body, body.len());
                    }
                }
                if told.send(count).is_err() {
                    break;
                }
            }
        }
    });
    let agent = |command: &str| {
        let mut agent = Command::new(env!("CARGO_BIN_EXE_beacon-remote-agent"));
        agent
            .arg(command)
            .env("LOCALAPPDATA", &folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
        agent
    };
    let mut pairing = agent("pair").spawn().unwrap();
    pairing
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{origin}\nTest\ncode\n").as_bytes())
        .unwrap();
    assert!(pairing.wait().unwrap().success(), "pairing");

    let running = Running(agent("run").spawn().unwrap());
    for expected in 1..=3 {
        assert_eq!(
            heartbeats.recv_timeout(Duration::from_secs(20)),
            Ok(expected),
            "the computer went offline and stayed offline"
        );
    }
    drop(running);
    let _ = std::fs::remove_dir_all(folder);
}
