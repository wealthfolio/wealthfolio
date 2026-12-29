import unittest
from pathlib import Path


class DockerRuntimeTests(unittest.TestCase):
    def test_runtime_uses_dhi_and_preserves_non_root_user(self):
        dockerfile = (Path(__file__).parents[2] / "Dockerfile").read_text()
        runtime = dockerfile.rsplit("\nFROM ", 1)[1]

        self.assertTrue(
            runtime.startswith("dhi.io/alpine-base:3.24 AS runtime\n"),
            "the final runtime stage must use the DHI Alpine 3.24 base",
        )
        self.assertLess(runtime.index("USER root"), runtime.index("RUN addgroup"))
        self.assertLess(runtime.index("RUN addgroup"), runtime.index("USER 1000:1000"))


if __name__ == "__main__":
    unittest.main()
