use launcher_instance::*;
use std::time::Instant;

fn manager(dir: &tempfile::TempDir) -> InstanceManager {
    InstanceManager::open(dir.path().join("instances"), &dir.path().join("launcher.db")).unwrap()
}

#[test]
fn create_list_search_sort() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    m.create("Survival", "1.21.4", Loader::Vanilla).unwrap();
    m.create("Old School", "1.8.9", Loader::Vanilla).unwrap();
    let modded = m.create("Create Mod 100%", "1.20.1", Loader::Fabric { version: "0.16.9".into() }).unwrap();
    m.update(&modded.config.id, |c| {
        c.favorite = true;
        c.category = Some("Modded".into());
    })
    .unwrap();

    let all = m.list(&ListQuery::default()).unwrap();
    assert_eq!(all.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Create Mod 100%", "Old School", "Survival"]);

    let q = |search: &str| m.list(&ListQuery { search: search.into(), ..Default::default() }).unwrap().len();
    assert_eq!(q("surv"), 1);
    assert_eq!(q("1.8"), 1);
    assert_eq!(q("fabric"), 1);
    assert_eq!(q("100%"), 1);
    assert_eq!(q("%"), 1, "LIKE wildcards are escaped");

    let favs = m.list(&ListQuery { favorites_only: true, ..Default::default() }).unwrap();
    assert_eq!(favs.len(), 1);
    assert_eq!(m.categories().unwrap(), ["Modded"]);

    let by_version = m.list(&ListQuery { sort: SortBy::Version, ..Default::default() }).unwrap();
    assert_eq!(by_version.iter().map(|i| i.game_version.as_str()).collect::<Vec<_>>(), ["1.21.4", "1.20.1", "1.8.9"]);
}

#[test]
fn names_folders_and_rename() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    let a = m.create("My: World?", "1.21.4", Loader::Vanilla).unwrap();
    let b = m.create("My: World?", "1.21.4", Loader::Vanilla).unwrap();
    assert_ne!(a.dir, b.dir);
    assert!(a.game_dir().is_dir());
    assert!(m.create("   ", "1.21.4", Loader::Vanilla).is_err());

    let renamed = m.update(&a.config.id, |c| c.name = "New Name".into()).unwrap();
    assert_eq!(renamed.dir, a.dir, "rename keeps the folder");
    assert_eq!(m.get(&a.config.id).unwrap().config.name, "New Name");
}

#[test]
fn clone_delete_and_play_time() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    let a = m.create("Base", "1.21.4", Loader::Vanilla).unwrap();
    std::fs::create_dir_all(a.game_dir().join("saves/World")).unwrap();
    std::fs::write(a.game_dir().join("saves/World/level.dat"), b"x").unwrap();
    std::fs::create_dir_all(a.game_dir().join("logs")).unwrap();
    std::fs::write(a.game_dir().join("logs/latest.log"), b"log").unwrap();
    std::fs::create_dir_all(a.game_dir().join("mods")).unwrap();
    std::fs::write(a.game_dir().join("mods/a.jar"), b"").unwrap();
    std::fs::write(a.game_dir().join("mods/b.jar.disabled"), b"").unwrap();
    m.record_play(&a.config.id, 1000, 60).unwrap();

    let c = m.clone_instance(&a.config.id, "Copy").unwrap();
    assert_ne!(c.config.id, a.config.id);
    assert!(c.game_dir().join("saves/World/level.dat").exists());
    assert!(!c.game_dir().join("logs").exists());
    assert_eq!(c.config.play_time_secs, 0);
    assert_eq!(c.mod_count(), 2);

    let base = m.list(&ListQuery { search: "base".into(), ..Default::default() }).unwrap();
    assert_eq!(base[0].mod_count, 2);
    assert_eq!(base[0].play_time_secs, 60);
    assert_eq!(base[0].last_played, Some(1000));

    // A read-only file must not stop it.
    let ro = a.game_dir().join("mods/a.jar");
    let mut perm = std::fs::metadata(&ro).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&ro, perm).unwrap();
    m.delete(&a.config.id).unwrap();
    // Nothing is left anywhere: only the copy and the index remain.
    assert!(!a.dir.exists());
    let left: Vec<_> = std::fs::read_dir(m.root()).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(left, vec![c.dir.clone()]);
    assert!(!dir.path().join("trash").exists());
    assert!(matches!(m.get(&a.config.id), Err(InstanceError::NotFound(_))));
}

#[test]
fn sync_picks_up_outside_changes() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    let a = m.create("A", "1.21.4", Loader::Vanilla).unwrap();
    // Edited by hand.
    let mut cfg: InstanceConfig = serde_json::from_slice(&std::fs::read(a.dir.join(CONFIG_FILE)).unwrap()).unwrap();
    cfg.name = "Edited".into();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(a.dir.join(CONFIG_FILE), serde_json::to_vec(&cfg).unwrap()).unwrap();
    // Copied by hand (same id) -> skipped, not duplicated.
    let copy = dir.path().join("instances/Copied");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::copy(a.dir.join(CONFIG_FILE), copy.join(CONFIG_FILE)).unwrap();

    let stats = m.sync().unwrap();
    assert!(stats.updated >= 1);
    let list = m.list(&ListQuery::default()).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "Edited");

    std::fs::remove_dir_all(&a.dir).unwrap();
    std::fs::remove_dir_all(&copy).unwrap();
    assert_eq!(m.sync().unwrap().removed, 1);
    assert!(m.list(&ListQuery::default()).unwrap().is_empty());
}

#[test]
fn index_is_rebuilt_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    {
        let m = manager(&dir);
        m.create("Kept", "1.21.4", Loader::Vanilla).unwrap();
    }
    std::fs::remove_file(dir.path().join("launcher.db")).unwrap();
    let m = manager(&dir);
    assert_eq!(m.list(&ListQuery::default()).unwrap()[0].name, "Kept");
}

#[test]
fn library_of_500_is_fast() {
    let dir = tempfile::tempdir().unwrap();
    {
        let m = manager(&dir);
        for i in 0..500 {
            m.create(&format!("Instance {i}"), if i % 2 == 0 { "1.21.4" } else { "1.8.9" }, Loader::Vanilla).unwrap();
        }
    }
    // Cold: open (incremental sync of 500 folders) + first list.
    let t = Instant::now();
    let m = manager(&dir);
    let list = m.list(&ListQuery::default()).unwrap();
    let cold = t.elapsed();
    assert_eq!(list.len(), 500);
    let t = Instant::now();
    let hits = m.list(&ListQuery { search: "instance 4".into(), ..Default::default() }).unwrap();
    let search = t.elapsed();
    assert_eq!(hits.len(), 111);
    eprintln!("500 instances: cold open+list {cold:?}, search {search:?}");
    // Generous bound for debug builds on slow CI; real numbers are in the README.
    assert!(cold.as_millis() < 2000, "{cold:?}");
}

#[test]
fn interrupted_delete_is_finished_on_start() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    let a = m.create("Half gone", "1.21.4", Loader::Vanilla).unwrap();
    let doomed = m.root().join(".deleting-1-Half gone");
    std::fs::rename(&a.dir, &doomed).unwrap();
    m.sync().unwrap();
    assert!(m.list(&ListQuery::default()).unwrap().is_empty(), "never listed again");
    drop(m);
    let m = manager(&dir);
    assert!(!doomed.exists());
    assert!(m.list(&ListQuery::default()).unwrap().is_empty());
}

#[cfg(windows)]
#[test]
fn delete_with_a_file_in_use_keeps_the_instance_whole() {
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&dir);
    let a = m.create("Busy", "1.21.4", Loader::Vanilla).unwrap();
    std::fs::create_dir_all(a.game_dir().join("mods")).unwrap();
    let f = a.game_dir().join("mods/open.jar");
    let open = std::fs::File::create(&f).unwrap();
    assert!(matches!(m.delete(&a.config.id), Err(InstanceError::InUse { .. })));
    assert!(f.exists() && m.get(&a.config.id).is_ok());
    drop(open);
    m.delete(&a.config.id).unwrap();
    assert!(!a.dir.exists());
}
