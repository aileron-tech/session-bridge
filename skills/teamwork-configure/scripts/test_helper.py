"""REQ-060: the helper accepts only local admin URLs and protects credentials."""
import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location("helper", pathlib.Path(__file__).with_name("helper.py"))
assert spec is not None and spec.loader is not None
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)


class AdminUrlTests(unittest.TestCase):
    def test_accepts_only_exact_loopback_with_token(self):
        endpoint, token = helper.parse_admin_url("http://127.0.0.1:1234/#token=ABC234")
        self.assertEqual(endpoint, "http://127.0.0.1:1234/api/call")
        self.assertEqual(token, "ABC234")

    def test_rejects_remote_missing_token_and_malformed_url(self):
        for url in ("http://example.com:1234/#token=ABC234", "http://127.0.0.1:1234/", "http://127.0.0.1:1234/#token=bad"):
            with self.subTest(url=url), self.assertRaises(ValueError):
                helper.parse_admin_url(url)


if __name__ == "__main__":
    unittest.main()

class RequestTests(unittest.IsolatedAsyncioTestCase):
    """REQ-060: refused or redirected workflow calls cannot report success."""

    async def test_unauthorized_and_redirect_are_errors(self):
        import httpx

        for status in (401, 403, 302):
            transport = httpx.MockTransport(lambda request: httpx.Response(status))
            async with httpx.AsyncClient(transport=transport, follow_redirects=False) as client:
                with self.subTest(status=status), self.assertRaises(httpx.HTTPStatusError):
                    await helper.request(client, "http://127.0.0.1:1234/api/call", "ABC234", {"method": "workflow_check"})

    async def test_bridge_error_is_not_success(self):
        import httpx

        transport = httpx.MockTransport(lambda request: httpx.Response(200, json={"result": "error", "message": "refused"}))
        async with httpx.AsyncClient(transport=transport) as client:
            with self.assertRaises(ValueError):
                await helper.request(client, "http://127.0.0.1:1234/api/call", "ABC234", {"method": "workflow_check"})

class WorkflowTests(unittest.IsolatedAsyncioTestCase):
    """REQ-060: invalid preview and stale save never produce a success claim."""

    async def test_invalid_preview_never_saves(self):
        import json
        import tempfile
        from unittest.mock import AsyncMock, patch

        class Process:
            returncode = 0
            async def communicate(self):
                return b"http://127.0.0.1:1234/#token=ABC234", b""

        with tempfile.TemporaryDirectory() as folder:
            proposal = pathlib.Path(folder) / "proposal.json"
            proposal.write_text(json.dumps({"base_version": 1, "workflow": {"states": []}}))
            fake = AsyncMock(side_effect=[{"result": "workflow", "version": 1}, {"result": "workflow_check", "errors": ["invalid"]}])
            with patch.object(helper.asyncio, "create_subprocess_exec", AsyncMock(return_value=Process())), patch.object(helper, "request", fake), patch("builtins.print"):
                with self.assertRaises(ValueError):
                    await helper.run("/project", proposal, True, pathlib.Path(folder) / "backup.json")
            self.assertEqual(fake.await_count, 2)
            self.assertEqual(fake.await_args_list[-1].args[3]["method"], "workflow_check")

    async def test_stale_save_stops_without_readback(self):
        import json
        import tempfile
        from unittest.mock import AsyncMock, patch

        class Process:
            returncode = 0
            async def communicate(self):
                return b"http://127.0.0.1:1234/#token=ABC234", b""

        with tempfile.TemporaryDirectory() as folder:
            proposal = pathlib.Path(folder) / "proposal.json"
            proposal.write_text(json.dumps({"base_version": 4, "workflow": {"states": []}}))
            fake = AsyncMock(side_effect=[{"result": "workflow", "version": 4}, {"result": "workflow_check", "errors": []}, ValueError("conflict")])
            with patch.object(helper.asyncio, "create_subprocess_exec", AsyncMock(return_value=Process())), patch.object(helper, "request", fake), patch("builtins.print"):
                with self.assertRaises(ValueError):
                    await helper.run("/project", proposal, True, pathlib.Path(folder) / "backup.json")
            self.assertEqual(fake.await_count, 3)
            self.assertEqual(fake.await_args_list[-1].args[3]["version"], 4)
            self.assertNotIn("issue_versions", fake.await_args_list[-1].args[3])

    async def test_valid_save_forwards_checked_content_and_reads_back(self):
        import json
        import tempfile
        from unittest.mock import AsyncMock, patch

        class Process:
            returncode = 0
            async def communicate(self):
                return b"http://127.0.0.1:1234/#token=ABC234", b""

        workflow = {"states": [{"id": "defined"}]}
        with tempfile.TemporaryDirectory() as folder:
            proposal = pathlib.Path(folder) / "proposal.json"
            backup = pathlib.Path(folder) / "backup.json"
            proposal.write_text(json.dumps({"base_version": 4, "workflow": workflow, "moves": {}}))
            fake = AsyncMock(side_effect=[{"result": "workflow", "version": 4, "workflow": {}}, {"result": "workflow_check", "errors": []}, {"result": "workflow"}, {"result": "workflow", "version": 5, "workflow": workflow}])
            with patch.object(helper.asyncio, "create_subprocess_exec", AsyncMock(return_value=Process())), patch.object(helper, "request", fake), patch("builtins.print"):
                await helper.run("/project", proposal, True, backup)
            self.assertEqual(json.loads(backup.read_text())["version"], 4)
            self.assertEqual([call.args[3]["method"] for call in fake.await_args_list], ["workflow", "workflow_check", "user_save_workflow", "workflow"])
            self.assertEqual(fake.await_args_list[2].args[3]["workflow"], workflow)

    async def test_stale_proposal_refuses_before_save(self):
        import json
        import tempfile
        from unittest.mock import AsyncMock, patch

        class Process:
            returncode = 0
            async def communicate(self):
                return b"http://127.0.0.1:1234/#token=ABC234", b""

        with tempfile.TemporaryDirectory() as folder:
            proposal = pathlib.Path(folder) / "proposal.json"
            proposal.write_text(json.dumps({"base_version": 4, "workflow": {"states": []}}))
            fake = AsyncMock(return_value={"result": "workflow", "version": 5})
            with patch.object(helper.asyncio, "create_subprocess_exec", AsyncMock(return_value=Process())), patch.object(helper, "request", fake), patch("builtins.print"):
                with self.assertRaises(ValueError):
                    await helper.run("/project", proposal, True, pathlib.Path(folder) / "backup.json")
            self.assertEqual(fake.await_count, 1)

    def test_proposal_rejects_unknown_fields(self):
        with self.assertRaises(ValueError):
            helper.validate_proposal({"base_version": 4, "workflow": {}, "move": {}})

class DependencyTests(unittest.TestCase):
    """REQ-060: A clean Python environment reports its missing prerequisite."""

    def test_missing_httpx_has_actionable_error(self):
        import subprocess
        import sys
        result = subprocess.run([sys.executable, '-S', str(pathlib.Path(helper.__file__)), '--help'], capture_output=True, text=True, timeout=10)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('requires httpx', result.stderr)
        self.assertNotIn('Traceback', result.stderr)
