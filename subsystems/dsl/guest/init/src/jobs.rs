//! When each distribution's jobs start ([`HOST_IDLE_JOBS`]): while nobody uses the host, once in
//! the time their own timers have.
//!
//! When a job last started is the time of an empty file on the user's disk, outside what the
//! distribution sees. A job is asked for by a file of its name in the distribution's [`JOBS`],
//! for which its systemd waits. Whether it runs at all is for the user to say, by its timer: one
//! that is disabled or masked when the time comes is not asked for.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::units::{Job, HOST_IDLE_JOBS, JOBS};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// How late a job may be before it no longer waits for the host to be idle: some hosts never say
/// that they are.
pub const TOO_LATE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Where a unit that is masked leads to.
const NOTHING: &str = "/dev/null";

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

    /// Whether the distribution has `job`, turned on and not masked.
    fn has(&self, job: &Job) -> bool {
        let unit =
            |folder: &str, unit: &str| self.root.join(folder).join("systemd/system").join(unit);
        let service = format!("{}.service", job.name);
        let timer = format!("{}.timer", job.name);
        let mut folders = ["usr/lib", "etc"].iter();
        folders
            .clone()
            .any(|folder| unit(folder, &service).is_file())
            && folders.any(|folder| {
                let link = unit(folder, "timers.target.wants").join(&timer);
                fs::read_link(link).is_ok_and(|to| to != Path::new(NOTHING))
            })
            && !["etc", "run"].iter().any(|folder| {
                let units = [unit(folder, &service), unit(folder, &timer)];
                units.iter().any(|unit| is_mask(unit))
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

/// Whether systemd takes the file at `path` for a mask.
fn is_mask(path: &Path) -> bool {
    match fs::read_link(path) {
        Ok(to) => to == Path::new(NOTHING),
        Err(_) => fs::metadata(path).is_ok_and(|file| file.is_file() && file.len() == 0),
    }
}

/// Asks for the jobs of every distribution whose time has come and passed by `late`, and gives
/// how long it is until the next one's has.
pub fn ask(places: &[Place], now: SystemTime, late: Duration) -> Option<Duration> {
    places.iter().filter_map(|place| place.ask(now, late)).min()
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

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

    /// A distribution that has the services in `units`, each with its timer on.
    fn place(name: &str, units: &[&str]) -> (PathBuf, [Place; 1]) {
        let base = std::env::temp_dir().join(format!("dsl-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("root");
        let own = root.join("etc/systemd/system");
        let publishers = root.join("usr/lib/systemd/system");
        fs::create_dir_all(own.join("timers.target.wants")).unwrap();
        fs::create_dir_all(&publishers).unwrap();
        for unit in units {
            fs::write(publishers.join(format!("{unit}.service")), "[Service]\n").unwrap();
            let link = own.join(format!("timers.target.wants/{unit}.timer"));
            symlink(format!("/usr/lib/systemd/system/{unit}.timer"), link).unwrap();
        }
        let started = base.join("jobs");
        (base, [Place { root, started }])
    }

    #[test]
    fn l_nfr1_a_job_starts_once_in_its_time_while_the_host_is_idle() {
        let (base, places) = place("jobs", &["man-db", "fstrim"]);
        let root = base.join("root");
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

    #[test]
    fn l_nfr1_a_job_whose_timer_the_user_turned_off_does_not_start() {
        let jobs = ["apt-daily", "logrotate", "man-db", "motd-news"];
        let (base, places) = place("jobs-off", &jobs);
        let root = base.join("root");
        let units = root.join("etc/systemd/system");
        let at = |day: u32| SystemTime::UNIX_EPOCH + DAY * (20_000 + day);
        let ask = |day| {
            ask(&places, at(day), Duration::ZERO);
            asked(&root)
        };
        assert!(ask(0).is_empty());
        // What `systemctl disable apt-daily.timer` and `mask` of a timer and of a service leave.
        let link = units.join("timers.target.wants/apt-daily.timer");
        fs::remove_file(&link).unwrap();
        for unit in ["man-db.timer", "motd-news.service"] {
            symlink("/dev/null", units.join(unit)).unwrap();
        }
        assert_eq!(ask(1), ["logrotate.service"]);
        // And `enable` and `unmask`.
        symlink("/usr/lib/systemd/system/apt-daily.timer", &link).unwrap();
        fs::remove_file(units.join("man-db.timer")).unwrap();
        assert_eq!(
            ask(2),
            ["apt-daily.service", "logrotate.service", "man-db.service"]
        );
        fs::remove_dir_all(&base).unwrap();
    }
}
