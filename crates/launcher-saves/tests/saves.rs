use launcher_saves::nbt::{self, Tag};
use launcher_saves::*;
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn make_world(game: &Path, folder: &str, name: &str, last_played: i64) {
    let dir = game.join("saves").join(folder);
    std::fs::create_dir_all(dir.join("region")).unwrap();
    let data = Tag::Compound(vec![(
        "Data".into(),
        Tag::Compound(vec![
            ("LevelName".into(), Tag::String(name.into())),
            ("LastPlayed".into(), Tag::Long(last_played)),
            ("GameType".into(), Tag::Int(1)),
            ("hardcore".into(), Tag::Byte(0)),
            ("allowCommands".into(), Tag::Byte(1)),
            ("Version".into(), Tag::Compound(vec![("Name".into(), Tag::String("26.4.1".into()))])),
        ]),
    )]);
    std::fs::write(dir.join("level.dat"), nbt::write("", &data, true).unwrap()).unwrap();
    std::fs::write(dir.join("region/r.0.0.mca"), b"chunks v1").unwrap();
    std::fs::write(dir.join("session.lock"), b"lock").unwrap();
}

#[test]
fn worlds_list_backup_restore_and_trash() {
    let tmp = tempfile::tempdir().unwrap();
    let game = tmp.path().join("minecraft");
    let backups = tmp.path().join("backups");
    let trash = tmp.path().join("trash");
    make_world(&game, "New World", "My Base", 2_000);
    make_world(&game, "Old", "Old one", 1_000);
    std::fs::create_dir_all(game.join("saves/not a world")).unwrap();

    let worlds = list_worlds(&game);
    assert_eq!(worlds.len(), 2);
    assert_eq!(worlds[0].name, "My Base", "most recent first");
    assert_eq!(worlds[0].game_mode.as_deref(), Some("creative"));
    assert!(worlds[0].cheats && !worlds[0].hardcore);
    assert_eq!(worlds[0].version.as_deref(), Some("26.4.1"));
    assert!(worlds[0].size > 0);

    let b = backup_world(&game, "New World", &backups).unwrap();
    assert!(b.path.is_file());
    assert_eq!(list_backups(&backups, Some("New World")).len(), 1);

    // Play on, then restore.
    std::fs::write(game.join("saves/New World/region/r.0.0.mca"), b"chunks v2").unwrap();
    let safety = restore_backup(&game, &backups, "New World", &b.file).unwrap();
    assert_eq!(std::fs::read(game.join("saves/New World/region/r.0.0.mca")).unwrap(), b"chunks v1");
    assert!(!game.join("saves/New World/session.lock").exists(), "lock file not backed up");
    assert!(safety.is_some(), "the replaced world was backed up first");
    assert_eq!(list_backups(&backups, Some("New World")).len(), 2);
    assert!(std::fs::read_dir(game.join("saves")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(".restore")));

    // Backups can't be pointed outside their folder.
    assert!(restore_backup(&game, &backups, "..", &b.file).is_err());
    assert!(restore_backup(&game, &backups, "New World", "../x.zip").is_err());
    // Another world's backup can't overwrite this one.
    std::fs::create_dir_all(backups.join("Old")).unwrap();
    std::fs::copy(&b.path, backups.join("Old/wrong.zip")).unwrap();
    assert!(restore_backup(&game, &backups, "Old", "wrong.zip").is_err());

    let gone = trash_world(&game, "Old", &trash).unwrap();
    assert!(gone.is_dir() && !game.join("saves/Old").exists());
    assert_eq!(list_worlds(&game).len(), 1);
}

#[test]
fn server_list_round_trip_keeps_unknown_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let game = tmp.path();
    let root = Tag::Compound(vec![(
        "servers".into(),
        Tag::List(10, vec![Tag::Compound(vec![
            ("name".into(), Tag::String("Friends".into())),
            ("ip".into(), Tag::String("play.example.net".into())),
            ("icon".into(), Tag::String("iVBORw0KGgo=".into())),
            ("hidden".into(), Tag::Byte(1)),
        ])]),
    )]);
    std::fs::write(game.join("servers.dat"), nbt::write("", &root, false).unwrap()).unwrap();

    let mut list = list_servers(game).unwrap();
    assert_eq!(list[0].name, "Friends");
    assert_eq!(list[0].icon.as_deref(), Some("iVBORw0KGgo="));
    list[0].name = "Friends SMP".into();
    list.push(Server { name: "Local".into(), ip: "localhost:25566".into(), icon: None, accept_textures: Some(true) });
    save_servers(game, &list).unwrap();

    let again = list_servers(game).unwrap();
    assert_eq!(again.len(), 2);
    assert_eq!(again[0].name, "Friends SMP");
    assert_eq!(again[1].accept_textures, Some(true));
    let (_, raw) = nbt::read(&std::fs::read(game.join("servers.dat")).unwrap()).unwrap();
    let Some(Tag::List(_, entries)) = raw.get("servers") else { panic!() };
    assert_eq!(entries[0].get("hidden"), Some(&Tag::Byte(1)), "unknown field kept");
    assert!(game.join("servers.dat_old").is_file());
    assert!(save_servers(game, &[Server { name: "x".into(), ip: " ".into(), icon: None, accept_textures: None }]).is_err());
}

fn varint(out: &mut Vec<u8>, mut n: u32) {
    while n >= 0x80 {
        out.push((n as u8 & 0x7F) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

#[tokio::test]
async fn ping_reads_a_status_reply() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 256];
        let _ = s.read(&mut buf).await.unwrap();
        let json = r#"{"version":{"name":"26.4.1","protocol":800},"players":{"max":20,"online":3},"description":{"text":"§6Hi","extra":["!"]}}"#;
        // Packet: length, id 0, then the JSON as a length-prefixed string.
        let mut body = vec![0u8];
        varint(&mut body, json.len() as u32);
        body.extend_from_slice(json.as_bytes());
        let mut out = Vec::new();
        varint(&mut out, body.len() as u32);
        out.extend(body);
        s.write_all(&out).await.unwrap();
    });
    let st = ping(&format!("127.0.0.1:{port}")).await.unwrap();
    assert_eq!((st.online, st.max), (3, 20));
    assert_eq!(st.version, "26.4.1");
    assert_eq!(st.motd, "Hi!");

    // Nothing listening: a clear error, not a hang.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    assert!(ping(&format!("127.0.0.1:{closed}")).await.is_err());
}
