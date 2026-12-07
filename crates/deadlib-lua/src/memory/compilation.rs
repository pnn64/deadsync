//! A scoped budget for the compiler's ordinary Rust allocations.
//!
//! Allocation ownership remains with Vec/Box. Workspace charges are retained
//! until the compilation job ends, including across reader suspensions. This
//! conservatively bounds peak workspace without replacing the global allocator.
//! Scope activation is limited to synchronous compiler work, never Lua readers
//! or other host callbacks. Nested activations restore the previous budget.
use super::{Memory, Reservation, Shared};
use crate::Error;
use std::{
    cell::{Cell, RefCell},
    sync::Mutex,
};

type Account = Shared<Mutex<Reservation>>;
thread_local! {
    static ACTIVE: RefCell<Option<Account>> = const { RefCell::new(None) };
    // Most compiled chunks have no explicit allocation budget. A TLS
    // value without a destructor avoids borrowing the owning account (or
    // initializing its destructor state) for that common absence check.
    static PRESENT: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Workspace(Option<Account>);

impl Workspace {
    pub(crate) fn new(memory: &Memory) -> Result<Self, Error> {
        if memory.budget_usage().is_none() {
            return Ok(Self::default());
        }
        let reservation = memory.reserve_external(|| 0)?;
        Ok(Self(Some(Shared::try_new_in(
            Mutex::new(reservation),
            memory.clone(),
        )?)))
    }

    pub(crate) fn run<T>(&self, work: impl FnOnce() -> T) -> T {
        let previous_present = active();
        if self.0.is_none() && !previous_present {
            return work();
        }
        struct Restore {
            account: Option<Account>,
            present: bool,
        }
        impl Drop for Restore {
            fn drop(&mut self) {
                let current = ACTIVE.with(|slot| slot.replace(self.account.take()));
                PRESENT.with(|slot| slot.set(self.present));
                drop(current);
            }
        }
        let account = ACTIVE.with(|slot| slot.replace(self.0.clone()));
        PRESENT.with(|slot| slot.set(self.0.is_some()));
        let _restore = Restore {
            account,
            present: previous_present,
        };
        work()
    }
}

#[inline]
pub(crate) fn active() -> bool {
    PRESENT.with(Cell::get)
}

pub(super) fn charge(bytes: usize) -> Result<(), Error> {
    if bytes == 0 || !active() {
        return Ok(());
    }
    ACTIVE.with(|slot| {
        if let Some(account) = slot.borrow().as_ref() {
            account
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .grow(bytes)?;
        }
        Ok(())
    })
}

#[cfg(test)]
#[test]
fn nested_workspace_presence_restores_on_return_and_unwind() {
    let first = Memory::bounded(65536).unwrap();
    let second = Memory::bounded(65536).unwrap();
    let outer = Workspace::new(&first).unwrap();
    let inner = Workspace::new(&second).unwrap();
    let before_first = first.budget_usage().unwrap().0;
    let before_second = second.budget_usage().unwrap().0;
    assert!(!active());
    outer.run(|| {
        assert!(active());
        charge(12).unwrap();
        Workspace::default().run(|| {
            assert!(!active());
            charge(345).unwrap();
        });
        assert!(active());
        let result = std::panic::catch_unwind(|| {
            inner.run(|| {
                charge(23).unwrap();
                panic!("restore outer account");
            });
        });
        assert!(result.is_err());
        assert!(active());
        charge(34).unwrap();
    });
    assert!(!active());
    assert_eq!(first.budget_usage().unwrap().0, before_first + 46);
    assert_eq!(second.budget_usage().unwrap().0, before_second + 23);
}
