#!/usr/bin/env python3
"""Read and validate a project workflow through the local admin service."""
import argparse
import asyncio
import json
import pathlib
import re
import sys
from urllib.parse import urlsplit

try:
    import httpx
except ModuleNotFoundError as error:
    if error.name != "httpx":
        raise
    raise SystemExit("This helper requires httpx; install it in the Python environment used to run the helper.") from None


def parse_admin_url(url: str) -> tuple[str, str]:
    parts = urlsplit(url.strip())
    if (parts.scheme != "http" or parts.hostname != "127.0.0.1" or not parts.port
            or parts.username is not None or parts.password is not None
            or parts.path != "/" or parts.query):
        raise ValueError("Expected a local bridge admin URL")
    match = re.fullmatch(r"token=([A-Z2-7]+)", parts.fragment)
    if match is None:
        raise ValueError("Invalid local admin credential")
    return f"http://127.0.0.1:{parts.port}/api/call", match.group(1)


def validate_proposal(data: object) -> dict:
    if not isinstance(data, dict) or set(data) - {"base_version", "workflow", "moves"}:
        raise ValueError("Unknown proposal fields")
    if type(data.get("base_version")) is not int or data["base_version"] < 0:
        raise ValueError("A non-negative base version is required")
    if not isinstance(data.get("workflow"), dict) or not isinstance(data.get("moves", {}), dict):
        raise ValueError("Invalid proposal")
    return data


async def request(client: httpx.AsyncClient, endpoint: str, token: str, payload: object) -> dict:
    response = await client.post(endpoint, headers={"Authorization": f"Bearer {token}"}, json=payload)
    response.raise_for_status()
    result = response.json()
    if not isinstance(result, dict) or result.get("result") in ("error", "conflict"):
        raise ValueError("Bridge refused the workflow operation")
    return result


async def run(project: str, proposal: pathlib.Path | None, apply: bool, backup: pathlib.Path | None) -> None:
    process = await asyncio.create_subprocess_exec(
        "session-bridge", "admin", "--no-open", stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.DEVNULL,
    )
    stdout, _ = await process.communicate()
    if process.returncode != 0:
        raise ValueError("Could not open the local admin service")
    endpoint, token = parse_admin_url(stdout.decode("utf-8"))
    async with httpx.AsyncClient(trust_env=False, follow_redirects=False, timeout=10) as client:
        current = await request(client, endpoint, token, {"method": "workflow", "project": project})
        if current.get("result") != "workflow" or not isinstance(current.get("version"), int):
            raise ValueError("Unexpected workflow response")
        if backup is not None:
            with backup.open("x", encoding="utf-8") as target:
                json.dump(current, target, indent=2)
        print(json.dumps(current, indent=2))
        if proposal is not None:
            data = validate_proposal(json.loads(proposal.read_text(encoding="utf-8")))
            if data["base_version"] != current["version"]:
                raise ValueError("Proposal is based on a stale workflow version")
            preview = await request(client, endpoint, token, {
                "method": "workflow_check", "project": project,
                "workflow": data["workflow"], "moves": data.get("moves", {}),
            })
            if preview.get("result") != "workflow_check" or not isinstance(preview.get("errors"), list):
                raise ValueError("Unexpected validation response")
            print(json.dumps(preview, indent=2))
            if preview["errors"]:
                raise ValueError("Workflow validation failed")
            if apply:
                if backup is None:
                    raise ValueError("A new backup path is required")
                payload = {"method": "user_save_workflow", "project": project,
                           "version": data["base_version"], "workflow": data["workflow"],
                           "moves": data.get("moves", {})}
                await request(client, endpoint, token, payload)
                saved = await request(client, endpoint, token, {"method": "workflow", "project": project})
                print(json.dumps(saved, indent=2))
                if saved.get("result") != "workflow" or saved.get("workflow") != data["workflow"]:
                    raise ValueError("Readback differs from the saved proposal")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", help="Absolute project path")
    parser.add_argument("--proposal", type=pathlib.Path, help="JSON with workflow and optional moves")
    parser.add_argument("--apply", action="store_true", help="Save the checked proposal as the user running this command")
    parser.add_argument("--backup", type=pathlib.Path, help="New file for the pre-change workflow export")
    args = parser.parse_args()
    if args.apply and (args.proposal is None or args.backup is None):
        parser.error("--apply requires --proposal and --backup")
    if not pathlib.Path(args.project).is_absolute():
        parser.error("project must be absolute")
    try:
        asyncio.run(run(args.project, args.proposal, args.apply, args.backup))
    except (OSError, ValueError, KeyError, UnicodeError, httpx.HTTPError):
        print("Workflow operation failed; inspect the project before retrying because a save may have completed.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
