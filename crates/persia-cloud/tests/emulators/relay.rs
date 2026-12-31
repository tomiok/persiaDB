//! A TCP relay in front of a real server, for these tests only: it passes the bytes of each connection on as they are
//! and breaks the connection where a test says. So the server is real and applies what it was sent, while the client
//! sees the cut. No container is stopped for it, so the other tests of this binary run beside it.

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

/// What happens to one connection. Bytes are counted over the connection, HTTP heads included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Break {
    None,
    /// Closed on both sides once the server has been sent this many bytes: it saw a part of a request.
    Request(usize),
    /// Closed on both sides once the client has been sent this many bytes: with 0, the server has answered and the
    /// client never learns it.
    Answer(usize),
    /// The client is sent this many bytes and then nothing, on an open connection.
    Stall(usize),
}

pub struct Relay {
    pub endpoint: String,
    addr: SocketAddr,
    conns: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Relay {
    /// Relays to `upstream`; the n-th connection (from 0) breaks as `plan(n)` says.
    pub fn start(
        upstream: SocketAddr,
        plan: impl Fn(usize) -> Break + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (conns, stop) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (counted, stopped) = (Arc::clone(&conns), Arc::clone(&stop));
        thread::spawn(move || {
            for client in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(client) = client else { continue };
                let plan = plan(counted.fetch_add(1, Ordering::SeqCst));
                let Ok(server) = TcpStream::connect(upstream) else {
                    continue;
                };
                join(client, server, plan);
            }
        });
        Self {
            endpoint: format!("http://{addr}"),
            addr,
            conns,
            stop,
        }
    }

    /// Connections accepted so far.
    pub fn connections(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        // Unblocks the accept loop; a connection's threads end when either side closes it.
        self.stop.store(true, Ordering::SeqCst);
        drop(TcpStream::connect(self.addr));
    }
}

fn join(client: TcpStream, server: TcpStream, plan: Break) {
    client.set_nodelay(true).unwrap();
    server.set_nodelay(true).unwrap();
    let (client2, server2) = (client.try_clone().unwrap(), server.try_clone().unwrap());
    let (request, answer, stall) = match plan {
        Break::None => (usize::MAX, usize::MAX, false),
        Break::Request(bytes) => (bytes, usize::MAX, false),
        Break::Answer(bytes) => (usize::MAX, bytes, false),
        Break::Stall(bytes) => (usize::MAX, bytes, true),
    };
    thread::spawn(move || copy(client, server, request, false));
    thread::spawn(move || copy(server2, client2, answer, stall));
}

/// Copies at most `limit` bytes; at the first byte past them, closes both (or, with `stall`, drops what follows).
fn copy(mut from: TcpStream, mut to: TcpStream, limit: usize, stall: bool) {
    let mut left = limit;
    let mut buffer = vec![0; 64 * 1024];
    while let Ok(read @ 1..) = from.read(&mut buffer) {
        let passed = read.min(left);
        if to.write_all(&buffer[..passed]).is_err() {
            break;
        }
        left -= passed;
        if passed < read && !stall {
            break;
        }
    }
    // Either may be closed already.
    drop(from.shutdown(Shutdown::Both));
    drop(to.shutdown(Shutdown::Both));
}
