from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
NAME = 'chromium-linux-dialog-leaves-keyboard.patch'
PATCH = REPO / 'engine/patches' / NAME
SOURCE = 'ui/gtk/x/gtk_ui_platform_x11.cc'

HARNESS = r'''
#include <unistd.h>
#include <cstdint>
#include <cstdio>
#include <map>
#include <memory>
#include <string>

#define CHECK(...)
#define FALSE 0
#define TRUE 1
#define GTK_WIDGET(window) (window)

namespace gfx { using AcceleratedWidget = uint32_t; }
namespace x11 {
enum class Window : uint32_t { None = 0 };
enum class Atom { WM_TRANSIENT_FOR, WINDOW };
struct Tree { Window parent; };
struct Input { Window focus; };
template <class T> struct Reply {
  std::shared_ptr<T> value;
  Reply Sync() const { return *this; }
  explicit operator bool() const { return !!value; }
  const T* operator->() const { return value.get(); }
};
struct Node { uint32_t parent; std::map<std::string, uint32_t> properties; };
struct Connection {
  std::map<uint32_t, Node> windows;
  uint32_t focus = 0;
  bool answers = true;
  uint32_t dialog_parent = 0;
  uint32_t closing = 0;
  const char* GetAtom(const char* name) { return name; }
  bool GetPropertyAs(Window window, const char* name, uint32_t* value) {
    if (closing == static_cast<uint32_t>(window) && name == std::string("_NET_WM_PID")) windows.erase(closing);
    const auto node = windows.find(static_cast<uint32_t>(window));
    if (node == windows.end() || !node->second.properties.count(name)) return false;
    *value = node->second.properties[name];
    return true;
  }
  Reply<Tree> QueryTree(Tree window) {
    const auto node = windows.find(static_cast<uint32_t>(window.parent));
    if (node == windows.end()) return {};
    return {std::make_shared<Tree>(Tree{Window(node->second.parent)})};
  }
  Reply<Input> GetInputFocus() {
    if (!answers) return {};
    return {std::make_shared<Input>(Input{Window(focus)})};
  }
  void SetProperty(Window, Atom, Atom, gfx::AcceleratedWidget parent) { dialog_parent = parent; }
};
}

struct GtkWindow {
  bool modal = true, realized = false, mapped_modal = false;
  uint32_t user_time = 7, mapped_user_time = 7;
};
static int g_gtk = 3;
bool GtkCheckVersion(int major) { return g_gtk >= major; }
bool gtk_window_get_modal(GtkWindow* window) { return window->modal; }
void gtk_window_set_modal(GtkWindow* window, int modal) { window->modal = modal; }
void gtk_widget_realize(GtkWindow* window) { window->realized = true; }
void gtk_window_set_focus_on_map(GtkWindow* window, int) { window->user_time = 0; }
void gtk_window_present_with_time(GtkWindow* window, uint32_t time) {
  if (!window->realized) window->user_time = time;
  window->realized = true;
  window->mapped_user_time = window->user_time;
  window->mapped_modal = window->modal;
}
namespace ui {
struct X11EventSource {
  static X11EventSource* GetInstance() { static X11EventSource source; return &source; }
  uint32_t GetTimestamp() { return 7; }
};
}

struct GtkUiPlatformX11 {
  x11::Connection* connection_;
  void ShowGtkWindow(GtkWindow* window);
  void SetParent(x11::Window x11_window, gfx::AcceleratedWidget parent);
};

@HELPERS@
@SHOW@
void GtkUiPlatformX11::SetParent(x11::Window x11_window, gfx::AcceleratedWidget parent) {
@PARENT@
}

int g_failures = 0;
void Expect(bool holds, const char* what) {
  if (!holds) { std::printf("FAILED: %s\n", what); ++g_failures; }
}

enum : uint32_t { kRoot = 10, kFrame = 20, kArdia = 21, kHost = 22, kPage = 23, kParked = 30,
                  kOther = 40, kOtherField = 41, kNoPid = 50, kLoose = 60, kLoop = 70 };

int main() {
  const uint32_t mine = getpid();
  x11::Connection server;
  server.windows = {
      {kRoot, {0, {}}}, {kFrame, {kRoot, {}}},
      {kArdia, {kFrame, {{"WM_STATE", 1}, {"_NET_WM_PID", mine}}}},
      {kHost, {kArdia, {}}}, {kPage, {kHost, {}}}, {kParked, {kRoot, {}}},
      {kOther, {kRoot, {{"WM_STATE", 1}, {"_NET_WM_PID", mine + 1}}}}, {kOtherField, {kOther, {}}},
      {kNoPid, {kRoot, {{"WM_STATE", 1}}}}, {kLoose, {kRoot, {}}}, {kLoop, {kLoop, {}}}};
  GtkUiPlatformX11 platform{&server};

  const auto leaves_keyboard = [&](uint32_t focus, bool modal, bool realized) {
    server.focus = focus;
    GtkWindow dialog{.modal = modal, .realized = realized};
    platform.ShowGtkWindow(&dialog);
    Expect(dialog.modal == modal, "the dialog ends as modal as it began");
    const bool leaves = dialog.mapped_user_time == 0 && !dialog.mapped_modal;
    Expect(leaves || (dialog.mapped_user_time == 7 && dialog.mapped_modal == modal), "any other dialog is untouched");
    return leaves;
  };
  for (const bool modal : {true, false}) {
    for (const bool realized : {true, false}) {
      for (const uint32_t focus : {kOther, kOtherField, kNoPid}) {
        Expect(leaves_keyboard(focus, modal, realized), "another app keeps the keyboard");
      }
      for (const uint32_t focus : {0u, 1u, uint32_t{kRoot}, uint32_t{kArdia}, uint32_t{kPage}, uint32_t{kLoose},
                                   uint32_t{kLoop}, 99u}) {
        Expect(!leaves_keyboard(focus, modal, realized), "the dialog takes a keyboard no other app has");
      }
      server.answers = false;
      Expect(!leaves_keyboard(kOther, modal, realized), "a failed request counts as nobody");
      server.answers = true;
      g_gtk = 4;
      Expect(!leaves_keyboard(kOther, modal, realized), "GTK 4 is left alone");
      g_gtk = 3;
    }
  }

  const auto parent_for = [&](uint32_t page) {
    platform.SetParent(x11::Window(80), page);
    return server.dialog_parent;
  };
  Expect(parent_for(kPage) == kArdia, "the dialog's parent is the managed window");
  Expect(parent_for(kParked) == kParked, "a parked page stays the parent");

  server.closing = kNoPid;
  Expect(!leaves_keyboard(kNoPid, true, true), "a window that closes while asked counts as nobody");
  return g_failures != 0;
}
'''


def between(text, start, end):
    first = text.index(start)
    return text[first:text.index(end, first) + len(end)]


def fixed_and_original():
    section = PATCH.read_text().split(f'+++ b/{SOURCE}\n', 1)[1].splitlines()
    versions = []
    for kept in (' +', ' -'):
        text = '\n'.join(line[1:] for line in section if line[:1] in kept)
        show = between(text, 'void GtkUiPlatformX11::ShowGtkWindow', '\n}\n')
        parent = re.search(r'(?:  const x11::Window managed =[^;]*;\n)?  connection_->SetProperty\(x11_window, '
                           r'x11::Atom::WM_TRANSIENT_FOR,[^;]*;', text).group(0)
        helpers = between(text, 'namespace {\n', '}  // namespace\n') if 'namespace {\n' in text else ''
        versions.append(HARNESS.replace('@HELPERS@', helpers).replace('@SHOW@', show).replace('@PARENT@', parent))
    return versions


class LinuxDialogLeavesKeyboardTests(unittest.TestCase):
    def play(self, source):
        compiler = shutil.which('c++') or shutil.which('clang++')
        self.assertIsNotNone(compiler, 'needs a C++ compiler')
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'dialog.cc'
            path.write_text(source)
            binary = Path(directory) / 'dialog'
            subprocess.run([compiler, '-std=c++20', path, '-o', binary], check=True)
            return subprocess.run([binary], capture_output=True, text=True, timeout=30)

    def test_a_dialog_leaves_another_apps_keyboard_alone_and_belongs_to_the_managed_window(self):
        fixed, original = fixed_and_original()
        played = self.play(fixed)
        self.assertEqual(played.returncode, 0, played.stdout)
        unfixed = self.play(original)
        self.assertEqual(unfixed.returncode, 1)
        self.assertIn('another app keeps the keyboard', unfixed.stdout)
        self.assertIn("the dialog's parent is the managed window", unfixed.stdout)

    def test_only_linux_gets_the_patch(self):
        self.assertIn(f'chromium {NAME} linux', (REPO / 'engine/patches/series').read_text().splitlines())


if __name__ == '__main__':
    unittest.main()
