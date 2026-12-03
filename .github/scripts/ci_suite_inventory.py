"""Compare Rust integration suites with the CI test job's explicit selectors."""

import re
import shlex
import subprocess
import sys
from pathlib import Path


def selectors(workflow: str) -> set[str]:
    lines = workflow.splitlines()
    job = False
    found_job = False
    commands: list[str] = []
    index = 0
    while index < len(lines):
        line = lines[index]
        if re.match(r"^  [A-Za-z_][\w-]*:\s*(?:#.*)?$", line):
            job = bool(re.match(r"^  test:\s*(?:#.*)?$", line))
            found_job |= job
        match = re.match(r"^(\s*)(?:-\s+)?run:\s*(.*)$", line) if job else None
        if match:
            indentation = len(match.group(1))
            value = match.group(2).strip()
            if value in ("|", ">", "|-", ">-"):
                block: list[str] = []
                index += 1
                while index < len(lines):
                    part = lines[index]
                    if part.strip() and len(part) - len(part.lstrip()) <= indentation:
                        break
                    block.append(part.strip())
                    index += 1
                commands.append("\n".join(block))
                continue
            commands.append(value)
        index += 1
    if not found_job or not commands:
        raise ValueError("CI test job or its run steps not found")
    found: set[str] = set()
    for command in commands:
        command = re.sub(r"\\\s*\n", " ", command)
        for line in command.splitlines():
            tokens = shlex.split(line, comments=True)
            if len(tokens) < 2 or tokens[:2] != ["cargo", "test"]:
                continue
            for position, token in enumerate(tokens):
                if token == "--":
                    break
                if token == "--test":
                    if position + 1 == len(tokens) or tokens[position + 1].startswith(
                        "-"
                    ):
                        raise ValueError("--test requires a suite name")
                    found.add(tokens[position + 1])
    if not found:
        raise ValueError("CI test job has no explicit suite selectors")
    return found


def compare(
    expected: set[str], selected: set[str]
) -> tuple[tuple[str, ...], tuple[str, ...]]:
    return tuple(sorted(expected - selected)), tuple(sorted(selected - expected))


def main() -> int:
    try:
        root = Path.cwd()
        expected = {path.stem for path in (root / "tests").glob("*.rs")}
        if not expected:
            raise ValueError("no top-level Rust integration suites found")
        selected = selectors((root / ".github/workflows/ci.yml").read_text())
        missing, unknown = compare(expected, selected)
        revision = subprocess.run(
            ["git", "rev-parse", "HEAD"], capture_output=True, text=True, check=False
        )
        print(
            f"Source revision: {revision.stdout.strip() if revision.returncode == 0 else 'unavailable'}"
        )
        print(f"Expected: {len(expected)}; selected: {len(selected)}")
        print(f"Missing: {', '.join(missing) or 'none'}")
        print(f"Unknown: {', '.join(unknown) or 'none'}")
        return int(bool(missing or unknown))
    except (OSError, ValueError) as error:
        print(f"Suite inventory error: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
