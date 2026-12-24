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
enum { kOwner, kPage, kOtherPane, kPopover, kHidden, kOtherWindow, kTaskbar, kCount };

bool SitsOnOwner(HWND page, HWND owner) {
  if (page->topmost != owner->topmost || Place(page) > Place(owner)) return false;
  for (long at = Place(page) + 1; at < Place(owner); ++at) {
    HWND between = order[at];
    const bool shade_of_page = between->owner && between->owner->page &&
                               std::wstring_view(between->class_name) == L"Zed::ForeignWindowShade";
    if (between->visible && !between->page && !shade_of_page) return false;
  }
  return true;
}

void CheckPeekAndShade() {
  for (bool topmost : {false, true}) {
    Window taskbar = {true, true, false, nullptr, L""};
    Window other = {topmost, true, false, nullptr, L""};
    Window other_shade = {topmost, true, false, &other, L"Zed::ForeignWindowShade"};
    Window owner = {topmost, true, false, nullptr, L""};
    Window source = {topmost, true, true, &owner, L""};
    Window shade = {topmost, true, false, &source, L"Zed::ForeignWindowShade"};
    Window peek = {topmost, true, true, &owner, L""};
    auto is_page = [](HWND w) { return w->page; };

    order = {&taskbar, &other_shade, &other, &peek, &shade, &source, &owner};
    moves = 0;
    StackAboveOwner(&peek, &owner, is_page);
    StackAboveOwner(&source, &owner, is_page);
    Check(moves == 0, "a peek above a shaded source page never moves");
    Check(Place(&peek) < Place(&shade) && Place(&shade) < Place(&source) && Place(&source) < Place(&owner),
          "peek stays above shade and source page");

    order = {&taskbar, &other_shade, &other, &shade, &source, &owner, &peek};
    StackAboveOwner(&peek, &owner, is_page);
    Check(Place(&other) < Place(&peek) && Place(&peek) < Place(&shade) && Place(&shade) < Place(&source),
          "a newly stacked peek sits above the shaded source page and below barriers");

    order = {&taskbar, &other_shade, &shade, &source, &owner, &peek};
    StackAboveOwner(&peek, &owner, is_page);
    Check(Place(&other_shade) < Place(&peek) && Place(&peek) < Place(&shade),
          "another window's shade stays a barrier above the owner's stack");

    if (!topmost) {
      order = {&taskbar, &shade, &source, &owner, &peek};
      StackAboveOwner(&peek, &owner, is_page);
      Check(Place(&taskbar) < Place(&peek) && Place(&peek) < Place(&shade) && Place(&shade) < Place(&source),
            "a peek below a topmost barrier sits above the shaded source page");
    }
  }
}

int main() {
  CheckPeekAndShade();
  long walked = 0;
  for (int bands = 0; bands < 1 << kTaskbar; ++bands) {
    int ranks[kCount];
    for (int i = 0; i < kCount; ++i) ranks[i] = i;
    do {
      Window windows[kCount];
      for (int i = 0; i < kCount; ++i) {
        windows[i] = {i == kTaskbar || (bands >> i & 1) != 0, i != kHidden, i == kPage || i == kOtherPane, nullptr, L""};
      }
      order.clear();
      for (int rank : ranks) order.push_back(&windows[rank]);
      if (!std::is_partitioned(order.begin(), order.end(), [](HWND w) { return w->topmost; })) continue;
      ++walked;
      HWND owner = &windows[kOwner], page = &windows[kPage], pane = &windows[kOtherPane];
      auto is_page = [](HWND w) { return w->page; };
      auto others = [&] {
        std::vector<HWND> rest = order;
        std::erase(rest, page);
        return rest;
      };
      const auto before = others();
      StackAboveOwner(page, owner, is_page);
      Check(SitsOnOwner(page, owner), "the page sits right on its owner, in its owner's band");
      Check(others() == before, "no other window moves");
      StackAboveOwner(pane, owner, is_page);
      Check(SitsOnOwner(page, owner) && SitsOnOwner(pane, owner), "both panes sit on their owner");
      moves = 0;
      StackAboveOwner(page, owner, is_page);
      StackAboveOwner(pane, owner, is_page);
      Check(moves == 0, "placing settled pages again moves nothing");
    } while (std::next_permutation(ranks, ranks + kCount));
  }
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
