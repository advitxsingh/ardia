from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from support import FIXTURES, LINUX, DESKTOP, REPO, SOURCE, inline_body as body

PATCHES = REPO / 'engine/patches'
LAYER = REPO / 'engine/chromium/src/chrome/browser/ardia'


def added(patch):
    return '\n'.join(line[1:] for line in (PATCHES / patch).read_text().splitlines()
                     if re.match(r'\+(?!\+\+)', line))


def top_body(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n}\n', start)]


class DevToolsCallTests(unittest.TestCase):
    def setUp(self):
        self.host = (LINUX / 'ac_linux_app_host.cc').read_text()
        self.tab_calls = (DESKTOP / 'ac_desktop_tab_calls.cc').read_text()

    def test_a_linux_tab_op_runs_the_devtools_call_and_answers_its_result(self):
        tab_op = body(self.host, 'void DispatchTabOp(')
        self.assertIn('ardia::desktop::DispatchDesktopTabOp(', tab_op)
        shared_op = top_body(self.tab_calls, 'bool DispatchDesktopTabOp(')
        self.assertRegex(shared_op, r'if \(op == "devToolsCall"\) \{\s*CallTabDevTools\(contents, args, reply\);'
                                    r'\s*return true;')
        call = top_body(self.tab_calls, 'void CallTabDevTools(')
        for check in ('StringArg(args, "method")', 'args.FindDouble("timeoutSeconds")',
                      'args.FindDict("params")', 'ardia::CallDevTools(', 'base::Seconds(*timeout)',
                      'answer.Set("result", std::move(*result));', 'ErrorDict('):
            self.assertIn(check, call)
        self.assertIn('#include "chrome/browser/ardia/ac_devtools_call_shared.h"', self.tab_calls)

    def test_a_call_without_a_method_or_a_positive_timeout_is_refused_before_devtools(self):
        call = top_body(self.tab_calls, 'void CallTabDevTools(')
        guard = re.search(r'if \(method\.empty\(\) \|\| !timeout \|\| !std::isfinite\(\*timeout\) \|\|'
                          r'\s*\*timeout <= 0\.0\) \{', call)
        self.assertIsNotNone(guard)
        self.assertLess(guard.start(), call.index('ardia::CallDevTools('))

    def test_only_ardias_own_sessions_let_a_tab_sleep_and_a_discard_answers_their_calls(self):
        others = top_body(added('chromium-devtools-other-clients.patch'), 'bool ArdiaHasOtherDevToolsClient(\n'
                          '    DevToolsAgentHost* host,\n    const std::vector<const DevToolsAgentHostClient*>& ours) {')
        policy = added('chromium-discard-ignores-own-devtools.patch')
        hook = re.search(r'^bool \(\*g_ardia_only_own_devtools\).*;$', policy, re.M).group()
        condition = re.search(r'^ +(!\(g_ardia_only_own_devtools .*\)) &&$', policy, re.M).group(1)
        with tempfile.TemporaryDirectory(prefix='ardia-devtools-call-') as scratch:
            patched, binary = Path(scratch) / 'patched.cc', Path(scratch) / 'devtools-call'
            patched.write_text(f'''#include "ardia/core/ac_content_hooks.h"
#include "components/performance_manager/public/graph/page_node.h"
namespace content {{
{others}
}}
}}
namespace performance_manager::policies {{
{hook}
bool KeptByDevTools(const PageNode* page_node) {{ return {condition}; }}
}}
''')
            fixture = FIXTURES / 'devtools_call'
            includes = [fixture, REPO / 'engine/ardiacore/src', LAYER / 'tests/cli_fastpaths', SOURCE, LAYER.parents[2]]
            flags = ['-std=c++20', '-Wall', '-Wextra', '-Werror', '-Wno-unused-parameter', '-g',
                     '-fsanitize=address,undefined', '-fno-sanitize-recover=all', *(f'-I{path}' for path in includes)]
            sources = [patched, fixture / 'scenarios.cc', LAYER / 'ac_devtools_call_shared.cc',
                       LINUX / 'ac_linux_main_world_evaluation.cc']
            objects = [str(Path(scratch) / f'{source.stem}.o') for source in sources]

            def compiler(*args):
                return subprocess.run([os.environ.get('CXX', 'c++'), *flags, *args],
                                      text=True, timeout=180, capture_output=True)

            with ThreadPoolExecutor(len(sources)) as pool:
                built = list(pool.map(lambda source, out: compiler('-c', str(source), '-o', out), sources, objects))
            for step in (*built, compiler(*objects, '-o', str(binary))):
                self.assertEqual(step.returncode, 0, step.stderr)
            options = ':'.join(filter(None, [os.environ.get('ASAN_OPTIONS'), 'detect_stack_use_after_return=1']))
            ran = subprocess.run([str(binary)], text=True, timeout=60, capture_output=True,
                                 env={**os.environ, 'ASAN_OPTIONS': options})
            self.assertEqual((ran.returncode, ran.stdout), (0, 'ok\n'), ran.stderr)


if __name__ == '__main__':
    unittest.main()
