// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only Core Audio output polling. The pointer thread never waits on
//! endpoint RPC. The SDK interfaces in mmdeviceapi.h and endpointvolume.h
//! are spelled out only through the getters that this module uses.
use std::{
    ffi::c_void,
    ptr::{NonNull, null, null_mut},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::core::GUID;

type Object = *mut c_void;
const DEVICES: GUID = GUID::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
const ENUMERATOR: GUID = GUID::from_u128(0xa95664d2_9614_4f35_a746_de8db63617e6);
const VOLUME: GUID = GUID::from_u128(0x5cdf2c82_841e_4546_9722_0cf74078229a);
const CLSCTX_ALL: u32 = 23;
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: Object, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        class: *const GUID,
        outer: Object,
        context: u32,
        iid: *const GUID,
        result: *mut Object,
    ) -> i32;
    fn CoTaskMemFree(p: Object);
}
#[repr(C)]
struct Unknown {
    _query_and_addref: [usize; 2],
    release: unsafe extern "system" fn(Object) -> u32,
}
#[repr(C)]
struct Enumerator {
    _base: Unknown,
    _enumerate: usize,
    default: unsafe extern "system" fn(Object, i32, i32, *mut Object) -> i32,
}
#[repr(C)]
struct Device {
    _base: Unknown,
    activate:
        unsafe extern "system" fn(Object, *const GUID, u32, *const c_void, *mut Object) -> i32,
    _properties: usize,
    id: unsafe extern "system" fn(Object, *mut *mut u16) -> i32,
}
#[repr(C)]
struct Volume {
    _base: Unknown,
    _skip: [usize; 6],
    scalar: unsafe extern "system" fn(Object, *mut f32) -> i32,
    _channels_and_setmute: [usize; 5],
    mute: unsafe extern "system" fn(Object, *mut i32) -> i32,
}

#[derive(Debug, PartialEq)]
enum Failure {
    Com(i32),
    Missing,
    Unavailable,
}
fn check(code: i32) -> Result<(), Failure> {
    if code < 0 {
        Err(Failure::Com(code))
    } else {
        Ok(())
    }
}
struct Apartment;
impl Apartment {
    fn init() -> Result<Self, Failure> {
        // 0 = COINIT_MULTITHREADED. S_FALSE also requires CoUninitialize.
        check(unsafe { CoInitializeEx(null_mut(), 0) })?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Com<T>(NonNull<*const T>);
impl<T> Com<T> {
    // SAFETY: fetch must return a fresh COM reference whose IID matches T.
    unsafe fn acquire(fetch: impl FnOnce(*mut Object) -> i32) -> Result<Self, Failure> {
        let mut p = null_mut();
        check(fetch(&mut p))?;
        NonNull::new(p.cast::<*const T>())
            .map(Self)
            .ok_or(Failure::Missing)
    }
    fn raw(&self) -> Object {
        self.0.as_ptr().cast()
    }
    fn table(&self) -> &T {
        unsafe { &**self.0.as_ptr() }
    }
}
impl<T> Drop for Com<T> {
    fn drop(&mut self) {
        // All three vtables begin with IUnknown.
        unsafe {
            let base = (*self.0.as_ptr()).cast::<Unknown>();
            ((*base).release)(self.raw());
        }
    }
}
fn enumerator() -> Result<Com<Enumerator>, Failure> {
    unsafe {
        Com::acquire(|out| CoCreateInstance(&DEVICES, null_mut(), CLSCTX_ALL, &ENUMERATOR, out))
    }
}
impl Com<Device> {
    fn id(&self) -> Result<Vec<u16>, Failure> {
        unsafe {
            let mut p = null_mut();
            check((self.table().id)(self.raw(), &mut p))?;
            if p.is_null() {
                return Err(Failure::Missing);
            }
            // IMMDevice::GetId returns an allocated, null-terminated UTF-16 ID.
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1
            }
            let id = std::slice::from_raw_parts(p, n).to_vec();
            CoTaskMemFree(p.cast());
            Ok(id)
        }
    }
}
#[derive(Default, Clone, Copy, Debug)]
struct Sample {
    level: Option<f32>,
    muted: Option<bool>,
}
impl Sample {
    fn compare(self, prior: Self) -> i32 {
        match (prior.muted, self.muted) {
            (Some(false), Some(true)) => return 2,
            (Some(true), Some(false)) => return 3,
            _ => {}
        }
        match (prior.level, self.level) {
            (Some(a), Some(b)) if (a - b).abs() > 0.0001 => {
                if b > a {
                    1
                } else {
                    -1
                }
            }
            _ => 0,
        }
    }
}
struct Endpoint {
    id: Vec<u16>,
    volume: Com<Volume>,
    prev: Sample,
}
fn sample(devices: &Com<Enumerator>, last: &mut Option<Endpoint>) -> Result<i32, Failure> {
    // EDataFlow::eRender (0), ERole::eConsole (0). No capture device access.
    let device: Com<Device> =
        unsafe { Com::acquire(|out| (devices.table().default)(devices.raw(), 0, 0, out))? };
    let id = device.id()?;
    if last.as_ref().is_none_or(|v| v.id != id) {
        let volume = unsafe {
            Com::acquire(|out| {
                (device.table().activate)(device.raw(), &VOLUME, CLSCTX_ALL, null(), out)
            })?
        };
        *last = Some(Endpoint {
            id,
            volume,
            prev: Sample::default(),
        });
    }
    let endpoint = last.as_mut().ok_or(Failure::Missing)?;
    let v = &endpoint.volume;
    let mut gain = 0.;
    let mut muted = 0;
    let current = unsafe {
        let ok = (v.table().scalar)(v.raw(), &mut gain) >= 0 && gain.is_finite();
        Sample {
            level: ok.then_some(gain),
            muted: ((v.table().mute)(v.raw(), &mut muted) >= 0).then_some(muted != 0),
        }
    };
    if current.level.is_none() && current.muted.is_none() {
        return Err(Failure::Unavailable);
    }
    let event = current.compare(endpoint.prev);
    endpoint.prev = current;
    Ok(event)
}
fn worker(stop: Receiver<()>, out: mpsc::SyncSender<i32>) -> Result<(), Failure> {
    let _com = Apartment::init()?;
    // The cached endpoint and enumerator drop *before* uninitializing COM.
    let mut objects = None;
    let mut endpoint = None;
    loop {
        let result = match objects.get_or_insert_with(enumerator) {
            Ok(d) => sample(d, &mut endpoint),
            Err(_) => Err(Failure::Unavailable),
        };
        let delay = match result {
            Ok(event) => {
                if event != 0 {
                    let _ = out.try_send(event);
                }
                70
            }
            Err(_) => {
                // Device was unplugged or the audio service restarted. Never
                // compare different endpoints, or announce the initial reading.
                endpoint = None;
                objects = None;
                850
            }
        };
        if !matches!(
            stop.recv_timeout(Duration::from_millis(delay)),
            Err(RecvTimeoutError::Timeout)
        ) {
            return Ok(());
        }
    }
}

#[derive(Default)]
struct Filter {
    waiting: Option<(Instant, i32)>,
    measured: Option<(Instant, i32)>,
    fallback: Option<(Instant, i32)>,
}
impl Filter {
    // Prefer a real slider change, using the multimedia key when a fixed
    // output or disabled audio service can't supply it. An unmute key and an
    // unmute measurement have different codes but are one user action.
    fn poll(&mut self, now: Instant, key: i32, device: i32) -> i32 {
        let recent = |old: Option<(Instant, i32)>, event: i32| {
            old.is_some_and(|(at, v)| {
                now.saturating_duration_since(at) < Duration::from_millis(165)
                    && (v == event || v == 2 || event == 2)
            })
        };
        if device != 0 {
            self.measured = Some((now, device));
            self.waiting = None;
            if recent(self.fallback, device) {
                self.fallback = None;
                return 0;
            }
            return device;
        }
        if key != 0 && !recent(self.measured, key) {
            self.waiting = Some((now, key))
        }
        if let Some((at, value)) = self.waiting
            && now.saturating_duration_since(at) >= Duration::from_millis(86)
        {
            self.waiting = None;
            self.fallback = Some((now, value));
            return value;
        }
        0
    }
}

pub(super) struct Watch {
    stop: Sender<()>,
    job: Option<JoinHandle<Result<(), Failure>>>,
    events: Receiver<i32>,
    filter: Filter,
}
impl Watch {
    pub(super) fn new() -> Self {
        let (stop, rx) = mpsc::channel();
        let (tx, events) = mpsc::sync_channel(4);
        let job = thread::Builder::new()
            .name("output-level".into())
            .spawn(move || worker(rx, tx))
            .ok();
        Self {
            stop,
            job,
            events,
            filter: Filter::default(),
        }
    }
    pub(super) fn poll(&mut self, key: i32) -> i32 {
        let device = self.events.try_iter().last().unwrap_or(0);
        self.filter.poll(Instant::now(), key, device)
    }
    pub(super) fn clear(&mut self) {
        self.filter = Filter::default();
        while self.events.try_recv().is_ok() {}
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(job) = self.job.take() {
            let _ = job.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_ignores_baseline_and_reports_slider_or_mute() {
        let a = Sample {
            level: Some(0.42),
            muted: Some(false),
        };
        let b = Sample {
            level: Some(0.48),
            ..a
        };
        let c = Sample {
            muted: Some(true),
            ..b
        };
        assert_eq!(a.compare(Sample::default()), 0);
        assert_eq!(a.compare(b), -1);
        assert_eq!(b.compare(a), 1);
        assert_eq!(c.compare(b), 2);
        assert_eq!(b.compare(c), 3);
        assert_eq!(Sample::default().compare(c), 0);
    }
    #[test]
    fn output_keys_dont_duplicate_endpoint_changes() {
        let mut f = Filter::default();
        let start = Instant::now();
        let t = |n| start + Duration::from_millis(n);
        assert_eq!(f.poll(t(0), 1, 0), 0);
        assert_eq!(f.poll(t(60), 0, 1), 1);
        assert_eq!(f.poll(t(98), 1, 0), 0);
        assert_eq!(f.poll(t(208), 0, 0), 0);
        assert_eq!(f.poll(t(250), -1, 0), 0);
        assert_eq!(f.poll(t(355), 0, 0), -1);
        assert_eq!(f.poll(t(412), 0, -1), 0);
        assert_eq!(f.poll(t(690), 2, 0), 0);
        assert_eq!(f.poll(t(738), 0, 1), 1);
        assert_eq!(f.poll(t(807), 0, 0), 0);
        assert_eq!(f.poll(t(1000), 2, 0), 0);
        assert_eq!(f.poll(t(1030), 0, 3), 3);
        assert_eq!(f.poll(t(1040), 2, 0), 0);
        assert_eq!(f.poll(t(1150), 0, 0), 0);
    }
    #[test]
    fn com_getter_offsets_match_windows_sdk() {
        use std::mem::{offset_of, size_of};
        let width = size_of::<usize>();
        assert_eq!(offset_of!(Enumerator, default), 4 * width);
        assert_eq!(offset_of!(Device, id), 5 * width);
        assert_eq!(offset_of!(Volume, scalar), 9 * width);
        assert_eq!(offset_of!(Volume, mute), 15 * width);
    }
}
