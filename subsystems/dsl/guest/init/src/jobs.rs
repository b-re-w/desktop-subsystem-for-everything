//! When each distribution's jobs start ([`HOST_IDLE_JOBS`]): while nobody uses the host, once in
//! the time their own timers have.
//!
//! When a job last started is the time of an empty file on the user's disk, outside what the
//! distribution sees. A job is asked for by a file of its name in the distribution's [`JOBS`],
//! for which its systemd waits.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use crate::units::{Job, HOST_IDLE_JOBS, JOBS};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// How late a job may be before it no longer waits for the host to be idle: some hosts never say
/// that they are.
pub const TOO_LATE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// A distribution that runs.
pub struct Place {
    /// Its root.
    pub root: PathBuf,
    /// The folder of the files whose times say when each job last started.
    pub started: PathBuf,
}

impl Place {
    /// Asks for each job whose time has come and passed by `late`, and gives how long it is until
    /// the next one's has.
    fn ask(&self, now: SystemTime, late: Duration) -> Option<Duration> {
        let jobs = HOST_IDLE_JOBS.iter().filter(|job| self.has(job));
        jobs.filter_map(|job| match self.ask_for(job, now, late) {
            Ok(left) => Some(left),
            Err(error) => {
                eprintln!("dsl-init: {}: {error}", job.name);
                None
            }
        })
        .min()
    }

    fn has(&self, job: &Job) -> bool {
        ["usr/lib", "etc"].iter().any(|folder| {
            let unit = format!("{folder}/systemd/system/{}.service", job.name);
            self.root.join(unit).is_file()
        })
    }

    fn ask_for(&self, job: &Job, now: SystemTime, late: Duration) -> io::Result<Duration> {
        let wait = DAY * job.days + late;
        let stamp = self.started.join(job.name);
        // One that never started waits as long as after a start, and so does one that started
        // later than now: the clock was set back.
        let since = match fs::metadata(&stamp).and_then(|file| file.modified()) {
            Ok(last) => now.duration_since(last).ok(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        if let Some(since) = since {
            if since < wait {
                return Ok(wait - since);
            }
            let asked = self.root.join(JOBS.trim_start_matches('/'));
            fs::create_dir_all(&asked)?;
            fs::write(asked.join(format!("{}.service", job.name)), "")?;
        }
        fs::create_dir_all(&self.started)?;
        fs::File::create(&stamp)?.set_modified(now)?;
        Ok(wait)
    }
}

/// Asks for the jobs of every distribution whose time has come and passed by `late`, and gives
/// how long it is until the next one's has.
pub fn ask(places: &[Place], now: SystemTime, late: Duration) -> Option<Duration> {
    places.iter().filter_map(|place| place.ask(now, late)).min()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn asked(root: &Path) -> Vec<String> {
        let folder = root.join("run/dsl/jobs");
        let files = fs::read_dir(&folder).into_iter().flatten();
        let mut names: Vec<String> = files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        let _ = fs::remove_dir_all(folder);
        names.sort();
        names
    }

    #[test]
    fn l_nfr1_a_job_starts_once_in_its_time_while_the_host_is_idle() {
        let base = std::env::temp_dir().join(format!("dsl-jobs-{}", std::process::id()));
        let root = base.join("root");
        let units = root.join("usr/lib/systemd/system");
        fs::create_dir_all(&units).unwrap();
        for unit in ["man-db.service", "fstrim.service"] {
            fs::write(units.join(unit), "").unwrap();
        }
        let places = [Place {
            root: root.clone(),
            started: base.join("jobs"),
        }];
        let start = SystemTime::UNIX_EPOCH + DAY * 20_000;
        let none = Duration::ZERO;
        // A new distribution has nothing to do yet.
        assert_eq!(ask(&places, start, none), Some(DAY));
        assert!(asked(&root).is_empty());
        assert_eq!(ask(&places, start + DAY, none), Some(DAY));
        assert_eq!(asked(&root), ["man-db.service"]);
        assert_eq!(ask(&places, start + DAY * 3 / 2, none), Some(DAY / 2));
        assert!(asked(&root).is_empty());
        // Of a host that never says it is idle, the ones that are a week late start.
        ask(&places, start + DAY * 8, TOO_LATE);
        assert!(asked(&root).is_empty());
        ask(&places, start + DAY * 9, TOO_LATE);
        assert_eq!(asked(&root), ["man-db.service"]);
        // The clock was set back.
        ask(&places, start - DAY, none);
        assert!(asked(&root).is_empty());
        fs::remove_dir_all(&base).unwrap();
    }
}
