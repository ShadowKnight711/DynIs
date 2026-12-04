//! The download scheduler (start the queue at a time, stop it at a time) and
//! "when the queue finishes: sleep / shut down". The time maths is pure and
//! unit tested; the clock and the power actions are per platform.

/// "HH:MM" → minutes after midnight.
pub fn parse_hm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Whether the clock passed `target` going from `prev` to `now` (minutes
/// after midnight, across midnight too). A jump of more than an hour (the PC
/// slept, the clock changed) doesn't fire missed times.
pub fn crossed(prev: u32, now: u32, target: u32) -> bool {
    let day = 24 * 60;
    let step = (now + day - prev) % day;
    if step == 0 || step > 60 {
        return false;
    }
    let to_target = (target + day - prev) % day;
    to_target > 0 && to_target <= step
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Event {
    Start,
    Stop,
}

/// Remembers the last minute seen so each set time fires once.
#[derive(Default)]
pub struct Tracker {
    last: Option<u32>,
}

impl Tracker {
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// Checks the local clock (at most a couple of times a second).
    pub fn check(
        &mut self,
        _now_ms: i64,
        start: Option<&str>,
        stop: Option<&str>,
    ) -> Option<Event> {
        let now = local_minutes()?;
        self.step(now, start, stop)
    }

    pub fn step(&mut self, now: u32, start: Option<&str>, stop: Option<&str>) -> Option<Event> {
        let prev = self.last.replace(now)?;
        if let Some(t) = stop.and_then(parse_hm) {
            if crossed(prev, now, t) {
                return Some(Event::Stop);
            }
        }
        if let Some(t) = start.and_then(parse_hm) {
            if crossed(prev, now, t) {
                return Some(Event::Start);
            }
        }
        None
    }
}

/// Minutes after local midnight.
#[cfg(windows)]
pub fn local_minutes() -> Option<u32> {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Some(t.wHour as u32 * 60 + t.wMinute as u32)
}

#[cfg(not(windows))]
pub fn local_minutes() -> Option<u32> {
    // Asked at most once a minute.
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, u32)>> = std::sync::Mutex::new(None);
    let mut c = CACHE.lock().ok()?;
    if let Some((at, m)) = *c {
        if at.elapsed() < std::time::Duration::from_secs(20) {
            return Some(m);
        }
    }
    let out = std::process::Command::new("date")
        .arg("+%H:%M")
        .output()
        .ok()?;
    let m = parse_hm(String::from_utf8_lossy(&out.stdout).trim())?;
    *c = Some((std::time::Instant::now(), m));
    Some(m)
}

/// Sleeps or shuts the PC down (after the island's 60 s countdown).
pub fn run_after_action(action: &str) {
    #[cfg(windows)]
    {
        match action {
            "sleep" => unsafe {
                let _ = windows::Win32::System::Power::SetSuspendState(false, false, false);
            },
            "shutdown" => {
                use std::os::windows::process::CommandExt;
                // CREATE_NO_WINDOW
                let _ = std::process::Command::new("shutdown")
                    .args(["/s", "/t", "0"])
                    .creation_flags(0x0800_0000)
                    .spawn();
            }
            _ => {}
        }
    }
    #[cfg(not(windows))]
    {
        let arg = match action {
            "sleep" => "suspend",
            "shutdown" => "poweroff",
            _ => return,
        };
        let _ = std::process::Command::new("systemctl").arg(arg).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_times() {
        assert_eq!(parse_hm("02:30"), Some(150));
        assert_eq!(parse_hm("23:59"), Some(1439));
        assert_eq!(parse_hm("24:00"), None);
        assert_eq!(parse_hm("x"), None);
    }

    #[test]
    fn fires_once_when_the_clock_passes_a_time() {
        assert!(crossed(119, 120, 120));
        assert!(!crossed(120, 120, 120));
        assert!(!crossed(120, 121, 120));
        // Across midnight.
        assert!(crossed(1439, 0, 0));
        assert!(crossed(1438, 1, 1439));
        // A long sleep doesn't fire times it missed.
        assert!(!crossed(100, 400, 200));

        let mut t = Tracker::default();
        assert_eq!(t.step(119, Some("02:00"), Some("07:00")), None); // first look only remembers
        assert_eq!(
            t.step(120, Some("02:00"), Some("07:00")),
            Some(Event::Start)
        );
        assert_eq!(t.step(120, Some("02:00"), Some("07:00")), None);
        assert_eq!(t.step(419, Some("02:00"), Some("07:00")), None);
        assert_eq!(t.step(420, Some("02:00"), Some("07:00")), Some(Event::Stop));
    }
}
