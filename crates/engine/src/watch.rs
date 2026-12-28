//! Saying what a long operation is doing, and asking it to stop.

use rustcry_core::finding::RunStatus;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// What an operation is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// The folder is being listed.
    Reading,
    /// A module started: the `number`th of `of`.
    Started {
        /// Module name.
        module: String,
        /// Its place in this run, from 1.
        number: usize,
        /// How many modules this run has.
        of: usize,
    },
    /// A module ended.
    Ended {
        /// Module name.
        module: String,
        /// How far it got.
        status: RunStatus,
    },
}

/// Given to an operation that may take long: it says what it is doing and looks
/// at whether it was asked to stop.
pub struct Watch<'a> {
    tell: Box<dyn Fn(Progress) + 'a>,
    stop: Arc<AtomicBool>,
}

impl<'a> Watch<'a> {
    /// Tells `tell` what happens and stops when `stop` is set.
    pub fn new(stop: Arc<AtomicBool>, tell: impl Fn(Progress) + 'a) -> Self {
        Self {
            tell: Box::new(tell),
            stop,
        }
    }

    /// Nobody is told and nothing asks to stop.
    pub fn silent() -> Self {
        Self::new(Arc::default(), |_| ())
    }

    pub(crate) fn tell(&self, progress: Progress) {
        (self.tell)(progress);
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub(crate) fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }
}
