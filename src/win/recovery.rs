// SPDX-License-Identifier: AGPL-3.0-only
//! One desktop owner per interactive session and user. The guard pins the
//! same named object before acknowledging startup, through crash cleanup.
use super::*;
use std::fmt::Write;
use windows_sys::Win32::Security::{
    GetLengthSid, GetTokenInformation, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser,
};

pub(super) struct Session(String);

impl Session {
    pub(super) fn current() -> Result<Self, String> {
        unsafe {
            let mut token = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(error());
            }
            let token = Owned(token);
            // TOKEN_USER followed by its variable-length SID, pointer aligned.
            const WORDS: usize = (size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize)
                .div_ceil(size_of::<usize>());
            let mut data = [0usize; WORDS];
            let mut len = 0;
            if GetTokenInformation(
                token.0,
                TokenUser,
                data.as_mut_ptr().cast(),
                size_of_val(&data) as u32,
                &mut len,
            ) == 0
            {
                return Err(error());
            }
            let sid = (*data.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            let mut prefix = String::from("Local\\MiaoStep-");
            for byte in std::slice::from_raw_parts(sid.cast::<u8>(), GetLengthSid(sid) as usize) {
                write!(&mut prefix, "{byte:02x}").unwrap();
            }
            Ok(Self(prefix))
        }
    }

    fn event(&self, pid: u32, kind: &str, create: bool) -> Result<Owned, String> {
        let name: Vec<u16> = format!("{}-{pid}-{kind}", self.0)
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            let handle = if create {
                SetLastError(0);
                CreateEventW(null(), 1, 0, name.as_ptr())
            } else {
                OpenEventW(EVENT_MODIFY_STATE | 0x00100000, 0, name.as_ptr())
            };
            if handle.is_null() {
                return Err(error());
            }
            let event = Owned(handle);
            // CreateEventW succeeds for an existing name too. Do not use
            // another instance's owner, ready or armed notification.
            if create && GetLastError() == ERROR_ALREADY_EXISTS {
                return Err("猫咪光标正在运行或仍在恢复，请稍后重试。".into());
            }
            Ok(event)
        }
    }

    pub(super) fn claim(&self) -> Result<Owned, String> {
        self.event(0, "desktop", true)
    }

    pub(super) fn prepare(&self, pid: u32, desktop: bool) -> Result<(Owned, Owned), String> {
        let kind = if desktop { "desktop-ready" } else { "ready" };
        Ok((
            self.event(pid, kind, true)?,
            self.event(pid, "active", true)?,
        ))
    }

    pub(super) fn attach(&self, pid: u32) -> Result<(Owned, Owned, Option<Owned>), String> {
        let active = self.event(pid, "active", false)?;
        if let Ok(ready) = self.event(pid, "desktop-ready", false) {
            Ok((ready, active, Some(self.event(0, "desktop", false)?)))
        } else {
            // A smoke check neither claims nor pins a real desktop owner.
            Ok((self.event(pid, "ready", false)?, active, None))
        }
    }
}

// A terminating process may leave the desktop briefly unavailable. Bound
// retries, keep the ownership claim throughout and stop on the first success.
pub(super) fn retry(mut restore: impl FnMut() -> bool, mut wait: impl FnMut(Duration)) -> bool {
    if restore() {
        return true;
    }
    for millis in [50, 150, 400] {
        wait(Duration::from_millis(millis));
        if restore() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn isolated(test: &str) -> Session {
        let mut s = Session::current().unwrap();
        assert!(s.0.starts_with("Local\\MiaoStep-"));
        assert_eq!(s.0, Session::current().unwrap().0);
        // Never open or signal production objects, even during a desktop run.
        write!(&mut s.0, "-test-{}-{test}", std::process::id()).unwrap();
        s
    }

    #[test]
    fn simultaneous_starts_claim_exactly_once() {
        use std::sync::Barrier;
        let s = isolated("concurrent");
        let barrier = Barrier::new(12);
        std::thread::scope(|pool| {
            let attempts: Vec<_> = (0..12)
                .map(|_| {
                    pool.spawn(|| {
                        barrier.wait();
                        let handle = s.claim();
                        barrier.wait();
                        handle.is_ok()
                    })
                })
                .collect();
            let wins = attempts
                .into_iter()
                .map(|j| usize::from(j.join().unwrap()))
                .sum::<usize>();
            assert_eq!(wins, 1);
        });
        assert!(s.claim().is_ok());
    }

    #[test]
    fn guard_pins_ownership_through_a_failed_then_successful_restore() {
        let s = isolated("guard");
        let parent = s.claim().unwrap();
        let (ready, active) = s.prepare(7, true).unwrap();
        assert!(s.prepare(7, true).is_err());
        let (reply, armed, pin) = s.attach(7).unwrap();
        unsafe {
            assert_eq!(WaitForSingleObject(ready.0, 0), WAIT_TIMEOUT);
            assert_ne!(SetEvent(reply.0), 0);
            assert_eq!(WaitForSingleObject(ready.0, 0), WAIT_OBJECT_0);
            assert_eq!(WaitForSingleObject(armed.0, 0), WAIT_TIMEOUT);
            assert_ne!(SetEvent(active.0), 0);
        }
        drop((parent, active, ready));
        assert_eq!(unsafe { WaitForSingleObject(armed.0, 0) }, WAIT_OBJECT_0);
        let mut attempts = 0;
        let mut delays = vec![];
        assert!(retry(
            || {
                assert!(s.claim().is_err());
                attempts += 1;
                attempts == 3
            },
            |d| delays.push(d.as_millis())
        ));
        assert_eq!((attempts, delays), (3, vec![50, 150]));
        drop(pin);
        assert!(s.claim().is_ok());
    }

    #[test]
    fn smoke_never_claims_a_desktop_and_unowned_sessions_cannot_acknowledge() {
        let s = isolated("smoke");
        let _real = s.prepare(1, true).unwrap();
        assert!(s.attach(1).is_err());
        let parent = s.claim().unwrap();
        let _probe = s.prepare(2, false).unwrap();
        let _child = s.attach(2).unwrap();
        drop(parent);
        assert!(s.claim().is_ok());
        let mut attempts = 0;
        assert!(!retry(
            || {
                attempts += 1;
                false
            },
            |_| {}
        ));
        assert_eq!(attempts, 4);
        assert!(retry(
            || true,
            |_| panic!("successful restore must not wait")
        ));
    }
}
