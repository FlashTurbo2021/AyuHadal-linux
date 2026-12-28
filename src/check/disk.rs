use super::*;
use crate::file_tools_data::{Row, Snapshot, State};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

type Files = BTreeMap<PathBuf, (u64, u64, u64)>;

fn sample(root: &Path) -> Files {
    fn collect(dir: &Path, files: &mut Files) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let m = entry.metadata().unwrap();
            if m.is_dir() {
                collect(&entry.path(), files)
            } else {
                files.insert(
                    entry.path(),
                    (m.len(), m.creation_time(), m.last_write_time()),
                );
            }
        }
    }
    let mut files = Files::new();
    collect(root, &mut files);
    files
}

fn changed(before: &Files, after: &Files) -> u64 {
    after
        .iter()
        .filter(|(k, v)| before.get(*k) != Some(*v))
        .map(|(_, m)| m.0)
        .sum()
}

#[test]
#[ignore = "uses a fresh, isolated HADAL_TEST_DIR"]
fn incremental_profile_writes() {
    let root = PathBuf::from(std::env::var_os("HADAL_TEST_DIR").expect("isolated path"));
    assert!(root.is_absolute() && !root.exists());
    fs::create_dir(&root).unwrap();
    std::env::set_var("LOCALAPPDATA", &root);
    let p = profiles::create("Synthetic disk workload", false).unwrap();
    let me = 614;
    let original =
        crate::calls_data::b64_encode(include_bytes!("../../fixtures/archive-original.png"));
    let rows=(1..=104).map(|id|json!({"kind":"delete","chat":7,"id":id,"date":1700000000+id,
        "previous":format!("Message {id}"),"media":{"kind":"photo","preview":original,"preview_rank":2}})).collect::<Vec<_>>();
    let candidates = (1..=350)
        .map(|id| {
            json!({"chat":8,"id":id,"order":id,
        "data":{"previous":format!("before {id}"),"format":{"text":"before","entities":[]}}})
        })
        .collect::<Vec<_>>();
    let mut archive = crate::dev_archive::State::load_owned(json!({"scope":"all_ordinary",
        "deleted":true,"edited":true,"rows":rows,"candidates":candidates}));
    drop(rows);
    let mut state = State::default();
    for chat in 1..=48 {
        for id in 1..=24 {
            state.observe(
                chat,
                "test",
                0,
                Row {
                    id,
                    text: "x".repeat(1500),
                    ..Default::default()
                },
                1000,
            );
        }
    }
    let aux = |a: &crate::dev_archive::State, s: &State| Aux {
        archive: a.snapshot_packet(),
        file_tools: Snapshot::new(s, vec![]),
    };
    let main = || Main {
        packet: json!({"aux_separated":true,"drafts":[{"chat":7,"text":"untouched"}]}),
        holds: BTreeMap::new(),
    };
    let targets = root.join("Hadal").join("targets");
    profiles::resume_aux_stream(&p, me, |out| aux(&archive, &state).write_packet(out)).unwrap();
    let old = sample(&targets);
    let baseline = old
        .iter()
        .find(|(k, _)| k.to_string_lossy().ends_with(".aux-v2.dpapi"))
        .unwrap()
        .1
         .0;
    assert!(baseline > 36 * 1024 * 1024);
    let writer = Writer::new(p.clone(), me).unwrap();
    let h = writer.handle();
    h.commit(Some(main()), Some(aux(&archive, &state)), None, false, true)
        .unwrap();
    let migrated = sample(&targets);
    // The large image repeated in 104 rows occupies one binary page.
    assert_eq!(
        migrated
            .values()
            .filter(|(size, _, _)| *size > 200 * 1024)
            .count(),
        1
    );
    assert!(!migrated
        .keys()
        .any(|k| k.to_string_lossy().ends_with(".aux-v2.dpapi")));
    for _ in 0..5 {
        h.commit(Some(main()), Some(aux(&archive, &state)), None, false, true)
            .unwrap();
    }
    let idle = sample(&targets);
    assert_eq!(migrated, idle);
    state.chats.get_mut(&11).unwrap().read = 1;
    h.commit(None, Some(aux(&archive, &state)), None, false, true)
        .unwrap();
    let read = sample(&targets);
    let read_bytes = changed(&idle, &read);
    assert!(read_bytes > 0 && read_bytes < 20 * 1024, "{read_bytes}");
    state.observe(
        11,
        "test",
        2,
        Row {
            id: 25,
            text: "small update".into(),
            ..Default::default()
        },
        1010,
    );
    h.commit(Some(main()), Some(aux(&archive, &state)), None, false, true)
        .unwrap();
    let chat = sample(&targets);
    let cache_bytes = changed(&read, &chat);
    assert!(cache_bytes > 0 && cache_bytes < 100 * 1024, "{cache_bytes}");
    archive.add_fixture(
        json!({"kind":"edit","chat":7,"id":120,"previous":"before","new":"after",
        "media":{"kind":"photo","preview":original,"preview_rank":2}}),
    );
    h.commit(None, Some(aux(&archive, &state)), None, false, true)
        .unwrap();
    let edit = sample(&targets);
    let edit_bytes = changed(&chat, &edit);
    assert!(edit_bytes > 0 && edit_bytes < 64 * 1024, "{edit_bytes}");
    let failed = profiles::aux_pages::write(&p, me, |pages| {
        pages.json(
            profiles::aux_pages::Kind::Files,
            &json!({"abort":"injected"}),
        )?;
        Err("injected".into())
    });
    assert!(failed.is_err());
    assert_eq!(edit, sample(&targets));
    writer.retire().finish();
    let mut loaded = profiles::resume_aux(&p, me, None).unwrap();
    assert_eq!(loaded["file_tools"], state.packet());
    assert_eq!(loaded["dev_archive"]["rows"][104]["new"], "after");
    assert_eq!(
        loaded["dev_archive"]["rows"][12]["media"]["preview"],
        original
    );
    assert_eq!(loaded["dev_archive"]["candidates"][30]["id"], 31);
    assert_eq!(loaded["dev_archive"]["candidates"][30]["order"], 31);
    let restored =
        crate::dev_archive::State::load_owned(std::mem::take(&mut loaded["dev_archive"]));
    let writer = Writer::new(p.clone(), me).unwrap();
    let h = writer.handle();
    h.commit(None, Some(aux(&restored, &state)), None, false, true)
        .unwrap();
    let reopened = sample(&targets);
    assert_eq!(edit, reopened);
    let foreign = edit
        .keys()
        .find(|k| k.to_string_lossy().ends_with(".page.dpapi"))
        .unwrap()
        .with_file_name("user.txt");
    fs::write(&foreign, b"keep").unwrap();
    h.commit(
        None,
        Some(aux(&Default::default(), &State::default())),
        None,
        true,
        true,
    )
    .unwrap();
    writer.retire().finish();
    assert!(foreign.is_file());
    assert_eq!(
        profiles::resume_fence(&p, me, None).unwrap()["pending"],
        false
    );
    assert!(
        profiles::resume_aux(&p, me, None).unwrap()["dev_archive"]["rows"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(sample(&targets).values().all(|(size, _, _)| *size < 65536));
    eprintln!("disk bytes: old full={baseline}, repeated=0, read={read_bytes}, one_chat={cache_bytes}, one_edit={edit_bytes}, restart=0");
    let files = sample(&targets);
    let page = files
        .keys()
        .find(|k| k.to_string_lossy().ends_with(".page.dpapi"))
        .unwrap();
    let bytes = fs::read(page).unwrap();
    let mut broken = bytes.clone();
    *broken.last_mut().unwrap() ^= 1;
    fs::write(page, broken).unwrap();
    assert_eq!(
        profiles::resume_aux(&p, me, None).unwrap_err(),
        profiles::AUX_PAGE_ERROR
    );
    fs::write(page, &bytes).unwrap();
    let index = files
        .keys()
        .find(|k| k.to_string_lossy().ends_with(".aux-v3.dpapi"))
        .unwrap();
    let earlier = PathBuf::from(
        index
            .to_string_lossy()
            .replace(".aux-v3.dpapi", ".aux-v2.dpapi"),
    );
    fs::write(&earlier, b"earlier version").unwrap();
    assert_eq!(
        profiles::resume_aux(&p, me, None).unwrap_err(),
        profiles::AUX_VERSION_CONFLICT
    );
    assert_eq!(
        profiles::aux_pages::write(&p, me, |_| Ok(())).unwrap_err(),
        profiles::AUX_VERSION_CONFLICT
    );
    assert_eq!(fs::read(&earlier).unwrap(), b"earlier version");
}
