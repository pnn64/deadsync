//! CoreBluetooth on a private serial dispatch queue. The delegate retains
//! no monitor pointer. Removing its registry entry makes late calls harmless.
use super::*;
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::null_mut;
use std::sync::OnceLock;

type Id = *mut c_void;
#[link(name = "CoreBluetooth", kind = "framework")]
unsafe extern "C" {
    static CBAdvertisementDataLocalNameKey: Id;
    static CBAdvertisementDataServiceUUIDsKey: Id;
    static CBCentralManagerScanOptionAllowDuplicatesKey: Id;
}
#[link(name = "Foundation", kind = "framework")]
#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn objc_allocateClassPair(parent: Id, name: *const c_char, extra: usize) -> Id;
    fn objc_registerClassPair(class: Id);
    fn class_addMethod(class: Id, selector: Id, imp: *const (), types: *const c_char) -> bool;
    fn sel_registerName(name: *const c_char) -> Id;
    fn objc_msgSend();
    fn objc_retain(object: Id) -> Id;
    fn objc_release(object: Id);
    fn objc_autoreleasePoolPush() -> Id;
    fn objc_autoreleasePoolPop(pool: Id);
    fn dispatch_queue_create(label: *const c_char, attr: Id) -> Id;
    fn dispatch_release(queue: Id);
}
macro_rules! msg {
    ($obj:expr,$name:expr $(,$arg:expr => $ty:ty)*;$out:ty)=>{{
        let f:unsafe extern "C" fn(Id,Id,$($ty),*)->$out=std::mem::transmute(objc_msgSend as *const ());
        f($obj,sel_registerName($name.as_ptr()),$($arg),*)
    }};
}
struct Pool(Id);
impl Pool {
    fn new() -> Self {
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}
struct Owned(Id);
// SAFETY: only retained CoreBluetooth references shared under the state mutex
// are transferred between the monitor and serial delegate queue.
unsafe impl Send for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { objc_release(self.0) }
    }
}

unsafe fn uuid(id: crate::Uuid) -> Id {
    let n = id.as_u128();
    let value = if n & ((1 << 96) - 1) == 0x0000_1000_8000_0080_5f9b_34fb {
        if n >> 96 <= 0xffff {
            format!("{:04X}", n >> 96)
        } else {
            format!("{:08X}", n >> 96)
        }
    } else {
        id.to_string()
    };
    let c = CString::new(value).unwrap();
    unsafe {
        let string = msg!(objc_getClass(c"NSString".as_ptr()),c"stringWithUTF8String:",c.as_ptr()=>*const c_char;Id);
        msg!(objc_getClass(c"CBUUID".as_ptr()),c"UUIDWithString:",string=>Id;Id)
    }
}
unsafe fn text(s: Id) -> Option<String> {
    if s.is_null() {
        return None;
    }
    unsafe {
        let p = msg!(s,c"UTF8String";*const c_char);
        if p.is_null() {
            return None;
        }
        name(Some(CStr::from_ptr(p).to_str().ok()?), None).map(str::to_owned)
    }
}
struct Peer {
    peripheral: Owned,
    id: String,
    label: String,
    advertised: bool,
    token: Option<u64>,
    started: Option<Instant>,
    pending: usize,
    characteristic: Option<Owned>,
}
struct Context {
    sub: Subscription,
    inbox: Inbox,
    peers: Vec<Peer>,
    scanning: bool,
    powered: bool,
}
impl Context {
    fn peer(&mut self, p: Id) -> Option<&mut Peer> {
        self.peers
            .iter_mut()
            .find(|peer| peer.peripheral.0 == p && peer.token.is_some())
    }
    unsafe fn start(&self, central: Id) {
        if !self.scanning || !self.powered {
            return;
        }
        unsafe {
            let filter = msg!(objc_getClass(c"NSArray".as_ptr()),c"arrayWithObject:",uuid(self.sub.service)=>Id;Id);
            let yes = msg!(objc_getClass(c"NSNumber".as_ptr()),c"numberWithBool:",true=>bool;Id);
            let options = msg!(objc_getClass(c"NSDictionary".as_ptr()),c"dictionaryWithObject:forKey:",yes=>Id,CBCentralManagerScanOptionAllowDuplicatesKey=>Id;Id);
            msg!(central,c"scanForPeripheralsWithServices:options:",filter=>Id,options=>Id;());
        }
    }
    fn lost(&mut self, p: Id) {
        if let Some(peer) = self.peer(p) {
            peer.started = None;
            let token = peer.token.unwrap();
            self.inbox.send(Signal::Lost(token));
        }
    }
}

static DELEGATES: Mutex<Vec<(usize, Arc<Mutex<Context>>)>> = Mutex::new(Vec::new());
fn callback(delegate: Id, f: impl FnOnce(&mut Context)) {
    let ctx = DELEGATES
        .lock()
        .unwrap()
        .iter()
        .find(|(addr, _)| *addr == delegate as usize)
        .map(|(_, ctx)| ctx.clone());
    if let Some(ctx) = ctx {
        f(&mut ctx.lock().unwrap());
    }
}

// SAFETY: selectors and callback arities below follow CBCentralManagerDelegate
// and CBPeripheralDelegate. Callback arguments are borrowed until return.
extern "C" fn state(d: Id, _: Id, central: Id) {
    callback(d, |ctx| unsafe {
        ctx.powered = msg!(central,c"state";isize) == 5;
        if ctx.powered {
            ctx.start(central);
        } else {
            for peer in &ctx.peers {
                if let Some(token) = peer.token {
                    ctx.inbox.send(Signal::Lost(token));
                }
            }
        }
    })
}
extern "C" fn found(d: Id, _: Id, _central: Id, p: Id, data: Id, _rssi: Id) {
    callback(d, |ctx| unsafe {
        if !ctx.scanning {
            return;
        }
        let services = msg!(data,c"objectForKey:",CBAdvertisementDataServiceUUIDsKey=>Id;Id);
        let known = ctx.peers.iter().position(|peer| peer.peripheral.0 == p);
        if known.is_none() && !msg!(services,c"containsObject:",uuid(ctx.sub.service)=>Id;bool) {
            return;
        }
        let ad = text(msg!(data,c"objectForKey:",CBAdvertisementDataLocalNameKey=>Id;Id));
        let advertised = ad.is_some();
        let label = ad.or_else(|| text(msg!(p,c"name";Id)));
        if let Some(i) = known {
            let peer = &mut ctx.peers[i];
            if peer.advertised && !advertised {
                return;
            }
            peer.advertised |= advertised;
            if let Some(label) = label
                && label != peer.label
            {
                peer.label.clone_from(&label);
                ctx.inbox.send(Signal::Found(peer.id.clone(), label));
            }
        } else {
            let identifier = msg!(p,c"identifier";Id);
            let Some(mut id) = text(msg!(identifier,c"UUIDString";Id)) else {
                return;
            };
            id.make_ascii_lowercase();
            let label = label.unwrap_or_else(|| ctx.sub.unnamed_device_label.into());
            ctx.inbox.send(Signal::Found(id.clone(), label.clone()));
            ctx.peers.push(Peer {
                peripheral: Owned(objc_retain(p)),
                id,
                label,
                advertised,
                token: None,
                started: None,
                pending: 0,
                characteristic: None,
            });
        }
    });
}
extern "C" fn connected(d: Id, _: Id, _central: Id, p: Id) {
    callback(d, |ctx| unsafe {
        if let Some(peer) = ctx.peer(p) {
            peer.started = Some(Instant::now());
            msg!(p,c"setDelegate:",d=>Id;());
            msg!(p,c"discoverServices:",null_mut()=>Id;());
        }
    })
}
extern "C" fn disconnected(d: Id, _: Id, _central: Id, p: Id, _error: Id) {
    callback(d, |ctx| ctx.lost(p));
}
extern "C" fn services(d: Id, _: Id, p: Id, error: Id) {
    callback(d, |ctx| unsafe {
        if !error.is_null() {
            return ctx.lost(p);
        }
        let target = uuid(ctx.sub.characteristic);
        let Some(peer) = ctx.peer(p) else { return };
        let list = msg!(p,c"services";Id);
        peer.pending = msg!(list,c"count";usize);
        if peer.pending == 0 {
            return ctx.lost(p);
        }
        let filter = msg!(objc_getClass(c"NSArray".as_ptr()),c"arrayWithObject:",target=>Id;Id);
        for i in 0..peer.pending {
            let service = msg!(list,c"objectAtIndex:",i=>usize;Id);
            msg!(p,c"discoverCharacteristics:forService:",filter=>Id,service=>Id;());
        }
    })
}
extern "C" fn characteristics(d: Id, _: Id, p: Id, service: Id, error: Id) {
    callback(d, |ctx| unsafe {
        let target = uuid(ctx.sub.characteristic);
        let Some(peer) = ctx.peer(p) else { return };
        if peer.characteristic.is_some() {
            return;
        }
        peer.pending = peer.pending.saturating_sub(1);
        if error.is_null() {
            let list = msg!(service,c"characteristics";Id);
            for i in 0..msg!(list,c"count";usize) {
                let ch = msg!(list,c"objectAtIndex:",i=>usize;Id);
                if msg!(ch,c"properties";usize) & 16 != 0
                    && msg!(msg!(ch,c"UUID";Id),c"isEqual:",target=>Id;bool)
                {
                    peer.characteristic = Some(Owned(objc_retain(ch)));
                    peer.started = Some(Instant::now());
                    msg!(p,c"setNotifyValue:forCharacteristic:",true=>bool,ch=>Id;());
                    return;
                }
            }
        }
        if peer.pending == 0 {
            ctx.lost(p);
        }
    })
}
extern "C" fn subscribed(d: Id, _: Id, p: Id, ch: Id, error: Id) {
    callback(d, |ctx| unsafe {
        let Some(peer) = ctx.peer(p) else { return };
        if peer.characteristic.as_ref().is_none_or(|v| v.0 != ch) {
            return;
        }
        if !error.is_null() || !msg!(ch,c"isNotifying";bool) {
            return ctx.lost(p);
        }
        peer.started = None;
        let token = peer.token.unwrap();
        ctx.inbox.send(Signal::Ready(token, None));
    })
}
extern "C" fn value(d: Id, _: Id, p: Id, ch: Id, error: Id) {
    callback(d, |ctx| unsafe {
        let Some(peer) = ctx.peer(p) else { return };
        if !error.is_null() || peer.characteristic.as_ref().is_none_or(|v| v.0 != ch) {
            return;
        }
        let token = peer.token.unwrap();
        let data = msg!(ch,c"value";Id);
        if data.is_null() {
            return;
        }
        let len = msg!(data,c"length";usize);
        let bytes = if len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(msg!(data,c"bytes";*const u8), len)
        };
        ctx.inbox.value(token, bytes);
    })
}

fn delegate_class() -> Id {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| unsafe {
        let class = objc_allocateClassPair(
            objc_getClass(c"NSObject".as_ptr()),
            c"DeadlibBluetoothDelegate".as_ptr(),
            0,
        );
        if class.is_null() {
            return 0;
        }
        for (selector, imp, sig) in [
            (
                c"centralManagerDidUpdateState:",
                state as *const (),
                c"v@:@",
            ),
            (
                c"centralManager:didDiscoverPeripheral:advertisementData:RSSI:",
                found as *const (),
                c"v@:@@@@",
            ),
            (
                c"centralManager:didConnectPeripheral:",
                connected as *const (),
                c"v@:@@",
            ),
            (
                c"centralManager:didFailToConnectPeripheral:error:",
                disconnected as *const (),
                c"v@:@@@",
            ),
            (
                c"centralManager:didDisconnectPeripheral:error:",
                disconnected as *const (),
                c"v@:@@@",
            ),
            (
                c"peripheral:didDiscoverServices:",
                services as *const (),
                c"v@:@@",
            ),
            (
                c"peripheral:didDiscoverCharacteristicsForService:error:",
                characteristics as *const (),
                c"v@:@@@",
            ),
            (
                c"peripheral:didUpdateNotificationStateForCharacteristic:error:",
                subscribed as *const (),
                c"v@:@@@",
            ),
            (
                c"peripheral:didUpdateValueForCharacteristic:error:",
                value as *const (),
                c"v@:@@@",
            ),
        ] {
            if !class_addMethod(
                class,
                sel_registerName(selector.as_ptr()),
                imp,
                sig.as_ptr(),
            ) {
                return 0;
            }
        }
        objc_registerClassPair(class);
        class as usize
    }) as Id
}

#[derive(Default)]
pub(super) struct Environment {}

pub(super) struct Radio {
    context: Arc<Mutex<Context>>,
    central: Owned,
    delegate: Owned,
}
impl Radio {
    pub(super) fn open(
        _: &mut Environment,
        sub: Subscription,
        inbox: Inbox,
    ) -> Result<Self, String> {
        let _pool = Pool::new();
        let context = Arc::new(Mutex::new(Context {
            sub,
            inbox,
            peers: Vec::new(),
            scanning: false,
            powered: false,
        }));
        unsafe {
            let delegate = Owned(msg!(delegate_class(),c"new";Id));
            if delegate.0.is_null() {
                return Err("Bluetooth delegate unavailable".into());
            }
            DELEGATES
                .lock()
                .unwrap()
                .push((delegate.0 as usize, context.clone()));
            let queue = dispatch_queue_create(c"deadlib.ble".as_ptr(), null_mut());
            let obj = msg!(objc_getClass(c"CBCentralManager".as_ptr()),c"alloc";Id);
            let central = Owned(msg!(obj,c"initWithDelegate:queue:",delegate.0=>Id,queue=>Id;Id));
            dispatch_release(queue);
            let radio = Self {
                context,
                central,
                delegate,
            };
            if radio.central.0.is_null() {
                return Err("No Bluetooth adapter found".into());
            }
            Ok(radio)
        }
    }
}
impl Backend for Radio {
    fn scan(&mut self, enabled: bool) -> Result<(), String> {
        let _pool = Pool::new();
        let mut ctx = self.context.lock().unwrap();
        ctx.scanning = enabled;
        unsafe {
            if enabled {
                ctx.start(self.central.0)
            } else {
                msg!(self.central.0,c"stopScan";());
            }
        }
        Ok(())
    }
    fn connect(&mut self, id: &str, token: u64) {
        let _pool = Pool::new();
        let mut ctx = self.context.lock().unwrap();
        if let Some(peer) = ctx.peers.iter_mut().find(|v| v.id == id) {
            peer.token = Some(token);
            peer.started = Some(Instant::now());
            unsafe {
                msg!(self.central.0,c"connectPeripheral:options:",peer.peripheral.0=>Id,null_mut()=>Id;());
            }
        } else {
            ctx.inbox.send(Signal::Lost(token));
        }
    }
    fn disconnect(&mut self, token: u64) {
        let _pool = Pool::new();
        let mut ctx = self.context.lock().unwrap();
        if let Some(peer) = ctx.peers.iter_mut().find(|v| v.token == Some(token)) {
            peer.token = None;
            peer.characteristic = None;
            peer.started = None;
            unsafe {
                msg!(peer.peripheral.0,c"setDelegate:",null_mut()=>Id;());
                msg!(self.central.0,c"cancelPeripheralConnection:",peer.peripheral.0=>Id;());
            }
        }
    }
    fn poll(&mut self) -> Result<(), String> {
        let ctx = self.context.lock().unwrap();
        for peer in &ctx.peers {
            if let Some(token) = peer.token
                && peer.started.is_some_and(|t| t.elapsed() >= CONNECT_TIMEOUT)
            {
                ctx.inbox.send(Signal::Lost(token));
            }
        }
        Ok(())
    }
}
impl Drop for Radio {
    fn drop(&mut self) {
        DELEGATES
            .lock()
            .unwrap()
            .retain(|(addr, _)| *addr != self.delegate.0 as usize);
        let _pool = Pool::new();
        unsafe {
            msg!(self.central.0,c"setDelegate:",null_mut()=>Id;());
            msg!(self.central.0,c"stopScan";());
        }
    }
}
