//! Scoped diagnostic runners. Only the partition Arc enters another thread.
//! Each worker creates, runs and drops its own VP and instruction emulator.
use super::*;
use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    thread::{self, ScopedJoinHandle},
    time::{Duration, Instant},
};

const RETRY: Duration = Duration::from_millis(10);
const STARTUP: Duration = Duration::from_secs(5);

struct Run {
    write: Vec<RegisterAssignment>,
    read: Vec<RegisterName>,
}

type Reply = Result<(ExitReason, Vec<RegisterValue>)>;

/// One indexed worker, parked between commands. The coordinator owns both
/// endpoints and never has more than one outstanding command per worker.
pub struct VpWorker<'scope> {
    index: u32,
    send: Option<SyncSender<Run>>,
    receive: Receiver<Reply>,
    cancel: Box<dyn RunHandle>,
    join: Option<ScopedJoinHandle<'scope, ()>>,
    pending: bool,
}

fn stopped(index: u32) -> Error {
    Error::InvalidState(format!("VP {index} worker disconnected"))
}

impl VpWorker<'_> {
    /// WHPX processor index, independent of guest CPUID topology.
    pub fn index(&self) -> u32 {
        self.index
    }

    #[cfg(test)]
    pub(super) fn pending(&self) -> bool {
        self.pending
    }

    /// Queue one register update and run. Read the requested registers on
    /// the owning thread immediately after exit, before accepting another run.
    pub fn start(&mut self, write: Vec<RegisterAssignment>, read: Vec<RegisterName>) -> Result<()> {
        if self.pending {
            return Err(Error::InvalidState(format!(
                "VP {} already running",
                self.index
            )));
        }
        self.send
            .as_ref()
            .ok_or_else(|| stopped(self.index))?
            .send(Run { write, read })
            .map_err(|_| stopped(self.index))?;
        self.pending = true;
        Ok(())
    }

    /// Await one exit with a common absolute deadline. A timeout retains the
    /// outstanding command, so it can still be cancelled or collected.
    pub fn wait(&mut self, deadline: Instant) -> Reply {
        self.collect(deadline, false)
    }

    /// Kick this VP only. Retry missed pre-entry kicks until exit or deadline.
    /// A natural exit racing the kick is returned unchanged.
    pub fn cancel_and_wait(&mut self, deadline: Instant) -> Reply {
        self.collect(deadline, true)
    }

    fn collect(&mut self, deadline: Instant, kick: bool) -> Reply {
        if !self.pending {
            return Err(Error::InvalidState(format!("VP {} is parked", self.index)));
        }
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if kick {
                self.cancel.cancel()?;
            }
            match self
                .receive
                .recv_timeout(if kick { left.min(RETRY) } else { left })
            {
                Ok(reply) => {
                    self.pending = false;
                    return reply;
                }
                Err(RecvTimeoutError::Disconnected) => return Err(stopped(self.index)),
                Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                    return Err(Error::InvalidState(format!(
                        "VP {} exit deadline expired",
                        self.index
                    )));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

impl Drop for VpWorker<'_> {
    fn drop(&mut self) {
        // Disconnect first. Even a queued command has room for its one reply.
        // A deadline can fail an operation, never authorize detaching live RAM.
        self.send.take();
        if self.pending {
            loop {
                let _ = self.cancel.cancel();
                if !matches!(
                    self.receive.recv_timeout(RETRY),
                    Err(RecvTimeoutError::Timeout)
                ) {
                    break;
                }
            }
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl WhpxVm {
    /// Run a diagnostic session with one scoped worker per configured VP.
    ///
    /// The exclusive borrow prevents all host access to RAM and mapping
    /// changes until every worker has joined, including errors and unwinding.
    /// No external aperture, device callbacks or other VP handles may coexist.
    /// The initializer runs on the coordinator. All workers must acknowledge
    /// creation and initial register setup before the body can start any VP.
    pub fn with_vcpu_workers<T>(
        &mut self,
        initial: impl FnMut(u32) -> Vec<RegisterAssignment>,
        body: impl FnOnce(&mut [VpWorker<'_>]) -> Result<T>,
    ) -> Result<T> {
        self.with_partition_workers(initial, |_, workers| body(workers))
    }

    pub(super) fn with_partition_workers<T>(
        &mut self,
        mut initial: impl FnMut(u32) -> Vec<RegisterAssignment>,
        body: impl FnOnce(&WhpxPartition, &mut [VpWorker<'_>]) -> Result<T>,
    ) -> Result<T> {
        let partition = self.partition()?;
        if self.aperture_issued.get() || Arc::strong_count(partition) != 1 {
            return Err(Error::ResourceBusy {
                resource: "WHPX diagnostic partition",
                details: "requires exclusive ownership and no external aperture".into(),
            });
        }
        thread::scope(|scope| {
            let mut workers = Vec::with_capacity(self.count as usize);
            for index in 0..self.count {
                let registers = initial(index);
                let partition = Arc::clone(partition);
                let (send, commands) = mpsc::sync_channel::<Run>(1);
                let (reply, receive) = mpsc::sync_channel(1);
                let (ready, startup) = mpsc::sync_channel(1);
                let join = thread::Builder::new()
                    .name(format!("remu-vp-{index}"))
                    .spawn_scoped(scope, move || {
                        let init = WhpxVcpu::create(partition, index).and_then(|mut vp| {
                            vp.set_registers(&registers)?;
                            Ok(vp)
                        });
                        let mut vp = match init {
                            Ok(vp) => vp,
                            Err(error) => {
                                let _ = ready.send(Err(error));
                                return;
                            }
                        };
                        if ready
                            .send(Ok(vp.run_handle().expect("WHPX cancel handle")))
                            .is_err()
                        {
                            return;
                        }
                        while let Ok(run) = commands.recv() {
                            let result = vp
                                .set_registers(&run.write)
                                .and_then(|_| vp.run())
                                .and_then(|exit| Ok((exit, vp.get_registers(&run.read)?)));
                            if reply.send(result).is_err() {
                                break;
                            }
                        }
                    })
                    .map_err(|e| Error::InvalidState(format!("spawn VP {index}: {e}")))?;
                let cancel = startup
                    .recv_timeout(STARTUP)
                    .map_err(|e| Error::InvalidState(format!("VP {index} startup: {e}")))??;
                workers.push(VpWorker {
                    index,
                    send: Some(send),
                    receive,
                    cancel,
                    join: Some(join),
                    pending: false,
                });
            }
            let result = body(partition, &mut workers);
            // Close admission and kick all outstanding calls before joining
            // any one of them. Drop also covers early return and unwinding.
            for worker in &mut workers {
                worker.send.take();
                if worker.pending {
                    let _ = worker.cancel.cancel();
                }
            }
            drop(workers);
            if partition
                .generations
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&u64::MAX)
            {
                return Err(Error::InvalidState(
                    "WHPX failed to delete a worker VP".into(),
                ));
            }
            result
        })
    }
}
