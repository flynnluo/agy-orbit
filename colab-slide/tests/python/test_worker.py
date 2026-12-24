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


if __name__ == "__main__":
    unittest.main()
