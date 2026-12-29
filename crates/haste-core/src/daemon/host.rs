//! Local Windows IPC. The endpoint is versioned and authenticated in `pipe`.
//! Nothing queued for one connection may be sent on the next one.
mod client;
mod server;
#[cfg(test)]
mod tests;

use super::{feed, pipe, Change, Message, Owner, Ticket, OWNER};
use crate::error::{Error, Result};
use crate::remote::{Control, Status};
use futures_util::{SinkExt, StreamExt};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::timeout;
use tokio_util::codec::{Framed, LengthDelimitedCodec};

pub(super) use client::Client;
pub use client::{attach, Controls};
pub(super) use server::{project, stop_task};
pub use server::{run, shutdown};

const LIMIT: Duration = Duration::from_secs(5);
const OFFLINE: &str = "Haste lost contact with the background host. Reconnecting…";
const UNKNOWN: &str = "unknown: Check the task on your PC before sending again.";

fn offline(_: impl std::fmt::Display) -> Error {
    Error::new(OFFLINE)
}

#[derive(Serialize, Deserialize)]
enum Hello {
    Desktop,
    Shutdown,
}

/// No titles, text, choices, approvals or access to arbitrary session commands.
#[derive(Serialize, Deserialize, PartialEq)]
pub(crate) struct Task {
    pub id: String,
    pub revision: String,
    pub waiting: bool,
    pub stopping: bool,
    pub paused: bool,
}

#[derive(Serialize, Deserialize)]
enum ToHost {
    Control(Control),
    Watch(bool),
    Tasks(Vec<Task>),
    Stopped(Result<String, String>),
    Update(String, u64, Change),
    Claim([u8; 32]),
    Dismiss(Vec<[u8; 32]>),
    Forget(Option<String>),
    Refresh,
}

// File labels are deliberately excluded by Feed's public serializer. Preserve
// them on the authenticated local channel only, never change phone or CLI JSON.
type Labels = Vec<(usize, Vec<feed::FileActivity>, bool)>;

#[derive(Serialize, Deserialize)]
enum ToDesktop {
    Status(Status),
    Activity(feed::Update, Labels),
    Stop(String, String),
    Receipt(Result<bool, String>),
}

struct Link<T>(Framed<T, LengthDelimitedCodec>);

impl<T: AsyncRead + AsyncWrite + Unpin> Link<T> {
    fn new(io: T) -> Self {
        Self(
            LengthDelimitedCodec::builder()
                .max_frame_length(2 * 1024 * 1024)
                .new_framed(io),
        )
    }

    async fn send(&mut self, value: &impl Serialize) -> Result<()> {
        let frame = serde_json::to_vec(value).map_err(offline)?;
        timeout(LIMIT, self.0.send(frame.as_slice()))
            .await
            .map_err(offline)?
            .map_err(offline)
    }

    async fn read<V: DeserializeOwned>(&mut self) -> Result<V> {
        let bytes = self
            .0
            .next()
            .await
            .ok_or_else(|| Error::new(OFFLINE))?
            .map_err(offline)?;
        serde_json::from_slice(&bytes).map_err(offline)
    }
}
