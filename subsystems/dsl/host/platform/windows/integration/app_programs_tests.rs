use super::*;

#[derive(Default)]
struct Kept {
    made: BTreeMap<Key, Shows>,
    /// Each request, and each time the service was reached.
    asked: Vec<String>,
}

#[derive(Default)]
struct World {
    kept: Mutex<Kept>,
    /// Held while the service is to take its time.
    slow: Mutex<()>,
    absent: bool,
}

struct Fake(Arc<World>);

impl Files for Fake {
    fn made(&self, app: &Key, shows: &Shows) -> Option<Programs> {
        let kept = lock(&self.0.kept);
        let is = kept.made.get(app) == Some(shows);
        let program = |folder: &str| PathBuf::from(format!("{folder}{}.exe", shows.label));
        is.then(|| Programs {
            window: program(""),
            process: program("process/"),
            group: program("group/"),
            icon: String::new(),
        })
    }

    fn all(&self) -> BTreeSet<Key> {
        lock(&self.0.kept).made.keys().cloned().collect()
    }

    fn icons(&self, _: &Key) -> (Vec<u8>, Vec<u8>) {
        (b"a picture".to_vec(), b"a small one".to_vec())
    }

    fn service(&self) -> Result<Box<dyn Service>, String> {
        lock(&self.0.kept).asked.push("connects".into());
        match self.0.absent {
            true => Err("there is no such service".into()),
            false => Ok(Box::new(Fake(Arc::clone(&self.0)))),
        }
    }
}

impl Service for Fake {
    fn show(&mut self, app: &Key, shows: Shows) -> Result<Vec<String>, String> {
        drop(lock(&self.0.slow));
        let mut kept = lock(&self.0.kept);
        kept.asked.push(format!("show {}", app.1));
        kept.made.insert(app.clone(), shows);
        Ok(Vec::new())
    }

    fn keep(&mut self, distribution: &str, apps: Vec<String>) -> Result<Vec<String>, String> {
        let mut kept = lock(&self.0.kept);
        kept.asked
            .push(format!("keep {distribution} {}", apps.join(",")));
        kept.made
            .retain(|(of, app), _| of != distribution || apps.contains(app));
        Ok(Vec::new())
    }
}

fn key(app: &str) -> Key {
    ("ubuntu".to_owned(), app.to_owned())
}

fn told(apps: &[(&str, &str)], installed: &[&str]) -> Told {
    Told {
        labels: (apps.iter())
            .map(|(app, label)| (key(app), (*label).to_owned()))
            .collect(),
        distributions: ["ubuntu".to_owned()].into(),
        installed: installed.iter().map(|app| key(app)).collect(),
        whole: false,
    }
}

fn programs(world: &Arc<World>, wait: Duration, told: Told) -> Arc<AppPrograms> {
    let none = || Err(std::io::Error::other("there is no container here"));
    let groups = Groups::new(Box::new(none));
    AppPrograms::with(Box::new(Fake(Arc::clone(world))), groups, wait, told)
}

fn asked(world: &World) -> Vec<String> {
    lock(&world.kept).asked.clone()
}

/// Until the thread that does the jobs is done with them.
fn done(programs: &AppPrograms) {
    while lock(&programs.state).works {
        std::thread::yield_now();
    }
}

const LONG: Duration = Duration::from_secs(30);

#[test]
fn l_fr28_the_first_process_of_an_app_has_its_program_made_and_the_next_asks_nobody() {
    let world = Arc::new(World::default());
    let programs = programs(&world, LONG, told(&[("calc", "계산기")], &[]));
    let mut runs = BTreeSet::new();
    let mut wants = || programs.answer(Said::Wants("ubuntu/calc".into()), &mut runs);
    let (first, next) = (wants(), wants());
    assert_eq!(first.program, "process/계산기.exe");
    // Without a process that they are children of, they are shown one by one.
    assert_eq!(first.parent, 0);
    assert!(first.why.contains("there is no container here"));
    assert_eq!(next.program, first.program);
    assert_ne!(next.number, first.number);
    assert_eq!(asked(&world), ["connects", "show calc"]);
}

#[test]
fn l_fr28_an_app_that_the_user_installs_has_its_program_before_it_runs() {
    let world = Arc::new(World::default());
    let programs = programs(&world, LONG, told(&[("calc", "Calculator")], &[]));
    programs.told(told(&[("calc", "Calculator"), ("vlc", "VLC")], &["vlc"]));
    done(&programs);
    assert_eq!(asked(&world), ["connects", "show vlc"]);
}

#[test]
fn l_fr28_the_programs_of_an_app_that_is_removed_go_and_the_others_stay() {
    let world = Arc::new(World::default());
    let all = [("calc", "Calculator"), ("vlc", "VLC"), ("files", "Files")];
    let programs = programs(&world, LONG, told(&all, &[]));
    for app in ["ubuntu/calc", "ubuntu/vlc"] {
        programs.programs(app).unwrap();
    }
    programs.told(told(&[("calc", "Calculator"), ("files", "Files")], &[]));
    done(&programs);
    assert_eq!(asked(&world).last().unwrap(), "keep ubuntu calc");
    // Nothing of what is gone has a program: the service is not even started.
    let before = asked(&world).len();
    programs.told(told(&[("calc", "Calculator")], &[]));
    done(&programs);
    assert_eq!(asked(&world).len(), before);
    // The distribution is gone with all of them.
    programs.told(Told::default());
    done(&programs);
    assert_eq!(asked(&world).last().unwrap(), "keep ubuntu ");
}

#[test]
fn l_fr28_an_app_runs_without_the_service_and_is_not_held_up() {
    let world = Arc::new(World {
        absent: true,
        ..World::default()
    });
    let programs = programs(&world, LONG, told(&[("calc", "Calculator")], &[]));
    let began = Instant::now();
    for _ in 0..2 {
        let mut runs = BTreeSet::new();
        let answer = programs.answer(Said::Wants("ubuntu/calc".into()), &mut runs);
        assert!(runs.is_empty());
        assert_eq!(answer.program, "");
        assert_eq!(answer.why, "there is no such service");
    }
    assert!(began.elapsed() < LONG);
    assert_eq!(asked(&world), ["connects"], "it is asked for once");
}

/// A service that takes too long holds up one app, once.
#[test]
fn l_fr28_after_one_app_waited_in_vain_none_waits_again() {
    let world = Arc::new(World::default());
    let apps = [("calc", "Calculator"), ("files", "Files")];
    let programs = programs(&world, Duration::from_millis(50), told(&apps, &[]));
    let slow = lock(&world.slow);
    assert!(programs.programs("ubuntu/calc").is_err());
    let waited = {
        let state = lock(&programs.state);
        assert!(state.late);
        drop(state);
        let began = Instant::now();
        assert!(programs.programs("ubuntu/files").is_err());
        assert!(programs.programs("ubuntu/unknown").is_err());
        began.elapsed()
    };
    assert!(waited < LONG);
    drop(slow);
    done(&programs);
    // Both were made meanwhile, and are there the next time.
    assert!(programs.programs("ubuntu/calc").is_ok());
    assert!(programs.programs("ubuntu/files").is_ok());
}

/// The guest tells the kernel of an app right after it told the host, which makes its entries first.
#[test]
fn l_fr28_an_app_that_starts_before_the_menu_has_it_waits_for_its_name() {
    let world = Arc::new(World::default());
    let programs = programs(&world, LONG, told(&[], &[]));
    let own = Arc::clone(&programs);
    let waits = std::thread::spawn(move || own.programs("ubuntu/calc"));
    programs.told(told(&[("calc", "Calculator")], &[]));
    let made = waits.join().unwrap().unwrap();
    assert_eq!(made.window, Path::new("Calculator.exe"));
}

#[test]
fn l_fr28_another_name_makes_the_program_anew() {
    let world = Arc::new(World::default());
    let programs = programs(&world, LONG, told(&[("calc", "Calculator")], &[]));
    programs.programs("ubuntu/calc").unwrap();
    programs.told(told(&[("calc", "계산기")], &[]));
    let made = programs.programs("ubuntu/calc").unwrap();
    assert_eq!(made.window, Path::new("계산기.exe"));
}

#[test]
fn l_fr28_the_kernels_name_of_an_app_is_the_services_key() {
    let name = dsl_integration_protocol::program_name("ubuntu-26.04", "org.x.desktop");
    assert_eq!(name, app_key("ubuntu-26.04", "org.x.desktop"));
    assert_eq!(short(&"가".repeat(100)).len(), 255);
}

#[test]
fn l_fr28_a_window_runs_from_the_program_of_its_app_once_that_is_there() {
    let world = Arc::new(World::default());
    let apps = [("org.x.Calc.desktop", "Calculator")];
    let programs = programs(&world, LONG, told(&apps, &[]));
    let desktop = desktop_id("ubuntu", "org.x.Calc.desktop");
    // It is shown at once, by the program of every window.
    assert!(programs.window_opens(&desktop).is_err());
    assert!(asked(&world).is_empty());
    programs.programs("ubuntu/org.x.Calc.desktop").unwrap();
    let window = programs.window_opens(&desktop).unwrap();
    assert_eq!(window.program, Path::new("Calculator.exe"));
    assert_eq!(window.name, "ubuntu/org.x.Calc.desktop");
    assert!(programs.window_opens("dsl.ubuntu.other").is_err());
}

/// The user's own state and one for a test may both have an `ubuntu-26.04`.
#[test]
fn l_fr28_two_states_of_a_user_leave_each_others_programs_alone() {
    let (own, test) = (Path::new(r"C:\own"), Path::new(r"D:\test"));
    let mine = Systems::of(own, Some(own));
    let others = Systems::of(test, Some(own));
    let id = "ubuntu-26.04";
    assert_eq!(mine.name(id), id);
    assert_ne!(others.name(id), id);
    assert!(dsx_apps::admin::is_app_key(&app_key(&others.name(id), "x")));
    for systems in [&mine, &others] {
        assert_eq!(systems.distribution(&systems.name(id)).as_deref(), Some(id));
    }
    assert_eq!(mine.distribution(&others.name(id)), None);
    assert_eq!(others.distribution(&mine.name(id)), None);
    let third = Systems::of(Path::new(r"D:\third"), Some(own));
    assert_eq!(third.distribution(&others.name(id)), None);
}
