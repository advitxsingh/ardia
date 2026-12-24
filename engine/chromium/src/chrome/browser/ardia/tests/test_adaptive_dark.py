import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
REPO = ROOT.parents[5]
SCENARIOS = TESTS / "adaptive_dark" / "scenarios.cc"
SERVICE = ROOT / "ac_adaptive_dark.cc"
PATCH = REPO / "engine/patches/chromium-adaptive-dark-web-content.patch"
HOOK = "g_ardia_adaptive_dark_web_content"
AUTHORED_COLORS = TESTS / "adaptive_dark" / "authored_colors.cc"


def compile_and_run(source, *flags):
    with tempfile.TemporaryDirectory(prefix="ardia-adaptive-dark-") as directory:
        executable = pathlib.Path(directory) / "adaptive_dark"
        build = subprocess.run([
            "clang++", "-std=c++20", "-Wall", "-Wextra", "-Werror", "-g",
            "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined", "-fno-omit-frame-pointer",
            *flags, "-x", "c++", "-", "-o", str(executable),
        ], input=source, capture_output=True, text=True, timeout=180)
        if build.returncode:
            raise AssertionError(build.stderr)
        return subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class AdaptiveDarkScenarioTests(unittest.TestCase):
    def test_the_policy_follows_dark_mode_the_default_and_each_site(self):
        result = compile_and_run(SCENARIOS.read_text(), "-I", str(ROOT.parents[2]))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("adaptive dark scenarios passed", result.stdout)

    def test_a_page_that_is_already_dark_keeps_its_colors_and_never_flips(self):
        after = "\n".join(line[1:] for line in PATCH.read_text().splitlines()
                          if line.startswith((" ", "+")) and not line.startswith("+++"))
        source = AUTHORED_COLORS.read_text()
        for name, start, end in (
            ("@ENGINE@", "  struct PageColors {", "root_sets_text_color_ = sets; }\n"),
            ("@POLICY@", "bool IsDarkColor", "!IsDarkColor(colors.text));\n}\n"),
            ("@RENDERING@", "bool PostStyleUpdateScope::RenderingHadBegun", "\n}\n"),
            ("@APPLY@", "bool PostStyleUpdateScope::ApplyAuthoredColors", "\n}\n"),
        ):
            offset = after.index(start)
            source = source.replace(name, after[offset:after.index(end, offset) + len(end)])
        result = compile_and_run(source)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("authored colors scenarios passed", result.stdout)


class AdaptiveDarkWiringTests(unittest.TestCase):
    def setUp(self):
        self.patch = PATCH.read_text()
        self.service = SERVICE.read_text()

    def added(self):
        return "\n".join(line[1:] for line in self.patch.splitlines() if line.startswith("+") and not line.startswith("+++"))

    def test_the_hook_is_defined_once_and_starts_unset(self):
        added = self.added()
        self.assertIn(f"bool (*{HOOK})(content::WebContents* contents) = nullptr;", added)
        self.assertEqual(added.count(f"extern bool (*{HOOK})"), 1)
        self.assertIn(f"extern bool (*{HOOK})(content::WebContents* contents);", self.service)

    def test_an_adapted_page_prefers_dark_so_its_own_dark_style_wins(self):
        added = self.added()
        self.assertRegex(added, re.escape(f"{HOOK}(web_contents)) {{") + r"\s*preferred_color_scheme = blink::mojom::PreferredColorScheme::kDark;")

    def test_both_web_preference_paths_set_forced_darkening(self):
        added = self.added()
        self.assertEqual(added.count("force_dark_mode_enabled ="), 2)
        self.assertIn("prefs_changed |= web_prefs->force_dark_mode_enabled != adaptive_dark;", added)

    def test_every_pass_of_the_first_rendered_update_asks_the_scope(self):
        self.assertIn("PostStyleUpdateScope::RenderingHadBegun(document));", self.added())
        self.assertIn("rendering_had_begun_(document.RenderingHadBegunForLastStyleUpdate()) {", self.added())

    def test_old_styles_are_saved_whenever_a_second_style_pass_is_possible(self):
        returned = self.patch[self.patch.index("return ((frame_view && frame_view->IsAutoSizeModeEnabled()) ||"):]
        self.assertTrue(returned.splitlines()[1].startswith(
            "+          state.GetDocument().GetStyleEngine().IsForceDarkModeRequested() ||"))

    def test_the_hook_never_reads_page_content(self):
        self.assertNotIn("ExecuteJavaScript", self.service)
        self.assertNotIn("GetTitle", self.service)
        self.assertIn("GetLastCommittedURL()", self.service)

    def test_switching_updates_live_tabs_without_a_reload(self):
        self.assertIn("contents->OnWebPreferencesChanged();", self.service)
        self.assertNotIn("Reload", self.service)

    def test_the_service_sets_the_hook_after_the_policy(self):
        policy = self.service.index("ardia::CurrentPolicy() = ardia::PolicyFrom(call.args());")
        hook = self.service.index(f"{HOOK} = &ardia::AdaptsWebContents;")
        self.assertLess(policy, hook)


if __name__ == "__main__":
    unittest.main()
