use super::*;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::Threading::{GetCurrentProcess, GetProcessTimes},
};

fn cpu_ms() -> f64 {
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    unsafe {
        let [mut start, mut end, mut kernel, mut user] = std::mem::zeroed::<[FILETIME; 4]>();
        assert_ne!(
            GetProcessTimes(
                GetCurrentProcess(),
                &mut start,
                &mut end,
                &mut kernel,
                &mut user
            ),
            0
        );
        (ticks(kernel) + ticks(user)) as f64 / 10_000.0
    }
}

#[test]
#[ignore = "fresh HADAL_TEST_DIR, release DPAPI writer benchmark"]
fn coalesced_edit_delete_exit() {
    let root = std::path::PathBuf::from(std::env::var_os("HADAL_TEST_DIR").expect("isolated path"));
    assert!(root.is_absolute() && !root.exists());
    std::fs::create_dir(&root).unwrap();
    std::env::set_var("LOCALAPPDATA", &root);
    let p = profiles::create("Synthetic writer", false).unwrap();
    let me = 614;
    let image =
        crate::calls_data::b64_encode(include_bytes!("../../fixtures/archive-original.png"));
    let records=(1..=112).map(|id|json!({"kind":"delete","chat":7,"id":id,"date":1700000000+id,
        "previous":format!("Message {id}"),"media":{"kind":"photo","preview":image,"preview_rank":2,"width":384,"height":256}})).collect::<Vec<_>>();
    let mut archive = crate::dev_archive::State::load_owned(json!({"scope":"all_ordinary",
        "deleted":true,"edited":true,"rows":records,"candidates":[]}));
    let aux = |a: &crate::dev_archive::State| Aux {
        archive: a.snapshot_packet(),
        file_tools: crate::file_tools_data::Snapshot::new(&Default::default(), vec![]),
    };
    let packet = |n| Main {
        packet: json!({"aux_separated":true,"drafts":[{"chat":7,"text":format!("v{n}")}]}),
        holds: BTreeMap::new(),
    };
    let writer = Writer::new(p.clone(), me).unwrap();
    let handle = writer.handle();
    let (started, rx) = mpsc::sync_channel(1);
    let (go, paused) = mpsc::sync_channel(1);
    // Pause before a large write. An urgent revocation must still be durable
    // and a sequence of replacements must collapse into one subsequent write.
    {
        let (lock, cv) = &*writer.shared;
        let mut q = lock.lock().unwrap();
        q.generation = 1;
        q.job = Some(Job {
            generation: 1,
            main: Some(packet(0)),
            aux: Some((1, aux(&archive))),
            pause: Some((started, paused)),
            ..Default::default()
        });
        cv.notify_one();
    }
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let before = cpu_ms();
    for n in 1..=48 {
        archive.add_fixture(
            json!({"kind":if n%2==0{"edit"}else{"delete"},"chat":7,"id":112+n,
            "date":1700010000+n,"previous":format!("Before {n}"),"new":format!("After {n}")}),
        );
        handle
            .commit(Some(packet(n)), Some(aux(&archive)), None, false, false)
            .unwrap();
    }
    let at = Instant::now();
    let mark = handle
        .begin(None, Some(aux(&archive)), None, true, false)
        .unwrap();
    mark.wait(Some(at + Duration::from_secs(10))).unwrap();
    let urgent = at.elapsed();
    assert_eq!(
        profiles::resume_fence(&p, me, None).unwrap()["pending"],
        true
    );
    let final_job = handle
        .begin(Some(packet(49)), Some(aux(&archive)), None, false, true)
        .unwrap();
    let at = Instant::now();
    go.send(()).unwrap();
    final_job.wait(Some(at + Duration::from_secs(90))).unwrap();
    let counts = writer.shared.0.lock().unwrap().writes;
    writer.retire().finish();
    let close = at.elapsed();
    let cpu = cpu_ms() - before;
    assert_eq!(counts, [2, 2]);
    assert_eq!(
        profiles::resume_fence(&p, me, None).unwrap()["pending"],
        false
    );
    assert_eq!(
        profiles::resume(&p, me, None).unwrap()["drafts"][0]["text"],
        "v49"
    );
    let stored = profiles::resume_aux(&p, me, None).unwrap();
    let rows = stored["dev_archive"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 160);
    assert_eq!(rows.last().unwrap()["new"], "After 48");
    eprintln!("writer 42 MiB 48 changes main_writes={} aux_writes={} fence_ms={:.1} cpu_ms={cpu:.1} close_ms={:.1}",
        counts[0],counts[1],urgent.as_secs_f64()*1000.,close.as_secs_f64()*1000.);
}
