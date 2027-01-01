//! Boot uses a bulk synchronous run window. Each WHPX index is run by
//! one thread at a time. Only VP 0 runs inline before AP startup.
//! The !Send controller owns all VP lifetimes, emulators
//! and register callbacks. No host RAM, device or emulator pointer crosses
//! the thread boundary. Native exits are copied only after WHPX returns.
use super::*;
use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    thread::{self, JoinHandle},
    time::Duration,
};

type Completion = (usize, Result<WHV_RUN_VP_EXIT_CONTEXT>);

struct Broadcast(Vec<Box<dyn RunHandle>>);
impl RunHandle for Broadcast {
    fn cancel(&self) -> Result<()> {
        let mut result = Ok(());
        for h in &self.0 {
            if let Err(e) = h.cancel() {
                result = Err(e);
            }
        }
        result
    }
}

pub(super) struct Group {
    vps: Vec<WhpxVcpu>,
    commands: Vec<SyncSender<()>>,
    joins: Vec<JoinHandle<()>>,
    replies: Receiver<Completion>,
    pending: u32,
    worker_cancels: u64,
    cancel_requests: u64,
    cancel_retries: u64,
    quiesce_calls: u64,
    quiesce_nanos: u64,
    natural_peer_exits: u64,
    selective_dispatches: u64,
    measure_quiesce: bool,
    exits: VecDeque<(usize, Result<ExitReason>)>,
    current: usize,
    bsp_only: bool,
    quiesce_failed: bool,
    kicks: Vec<Box<dyn RunHandle>>,
}

impl Group {
    pub(super) fn create(vm: &WhpxVm) -> Result<Box<dyn VirtualCpu>> {
        let p = vm.partition()?;
        let expected_refs = 1 + p.aperture_handles.load(Ordering::Acquire);
        if !p.local_apic || Arc::strong_count(p) != expected_refs {
            return Err(Error::invalid_config(
                "SMP boot needs an exclusive xAPIC partition (plus tracked GPU apertures only)",
            ));
        }
        let n = vm.count as usize;
        let (tx, rx) = mpsc::sync_channel(n);
        let mut group = Self {
            vps: Vec::with_capacity(n),
            commands: vec![],
            joins: vec![],
            replies: rx,
            pending: 0,
            worker_cancels: 0,
            cancel_requests: 0,
            cancel_retries: 0,
            quiesce_calls: 0,
            quiesce_nanos: 0,
            natural_peer_exits: 0,
            selective_dispatches: 0,
            measure_quiesce: std::env::var_os("REMU_TIMER_TRACE").is_some(),
            exits: VecDeque::with_capacity(n),
            current: 0,
            bsp_only: true,
            quiesce_failed: false,
            kicks: vec![],
        };
        for i in 0..n {
            let mut vp = WhpxVcpu::create(p.clone(), i as u32)?;
            let state = vp.get_registers(&[
                RegisterName::ApicId,
                RegisterName::ApicBase,
                RegisterName::InternalActivity,
            ])?;
            if state[0] != RegisterValue::Scalar64(i as u64)
                || !matches!(state[1],RegisterValue::Scalar64(base) if (base & 0x100 !=0)==(i==0))
                || !matches!(state[2],RegisterValue::Scalar64(bits) if (bits & 1 !=0)==(i!=0))
            {
                return Err(Error::InvalidState(format!(
                    "unexpected initial VP {i} state: {state:?}"
                )));
            }
            group
                .kicks
                .push(vp.run_handle().expect("WHPX cancellation"));
            group.vps.push(vp);
            let partition = p.clone();
            let reply = tx.clone();
            let (send, recv) = mpsc::sync_channel(1);
            let join = thread::Builder::new()
                .name(format!("remu-run-{i}"))
                .spawn(move || {
                    while let Ok(()) = recv.recv() {
                        let result = std::panic::catch_unwind(|| run_index(&partition, i as u32))
                            .unwrap_or_else(|_| {
                                Err(Error::InvalidState(format!("VP {i} runner panicked")))
                            });
                        if reply.send((i, result)).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|e| Error::InvalidState(format!("spawn VP {i}: {e}")))?;
            group.commands.push(send);
            group.joins.push(join);
        }
        Ok(Box::new(group))
    }

    fn kick_pending(&mut self, retry: bool) {
        for (i, kick) in self.kicks.iter().enumerate() {
            if self.pending & (1 << i) != 0 {
                self.cancel_requests = self.cancel_requests.saturating_add(1);
                if retry {
                    self.cancel_retries = self.cancel_retries.saturating_add(1);
                }
                let _ = kick.cancel();
            }
        }
    }

    fn accept(&mut self, (i, result): Completion, from_quiesce: bool) {
        self.pending &= !(1 << i);
        let exit = result.and_then(|ctx| self.vps[i].decode_exit(ctx));
        // A peer's natural exit may race cancellation. Preserve it exactly
        // once, including its instruction emulator context, until serviced.
        if matches!(exit, Ok(ExitReason::Canceled)) {
            self.worker_cancels += 1;
        } else {
            if from_quiesce {
                self.natural_peer_exits = self.natural_peer_exits.saturating_add(1);
            }
            self.exits.push_back((i, exit));
        }
    }

    fn quiesce(&mut self) {
        let _ = self.try_quiesce_with_deadline(Duration::from_secs(2));
    }

    fn try_quiesce_with_deadline(&mut self, timeout: Duration) -> Result<()> {
        if self.quiesce_failed {
            return Err(Error::InvalidState(
                "SMP group already failed quiescence".into(),
            ));
        }
        if self.pending == 0 {
            return Ok(());
        }
        let start = self.measure_quiesce.then(std::time::Instant::now);
        let deadline = std::time::Instant::now() + timeout;
        self.quiesce_calls = self.quiesce_calls.saturating_add(1);
        self.kick_pending(false);
        while self.pending != 0 {
            match self.replies.recv_timeout(Duration::from_millis(10)) {
                Ok(reply) => self.accept(reply, true),
                Err(RecvTimeoutError::Timeout) => {
                    if std::time::Instant::now() >= deadline {
                        self.quiesce_failed = true;
                        return Err(Error::InvalidState(format!(
                            "SMP quiescence deadline exceeded with pending mask {:#x}",
                            self.pending
                        )));
                    }
                    self.kick_pending(true);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.quiesce_failed = true;
                    return Err(Error::InvalidState(format!(
                        "SMP worker channel disconnected during quiescence (pending mask {:#x})",
                        self.pending
                    )));
                }
            }
        }
        if let Some(t0) = start {
            self.quiesce_nanos = self
                .quiesce_nanos
                .saturating_add(u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX));
        }
        Ok(())
    }
}

impl VirtualCpu for Group {
    fn worker_cancellations(&self) -> u64 {
        self.worker_cancels
    }
    fn smp_stats(&self) -> String {
        format!(
            "smp quiesce_calls={} quiesce_ms={:.1} cancel_reqs={} cancel_retries={} worker_canceled={} peer_natural={} selective={}",
            self.quiesce_calls,
            self.quiesce_nanos as f64 / 1_000_000.0,
            self.cancel_requests,
            self.cancel_retries,
            self.worker_cancels,
            self.natural_peer_exits,
            self.selective_dispatches
        )
    }
    fn run_selective(&mut self) -> Result<Option<ExitReason>> {
        if self.quiesce_failed {
            return Err(Error::InvalidState(
                "SMP group cannot run after failed quiescence".into(),
            ));
        }
        if self.bsp_only {
            for ap in &mut self.vps[1..] {
                if matches!(ap.get_registers(&[RegisterName::InternalActivity])?[0], RegisterValue::Scalar64(bits) if bits & 1 == 0)
                {
                    self.bsp_only = false;
                    break;
                }
            }
            if self.bsp_only {
                return Ok(None);
            }
        }
        if let Some((i, exit)) = self.exits.pop_front() {
            self.current = i;
            return Ok(Some(exit?));
        }
        for i in 0..self.commands.len() {
            if self.pending & (1 << i) == 0 {
                if self.commands[i].send(()).is_err() {
                    self.try_quiesce()?;
                    return Err(Error::InvalidState(format!("VP {i} stopped")));
                }
                self.pending |= 1 << i;
                self.selective_dispatches = self.selective_dispatches.saturating_add(1);
            }
        }
        let reply = self
            .replies
            .recv()
            .map_err(|_| Error::InvalidState("VP group stopped".into()))?;
        self.accept(reply, false);
        if let Some((i, exit)) = self.exits.pop_front() {
            self.current = i;
            Ok(Some(exit?))
        } else {
            // Watchdog or shutdown cancellation: restore full quiescence.
            self.try_quiesce()?;
            Ok(Some(ExitReason::Canceled))
        }
    }
    fn quiesce(&mut self) {
        Group::quiesce(self);
    }
    fn try_quiesce(&mut self) -> Result<()> {
        self.try_quiesce_with_deadline(Duration::from_secs(2))
    }
    fn index(&self) -> u32 {
        self.current as u32
    }
    fn get_registers(&mut self, names: &[RegisterName]) -> Result<Vec<RegisterValue>> {
        self.vps[self.current].get_registers(names)
    }
    fn set_registers(&mut self, values: &[RegisterAssignment]) -> Result<()> {
        self.vps[self.current].set_registers(values)
    }
    fn run_handle(&self) -> Option<Box<dyn RunHandle>> {
        Some(Box::new(Broadcast(
            self.vps.iter().filter_map(VirtualCpu::run_handle).collect(),
        )))
    }
    fn request_interrupt(&mut self, request: InterruptRequest) -> Result<()> {
        self.vps[self.current].request_interrupt(request)
    }
    fn is_vector_busy(&mut self, apic_id: u32, vector: u8) -> Result<bool> {
        self.vps
            .get_mut(apic_id as usize)
            .ok_or_else(|| Error::invalid_config("unknown LAPIC index"))
            .and_then(|vp| apic_vector_busy(vp, vector))
    }
    fn emulate_mmio(&mut self, d: &mut dyn MmioDispatcher, m: &dyn GuestMemoryIo) -> Result<bool> {
        self.vps[self.current].emulate_mmio(d, m)
    }
    fn run(&mut self) -> Result<ExitReason> {
        if self.quiesce_failed {
            return Err(Error::InvalidState(
                "SMP group cannot run after failed quiescence".into(),
            ));
        }
        // Before the first SIPI the APs cannot run instructions. Avoid
        // scheduling and cancelling them on each early PIT calibration IN.
        // Never clear startup suspension here. The watchdog bounds the
        // interval before inspecting native activity again after an ICR.
        if self.bsp_only {
            for ap in &mut self.vps[1..] {
                if matches!(ap.get_registers(&[RegisterName::InternalActivity])?[0], RegisterValue::Scalar64(bits) if bits & 1 == 0)
                {
                    self.bsp_only = false;
                    break;
                }
            }
            if self.bsp_only {
                return self.vps[0].run();
            }
        }
        if self.exits.is_empty() {
            for i in 0..self.commands.len() {
                if self.commands[i].send(()).is_err() {
                    self.try_quiesce()?;
                    return Err(Error::InvalidState(format!("VP {i} stopped")));
                }
                self.pending |= 1 << i;
            }
            // Watchdog and shutdown kicks use the broadcast handle. No
            // controller lock is held across this event-driven wait.
            let first = self
                .replies
                .recv()
                .map_err(|_| Error::InvalidState("VP group stopped".into()))?;
            self.accept(first, false);
            self.try_quiesce()?;
        }
        if let Some((i, exit)) = self.exits.pop_front() {
            self.current = i;
            exit
        } else {
            Ok(ExitReason::Canceled)
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.commands.clear();
        // Even after a failed barrier, keep kicking outstanding calls
        // until the worker releases the partition or disconnects.
        while self.pending != 0 {
            self.kick_pending(true);
            match self.replies.recv_timeout(Duration::from_millis(10)) {
                Ok(reply) => self.accept(reply, true),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        for join in self.joins.drain(..) {
            let _ = join.join();
        }
        // Only after join may the VP owners (and thus the partition) drop.
    }
}
