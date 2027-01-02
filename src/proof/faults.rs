//! Negative controls of the state guard (ADR 0003 §5).
//!
//! With the `guard-faults` feature, `RTZ_GUARD_FAULT=remove:<state>` makes the
//! guard ignore one state, and `keep:<state>` makes it set that state without
//! restoring it. `scripts/test_gl_proof.py` must then fail. Only CI and
//! developers build it: in the DLL that ships, both functions are `true`.

#[cfg(not(feature = "guard-faults"))]
mod imp {
    #[inline(always)]
    pub fn sets(_state: &str) -> bool {
        true
    }

    #[inline(always)]
    pub fn restores(_state: &str) -> bool {
        true
    }
}

#[cfg(feature = "guard-faults")]
mod imp {
    use std::sync::OnceLock;

    fn fault() -> Option<(&'static str, &'static str)> {
        static FAULT: OnceLock<String> = OnceLock::new();
        FAULT
            .get_or_init(|| std::env::var("RTZ_GUARD_FAULT").unwrap_or_default())
            .split_once(':')
    }

    pub fn sets(state: &str) -> bool {
        fault() != Some(("remove", state))
    }

    pub fn restores(state: &str) -> bool {
        sets(state) && fault() != Some(("keep", state))
    }
}

pub(super) use imp::{restores, sets};
