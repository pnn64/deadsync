use super::fixture::{self, Device};
pub struct Probe {
    mapped: GamepadState,
    raw: RawState,
    controller: RawGameController,
    handler: Handler,
    removed: Handler,
    rx: mpsc::Receiver<Msg>,
    host: BackendHost,
}
impl Probe {
    pub fn new(pad: &Device, raw: &Device, b: usize, s: usize, a: usize) -> Self {
        let (tx, rx) = mpsc::channel();
        let [handler, removed] = handlers(tx);
        Self {
            mapped: GamepadState {
                pad: unsafe { WgiGamepad::from_raw(pad.owned()) },
                buttons_prev: Default::default(),
                axes_prev: [0; 6],
                dir: [false; 4],
                clock: ReadingClock::default(),
            },
            raw: RawState {
                buttons_prev: vec![false; b],
                buttons_now: vec![false; b],
                switches: vec![Default::default(); s],
                axes: vec![0.0; a],
                axes_prev: vec![0; a],
                dir: [false; 4],
                clock: ReadingClock::default(),
            },
            controller: unsafe { RawGameController::from_raw(raw.owned()) },
            handler,
            removed,
            rx,
            host: BackendHost::new(
                |_, _| 0,
                |_, _| false,
                || 9000000000,
                |v| v.checked_mul(100),
                super::InputThreadPolicy::none,
            ),
        }
    }
    #[inline(never)]
    pub fn mapped(&mut self, mut emit: impl FnMut(PadEvent)) {
        pump_gamepad(&mut emit, PadId(3), [9; 16], &mut self.mapped, self.host)
    }
    #[inline(never)]
    pub fn raw(&mut self, mut emit: impl FnMut(PadEvent)) {
        pump_raw(
            &mut emit,
            PadId(3),
            [9; 16],
            &self.controller,
            &mut self.raw,
            self.host,
        )
    }
    #[inline(never)]
    pub fn uuid(&self) -> Option<[u8; 16]> {
        uuid_from_non_roamable_id(&self.controller)
    }
    #[inline(never)]
    pub fn notify(&self) {
        unsafe { fixture::invoke(self.handler.as_raw(), self.controller.as_raw()) }
        match self.rx.try_recv().unwrap() {
            Msg::Added(c) => assert_eq!(c.as_raw(), self.controller.as_raw()),
            _ => unreachable!(),
        }
    }

    pub fn notify_removed(&self) {
        unsafe { fixture::invoke(self.removed.as_raw(), self.controller.as_raw()) }
        match self.rx.try_recv().unwrap() {
            Msg::Removed(c) => assert_eq!(c.as_raw(), self.controller.as_raw()),
            _ => unreachable!(),
        }
    }
}

pub fn setup() {
    let (tx, rx) = mpsc::channel();
    drop(std::hint::black_box((handlers(tx), rx)));
}
