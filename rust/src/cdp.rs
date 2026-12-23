//! Minimal client of the Chrome DevTools Protocol

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

pub struct Event {
    pub method: String,
    pub session: String,
    pub params: Value,
}

#[derive(Clone)]
pub struct Cdp {
    outgoing: mpsc::UnboundedSender<Message>,
    pending: Pending,
    next_id: Arc<AtomicU64>,
}

impl Cdp {
    /// Returns the client and its events. There are no more events when the browser is closed
    pub async fn connect(url: &str) -> Result<(Self, mpsc::UnboundedReceiver<Event>), String> {
        let (socket, _) = connect_async(url).await.map_err(|e| format!("could not connect to Chrome: {e}"))?;
        let (mut writer, mut reader) = socket.split();
        let (outgoing, mut messages) = mpsc::unbounded_channel::<Message>();
        let (event_sender, events) = mpsc::unbounded_channel();
        let pending = Pending::default();

        tokio::spawn(async move {
            while let Some(message) = messages.recv().await {
                if writer.send(message).await.is_err() {
                    break;
                }
            }
        });

        let waiting = pending.clone();
        tokio::spawn(async move {
            while let Some(Ok(message)) = reader.next().await {
                let Message::Text(text) = message else { continue };
                let Ok(mut message) = serde_json::from_str::<Value>(&text) else { continue };
                if let Some(id) = message["id"].as_u64() {
                    let Some(sender) = waiting.lock().unwrap().remove(&id) else { continue };
                    let result = match message["error"]["message"].as_str() {
                        Some(err) => Err(err.to_string()),
                        None => Ok(message["result"].take()),
                    };
                    let _ = sender.send(result);
                } else if let Some(method) = message["method"].as_str() {
                    let event = Event {
                        method: method.into(),
                        session: message["sessionId"].as_str().unwrap_or_default().into(),
                        params: message["params"].take(),
                    };
                    let _ = event_sender.send(event);
                }
            }
            // Nobody will answer the pending calls
            waiting.lock().unwrap().clear();
        });

        Ok((Self { outgoing, pending, next_id: Arc::default() }, events))
    }

    /// Calls a method of a page, or of the browser if the session is empty
    pub async fn call(&self, session: &str, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let mut message = json!({"id": id, "method": method, "params": params});
        if !session.is_empty() {
            message["sessionId"] = session.into();
        }
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, sender);
        if self.outgoing.send(Message::text(message.to_string())).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return Err("the browser was closed".into());
        }
        receiver.await.unwrap_or_else(|_| Err("the browser was closed".into()))
    }
}
