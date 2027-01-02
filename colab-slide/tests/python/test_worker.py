"""Unit tests for the slim colab_cli Python shim (scheduler/store tests now live in Rust)."""

from __future__ import annotations

import asyncio
import ast
import builtins
import glob
import os
import sys
import threading
import unittest
from unittest import mock

_WORKER_DIR = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../worker"))
if _WORKER_DIR not in sys.path:
    sys.path.insert(0, _WORKER_DIR)

# Stub optional external runtime packages when testing in stdlib-only environments.
for _mod in ("requests", "colab_cli", "colab_cli.auth", "colab_cli.client", "colab_cli.common", "colab_cli.contents", "colab_cli.history", "colab_cli.runtime", "colab_cli.state", "colab_cli.utils"):
    if _mod not in sys.modules:
        sys.modules[_mod] = mock.MagicMock()

import adapter  # noqa: E402
import assign_ops  # noqa: E402
import diagnostics_ops  # noqa: E402
import session_actor  # noqa: E402


class SlimShimTests(unittest.TestCase):
    def test_redact_secrets_and_web_url(self) -> None:
        raw = "access_token=abcdef123456 Authorization: Bearer xyz987654321 ya29.a0AfH6SMCxyz123456"
        clean = adapter.redact_secrets(raw)
        self.assertNotIn("abcdef123456", clean)
        self.assertNotIn("xyz987654321", clean)
        self.assertNotIn("ya29.a0AfH6SMCxyz123456", clean)
        url = adapter.build_web_url("ep-1")
        self.assertIn("dbu=%2Ftun%2Fm%2Fep-1", url)

    def test_script_wrapper_preserves_future_file_argv(self) -> None:
        src = "from __future__ import annotations\nimport sys\nassert __file__ == '/tmp/a.py'\nassert sys.argv == ['/tmp/a.py', '--k']\n"
        wrapped = session_actor._build_script_runner_code(src, filename="/tmp/a.py", env_vars={"FOO": "bar"}, argv=["/tmp/a.py", "--k"])
        ns: dict = {}
        exec(compile(wrapped, "<wrapper>", "exec"), ns)
        self.assertEqual(os.environ.get("FOO"), "bar")
        os.environ.pop("FOO", None)

    def test_summarize_output_handles_stream_error_and_image(self) -> None:
        self.assertEqual(
            session_actor._summarize_output({"output_type": "stream", "name": "stdout", "text": "ok"}),
            {"type": "stream", "name": "stdout", "text": "ok"},
        )
        err = session_actor._summarize_output({"output_type": "error", "ename": "ValueError", "evalue": "bad", "traceback": []})
        self.assertEqual(err["type"], "error")
        img = session_actor._summarize_output({"output_type": "display_data", "data": {"image/png": "aGVsbG8="}})
        self.assertEqual(img["imageMime"], "image/png")

    def test_main_module_imports_without_nbformat(self) -> None:
        import main as shim_main

        self.assertTrue(callable(shim_main._dispatch_rpc))
        with self.assertRaises(ValueError):
            asyncio.run(shim_main._dispatch_rpc(mock.MagicMock(), "unknown_op", {}))

    def test_worker_modules_have_no_undefined_names(self) -> None:
        for path in sorted(glob.glob(os.path.join(_WORKER_DIR, "*.py"))):
            with open(path, encoding="utf-8") as fh:
                tree = ast.parse(fh.read(), path)
            defined = set(dir(builtins)) | {"__name__", "__file__", "__doc__", "__package__"}
            for node in ast.walk(tree):
                if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                    defined.add(node.name)
                elif isinstance(node, ast.Import):
                    for alias in node.names:
                        defined.add(alias.asname or alias.name.split(".")[0])
                elif isinstance(node, ast.ImportFrom):
                    for alias in node.names:
                        defined.add(alias.asname or alias.name)
                elif isinstance(node, ast.Name) and isinstance(node.ctx, (ast.Store, ast.Param)):
                    defined.add(node.id)
                elif isinstance(node, ast.arg):
                    defined.add(node.arg)
                elif isinstance(node, ast.ExceptHandler) and node.name:
                    defined.add(node.name)
            missing = sorted({
                (node.lineno, node.id)
                for node in ast.walk(tree)
                if isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load) and node.id not in defined
            })
            self.assertEqual(missing, [], f"Undefined names in {os.path.basename(path)}: {missing}")

    def test_assign_once_and_diagnostics_paths_resolve_imports(self) -> None:
        fake_proxy = mock.MagicMock(token="tok-1", url="https://example.invalid")
        fake_proxy.expires_at.return_value = "2099-01-01T00:00:00+00:00"
        fake_client = mock.MagicMock()
        fake_client.list_assignments.return_value = []
        fake_client.assign.return_value = mock.MagicMock(
            endpoint="ep-a100",
            runtime_proxy_info=fake_proxy,
        )
        fake_adapter = mock.MagicMock()
        fake_adapter._get_client.return_value = fake_client
        fake_adapter._serialize_session.return_value = {"name": "s1", "endpoint": "ep-a100"}
        fake_adapter._lock = threading.Lock()
        fake_adapter._creds = None
        fake_adapter._last_auth_error = None
        fake_adapter.auth_provider = diagnostics_ops.AuthProvider.ADC
        fake_adapter.get_config.return_value = {}

        with mock.patch.object(assign_ops, "PostAssignmentResponse", type("FakePost", (), {})), \
             mock.patch.object(assign_ops, "HIGH_MEM_ONLY_ACCELERATORS", set()), \
             mock.patch.dict(os.environ, {}, clear=False):
            out = assign_ops.assign_once(fake_adapter, name="s1", gpu="T4")
            self.assertTrue(out["ok"], out)
            fake_adapter.save_session.assert_called_once()
            os.environ.pop("COLAB_CLI_ASSIGN_RETRIES", None)

        fake_creds = mock.MagicMock()
        fake_creds.credentials = mock.MagicMock(token="tok-1")
        with mock.patch.object(diagnostics_ops, "get_credentials", return_value=fake_creds):
            diag = diagnostics_ops.run_diagnostics(fake_adapter, check_tokeninfo=False)
            self.assertTrue(diag["ok"])
            self.assertTrue(diag["auth"]["ok"])

        import inspect
        w_sig = list(inspect.signature(assign_ops.try_reconcile_assignment).parameters.keys())[1:]
        a_sig = list(inspect.signature(adapter.ColabAdapter._try_reconcile_assignment).parameters.keys())[1:]
        self.assertEqual(a_sig, w_sig)

    def test_adopt_auto_naming_and_rename_session(self) -> None:
        fake_proxy = mock.MagicMock(token="tok-1", url="https://example.invalid")
        fake_proxy.expires_at.return_value = None
        fake_accel = mock.MagicMock(value="A100")
        fake_variant = mock.MagicMock()
        fake_variant.name = "GPU"
        fake_shape = mock.MagicMock()
        fake_shape.name = "HIGH_RAM"
        fake_assignment = mock.MagicMock(
            endpoint="ep-web-1",
            runtime_proxy_info=fake_proxy,
            accelerator=fake_accel,
            variant=fake_variant,
            machine_shape=fake_shape,
        )

        class FakeStore:
            def __init__(self) -> None:
                self.items: dict = {}

            def list(self) -> dict:
                return dict(self.items)

            def get(self, name: str):
                return self.items.get(name)

            def add(self, state) -> None:
                self.items[state.name] = state

            def remove(self, name: str) -> None:
                self.items.pop(name, None)

        class FakeSessionState:
            def __init__(self, **kw) -> None:
                self.last_execution = None
                self.running = None
                self.kernel_id = None
                self.session_id = None
                self.__dict__.update(kw)

        store = FakeStore()
        inst = adapter.ColabAdapter.__new__(adapter.ColabAdapter)
        inst._lock = threading.RLock()
        inst._store = store
        inst._history = mock.MagicMock()
        fake_client = mock.MagicMock()
        fake_client.list_assignments.return_value = [fake_assignment]
        inst._get_client = lambda: fake_client

        with mock.patch.object(adapter, "SessionState", FakeSessionState), \
             mock.patch.object(adapter, "shape_display_label", return_value="High-RAM"):
            r1 = inst.adopt_orphan("ep-web-1")
            self.assertTrue(r1["ok"])
            self.assertEqual(r1["session"]["name"], "web-a100-1")

            r2 = inst.adopt_orphan("ep-web-1")
            self.assertTrue(r2["ok"])
            self.assertEqual(r2["session"]["name"], "web-a100-2")

            dup = inst.rename_session("web-a100-1", "web-a100-2")
            self.assertFalse(dup["ok"])
            self.assertIn("already exists", dup["error"])

            miss = inst.rename_session("nope", "x")
            self.assertFalse(miss["ok"])

            ren = inst.rename_session("web-a100-1", "train-main")
            self.assertTrue(ren["ok"])
            self.assertEqual(ren["oldName"], "web-a100-1")
            self.assertEqual(ren["session"]["name"], "train-main")
            self.assertIsNone(store.get("web-a100-1"))
            self.assertIsNotNone(store.get("train-main"))

    def test_session_actor_stale_ws_detection_and_retry(self) -> None:
        from concurrent.futures import ThreadPoolExecutor

        fake_adapter = mock.MagicMock()
        fake_adapter.get_session_refreshed.return_value = mock.MagicMock(
            token="tok", url="https://example.invalid", kernel_id="k1", session_id="s1"
        )
        pool = ThreadPoolExecutor(max_workers=1)
        actor = session_actor.SessionActor("s1", fake_adapter, lambda *_: None, io_pool=pool, exec_pool=pool)

        # Alive fresh unstarted runtime
        self.assertTrue(actor._is_runtime_alive_sync(mock.MagicMock(_kernel_client=None)))

        # Dead connection_ready
        ws_dead_ready = mock.MagicMock(shutting_down=False)
        ws_dead_ready.connection_ready.is_set.return_value = False
        rt_dead_ready = mock.MagicMock(_kernel_client=mock.MagicMock(_manager=mock.MagicMock(client=ws_dead_ready)))
        self.assertFalse(actor._is_runtime_alive_sync(rt_dead_ready))

        # Dead connection thread
        ws_dead_th = mock.MagicMock(shutting_down=False)
        ws_dead_th.connection_ready.is_set.return_value = True
        ws_dead_th.connection_thread.is_alive.return_value = False
        rt_dead_th = mock.MagicMock(_kernel_client=mock.MagicMock(_manager=mock.MagicMock(client=ws_dead_th)))
        self.assertFalse(actor._is_runtime_alive_sync(rt_dead_th))

        # Failed idle ping
        ws_bad_ping = mock.MagicMock(shutting_down=False)
        ws_bad_ping.connection_ready.is_set.return_value = True
        ws_bad_ping.connection_thread.is_alive.return_value = True
        ws_bad_ping.kernel_socket.sock.connected = True
        ws_bad_ping.kernel_socket.sock.ping.side_effect = OSError("broken pipe")
        actor._last_ws_used = session_actor.time.monotonic() - 60.0
        rt_bad_ping = mock.MagicMock(_kernel_client=mock.MagicMock(_manager=mock.MagicMock(client=ws_bad_ping)))
        self.assertFalse(actor._is_runtime_alive_sync(rt_bad_ping))

        # Transparent retry once on pre-output connection loss (run_silent)
        calls = {"n": 0}

        def _make_rt_silent(*_args, **_kw):
            rt = mock.MagicMock(_kernel_client=None)

            def _exec(*_a, **_k):
                calls["n"] += 1
                if calls["n"] == 1:
                    raise RuntimeError("Connection was lost.")
                return [{"output_type": "stream", "name": "stdout", "text": "recovered"}]

            rt.execute_code.side_effect = _exec
            return rt

        with mock.patch.object(session_actor, "ColabRuntime", side_effect=_make_rt_silent):
            res = actor._run_silent_sync("print(1)", "probe", 10.0)
            self.assertTrue(res["ok"])
            self.assertEqual(res["stdout"], "recovered")
            self.assertEqual(calls["n"], 2)

        # No retry when output was already emitted
        actor._invalidate_runtime_sync()
        exec_calls = {"n": 0}

        def _make_rt_partial(*_args, **_kw):
            rt = mock.MagicMock(_kernel_client=None)

            def _exec(*_a, output_hook=None, **_k):
                exec_calls["n"] += 1
                if output_hook:
                    output_hook({"output_type": "stream", "name": "stdout", "text": "partial"})
                raise RuntimeError("Connection was lost.")

            rt.execute_code.side_effect = _exec
            return rt

        with mock.patch.object(session_actor, "ColabRuntime", side_effect=_make_rt_partial):
            res2 = actor._execute_sync(
                run_id="r1", code="x", file_path=None, cells=None, origin="sidebar",
                cell_id="c1", env_vars=None, argv=None, timeout_sec=10.0,
                save_images_dir=None, log_history=False,
            )
            self.assertFalse(res2["ok"])
            self.assertEqual(exec_calls["n"], 1)

        pool.shutdown(wait=False)

    def test_assign_once_cancel_before_start_and_late_cancel_auto_unassign(self) -> None:
        fake_proxy = mock.MagicMock(token="tok-1", url="https://example.invalid")
        fake_proxy.expires_at.return_value = "2099-01-01T00:00:00+00:00"
        fake_client = mock.MagicMock()
        fake_client.list_assignments.return_value = []
        fake_adapter = mock.MagicMock()
        fake_adapter._get_client.return_value = fake_client
        fake_adapter._serialize_session.return_value = {"name": "s1", "endpoint": "ep-late"}
        fake_adapter._lock = threading.Lock()

        # 1. Pre-cancelled before assign starts: never calls client.assign
        pre_cancel = threading.Event()
        pre_cancel.set()
        with mock.patch.object(assign_ops, "PostAssignmentResponse", type("FakePost", (), {})), \
             mock.patch.object(assign_ops, "HIGH_MEM_ONLY_ACCELERATORS", set()):
            out0 = assign_ops.assign_once(fake_adapter, name="s1", gpu="T4", cancel_flag=pre_cancel)
            self.assertFalse(out0["ok"])
            self.assertEqual(out0["errorKind"], "cancelled")
            fake_client.assign.assert_not_called()

        # 2. Cancelled while client.assign is in flight: auto-unassigns without saving session
        mid_cancel = threading.Event()

        def _slow_assign(*_a, **_k):
            mid_cancel.set()
            return mock.MagicMock(endpoint="ep-late", runtime_proxy_info=fake_proxy)

        fake_client.assign.side_effect = _slow_assign
        with mock.patch.object(assign_ops, "PostAssignmentResponse", type("FakePost", (), {})), \
             mock.patch.object(assign_ops, "HIGH_MEM_ONLY_ACCELERATORS", set()):
            out1 = assign_ops.assign_once(fake_adapter, name="s1", gpu="T4", cancel_flag=mid_cancel)
            self.assertFalse(out1["ok"])
            self.assertTrue(out1.get("lateCancelled"))
            self.assertTrue(out1.get("autoStopped"))
            fake_adapter.save_session.assert_not_called()
            fake_client.unassign.assert_called_once_with("ep-late")


if __name__ == "__main__":
    unittest.main()
