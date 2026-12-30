//! What the login, friend and logger servers have in common: JSON over WebSockets, from every world.

use crate::Result;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::{fmt::Display, future::Future, sync::Arc, time::Duration};
use tokio::{net::{TcpListener, TcpStream}, sync::mpsc};
use tokio_tungstenite::tungstenite::{
    Message,
    handshake::server::{ErrorResponse, Request, Response},
    http::{StatusCode, header::ORIGIN},
};

/// The way back to one world.
#[derive(Clone)]
pub struct Peer(mpsc::UnboundedSender<Option<Value>>);

impl Peer {
    pub fn send(&self, message: Value) {
        let _ = self.0.send(Some(message));
    }
    pub fn close(&self) {
        let _ = self.0.send(None);
    }
    pub fn is(&self, other: &Peer) -> bool {
        self.0.same_channel(&other.0)
    }
}

pub trait Service: Send + Sync + 'static {
    const NAME: &str;
    /// What is known about a connection.
    type State: Default + Send;
    /// Messages of one connection are handled one after the other.
    fn handle(self: &Arc<Self>, state: &mut Self::State, peer: &Peer, message: &Value) -> impl Future<Output = Result> + Send;
}

pub async fn bind(port: u16) -> Result<TcpListener> {
    TcpListener::bind(("0.0.0.0", port)).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::AddrInUse => format!("Port {port} is already used by another program. Close it or choose a different port.").into(),
        _ => format!("Could not open port {port}: {e}").into(),
    })
}

/// Serves worlds for as long as the program runs.
pub async fn run<S: Service>(service: Arc<S>, listener: TcpListener) {
    if let Ok(address) = listener.local_addr() {
        println!("The {} server listens on port {}", S::NAME, address.port());
    }
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let service = service.clone();
                tokio::spawn(async move {
                    // Connections come and go; what matters was said when it happened.
                    let _ = serve(service, stream).await;
                });
            }
            Err(e) => {
                complain(S::NAME, &e);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

pub fn complain(name: &str, why: &dyn Display) {
    eprintln!("The {name} server: {why}");
}

/// Pages in a browser have no business here, but could reach this port of the computer that they are read on.
#[allow(clippy::result_large_err)]
fn no_browsers(request: &Request, response: Response) -> std::result::Result<Response, ErrorResponse> {
    if !request.headers().contains_key(ORIGIN) {
        return Ok(response);
    }
    let mut refusal = ErrorResponse::new(None);
    *refusal.status_mut() = StatusCode::FORBIDDEN;
    Err(refusal)
}

async fn serve<S: Service>(service: Arc<S>, stream: TcpStream) -> Result {
    stream.set_nodelay(true)?;
    let (mut sink, mut stream) = tokio_tungstenite::accept_hdr_async(stream, no_browsers).await?.split();
    let (sender, mut messages) = mpsc::unbounded_channel();
    let peer = Peer(sender);
    let mut state = S::State::default();
    // A handler may wait for the database while others want to tell this world something.
    let writer = async {
        while let Some(Some(message)) = messages.recv().await {
            sink.send(Message::text(message.to_string())).await?;
        }
        sink.close().await?;
        Ok::<_, crate::Error>(())
    };
    let reader = async {
        while let Some(message) = stream.next().await {
            let text = match message? {
                Message::Text(text) => text,
                Message::Close(_) => break,
                _ => continue,
            };
            let done = match serde_json::from_str::<Value>(&text) {
                Ok(message) => service.handle(&mut state, &peer, &message).await.map_err(|e| format!("could not handle message {}: {e}", message["type"])),
                Err(e) => Err(format!("got no JSON: {e}")),
            };
            if let Err(e) = done {
                complain(S::NAME, &e);
            }
        }
        Ok(())
    };
    tokio::select! {
        done = writer => done,
        done = reader => done,
    }
}

/// What a message has to say.
pub trait Fields {
    fn int(&self, key: &str) -> Result<i64>;
    fn text(&self, key: &str) -> Result<&str>;
    /// A hash of a name. JavaScript cannot write numbers this large, so they come as text.
    fn name(&self, key: &str) -> Result<i64>;
}

impl Fields for Value {
    fn int(&self, key: &str) -> Result<i64> {
        self[key].as_i64().or_else(|| self[key].as_f64().map(|v| v as i64)).ok_or_else(|| format!("{key} is missing").into())
    }
    fn text(&self, key: &str) -> Result<&str> {
        self[key].as_str().ok_or_else(|| format!("{key} is missing").into())
    }
    fn name(&self, key: &str) -> Result<i64> {
        self[key].as_str().and_then(|v| v.parse().ok()).ok_or_else(|| format!("{key} is missing").into())
    }
}
