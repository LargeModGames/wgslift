//! Times count only when the other programs of the computer do almost nothing.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentProcess, GetSystemTimes};

/// The part of the processor time that others may use.
pub const BUSY: f64 = 0.05;
/// The same during a round that starts programs. Windows and the virus scanner work for each new
/// process, and that counts as the work of others: 5 to 7 % on a machine that does nothing else.
pub const BUSY_WITH_STARTS: f64 = 0.10;
const PATIENCE: Duration = Duration::from_secs(600);
const TOO_BUSY: &str = "the computer is busy: close other programs and start again";

#[derive(Default)]
pub struct Quiet {
    /// Measures on a busy machine too, only to try the program. The report says so.
    pub busy: bool,
    /// The processor time of the programs that this one started, in units of 100 ns.
    pub children: AtomicU64,
}

/// The machine during a round.
#[derive(Debug, Clone, Copy)]
pub struct Load {
    /// The part of the processor time that other programs used.
    pub others: f64,
    /// They used little before the round and during it.
    pub quiet: bool,
}

impl Quiet {
    /// Measures one round on a quiet machine. When other programs used more than `most` during
    /// the round, all of it is thrown away and measured again.
    pub fn round<T>(
        &self,
        most: f64,
        mut measure: impl FnMut() -> Result<T, String>,
    ) -> Result<(T, Load), String> {
        let start = Instant::now();
        loop {
            let before = self.wait()?;
            self.children.store(0, Ordering::Relaxed);
            let (load, own) = (processor_times(), own_time());
            let result = measure()?;
            let after = processor_times();
            let (idle, all) = (after.0 - load.0, (after.1 - load.1).max(1));
            let own = own_time() - own + self.children.load(Ordering::Relaxed);
            let others = all.saturating_sub(idle + own) as f64 / all as f64;
            let quiet = before && others <= most;
            if quiet || self.busy {
                return Ok((result, Load { others, quiet }));
            }
            eprintln!("others used {:.0} %: again", 100.0 * others);
            if start.elapsed() > PATIENCE {
                return Err(TOO_BUSY.to_string());
            }
        }
    }

    /// Waits until the other programs are idle for a second.
    pub fn wait(&self) -> Result<bool, String> {
        let start = Instant::now();
        loop {
            let before = processor_times();
            std::thread::sleep(Duration::from_secs(1));
            let after = processor_times();
            let (idle, all) = (after.0 - before.0, after.1 - before.1);
            if 1.0 - idle as f64 / all.max(1) as f64 <= BUSY {
                return Ok(true);
            }
            if self.busy {
                return Ok(false);
            }
            if start.elapsed() > PATIENCE {
                return Err(TOO_BUSY.to_string());
            }
        }
    }
}

/// The idle time and the whole time of all processors since the start of the system.
fn processor_times() -> (u64, u64) {
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    // SAFETY: the call fills the three values.
    let _ = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) };
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // The kernel time holds the idle time.
    (ticks(idle), ticks(kernel) + ticks(user))
}

/// The processor time of this process.
fn own_time() -> u64 {
    // SAFETY: the handle of the own process is always valid.
    crate::tools::processor_time(unsafe { GetCurrentProcess() })
}
