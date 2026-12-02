"""Select the verification and binary targets for one release version."""

import json
import os
import re
import tomllib
from dataclasses import asdict, dataclass
from pathlib import Path


@dataclass(frozen=True)
class Target:
    os: str
    target: str
    asset: str
    built: str


@dataclass(frozen=True)
class ReleasePlan:
    all_platforms: bool
    test_os: tuple[str, ...]
    builds: tuple[Target, ...]


MACOS = (
    Target(
        "macos-latest",
        "aarch64-apple-darwin",
        "session-bridge-aarch64-apple-darwin",
        "session-bridge",
    ),
    Target(
        "macos-15-intel",
        "x86_64-apple-darwin",
        "session-bridge-x86_64-apple-darwin",
        "session-bridge",
    ),
)
WINDOWS = Target(
    "windows-latest",
    "x86_64-pc-windows-msvc",
    "session-bridge-x86_64-pc-windows-msvc.exe",
    "session-bridge.exe",
)
LINUX = Target(
    "ubuntu-latest",
    "x86_64-unknown-linux-gnu",
    "session-bridge-x86_64-unknown-linux-gnu",
    "session-bridge",
)


def release_plan(version: str) -> ReleasePlan | None:
    if (
        re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version)
        is None
    ):
        return None
    all_platforms = version.rsplit(".", 1)[1] == "0"
    if all_platforms:
        return ReleasePlan(
            True,
            ("macos-latest", "windows-latest", "ubuntu-latest"),
            MACOS + (WINDOWS, LINUX),
        )
    return ReleasePlan(False, ("macos-15-intel",), MACOS)


def main() -> None:
    package = tomllib.loads(Path("Cargo.toml").read_text()).get("package")
    version = package.get("version") if isinstance(package, dict) else None
    if not isinstance(version, str):
        raise SystemExit("Cargo.toml must contain a package version")
    plan = release_plan(version)
    if plan is None:
        raise SystemExit("Release version must be X.Y.Z without a prerelease suffix")
    tag = os.environ.get("RELEASE_TAG", "")
    if tag and tag != f"v{version}":
        raise SystemExit(f"Release tag {tag} does not match package version {version}")
    outputs = {
        "all_platforms": str(plan.all_platforms).lower(),
        "macos_runner": plan.test_os[0],
        "test_matrix": json.dumps({"os": plan.test_os}, separators=(",", ":")),
        "build_matrix": json.dumps(
            {"include": [asdict(target) for target in plan.builds]},
            separators=(",", ":"),
        ),
    }
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as output:
        for name, value in outputs.items():
            output.write(f"{name}={value}\n")
    print(
        f"Version {version}: {len(plan.builds)} binary targets; tests on {', '.join(plan.test_os)}"
    )


if __name__ == "__main__":
    main()
