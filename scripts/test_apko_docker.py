"""Test the runtime contract that must survive apko to Docker conversion."""

import json
from pathlib import Path
import unittest

import apko_docker


def _image(service):
    """Build the relevant subset of an apko image config."""
    binary, uid, _ = apko_docker.SERVICES[service]
    version = json.loads(Path("frontend/package.json").read_text())["version"]
    return {
        "history": [{"created_by": "apko"}],
        "rootfs": {"diff_ids": ["sha256:example"]},
        "config": {
            "Entrypoint": [binary],
            "User": uid,
            "Labels": {"org.opencontainers.image.version": version},
        },
    }


class ApkoDockerTest(unittest.TestCase):
    """Protect health checks, image identity and non-root execution."""

    def test_healthcheck(self):
        """Docker and the history consumed by Trivy must agree."""
        for service, user, start in (
            ("backend", "10001:10001", 20),
            ("frontend", "65532:65532", 10),
        ):
            image = json.loads(
                apko_docker.docker_config(_image(service), service)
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
                apko_docker.docker_config(image, "backend")
