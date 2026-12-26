"""Inspect the effective Docker filesystem without running or extracting it."""

import json
import pathlib
import sys
import tarfile

TOOLS = {
    "apk",
    "apt",
    "apt-get",
    "bash",
    "cargo",
    "cmake",
    "gcc",
    "node",
    "npm",
    "pnpm",
    "rustc",
    "sh",
    "trivy",
}


def main():
    """Check a Docker export from stdin and write the audit result to stdout."""
    entrypoint = sys.argv[1].lstrip("/")
    privileged = []
    unexpected = []
    count = 0
    entrypoint_found = False
    required_dirs = {}
    if entrypoint == "usr/local/bin/blog-backend":
        required_dirs = {"app": (0, 0, 0o755), "app/run": (10001, 10001, 0o750)}
    invalid_dirs = set(required_dirs)

    with tarfile.open(fileobj=sys.stdin.buffer, mode="r|*") as filesystem:
        for member in filesystem:
            count += 1
            path = member.name.removeprefix("./").lstrip("/")
            if member.isdir() and path in required_dirs:
                if (member.uid, member.gid, member.mode) == required_dirs[path]:
                    invalid_dirs.discard(path)
            if member.mode & 0o6000:
                privileged.append({"path": path, "mode": oct(member.mode)})
            if (
                pathlib.PurePosixPath(path).parent.name in {"bin", "sbin"}
                and pathlib.PurePosixPath(path).name in TOOLS
            ):
                unexpected.append(path)
            if path == entrypoint and member.isfile() and member.mode & 0o111:
                entrypoint_found = True

    json.dump(
        {
            "entries_examined": count,
            "entrypoint": entrypoint,
            "executable_entrypoint_found": entrypoint_found,
            "setuid_setgid": privileged,
            "unexpected_tool_paths": unexpected,
            "missing_or_invalid_directories": sorted(invalid_dirs),
        },
        sys.stdout,
        indent=2,
    )
    print()
    sys.exit(
        not entrypoint_found or bool(privileged or unexpected or invalid_dirs)
    )


if __name__ == "__main__":
    main()
