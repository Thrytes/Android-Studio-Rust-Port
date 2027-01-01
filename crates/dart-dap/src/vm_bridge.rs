//! Bridge binding `dart_vm::DebugHook` to `dart_dap::BreakpointController`.

use crate::controller::{
    BreakpointController, DebugSnapshot, FrameSnapshot, VariableSnapshot,
};
use dart_vm::{DebugAction as VmAction, DebugFrame, DebugHook};
use std::path::PathBuf;

/// Adapts a [`BreakpointController`] into a live [`dart_vm::DebugHook`].
/// Records every paused [`DebugSnapshot`] and optionally invokes a callback
/// (for example to emit a DAP `stopped` event over stdio).
pub struct DapVmHook<F = fn(&DebugSnapshot) -> VmAction>
where
    F: FnMut(&DebugSnapshot) -> VmAction,
{
    pub program_path: PathBuf,
    pub controller: BreakpointController,
    pub stopped_events: Vec<DebugSnapshot>,
    on_pause: Option<F>,
}

impl DapVmHook<fn(&DebugSnapshot) -> VmAction> {
    /// Non-interactive hook that records stop snapshots and resumes automatically
    /// (useful for headless trace verification and tests).
    pub fn recording(program_path: PathBuf, controller: BreakpointController) -> Self {
        Self {
            program_path,
            controller,
            stopped_events: Vec::new(),
            on_pause: None,
        }
    }
}

impl<F> DapVmHook<F>
where
    F: FnMut(&DebugSnapshot) -> VmAction,
{
    /// Interactive hook invoking `on_pause` whenever execution hits a breakpoint or step.
    pub fn with_callback(
        program_path: PathBuf,
        controller: BreakpointController,
        on_pause: F,
    ) -> Self {
        Self {
            program_path,
            controller,
            stopped_events: Vec::new(),
            on_pause: Some(on_pause),
        }
    }
}

impl<F> DebugHook for DapVmHook<F>
where
    F: FnMut(&DebugSnapshot) -> VmAction,
{
    fn on_instruction(&mut self, line: u32, _func: &str, frames: &[DebugFrame]) -> VmAction {
        if let Some(reason) = self.controller.should_pause(&self.program_path, line, frames.len()) {
            let dap_frames: Vec<FrameSnapshot> = frames
                .iter()
                .enumerate()
                .map(|(idx, f)| FrameSnapshot {
                    id: (idx as u64) + 1,
                    name: f.function.clone(),
                    source_path: Some(self.program_path.clone()),
                    line: f.line,
                    column: 1,
                    locals: f
                        .locals
                        .iter()
                        .map(|(name, val)| VariableSnapshot {
                            name: name.clone(),
                            value: val.to_dart_string(),
                            type_name: val.type_name().to_string(),
                        })
                        .collect(),
                })
                .collect();
            let snapshot = DebugSnapshot {
                reason: reason.to_string(),
                frames: dap_frames,
            };
            self.controller.last_snapshot = Some(snapshot.clone());
            self.stopped_events.push(snapshot.clone());
            if let Some(cb) = self.on_pause.as_mut() {
                return cb(&snapshot);
            }
            return VmAction::Continue;
        }
        match self.controller.action() {
            crate::controller::DebugAction::Stop => VmAction::Stop,
            _ => VmAction::Continue,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dart_vm::{compile_source, Vm};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn live_vm_hits_breakpoint_and_captures_locals() {
        let src = "\
int add(int a, int b) {
  final sum = a + b;
  return sum;
}

void main() {
  final total = add(3, 4);
  print(total);
}
";
        let program = compile_source(src).expect("should compile");
        let path = PathBuf::from("sample.dart");
        let mut ctrl = BreakpointController::new();
        ctrl.set_breakpoints(&path, &[3], &[None]);

        let events: Rc<RefCell<Vec<DebugSnapshot>>> = Rc::default();
        let events_cb = Rc::clone(&events);
        let hook = DapVmHook::with_callback(path, ctrl, move |snap| {
            events_cb.borrow_mut().push(snap.clone());
            VmAction::Continue
        });
        let mut vm = Vm::new(program);
        vm.set_debug_hook(Box::new(hook));
        vm.run().expect("should run cleanly");

        assert_eq!(vm.stdout, &["7"]);
        let recorded = events.borrow();
        assert_eq!(recorded.len(), 1, "{:?}", *recorded);
        let snap = &recorded[0];
        assert_eq!(snap.reason, "breakpoint");
        assert_eq!(snap.frames[0].name, "add");
        assert!(
            snap.frames[0]
                .locals
                .iter()
                .any(|v| v.name == "sum" && v.value == "7" && v.type_name == "int"),
            "locals: {:?}",
            snap.frames[0].locals
        );
    }
}
