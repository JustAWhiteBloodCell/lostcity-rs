//! A world's connection to one of the other servers. It comes back by itself when it was lost.

use crate::{Result, service::complain, uuid};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{sync::{mpsc, oneshot}, time::{sleep, timeout}};
use tokio_tungstenite::tungstenite::Message;

/// How long to wait for a connection, and for an answer.
const PATIENCE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(1);

#[derive(Default)]
struct State {
    /// Where to put messages while there is a connection.
    out: Option<mpsc::UnboundedSender<Value>>,
    waiting: HashMap<String, oneshot::Sender<Value>>,
}

#[derive(Clone)]
pub struct Link {
    name: &'static str,
    state: Arc<Mutex<State>>,
}

impl Link {
    /// Connects, and keeps doing so. `hello` makes what is said first each time; `heard` gets all that is no answer.
    pub fn new(
        name: &'static str,
        host: &str,
        port: u16,
        hello: impl Fn() -> Vec<Value> + Send + Sync + 'static,
        heard: impl Fn(Value) -> Result + Send + Sync + 'static,
    ) -> Self {
        let link = Link { name, state: Arc::default() };
        let (this, url) = (link.clone(), format!("ws://{host}:{port}"));
        tokio::spawn(async move {
            let mut online = None;
            loop {
                let connected = timeout(PATIENCE, tokio_tungstenite::connect_async(&url)).await;
                if let Ok(Ok((stream, _))) = connected {
                    println!("Connected to the {name} server");
                    online = Some(true);
                    let (sender, mut messages) = mpsc::unbounded_channel();
                    {
                        // Nobody else gets a word in before that.
                        let mut state = this.state();
                        hello().into_iter().for_each(|m| drop(sender.send(m)));
                        state.out = Some(sender);
                    }
                    let (mut sink, mut stream) = stream.split();
                    loop {
                        tokio::select! {
                            Some(message) = messages.recv() => {
                                if sink.send(Message::text(message.to_string())).await.is_err() {
                                    break;
                                }
                            }
                            message = stream.next() => match message {
                                Some(Ok(Message::Text(text))) => {
                                    if let Err(e) = this.hear(&text, &heard) {
                                        complain(name, &e);
                                    }
                                }
                                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                                Some(Ok(_)) => {}
                            },
                        }
                    }
                    let mut state = this.state();
                    state.out = None;
                    // Whoever waits for an answer learns that there will be none.
                    state.waiting.clear();
                }
                match online.replace(false) {
                    None => eprintln!("Could not reach the {name} server at {url}"),
                    Some(true) => eprintln!("Lost the connection to the {name} server"),
                    Some(false) => {}
                }
                sleep(RETRY).await;
            }
        });
        link
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn hear(&self, text: &str, heard: &impl Fn(Value) -> Result) -> Result {
        let message: Value = serde_json::from_str(text)?;
        match message["replyTo"].as_str() {
            Some(id) => {
                if let Some(waiting) = self.state().waiting.remove(id) {
                    let _ = waiting.send(message);
                }
                Ok(())
            }
            None => heard(message),
        }
    }

    /// Says something, if there is anybody to hear it.
    pub fn send(&self, message: Value) -> bool {
        self.state().out.as_ref().is_some_and(|out| out.send(message).is_ok())
    }
    /// Says something right away, and then waits for the answer.
    pub fn ask(&self, mut message: Value, patience: Duration) -> impl Future<Output = Result<Value>> + Send + 'static {
        let id = format!("id_{}", uuid());
        message["replyTo"] = id.as_str().into();
        let (sender, answer) = oneshot::channel();
        self.state().waiting.insert(id.clone(), sender);
        let (link, sent) = (self.clone(), self.send(message));
        async move {
            let answer = if sent { Some(timeout(patience, answer).await) } else { None };
            link.state().waiting.remove(&id);
            match answer {
                Some(Ok(Ok(answer))) => Ok(answer),
                Some(Ok(Err(_))) => Err(format!("the connection to the {} server was lost", link.name).into()),
                Some(Err(_)) => Err(format!("the {} server does not answer", link.name).into()),
                None => Err(format!("there is no connection to the {} server", link.name).into()),
            }
        }
    }
}
