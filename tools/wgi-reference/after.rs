type Handler = native::Handler;
fn handlers(tx: mpsc::Sender<Msg>) -> [Handler; 2] {
    Handler::pair(tx)
}
pub fn enumerate() -> Option<u32> {
    let list = native::controllers()?;
    let count = list.size()?;
    for i in 0..count {
        std::hint::black_box(list.get(i));
    }
    Some(count)
}
pub fn live() -> Vec<([u8; 16], String)> {
    let list = native::controllers().unwrap();
    (0..list.size().unwrap())
        .filter_map(|i| {
            let c = list.get(i)?;
            Some((uuid_from_non_roamable_id(&c)?, c.display_name()?))
        })
        .collect()
}

impl Probe {
    pub fn metadata(&self) -> (u16, u16, String, (usize, usize, usize)) {
        let c = &self.controller;
        (
            c.vendor().unwrap(),
            c.product().unwrap(),
            c.display_name().unwrap(),
            c.counts(),
        )
    }
}
