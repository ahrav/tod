//! Host processor, process and volume-write counters, and their change between two readings.
//!
//! `Counters` samples `/proc/stat` and, when available, one volume's `/proc/diskstats` row. `Host` is the
//! change between two samples.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Counters {
    /// Seconds on the caller's clock.
    pub at: f64,
    /// Processes started since boot.
    pub started: u64,
    /// Processor ticks spent outside idle and I/O wait, summed over all processors.
    pub busy: u64,
    /// All processor ticks, summed over all processors.
    pub ticks: u64,
    /// The volume's completed writes and the milliseconds spent on them.
    pub volume: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Host {
    pub seconds: f64,
    /// Processes started per second.
    pub started: f64,
    /// Percent of processor ticks spent outside idle and I/O wait.
    pub busy: f64,
    /// The volume's completed writes per second.
    pub writes: Option<f64>,
    /// Milliseconds spent per completed write; `None` when the volume completed no write.
    pub write_ms: Option<f64>,
}

/// Returns the processes started since boot, the busy ticks and all ticks from the text of `/proc/stat`.
/// `processors` reads the first eight fields of the `cpu` line: user, nice, system, idle, iowait, irq,
/// softirq and steal.
pub fn processors(stat: &str) -> Option<(u64, u64, u64)> {
    let (mut ticks, mut started) = (None, None);
    for line in stat.lines() {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("cpu") => {
                let fields: Option<Vec<u64>> =
                    words.take(8).map(|word| word.parse().ok()).collect();
                let fields = fields.filter(|fields| fields.len() >= 5)?;
                let all: u64 = fields.iter().sum();
                ticks = Some((all - fields[3] - fields[4], all));
            }
            Some("processes") => started = words.next().and_then(|word| word.parse::<u64>().ok()),
            _ => {}
        }
    }
    let (busy, all) = ticks?;
    Some((started?, busy, all))
}

/// Returns the completed writes and the milliseconds spent writing of the device `(major, minor)` from the
/// text of `/proc/diskstats`.
pub fn volume(diskstats: &str, device: (u64, u64)) -> Option<(u64, u64)> {
    diskstats.lines().find_map(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let number = |at: usize| words.get(at)?.parse::<u64>().ok();
        ((number(0)?, number(1)?) == device).then_some(())?;
        Some((number(7)?, number(10)?))
    })
}

/// Splits a Linux device number into its major and minor numbers.
pub const fn split(device: u64) -> (u64, u64) {
    let major = ((device & 0x0000_0000_000f_ff00) >> 8) | ((device & 0xffff_f000_0000_0000) >> 32);
    let minor = (device & 0xff) | ((device & 0x0000_0fff_fff0_0000) >> 12);
    (major, minor)
}

#[cfg(target_os = "linux")]
fn device(dir: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(dir).ok().map(|found| split(found.dev()))
}

#[cfg(not(target_os = "linux"))]
fn device(_: &Path) -> Option<(u64, u64)> {
    None
}

/// Samples the host's counters and stamps them with `at`. The volume is the device that holds `dir`.
pub fn counters(at: f64, dir: &Path) -> Option<Counters> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let (started, busy, ticks) = processors(&stat)?;
    let rows = device(dir).zip(std::fs::read_to_string("/proc/diskstats").ok());
    Some(Counters {
        at,
        started,
        busy,
        ticks,
        volume: rows.and_then(|(device, rows)| volume(&rows, device)),
    })
}

#[expect(
    clippy::cast_precision_loss,
    reason = "counter differences over one block stay far below 2^52"
)]
const fn float(count: u64) -> f64 {
    count as f64
}

/// `between` returns `None` if `after.at - before.at <= 0.0` or `after.ticks <= before.ticks`.
pub fn between(before: &Counters, after: &Counters) -> Option<Host> {
    let seconds = after.at - before.at;
    let ticks = after.ticks.checked_sub(before.ticks)?;
    if seconds <= 0.0 || ticks == 0 {
        return None;
    }
    let volume = before.volume.zip(after.volume);
    let volume = volume.map(|(first, last)| {
        (
            last.0.saturating_sub(first.0),
            last.1.saturating_sub(first.1),
        )
    });
    let spent = volume.filter(|(writes, _)| *writes > 0);
    Some(Host {
        seconds,
        started: float(after.started.saturating_sub(before.started)) / seconds,
        busy: 100.0 * float(after.busy.saturating_sub(before.busy)) / float(ticks),
        writes: volume.map(|(writes, _)| float(writes) / seconds),
        write_ms: spent.map(|(writes, millis)| float(millis) / float(writes)),
    })
}

fn or_dash(value: Option<f64>, places: usize) -> String {
    value.map_or_else(|| "-".to_string(), |value| format!("{value:.places$}"))
}

/// A `-` stands for a `None` field.
pub fn text(host: &Host) -> String {
    format!(
        "{:.1} s, {:.1} processes started a second, {:.2}% of processors busy, {} writes a second, {} ms a \
         write",
        host.seconds,
        host.started,
        host.busy,
        or_dash(host.writes, 1),
        or_dash(host.write_ms, 3)
    )
}

/// Parses the form `text` prints.
pub fn parse(text: &str) -> Option<Host> {
    let mut parts = text.split(", ");
    let mut field = |unit: &str| -> Option<Option<f64>> {
        let value = parts.next()?.strip_suffix(unit)?;
        if value == "-" {
            return Some(None);
        }
        let value = value.parse::<f64>().ok()?;
        value.is_finite().then_some(Some(value))
    };
    let host = Host {
        seconds: field(" s")??,
        started: field(" processes started a second")??,
        busy: field("% of processors busy")??,
        writes: field(" writes a second")?,
        write_ms: field(" ms a write")?,
    };
    parts.next().is_none().then_some(host)
}

fn ends(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values.fold(None, |ends, value| {
        let (least, most) = ends.unwrap_or((value, value));
        Some((least.min(value), most.max(value)))
    })
}

/// `range` reports the minimum and maximum observed values of `started`, `busy`, `writes` and `write_ms`.
/// A `-` stands for a field that is `None` in every entry. `range` returns `None` for an empty slice.
pub fn range(hosts: &[Host]) -> Option<String> {
    let span = |ends: Option<(f64, f64)>, places: usize| {
        ends.map_or_else(
            || "-".to_string(),
            |(least, most)| format!("{least:.places$} to {most:.places$}"),
        )
    };
    let started = ends(hosts.iter().map(|host| host.started))?;
    let busy = ends(hosts.iter().map(|host| host.busy));
    let writes = ends(hosts.iter().filter_map(|host| host.writes));
    let write_ms = ends(hosts.iter().filter_map(|host| host.write_ms));
    Some(format!(
        "{} blocks, processes started a second {}, percent of processors busy {}, writes a second {}, ms a \
         write {}",
        hosts.len(),
        span(Some(started), 1),
        span(busy, 2),
        span(writes, 1),
        span(write_ms, 3)
    ))
}

#[cfg(test)]
mod tests {
    use super::{Counters, Host, between, parse, processors, range, split, text, volume};

    #[test]
    fn the_stat_text_gives_the_started_processes_and_the_busy_ticks() {
        let stat = "cpu  100 20 30 800 50 4 6 10 7 3\ncpu0 1 1 1 1 1 1 1 1 1 1\nintr 5 0\nprocesses 4242\n";
        assert_eq!(processors(stat), Some((4242, 170, 1020)));
        assert_eq!(processors("processes 7\ncpu 1 2 3 4 5\n"), Some((7, 6, 15)));
        let refused = [
            "",
            "processes 4242\n",
            "cpu 1 2 3 4 5\n",
            "cpu 1 2 3 4\nprocesses 1\n",
            "cpu 1 2 x 4 5\nprocesses 1\n",
            "cpu 1 2 3 4 5\nprocesses many\n",
        ];
        for stat in refused {
            assert_eq!(processors(stat), None, "{stat:?}");
        }
    }

    #[test]
    fn the_diskstats_text_gives_the_row_of_the_device() {
        let rows = " 259       0 nvme0n1 100 0 800 50 2000 10 16000 1900 0 300 1950\n \
                    259       1 nvme0n1p1 90 0 700 40 1500 5 12000 1470 0 200 1510\n   \
                    7       0 loop0 1 0 2 0\n";
        assert_eq!(volume(rows, (259, 0)), Some((2000, 1900)));
        assert_eq!(volume(rows, (259, 1)), Some((1500, 1470)));
        assert_eq!(volume(rows, (259, 2)), None);
        assert_eq!(volume(rows, (7, 0)), None);
        assert_eq!(volume("", (259, 0)), None);
    }

    #[test]
    fn a_device_number_splits_into_major_and_minor() {
        assert_eq!(split(0x0001_0301), (259, 1));
        assert_eq!(split(0x0000_1000_001f_ffff), (8191, 511));
        assert_eq!(split(0), (0, 0));
    }

    fn sample(
        at: f64,
        started: u64,
        busy: u64,
        ticks: u64,
        volume: Option<(u64, u64)>,
    ) -> Counters {
        Counters {
            at,
            started,
            busy,
            ticks,
            volume,
        }
    }

    #[test]
    fn the_change_between_two_samples_is_a_rate() {
        let before = sample(10.0, 1000, 5000, 100_000, Some((2000, 1900)));
        let after = sample(30.0, 1500, 6600, 164_000, Some((24_000, 23_460)));
        let expected = Host {
            seconds: 20.0,
            started: 25.0,
            busy: 2.5,
            writes: Some(1100.0),
            write_ms: Some(0.98),
        };
        assert_eq!(between(&before, &after), Some(expected));

        let still = sample(30.0, 1500, 6600, 164_000, before.volume);
        let found = between(&before, &still).expect("the clock and the ticks advanced");
        assert_eq!((found.writes, found.write_ms), (Some(0.0), None));
        let unread = sample(30.0, 1500, 6600, 164_000, None);
        let found = between(&before, &unread).expect("the clock and the ticks advanced");
        assert_eq!((found.writes, found.write_ms), (None, None));
        let blind = sample(10.0, 1000, 5000, 100_000, None);
        let found = between(&blind, &after).expect("the clock and the ticks advanced");
        assert_eq!((found.writes, found.write_ms), (None, None));

        assert_eq!(between(&after, &after), None);
        assert_eq!(between(&after, &before), None);
        let same_ticks = sample(30.0, 1500, 6600, 100_000, None);
        assert_eq!(between(&before, &same_ticks), None);
        let same_clock = sample(10.0, 1500, 6600, 164_000, None);
        assert_eq!(between(&before, &same_clock), None);
    }

    #[test]
    fn a_host_text_reads_back() {
        let host = Host {
            seconds: 20.0,
            started: 25.0,
            busy: 2.5,
            writes: Some(1100.0),
            write_ms: Some(0.98),
        };
        let line = "20.0 s, 25.0 processes started a second, 2.50% of processors busy, 1100.0 writes a \
                    second, 0.980 ms a write";
        assert_eq!(text(&host), line);
        assert_eq!(parse(line), Some(host));
        let bare = Host {
            writes: None,
            write_ms: None,
            ..host
        };
        let line = "20.0 s, 25.0 processes started a second, 2.50% of processors busy, - writes a second, \
                    - ms a write";
        assert_eq!(text(&bare), line);
        assert_eq!(parse(line), Some(bare));
        let refused = [
            "",
            "20.0 s, 25.0 processes started a second, 2.50% of processors busy, - writes a second",
            "20.0 s, 25.0 processes started a second, 2.50% of processors busy, - writes a second, - ms \
             a write, more",
            "- s, 25.0 processes started a second, 2.50% of processors busy, - writes a second, - ms a \
             write",
            "NaN s, 25.0 processes started a second, 2.50% of processors busy, - writes a second, - ms a \
             write",
            "20.0 s, 25.0 processes started a second, 2.50 of processors busy, - writes a second, - ms a \
             write",
        ];
        for line in refused {
            assert_eq!(parse(line), None, "{line:?}");
        }
    }

    #[test]
    fn a_range_gives_the_least_and_the_greatest_of_each_field() {
        let quiet = Host {
            seconds: 20.0,
            started: 25.0,
            busy: 2.5,
            writes: Some(1100.0),
            write_ms: Some(0.98),
        };
        let loud = Host {
            seconds: 21.0,
            started: 300.0,
            busy: 90.0,
            writes: None,
            write_ms: None,
        };
        assert_eq!(
            range(&[quiet, loud]).as_deref(),
            Some(
                "2 blocks, processes started a second 25.0 to 300.0, percent of processors busy 2.50 to \
                 90.00, writes a second 1100.0 to 1100.0, ms a write 0.980 to 0.980"
            )
        );
        assert_eq!(
            range(&[loud]).as_deref(),
            Some(
                "1 blocks, processes started a second 300.0 to 300.0, percent of processors busy 90.00 to \
                 90.00, writes a second -, ms a write -"
            )
        );
        assert_eq!(range(&[]), None);
    }
}
