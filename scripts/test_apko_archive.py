"""Test the runtime contract that must survive apko archive finalization."""

import gzip
import hashlib
import json
from pathlib import Path
import tarfile
import tempfile
import unittest

import apko_archive


def _image(service):
    """Build the relevant subset of an apko image config."""
    binary, uid, _ = apko_archive.SERVICES[service]
    version = json.loads(apko_archive.APP_MANIFEST.read_text(encoding="utf-8"))[
        "version"
    ]
    return {
        "os": "linux",
        "history": [{"created_by": "apko"}],
        "rootfs": {"diff_ids": ["sha256:example"]},
        "config": {
            "Entrypoint": [binary],
            "User": uid,
            "Labels": {"org.opencontainers.image.version": version},
        },
    }


class ApkoArchiveTest(unittest.TestCase):
    """Protect health checks, image identity and non-root execution."""

    def test_healthcheck(self):
        """Docker and the history consumed by Trivy must agree."""
        for service, user, start in (
            ("backend", "10001:10001", 20),
            ("frontend", "65532:65532", 10),
        ):
            image = json.loads(
                apko_archive.runtime_config(_image(service), service)
            )
            self.assertEqual(image["rootfs"]["diff_ids"], ["sha256:example"])
            config = image["config"]
            self.assertEqual(config["User"], user)
            check = config["Healthcheck"]
            self.assertEqual(check["StartPeriod"], start * 1_000_000_000)
            command = [*config["Entrypoint"], "--healthcheck"]
            self.assertEqual(check["Test"], ["CMD", *command])
            record = image["history"][-1]
            self.assertTrue(record["empty_layer"])
            self.assertTrue(record["created_by"].startswith("HEALTHCHECK "))
            self.assertIn(json.dumps(command), record["created_by"])

    def test_unexpected_config(self):
        """Reject root, swapped executables and mismatched versions."""
        for key, value in (
            ("User", "0"),
            ("Entrypoint", ["/bin/sh"]),
            ("Labels", {"org.opencontainers.image.version": "wrong"}),
        ):
            image = _image("backend")
            image["config"][key] = value
            with self.assertRaises(ValueError):
                apko_archive.runtime_config(image, "backend")

    def test_archive(self):
        """OCI and legacy metadata point at identical configs and payloads."""
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)
            image = _image("backend")
            payload = b"test-layer"
            layer = gzip.compress(payload)
            manifest = [{"Layers": ["layer"], "Config": "config"}]
            with tarfile.open(path / "backend.tar", "w") as source:
                apko_archive.add_bytes(source, "layer", layer)
                apko_archive.add_bytes(
                    source, "manifest.json", json.dumps(manifest).encode()
                )
                apko_archive.add_bytes(
                    source, "config", json.dumps(image).encode()
                )
            with self.assertRaises(ValueError):
                apko_archive.prepare(path, "backend", "local")

            image["rootfs"]["diff_ids"] = [
                "sha256:" + hashlib.sha256(payload).hexdigest()
            ]
            with tarfile.open(path / "backend.tar", "a") as source:
                apko_archive.add_bytes(
                    source, "config", json.dumps(image).encode()
                )
            digest = apko_archive.prepare(path, "backend", "local")
            with tarfile.open(path / "blog-backend.tar") as result:
                (compat,) = json.load(result.extractfile("manifest.json"))
                (ref,) = json.load(result.extractfile("index.json"))[
                    "manifests"
                ]
                self.assertEqual(ref["digest"], digest)
                self.assertEqual(compat["RepoTags"], ["blog-backend:local"])
                self.assertEqual(
                    ref["annotations"]["io.containerd.image.name"],
                    "docker.io/library/blog-backend:local",
                )
                blob = apko_archive.blob_path
                oci = json.load(result.extractfile(blob(ref)))
                self.assertEqual(blob(oci["config"]), compat["Config"])
                name = blob(oci["layers"][0])
                self.assertEqual(compat["Layers"], [name])
                self.assertEqual(result.extractfile(name).read(), layer)
