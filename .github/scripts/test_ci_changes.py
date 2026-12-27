import unittest
import subprocess
import tempfile
import os
import textwrap
from pathlib import Path

from ci_changes import classify


class ChangeDetectionTests(unittest.TestCase):
    def assert_jobs(self, paths, *expected):
        self.assertEqual({name for name, enabled in classify(paths).items() if enabled}, set(expected))

    def test_frontend_paths(self):
        self.assert_jobs(["apps/frontend/src/app.tsx"], "frontend", "formatting")
        self.assert_jobs(["packages/ui/src/button.tsx"], "frontend", "formatting", "addon_sandbox")

    def test_docs_only(self):
        self.assert_jobs(["docs/design.md", "AGENTS.md"], "formatting")

    def test_connect_defaults_cover_every_consumer(self):
        self.assert_jobs(["config/connect.defaults.json"], "frontend", "rust", "formatting", "android", "ios", "addon_sandbox")

    def test_timeout_policy_covers_every_consumer(self):
        self.assert_jobs(["config/timeouts.json"], "frontend", "rust", "formatting", "android", "ios", "addon_sandbox")

    def test_native_paths(self):
        for path in ["apps/tauri/src/lib.rs", "Cargo.lock", "Cargo.toml", ".cargo/config.toml", ".config/hakari.toml"]:
            with self.subTest(path=path):
                self.assert_jobs([path], "rust", "android", "ios")

    def test_server_only(self):
        self.assert_jobs(["apps/server/src/main.rs"], "rust")

    def test_application_csp_contract(self):
        self.assert_jobs(["apps/server/src/api.rs"], "frontend", "rust")
        self.assert_jobs(["apps/frontend/index.html"], "frontend", "formatting", "addon_sandbox")

    def test_shared_workflows(self):
        self.assert_jobs([".github/workflows/pr-check.yml"], "frontend", "rust", "formatting", "android", "ios", "addon_sandbox")

    def test_tauri_configuration(self):
        self.assert_jobs(["apps/tauri/tauri.conf.json"], "frontend", "rust", "android", "ios")

    def test_dependency_manifests(self):
        self.assert_jobs(["pnpm-lock.yaml"], "frontend", "formatting", "android", "ios", "addon_sandbox")

    def test_addon_runtime_and_harness_changes_require_browsers(self):
        for path in [
            "apps/frontend/src/addons/iframe/addon-sandbox-entry.tsx",
            "apps/frontend/src/addons/activation-coordinator.ts",
            "apps/frontend/addon-sandbox.html",
            "packages/addon-sdk/src/index.ts",
            "packages/addon-dev-tools/dev-server.js",
            "e2e/addon-sandbox/addon-sandbox.spec.ts",
            "scripts/run-addon-sandbox-e2e.mjs",
            "playwright.addon-sandbox.config.ts",
        ]:
            with self.subTest(path=path):
                self.assert_jobs([path], "frontend", "formatting", "addon_sandbox")

    def test_shared_sandbox_inputs_require_browsers(self):
        for path in [
            "apps/frontend/src/lib/id.ts", "apps/frontend/src/lib/utils.ts",
            "apps/frontend/src/lib/entity-image-registry.ts", "apps/frontend/src/lib/types.ts",
            "apps/frontend/src/i18n/interpolation.ts", "apps/frontend/src/i18n/locales/ar/ui.json",
            "apps/frontend/src/globals.css", "apps/frontend/src/themes/definitions/classic.css",
            "apps/frontend/vite.config.ts", "apps/frontend/vite.addon-sandbox.config.ts",
            "apps/frontend/scripts/verify-addon-sandbox-runtime.mjs",
            "apps/frontend/tsconfig.json", "apps/frontend/tsconfig.node.json",
            "tsconfig.base.json", ".node-version", ".npmrc",
        ]:
            with self.subTest(path=path):
                self.assert_jobs([path], "frontend", "formatting", "addon_sandbox")

    def test_unrelated_changes_do_not_require_browsers(self):
        for path in [
            "apps/frontend/src/pages/holdings/holdings-page.tsx",
            "apps/frontend/src/pages/net-worth/net-worth-content.tsx",
            "e2e/net-worth/layout.spec.ts", "playwright.net-worth.config.ts",
            "docs/addons/addon-getting-started.md", "packages/ui/README.md",
            "apps/frontend/src/addons/README.md", "crates/core/src/addons/network.rs",
        ]:
            with self.subTest(path=path):
                self.assertFalse(classify([path])["addon_sandbox"])

    def test_addon_requirement_survives_mixed_changes(self):
        paths = ["apps/frontend/src/addons/iframe/deleted.ts", "docs/addons.md"]
        for ordered in [paths, list(reversed(paths))]:
            self.assert_jobs(ordered, "frontend", "formatting", "addon_sandbox")

    def test_docker(self):
        self.assert_jobs(["Dockerfile"], "frontend", "rust", "formatting")

    def test_mixed_changes(self):
        self.assert_jobs(["apps/frontend/src/app.tsx", "crates/core/src/lib.rs"], "frontend", "rust", "formatting", "android", "ios")

    def test_cross_area_rename_includes_both_paths(self):
        with tempfile.TemporaryDirectory() as root:
            def git(*args):
                return subprocess.check_output(["git", "-C", root, *args])
            git("init", "-q")
            source = Path(root) / "apps/frontend/src/addons/example.ts"
            source.parent.mkdir(parents=True)
            source.write_text("export const example = 1;\n")
            git("add", ".")
            git("-c", "user.name=CI test", "-c", "user.email=ci@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "fixture")
            destination = Path(root) / "crates/example/example.ts"
            destination.parent.mkdir(parents=True)
            source.rename(destination)
            git("add", "-A")
            paths = git("diff", "--cached", "--no-renames", "--name-only", "-z", "HEAD").decode().strip("\0").split("\0")
            self.assert_jobs(paths, "frontend", "rust", "formatting", "android", "ios", "addon_sandbox")

    def test_shared_rust_only_checks_mobile(self):
        for path in ["crates/core/src/addons/network.rs", "crates/core/src/addons/tests.rs",
                     "crates/market-data/src/lib.rs", "crates/new-crate/src/lib.rs"]:
            with self.subTest(path=path):
                self.assert_jobs([path], "rust", "android", "ios")

    def test_native_dependencies_and_http_require_mobile_checks(self):
        for path in ["crates/core/Cargo.toml", "crates/new-crate/build.rs", "crates/http/src/lib.rs"]:
            with self.subTest(path=path):
                self.assert_jobs([path], "rust", "android", "ios")

    def test_platform_specific_files(self):
        for platform, paths in {
            "android": ["apps/tauri/gen/android/app/build.gradle.kts", "apps/tauri/icons/android/icon.png",
                        "apps/tauri/tauri.android.conf.json", "apps/tauri/capabilities/android.json"],
            "ios": ["apps/tauri/gen/apple/project.yml", "apps/tauri/Info.ios.plist",
                    "apps/tauri/icons/ios/icon.png", "apps/tauri/tauri.ios.conf.json",
                    "apps/tauri/capabilities/ios.json", "apps/tauri/scripts/sync-ios-composer-icon.mjs"],
        }.items():
            for path in paths:
                with self.subTest(path=path):
                    self.assert_jobs([path], "rust", platform)

    def test_mixed_native_and_shared_code_is_order_independent(self):
        paths = ["Cargo.lock", "crates/core/src/lib.rs"]
        for ordered in [paths, list(reversed(paths))]:
            self.assert_jobs(ordered, "rust", "android", "ios")

    def test_server_manifest_does_not_trigger_mobile(self):
        self.assert_jobs(["apps/server/Cargo.toml"], "rust")

    def test_docs_inside_native_directories(self):
        self.assert_jobs(["crates/http/README.md", "apps/tauri/gen/android/README.md"], "formatting")

    def test_no_changes(self):
        self.assert_jobs([])


class BrowserCheckWorkflowTests(unittest.TestCase):
    def test_browser_install_and_execution_share_the_path_filter(self):
        workflow = (Path(__file__).parents[1] / "workflows/pr-check.yml").read_text()
        self.assertIn("addon_sandbox: ${{ steps.filter.outputs.addon_sandbox }}", workflow)
        addon_job = workflow.split("  addon-sandbox:\n")[1].split("\n  frontend-tests:\n")[0]
        self.assertIn("if: needs.changes.outputs.addon_sandbox == 'true'", addon_job)
        self.assertNotIn("pnpm test:e2e:net-worth", workflow)
        self.assertIn("pnpm exec playwright install --with-deps chromium firefox webkit", addon_job)
        self.assertIn("pnpm test:e2e:addon-sandbox", addon_job)


class CacheWarmSyncTests(unittest.TestCase):
    def test_pr_rust_jobs_match_cache_warm_flags_and_key(self):
        workflows = Path(__file__).parents[1] / "workflows"
        pr_check = (workflows / "pr-check.yml").read_text()
        cache_warm = (workflows / "cache-warm.yml").read_text()
        warm_job = cache_warm.split("  warm-pr-check:\n")[1].split("\n  warm-docker-deps:\n")[0]

        expected_rustflags = 'RUSTFLAGS: "-C debuginfo=0"'
        self.assertIn(expected_rustflags, warm_job)
        self.assertIn("shared-key: pr-rust-check", warm_job)

        for job_header, next_header in [
            ("  rust-lint:\n", "\n  rust-tests-storage-server:\n"),
            ("  rust-tests-storage-server:\n", "\n  rust-tests-workspace:\n"),
            ("  rust-tests-workspace:\n", "\n  android-check:\n"),
        ]:
            job_block = pr_check.split(job_header)[1].split(next_header)[0]
            self.assertIn(expected_rustflags, job_block, job_header.strip())
            self.assertIn("shared-key: pr-rust-check", job_block, job_header.strip())
            self.assertIn("save-if: false", job_block, job_header.strip())

    def test_split_rust_test_jobs_cover_every_excluded_crate(self):
        pr_check = (Path(__file__).parents[1] / "workflows/pr-check.yml").read_text()
        rust_lint = " ".join(
            pr_check.split("  rust-lint:\n")[1]
            .split("\n  rust-tests-storage-server:\n")[0]
            .split()
        )
        storage_server = " ".join(
            pr_check.split("  rust-tests-storage-server:\n")[1]
            .split("\n  rust-tests-workspace:\n")[0]
            .split()
        )
        workspace = " ".join(
            pr_check.split("  rust-tests-workspace:\n")[1]
            .split("\n  android-check:\n")[0]
            .split()
        )
        for crate in ["wealthfolio-storage-sqlite", "wealthfolio-server"]:
            self.assertIn(f"--exclude {crate}", workspace)
            self.assertIn(f"-p {crate}", storage_server)
        self.assertIn("cargo test --locked --workspace --doc", workspace)
        self.assertIn("cargo check --locked -p wealthfolio-server --release", storage_server)
        self.assertIn("-p wealthfolio-ai --features test-utils", rust_lint)


class BuildStatusTests(unittest.TestCase):
    def run_gate(self, **overrides):
        workflow = (Path(__file__).parents[1] / "workflows/pr-check.yml").read_text()
        script = textwrap.dedent(workflow.split('      - name: Check build status\n')[1].split('        run: |\n')[1])
        env = dict(os.environ, CHANGES_RESULT="success")
        for job in ["FRONTEND", "ADDON_SANDBOX", "RUST", "FORMATTING", "ANDROID", "IOS"]:
            env[job + "_REQUIRED"] = "false"
        for result_key in [
            "FORMATTING_RESULT",
            "ANDROID_RESULT",
            "IOS_DEVICE_RESULT",
            "IOS_SIMULATOR_RESULT",
            "FRONTEND_GUARDS_RESULT",
            "FRONTEND_RESULT",
            "ADDON_SANDBOX_RESULT",
            "FRONTEND_TESTS_RESULT",
            "RUST_LINT_RESULT",
            "RUST_TESTS_STORAGE_SERVER_RESULT",
            "RUST_TESTS_WORKSPACE_RESULT",
        ]:
            env[result_key] = "skipped"
        env.update(overrides)
        return subprocess.run(["bash", "-e", "-c", script], env=env, capture_output=True).returncode

    def test_unrequested_mobile_jobs_may_skip(self):
        self.assertEqual(self.run_gate(IOS_REQUIRED="false", IOS_DEVICE_RESULT="skipped",
                                       IOS_SIMULATOR_RESULT="skipped"), 0)

    def test_required_mobile_jobs_must_succeed(self):
        for result in ["failure", "cancelled", "skipped"]:
            with self.subTest(platform="ANDROID", result=result):
                self.assertNotEqual(self.run_gate(ANDROID_REQUIRED="true", ANDROID_RESULT=result), 0)
        self.assertEqual(self.run_gate(ANDROID_REQUIRED="true", ANDROID_RESULT="success"), 0)
        self.assertEqual(self.run_gate(IOS_REQUIRED="true", IOS_DEVICE_RESULT="success",
                                       IOS_SIMULATOR_RESULT="success"), 0)

    def test_required_ios_jobs_must_succeed_independently(self):
        passing = {
            "IOS_DEVICE_RESULT": "success",
            "IOS_SIMULATOR_RESULT": "success",
        }
        for job in passing:
            for result in ["failure", "cancelled", "skipped"]:
                with self.subTest(job=job, result=result):
                    self.assertNotEqual(self.run_gate(IOS_REQUIRED="true", **{**passing, job: result}), 0)

    def test_required_frontend_jobs_must_succeed(self):
        passing = {
            "FRONTEND_RESULT": "success",
            "FRONTEND_TESTS_RESULT": "success",
            "FRONTEND_GUARDS_RESULT": "success",
        }
        for job in passing:
            for result in ["failure", "cancelled", "skipped"]:
                with self.subTest(job=job, result=result):
                    self.assertNotEqual(self.run_gate(FRONTEND_REQUIRED="true", **{**passing, job: result}), 0)
        self.assertEqual(self.run_gate(FRONTEND_REQUIRED="true", **passing), 0)

    def test_required_addon_sandbox_job_must_succeed(self):
        for result in ["failure", "cancelled", "skipped"]:
            with self.subTest(result=result):
                self.assertNotEqual(self.run_gate(ADDON_SANDBOX_REQUIRED="true", ADDON_SANDBOX_RESULT=result), 0)
        self.assertEqual(self.run_gate(ADDON_SANDBOX_REQUIRED="true", ADDON_SANDBOX_RESULT="success"), 0)

    def test_required_rust_jobs_must_succeed(self):
        passing = {
            "RUST_LINT_RESULT": "success",
            "RUST_TESTS_STORAGE_SERVER_RESULT": "success",
            "RUST_TESTS_WORKSPACE_RESULT": "success",
        }
        for job in passing:
            for result in ["failure", "cancelled", "skipped"]:
                with self.subTest(job=job, result=result):
                    self.assertNotEqual(self.run_gate(RUST_REQUIRED="true", **{**passing, job: result}), 0)
        self.assertEqual(self.run_gate(RUST_REQUIRED="true", **passing), 0)

    def test_failed_detection_blocks_merge(self):
        self.assertNotEqual(self.run_gate(CHANGES_RESULT="failure"), 0)


if __name__ == "__main__":
    unittest.main()
