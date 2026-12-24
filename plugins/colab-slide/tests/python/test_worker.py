"""Python unittest / IsolatedAsyncioTestCase suite for Colab Slide v2.0 worker."""

from __future__ import annotations

import asyncio
import json
import os
import sys
import tempfile
import unittest

WORKER_DIR = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "worker"))
if WORKER_DIR not in sys.path:
    sys.path.insert(0, WORKER_DIR)

from notebook_io import (  # noqa: E402
    parse_ipynb_text,
    read_local_notebook,
    serialize_ipynb,
    write_local_notebook,
)
from protocol import (  # noqa: E402
    build_web_url,
    format_candidate_label,
    normalize_ccu_history,
    normalize_profile,
    normalize_settings_patch,
    redact_secrets,
)
from schedulers import JobRunner, KeepAliveScheduler, QueueScheduler, RuntimeEngine  # noqa: E402
from session_actor import _build_script_runner_code  # noqa: E402
from store import SlideStore  # noqa: E402


class ProtocolAndStoreTests(unittest.TestCase):
    def test_redact_secrets(self) -> None:
        raw = (
            "Authorization: Bearer ya29.supersecretvalue123456\n"
            "access_token=abc123def456&refresh_token=1//0gabcdef123456789\n"
            "cookie: session=xyz987654321"
        )
        red = redact_secrets(raw)
        self.assertNotIn("ya29.supersecretvalue123456", red)
        self.assertNotIn("abc123def456", red)
        self.assertNotIn("1//0gabcdef123456789", red)
        self.assertNotIn("xyz987654321", red)
        self.assertIn("REDACTED", red)

    def test_format_candidate_and_web_url(self) -> None:
        self.assertEqual(format_candidate_label({"gpu": "A100", "highMem": True}), "A100-HM")
        self.assertEqual(format_candidate_label({"gpu": "L4", "highMem": True}), "L4")
        self.assertEqual(format_candidate_label({"tpu": "v6e1", "highMem": True}), "V6E1")
        self.assertEqual(format_candidate_label({"cpu": True, "highMem": True}), "CPU-HM")
        url = build_web_url("m-s-abc123")
        self.assertIn("dbu=%2Ftun%2Fm%2Fm-s-abc123", url)
        self.assertIn("#datalabBackendUrl=https://colab.research.google.com/tun/m/m-s-abc123", url)

    def test_normalize_ccu_history_and_settings(self) -> None:
        pts = normalize_ccu_history(
            [
                {"timestamp": 300, "balance": 10, "rateHourly": 1, "assignmentsCount": 1},
                {"timestamp": 100, "balance": 12, "rateHourly": 0, "assignmentsCount": 0},
                {"timestamp": 300, "balance": 9.5, "rateHourly": 2, "assignmentsCount": 1},
                {"timestamp": float("nan"), "balance": 1, "rateHourly": 0},
            ],
            limit=2,
        )
        self.assertEqual([p["timestamp"] for p in pts], [100, 300])
        self.assertEqual(pts[1]["balance"], 9.5)

        cur = normalize_settings_patch(
            {
                "authProvider": "oauth2",
                "publicApi": None,
                "probeIntervalSec": 60,
                "preferSshProbe": True,
                "defaultKeepAliveMode": "kernel",
                "defaultKeepAliveIntervalMin": 10,
                "defaultKeepAliveMaxHours": 4,
                "lowCcuWarnThreshold": 10,
                "lowCcuAutoStopEnabled": False,
                "lowCcuAutoStopThreshold": 2,
            },
            {
                "authProvider": "adc",
                "probeIntervalSec": 999,  # invalid -> ignored
                "defaultKeepAliveIntervalMin": 99,  # clamped -> 30
                "defaultKeepAliveMaxHours": 0.1,  # clamped -> 0.5
            },
        )
        self.assertEqual(cur["authProvider"], "adc")
        self.assertEqual(cur["probeIntervalSec"], 60)
        self.assertEqual(cur["defaultKeepAliveIntervalMin"], 30)
        self.assertEqual(cur["defaultKeepAliveMaxHours"], 0.5)

    def test_script_wrapper_preserves_future_file_argv_lines(self) -> None:
        src = "from __future__ import annotations\nimport sys\nRES = (__file__, sys.argv)\n"
        wrapped = _build_script_runner_code(src, filename="/tmp/demo.py", env_vars={"FOO": "bar"}, argv=["/tmp/demo.py", "--n", "3"])
        ns: dict = {}
        exec(compile(wrapped, "<wrapper>", "exec"), ns)
        self.assertEqual(ns["RES"], ("/tmp/demo.py", ["/tmp/demo.py", "--n", "3"]))
        self.assertEqual(os.environ.get("FOO"), "bar")
        os.environ.pop("FOO", None)

    def test_store_profiles_and_log_redaction(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            st = SlideStore(td)
            prof = st.upsert_profile({"name": "Train A100", "candidates": [{"gpu": "A100", "highMem": True}, {"gpu": "L4"}], "mode": "queue"})
            self.assertEqual(prof["mode"], "queue")
            self.assertEqual(st.find_profile("train a100")["id"], prof["id"])
            self.assertTrue(st.delete_profile(prof["id"]))
            self.assertIsNone(st.find_profile(prof["id"]))

            st.append_log("warn", "auth", "Authorization: Bearer ya29.leaktesttoken12345")
            with open(st.log_path, "r", encoding="utf-8") as lf:
                log_txt = lf.read()
            self.assertNotIn("ya29.leaktesttoken12345", log_txt)
            self.assertIn("REDACTED", log_txt)

    def test_notebook_optimistic_lock_and_conflict(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            nb_path = os.path.join(td, "exp.ipynb")
            opened = read_local_notebook(nb_path, create_if_missing=True, session_name="s1")
            self.assertTrue(opened["ok"])
            h1 = opened["hash"]
            nb = opened["notebook"]
            nb["cells"].append({"id": "c2", "type": "code", "source": "x = 1", "metadata": {}, "collapsed": False, "executionCount": None, "outputs": []})
            saved = write_local_notebook(nb_path, nb, expected_hash=h1)
            self.assertTrue(saved["ok"])
            self.assertNotEqual(saved["hash"], h1)

            # Simulate external modification on disk
            ext_nb = parse_ipynb_text(serialize_ipynb(nb))
            ext_nb["cells"][0]["source"] = "# External edit"
            with open(nb_path, "w", encoding="utf-8") as f:
                f.write(serialize_ipynb(ext_nb))

            conflict = write_local_notebook(nb_path, nb, expected_hash=saved["hash"])
            self.assertFalse(conflict["ok"])
            self.assertTrue(conflict["conflict"])
            self.assertIn("# External edit", conflict["diskNotebook"]["cells"][0]["source"])

            forced = write_local_notebook(nb_path, nb, expected_hash=saved["hash"], force=True)
            self.assertTrue(forced["ok"])


class AsyncSchedulersTests(unittest.IsolatedAsyncioTestCase):
    async def test_queue_400_skip_and_fallback_success(self) -> None:
        calls = []

        async def assign(name, cand, before, nbh):
            calls.append((name, cand))
            if cand.get("gpu") == "H100":
                return {"ok": False, "errorKind": "ineligible_400", "status": 400, "error": "no entitlement"}
            return {"ok": True, "session": {"name": name, "endpoint": "ep-l4", "hardwareLabel": "L4", "shapeLabel": "Standard"}}

        allocated = []
        qm = QueueScheduler(
            assign_once=assign,
            snapshot_endpoints=lambda: asyncio.sleep(0, result=[]),
            get_eligibility=lambda: {},
            on_update=lambda _q: None,
            on_allocated=lambda _q, s: asyncio.sleep(0, result=allocated.append(s)),
            on_late_allocated=lambda *_a: asyncio.sleep(0),
            on_alert=lambda *_a: None,
            on_log=lambda *_a: None,
            persist=lambda _l: None,
        )
        q = qm.enqueue(name=None, candidates=[{"gpu": "H100"}, {"gpu": "L4"}], mode="fallback")
        self.assertTrue(q["name"].startswith("colab-auto-"))
        final = await qm.wait_for_terminal(q["queueId"], timeout_sec=5)
        self.assertEqual(final["status"], "succeeded")
        self.assertEqual(final["candidates"][0]["status"], "skipped_400")
        self.assertEqual(final["candidates"][1]["status"], "allocated")
        self.assertTrue(final["name"].startswith("colab-l4-"))
        self.assertEqual(len(allocated), 1)
        await qm.shutdown()

    async def test_queue_412_pause_and_resume(self) -> None:
        attempt = 0

        async def assign(name, cand, _b, _n):
            nonlocal attempt
            attempt += 1
            if attempt == 1:
                return {"ok": False, "errorKind": "limit_412", "status": 412, "error": "too many sessions"}
            return {"ok": True, "session": {"name": name, "endpoint": "ep-t4", "hardwareLabel": "T4", "shapeLabel": "Standard"}}

        qm = QueueScheduler(
            assign_once=assign,
            snapshot_endpoints=lambda: asyncio.sleep(0, result=[]),
            get_eligibility=lambda: {},
            on_update=lambda _q: None,
            on_allocated=lambda *_a: asyncio.sleep(0),
            on_late_allocated=lambda *_a: asyncio.sleep(0),
            on_alert=lambda *_a: None,
            on_log=lambda *_a: None,
            persist=lambda _l: None,
        )
        q = qm.enqueue(name="s412", candidates=[{"gpu": "T4"}], mode="queue")
        paused = await qm.wait_for_terminal(q["queueId"], timeout_sec=5)
        self.assertEqual(paused["status"], "paused_412")
        qm.resume(q["queueId"])
        done = await qm.wait_for_terminal(q["queueId"], timeout_sec=5)
        self.assertEqual(done["status"], "succeeded")
        await qm.shutdown()

    async def test_queue_late_cancel_triggers_late_allocated_cleanup(self) -> None:
        gate = asyncio.Event()
        late_events = []

        async def assign(name, _cand, _b, _n):
            await gate.wait()
            return {"ok": True, "session": {"name": name, "endpoint": "ep-late", "hardwareLabel": "A100", "shapeLabel": "Standard"}}

        qm = QueueScheduler(
            assign_once=assign,
            snapshot_endpoints=lambda: asyncio.sleep(0, result=[]),
            get_eligibility=lambda: {},
            on_update=lambda _q: None,
            on_allocated=lambda *_a: asyncio.sleep(0),
            on_late_allocated=lambda t, s, m: asyncio.sleep(0, result=late_events.append((t["queueId"], s["endpoint"], m))),
            on_alert=lambda *_a: None,
            on_log=lambda *_a: None,
            persist=lambda _l: None,
        )
        q = qm.enqueue(name="slow", candidates=[{"gpu": "A100"}], mode="fallback")
        # Wait until trying
        for _ in range(50):
            cur = qm.get(q["queueId"])
            if cur and cur["candidates"][0]["status"] == "trying":
                break
            await asyncio.sleep(0.01)
        self.assertTrue(qm.cancel(q["queueId"]))
        cancelled = qm.get(q["queueId"])
        self.assertTrue(cancelled["cancellingInFlight"])
        self.assertEqual(cancelled["candidates"][0]["status"], "cancelled")

        # Release the slow in-flight assign
        gate.set()
        for _ in range(50):
            if late_events:
                break
            await asyncio.sleep(0.01)
        self.assertEqual(len(late_events), 1)
        self.assertEqual(late_events[0][1], "ep-late")
        settled = qm.get(q["queueId"])
        self.assertNotIn("cancellingInFlight", settled)
        self.assertIsNotNone(settled["candidates"][0].get("durationMs"))
        await qm.shutdown()

    async def test_keepalive_skips_when_busy_and_disables_after_failures(self) -> None:
        pings = []
        status_map = {"s1": "busy"}

        async def do_ping(name, mode):
            pings.append((name, mode))
            return {"ok": False, "errorKind": "error", "error": "boom"}

        ka = KeepAliveScheduler(
            get_session_status=lambda n: status_map.get(n, "missing"),
            ping=do_ping,
            stop_session=lambda *_a: asyncio.sleep(0),
            get_defaults=lambda: {"mode": "kernel", "intervalMin": 10, "maxHours": 4},
            on_update=lambda *_a: None,
            on_alert=lambda *_a: None,
            persist=lambda _m: None,
        )
        ka.configure("s1", enabled=True, mode="kernel", interval_min=2)
        ka._states["s1"]["nextPingAt"] = 1
        await ka.tick()
        self.assertEqual(len(pings), 0)
        self.assertEqual(ka.get("s1")["lastResult"], "skipped_busy")

        status_map["s1"] = "idle"
        for _ in range(3):
            ka._states["s1"]["nextPingAt"] = 1
            await ka.tick()
        self.assertFalse(ka.get("s1")["enabled"])
        self.assertEqual(len(pings), 3)

    async def test_job_cancel_force_stops_even_with_keep_true(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            script = os.path.join(td, "train.py")
            with open(script, "w", encoding="utf-8") as f:
                f.write("print('hi')\n")
            stopped = []
            interrupted = []
            exec_started = asyncio.Event()
            exec_release = asyncio.Event()

            async def assign(name, _c, _b, _n):
                return {"ok": True, "session": {"name": name, "endpoint": "ep-job", "hardwareLabel": "T4", "shapeLabel": "Standard"}}

            async def run_exec(**_kw):
                exec_started.set()
                await exec_release.wait()
                return {"ok": False, "exitCode": 1, "error": "interrupted"}

            qm = QueueScheduler(
                assign_once=assign,
                snapshot_endpoints=lambda: asyncio.sleep(0, result=[]),
                get_eligibility=lambda: {},
                on_update=lambda _q: None,
                on_allocated=lambda *_a: asyncio.sleep(0),
                on_late_allocated=lambda *_a: asyncio.sleep(0),
                on_alert=lambda *_a: None,
                on_log=lambda *_a: None,
                persist=lambda _l: None,
            )
            jr = JobRunner(
                queues=qm,
                upload=lambda *_a: asyncio.sleep(0, result={"ok": True}),
                execute_file=run_exec,
                download=lambda *_a: asyncio.sleep(0, result={"ok": True}),
                stop_session=lambda n, r: asyncio.sleep(0, result=stopped.append((n, r))),
                interrupt_session=lambda n: asyncio.sleep(0, result=interrupted.append(n)),
                on_update=lambda _j: None,
                on_alert=lambda *_a: None,
                persist=lambda _l: None,
            )
            job = jr.create(script_path=script, candidates=[{"gpu": "T4"}], keep=True, keep_on_error=True)
            await asyncio.wait_for(exec_started.wait(), timeout=3)
            self.assertTrue(jr.cancel(job["jobId"]))
            exec_release.set()
            final = await jr.wait_for_terminal(job["jobId"], timeout_sec=5)
            # Wait briefly for finally block to run stop_session
            for _ in range(50):
                if stopped:
                    break
                await asyncio.sleep(0.01)
            self.assertEqual(final["status"], "cancelled")
            self.assertEqual(len(interrupted), 1)
            self.assertEqual(len(stopped), 1)
            await qm.shutdown()
            await jr.shutdown()

    async def test_late_cancel_race_does_not_skip_stop_when_sync_saw_session(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            st = SlideStore(td)

            class FakeAdapter:
                config_path = None
                def configure(self, **_kw): return {}
                def get_config(self): return {"authProvider": "oauth2", "publicApiOverride": None, "colabBin": None}
                def list_endpoints(self): return {"ok": True, "endpoints": ["ep-pre"]}
                def assign_once(self, **_kw): return {"ok": False}
                def stop_session(self, **kw):
                    stopped.append(kw)
                    return {"ok": True, "endpoint": kw.get("endpoint")}

            stopped = []
            engine = RuntimeEngine(lambda *_a: None, adapter=FakeAdapter(), store=st, disable_loops=True)
            engine.sessions["existing"] = {"name": "existing", "endpoint": "ep-pre", "status": "idle"}

            # Capture snapshot before sync sees newly assigned ep-new
            engine._assign_snapshots["q1:A100"] = {"beforeEndpoints": {"ep-pre"}, "preOwners": {"ep-pre": "existing"}}
            engine.sessions["new-sess"] = {"name": "new-sess", "endpoint": "ep-new", "status": "idle"}

            await engine._on_late_allocated(
                {"queueId": "q1", "name": "new-sess"},
                {"name": "new-sess", "endpoint": "ep-new", "hardwareLabel": "A100"},
                {"beforeEndpoints": ["ep-pre"], "notebookHash": "q1:A100"},
            )
            self.assertEqual(len(stopped), 1)
            self.assertEqual(stopped[0]["endpoint"], "ep-new")
            await engine.shutdown()

    async def test_stop_and_prune_clear_bindings_and_log_events(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            st = SlideStore(td)
            stopped_eps = []

            class FakeAdapter:
                config_path = None
                def configure(self, **_kw): return {}
                def get_config(self): return {"authProvider": "oauth2", "publicApiOverride": None, "colabBin": None}
                def get_usage(self): return {"ok": True, "balance": 100.0, "rateHourly": 0.0, "assignmentsCount": 0}
                def sync_sessions(self): return {"ok": True, "sessions": [], "orphans": [], "pruned": ["gone-vm"]}
                def stop_session(self, **kw):
                    stopped_eps.append(kw)
                    return {"ok": True, "name": kw.get("name"), "endpoint": kw.get("endpoint") or "ep-1"}

            engine = RuntimeEngine(lambda *_a: None, adapter=FakeAdapter(), store=st, disable_loops=True)
            engine.sessions["s1"] = {"name": "s1", "endpoint": "ep-1", "status": "idle"}
            engine.bindings["s1"] = {"location": "local", "path": "/tmp/s1.ipynb", "hash": "h1", "mtimeMs": 1}
            engine.bindings["gone-vm"] = {"location": "local", "path": "/tmp/gone.ipynb", "hash": "h2", "mtimeMs": 2}
            st.save_bindings(engine.bindings)

            await engine.stop_session(name="s1", reason="ui_stop")
            self.assertNotIn("s1", engine.bindings)
            self.assertNotIn("s1", st.load_bindings())

            await engine.refresh_control_plane()
            self.assertNotIn("gone-vm", engine.bindings)
            self.assertNotIn("gone-vm", st.load_bindings())

            with open(st.log_path, "r", encoding="utf-8") as lf:
                log_txt = lf.read()
            self.assertIn("Stopped name=s1 endpoint=ep-1 reason=ui_stop", log_txt)
            self.assertIn("session_pruned", log_txt)
            await engine.shutdown()

    async def test_assign_timeout_watches_late_alloc_and_stops(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            st = SlideStore(td)
            import threading
            import time

            flag_seen: dict = {}
            stopped: list = []

            class SlowAdapter:
                config_path = None
                def configure(self, **_kw): return {}
                def get_config(self): return {"authProvider": "oauth2", "publicApiOverride": None, "colabBin": None}
                def get_usage(self): return {"ok": True, "balance": 100.0, "rateHourly": 0.0, "assignmentsCount": 0}
                def sync_sessions(self): return {"ok": True, "sessions": [], "orphans": [], "pruned": []}
                def assign_once(self, *, name, cancel_flag=None, **_kw):
                    flag_seen["flag"] = cancel_flag
                    time.sleep(0.18)
                    return {
                        "ok": True,
                        "session": {"name": name, "endpoint": "ep-slow", "hardwareLabel": "T4", "shapeLabel": "Standard"},
                        "lateCancelled": bool(cancel_flag is not None and cancel_flag.is_set()),
                    }
                def stop_session(self, **kw):
                    stopped.append(kw)
                    return {"ok": True, "endpoint": kw.get("endpoint")}

            engine = RuntimeEngine(lambda *_a: None, adapter=SlowAdapter(), store=st, disable_loops=True)
            res = await engine._assign_once_guarded("slow-t4", {"gpu": "T4"}, [], "q-to:T4", timeout_sec=0.05)
            self.assertFalse(res["ok"])
            self.assertEqual(res["errorKind"], "timeout")
            self.assertIsInstance(flag_seen.get("flag"), threading.Event)
            self.assertTrue(flag_seen["flag"].is_set())

            for _ in range(50):
                if stopped:
                    break
                await asyncio.sleep(0.02)
            self.assertEqual(len(stopped), 1)
            self.assertEqual(stopped[0]["endpoint"], "ep-slow")
            self.assertEqual(stopped[0]["reason"], "assign_timeout_late_alloc")
            await engine.shutdown()


if __name__ == "__main__":
    unittest.main()
