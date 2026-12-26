"""Add Docker health metadata to a single-platform apko Docker archive."""

import hashlib
import io
import json
from pathlib import Path
import sys
import tarfile

# The apko config schema has no Docker HEALTHCHECK or EXPOSE fields.
SERVICES = {
    "backend": ("/usr/local/bin/blog-backend", "10001", 20),
    "frontend": ("/usr/local/bin/blog-gateway", "65532", 10),
}


def docker_config(image, service):
    """Validate the runtime contract and add Docker-specific metadata."""
    entrypoint, uid, start = SERVICES[service]
    config = image["config"]
    if config["Entrypoint"] != [entrypoint] or config["User"] != uid:
        raise ValueError("Unexpected apko entrypoint or user")
    version = json.loads(Path("frontend/package.json").read_text())["version"]
    if config["Labels"]["org.opencontainers.image.version"] != version:
        raise ValueError("Image version differs from application version")
    config["User"] = f"{uid}:{uid}"
    config["ExposedPorts"] = {"8080/tcp": {}}
    command = [entrypoint, "--healthcheck"]
    config["Healthcheck"] = {
        "Test": ["CMD", *command],
        "Interval": 10_000_000_000,
        "Timeout": 5_000_000_000,
        "Retries": 5,
        "StartPeriod": start * 1_000_000_000,
    }
    # Trivy reconstructs the Dockerfile from history for Docker CIS 4.6.
    for instruction in (
        f"USER {uid}:{uid}",
        "EXPOSE 8080/tcp",
        f"HEALTHCHECK --interval=10s --timeout=5s --retries=5 "
        f"--start-period={start}s CMD {json.dumps(command)}",
    ):
        image["history"].append(
            {"created_by": instruction, "empty_layer": True}
        )
    return json.dumps(image).encode()


def add_bytes(archive, name, data):
    """Write a regular file without extracting any archive entries."""
    info = tarfile.TarInfo(name)
    info.size = len(data)
    archive.addfile(info, io.BytesIO(data))


def prepare(directory, service):
    """Keep apko's compressed layer intact and load by immutable ID only."""
    with tarfile.open(directory / f"{service}.tar") as source:
        (manifest,) = json.load(source.extractfile("manifest.json"))
        (layer,) = manifest["Layers"]
        image = json.load(source.extractfile(manifest["Config"]))
        config = docker_config(image, service)
        digest = hashlib.sha256(config).hexdigest()
        manifest["Config"] = f"{digest}.json"
        manifest["RepoTags"] = []
        with tarfile.open(directory / f"{service}.docker.tar", "w") as out:
            out.addfile(source.getmember(layer), source.extractfile(layer))
            add_bytes(out, manifest["Config"], config)
            add_bytes(out, "manifest.json", json.dumps([manifest]).encode())
        print(json.dumps(image["rootfs"]["diff_ids"]))


if __name__ == "__main__":
    prepare(Path(sys.argv[1]), sys.argv[2])
