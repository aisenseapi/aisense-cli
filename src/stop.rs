//! The user's wish to stop: Ctrl+C, and what a terminal that is closed, a service manager or a shutdown sends.
//! One listener is made before anything is asked of the service and is kept for the whole run. So a press that
//! comes while the program is busy with something else is not lost, and none ends it with a key file left behind.
use tokio::sync::watch;

#[derive(Clone)]
pub struct Stop(watch::Receiver<bool>);

impl Stop {
    /// Listen from now on. The first wish is told to everyone who waits in `asked`. A second one ends the program
    /// at once, for someone who will not wait for a service that does not answer.
    pub fn listen() -> Result<Self, String> {
        let mut wishes = Wishes::new().map_err(|_| "Ctrl+C could not be listened for, so no tunnel was started.".to_string())?;
        let (told, seen) = watch::channel(false);
        tokio::spawn(async move {
            wishes.next().await;
            let _ = told.send(true);
            wishes.next().await;
            std::process::exit(130);
        });
        Ok(Self(seen))
    }

    /// Ends when the user has asked the program to stop, at once if it was asked before.
    pub async fn asked(&mut self) {
        if self.0.wait_for(|asked| *asked).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

#[cfg(windows)]
struct Wishes {
    ctrl_c: tokio::signal::windows::CtrlC,
    ctrl_break: tokio::signal::windows::CtrlBreak,
    // Windows gives a program about five seconds after these two.
    close: tokio::signal::windows::CtrlClose,
    shutdown: tokio::signal::windows::CtrlShutdown,
}

#[cfg(windows)]
impl Wishes {
    fn new() -> std::io::Result<Self> {
        use tokio::signal::windows;
        Ok(Self { ctrl_c: windows::ctrl_c()?, ctrl_break: windows::ctrl_break()?, close: windows::ctrl_close()?, shutdown: windows::ctrl_shutdown()? })
    }

    async fn next(&mut self) {
        tokio::select! {
            _ = self.ctrl_c.recv() => {}
            _ = self.ctrl_break.recv() => {}
            _ = self.close.recv() => {}
            _ = self.shutdown.recv() => {}
        }
    }
}

/// A hangup is left alone, so a tunnel started with nohup outlives its terminal as the user meant.
#[cfg(unix)]
struct Wishes {
    interrupt: tokio::signal::unix::Signal,
    terminate: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl Wishes {
    fn new() -> std::io::Result<Self> {
        use tokio::signal::unix::{signal, SignalKind};
        Ok(Self { interrupt: signal(SignalKind::interrupt())?, terminate: signal(SignalKind::terminate())? })
    }

    async fn next(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {}
            _ = self.terminate.recv() => {}
        }
    }
}
