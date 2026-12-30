//! Connections of clients, by TCP or by WebSocket. This only moves bytes between them and a [`Line`].

use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use lc_server::socket::Line;
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::Notify,
    time::{Instant, sleep_until, timeout},
};

/// How long a connection can be without anything going either way.
const IDLE: Duration = Duration::from_secs(30);
/// How long somebody can take to receive what is left when they are sent away.
const GOODBYE: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct Wire {
    pub line: Arc<Line>,
    pub address: String,
    /// Something came in, or was sent.
    moved: Arc<Notify>,
    /// There is something to send, or the end.
    wake: Arc<Notify>,
}

impl Wire {
    pub fn new(address: String) -> Self {
        let wake = Arc::new(Notify::new());
        let waker = wake.clone();
        Wire { line: Line::new(move || waker.notify_one()), address, moved: Arc::default(), wake }
    }

    /// Waits for this many bytes. Nothing if the connection ended before.
    pub async fn read(&self, count: usize) -> Option<Vec<u8>> {
        loop {
            if let Some(data) = self.line.take(count) {
                return Some(data);
            }
            if self.line.is_closed() {
                return None;
            }
            self.moved().await;
        }
    }
    /// Waits until something came in or went out.
    pub async fn moved(&self) {
        self.moved.notified().await;
    }

    fn came(&self, data: &[u8]) {
        if !self.line.receive(data) {
            self.line.close();
        }
        self.moved.notify_one();
    }

    pub async fn run_tcp(self, mut stream: TcpStream) {
        let _ = stream.set_nodelay(true);
        let (mut from, mut to) = stream.split();
        let mut buffer = vec![0; 8192];
        let mut last = Instant::now();
        while !self.line.is_closed() {
            tokio::select! {
                read = from.read(&mut buffer) => match read {
                    Ok(count @ 1..) => self.came(&buffer[..count]),
                    _ => break,
                },
                _ = self.wake.notified() => {
                    let out = self.line.outgoing();
                    // Whoever does not take it for so long is gone.
                    if !matches!(timeout(IDLE, to.write_all(&out)).await, Ok(Ok(()))) {
                        break;
                    }
                    self.moved.notify_one();
                }
                _ = sleep_until(last + IDLE) => break,
            }
            last = Instant::now();
        }
        self.line.close();
        self.moved.notify_one();
        let _ = timeout(GOODBYE, async {
            to.write_all(&self.line.outgoing()).await?;
            to.shutdown().await
        })
        .await;
    }

    pub async fn run_web(self, socket: WebSocket) {
        let (mut to, mut from) = socket.split();
        while !self.line.is_closed() {
            tokio::select! {
                message = from.next() => match message {
                    Some(Ok(Message::Binary(data))) => self.came(&data),
                    Some(Ok(Message::Text(data))) => self.came(data.as_bytes()),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                },
                _ = self.wake.notified() => {
                    let out = self.line.outgoing();
                    if !out.is_empty() && !matches!(timeout(IDLE, to.send(Message::Binary(out.into()))).await, Ok(Ok(()))) {
                        break;
                    }
                    self.moved.notify_one();
                }
            }
        }
        self.line.close();
        self.moved.notify_one();
        let _ = timeout(GOODBYE, async {
            let out = self.line.outgoing();
            if !out.is_empty() {
                to.send(Message::Binary(out.into())).await?;
            }
            to.close().await
        })
        .await;
    }
}
