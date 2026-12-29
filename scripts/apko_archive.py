"""Finalize a single-platform apko image without a container daemon."""

import gzip
import hashlib
import io
import json
from pathlib import Path
import sys
import tarfile

APP_MANIFEST = Path(__file__).resolve().parents[1] / "frontend" / "package.json"

# The apko config schema has no Docker HEALTHCHECK or EXPOSE fields.
SERVICES = {
    "backend": ("/usr/local/bin/blog-backend", "10001", 20),
    "frontend": ("/usr/local/bin/blog-gateway", "65532", 10),
}


def runtime_config(image, service):
    """Validate the runtime contract and add Docker-specific metadata."""
    entrypoint, uid, start = SERVICES[service]
    config = image["config"]
    if config["Entrypoint"] != [entrypoint] or config["User"] != uid:
        raise ValueError("Unexpected apko entrypoint or user")
    version = json.loads(APP_MANIFEST.read_text(encoding="utf-8"))["version"]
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


OCI = "application/vnd.oci.image."


def descriptor(data, kind):
    """Describe an immutable blob in the OCI image layout."""
    return {
        "mediaType": OCI + kind,
        "size": len(data),
        "digest": "sha256:" + hashlib.sha256(data).hexdigest(),
    }


def blob_path(item):
    """Return the file name used by both archive readers."""
    return "blobs/" + item["digest"].replace(":", "/")


def prepare(directory, service, tag):
    """Share one config and one unchanged apko layer between ORAS and Trivy."""
    with tarfile.open(directory / f"{service}.tar") as source:
        (original,) = json.load(source.extractfile("manifest.json"))
        (layer_path,) = original["Layers"]
        image = json.load(source.extractfile(original["Config"]))
        layer = source.extractfile(layer_path).read()
    diff_id = descriptor(gzip.decompress(layer), "layer.v1.tar")["digest"]
    if image["rootfs"]["diff_ids"] != [diff_id] or image["os"] != "linux":
        raise ValueError("Invalid apko root filesystem")

    config = runtime_config(image, service)
    manifest = {
        "schemaVersion": 2,
        "mediaType": OCI + "manifest.v1+json",
        "config": descriptor(config, "config.v1+json"),
        "layers": [descriptor(layer, "layer.v1.tar+gzip")],
    }
    data = json.dumps(manifest).encode()
    ref = descriptor(data, "manifest.v1+json")
    ref["annotations"] = {
        "org.opencontainers.image.ref.name": tag,
        "io.containerd.image.name": f"docker.io/library/blog-{service}:{tag}",
    }
    index = {"schemaVersion": 2, "manifests": [ref]}
    # Legacy importers read manifest.json. ORAS follows the OCI index.
    compat = {
        "Config": blob_path(manifest["config"]),
        "Layers": [blob_path(manifest["layers"][0])],
        "RepoTags": [f"blog-{service}:{tag}"],
    }
    with tarfile.open(directory / f"blog-{service}.tar", "w") as out:
        add_bytes(out, "oci-layout", b'{"imageLayoutVersion":"1.0.0"}')
        add_bytes(out, "index.json", json.dumps(index).encode())
        add_bytes(out, blob_path(ref), data)
        add_bytes(out, compat["Config"], config)
        add_bytes(out, compat["Layers"][0], layer)
        add_bytes(out, "manifest.json", json.dumps([compat]).encode())
    return ref["digest"]


if __name__ == "__main__":
    print(prepare(Path(sys.argv[1]), sys.argv[2], sys.argv[3]))
