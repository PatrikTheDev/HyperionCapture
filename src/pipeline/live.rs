//! Keep MediaTek capture on its original thread while the runtime handles TCP.
//! There is one request in flight and one replaceable frame, never a FIFO.
use std::{
    io,
    sync::Arc,
    time::{Duration, Instant},
};

use hyperion_client::{FlatbufferClient, FlatbufferConfig, FlatbufferError};
use tokio::{sync::watch, task::JoinHandle, time::timeout};
use tracing::{info, warn};

use super::{Frame, RepeatedError};

struct Sample {
    frame: Frame,
    duration_ms: u32,
    captured: Instant,
}

pub(super) struct Writer {
    pending: watch::Sender<Option<Arc<Sample>>>,
    worker: JoinHandle<()>,
}

impl Writer {
    pub(super) fn start(config: FlatbufferConfig) -> Result<Self, FlatbufferError> {
        let client = FlatbufferClient::new(config.clone())?;
        let (pending, receiver) = watch::channel(None);
        let worker = tokio::spawn(stream(receiver, config, client));
        Ok(Self { pending, worker })
    }

    pub(super) fn submit(&self, frame: Frame, duration_ms: u32) -> io::Result<()> {
        self.pending
            .send(Some(Arc::new(Sample {
                frame,
                duration_ms,
                captured: Instant::now(),
            })))
            .map_err(|_| io::Error::other("lighting writer exited"))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Never let a stalled network read delay releasing the HAL on SIGTERM.
        self.worker.abort();
    }
}

async fn stream(
    mut receiver: watch::Receiver<Option<Arc<Sample>>>,
    config: FlatbufferConfig,
    mut client: FlatbufferClient,
) {
    let mut failure = RepeatedError::default();
    while receiver.changed().await.is_ok() {
        // Drop the watch lock before awaiting I/O. Only the Arc is cloned.
        let Some(sample) = receiver.borrow_and_update().clone() else {
            continue;
        };
        if sample.captured.elapsed() > Duration::from_millis(250) {
            continue;
        }
        let frame = &sample.frame;
        let send = client.send_rgb8(
            frame.width(),
            frame.height(),
            frame.pixels(),
            sample.duration_ms,
        );
        let error = match timeout(Duration::from_secs(2), send).await {
            Ok(Ok(())) => {
                if failure.cleared() {
                    info!("publishing to Hyperion again");
                }
                continue;
            }
            Ok(Err(error)) => error.to_string(),
            Err(_) => {
                // A cancelled exchange may have read a partial reply. Never reuse it.
                let Ok(fresh) = FlatbufferClient::new(config.clone()) else {
                    return;
                };
                client = fresh;
                "Hyperion response timed out".to_owned()
            }
        };
        if failure.is_new(&error) {
            warn!(%error, "failed to publish frame");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    // Length-prefixed FlatBuffers Reply with registered priority 150.
    const ACK: &[u8] = &[
        0, 0, 0, 24, 16, 0, 0, 0, 0, 0, 10, 0, 8, 0, 0, 0, 0, 0, 4, 0, 10, 0, 0, 0, 150, 0, 0, 0,
    ];

    async fn request(socket: &mut TcpStream) -> io::Result<Vec<u8>> {
        let size = socket.read_u32().await? as usize;
        assert!(size < 1024);
        let mut bytes = vec![0; size];
        socket.read_exact(&mut bytes).await?;
        Ok(bytes)
    }

    fn sample(value: u8) -> Frame {
        Frame::new(2, 1, vec![value; 6]).unwrap_or_else(|| panic!("bad test frame"))
    }

    #[tokio::test]
    async fn slow_ack_keeps_only_latest_and_drop_closes_socket()
    -> Result<(), Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut config = FlatbufferConfig::new("127.0.0.1");
        config.port = listener.local_addr()?.port();
        let writer = Writer::start(config)?;
        timeout(Duration::from_secs(3), async {
            writer.submit(sample(41), 2000)?;
            let (mut socket, _) = listener.accept().await?;
            request(&mut socket).await?;
            socket.write_all(ACK).await?;
            assert!(request(&mut socket).await?.windows(6).any(|b| b == [41; 6]));
            // The first frame still has no response.
            writer.submit(sample(42), 2000)?;
            writer.submit(sample(43), 2000)?;
            socket.write_all(ACK).await?;
            assert!(request(&mut socket).await?.windows(6).any(|b| b == [43; 6]));
            drop(writer);
            assert_eq!(socket.read(&mut [0; 1]).await?, 0);
            Ok::<_, io::Error>(())
        })
        .await??;
        Ok(())
    }
    #[tokio::test]
    async fn stalled_reply_gets_a_new_connection() -> Result<(), Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut config = FlatbufferConfig::new("127.0.0.1");
        config.port = listener.local_addr()?.port();
        let writer = Writer::start(config)?;
        timeout(Duration::from_secs(6), async {
            writer.submit(sample(41), 2000)?;
            let (mut first, _) = listener.accept().await?;
            request(&mut first).await?;
            first.write_all(ACK).await?;
            request(&mut first).await?;
            // A partial reply must never be interpreted as the next frame's ACK.
            first.write_all(&ACK[..2]).await?;
            writer.submit(sample(42), 2000)?;
            assert_eq!(first.read(&mut [0; 1]).await?, 0);
            let (mut second, _) = loop {
                writer.submit(sample(43), 2000)?;
                if let Ok(connection) = timeout(Duration::from_millis(100), listener.accept()).await
                {
                    break connection?;
                }
            };
            request(&mut second).await?;
            second.write_all(ACK).await?;
            assert!(request(&mut second).await?.windows(6).any(|b| b == [43; 6]));
            Ok::<_, io::Error>(())
        })
        .await??;
        Ok(())
    }
}
