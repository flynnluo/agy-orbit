"""Unit tests for the slim colab_cli Python shim (scheduler/store tests now live in Rust)."""

from __future__ import annotations

import asyncio
import os
import sys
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


if __name__ == "__main__":
    unittest.main()
