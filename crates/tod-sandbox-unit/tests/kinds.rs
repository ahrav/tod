#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod support;

use std::fs::{self, File, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::compute::{Compute, Instance};
use tod_core::ports::sandbox::{Presence, ResourceHandle, Sandbox, Submitted};
use tod_sandbox_unit::UnitDirectory;

use support::{Case, EARLY, UNTIL, V1, job, kind_of, make_private, provisioned, task};

const PARTS: [&str; 3] = ["instances", "jobs", "scratch"];
const UNAVAILABLE: Result<(), PortErrorKind> = Err(PortErrorKind::Unavailable);

fn opened(case: &Case) -> Result<(), PortErrorKind> {
    kind_of(UnitDirectory::open(case.root())).map(drop)
}

#[test]
fn a_link_in_the_place_of_a_name_is_followed_by_no_read() {
    let (case, unit, instance) = provisioned("links");
    let id = job(1);
    assert_eq!(unit.submit(instance, id, V1), Ok(Submitted::New));
    case.append_log(id, b"output");
    assert_eq!(unit.sweep(EARLY).expect("a pass").len(), 1);

    let held = || kind_of(unit.held(task(1))).map(drop);
    let swept = || kind_of(unit.sweep(EARLY)).map(drop);
    let sent = || kind_of(unit.sent(id));
    let logged = || kind_of(unit.log(id, 0, 16)).map(drop);
    let probed = || match unit.probe(ResourceHandle::Job(id)) {
        Presence::Unknown => UNAVAILABLE,
        Presence::Live | Presence::Gone => Ok(()),
    };
    type Call<'a> = &'a dyn Fn() -> Result<(), PortErrorKind>;
    let numbered = case.root().join("instances/1");
    let rows: [(_, &[Call]); 7] = [
        (
            case.root().join("instances"),
            &[&held, &swept, &logged, &probed],
        ),
        (numbered.clone(), &[&held, &swept, &logged, &probed]),
        (numbered.join("record"), &[&held, &swept]),
        (
            case.root().join("jobs").join(id.to_string()),
            &[&swept, &sent, &logged, &probed],
        ),
        (case.job_file(id, "job"), &[&logged, &probed]),
        (case.job_file(id, "log"), &[&logged]),
        (case.job_file(id, "result"), &[&swept, &sent]),
    ];
    for (path, calls) in rows {
        let target = case.move_behind_a_link(&path);
        for (place, call) in calls.iter().enumerate() {
            assert_eq!(call(), UNAVAILABLE, "{path:?}, call {place}");
        }
        fs::remove_file(&path).expect("remove the link");
        fs::rename(target, &path).expect("move the name back");
    }
    assert!(!case.job_file(id, "sent").exists());
    assert_eq!([held(), swept(), logged(), probed()], [Ok(()); 4]);
    assert_eq!(sent(), Ok(()));
    case.finish();
}

#[test]
fn a_mark_of_another_kind_is_no_mark_and_a_link_there_keeps_its_target() {
    let (case, unit, instance) = provisioned("marks");
    let id = job(1);
    assert_eq!(unit.submit(instance, id, V1), Ok(Submitted::New));
    assert_eq!(unit.sweep(EARLY).expect("a pass").len(), 1);
    let outside = case.root().join("outside");
    let sent = case.job_file(id, "sent");
    symlink(&outside, &sent).expect("link the mark");
    let refused = || {
        assert_eq!(kind_of(unit.sent(id)), UNAVAILABLE);
        assert_eq!(kind_of(unit.sweep(EARLY)).map(drop), UNAVAILABLE);
    };
    refused();
    assert!(!outside.exists(), "sent makes no target");
    fs::write(&outside, b"kept").expect("write the target");
    refused();
    assert_eq!(fs::read(&outside).expect("read the target"), b"kept");
    fs::remove_file(&sent).expect("remove the link");
    assert_eq!([unit.sent(id), unit.sent(id)], [Ok(()), Ok(())]);

    let ended = case.root().join("instances/1/ended");
    fs::create_dir(&ended).expect("put a directory in the place of the mark");
    assert_eq!(kind_of(unit.held(task(1))).map(drop), UNAVAILABLE);
    assert_eq!(kind_of(unit.release(instance)), UNAVAILABLE);
    case.finish();
}

#[test]
fn open_refuses_a_standing_part_that_is_no_private_directory() {
    let case = Case::new("standing");
    case.open();
    for name in PARTS {
        let part = case.root().join(name);
        for mode in [0o710, 0o701] {
            fs::set_permissions(&part, Permissions::from_mode(mode)).expect("loosen the part");
            assert_eq!(opened(&case), UNAVAILABLE, "{name} {mode:o}");
        }
        fs::set_permissions(&part, Permissions::from_mode(0o700)).expect("close the part");
        let target = case.move_behind_a_link(&part);
        assert_eq!(opened(&case), UNAVAILABLE, "{name} as a link");
        fs::remove_file(&part).expect("remove the link");
        File::create(&part).expect("put a file in the place of the part");
        fs::set_permissions(&part, Permissions::from_mode(0o600)).expect("close the file");
        assert_eq!(opened(&case), UNAVAILABLE, "{name} as a file");
        let error = UnitDirectory::open(case.root()).expect_err("a file is refused");
        assert!(error.detail().contains(name), "{error:?} names {name}");
        fs::remove_file(&part).expect("remove the file");
        fs::rename(target, &part).expect("move the part back");
        assert_eq!(opened(&case), Ok(()), "{name} as it was made");
    }
    case.finish();
}

#[test]
fn open_refuses_a_root_that_is_no_private_directory() {
    let case = Case::new("root");
    let root = case.root();
    let loosened = |bits: u32| {
        let mode = Permissions::from_mode(0o700 | bits);
        fs::set_permissions(&root, mode)
    };
    for bits in [0o020, 0o002, 0o010, 0o001] {
        loosened(bits).expect("loosen the root");
        assert_eq!(opened(&case), UNAVAILABLE, "{bits:o}");
        let made = fs::read_dir(&root).expect("list the root").count();
        assert_eq!(made, 0, "a refused root gains no part");
    }
    loosened(0).expect("close the root");
    case.open();
    for bits in [0o020, 0o002] {
        loosened(bits).expect("loosen the root of three private parts");
        assert_eq!(opened(&case), UNAVAILABLE, "{bits:o}");
    }
    loosened(0).expect("close the root");

    let target = case.move_behind_a_link(&root);
    let slashed = format!("{}/", root.display());
    assert_eq!(opened(&case), UNAVAILABLE, "a link");
    let through = kind_of(UnitDirectory::open(slashed.as_str())).map(drop);
    assert_eq!(through, UNAVAILABLE, "a link and a separator");
    fs::remove_file(&root).expect("remove the link");
    fs::rename(target, &root).expect("move the root back");
    UnitDirectory::open(slashed).expect("a separator behind a private root");
    case.finish();
}

#[test]
fn open_makes_no_lost_part_again_and_completes_a_root_that_a_kill_left() {
    let (case, unit, instance) = provisioned("lost");
    assert_eq!(unit.submit(instance, job(1), V1), Ok(Submitted::New));
    for name in ["instances", "jobs"] {
        let part = case.root().join(name);
        case.reach_of(&part, false);
        assert_eq!(opened(&case), UNAVAILABLE, "{name} is lost");
        assert!(!part.exists(), "open makes no second {name}");
        case.reach_of(&part, true);
    }
    let [jobs, scratch] = ["jobs", "scratch"].map(|name| case.root().join(name));
    fs::remove_dir(&scratch).expect("scratch is empty behind a call");
    case.reach_of(&jobs, false);
    assert_eq!(opened(&case), UNAVAILABLE, "an instance tells the loss");
    assert!(!jobs.exists() && !scratch.exists(), "open makes neither");
    case.reach_of(&jobs, true);
    let fresh = case.open();
    assert!(scratch.exists(), "scratch alone is made again");
    assert_eq!(fresh.submit(instance, job(1), V1), Ok(Submitted::Duplicate));
    assert_eq!(fresh.provision(task(1), UNTIL), Ok(Instance::new(2)));
    case.finish();

    for alone in ["jobs", "scratch"] {
        let case = Case::new("alone");
        make_private(&case.root().join(alone));
        assert_eq!(opened(&case), UNAVAILABLE, "{alone} alone");
        let made = fs::read_dir(case.root()).expect("list the root").count();
        assert_eq!(made, 1, "open makes no part beside {alone}");
        case.finish();
    }

    for made in 0..PARTS.len() {
        let case = Case::new("partly");
        for name in &PARTS[..made] {
            make_private(&case.root().join(name));
        }
        let unit = case.open();
        assert_eq!(unit.provision(task(1), UNTIL), Ok(Instance::new(1)));
        case.finish();
    }
}

#[test]
fn open_makes_no_lost_jobs_again_beside_a_scratch_that_links_to_no_target() {
    let case = Case::new("lost-jobs");
    case.open();
    let [jobs, scratch] = ["jobs", "scratch"].map(|name| case.root().join(name));
    fs::remove_dir(&jobs).expect("jobs is empty behind a first open");
    fs::remove_dir(&scratch).expect("scratch is empty behind a first open");
    symlink(case.root().join("absent"), &scratch).expect("link scratch to no target");
    assert_eq!(opened(&case), UNAVAILABLE);
    assert!(!jobs.exists(), "open makes no second jobs");
    case.finish();
}

#[test]
fn open_makes_no_lost_instances_again_beside_a_jobs_that_links_to_no_target() {
    let case = Case::new("lost-instances");
    case.open();
    let [instances, jobs, scratch] = PARTS.map(|name| case.root().join(name));
    for part in [&instances, &jobs, &scratch] {
        fs::remove_dir(part).expect("each part is empty behind a first open");
    }
    symlink(case.root().join("absent"), &jobs).expect("link jobs to no target");
    assert_eq!(opened(&case), UNAVAILABLE);
    assert!(!instances.exists(), "open makes no second instances");
    case.finish();
}

#[test]
fn open_names_a_root_that_others_reach_ahead_of_a_part_that_it_lost() {
    let case = Case::new("root-first");
    case.open();
    let root = case.root();
    fs::remove_dir(root.join("jobs")).expect("jobs is empty behind a first open");
    fs::set_permissions(&root, Permissions::from_mode(0o750)).expect("loosen the root");
    let error = UnitDirectory::open(case.root()).expect_err("open is refused");
    assert!(
        error.detail().contains("the root"),
        "{error:?} names the root"
    );
    case.finish();
}

#[test]
fn open_refuses_each_bit_of_a_group_or_of_others_on_the_root_and_on_each_part() {
    let case = Case::new("bits");
    case.open();
    let parts = PARTS.map(|name| case.root().join(name));
    for dir in parts.into_iter().chain([case.root()]) {
        for bit in [0o040, 0o020, 0o010, 0o004, 0o002, 0o001] {
            let loose = Permissions::from_mode(0o700 | bit);
            fs::set_permissions(&dir, loose).expect("loosen the directory");
            assert_eq!(opened(&case), UNAVAILABLE, "{dir:?} {bit:o}");
        }
        fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("close the directory");
        assert_eq!(opened(&case), Ok(()), "{dir:?} as it was made");
    }
    case.finish();
}

#[test]
fn open_makes_no_part_behind_a_part_that_it_refuses() {
    for refused in 0..PARTS.len() {
        let case = Case::new("behind");
        for name in &PARTS[..=refused] {
            make_private(&case.root().join(name));
        }
        let loose = case.root().join(PARTS[refused]);
        fs::set_permissions(&loose, Permissions::from_mode(0o710)).expect("loosen the part");
        assert_eq!(opened(&case), UNAVAILABLE, "{}", PARTS[refused]);
        let stand = fs::read_dir(case.root()).expect("list the root").count();
        assert_eq!(stand, refused + 1, "no part behind {}", PARTS[refused]);
        case.finish();
    }
}

#[test]
fn a_refused_open_names_the_root_or_the_lost_part_and_what_stands_behind_it() {
    let case = Case::new("named");
    let unit = case.open();
    let names = |words: [&str; 2]| {
        let error = UnitDirectory::open(case.root()).expect_err("open is refused");
        for word in words {
            assert!(error.detail().contains(word), "{error:?} names {word}");
        }
    };
    let root = case.root();
    fs::set_permissions(&root, Permissions::from_mode(0o750)).expect("loosen the root");
    names(["open the directory", "the root"]);
    fs::set_permissions(&root, Permissions::from_mode(0o700)).expect("close the root");

    let [instances, jobs, scratch] = PARTS.map(|name| root.join(name));
    case.reach_of(&jobs, false);
    names(["jobs", "scratch"]);
    case.reach_of(&jobs, true);
    case.reach_of(&instances, false);
    names(["instances", "jobs"]);
    case.reach_of(&instances, true);

    assert_eq!(unit.provision(task(1), UNTIL), Ok(Instance::new(1)));
    fs::remove_dir(&scratch).expect("scratch is empty behind a call");
    case.reach_of(&jobs, false);
    names(["jobs", "an issued instance"]);
    case.reach_of(&jobs, true);
    case.open();
    case.finish();
}
