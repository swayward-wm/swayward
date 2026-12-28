//! `ipc-kill-timeout-ms`: disconnect an IPC client that stops reading.
//!
//! This is i3's `ipc_kill_timeout` (`i3/src/ipc.c:33-88`), with one
//! difference: sway has no such timeout and only bounds the write buffer
//! (`sway/sway/ipc-server.c:946-955`), so it stays off unless configured.

use std::cell::Cell;
use std::future::poll_fn;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::RegistrationToken;
use swayward_config::Config;

use super::*;

/// Times how long one client's socket has accepted no bytes.
///
/// The timer starts when a write would block and is cancelled as soon as the
/// socket takes any bytes, so a slow reader that makes progress survives.
pub(super) struct StallTimer {
    event_loop: LoopHandle<'static, State>,
    config: Rc<RefCell<Config>>,
    armed: Option<Armed>,
}

struct Armed {
    deadline: Instant,
    token: Option<RegistrationToken>,
    waker: Rc<Cell<Option<Waker>>>,
}

impl StallTimer {
    pub(super) fn new(event_loop: LoopHandle<'static, State>, config: Rc<RefCell<Config>>) -> Self {
        Self {
            event_loop,
            config,
            armed: None,
        }
    }

    /// Write some of `bytes`, failing with [`io::ErrorKind::TimedOut`] once
    /// the socket has accepted nothing for the configured timeout.
    ///
    /// Dropping the returned future does not reset the timer.
    pub(super) async fn write(
        &mut self,
        write: &mut (impl AsyncWrite + Unpin),
        bytes: &[u8],
    ) -> io::Result<usize> {
        poll_fn(|cx| match Pin::new(&mut *write).poll_write(cx, bytes) {
            Poll::Ready(result) => {
                self.disarm();
                Poll::Ready(result)
            }
            Poll::Pending if self.poll_expired(cx) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "IPC client stopped reading, disconnecting client",
            ))),
            Poll::Pending => Poll::Pending,
        })
        .await
    }

    /// Write all of `bytes`, applying the timeout to each stall.
    pub(super) async fn write_all(
        &mut self,
        write: &mut (impl AsyncWrite + Unpin),
        mut bytes: &[u8],
    ) -> io::Result<()> {
        while !bytes.is_empty() {
            let written = self.write(write, bytes).await?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            bytes = &bytes[written..];
        }
        Ok(())
    }

    fn poll_expired(&mut self, cx: &mut Context<'_>) -> bool {
        if self.armed.is_none() {
            // Read here, so a reload applies from the next stall, as in i3.
            let Some(timeout_ms) = self.config.borrow().ipc_kill_timeout_ms else {
                return false;
            };
            self.armed = Some(self.arm(Duration::from_millis(timeout_ms.into())));
        }
        let Some(armed) = &self.armed else {
            return false;
        };
        armed.waker.set(Some(cx.waker().clone()));
        Instant::now() >= armed.deadline
    }

    fn arm(&self, timeout: Duration) -> Armed {
        let deadline = Instant::now() + timeout;
        let waker = Rc::new(Cell::new(None::<Waker>));
        let timer_waker = waker.clone();
        let token = self
            .event_loop
            .insert_source(Timer::from_deadline(deadline), move |_, _, _| {
                if let Some(waker) = timer_waker.take() {
                    waker.wake();
                }
                TimeoutAction::Drop
            })
            .map_err(|err| warn!("error arming IPC client timeout: {err:?}"))
            .ok();
        Armed {
            deadline,
            token,
            waker,
        }
    }

    fn disarm(&mut self) {
        if let Some(token) = self.armed.take().and_then(|armed| armed.token) {
            self.event_loop.remove(token);
        }
    }
}

impl Drop for StallTimer {
    fn drop(&mut self) {
        self.disarm();
    }
}
