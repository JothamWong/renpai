use chrono::Local;
use clap::Parser;
use std::cmp::{max, min};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::ops::{Add, Div, Mul};
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;
use std::{fmt, thread};

fn log(msg: &str) {
    let ts = Local::now().format("%Y-%m-%d %H:%M:%S");
    println!("{}: {}", ts, msg);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Bytes(pub u64);

impl Bytes {
    pub fn align_down_to_page(&mut self) {
        self.0 &= !4095;
    }
}

impl fmt::Display for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut x = self.0 as f64;
        let suffix = ["", "K", "M", "G", "T"];
        let max_order = suffix.len() - 1;
        let mut order = 0;

        while x.abs() > 1024.0 && order < max_order {
            x /= 1024.0;
            order += 1;
        }

        write!(f, "{:.2}{}", x, suffix[order])
    }
}

impl FromStr for Bytes {
    type Err = io::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        let (num_str, multiplier) = match s.as_bytes().last() {
            Some(b'T') => (&s[..s.len() - 1], 1_u64 << 40),
            Some(b'G') => (&s[..s.len() - 1], 1_u64 << 30),
            Some(b'M') => (&s[..s.len() - 1], 1_u64 << 20),
            Some(b'K') => (&s[..s.len() - 1], 1_u64 << 10),
            _ if s == "max" => return Ok(Bytes(u64::MAX)),
            _ => (s, 1_u64),
        };
        let value = num_str
            .parse::<f64>()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

        Ok(Bytes((value * multiplier as f64) as u64))
    }
}

impl Add<Bytes> for Bytes {
    type Output = Self;

    fn add(self, rhs: Bytes) -> Self::Output {
        Bytes(self.0 + rhs.0)
    }
}

impl Div<u64> for Bytes {
    type Output = Self;

    fn div(self, rhs: u64) -> Self::Output {
        Bytes(self.0 / rhs)
    }
}

impl Div<Bytes> for Bytes {
    type Output = u64;
    fn div(self, rhs: Bytes) -> Self::Output {
        self.0 / rhs.0
    }
}

impl Mul<u64> for Bytes {
    type Output = Self;

    fn mul(self, rhs: u64) -> Self::Output {
        Bytes(self.0 * rhs)
    }
}

struct Cgroup {
    memory_current: std::fs::File,
    memory_high: std::fs::File,
    memory_pressure: std::fs::File,
    buffer: String,

    limit: Bytes,
    limit_min: Bytes,
    limit_max: Bytes,
}

impl Cgroup {
    pub fn new(base_path: PathBuf, limit_min: Bytes, limit_max: Bytes) -> io::Result<Self> {
        let memory_current = File::open(base_path.join("memory.current"))?;
        let memory_high = File::options().read(true).write(true).open(base_path.join("memory.high"))?;
        let memory_pressure = File::open(base_path.join("memory.pressure"))?;
        let buffer = String::new();

        Ok(Cgroup {
            memory_current,
            memory_high,
            memory_pressure,
            buffer,
            limit: Bytes(0),
            limit_min,
            limit_max,
        })
    }

    /// --- Parsing the memory pressure ---
    ///
    /// Format:
    /// some avg10=0.00 avg60=0.00 avg300=0.00 total=0
    /// full avg10=0.00 avg60=0.00 avg300=0.00 total=0
    ///
    /// We panic in these functions because if the format does not match the
    /// expected format, the user realistically cannot do anything.

    pub fn get_some_pressure_avg10(&mut self) -> io::Result<f64> {
        self.buffer.clear();
        self.memory_pressure.seek(SeekFrom::Start(0))?;
        self.memory_pressure.read_to_string(&mut self.buffer)?;
        let line = self.buffer.lines().next().unwrap_or("");
        let pressure_val = line
            .split_whitespace()
            .nth(1)
            .and_then(|kv| kv.split('=').nth(1))
            .and_then(|val| val.parse::<f64>().ok())
            .expect("unexpected memory.pressure format");
        Ok(pressure_val)
    }

    pub fn get_some_pressure_total(&mut self) -> io::Result<f64> {
        self.buffer.clear();
        self.memory_pressure.seek(SeekFrom::Start(0))?;
        self.memory_pressure.read_to_string(&mut self.buffer)?;
        let line = self.buffer.lines().next().unwrap_or("");
        let pressure_val = line
            .split_whitespace()
            .nth(4)
            .and_then(|kv| kv.split('=').nth(1))
            .and_then(|val| val.parse::<f64>().ok())
            .expect("unexpected memory.pressure format");
        Ok(pressure_val)
    }

    /// --- Pressure adjustments ---
    pub fn scale_limit(&mut self, factor: f64) -> io::Result<()> {
        let new_limit = self.limit.0 as f64 * (1.0 + factor);
        self.set_limit(Bytes(new_limit as u64))
    }

    fn set_limit(&mut self, mut limit: Bytes) -> io::Result<()> {
        if limit == Bytes(0) {
            limit = self.read_mem_current()?;
        // Handle TOCTOU on the file. Fall back to mem.current
        } else if self.read_limit()? != self.limit {
            limit = self.read_mem_current()?;
        }
        self.limit = max(self.limit_min, min(self.limit_max, limit));
        self.limit.align_down_to_page();
        write!(self.memory_high, "{}", self.limit.0)?;
        Ok(())
    }

    fn read_limit(&mut self) -> io::Result<Bytes> {
        Self::read_file(&mut self.memory_high, &mut self.buffer)?;
        self.buffer.parse::<Bytes>()
    }

    /// --- cgroupfs IO ---
    fn read_mem_current(&mut self) -> io::Result<Bytes> {
        Self::read_file(&mut self.memory_current, &mut self.buffer)?;
        self.buffer.parse::<Bytes>()
    }

    /// read_file reads the contents of file into the buffer
    fn read_file(file: &mut File, buffer: &mut String) -> io::Result<()> {
        buffer.clear();
        file.seek(SeekFrom::Start(0))?;
        file.read_to_string(buffer)?;
        Ok(())
    }
}


struct Renpai {
    cgroup: Cgroup,
    interval: i64,
    pressure: f64,
    max_probe: f64,
    max_backoff: f64,
    coeff_probe: f64,
    coeff_backoff: f64,
    last_total_pressure: f64,
    integral: f64,
    grace_ticks: i64,
}
impl Renpai {
    fn new(conf: Conf) -> io::Result<Self> {
        let mut cgroup = Cgroup::new(conf.cgroup.clone(), conf.min_size, conf.max_size)?;
        let last_total_pressure = cgroup.get_some_pressure_total()?;
        Ok(Renpai {
            cgroup,
            interval: conf.interval,
            pressure: conf.pressure,
            max_probe: conf.max_probe,
            max_backoff: conf.max_backoff,
            coeff_probe: conf.coeff_probe,
            coeff_backoff: conf.coeff_backoff,
            last_total_pressure,
            integral: 0.0,
            grace_ticks: conf.interval,
        })
    }

    fn tick(&mut self) -> io::Result<()> {
        let total_pressure = self.cgroup.get_some_pressure_total()?;
        let delta = total_pressure - self.last_total_pressure;
        self.last_total_pressure = total_pressure;
        self.integral += delta;

        log(&format!(
            "limit={} pressure={:.6} time_to_probe={:2} total={} delta={} integral={}",
            self.cgroup.read_limit()?,
            self.cgroup.get_some_pressure_avg10()?,
            self.grace_ticks,
            total_pressure,
            delta,
            self.integral
        ));

        let mut adj: f64;
        let err: f64; 
        if self.integral <= self.pressure && self.grace_ticks > 0 {
            self.grace_ticks -= 1;
            // No more grace ticks, observed pressure is below the target pressure
            // but its no biggie for the cgroup performance so we have some wiggle
            // room to lower the limit.
        } else if self.integral <= self.pressure {
            err = self.pressure / self.integral.max(1.0);
            adj = (err / self.coeff_probe).powi(2);
            adj = (adj * self.max_probe).min(self.max_probe);
            self.adjust(-adj)?;
            self.grace_ticks = self.interval - 1;
            // integral > target pressure ==> cgroup is suffering.
            // loosen the limit asap
        } else {
            err = self.integral / self.pressure;
            adj = (err / self.coeff_backoff).powi(2);
            adj = (adj * self.max_backoff).min(self.max_backoff);
            self.adjust(adj)?;
            self.grace_ticks = self.interval - 1;
        }
        Ok(())
    }

    fn adjust(&mut self, factor: f64) -> io::Result<()> {
        log(&format!("  adjust: {:.2}", factor));
        self.cgroup.scale_limit(factor)?;
        self.integral = 0.0;
        Ok(())
    }

    pub fn run(&mut self) -> io::Result<()> {
        loop {
            thread::sleep(Duration::from_secs(1));
            self.tick()?;
        }
    }
}

/// Renpai is a userspace process that monitors a cgroup.
///
/// Every interval, it samples the PSI memory stall time and accumulates
/// the delta into the integral. If the integral exceeds the targetted
/// pressure, the memory limit is loosened. Otherwise, after a grace period
/// of ticks, the limit is tightened. Adjustments scale exponentially
/// with the error between observed and target pressure, bounded by
/// `max_backoff` and `max_probe`.
/// The integral resets after each adjustment.
#[derive(Parser, Debug)]
struct Conf {
    /// Path to cgroup dir to monitor.
    cgroup: PathBuf,
    /// Minimum memory limit in bytes.
    #[arg(long, default_value_t=Bytes(100 << 20))]
    min_size: Bytes,
    /// Maximum memory limit in bytes.
    #[arg(long, default_value_t=Bytes(100 << 30))]
    max_size: Bytes,
    /// Number of grace ticks to wait before adjustment.
    #[arg(long, default_value_t = 6)]
    interval: i64,
    /// Target cumulative memory stall time in microseconds per interval.
    /// If observed pressure exceeds this, the limit is loosened.
    #[arg(long, default_value_t=10.0*1000.0)]
    pressure: f64,
    /// Maximum fraction by which the limit can be tightened in a single adjustment.
    #[arg(long, default_value_t = 0.01)]
    max_probe: f64,
    /// Maximum fraction by which the limit can be loosened in a single adjustment.
    #[arg(long, default_value_t = 1.0)]
    max_backoff: f64,
    /// Probe sensitivity coefficient. The tightening adjustment reaches `max_probe` when
    /// observed pressure is `1/coeff_probe` of target pressure.
    #[arg(long, default_value_t = 10.0)]
    coeff_probe: f64,
    /// Backoff sensitivity coefficient. The loosening adjustment reaches `max_backoff`
    /// when observed pressure is `coeff_backoff` times the target pressure.
    #[arg(long, default_value_t = 20.0)]
    coeff_backoff: f64,
}

fn main() -> io::Result<()> {
    let conf = Conf::parse();
    println!("Configuration: {:#?}", conf);

    let mut renpai: Renpai = Renpai::new(conf)?;
    renpai.run()?;
    Ok(())
}
