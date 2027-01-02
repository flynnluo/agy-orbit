use super::*;
use crate::schedulers::jobs::JobCreateOpts;
use crate::store::temp_store_for_path;
use crate::types::format_candidate_label;
use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Instant;

impl RuntimeEngine {
    fn insert_session_for_test(&self, sess: Value) {
        self.upsert_session(sess);
    }

    fn set_binding_for_test(&self, name: &str, binding: Value) {
        if let Ok(mut g) = self.state.lock() {
            g.bindings.insert(name.to_owned(), binding);
        }
    }

    fn has_binding_for_test(&self, name: &str) -> bool {
        self.state.lock().ok().is_some_and(|g| g.bindings.contains_key(name))
    }

    fn run_late_allocated_for_test(&self, task: &Value, sess: Value, before: Option<Vec<String>>, nbh: &str) {
        self.on_late_allocated(task, sess, before, nbh, "queue_cancelled_late_alloc");
    }
}


    struct FakeBackend {
        assign_calls: Mutex<Vec<String>>,
        stop_calls: Mutex<Vec<(Option<String>, Option<String>, String)>>,
        endpoints: Mutex<Vec<String>>,
        assign_fn: Mutex<Box<dyn Fn(&str, &Value, Arc<AtomicBool>) -> Value + Send>>,
        ping_fn: Mutex<Box<dyn Fn(&str, &str) -> Value + Send>>,
        exec_fn: Mutex<Box<dyn Fn(&Value) -> Value + Send>>,
        sync_fn: Mutex<Box<dyn Fn() -> Value + Send>>,
    }

    impl FakeBackend {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                assign_calls: Mutex::new(Vec::new()),
                stop_calls: Mutex::new(Vec::new()),
                endpoints: Mutex::new(Vec::new()),
                assign_fn: Mutex::new(Box::new(|name, cand, _| {
                    let hw = format_candidate_label(cand);
                    json!({ "ok": true, "session": { "name": name, "endpoint": format!("ep-{name}"), "hardwareLabel": hw, "shapeLabel": "std", "status": "idle" } })
                })),
                ping_fn: Mutex::new(Box::new(|_, _| json!({ "ok": true }))),
                exec_fn: Mutex::new(Box::new(|_| json!({ "ok": true, "exitCode": 0, "savedImages": [] }))),
                sync_fn: Mutex::new(Box::new(|| json!({ "ok": true, "sessions": [], "orphans": [], "pruned": [] }))),
            })
        }
    }

    impl ColabBackend for FakeBackend {
        fn configure(&self, _: &str, _: Option<bool>) -> Value { json!({ "ok": true }) }
        fn get_usage(&self) -> Value { json!({ "ok": true, "balance": 100.0, "rateHourly": 1.0, "assignmentsCount": 0 }) }
        fn list_endpoints(&self) -> Value { json!({ "ok": true, "endpoints": *self.endpoints.lock().unwrap() }) }
        fn sync_sessions(&self) -> Value { (self.sync_fn.lock().unwrap())() }
        fn assign_once(&self, name: &str, cand: &Value, _: Option<&[String]>, _: &str, flag: Arc<AtomicBool>) -> Value {
            self.assign_calls.lock().unwrap().push(format_candidate_label(cand));
            (self.assign_fn.lock().unwrap())(name, cand, flag)
        }
        fn stop_session(&self, name: Option<&str>, endpoint: Option<&str>, reason: &str) -> Value {
            self.stop_calls.lock().unwrap().push((name.map(str::to_owned), endpoint.map(str::to_owned), reason.to_owned()));
            json!({ "ok": true, "endpoint": endpoint.unwrap_or("ep-x") })
        }
        fn adopt_orphan(&self, ep: &str, nm: Option<&str>) -> Value { json!({ "ok": true, "session": { "name": nm.unwrap_or("o"), "endpoint": ep, "hardwareLabel": "A100", "status": "idle" } }) }
        fn rename_session(&self, old: &str, new_name: &str) -> Value {
            json!({ "ok": true, "oldName": old, "session": { "name": new_name, "endpoint": "ep1", "hardwareLabel": "A100", "status": "idle" } })
        }
        fn get_web_url(&self, _: Option<&str>, _: Option<&str>) -> Value { json!({ "ok": true, "url": "https://colab.research.google.com" }) }
        fn get_history(&self, _: &str, _: usize) -> Value { json!({ "ok": true, "events": [] }) }
        fn diagnostics(&self, _: bool) -> Value { json!({ "ok": true }) }
        fn run_silent(&self, name: &str, code: &str, origin: &str, _: f64) -> Value {
            if origin == "keepalive" {
                return (self.ping_fn.lock().unwrap())(name, code);
            }
            json!({ "ok": true, "stdout": "" })
        }
        fn execute(&self, params: Value, _: Option<&CancelToken>) -> Value { (self.exec_fn.lock().unwrap())(&params) }
        fn interrupt(&self, _: &str) -> Value { json!({ "ok": true }) }
        fn restart_kernel(&self, _: &str) -> Value { json!({ "ok": true }) }
        fn files_ls(&self, _: &str, _: &str) -> Value { json!({ "ok": true, "items": [] }) }
        fn files_upload(&self, _: &str, _: &str, _: &str) -> Value { json!({ "ok": true }) }
        fn files_download(&self, _: &str, _: &str, _: &str) -> Value { json!({ "ok": true }) }
        fn files_rm(&self, _: &str, _: &str) -> Value { json!({ "ok": true }) }
    }

    fn make_engine(tag: &str, fb: Arc<FakeBackend>) -> (Arc<RuntimeEngine>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("cs-eng-{tag}-{}-{}", std::process::id(), crate::util::now_nanos()));
        let store = Arc::new(temp_store_for_path(&dir));
        let bus = Arc::new(EventBus::new());
        let eng = RuntimeEngine::new(store, fb, bus, false);
        (eng, dir)
    }

    #[test]
    fn queue_400_skip_and_fallback_success() {
        let fb = FakeBackend::new();
        *fb.assign_fn.lock().unwrap() = Box::new(|name, cand, _| {
            let lbl = format_candidate_label(cand);
            if lbl == "H100" {
                json!({ "ok": false, "errorKind": "ineligible_400", "status": 400, "error": "not eligible" })
            } else {
                json!({ "ok": true, "session": { "name": name, "endpoint": "ep-t4", "hardwareLabel": lbl, "shapeLabel": "std", "status": "idle" } })
            }
        });
        let (eng, dir) = make_engine("q400", Arc::clone(&fb));
        let q = eng.queues.enqueue(Some("demo"), &[json!({"gpu":"H100"}), json!({"gpu":"T4"})], "fallback", 10, 5, None, None);
        let done = eng.queues.wait_for_terminal(q["queueId"].as_str().unwrap(), Duration::from_secs(5), None).unwrap();
        assert_eq!(done["status"], "succeeded");
        assert_eq!(done["candidates"][0]["status"], "skipped_400");
        assert_eq!(done["candidates"][1]["status"], "allocated");
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn queue_412_pause_and_resume() {
        let fb = FakeBackend::new();
        let attempts = Arc::new(AtomicUsize::new(0));
        let att_c = Arc::clone(&attempts);
        *fb.assign_fn.lock().unwrap() = Box::new(move |name, cand, _| {
            if att_c.fetch_add(1, Ordering::SeqCst) == 0 {
                json!({ "ok": false, "errorKind": "limit_412", "status": 412, "error": "too many" })
            } else {
                json!({ "ok": true, "session": { "name": name, "endpoint": "ep-ok", "hardwareLabel": format_candidate_label(cand), "shapeLabel": "std", "status": "idle" } })
            }
        });
        let (eng, dir) = make_engine("q412", Arc::clone(&fb));
        let q = eng.queues.enqueue(Some("p412"), &[json!({"gpu":"T4"})], "queue", 10, 5, None, None);
        let qid = q["queueId"].as_str().unwrap().to_owned();
        let paused = eng.queues.wait_for_terminal(&qid, Duration::from_secs(5), None).unwrap();
        assert_eq!(paused["status"], "paused_412");
        assert!(eng.queues.resume(&qid).is_some());
        let done = eng.queues.wait_for_terminal(&qid, Duration::from_secs(5), None).unwrap();
        assert_eq!(done["status"], "succeeded");
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn assign_timeout_late_alloc_triggers_auto_stop() {
        let fb = FakeBackend::new();
        *fb.assign_fn.lock().unwrap() = Box::new(|name, _, _| {
            thread::sleep(Duration::from_millis(120));
            json!({ "ok": true, "session": { "name": name, "endpoint": "ep-late", "hardwareLabel": "T4", "shapeLabel": "std", "status": "idle" } })
        });
        let (eng, dir) = make_engine("late", Arc::clone(&fb));
        let res = eng.assign_once_guarded("vm1", &json!({"gpu":"T4"}), None, "q1:T4", Arc::new(AtomicBool::new(false)), Duration::from_millis(40));
        assert_eq!(res["errorKind"], "timeout");
        thread::sleep(Duration::from_millis(200));
        let stops = fb.stop_calls.lock().unwrap();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].1.as_deref(), Some("ep-late"));
        assert_eq!(stops[0].2, "assign_timeout_late_alloc");
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn job_cancel_force_stops_even_with_keep_true() {
        let fb = FakeBackend::new();
        let exec_started = Arc::new(AtomicBool::new(false));
        let es = Arc::clone(&exec_started);
        *fb.exec_fn.lock().unwrap() = Box::new(move |_| {
            es.store(true, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(150));
            json!({ "ok": true, "exitCode": 0, "savedImages": [] })
        });
        let (eng, dir) = make_engine("jobc", Arc::clone(&fb));
        let script = dir.join("train.py");
        fs::write(&script, "print('hi')\n").unwrap();
        let job = eng
            .jobs
            .create(JobCreateOpts {
                script_path: script.to_string_lossy().into_owned(),
                args: Vec::new(),
                candidates: vec![json!({"gpu":"T4"})],
                queue_mode: "fallback".to_owned(),
                poll_interval_sec: 10,
                max_wait_min: 5,
                uploads: Vec::new(),
                outputs: Vec::new(),
                keep: true,
                keep_on_error: true,
                session_name: Some("jvm".to_owned()),
                env_vars: None,
            })
            .unwrap();
        let jid = job["jobId"].as_str().unwrap().to_owned();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !exec_started.load(Ordering::SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(eng.jobs.cancel(&jid));
        let done = eng.jobs.wait_for_terminal(&jid, Duration::from_secs(5), None).unwrap();
        assert_eq!(done["status"], "cancelled");
        let stop_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < stop_deadline {
            if fb.stop_calls.lock().unwrap().iter().any(|(n, _, r)| n.as_deref() == Some("jvm") && r.contains("cancelled")) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let stops = fb.stop_calls.lock().unwrap();
        assert!(stops.iter().any(|(n, _, r)| n.as_deref() == Some("jvm") && r.contains("cancelled")));
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keepalive_skips_when_busy_and_disables_after_failures() {
        let fb = FakeBackend::new();
        *fb.ping_fn.lock().unwrap() = Box::new(|_, _| json!({ "ok": false, "errorKind": "error", "error": "boom" }));
        let (eng, dir) = make_engine("ka", Arc::clone(&fb));
        eng.insert_session_for_test(json!({ "name": "s1", "endpoint": "ep1", "status": "busy" }));
        eng.keep_alive.configure("s1", true, Some("kernel"), Some(2), Some(2.0), Some(false));
        eng.keep_alive.force_due("s1");
        eng.keep_alive.tick();
        assert_eq!(eng.keep_alive.get("s1").unwrap()["lastResult"], "skipped_busy");
        assert_eq!(eng.keep_alive.get("s1").unwrap()["consecutiveFailures"], 0);

        eng.insert_session_for_test(json!({ "name": "s1", "endpoint": "ep1", "status": "idle" }));
        for _ in 0..3 {
            eng.keep_alive.force_due("s1");
            eng.keep_alive.tick();
        }
        let st = eng.keep_alive.get("s1").unwrap();
        assert_eq!(st["enabled"], false);
        assert_eq!(st["consecutiveFailures"], 3);

        // New session defaults to ON; explicit OFF persists across hydrate and is never overwritten.
        eng.keep_alive.ensure_default_enabled("s-new");
        assert_eq!(eng.keep_alive.get("s-new").unwrap()["enabled"], true);
        eng.keep_alive.configure("s-new", false, None, None, None, None);
        eng.keep_alive.ensure_default_enabled("s-new");
        assert_eq!(eng.keep_alive.get("s-new").unwrap()["enabled"], false);
        let saved = std::collections::BTreeMap::from([("s-off".to_owned(), json!({ "enabled": false, "mode": "kernel" }))]);
        eng.keep_alive.hydrate(&saved);
        eng.keep_alive.ensure_default_enabled("s-off");
        assert_eq!(eng.keep_alive.get("s-off").unwrap()["enabled"], false);

        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_clears_bindings_and_orphans() {
        let fb = FakeBackend::new();
        let (eng, dir) = make_engine("stopb", Arc::clone(&fb));
        eng.insert_session_for_test(json!({ "name": "s1", "endpoint": "ep1", "status": "idle" }));
        eng.set_binding_for_test("s1", json!({ "location": "local", "path": "/tmp/x.ipynb" }));
        assert!(eng.has_binding_for_test("s1"));
        let res = eng.stop_session(Some("s1"), None, "user");
        assert_eq!(res["ok"], true);
        assert!(!eng.has_binding_for_test("s1"));
        assert!(!eng.is_session_alive("s1"));
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn late_cancel_race_does_not_skip_stop_when_sync_saw_session() {
        let fb = FakeBackend::new();
        let (eng, dir) = make_engine("race", Arc::clone(&fb));
        eng.insert_session_for_test(json!({ "name": "s-new", "endpoint": "ep-new", "status": "idle" }));
        eng.run_late_allocated_for_test(
            &json!({ "queueId": "q9", "name": "s-new" }),
            json!({ "name": "s-new", "endpoint": "ep-new", "hardwareLabel": "T4" }),
            Some(vec!["ep-old".to_owned()]),
            "q9:T4",
        );
        let stops = fb.stop_calls.lock().unwrap();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].1.as_deref(), Some("ep-new"));
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keepalive_ssh_429_falls_back_to_kernel_when_idle() {
        let fb = FakeBackend::new();
        *fb.ping_fn.lock().unwrap() = Box::new(|_, _| json!({ "ok": true }));
        let (eng, dir) = make_engine("kafb", Arc::clone(&fb));
        eng.insert_session_for_test(json!({ "name": "s1", "endpoint": "ep1", "status": "idle" }));
        eng.keep_alive.configure("s1", true, Some("ssh"), Some(5), Some(2.0), Some(false));

        // Override ping behavior via KeepAliveScheduler directly with a mock closure.
        let calls = Arc::new(Mutex::new(Vec::<String>::new()));
        let calls_c = Arc::clone(&calls);
        let ka = KeepAliveScheduler::new(crate::schedulers::keepalive::KeepAliveCallbacks {
            get_session_status: Arc::new(|_| "idle".to_owned()),
            ping: Arc::new(move |_, mode| {
                calls_c.lock().unwrap().push(mode.to_owned());
                if mode == "ssh" {
                    json!({ "ok": false, "errorKind": "ssh_limit_429", "error": "429" })
                } else {
                    json!({ "ok": true })
                }
            }),
            stop_session: Arc::new(|_, _| json!({ "ok": true })),
            get_defaults: Arc::new(|| ("ssh".to_owned(), 5, 2.0)),
            on_update: Arc::new(|_, _| {}),
            on_alert: Arc::new(|_, _, _| {}),
            persist: Arc::new(|_| {}),
        });
        ka.configure("s1", true, Some("ssh"), Some(5), Some(2.0), Some(false));
        ka.force_due("s1");
        ka.tick();

        let st = ka.get("s1").unwrap();
        assert_eq!(st["enabled"], true);
        assert_eq!(st["lastResult"], "ok_kernel_fallback");
        assert_eq!(st["consecutiveFailures"], 0);
        assert_eq!(*calls.lock().unwrap(), vec!["ssh".to_owned(), "kernel".to_owned()]);

        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_session_migrates_state_binding_keepalive_and_console() {
        let fb = FakeBackend::new();
        let (eng, dir) = make_engine("rename", Arc::clone(&fb));
        eng.insert_session_for_test(json!({ "name": "s1", "endpoint": "ep1", "hardwareLabel": "A100", "status": "idle" }));
        eng.set_binding_for_test("s1", json!({ "location": "local", "path": "/tmp/nb.ipynb" }));
        eng.keep_alive.configure("s1", true, Some("kernel"), Some(10), Some(4.0), Some(false));
        eng.bus.handle_runtime_event(
            "exec_event",
            json!({ "sessionName": "s1", "runId": "r1", "event": "started", "label": "cell", "origin": "sidebar" }),
        );

        let res = eng.rename_session("s1", "train-a100");
        assert_eq!(res["ok"], true);
        assert_eq!(res["newName"], "train-a100");
        assert!(!eng.is_session_alive("s1"));
        assert!(eng.is_session_alive("train-a100"));
        assert!(!eng.has_binding_for_test("s1"));
        assert!(eng.has_binding_for_test("train-a100"));
        assert!(eng.keep_alive.get("s1").is_none());
        assert_eq!(eng.keep_alive.get("train-a100").unwrap()["enabled"], true);
        assert!(eng.bus.get_console_items("s1").is_empty());
        assert_eq!(eng.bus.get_console_items("train-a100").len(), 1);
        assert_eq!(eng.bus.get_console_items("train-a100")[0]["sessionName"], "train-a100");

        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn web_watch_ignores_existing_orphans_and_adopts_new_one() {
        let fb = FakeBackend::new();
        *fb.endpoints.lock().unwrap() = vec!["ep-old".to_owned()];
        let tick = Arc::new(AtomicUsize::new(0));
        let tick_c = Arc::clone(&tick);
        *fb.sync_fn.lock().unwrap() = Box::new(move || {
            let n = tick_c.fetch_add(1, Ordering::SeqCst);
            let mut orphans = vec![json!({ "endpoint": "ep-old", "hardwareLabel": "T4", "isOrphan": true })];
            if n >= 1 {
                orphans.push(json!({ "endpoint": "ep-new", "hardwareLabel": "A100", "isOrphan": true }));
            }
            json!({ "ok": true, "sessions": [], "orphans": orphans, "pruned": [] })
        });

        let (eng, dir) = make_engine("watch", Arc::clone(&fb));
        let prof = eng
            .upsert_profile(json!({
                "name": "web-a100",
                "webUrl": "https://colab.research.google.com/drive/abc",
                "keepAlive": { "enabled": true, "mode": "kernel", "intervalMin": 7, "maxHours": 3.0 }
            }).as_object().unwrap())
            .unwrap();
        assert_eq!(prof["webUrl"], "https://colab.research.google.com/drive/abc");

        let w = eng.start_web_watch(Some("my-web"), Some("web-a100"), Some(30));
        assert_eq!(w["status"], "watching");
        assert_eq!(w["webUrl"], "https://colab.research.google.com/drive/abc");

        let done = eng.wait_web_watch(Duration::from_secs(12), None).unwrap();
        assert_eq!(done["status"], "adopted");
        assert_eq!(done["adoptedSession"]["endpoint"], "ep-new");
        assert_eq!(done["adoptedSession"]["name"], "my-web");
        assert_eq!(eng.keep_alive.get("my-web").unwrap()["intervalMin"], 7);

        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn assign_timeout_does_not_set_queue_cancel_flag() {
        // Regression: a 90s assign timeout used to set the *queue-level* cancel flag, which made the queue
        // runner treat the timeout as a user cancel and silently abandon the task in `running`.
        let fb = FakeBackend::new();
        *fb.assign_fn.lock().unwrap() = Box::new(|name, _, _| {
            thread::sleep(Duration::from_millis(150));
            json!({ "ok": true, "session": { "name": name, "endpoint": "ep-slow", "hardwareLabel": "T4", "shapeLabel": "std", "status": "idle" } })
        });
        let (eng, dir) = make_engine("qflag", Arc::clone(&fb));
        let queue_flag = Arc::new(AtomicBool::new(false));
        let res = eng.assign_once_guarded("vm1", &json!({"gpu":"T4"}), None, "q1:T4", Arc::clone(&queue_flag), Duration::from_millis(40));
        assert_eq!(res["errorKind"], "timeout");
        assert!(!queue_flag.load(Ordering::SeqCst), "assign timeout must not cancel the whole queue task");
        // The late allocation must still be auto-stopped.
        thread::sleep(Duration::from_millis(300));
        let stops = fb.stop_calls.lock().unwrap();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].2, "assign_timeout_late_alloc");
        drop(stops);
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn queue_cancel_propagates_to_inflight_assign_attempt() {
        let fb = FakeBackend::new();
        *fb.assign_fn.lock().unwrap() = Box::new(|name, _, flag| {
            for _ in 0..100 {
                if flag.load(Ordering::SeqCst) {
                    return json!({ "ok": false, "errorKind": "other", "error": "cancelled in flight" });
                }
                thread::sleep(Duration::from_millis(10));
            }
            json!({ "ok": true, "session": { "name": name, "endpoint": "ep-x", "hardwareLabel": "T4", "shapeLabel": "std", "status": "idle" } })
        });
        let (eng, dir) = make_engine("qprop", Arc::clone(&fb));
        let queue_flag = Arc::new(AtomicBool::new(false));
        let qf = Arc::clone(&queue_flag);
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            qf.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        let res = eng.assign_once_guarded("vm1", &json!({"gpu":"T4"}), None, "q2:T4", queue_flag, Duration::from_secs(5));
        t.join().unwrap();
        assert_eq!(res["ok"], false);
        assert!(started.elapsed() < Duration::from_millis(700), "user cancel must reach the in-flight attempt");
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keepalive_hydrate_survives_tick_before_sync() {
        // Regression: right after start no session sync has happened yet; tick() used to see "missing",
        // delete every saved entry (losing stopOnExpire) and hydrate() used to reset expiresAt.
        let fb = FakeBackend::new();
        let (eng, dir) = make_engine("kahyd", Arc::clone(&fb));
        let now = now_ms();
        let expires = now + 3_600_000;
        let saved = std::collections::BTreeMap::from([(
            "s1".to_owned(),
            json!({ "enabled": true, "mode": "ssh", "intervalMin": 5, "maxHours": 6.0, "stopOnExpire": true,
                    "enabledAt": now - 60_000, "expiresAt": expires, "nextPingAt": now - 1_000, "consecutiveFailures": 0 }),
        )]);
        eng.keep_alive.hydrate(&saved);
        assert_eq!(eng.keep_alive.get("s1").unwrap()["expiresAt"], json!(expires), "hydrate must keep the original expiry");
        eng.keep_alive.tick();
        let st = eng.keep_alive.get("s1").expect("entry must survive tick before the first sync");
        assert_eq!(st["stopOnExpire"], true);
        assert_eq!(st["expiresAt"], json!(expires));
        assert_eq!(st["enabled"], true);
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keepalive_expired_during_restart_stops_after_session_is_confirmed() {
        let fb = FakeBackend::new();
        let (eng, dir) = make_engine("kaexp", Arc::clone(&fb));
        let now = now_ms();
        let saved = std::collections::BTreeMap::from([(
            "s1".to_owned(),
            json!({ "enabled": true, "mode": "ssh", "intervalMin": 5, "maxHours": 1.0, "stopOnExpire": true,
                    "enabledAt": now - 7_200_000, "expiresAt": now - 3_600_000, "nextPingAt": now - 1_000, "consecutiveFailures": 0 }),
        )]);
        eng.keep_alive.hydrate(&saved);
        eng.keep_alive.tick();
        thread::sleep(Duration::from_millis(100));
        assert!(fb.stop_calls.lock().unwrap().is_empty(), "must not stop anything before the session is confirmed alive");
        assert!(eng.keep_alive.get("s1").is_some());

        // First successful sync confirms the session still exists.
        eng.insert_session_for_test(json!({ "name": "s1", "endpoint": "ep1", "status": "idle" }));
        eng.keep_alive.tick();
        thread::sleep(Duration::from_millis(200));
        let stops = fb.stop_calls.lock().unwrap();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].2, "keepalive_expired");
        drop(stops);
        let alerts = eng.state.lock().unwrap().alerts.clone();
        assert!(alerts.iter().any(|a| a["code"] == "keepalive_expired_stop"), "user must be told the VM was stopped");
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn execute_resets_busy_when_no_finished_event() {
        // Regression: the session only returned to idle on a `finished|error` runtime event; if the shim
        // died / timed out without sending one, the session stayed busy forever (and kernel keep-alive skipped it).
        let fb = FakeBackend::new();
        *fb.exec_fn.lock().unwrap() = Box::new(|_| json!({ "ok": false, "error": "Shim RPC 'execute' timed out" }));
        let (eng, dir) = make_engine("busy", Arc::clone(&fb));
        eng.insert_session_for_test(json!({ "name": "s1", "endpoint": "ep1", "status": "busy", "running": "exec", "activeRunId": "r1" }));
        let res = eng.execute_run("s1", Some("r1"), Some("print(1)"), None, None, None, None, "sidebar", None, false, false, None);
        assert_eq!(res["ok"], false);
        let s = eng.state.lock().unwrap().sessions.get("s1").cloned().unwrap();
        assert_eq!(s["status"], "idle");
        assert!(s["activeRunId"].is_null());
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn jobs_hydrate_marks_stale_active_jobs_failed_and_flags_cleanup() {
        let fb = FakeBackend::new();
        let (eng, dir) = make_engine("jhyd", Arc::clone(&fb));
        eng.jobs.hydrate(&[json!({
            "jobId": "j-stale",
            "sessionName": "job-s",
            "scriptPath": "/tmp/a.py",
            "status": "executing",
            "endpoint": "ep-orphan-job",
            "createdAt": 1000,
        })]);
        assert!(!eng.jobs.has_active(), "hydrated stale active job must not leave has_active() stuck true");
        let j = eng.jobs.get("j-stale").unwrap();
        assert_eq!(j["status"], "failed");
        assert_eq!(j["pendingCleanup"], true);
        assert_eq!(eng.jobs.list_pending_cleanup().len(), 1);
        eng.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }
