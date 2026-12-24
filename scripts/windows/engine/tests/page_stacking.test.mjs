import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const host = readFileSync(fileURLToPath(new URL("../src/ardia/win/host.cc", import.meta.url)), "utf8").replaceAll("\r\n", "\n");

const definition = (signature) => {
  const start = host.indexOf(signature);
  assert.notEqual(start, -1, `host.cc defines ${signature}`);
  return host.slice(start, host.indexOf("\n}\n", start) + 3);
};

const MODEL = `
#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <string_view>
#include <vector>

using LONG_PTR = long;
using UINT = unsigned;
struct Window {
  bool topmost;
  bool visible;
  bool page;
  Window* owner = nullptr;
  const wchar_t* class_name = L"";
};
using HWND = Window*;
constexpr UINT SWP_NOSIZE = 1, SWP_NOMOVE = 2, SWP_NOACTIVATE = 16, SWP_NOOWNERZORDER = 512;
constexpr int GWL_EXSTYLE = -20, WS_EX_TOPMOST = 8, GW_HWNDPREV = 3, GW_OWNER = 4;
Window top_marker, topmost_marker, normal_marker;
const HWND HWND_TOP = &top_marker, HWND_TOPMOST = &topmost_marker, HWND_NOTOPMOST = &normal_marker;
std::vector<HWND> order;
int moves = 0;

void Check(bool ok, const char* what) {
  if (!ok) {
    std::fprintf(stderr, "%s\\n", what);
    std::exit(1);
  }
}
long Place(HWND window) { return std::find(order.begin(), order.end(), window) - order.begin(); }
LONG_PTR GetWindowLongPtrW(HWND window, int) { return window->topmost ? WS_EX_TOPMOST : 0; }
bool IsWindowVisible(HWND window) { return window->visible; }
HWND GetWindow(HWND window, int cmd) {
  if (cmd == GW_OWNER) return window->owner;
  return Place(window) ? order[Place(window) - 1] : nullptr;
}
int GetClassNameW(HWND window, wchar_t* out, int cap) {
  if (cap <= 0) return 0;
  std::wstring_view name(window->class_name);
  const int len = static_cast<int>(std::min<size_t>(name.size(), static_cast<size_t>(cap - 1)));
  std::memcpy(out, name.data(), static_cast<size_t>(len) * sizeof(wchar_t));
  out[len] = L'\\0';
  return len;
}
bool SetWindowPos(HWND window, HWND after, int, int, int, int, UINT flags) {
  ++moves;
  Check(flags == (SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOOWNERZORDER), "only the page's order changes");
  Check(after != window, "a window can't follow itself");
  order.erase(order.begin() + Place(window));
  if (after == HWND_TOPMOST) window->topmost = true;
  if (after == HWND_NOTOPMOST) window->topmost = false;
  if (after == HWND_TOP || after == HWND_TOPMOST || after == HWND_NOTOPMOST) {
    auto at = order.begin();
    while (!window->topmost && at != order.end() && (*at)->topmost) ++at;
    order.insert(at, window);
    return true;
  }
  Check(after->topmost == window->topmost, "the page never follows a window from the other band");
  order.insert(order.begin() + Place(after) + 1, window);
  return true;
}
namespace base {
template <class T> using FunctionRef = std::function<T>;
}
`;

const SCENARIOS = `
enum {
  kOwner,
  kSource,
  kPeek,
  kSourceShade,
  kOtherShade,
  kOther,
  kHidden,
  kTaskbar,
  kCount
};

bool IsShadeOfOwnedPage(HWND window) {
  return window->owner && window->owner->page &&
         std::wstring_view(window->class_name) == L"Zed::ForeignWindowShade";
}

bool SitsOnOwner(HWND page, HWND owner) {
  if (page->topmost != owner->topmost || Place(page) > Place(owner)) return false;
  for (long at = Place(page) + 1; at < Place(owner); ++at) {
    HWND between = order[at];
    if (between->visible && !between->page && !IsShadeOfOwnedPage(between)) return false;
  }
  return true;
}

bool AboveWithoutBarrier(HWND upper, HWND lower, HWND owner) {
  if (upper->topmost != owner->topmost || lower->topmost != owner->topmost) return false;
  if (Place(upper) >= Place(lower) || Place(lower) >= Place(owner)) return false;
  for (long at = Place(upper) + 1; at < Place(owner); ++at) {
    HWND between = order[at];
    if (between->visible && !between->page && !IsShadeOfOwnedPage(between)) return false;
  }
  return true;
}

void CheckNonShadeOwnedByPage() {
  Window owner = {false, true, false, nullptr, L""};
  Window source = {false, true, true, &owner, L""};
  Window popup = {false, true, false, &source, L"Zed::Popup"};
  Window peek = {false, true, true, &owner, L""};
  auto is_page = [](HWND w) { return w->page; };
  order = {&popup, &source, &owner, &peek};
  StackAboveOwner(&peek, &owner, is_page);
  Check(Place(&popup) < Place(&peek) && Place(&peek) < Place(&source),
        "a non-shade window owned by a page stays a barrier");
}

int main() {
  CheckNonShadeOwnedByPage();
  long walked = 0;
  int ranks[kCount];
  for (int i = 0; i < kCount; ++i) ranks[i] = i;
  do {
    int taskbar_at = 0;
    while (ranks[taskbar_at] != kTaskbar) ++taskbar_at;
    for (int split = taskbar_at + 1; split <= kCount; ++split) {
      Window windows[kCount];
      for (int i = 0; i < kCount; ++i) {
        windows[i] = {false, i != kHidden, i == kSource || i == kPeek, nullptr, L""};
      }
      windows[kSource].owner = &windows[kOwner];
      windows[kPeek].owner = &windows[kOwner];
      windows[kSourceShade].owner = &windows[kSource];
      windows[kSourceShade].class_name = L"Zed::ForeignWindowShade";
      windows[kOtherShade].owner = &windows[kOther];
      windows[kOtherShade].class_name = L"Zed::ForeignWindowShade";
      order.clear();
      for (int pos = 0; pos < kCount; ++pos) {
        windows[ranks[pos]].topmost = pos < split;
        order.push_back(&windows[ranks[pos]]);
      }
      ++walked;
      HWND owner = &windows[kOwner];
      HWND source = &windows[kSource];
      HWND peek = &windows[kPeek];
      HWND source_shade = &windows[kSourceShade];
      HWND other_shade = &windows[kOtherShade];
      auto is_page = [](HWND w) { return w->page; };
      auto others = [&] {
        std::vector<HWND> rest = order;
        std::erase(rest, peek);
        return rest;
      };
      const auto before = others();
      const bool peek_was_above_stack =
          SitsOnOwner(peek, owner) &&
          Place(peek) < Place(source_shade) &&
          Place(peek) < Place(source);
      const bool shaded_source_on_owner =
          AboveWithoutBarrier(source_shade, source, owner);
      const bool peek_already_in_stack = SitsOnOwner(peek, owner);
      const bool other_shade_above_shade =
          other_shade->topmost == owner->topmost &&
          Place(other_shade) < Place(source_shade);
      moves = 0;
      StackAboveOwner(peek, owner, is_page);
      Check(SitsOnOwner(peek, owner), "the peek sits on its owner, in its owner's band");
      Check(others() == before, "no other window moves");
      if (peek_was_above_stack) {
        Check(moves == 0, "a peek above the shaded source page never moves");
        Check(Place(peek) < Place(source_shade) && Place(peek) < Place(source),
              "peek stays above shade and source page");
      }
      if (shaded_source_on_owner && !peek_already_in_stack) {
        Check(Place(peek) < Place(source_shade) && Place(peek) < Place(source),
              "a newly stacked peek sits above the shaded source page");
        if (other_shade_above_shade) {
          Check(Place(other_shade) < Place(peek),
                "another window's shade stays a barrier above the owner's stack");
        }
      }
      StackAboveOwner(source, owner, is_page);
      Check(SitsOnOwner(source, owner) && SitsOnOwner(peek, owner),
            "both source and peek sit on their owner");
      moves = 0;
      StackAboveOwner(peek, owner, is_page);
      StackAboveOwner(source, owner, is_page);
      Check(moves == 0, "placing settled pages again moves nothing");
    }
  } while (std::next_permutation(ranks, ranks + kCount));
  std::printf("%ld", walked);
}
`;

test("a page sits right above its window from every starting order", { skip: process.platform === "win32" }, () => {
  const scratch = mkdtempSync(join(tmpdir(), "ardia-page-stacking-"));
  try {
    const source = join(scratch, "stacking.cc");
    const binary = join(scratch, "stacking");
    writeFileSync(
      source,
      [MODEL, definition("bool IsKeptOnTop(HWND window) {"), definition("bool IsShadeOfPage("), definition("void StackAboveOwner("), SCENARIOS].join("\n"),
    );
    execFileSync(process.env.CXX ?? "c++", ["-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", source, "-o", binary]);
    assert.ok(Number(execFileSync(binary, { encoding: "utf8" })) > 5000);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});

test("every placement restacks the page, after showing it and when its window changes", () => {
  const place = definition("void Host::Place(");
  assert.ok(place.indexOf("StackAboveOwner(window, hosted.parent,") > place.indexOf("::SetWindowPos("));
  assert.match(host, /browser->GetWindow\(\)->ShowInactive\(\);\n\s+Place\(window, hosted\);/);
  assert.match(host, /message == WM_WINDOWPOSCHANGED\) \{\n\s+Host::Get\(\)->ParentMoved\(window\);/);
  assert.match(definition("void Host::ParentMoved("), /Place\(window, hosted\);/);
});
