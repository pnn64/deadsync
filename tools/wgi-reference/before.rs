use windows::core::Interface;
type Handler = EventHandler<RawGameController>;
fn handlers(tx: mpsc::Sender<Msg>) -> [Handler; 2] {
    let added = tx.clone();
    [
        EventHandler::<RawGameController>::new(move |_, c| {
            if let Some(c) = c.as_ref() {
                let _ = added.send(Msg::Added(c.clone()));
            }
            Ok(())
        }),
        EventHandler::<RawGameController>::new(move |_, c| {
            if let Some(c) = c.as_ref() {
                let _ = tx.send(Msg::Removed(c.clone()));
            }
            Ok(())
        }),
    ]
}
pub fn enumerate() -> Option<u32> {
    let list = RawGameController::RawGameControllers().ok()?;
    let count = list.Size().ok()?;
    for i in 0..count {
        std::hint::black_box(list.GetAt(i).ok());
    }
    Some(count)
}
pub fn live() -> Vec<([u8; 16], String)> {
    let list = RawGameController::RawGameControllers().unwrap();
    (0..list.Size().unwrap())
        .filter_map(|i| {
            let c = list.GetAt(i).ok()?;
            Some((
                uuid_from_non_roamable_id(&c)?,
                c.DisplayName().ok()?.to_string_lossy(),
            ))
        })
        .collect()
}

impl Probe {
    pub fn metadata(&self) -> (u16, u16, String, (usize, usize, usize)) {
        let c = &self.controller;
        (
            c.HardwareVendorId().unwrap(),
            c.HardwareProductId().unwrap(),
            c.DisplayName().unwrap().to_string_lossy(),
            (
                c.AxisCount().unwrap() as usize,
                c.ButtonCount().unwrap() as usize,
                c.SwitchCount().unwrap() as usize,
            ),
        )
    }
}
